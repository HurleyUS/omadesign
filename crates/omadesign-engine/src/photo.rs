pub mod catalog;
pub mod edits;
pub mod local;
pub mod optics;
pub mod presets;
mod raw_photo;
pub mod transfer;
mod white_balance;
pub use white_balance::auto_white_balance;
pub use raw_photo::LinearImage;
pub use raw_photo::{AdmittedImage, AdmittedSamples, EncodedPhoto};

use image::ImageEncoder;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq)]
pub struct RgbaImage {
    pub w: u32,
    pub h: u32,
    pub data: Vec<u8>,
}

impl RgbaImage {
    pub fn new(w: u32, h: u32, data: Vec<u8>) -> Option<Self> {
        if w == 0 || h == 0 || data.len() != w as usize * h as usize * 4 {
            return None;
        }
        Some(Self { w, h, data })
    }

    pub fn downscaled(&self, max_edge: u32) -> RgbaImage {
        let long = self.w.max(self.h);
        if long <= max_edge {
            return self.clone();
        }
        let k = max_edge as f32 / long as f32;
        let dw = (self.w as f32 * k).round().max(1.0) as u32;
        let dh = (self.h as f32 * k).round().max(1.0) as u32;
        let mut out = vec![0u8; dw as usize * dh as usize * 4];
        let sx = self.w as f32 / dw as f32;
        let sy = self.h as f32 / dh as f32;
        out.par_chunks_mut(dw as usize * 4)
            .enumerate()
            .for_each(|(y, row)| {
                let fy = (y as f32 + 0.5) * sy;
                let y0 = (fy.floor() as u32).min(self.h - 1);
                for (x, px) in row.chunks_mut(4).enumerate() {
                    let fx = (x as f32 + 0.5) * sx;
                    let x0 = (fx.floor() as u32).min(self.w - 1);
                    let i = (y0 * self.w + x0) as usize * 4;
                    px.copy_from_slice(&self.data[i..i + 4]);
                }
            });
        RgbaImage {
            w: dw,
            h: dh,
            data: out,
        }
    }

    pub fn resized(&self, w: u32, h: u32) -> RgbaImage {
        let w = w.max(1);
        let h = h.max(1);
        if self.w == w && self.h == h {
            return self.clone();
        }
        let Some(src) = image::RgbaImage::from_raw(self.w, self.h, self.data.clone()) else {
            return self.clone();
        };
        let out = image::imageops::resize(&src, w, h, image::imageops::FilterType::Triangle);
        RgbaImage {
            w: out.width(),
            h: out.height(),
            data: out.into_raw(),
        }
    }

    pub fn encode_png(&self) -> Option<Vec<u8>> {
        let mut bytes = Vec::new();
        image::codecs::png::PngEncoder::new(&mut bytes)
            .write_image(&self.data, self.w, self.h, image::ExtendedColorType::Rgba8)
            .ok()?;
        Some(bytes)
    }
}

pub fn to_pixmap(img: &RgbaImage) -> Option<tiny_skia::Pixmap> {
    crate::color::rgba_to_pixmap(img.w, img.h, &img.data)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DevelopParams {
    pub exposure: f32,
    pub temperature: f32,
    pub tint: f32,
    pub contrast: f32,
    pub highlights: f32,
    pub shadows: f32,
    pub whites: f32,
    pub blacks: f32,
    pub clarity: f32,
    pub saturation: f32,
    pub vibrance: f32,
    pub grain: f32,
    pub vignette: f32,
    pub dehaze: f32,
    pub hue: f32,
    pub split_shadow: [f32; 3],
    pub split_highlight: [f32; 3],
    pub split_balance: f32,
    pub curve: [f32; 5],
    pub hsl: [HslBand; 8],
    pub rotate: u32,
    pub crop: Option<[f32; 4]>,
    #[serde(default, skip_serializing_if = "optics::OpticalSettings::is_default")]
    pub optics: optics::OpticalSettings,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub local_adjustments: Vec<local::LocalAdjustment>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct HslBand {
    pub hue: f32,
    pub sat: f32,
    pub luma: f32,
}

impl Default for HslBand {
    fn default() -> Self {
        Self {
            hue: 0.0,
            sat: 0.0,
            luma: 0.0,
        }
    }
}

pub const HSL_NAMES: [&str; 8] = [
    "Red", "Orange", "Yellow", "Green", "Aqua", "Blue", "Purple", "Magenta",
];

impl Default for DevelopParams {
    fn default() -> Self {
        Self {
            exposure: 0.0,
            temperature: 0.0,
            tint: 0.0,
            contrast: 1.0,
            highlights: 0.0,
            shadows: 0.0,
            whites: 0.0,
            blacks: 0.0,
            clarity: 0.0,
            saturation: 1.0,
            vibrance: 1.0,
            grain: 0.0,
            vignette: 0.0,
            dehaze: 0.0,
            hue: 0.0,
            split_shadow: [0.0, 0.0, 0.0],
            split_highlight: [0.0, 0.0, 0.0],
            split_balance: 0.0,
            curve: [0.0, 0.25, 0.5, 0.75, 1.0],
            hsl: [HslBand::default(); 8],
            rotate: 0,
            crop: None,
            optics: Default::default(),
            local_adjustments: vec![],
        }
    }
}

impl DevelopParams {
    pub fn is_default(&self) -> bool {
        self == &Self::default()
    }

    pub fn rotated_dim(&self, w: u32, h: u32) -> (u32, u32) {
        if self.rotate == 90 || self.rotate == 270 {
            (h, w)
        } else {
            (w, h)
        }
    }

    pub fn output_dim(&self, w: u32, h: u32) -> (u32, u32) {
        let (w, h) = self.rotated_dim(w, h);
        match self.crop {
            Some(crop) => (
                ((crop[2] - crop[0]) * w as f32).round().max(1.0) as u32,
                ((crop[3] - crop[1]) * h as f32).round().max(1.0) as u32,
            ),
            None => (w, h),
        }
    }
}

#[derive(Clone)]
pub struct PhotoImage {
    pub name: String,
    /// Full raster source, or a display preview when `raw` owns the linear source.
    /// Use dimensions()/render_full() for source-sized operations.
    pub full: std::sync::Arc<RgbaImage>,
    pub preview: std::sync::Arc<RgbaImage>,
    pub thumb: std::sync::Arc<RgbaImage>,
    pub develop: DevelopParams,
    pub raw: Option<std::sync::Arc<crate::formats::raw::RawImage>>,
    pub raw_preview: Option<std::sync::Arc<LinearImage>>,
    pub source: Option<std::path::PathBuf>,
    pub source_identity: Option<edits::SourceIdentity>,
    /// Keep an explicitly opened sidecar's spelling and location on subsequent saves.
    pub settings_path: Option<std::path::PathBuf>,
    pub notes: Vec<String>,
}

impl PhotoImage {
    pub fn from_full(name: String, full: RgbaImage) -> Self {
        let preview = std::sync::Arc::new(full.downscaled(1600));
        let thumb = std::sync::Arc::new(full.downscaled(192));
        Self {
            name,
            full: std::sync::Arc::new(full),
            preview,
            thumb,
            develop: DevelopParams::default(),
            raw: None,
            raw_preview: None,
            source: None,
            source_identity: None,
            settings_path: None,
            notes: vec![],
        }
    }
}

pub fn decode_bytes(bytes: &[u8]) -> Option<RgbaImage> {
    let img = image::load_from_memory(bytes).ok()?;
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    RgbaImage::new(w, h, rgba.into_raw())
}

pub fn load_file(path: &std::path::Path) -> Option<RgbaImage> {
    let bytes = std::fs::read(path).ok()?;
    decode_bytes(&bytes)
}

fn pil(x: f32) -> f32 {
    x.clamp(0.0, 1.0)
}

#[inline]
fn pixel_luma(r: f32, g: f32, b: f32) -> f32 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

pub fn develop(src: &RgbaImage, p: &DevelopParams) -> RgbaImage {
    let (w, h, data) = develop_inner::<u8>(DevelopSource::rgba(src), p);
    RgbaImage { w, h, data }
}

#[derive(Clone, Copy)]
struct DevelopSource<'a> {
    w: u32,
    h: u32,
    rgba: Option<&'a [u8]>,
    linear: Option<&'a [u16]>,
}
impl<'a> DevelopSource<'a> {
    fn rgba(image: &'a RgbaImage) -> Self {
        Self {
            w: image.w,
            h: image.h,
            rgba: Some(&image.data),
            linear: None,
        }
    }
    fn linear(w: u32, h: u32, pixels: &'a [u16]) -> Self {
        Self {
            w,
            h,
            rgba: None,
            linear: Some(pixels),
        }
    }
    fn pixel(self, index: usize) -> [f32; 4] {
        if let Some(data) = self.linear {
            let i = index * 3;
            [
                data[i] as f32 / 65535.,
                data[i + 1] as f32 / 65535.,
                data[i + 2] as f32 / 65535.,
                1.,
            ]
        } else {
            let data = self.rgba.unwrap();
            let i = index * 4;
            [
                data[i] as f32 / 255.,
                data[i + 1] as f32 / 255.,
                data[i + 2] as f32 / 255.,
                data[i + 3] as f32 / 255.,
            ]
        }
    }
    fn alpha(self, x: u32, y: u32) -> f32 {
        self.rgba.map_or(1., |data| {
            data[(y as usize * self.w as usize + x as usize) * 4 + 3] as f32 / 255.
        })
    }
}
trait OutputChannel: Copy + Default + Send + Sync {
    fn encode(value: f32) -> Self;
}
impl OutputChannel for u8 {
    fn encode(value: f32) -> Self {
        (value.clamp(0., 1.) * 255.).round() as u8
    }
}
impl OutputChannel for u16 {
    fn encode(value: f32) -> Self {
        (value.clamp(0., 1.) * 65535.).round() as u16
    }
}
impl OutputChannel for f32 {
    fn encode(value: f32) -> Self {
        value
    }
}
fn srgb_encode(linear: f32) -> f32 {
    let x = linear.clamp(0., 1.);
    if x <= 0.0031308 {
        x * 12.92
    } else {
        1.055 * x.powf(1. / 2.4) - 0.055
    }
}
fn develop_inner<T: OutputChannel>(
    src: DevelopSource<'_>,
    p: &DevelopParams,
) -> (u32, u32, Vec<T>) {
    develop_checked(src, p, &crate::ml::NoProgress).expect("photo preview allocation")
}

/// Develop admitted pixels with cancellation between bounded pieces of work.
/// Args: source, saved adjustments and progress owner. Returns straight encoded RGBA or an allocation/cancellation error.
fn develop_checked<T: OutputChannel>(
    src: DevelopSource<'_>,
    p: &DevelopParams,
    progress: &dyn crate::ml::Progress,
) -> Result<(u32, u32, Vec<T>), String> {
    develop_checked_impl(src, p, progress, p.clarity.abs() > 0.001)
}

fn develop_checked_impl<T: OutputChannel>(
    src: DevelopSource<'_>,
    p: &DevelopParams,
    progress: &dyn crate::ml::Progress,
    buffered: bool,
) -> Result<(u32, u32, Vec<T>), String> {
    progress.check()?;
    let (rw, rh) = p.rotated_dim(src.w, src.h);
    let (cw, ch) = p.output_dim(src.w, src.h);

    let n = (src.w as usize)
        .checked_mul(src.h as usize)
        .filter(|n| *n > 0)
        .ok_or("Invalid photo dimensions")?;

    let optical = p.optics.active();
    let mut opacity = if optical && buffered {
        Some(photo_buffer(n)?)
    } else {
        None
    };
    if let Some(alpha) = &mut opacity {
        alpha.par_iter_mut().enumerate().try_for_each(|(i, a)| {
            if i % 4096 == 0 {
                progress.check()?;
            }
            *a = p.optics.sample(src, i)[3];
            Ok::<_, String>(())
        })?;
    }

    let exp = 2f32.powf(p.exposure);
    let t = p.temperature.clamp(-100.0, 100.0) / 100.0;
    let ti = p.tint.clamp(-100.0, 100.0) / 100.0;
    let temp_r = 1.0 + t * 0.22 + ti * 0.08;
    let temp_g = 1.0 - t * 0.05 - ti * 0.18;
    let temp_b = 1.0 - t * 0.22 + ti * 0.08;
    let contrast = p.contrast.clamp(0.0, 2.0).max(0.0001);
    let sat = p.saturation.clamp(0.0, 2.0);
    let vib = p.vibrance.clamp(0.0, 2.0);
    let hl = p.highlights.clamp(-1.0, 1.0);
    let sh = p.shadows.clamp(-1.0, 1.0);
    let wh = p.whites.clamp(-1.0, 1.0);
    let bl = p.blacks.clamp(-1.0, 1.0);
    let adjust_hsl = p.hue.abs() > 0.001
        || p.hsl
            .iter()
            .any(|band| band.hue.abs() + band.sat.abs() + band.luma.abs() > 0.001);

    let transform =
        |i: usize| -> Result<[f32; 4], String> {
            if i.is_multiple_of(4096) {
                progress.check()?;
            }
            let [mut r, mut g, mut b, a] = if optical {
                p.optics.sample(src, i)
            } else {
                src.pixel(i)
            };

            if a > 0.0 {
                let local = p.local_adjustments.iter().any(|a| a.enabled);
                if local {
                    if src.linear.is_none() && !optical {
                        r = optics::srgb_decode(r);
                        g = optics::srgb_decode(g);
                        b = optics::srgb_decode(b);
                    }
                    let point = [
                        ((i % src.w as usize) as f32 + 0.5) / src.w as f32,
                        ((i / src.w as usize) as f32 + 0.5) / src.h as f32,
                    ];
                    for adjustment in &p.local_adjustments {
                        [r, g, b] = adjustment.apply([r, g, b], point, src.w as f32 / src.h as f32);
                    }
                }
                // RAW exposure and WB operate on scene-linear channels before the
                // display transfer curve. Original 16-bit samples remain unchanged.
                if src.linear.is_some() || optical || local {
                    r = srgb_encode(r * exp * temp_r);
                    g = srgb_encode(g * exp * temp_g);
                    b = srgb_encode(b * exp * temp_b);
                } else {
                    r = pil(r * exp * temp_r);
                    g = pil(g * exp * temp_g);
                    b = pil(b * exp * temp_b);
                }

                let l = pixel_luma(r, g, b);

                let hl_w = l * l;
                let sh_w = (1.0 - l) * (1.0 - l);
                let wh_w = l * l * l * l * l * l;
                let bl_w = (1.0 - l) * (1.0 - l) * (1.0 - l) * (1.0 - l) * (1.0 - l) * (1.0 - l);
                r = pil(r
                    * (1.0
                        + hl * 0.9 * hl_w
                        + sh * 0.9 * sh_w
                        + wh * 0.7 * wh_w
                        + bl * 0.7 * bl_w));
                g = pil(g
                    * (1.0
                        + hl * 0.9 * hl_w
                        + sh * 0.9 * sh_w
                        + wh * 0.7 * wh_w
                        + bl * 0.7 * bl_w));
                b = pil(b
                    * (1.0
                        + hl * 0.9 * hl_w
                        + sh * 0.9 * sh_w
                        + wh * 0.7 * wh_w
                        + bl * 0.7 * bl_w));

                r = pil((r - 0.5) * contrast + 0.5);
                g = pil((g - 0.5) * contrast + 0.5);
                b = pil((b - 0.5) * contrast + 0.5);

                let ln = pixel_luma(r, g, b);
                let total_sat =
                    sat * (1.0 + (vib - 1.0) * (1.0 - (r.max(g).max(b) - r.min(g).min(b))));
                let s = total_sat;
                r = pil(ln + (r - ln) * s);
                g = pil(ln + (g - ln) * s);
                b = pil(ln + (b - ln) * s);

                if p.dehaze.abs() > 0.001 {
                    let l = pixel_luma(r, g, b);
                    let haze = (l - r.min(g).min(b)).max(0.0);
                    let k = p.dehaze.clamp(-1.0, 1.0);
                    r = pil(r - haze * k * 0.85);
                    g = pil(g - haze * k * 0.85);
                    b = pil(b - haze * k * 0.85);
                }

                if adjust_hsl {
                    let (mut h, mut s, mut l) = rgb_to_hsl(r, g, b);
                    h = (h + p.hue / 360.0).rem_euclid(1.0);
                    let band = hsl_band(h);
                    let hb = p.hsl[band];
                    h = (h + hb.hue / 360.0).rem_euclid(1.0);
                    s = pil(s * (1.0 + hb.sat));
                    l = pil(l * (1.0 + hb.luma));
                    let (nr, ng, nb) = hsl_to_rgb(h, s, l);
                    r = nr;
                    g = ng;
                    b = nb;
                }

                let l = pixel_luma(r, g, b);
                let bal = p.split_balance.clamp(-1.0, 1.0);
                let sh_w = ((1.0 - l) * (1.0 - bal * 0.5)).clamp(0.0, 1.0);
                let hi_w = (l * (1.0 + bal * 0.5)).clamp(0.0, 1.0);
                r = pil(r + p.split_shadow[0] * sh_w + p.split_highlight[0] * hi_w);
                g = pil(g + p.split_shadow[1] * sh_w + p.split_highlight[1] * hi_w);
                b = pil(b + p.split_shadow[2] * sh_w + p.split_highlight[2] * hi_w);

                r = eval_curve(r, &p.curve);
                g = eval_curve(g, &p.curve);
                b = eval_curve(b, &p.curve);
            }

            Ok([r, g, b, a])
        };
    let mut col = if buffered {
        let mut col = photo_buffer(n.checked_mul(3).ok_or("Photo dimensions overflow")?)?;
        col.par_chunks_mut(3)
            .enumerate()
            .try_for_each(|(i, pixel)| {
                pixel.copy_from_slice(&transform(i)?[..3]);
                Ok::<_, String>(())
            })?;
        Some(col)
    } else {
        None
    };

    if p.clarity.abs() > 0.001 {
        let col = col
            .as_mut()
            .ok_or("Clarity needs its admitted neighborhood buffer")?;
        let mut lum: Vec<f32> = photo_buffer(n)?;
        lum.par_iter_mut()
            .zip(col.par_chunks(3))
            .enumerate()
            .try_for_each(|(i, (out, px))| {
                if i % 4096 == 0 {
                    progress.check()?;
                }
                *out = pixel_luma(px[0], px[1], px[2]);
                Ok::<_, String>(())
            })?;
        let radius = ((src.w.min(src.h)) as f32 / 260.0).clamp(2.0, 10.0) as usize;
        let bl = box_blur_checked(&lum, src.w as usize, src.h as usize, radius, progress)?;
        let c = (p.clarity.clamp(-1.0, 1.0) * 3.0) / (1.0 + radius as f32 * 0.5);
        col.par_chunks_mut(3).enumerate().try_for_each(|(i, px)| {
            if i % 4096 == 0 {
                progress.check()?;
            }
            let l = lum[i];
            let delta = (l - bl[i]) * c;
            let nl = pil(l + delta);
            if l > 0.0001 {
                let f = nl / l;
                px[0] = pil(px[0] * f);
                px[1] = pil(px[1] * f);
                px[2] = pil(px[2] * f);
            }
            Ok::<_, String>(())
        })?;
    }

    let grain = p.grain.clamp(0.0, 1.0);
    let vign = p.vignette.clamp(-1.0, 1.0);

    let count = (cw as usize)
        .checked_mul(ch as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or("Photo output dimensions overflow")?;
    let mut out = photo_buffer(count)?;
    out.par_chunks_mut(cw as usize * 4)
        .enumerate()
        .try_for_each(|(y, row)| {
            progress.check()?;
            for (x, px) in row.chunks_mut(4).enumerate() {
                let sw = src.w as f64;
                let sh = src.h as f64;
                let mut sx = x as f64 + 0.5;
                let mut sy = y as f64 + 0.5;

                if let Some(c) = &p.crop {
                    let (cwf, chf) = (cw as f64, ch as f64);
                    sx = c[0] as f64 * rw as f64
                        + ((x as f64 + 0.5) / cwf) * (c[2] - c[0]) as f64 * rw as f64;
                    sy = c[1] as f64 * rh as f64
                        + ((y as f64 + 0.5) / chf) * (c[3] - c[1]) as f64 * rh as f64;
                }

                let (mut ux, mut uy) = (sx, sy);
                match p.rotate {
                    90 => {
                        let t = ux;
                        ux = uy;
                        uy = sh - t;
                    }
                    180 => {
                        ux = sw - ux;
                        uy = sh - uy;
                    }
                    270 => {
                        let t = ux;
                        ux = sw - uy;
                        uy = t;
                    }
                    _ => {}
                }

                let ix = (ux - 0.5).round() as i64;
                let iy = (uy - 0.5).round() as i64;
                if ix < 0 || iy < 0 || (ix as u32) >= src.w || (iy as u32) >= src.h {
                    continue;
                }
                let sxr = ix as usize;
                let syr = iy as usize;
                let si = (syr * src.w as usize + sxr) * 3;
                let [mut r, mut g, mut b, a] = if let Some(col) = &col {
                    let a = opacity.as_ref().map_or_else(
                        || src.alpha(sxr as u32, syr as u32),
                        |alpha| alpha[syr * src.w as usize + sxr],
                    );
                    [col[si], col[si + 1], col[si + 2], a]
                } else {
                    transform(si / 3)?
                };

                if vign.abs() > 0.001 {
                    let nx = (x as f32 / cw as f32 - 0.5) * 2.0;
                    let ny = (y as f32 / ch as f32 - 0.5) * 2.0;
                    let d = (nx * nx + ny * ny) * 0.7;
                    if vign > 0.0 {
                        let f = 1.0 - vign * d * 0.85;
                        r = pil(r * f);
                        g = pil(g * f);
                        b = pil(b * f);
                    } else {
                        let f = -vign * d * 0.85;
                        r = pil(r + (1.0 - r) * f);
                        g = pil(g + (1.0 - g) * f);
                        b = pil(b + (1.0 - b) * f);
                    }
                }
                if grain > 0.001 {
                    let oi = y * cw as usize + x;
                    let mut z = (oi as u32).wrapping_mul(747796405).wrapping_add(2891336453);
                    z = (z ^ (z >> 13)).wrapping_mul(1274126177);
                    let gv = ((z >> 24) as f64 / 255.0) as f32 * 2.0 - 1.0;
                    let band = grain * 0.10 + grain * grain * 0.10;
                    r = pil(r + gv * band);
                    g = pil(g + gv * band);
                    b = pil(b + gv * band);
                }

                px[0] = T::encode(r);
                px[1] = T::encode(g);
                px[2] = T::encode(b);
                px[3] = T::encode(a);
            }
            Ok::<_, String>(())
        })?;

    progress.check()?;
    Ok((cw, ch, out))
}

fn photo_buffer<T: Default + Clone>(count: usize) -> Result<Vec<T>, String> {
    let mut values = Vec::new();
    values
        .try_reserve_exact(count)
        .map_err(|_| "Not enough memory to develop this photo")?;
    values.resize(count, T::default());
    Ok(values)
}

fn rgb_to_hsl(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) * 0.5;
    let d = max - min;
    if d < 1e-6 {
        return (0.0, 0.0, l);
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs());
    let h = if max == r {
        ((g - b) / d).rem_euclid(6.0) / 6.0
    } else if max == g {
        (((b - r) / d) + 2.0) / 6.0
    } else {
        (((r - g) / d) + 4.0) / 6.0
    };
    (h, s.clamp(0.0, 1.0), l)
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> (f32, f32, f32) {
    let a = s * l.min(1.0 - l);
    let f = |n: f32| {
        let k = (n + h * 12.0) % 12.0;
        l - a * ((k - 3.0).min(9.0 - k).clamp(-1.0, 1.0))
    };
    (f(0.0), f(8.0), f(4.0))
}

fn hsl_band(h: f32) -> usize {
    // 8 slices starting at red (0)
    ((h.rem_euclid(1.0) * 8.0).floor() as usize).min(7)
}

fn eval_curve(x: f32, pts: &[f32; 5]) -> f32 {
    let x = x.clamp(0.0, 1.0);
    let t = x * 4.0;
    let i = t.floor() as usize;
    let f = t - i as f32;
    let a = pts[i.min(4)];
    let b = pts[(i + 1).min(4)];
    pil(a + (b - a) * f)
}

#[cfg(test)]
fn box_blur(lum: &[f32], w: usize, h: usize, radius: usize) -> Vec<f32> {
    box_blur_checked(lum, w, h, radius, &crate::ml::NoProgress).expect("photo preview allocation")
}
fn box_blur_checked(
    lum: &[f32],
    w: usize,
    h: usize,
    radius: usize,
    progress: &dyn crate::ml::Progress,
) -> Result<Vec<f32>, String> {
    let win = radius * 2 + 1;
    let mut horiz = photo_buffer(w.checked_mul(h).ok_or("Photo dimensions overflow")?)?;
    horiz
        .par_chunks_mut(w)
        .enumerate()
        .try_for_each(|(y, row)| {
            progress.check()?;
            let source = &lum[y * w..(y + 1) * w];
            let mut sum = source[0] * radius as f32;
            for x in 0..=radius {
                sum += source[x.min(w - 1)];
            }
            for (x, pixel) in row.iter_mut().enumerate() {
                *pixel = sum / win as f32;
                sum -= source[x.saturating_sub(radius)];
                sum += source[(x + radius + 1).min(w - 1)];
            }
            Ok::<_, String>(())
        })?;

    let mut vert = photo_buffer(w * h)?;
    // Each strip owns complete output rows; vertical sums stay contiguous in memory.
    const STRIP_ROWS: usize = 64;
    vert.par_chunks_mut(w * STRIP_ROWS)
        .enumerate()
        .try_for_each(|(strip_index, strip)| {
            progress.check()?;
            let start_y = strip_index * STRIP_ROWS;
            let mut sums: Vec<f32> = photo_buffer(w)?;
            for offset in 0..win {
                let y = (start_y + offset).saturating_sub(radius).min(h - 1);
                for (sum, value) in sums.iter_mut().zip(&horiz[y * w..(y + 1) * w]) {
                    *sum += value;
                }
            }
            for (offset, row) in strip.chunks_exact_mut(w).enumerate() {
                progress.check()?;
                let y = start_y + offset;
                let remove = y.saturating_sub(radius) * w;
                let add = (y + radius + 1).min(h - 1) * w;
                for (x, (pixel, sum)) in row.iter_mut().zip(&mut sums).enumerate() {
                    *pixel = *sum / win as f32;
                    *sum += horiz[add + x] - horiz[remove + x];
                }
            }
            Ok::<_, String>(())
        })?;
    Ok(vert)
}

#[derive(Clone, Copy)]
pub struct Histogram {
    pub bins: [u32; 256],
    pub max: u32,
}

impl Default for Histogram {
    fn default() -> Self {
        Histogram {
            bins: [0; 256],
            max: 1,
        }
    }
}

pub fn histograms(img: &RgbaImage) -> [Histogram; 4] {
    let mut bins = [[0u32; 256]; 4];
    for px in img.data.as_chunks::<4>().0 {
        let l = (0.2126 * px[0] as f32 + 0.7152 * px[1] as f32 + 0.0722 * px[2] as f32) as usize;
        bins[0][px[0] as usize] += 1;
        bins[1][px[1] as usize] += 1;
        bins[2][px[2] as usize] += 1;
        bins[3][l.min(255)] += 1;
    }
    let mut out = [Histogram {
        bins: [0; 256],
        max: 1,
    }; 4];
    for (i, h) in out.iter_mut().enumerate() {
        h.bins = bins[i];
        h.max = bins[i].iter().copied().max().unwrap_or(1).max(1);
    }
    out
}

pub fn auto_tone(p: &mut DevelopParams, img: &RgbaImage) {
    let mut bins = [0usize; 256];
    let mut count = 0;
    for px in img.data.as_chunks::<4>().0.iter().step_by(4) {
        let luma = pixel_luma(px[0] as f32, px[1] as f32, px[2] as f32) as usize;
        bins[luma.min(255)] += 1;
        count += 1;
    }
    if count == 0 {
        return;
    }
    let percentile = |fraction: f32| {
        let rank = ((count as f32 * fraction).floor() as usize).min(count - 1);
        let mut cumulative = 0;
        for (value, samples) in bins.iter().enumerate() {
            cumulative += samples;
            if cumulative > rank {
                return value as f32 / 255.0;
            }
        }
        1.0
    };
    let lo = percentile(0.01);
    let hi = percentile(0.99);
    p.exposure = (0.5 / ((lo + hi) * 0.5).max(0.01)).log2();
    // Keep the stored values inside the slider, sidecar and render range
    // (-1..=1) so the panel never rewrites them outside history.
    p.blacks = (-lo * 4.0).clamp(-1.0, 1.0);
    p.whites = ((1.0 - hi) * 4.0).clamp(-1.0, 1.0);
}

fn hash01(x: u32, y: u32) -> f32 {
    let h = x
        .wrapping_mul(374761393)
        .wrapping_add(y.wrapping_mul(668265263));
    let h = (h ^ (h >> 13)).wrapping_mul(1274126177);
    ((h >> 24) as f32) / 255.0
}

#[inline]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn value_noise(x: f32, y: f32) -> f32 {
    let xi = x.floor() as u32;
    let yi = y.floor() as u32;
    let fx = x - x.floor();
    let fy = y - y.floor();
    let sx = fx * fx * (3.0 - 2.0 * fx);
    let sy = fy * fy * (3.0 - 2.0 * fy);
    let a = hash01(xi, yi);
    let b = hash01(xi + 1, yi);
    let c = hash01(xi, yi + 1);
    let d = hash01(xi + 1, yi + 1);
    lerp(lerp(a, b, sx), lerp(c, d, sx), sy)
}

fn fbm(x: f32, y: f32, octaves: u32) -> f32 {
    let mut v = 0.0;
    let mut amp = 0.5;
    let mut freq = 1.0;
    let mut total = 0.0;
    for _ in 0..octaves {
        v += amp * value_noise(x * freq, y * freq);
        total += amp;
        amp *= 0.5;
        freq *= 2.1;
    }
    v / total
}

fn sample_dawn() -> RgbaImage {
    let (w, h) = (1920u32, 1080u32);
    let mut data = vec![0u8; w as usize * h as usize * 4];
    let horizon = 0.62_f32;
    for (i, px) in data.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let x = (i % w as usize) as f32;
        let y = (i / w as usize) as f32;
        let nx = x / w as f32;
        let ny = y / h as f32;

        let mut r;
        let mut g;
        let mut b;
        let a = 255u8;

        let sun_cx = 0.72_f32;
        let sun_cy = 0.52_f32;
        let sd = ((nx - sun_cx).powi(2) + (ny - sun_cy).powi(2)).sqrt();

        if ny < horizon {
            let t = ny / horizon;
            let sy = t.powi(4);
            r = lerp(0.12, 1.0, (1.0 - t).powi(2));
            g = lerp(0.10, 0.62, 1.0 - t * 1.5);
            b = lerp(0.34, 0.35, 1.0 - t);
            r *= 2.0; // warm band
            let glow = (-sd * 9.0).exp();
            r += glow * 0.9;
            g += glow * 0.55;
            b += glow * 0.18;
            let stars = fbm(nx * 40.0, ny * 40.0, 3);
            let star_strength = (1.0 - sy).max(0.0);
            if stars > 0.72 && t > 0.55 {
                let s = (stars - 0.72) / 0.28 * star_strength * 0.9;
                r += s * 0.7;
                g += s * 0.8;
                b += s;
            }
        } else {
            let ridge = fbm(nx * 6.0, 100.0, 4);
            let mline = horizon + ridge * 0.33;
            let haze = (ny - horizon).clamp(0.0, 0.06) / 0.06;
            if ny < mline + (nx - 0.0).abs() * 0.0 {
                r = 0.15 + haze * 0.5;
                g = 0.08 + haze * 0.33;
                b = 0.06 + haze * 0.18;
            } else {
                let mt = ((ny - mline) / (1.0 - mline)).clamp(0.0, 1.0);
                r = lerp(0.10, 0.03, mt) + hash01((nx * 400.0) as u32, (ny * 400.0) as u32) * 0.02;
                g = lerp(0.06, 0.025, mt)
                    + hash01((nx * 400.0) as u32, (ny * 400.0) as u32) * 0.015;
                b = lerp(0.05, 0.02, mt) + hash01((nx * 400.0) as u32, (ny * 400.0) as u32) * 0.015;
            }
        }

        px[0] = (r.clamp(0.0, 1.0) * 255.0) as u8;
        px[1] = (g.clamp(0.0, 1.0) * 255.0) as u8;
        px[2] = (b.clamp(0.0, 1.0) * 255.0) as u8;
        px[3] = a;
    }
    RgbaImage { w, h, data }
}

fn sample_quiet() -> RgbaImage {
    let (w, h) = (1600u32, 1100u32);
    let mut data = vec![0u8; w as usize * h as usize * 4];
    let cx = w as f32 * 0.5;
    let cy = h as f32 * 0.45;
    for (i, px) in data.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let x = (i % w as usize) as f32;
        let y = (i / w as usize) as f32;
        let nx = x / w as f32;
        let ny = y / h as f32;
        let n = fbm(nx * 30.0, ny * 30.0, 3);
        let mut r = 0.05 + n * 0.04;
        let mut g = 0.05 + n * 0.04;
        let mut b = 0.07 + n * 0.05;

        let d = ((x - cx).powi(2) + (y - cy).powi(2)).sqrt();
        let body = (-d / 320.0).exp();
        let n2 = fbm(nx * 8.0 + 5.0, ny * 8.0, 3);
        r += body * lerp(0.72, 0.85, n2);
        g += body * lerp(0.55, 0.66, n2);
        b += body * lerp(0.48, 0.56, n2);

        let hx = w as f32 * 0.24;
        let hy = h as f32 * 0.28;
        let d2 = ((x - hx).powi(2) + (y - hy).powi(2)).sqrt();
        let glow = (-d2 / 90.0).exp();
        b += glow * 0.55;
        g += glow * 0.35;

        let gx = w as f32 * 0.82;
        let gy = h as f32 * 0.70;
        let d3 = ((x - gx).powi(2) + (y - gy).powi(2)).sqrt();
        let glow2 = (-d3 / 120.0).exp();
        r += glow2 * 0.6;
        g += glow2 * 0.3;

        let vig = (((nx * 2.0 - 1.0).powi(2) + (ny * 2.0 - 1.0).powi(2)) * 0.55).min(1.0);
        let f = 1.0 - vig * 0.35;
        r *= f;
        g *= f;
        b *= f;

        let g3 = fbm(nx * 700.0, ny * 700.0, 2);
        let grain = (g3 - 0.5) * 0.012;
        r += grain;
        g += grain;
        b += grain;

        px[0] = (r.clamp(0.0, 1.0) * 255.0) as u8;
        px[1] = (g.clamp(0.0, 1.0) * 255.0) as u8;
        px[2] = (b.clamp(0.0, 1.0) * 255.0) as u8;
        px[3] = 255;
    }
    RgbaImage { w, h, data }
}

fn sample_testchart() -> RgbaImage {
    let (w, h) = (1800u32, 1200u32);
    let mut data = vec![0u8; w as usize * h as usize * 4];
    let bands = 8;
    let band_h = h / bands;
    for (i, px) in data.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let x = (i % w as usize) as f32;
        let y = (i / w as usize) as f32;
        let nx = x / w as f32;
        let band = (y / band_h as f32).min(bands as f32 - 1.0) as u32;
        let hue = band as f32 / (bands - 1) as f32;
        let (mut r, mut g, mut b) = (0.0, 0.0, 0.0);
        let hi = (hue * 6.0) as u32 % 6;
        let hf = hue * 6.0 - (hi as f32);
        let l2 = 0.5;
        let s = 0.85;
        match hi % 6 {
            0 => {
                r = l2;
                g = lerp(0.0, 1.0, hf);
            }
            1 => {
                g = l2;
                r = lerp(1.0, 0.0, hf);
            }
            2 => {
                g = l2;
                b = lerp(0.0, 1.0, hf);
            }
            3 => {
                b = l2;
                g = lerp(1.0, 0.0, hf);
            }
            4 => {
                b = l2;
                r = lerp(0.0, 1.0, hf);
            }
            _ => {
                r = l2;
                b = lerp(1.0, 0.0, hf);
            }
        }
        let deskew = r * 0.299 + g * 0.587 + b * 0.114;
        r = (deskew + (r - deskew) * s).clamp(0.0, 1.0) * (0.35 + 0.65 * nx);
        g = (deskew + (g - deskew) * s).clamp(0.0, 1.0) * (0.35 + 0.65 * nx);
        b = (deskew + (b - deskew) * s).clamp(0.0, 1.0) * (0.35 + 0.65 * nx);

        px[0] = (r * 255.0) as u8;
        px[1] = (g * 255.0) as u8;
        px[2] = (b * 255.0) as u8;
        px[3] = 255;
    }
    RgbaImage { w, h, data }
}

pub fn sample_photo(kind: usize) -> (String, RgbaImage) {
    match kind {
        0 => ("Dawn Over Range.jpg".to_string(), sample_dawn()),
        1 => ("Quiet Portrait.jpg".to_string(), sample_quiet()),
        _ => ("Test Chart.png".to_string(), sample_testchart()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn point_development_matches_buffered_color_with_optics_masks_and_framing() {
        let (w, h) = (53, 37);
        let linear: Vec<u16> = (0..w * h * 3).map(|n| (n * 193 % 65536) as u16).collect();
        let rgba: Vec<u8> = (0..w * h * 4).map(|n| (n * 53 % 256) as u8).collect();
        let raster = RgbaImage { w, h, data: rgba };
        let mut params = DevelopParams {
            exposure: 0.625,
            temperature: -17.,
            tint: 12.,
            contrast: 1.13,
            highlights: -0.25,
            shadows: 0.3,
            whites: 0.2,
            blacks: -0.1,
            saturation: 1.2,
            vibrance: 1.15,
            hue: 17.,
            grain: 0.15,
            vignette: 0.27,
            dehaze: 0.17,
            split_shadow: [0.01, -0.02, 0.005],
            split_highlight: [0.03, 0.02, -0.015],
            curve: [0., 0.22, 0.53, 0.77, 1.],
            ..Default::default()
        };
        params.hsl[3] = HslBand {
            hue: 12.,
            sat: -0.1,
            luma: 0.04,
        };
        params.local_adjustments.push(local::LocalAdjustment {
            exposure: 0.5,
            ..Default::default()
        });
        for optical in [false, true] {
            params.optics.profile.distortion[0] = if optical { 0.08 } else { 0. };
            params.optics.profile.chromatic_aberration =
                if optical { [0.012, -0.008] } else { [0.; 2] };
            for rotation in [0, 90, 180, 270] {
                params.rotate = rotation;
                params.crop = Some([0.07, 0.11, 0.83, 0.91]);
                for source in [
                    DevelopSource::linear(w, h, &linear),
                    DevelopSource::rgba(&raster),
                ] {
                    let streamed =
                        develop_checked::<f32>(source, &params, &crate::ml::NoProgress).unwrap();
                    let buffered =
                        develop_checked_impl::<f32>(source, &params, &crate::ml::NoProgress, true)
                            .unwrap();
                    assert_eq!(streamed, buffered, "point-color ordering/alpha changed");
                }
            }
        }
    }

    fn gray_rgba(v: u8, w: u32, h: u32) -> RgbaImage {
        let mut data = vec![0u8; w as usize * h as usize * 4];
        for px in data.as_chunks_mut::<4>().0 {
            px.copy_from_slice(&[v, v, v, 255]);
        }
        RgbaImage { w, h, data }
    }

    #[test]
    fn live_thumbnails_apply_raster_and_linear_raw_edits_and_framing() {
        let raster = PhotoImage::from_full("Raster".into(), gray_rgba(64, 80, 40));
        let raw = PhotoImage::from_raw(
            "RAW".into(),
            crate::formats::raw::RawImage {
                width: 80,
                height: 40,
                pixels: [4096, 4096, 4096].repeat(80 * 40).into(),
                memory: None,
                metadata: crate::formats::raw::RawMetadata {
                    baseline_exposure: 0.5,
                    ..Default::default()
                },
                warnings: vec![],
            },
        )
        .unwrap();
        for mut image in [raster, raw] {
            let before = image.render_thumbnail(80).unwrap();
            assert_eq!(before, image.render_preview().unwrap());
            image.develop.exposure = 1.0;
            image.develop.rotate = 90;
            image.develop.crop = Some([0.0, 0.0, 1.0, 0.5]);
            let after = image.render_thumbnail(40).unwrap();
            assert_eq!((after.w, after.h), (20, 20));
            assert!(after.data[0] > before.data[0]);
        }
    }

    #[test]
    fn develop_preserves_dimensions_and_alpha() {
        let img = RgbaImage::new(
            2,
            2,
            vec![
                255, 0, 0, 255, 0, 255, 0, 128, 0, 0, 255, 64, 200, 100, 50, 0,
            ],
        )
        .unwrap();
        let out = develop(&img, &DevelopParams::default());
        assert_eq!((out.w, out.h), (img.w, img.h));
        assert_eq!(out.data.len(), img.data.len());
        assert!(
            img.data
                .as_chunks::<4>().0.iter()
                .zip(out.data.as_chunks::<4>().0)
                .all(|(src, dst)| src[3] == dst[3])
        );
    }

    #[test]
    fn transparent_image_encodes_straight_rgba_and_renders_premultiplied() {
        let img = RgbaImage::new(2, 1, vec![255, 0, 0, 128, 0, 0, 255, 64]).unwrap();
        assert_eq!(
            to_pixmap(&img).unwrap().data(),
            &[128, 0, 0, 128, 0, 0, 64, 64]
        );
        let decoded = decode_bytes(&img.encode_png().unwrap()).unwrap();
        assert_eq!(decoded, img);
    }

    #[test]
    fn develop_rotation_swaps_dimensions() {
        let img = gray_rgba(128, 80, 50);
        let mut p = DevelopParams {
            rotate: 90,
            ..Default::default()
        };
        let out = develop(&img, &p);
        assert_eq!((out.w, out.h), (50, 80));
        p.rotate = 0;
        p.crop = Some([0.0, 0.0, 0.5, 1.0]);
        let out = develop(&img, &p);
        assert_eq!((out.w, out.h), (40, 50));
    }

    #[test]
    fn exposure_brightens_output() {
        let img = gray_rgba(64, 64, 64);
        let mut p = DevelopParams::default();
        let base = develop(&img, &p);
        p.exposure = 2.0;
        let lit = develop(&img, &p);
        let bmean = |im: &RgbaImage| {
            im.data.as_chunks::<4>().0.iter().map(|px| px[0] as u32).sum::<u32>() / (im.data.len() / 4) as u32
        };
        assert!(bmean(&lit) > bmean(&base));
    }

    #[test]
    fn clarity_blur_matches_clamped_box_on_non_square_images() {
        for (w, h) in [(3, 5), (5, 3)] {
            let source: Vec<_> = (0..w * h).map(|i| i as f32).collect();
            let blurred = box_blur(&source, w, h, 2);
            for y in 0..h {
                for x in 0..w {
                    let mut expected = 0.0;
                    for dy in -2..=2 {
                        for dx in -2..=2 {
                            let sx = (x as isize + dx).clamp(0, w as isize - 1) as usize;
                            let sy = (y as isize + dy).clamp(0, h as isize - 1) as usize;
                            expected += source[sy * w + sx] / 25.0;
                        }
                    }
                    assert!((blurred[y * w + x] - expected).abs() < 0.0001);
                }
            }
        }
    }

    #[test]
    fn histogram_contains_every_pixel() {
        let img = gray_rgba(128, 8, 5);
        for histogram in histograms(&img) {
            assert_eq!(histogram.bins.iter().sum::<u32>(), 40);
            assert_eq!(histogram.bins[128], 40);
            assert_eq!(histogram.max, 40);
        }
    }

    #[test]
    fn auto_tone_handles_single_pixel_and_empty_images() {
        let mut params = DevelopParams::default();
        let empty = RgbaImage {
            w: 0,
            h: 0,
            data: Vec::new(),
        };
        auto_tone(&mut params, &empty);
        assert_eq!(params, DevelopParams::default());

        let img = gray_rgba(64, 1, 1);
        auto_tone(&mut params, &img);
        assert!((params.exposure - (127.5_f32 / 64.0).log2()).abs() < 0.0001);
        assert!((params.blacks + (64.0_f32 / 255.0 * 4.0).min(1.0)).abs() < 0.0001);
        assert!((params.whites - (191.0_f32 / 255.0 * 4.0).min(1.0)).abs() < 0.0001);
        assert!(crate::photo::edits::validate(&params).is_ok());
    }

    #[test]
    fn downscaled_preserves_aspect_ratio_and_pixel_values() {
        let img = gray_rgba(128, 64, 32);
        let small = img.downscaled(16);
        assert_eq!((small.w, small.h), (16, 8));
        assert!(
            small
                .data
                .as_chunks::<4>().0.iter()
                .all(|px| *px == [128, 128, 128, 255])
        );
        assert_eq!(img.downscaled(128), img);
    }
}
