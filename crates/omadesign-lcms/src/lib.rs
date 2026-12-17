//! Little CMS 2 bridge for Omadesign.
//!
//! This crate is the only place the vendored Little CMS is compiled and
//! called. It owns profile and transform handles through RAII types so every
//! C call is one small, documented `unsafe` block (#486).

use std::{ffi::c_void, ptr::NonNull};

type Handle = *mut c_void;

/// Maximum channel count in Little CMS 2 (`cmsMAXCHANNELS` in `lcms2.h`).
const CMS_MAX_CHANNELS: usize = 16;

// SAFETY: Symbols are provided by the vendored Little CMS 2.19 static archive
// (`omadesign_lcms2`) compiled by `build.rs` with matching C signatures.
unsafe extern "C" {
    fn cmsOpenProfileFromMem(bytes: *const c_void, size: u32) -> Handle;
    fn cmsCreate_sRGBProfile() -> Handle;
    fn cmsCloseProfile(profile: Handle) -> i32;
    fn cmsCreateTransform(
        src: Handle,
        input: u32,
        dst: Handle,
        output: u32,
        intent: u32,
        flags: u32,
    ) -> Handle;
    fn cmsDoTransform(transform: Handle, input: *const c_void, output: *mut c_void, count: u32);
    fn cmsDeleteTransform(transform: Handle);
    fn cmsGetEncodedCMMversion() -> i32;
}

/// Validate a Little CMS format descriptor for interleaved `f32` buffers.
/// Args: Little CMS format bitfield. Returns the exact per-pixel `f32` stride
/// (`T_CHANNELS + T_EXTRA`) when the format describes chunky 4-byte floats, or `None`.
fn validate_float_format(format: u32) -> Option<usize> {
    // Bits 24..=31 and bit 15 are unassigned in Little CMS 2.19 format words.
    const RESERVED_MASK: u32 = 0xFF00_8000;
    let is_float = ((format >> 22) & 1) == 1;
    let is_optimized = ((format >> 21) & 1) != 0;
    let swap_first = ((format >> 14) & 1) != 0;
    let is_planar = ((format >> 12) & 1) != 0;
    let is_endian16 = ((format >> 11) & 1) != 0;
    let bytes = format & 7;
    let channels = ((format >> 3) & 15) as usize;
    let extra = ((format >> 7) & 7) as usize;

    if (format & RESERVED_MASK) != 0
        || !is_float
        || is_optimized
        || is_planar
        || is_endian16
        || bytes != 4
        || channels == 0
        // Avoid `PackFloatsFromFloat` calling `memmove(swap1 + 1, swap1, 0)` on a
        // one-past-the-end pointer for 1-channel swap-first outputs.
        || (extra == 0 && channels == 1 && swap_first)
    {
        return None;
    }

    let stride = channels + extra;
    // Little CMS stores per-pixel floats in `cmsFloat32Number[cmsMAXCHANNELS]`
    // and requires `total_chans < cmsMAXCHANNELS` in `_cmsHandleExtraChannels`.
    if stride >= CMS_MAX_CHANNELS {
        return None;
    }
    Some(stride)
}

/// Owned Little CMS profile handle, closed exactly once on drop.
///
/// Intentionally `!Send` and `!Sync` (via `NonNull`): Little CMS profile
/// handles mutate internal IO cursor and lazy tag-cache state and bind the
/// process-global default `cmsContext`. Workspace callers use profiles on one
/// thread.
pub struct Profile(NonNull<c_void>);

impl Profile {
    /// Parse an ICC profile. Returns `None` when Little CMS rejects it.
    pub fn from_icc(bytes: &[u8]) -> Option<Self> {
        if bytes.is_empty() {
            return None;
        }
        let size = u32::try_from(bytes.len()).ok()?;
        // SAFETY: `bytes` is a non-empty live slice of `size` bytes for the whole
        // call; `cmsOpenIOhandlerFromMem` allocates and copies the buffer and
        // never retains the caller pointer.
        let handle = unsafe { cmsOpenProfileFromMem(bytes.as_ptr().cast(), size) };
        NonNull::new(handle).map(Self)
    }

    /// Build the built-in sRGB profile. Returns `None` on allocation failure.
    pub fn srgb() -> Option<Self> {
        // SAFETY: takes no arguments and returns a new owned handle or null.
        let handle = unsafe { cmsCreate_sRGBProfile() };
        NonNull::new(handle).map(Self)
    }
}

impl Drop for Profile {
    fn drop(&mut self) {
        // SAFETY: `self.0` is a non-null handle owned exclusively by this value
        // and not yet closed; transforms created from it own duplicated pipelines.
        unsafe { cmsCloseProfile(self.0.as_ptr()) };
    }
}

/// Owned Little CMS transform handle, deleted exactly once on drop.
///
/// Intentionally `!Send` and `!Sync` (via `NonNull`): binds the process-global
/// default `cmsContext`, and workspace callers use transforms on one thread.
pub struct Transform {
    handle: NonNull<c_void>,
    input_stride: usize,
    output_stride: usize,
}

impl Transform {
    /// Create a transform between two live profiles for interleaved `f32`
    /// buffers. Returns `None` when either format descriptor is not a chunky
    /// 4-byte float format or when the profiles cannot provide the transform.
    pub fn new(
        src: &Profile,
        input: u32,
        dst: &Profile,
        output: u32,
        intent: u32,
        flags: u32,
    ) -> Option<Self> {
        let input_stride = validate_float_format(input)?;
        let output_stride = validate_float_format(output)?;
        // SAFETY: both profile handles are live and non-null for the duration of
        // the call; `input` and `output` were validated as interleaved 4-byte
        // float formats whose exact per-pixel strides are recorded for `apply`.
        let handle = unsafe {
            cmsCreateTransform(src.0.as_ptr(), input, dst.0.as_ptr(), output, intent, flags)
        };
        NonNull::new(handle).map(|handle| Self {
            handle,
            input_stride,
            output_stride,
        })
    }

    /// Convert whole pixels from `source` into `target`.
    /// Args: interleaved float buffers and their per-pixel strides, which must
    /// match the formats this transform was created with.
    pub fn apply(
        &self,
        source: &[f32],
        input_stride: usize,
        target: &mut [f32],
        output_stride: usize,
    ) {
        assert_eq!(self.input_stride, input_stride, "ICC input stride");
        assert_eq!(self.output_stride, output_stride, "ICC output stride");
        assert_eq!(
            source.len() % input_stride,
            0,
            "ICC input buffer length must be a multiple of input stride"
        );
        let pixels = source.len() / input_stride;
        let required_output = pixels
            .checked_mul(output_stride)
            .expect("ICC output length overflow");
        assert!(
            target.len() >= required_output,
            "ICC output buffer too small"
        );
        if pixels == 0 {
            return;
        }
        let count = u32::try_from(pixels).expect("ICC chunk pixel count");
        assert!(
            count.checked_mul(4).is_some(),
            "ICC chunk pixel byte stride overflow"
        );
        // SAFETY: `self.handle` is a live non-null float transform created with
        // interleaved 4-byte float formats of strides `self.input_stride` and
        // `self.output_stride`; `pixels > 0` guarantees non-empty, 4-byte-aligned
        // `f32` slices; `source` holds `pixels * input_stride` floats and `target`
        // holds at least `pixels * output_stride` floats; Rust borrow rules prevent
        // aliasing between `&[f32]` and `&mut [f32]`; and `count * 4` does not
        // overflow `u32` inside `cmsDoTransform`.
        unsafe {
            cmsDoTransform(
                self.handle.as_ptr(),
                source.as_ptr().cast(),
                target.as_mut_ptr().cast(),
                count,
            )
        };
    }
}

impl Drop for Transform {
    fn drop(&mut self) {
        // SAFETY: `self.handle` is non-null, owned exclusively by this value,
        // and has not yet been deleted.
        unsafe { cmsDeleteTransform(self.handle.as_ptr()) };
    }
}

/// Read the linked engine's encoded version (2190 for the pinned 2.19).
/// Args: none. Returns the value Little CMS reports.
pub fn encoded_version() -> i32 {
    // SAFETY: a pure version query with no arguments or shared state.
    unsafe { cmsGetEncodedCMMversion() }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PT_RGB: u32 = 4;
    const PT_CMYK: u32 = 6;
    const CMS_FLAGS_NOOPTIMIZE: u32 = 0x0100;
    const CMS_FLAGS_COPY_ALPHA: u32 = 0x0400_0000;
    const INTENT_RELATIVE: u32 = 1;

    const fn format_word(
        float: bool,
        colorspace: u32,
        extra: u32,
        channels: u32,
        bytes: u32,
    ) -> u32 {
        ((float as u32) << 22) | (colorspace << 16) | (extra << 7) | (channels << 3) | bytes
    }

    const TYPE_RGB_FLT: u32 = format_word(true, PT_RGB, 0, 3, 4);
    const TYPE_RGBA_FLT: u32 = format_word(true, PT_RGB, 1, 3, 4);
    const TYPE_CMYK_FLT: u32 = format_word(true, PT_CMYK, 0, 4, 4);
    const TYPE_RGB_8: u32 = format_word(false, PT_RGB, 0, 3, 1);
    const TYPE_RGB_16: u32 = format_word(false, PT_RGB, 0, 3, 2);
    const TYPE_RGB_DBL: u32 = format_word(true, PT_RGB, 0, 3, 0);
    const TYPE_RGB_HALF_FLT: u32 = format_word(true, PT_RGB, 0, 3, 2);

    const SRGB_ICC: &[u8] = include_bytes!("../../../src/formats/psd/fixtures/srgb-cc0.icc");
    const FOGRA39_ICC: &[u8] = include_bytes!("../../../src/formats/psd/fixtures/fogra39l-cc0.icc");

    #[test]
    fn encoded_version_matches_pinned_lcms() {
        assert_eq!(encoded_version(), 2190);
    }

    #[test]
    fn profile_from_icc_rejects_empty_invalid_and_truncated() {
        assert!(Profile::from_icc(&[]).is_none());
        assert!(Profile::from_icc(b"not a valid icc profile").is_none());
        assert!(Profile::from_icc(&SRGB_ICC[..64]).is_none());
        assert!(Profile::from_icc(SRGB_ICC).is_some());
        assert!(Profile::from_icc(FOGRA39_ICC).is_some());
        assert!(Profile::srgb().is_some());
    }

    #[test]
    fn validate_float_format_boundary_cases() {
        assert_eq!(validate_float_format(TYPE_RGB_FLT), Some(3));
        assert_eq!(validate_float_format(TYPE_RGBA_FLT), Some(4));
        assert_eq!(validate_float_format(TYPE_CMYK_FLT), Some(4));
        assert_eq!(
            validate_float_format(format_word(true, PT_RGB, 2, 3, 4)),
            Some(5)
        );
        assert_eq!(
            validate_float_format(format_word(true, PT_RGB, 3, 3, 4)),
            Some(6)
        );
        // Exact boundary: 15 channels fits (< cmsMAXCHANNELS = 16), 16 is rejected.
        assert_eq!(validate_float_format(format_word(true, 0, 0, 15, 4)), Some(15));
        assert_eq!(validate_float_format(format_word(true, 0, 1, 15, 4)), None);
        assert_eq!(validate_float_format(format_word(true, 0, 7, 9, 4)), None);
        // 1-channel with SWAPFIRST and no extra is rejected; with extra is allowed.
        let one_ch_swap_first = format_word(true, 3, 0, 1, 4) | (1 << 14);
        assert_eq!(validate_float_format(one_ch_swap_first), None);
        let one_ch_extra_swap_first = format_word(true, 3, 1, 1, 4) | (1 << 14);
        assert_eq!(validate_float_format(one_ch_extra_swap_first), Some(2));
    }

    #[test]
    fn transform_new_rejects_invalid_formats_in_either_position() {
        let srgb = Profile::srgb().expect("built-in sRGB");
        let bad_formats = [
            TYPE_RGB_8,
            TYPE_RGB_16,
            TYPE_RGB_DBL,
            TYPE_RGB_HALF_FLT,
            format_word(true, PT_RGB, 0, 3, 1), // bogus 1-byte float
            format_word(true, PT_RGB, 0, 3, 3), // bogus 3-byte float
            TYPE_RGB_FLT | (1 << 12),           // planar
            format_word(true, PT_RGB, 0, 0, 4), // zero color channels
            format_word(true, PT_RGB, 1, 0, 4), // zero color channels + extra
            format_word(true, PT_RGB, 1, 15, 4), // stride == 16 >= cmsMAXCHANNELS
            format_word(true, PT_RGB, 7, 9, 4), // stride == 16 >= cmsMAXCHANNELS
            TYPE_RGB_FLT | (1 << 11),           // ENDIAN16
            TYPE_RGB_FLT | (1 << 21),           // OPTIMIZED
            TYPE_RGB_FLT | (1 << 15),           // reserved bit 15
            TYPE_RGB_FLT | (1 << 24),           // reserved high bit
            format_word(true, 3, 0, 1, 4) | (1 << 14), // 1-channel SWAPFIRST
        ];

        for bad in bad_formats {
            assert!(
                Transform::new(&srgb, bad, &srgb, TYPE_RGB_FLT, INTENT_RELATIVE, 0).is_none(),
                "input format {bad:#x} should be rejected"
            );
            assert!(
                Transform::new(&srgb, TYPE_RGB_FLT, &srgb, bad, INTENT_RELATIVE, 0).is_none(),
                "output format {bad:#x} should be rejected"
            );
        }
    }

    #[test]
    fn srgb_rgb_and_rgba_round_trip_and_zero_pixel_noop() {
        let srgb = Profile::srgb().expect("built-in sRGB");
        let rgb = Transform::new(
            &srgb,
            TYPE_RGB_FLT,
            &srgb,
            TYPE_RGB_FLT,
            INTENT_RELATIVE,
            CMS_FLAGS_NOOPTIMIZE,
        )
        .expect("sRGB -> sRGB RGB transform");

        // Zero-pixel input must return early without touching C.
        rgb.apply(&[], 3, &mut [], 3);

        let src = [0.0f32, 0.25, 0.75, 1.0, 0.5, 0.125];
        let mut dst = [0.0f32; 6];
        rgb.apply(&src, 3, &mut dst, 3);
        for (expected, actual) in src.iter().zip(dst.iter()) {
            assert!(
                (expected - actual).abs() < 1e-4,
                "expected {expected}, got {actual}"
            );
        }

        let rgba = Transform::new(
            &srgb,
            TYPE_RGBA_FLT,
            &srgb,
            TYPE_RGBA_FLT,
            INTENT_RELATIVE,
            CMS_FLAGS_NOOPTIMIZE | CMS_FLAGS_COPY_ALPHA,
        )
        .expect("sRGB -> sRGB RGBA transform");
        let src_a = [0.2f32, 0.4, 0.6, 0.85, 0.9, 0.1, 0.3, 0.42];
        let mut dst_a = [0.0f32; 8];
        rgba.apply(&src_a, 4, &mut dst_a, 4);
        assert!((dst_a[3] - 0.85).abs() < 1e-6);
        assert!((dst_a[7] - 0.42).abs() < 1e-6);
    }

    #[test]
    fn multi_extra_channel_formats_advance_and_preserve_stride() {
        let srgb = Profile::srgb().expect("built-in sRGB");
        for extra in [2u32, 3u32] {
            let stride = 3 + extra as usize;
            let fmt = format_word(true, PT_RGB, extra, 3, 4);
            let xform = Transform::new(
                &srgb,
                fmt,
                &srgb,
                fmt,
                INTENT_RELATIVE,
                CMS_FLAGS_NOOPTIMIZE | CMS_FLAGS_COPY_ALPHA,
            )
            .expect("multi-extra float transform");

            let mut src = Vec::with_capacity(stride * 2);
            src.extend_from_slice(&[0.2, 0.4, 0.6]);
            for e in 0..extra {
                src.push(0.11 * (e + 1) as f32);
            }
            src.extend_from_slice(&[0.8, 0.3, 0.1]);
            for e in 0..extra {
                src.push(0.23 * (e + 1) as f32);
            }

            let mut dst = vec![-1.0f32; stride * 2];
            xform.apply(&src, stride, &mut dst, stride);

            for p in 0..2 {
                let base = p * stride;
                for c in 0..3 {
                    assert!(
                        (src[base + c] - dst[base + c]).abs() < 1e-4,
                        "color mismatch pixel {p} ch {c}"
                    );
                }
                for e in 0..extra as usize {
                    assert!(
                        (src[base + 3 + e] - dst[base + 3 + e]).abs() < 1e-6,
                        "extra channel mismatch pixel {p} extra {e}"
                    );
                }
            }
        }
    }

    #[test]
    fn asymmetric_cmyk_srgb_transform_survives_profile_drop_and_preserves_tail() {
        let cmyk = Profile::from_icc(FOGRA39_ICC).expect("FOGRA39 ICC");
        let srgb = Profile::srgb().expect("built-in sRGB");
        let to_srgb = Transform::new(
            &cmyk,
            TYPE_CMYK_FLT,
            &srgb,
            TYPE_RGB_FLT,
            INTENT_RELATIVE,
            CMS_FLAGS_NOOPTIMIZE,
        )
        .expect("CMYK -> sRGB");
        let to_cmyk = Transform::new(
            &srgb,
            TYPE_RGB_FLT,
            &cmyk,
            TYPE_CMYK_FLT,
            INTENT_RELATIVE,
            CMS_FLAGS_NOOPTIMIZE,
        )
        .expect("sRGB -> CMYK");

        // Profiles may be dropped before applying transforms created from them.
        drop(cmyk);
        drop(srgb);

        let inks = [10.0f32, 40.0, 20.0, 5.0, 0.0, 0.0, 0.0, 0.0];
        let mut rgb = [0.0f32; 8]; // 6 used + 2 trailing sentinels
        rgb[6] = 999.0;
        rgb[7] = -777.0;
        to_srgb.apply(&inks, 4, &mut rgb, 3);
        assert!(rgb[..6].iter().all(|v| v.is_finite()));
        assert_eq!(rgb[6], 999.0);
        assert_eq!(rgb[7], -777.0);

        let mut back = [0.0f32; 10]; // 8 used + 2 trailing sentinels
        back[8] = 123.0;
        back[9] = -456.0;
        to_cmyk.apply(&rgb[..6], 3, &mut back, 4);
        assert!(back[..8].iter().all(|v| v.is_finite()));
        assert_eq!(back[8], 123.0);
        assert_eq!(back[9], -456.0);
    }

    #[test]
    #[should_panic(expected = "ICC input stride")]
    fn apply_panics_on_input_stride_mismatch() {
        let srgb = Profile::srgb().expect("built-in sRGB");
        let xform = Transform::new(&srgb, TYPE_RGB_FLT, &srgb, TYPE_RGB_FLT, INTENT_RELATIVE, 0)
            .expect("transform");
        let mut dst = [0.0f32; 4];
        xform.apply(&[0.0; 4], 4, &mut dst, 3);
    }

    #[test]
    #[should_panic(expected = "ICC output stride")]
    fn apply_panics_on_output_stride_mismatch() {
        let srgb = Profile::srgb().expect("built-in sRGB");
        let xform = Transform::new(&srgb, TYPE_RGB_FLT, &srgb, TYPE_RGB_FLT, INTENT_RELATIVE, 0)
            .expect("transform");
        let mut dst = [0.0f32; 4];
        xform.apply(&[0.0; 3], 3, &mut dst, 4);
    }

    #[test]
    #[should_panic(expected = "ICC input stride")]
    fn apply_panics_on_wrong_input_stride_even_when_empty() {
        let srgb = Profile::srgb().expect("built-in sRGB");
        let xform = Transform::new(&srgb, TYPE_RGB_FLT, &srgb, TYPE_RGB_FLT, INTENT_RELATIVE, 0)
            .expect("transform");
        xform.apply(&[], 4, &mut [], 3);
    }

    #[test]
    #[should_panic(expected = "ICC output stride")]
    fn apply_panics_on_wrong_output_stride_even_when_empty() {
        let srgb = Profile::srgb().expect("built-in sRGB");
        let xform = Transform::new(&srgb, TYPE_RGB_FLT, &srgb, TYPE_RGB_FLT, INTENT_RELATIVE, 0)
            .expect("transform");
        xform.apply(&[], 3, &mut [], 4);
    }

    #[test]
    #[should_panic(expected = "multiple of input stride")]
    fn apply_panics_on_partial_input_pixel() {
        let srgb = Profile::srgb().expect("built-in sRGB");
        let xform = Transform::new(&srgb, TYPE_RGB_FLT, &srgb, TYPE_RGB_FLT, INTENT_RELATIVE, 0)
            .expect("transform");
        let mut dst = [0.0f32; 6];
        xform.apply(&[0.1, 0.2, 0.3, 0.4], 3, &mut dst, 3);
    }

    #[test]
    #[should_panic(expected = "ICC output buffer too small")]
    fn apply_panics_on_undersized_asymmetric_target() {
        let cmyk = Profile::from_icc(FOGRA39_ICC).expect("FOGRA39 ICC");
        let srgb = Profile::srgb().expect("built-in sRGB");
        let to_cmyk = Transform::new(
            &srgb,
            TYPE_RGB_FLT,
            &cmyk,
            TYPE_CMYK_FLT,
            INTENT_RELATIVE,
            CMS_FLAGS_NOOPTIMIZE,
        )
        .expect("sRGB -> CMYK");
        let mut dst = [0.0f32; 3]; // needs 4 floats for 1 CMYK pixel
        to_cmyk.apply(&[0.5, 0.5, 0.5], 3, &mut dst, 4);
    }
}
