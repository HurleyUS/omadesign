//! LibRaw 0.22.2 bridge for Omadesign.
//!
//! This crate is the only place the vendored LibRaw and its C++ adapter
//! (`bridge.cpp`) are compiled and called. Callers implement [`Host`] for
//! cancellation, progress and memory admission and get back an owned
//! [`Image`] whose native allocation is freed exactly once on drop (#486).

use std::{
    ffi::c_void,
    os::raw::c_char,
    panic::{AssertUnwindSafe, catch_unwind},
    ptr,
    sync::atomic::{AtomicBool, Ordering},
};

// These crates provide the statically built decompression libraries consumed by
// the C++ bridge. Referencing them retains their native link metadata.
use libz_sys as _;
use mozjpeg_sys as _;

/// Decoder output in the bridge's exact `repr(C)` layout.
/// Plain metadata fields are public; the native owner, pixel pointer, and byte
/// length stay private so safe callers cannot widen the slice returned by
/// [`Image::data`].
#[repr(C)]
pub struct Image {
    owner: *mut c_void,
    data: *const u8,
    data_size: u64,
    pub width: u32,
    pub height: u32,
    pub colors: u32,
    pub bits: u32,
    pub warnings: u32,
    pub raw_count: u32,
    pub dng_opcodes: u32,
    pub orientation: i32,
    pub iso: f32,
    pub shutter: f32,
    pub aperture: f32,
    pub focal_length: f32,
    pub camera_wb: [f32; 4],
    pub baseline_exposure: f32,
    pub timestamp: i64,
    pub make: [c_char; 64],
    pub model: [c_char; 64],
    pub lens: [c_char; 128],
    pub error: [c_char; 256],
}

// SAFETY: `Image` exclusively owns its native allocation; the bridge keeps no
// reference to it after `oma_raw_decode` returns, so moving it between
// threads is sound. Shared access only reads immutable bytes.
unsafe impl Send for Image {}
// SAFETY: see `Send`; no method mutates through `&Image`.
unsafe impl Sync for Image {}

impl Image {
    /// Construct an empty `Image` with null native handles and zeroed metadata.
    pub fn empty() -> Self {
        Self {
            owner: ptr::null_mut(),
            data: ptr::null(),
            data_size: 0,
            width: 0,
            height: 0,
            colors: 0,
            bits: 0,
            warnings: 0,
            raw_count: 0,
            dng_opcodes: 0,
            orientation: 0,
            iso: 0.0,
            shutter: 0.0,
            aperture: 0.0,
            focal_length: 0.0,
            camera_wb: [0.0; 4],
            baseline_exposure: 0.0,
            timestamp: 0,
            make: [0; 64],
            model: [0; 64],
            lens: [0; 128],
            error: [0; 256],
        }
    }

    fn with_error(message: &str) -> Self {
        let mut image = Self::empty();
        let bytes = message.as_bytes();
        let len = bytes.len().min(image.error.len() - 1);
        for (dst, &src) in image.error[..len].iter_mut().zip(&bytes[..len]) {
            *dst = src as c_char;
        }
        image
    }

    /// Return the byte length reported by the bridge for the pixel buffer.
    pub fn data_size(&self) -> u64 {
        self.data_size
    }

    /// Borrow the decoded pixel bytes.
    /// Args: none. Returns `None` when the bridge produced no buffer or its
    /// size cannot be addressed as one slice.
    pub fn data(&self) -> Option<&[u8]> {
        if self.data.is_null() {
            return None;
        }
        let len = usize::try_from(self.data_size).ok()?;
        if len > isize::MAX as usize {
            return None;
        }
        if len == 0 {
            return Some(&[]);
        }
        // SAFETY: `self.data` is non-null (and `u8` has alignment 1); `data_size`
        // is private and populated only by `oma_raw_decode` with the exact byte
        // length owned by `self.owner`; `len <= isize::MAX`; and the allocation
        // lives until `self` is dropped.
        Some(unsafe { std::slice::from_raw_parts(self.data, len) })
    }
}

impl Default for Image {
    fn default() -> Self {
        Self::empty()
    }
}

impl Drop for Image {
    fn drop(&mut self) {
        // SAFETY: The bridge returns sole ownership of this allocation, or null.
        // `Image` is never cloned or moved across the FFI boundary again.
        unsafe { oma_raw_free(self.owner) };
    }
}

/// Caller services the decoder consults while it runs.
/// The bridge may call these from its monitor thread, hence `Sync`.
pub trait Host: Sync {
    /// Returns true once the decode should stop.
    fn cancelled(&self) -> bool;
    /// Records the decoder's current stage.
    fn progress(&self, stage: u32);
    /// Admits `bytes` of native working memory. Returns false to refuse.
    fn reserve(&self, bytes: u64) -> bool;
}

/// Shared callback context passed across the C++ bridge for one decode call.
/// If any `Host` method panics, `panicked` latches so subsequent callbacks
/// fail closed without re-entering a potentially poisoned `Host`.
struct CallbackContext<'a> {
    host: &'a dyn Host,
    panicked: AtomicBool,
}

// SAFETY: Symbols are provided by the vendored LibRaw 0.22.2 + `bridge.cpp`
// static archive (`omadesign_raw`) compiled by `build.rs` with matching C ABI.
unsafe extern "C" {
    fn oma_raw_decode(
        bytes: *const u8,
        length: usize,
        image: *mut Image,
        cancelled: unsafe extern "C" fn(*const c_void) -> i32,
        context: *const c_void,
        progress: unsafe extern "C" fn(*const c_void, u32),
        reserve: unsafe extern "C" fn(*const c_void, u64) -> i32,
        memory_context: *const c_void,
        memory_limit: u64,
        sensor_only: i32,
    ) -> i32;
    fn oma_raw_free(owner: *mut c_void);
}

/// Decode untouched camera bytes synchronously.
/// Args: encoded source, caller services, native memory ceiling, and whether
/// to return the single-plane sensor data instead of demosaiced RGB.
/// Returns the bridge status (0 on success) and the image it filled; on
/// failure the image's `error` text explains why.
pub fn decode(bytes: &[u8], host: &dyn Host, memory_limit: u64, sensor_only: bool) -> (i32, Image) {
    if bytes.is_empty() {
        return (1, Image::with_error("RAW input must not be empty"));
    }
    let mut image = Image::empty();
    let ctx = CallbackContext {
        host,
        panicked: AtomicBool::new(false),
    };
    let context = (&raw const ctx).cast::<c_void>();
    // SAFETY: `bytes` is a non-empty live slice and `ctx` remains alive on the
    // stack through this synchronous decode; the bridge joins its monitor thread
    // before returning. The C++ adapter validates input/layout, catches C++
    // exceptions, and writes only within the exactly matching `repr(C)` output.
    // All Rust callbacks catch panics so nothing unwinds across FFI.
    let status = unsafe {
        oma_raw_decode(
            bytes.as_ptr(),
            bytes.len(),
            &raw mut image,
            cancelled,
            context,
            progress,
            reserve,
            context,
            memory_limit,
            i32::from(sensor_only),
        )
    };
    if ctx.panicked.load(Ordering::Acquire) {
        drop(image);
        return (1, Image::with_error("RAW decoder host callback panicked"));
    }
    (status, image)
}

unsafe extern "C" fn cancelled(context: *const c_void) -> i32 {
    if context.is_null() {
        return 1;
    }
    // SAFETY: `context` is non-null and points to the live `CallbackContext`
    // created in `decode`, which outlives `oma_raw_decode` and its joined
    // monitor thread; `CallbackContext` is `Sync`.
    let ctx = unsafe { &*context.cast::<CallbackContext<'_>>() };
    if ctx.panicked.load(Ordering::Acquire) {
        return 1;
    }
    match catch_unwind(AssertUnwindSafe(|| i32::from(ctx.host.cancelled()))) {
        Ok(value) => value,
        Err(_) => {
            ctx.panicked.store(true, Ordering::Release);
            1
        }
    }
}

unsafe extern "C" fn progress(context: *const c_void, stage: u32) {
    if context.is_null() {
        return;
    }
    // SAFETY: `context` is non-null and points to the live `CallbackContext`
    // created in `decode`, which outlives `oma_raw_decode`.
    let ctx = unsafe { &*context.cast::<CallbackContext<'_>>() };
    if ctx.panicked.load(Ordering::Acquire) {
        return;
    }
    if catch_unwind(AssertUnwindSafe(|| ctx.host.progress(stage))).is_err() {
        ctx.panicked.store(true, Ordering::Release);
    }
}

// Note: `bridge.cpp` uses POSIX error polarity for `reserve` — returning `0`
// admits memory and returning non-zero (`1`) refuses it (`if (!reserve ||
// reserve(...)) return fail(...)`). Failing closed on null context or panic
// therefore returns `1`.
unsafe extern "C" fn reserve(context: *const c_void, bytes: u64) -> i32 {
    if context.is_null() {
        return 1;
    }
    // SAFETY: `context` is non-null and points to the live `CallbackContext`
    // created in `decode`, which outlives `oma_raw_decode`.
    let ctx = unsafe { &*context.cast::<CallbackContext<'_>>() };
    if ctx.panicked.load(Ordering::Acquire) {
        return 1;
    }
    match catch_unwind(AssertUnwindSafe(|| i32::from(!ctx.host.reserve(bytes)))) {
        Ok(value) => value,
        Err(_) => {
            ctx.panicked.store(true, Ordering::Release);
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, AtomicUsize};

    const DNG: &[u8] = include_bytes!("../../../src/formats/raw/synthetic.dng");
    const TEST_MEMORY_LIMIT: u64 = 256 * 1024 * 1024;

    fn error_string(image: &Image) -> String {
        let bytes: Vec<u8> = image
            .error
            .iter()
            .take_while(|&&b| b != 0)
            .map(|&b| b.to_ne_bytes()[0])
            .collect();
        String::from_utf8_lossy(&bytes).into_owned()
    }

    struct AllowingHost {
        last_stage: AtomicU32,
        reserve_calls: AtomicUsize,
    }

    impl AllowingHost {
        fn new() -> Self {
            Self {
                last_stage: AtomicU32::new(0),
                reserve_calls: AtomicUsize::new(0),
            }
        }
    }

    impl Host for AllowingHost {
        fn cancelled(&self) -> bool {
            false
        }
        fn progress(&self, stage: u32) {
            self.last_stage.store(stage, Ordering::Relaxed);
        }
        fn reserve(&self, _bytes: u64) -> bool {
            self.reserve_calls.fetch_add(1, Ordering::Relaxed);
            true
        }
    }

    struct RefusingReserveHost;
    impl Host for RefusingReserveHost {
        fn cancelled(&self) -> bool {
            false
        }
        fn progress(&self, _stage: u32) {}
        fn reserve(&self, _bytes: u64) -> bool {
            false
        }
    }

    struct CancellingHost;
    impl Host for CancellingHost {
        fn cancelled(&self) -> bool {
            true
        }
        fn progress(&self, _stage: u32) {}
        fn reserve(&self, _bytes: u64) -> bool {
            true
        }
    }

    struct PanickingReserveHost(AtomicUsize);
    impl Host for PanickingReserveHost {
        fn cancelled(&self) -> bool {
            false
        }
        fn progress(&self, _stage: u32) {}
        fn reserve(&self, _bytes: u64) -> bool {
            self.0.fetch_add(1, Ordering::Relaxed);
            panic!("boom in reserve");
        }
    }

    struct PanickingCancelledHost(AtomicUsize);
    impl Host for PanickingCancelledHost {
        fn cancelled(&self) -> bool {
            self.0.fetch_add(1, Ordering::Relaxed);
            panic!("boom in cancelled");
        }
        fn progress(&self, _stage: u32) {}
        fn reserve(&self, _bytes: u64) -> bool {
            true
        }
    }

    struct PanickingProgressHost(AtomicUsize);
    impl Host for PanickingProgressHost {
        fn cancelled(&self) -> bool {
            false
        }
        fn progress(&self, _stage: u32) {
            self.0.fetch_add(1, Ordering::Relaxed);
            panic!("boom in progress");
        }
        fn reserve(&self, _bytes: u64) -> bool {
            true
        }
    }

    #[test]
    fn image_is_send_and_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<Image>();
    }

    #[test]
    fn rejects_empty_and_invalid_raw_bytes() {
        let host = AllowingHost::new();
        let (status, image) = decode(&[], &host, TEST_MEMORY_LIMIT, false);
        assert_ne!(status, 0);
        assert!(image.data().is_none());
        assert_eq!(image.data_size(), 0);
        assert!(error_string(&image).contains("empty"));

        let (status, image) = decode(b"not a camera raw file", &host, TEST_MEMORY_LIMIT, false);
        assert_ne!(status, 0);
        assert!(image.data().is_none());
        assert!(!error_string(&image).is_empty());
    }

    #[test]
    fn decodes_synthetic_dng_rgb_and_sensor_only() {
        let host = AllowingHost::new();
        let (status, image) = decode(DNG, &host, TEST_MEMORY_LIMIT, false);
        assert_eq!(status, 0, "error: {}", error_string(&image));
        assert_eq!((image.width, image.height, image.colors, image.bits), (64, 48, 3, 16));
        assert_eq!(image.data_size(), 64 * 48 * 3 * 2);
        assert_eq!(image.data().expect("pixel data").len(), 64 * 48 * 3 * 2);
        assert!(host.reserve_calls.load(Ordering::Relaxed) >= 1);

        let (status, sensor) = decode(DNG, &host, TEST_MEMORY_LIMIT, true);
        assert_eq!(status, 0, "error: {}", error_string(&sensor));
        assert_eq!((sensor.width, sensor.height, sensor.colors, sensor.bits), (64, 48, 1, 16));
        assert_eq!(sensor.data_size(), 64 * 48 * 2);
        assert_eq!(sensor.data().expect("sensor data").len(), 64 * 48 * 2);
    }

    #[test]
    fn non_panicking_refuse_and_cancel_hosts_fail_closed() {
        let (status, image) = decode(DNG, &RefusingReserveHost, TEST_MEMORY_LIMIT, false);
        assert_ne!(status, 0);
        assert!(image.data().is_none());
        assert!(error_string(&image).contains("memory"));

        let (status, image) = decode(DNG, &CancellingHost, TEST_MEMORY_LIMIT, false);
        assert_ne!(status, 0);
        assert!(image.data().is_none());
    }

    #[test]
    fn direct_callbacks_handle_null_normal_polarity_and_panics() {
        // SAFETY: null context is explicitly guarded by all three callbacks.
        unsafe {
            assert_eq!(cancelled(ptr::null()), 1);
            progress(ptr::null(), 42);
            assert_eq!(reserve(ptr::null(), 1024), 1);
        }

        let allowing = AllowingHost::new();
        let ctx_ok = CallbackContext {
            host: &allowing,
            panicked: AtomicBool::new(false),
        };
        let ptr_ok = (&raw const ctx_ok).cast::<c_void>();
        // SAFETY: `ctx_ok` lives for the duration of these synchronous calls.
        unsafe {
            assert_eq!(cancelled(ptr_ok), 0);
            progress(ptr_ok, 77);
            assert_eq!(allowing.last_stage.load(Ordering::Relaxed), 77);
            assert_eq!(reserve(ptr_ok, 1024), 0); // 0 == admitted
        }

        let refusing = RefusingReserveHost;
        let ctx_refuse = CallbackContext {
            host: &refusing,
            panicked: AtomicBool::new(false),
        };
        // SAFETY: `ctx_refuse` lives for the duration of this synchronous call.
        let refuse_status = unsafe { reserve((&raw const ctx_refuse).cast::<c_void>(), 1024) };
        assert_eq!(refuse_status, 1); // 1 == refused

        let cancelling = CancellingHost;
        let ctx_cancel = CallbackContext {
            host: &cancelling,
            panicked: AtomicBool::new(false),
        };
        // SAFETY: `ctx_cancel` lives for the duration of this synchronous call.
        let cancel_status = unsafe { cancelled((&raw const ctx_cancel).cast::<c_void>()) };
        assert_eq!(cancel_status, 1);

        // Panicking callbacks fail closed, latch `panicked`, and never re-enter.
        let p_reserve = PanickingReserveHost(AtomicUsize::new(0));
        let ctx_pr = CallbackContext {
            host: &p_reserve,
            panicked: AtomicBool::new(false),
        };
        let ptr_pr = (&raw const ctx_pr).cast::<c_void>();
        // SAFETY: `ctx_pr` lives for the duration of these synchronous calls.
        unsafe {
            assert_eq!(reserve(ptr_pr, 1024), 1);
            assert!(ctx_pr.panicked.load(Ordering::Acquire));
            assert_eq!(reserve(ptr_pr, 1024), 1);
            assert_eq!(cancelled(ptr_pr), 1);
        }
        assert_eq!(p_reserve.0.load(Ordering::Relaxed), 1);

        let p_cancel = PanickingCancelledHost(AtomicUsize::new(0));
        let ctx_pc = CallbackContext {
            host: &p_cancel,
            panicked: AtomicBool::new(false),
        };
        let ptr_pc = (&raw const ctx_pc).cast::<c_void>();
        // SAFETY: `ctx_pc` lives for the duration of these synchronous calls.
        unsafe {
            assert_eq!(cancelled(ptr_pc), 1);
            assert!(ctx_pc.panicked.load(Ordering::Acquire));
            assert_eq!(cancelled(ptr_pc), 1);
        }
        assert_eq!(p_cancel.0.load(Ordering::Relaxed), 1);

        let p_progress = PanickingProgressHost(AtomicUsize::new(0));
        let ctx_pp = CallbackContext {
            host: &p_progress,
            panicked: AtomicBool::new(false),
        };
        let ptr_pp = (&raw const ctx_pp).cast::<c_void>();
        // SAFETY: `ctx_pp` lives for the duration of these synchronous calls.
        unsafe {
            progress(ptr_pp, 1);
            assert!(ctx_pp.panicked.load(Ordering::Acquire));
            progress(ptr_pp, 2);
            assert_eq!(cancelled(ptr_pp), 1);
            assert_eq!(reserve(ptr_pp, 1024), 1);
        }
        assert_eq!(p_progress.0.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn end_to_end_panicking_hosts_fail_closed_without_unwinding() {
        let p_reserve = PanickingReserveHost(AtomicUsize::new(0));
        let (status, image) = decode(DNG, &p_reserve, TEST_MEMORY_LIMIT, false);
        assert_eq!(status, 1);
        assert!(image.data().is_none());
        assert!(error_string(&image).contains("panicked"));
        assert!(p_reserve.0.load(Ordering::Relaxed) >= 1);

        let p_cancel = PanickingCancelledHost(AtomicUsize::new(0));
        let (status, image) = decode(DNG, &p_cancel, TEST_MEMORY_LIMIT, false);
        assert_eq!(status, 1);
        assert!(image.data().is_none());
        assert!(error_string(&image).contains("panicked"));
        assert!(p_cancel.0.load(Ordering::Relaxed) >= 1);

        let p_progress = PanickingProgressHost(AtomicUsize::new(0));
        let (status, image) = decode(DNG, &p_progress, TEST_MEMORY_LIMIT, false);
        assert_eq!(status, 1);
        assert!(image.data().is_none());
        assert!(error_string(&image).contains("panicked"));
        assert_eq!(p_progress.0.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn image_data_edge_cases() {
        let empty = Image::default();
        assert!(empty.data().is_none());
        assert_eq!(empty.data_size(), 0);

        let null_with_size = Image {
            data_size: 16,
            ..Image::default()
        };
        assert!(null_with_size.data().is_none());

        let byte: u8 = 0xAB;
        let zero_len = Image {
            data: &raw const byte,
            data_size: 0,
            ..Image::default()
        };
        assert_eq!(zero_len.data(), Some(&[][..]));

        let over_isize = Image {
            data: &raw const byte,
            data_size: (isize::MAX as u64) + 1,
            ..Image::default()
        };
        assert!(over_isize.data().is_none());

        let max_u64 = Image {
            data: &raw const byte,
            data_size: u64::MAX,
            ..Image::default()
        };
        assert!(max_u64.data().is_none());
    }
}
