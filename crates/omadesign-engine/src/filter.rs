//! SVG filter effects on a layer. Rasterised for the canvas, emitted as `<filter>` on export.

use crate::color::{Blend, Rgba};
#[cfg(feature = "test-support")]
#[doc(hidden)]
pub mod appearance;
#[cfg(not(feature = "test-support"))]
mod appearance;
pub use appearance::*;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use tiny_skia::Pixmap;

#[path = "glass.rs"]
mod glass;
pub use glass::AppleGlass;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FilterStack {
    /// Old projects retain their original combined-content filter semantics.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub legacy_composite: bool,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub items: Vec<Fx>,
}

fn default_true() -> bool {
    true
}

impl Default for FilterStack {
    fn default() -> Self {
        Self {
            enabled: true,
            legacy_composite: false,
            items: vec![],
        }
    }
}

impl FilterStack {
    pub fn is_empty(&self) -> bool {
        !self.enabled || self.items.is_empty()
    }

    pub fn active(&self) -> bool {
        self.enabled && !self.items.is_empty()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Fx {
    Blur {
        std: f32,
    },
    Shadow {
        #[serde(default)]
        blend: Blend,
        #[serde(default = "one")]
        opacity: f32,
        #[serde(default = "default_true")]
        knockout: bool,
        #[serde(default)]
        spread: f32,
        dx: f32,
        dy: f32,
        blur: f32,
        color: Rgba,
    },
    InnerShadow {
        #[serde(default)]
        blend: Blend,
        #[serde(default = "one")]
        opacity: f32,
        #[serde(default)]
        choke: f32,
        dx: f32,
        dy: f32,
        blur: f32,
        color: Rgba,
    },
    OuterGlow {
        blur: f32,
        #[serde(default)]
        spread: f32,
        color: Rgba,
        #[serde(default)]
        blend: Blend,
        #[serde(default = "one")]
        opacity: f32,
    },
    InnerGlow {
        blur: f32,
        #[serde(default)]
        choke: f32,
        color: Rgba,
        #[serde(default)]
        blend: Blend,
        #[serde(default = "one")]
        opacity: f32,
        #[serde(default)]
        source: GlowSource,
    },
    ColorOverlay {
        color: Rgba,
        #[serde(default)]
        blend: Blend,
        #[serde(default = "one")]
        opacity: f32,
    },
    Offset {
        dx: f32,
        dy: f32,
    },
    Morphology {
        erode: bool,
        radius: f32,
    },
    Saturate {
        amount: f32,
    },
    HueRotate {
        degrees: f32,
    },
    Brightness {
        amount: f32,
    },
    Contrast {
        amount: f32,
    },
    Invert {
        amount: f32,
    },
    ColorMatrix {
        values: [f32; 20],
    },
    Turbulence {
        fractal: bool,
        base: f32,
        octaves: u32,
        seed: u32,
    },
    Displacement {
        scale: f32,
        x_ch: u8,
        y_ch: u8,
    },
    /// Liquid glass lens. See [`AppleGlass`].
    AppleGlass(AppleGlass),
}

fn one() -> f32 {
    1.0
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum GlowSource {
    #[default]
    Edge,
    Center,
}
/// Factory entry in the effect catalog (`(display_name, default_constructor)`).
pub type FxCatalogEntry = (&'static str, fn() -> Fx);

impl Fx {
    pub fn name(&self) -> &'static str {
        match self {
            Fx::Blur { .. } => "Gaussian blur",
            Fx::Shadow { .. } => "Drop shadow",
            Fx::InnerShadow { .. } => "Inner shadow",
            Fx::OuterGlow { .. } => "Outer glow",
            Fx::InnerGlow { .. } => "Inner glow",
            Fx::ColorOverlay { .. } => "Color overlay",
            Fx::Offset { .. } => "Offset",
            Fx::Morphology { erode: true, .. } => "Erode",
            Fx::Morphology { .. } => "Dilate",
            Fx::Saturate { .. } => "Saturate",
            Fx::HueRotate { .. } => "Hue rotate",
            Fx::Brightness { .. } => "Brightness",
            Fx::Contrast { .. } => "Contrast",
            Fx::Invert { .. } => "Invert",
            Fx::ColorMatrix { .. } => "Color matrix",
            Fx::Turbulence { .. } => "Turbulence",
            Fx::Displacement { .. } => "Displacement",
            Fx::AppleGlass(_) => "Apple glass",
        }
    }

    pub fn catalog() -> &'static [FxCatalogEntry] {
        &[
            ("Gaussian blur", || Fx::Blur { std: 8.0 }),
            ("Drop shadow", || Fx::Shadow {
                blend: crate::color::Blend::Normal,
                opacity: 1.,
                knockout: true,
                spread: 0.,
                dx: 6.0,
                dy: 8.0,
                blur: 10.0,
                color: Rgba::new(0, 0, 0, 160),
            }),
            ("Inner shadow", || Fx::InnerShadow {
                blend: crate::color::Blend::Normal,
                opacity: 1.,
                choke: 0.,
                dx: 3.0,
                dy: 4.0,
                blur: 6.0,
                color: Rgba::new(0, 0, 0, 180),
            }),
            ("Outer glow", || Fx::OuterGlow {
                blur: 12.,
                spread: 0.,
                color: Rgba::rgb(255, 220, 100),
                blend: Blend::Screen,
                opacity: 1.,
            }),
            ("Inner glow", || Fx::InnerGlow {
                blur: 12.,
                choke: 0.,
                color: Rgba::rgb(255, 255, 255),
                blend: Blend::Screen,
                opacity: 1.,
                source: GlowSource::Edge,
            }),
            ("Color overlay", || Fx::ColorOverlay {
                color: Rgba::rgb(255, 80, 80),
                blend: Blend::Normal,
                opacity: 1.,
            }),
            ("Offset", || Fx::Offset { dx: 8.0, dy: 8.0 }),
            ("Dilate", || Fx::Morphology {
                erode: false,
                radius: 2.0,
            }),
            ("Erode", || Fx::Morphology {
                erode: true,
                radius: 2.0,
            }),
            ("Saturate", || Fx::Saturate { amount: 0.0 }),
            ("Hue rotate", || Fx::HueRotate { degrees: 45.0 }),
            ("Brightness", || Fx::Brightness { amount: 1.2 }),
            ("Contrast", || Fx::Contrast { amount: 1.2 }),
            ("Invert", || Fx::Invert { amount: 1.0 }),
            ("Color matrix", || Fx::ColorMatrix {
                values: identity_matrix(),
            }),
            ("Turbulence", || Fx::Turbulence {
                fractal: true,
                base: 0.04,
                octaves: 3,
                seed: 1,
            }),
            ("Displacement", || Fx::Displacement {
                scale: 20.0,
                x_ch: 0,
                y_ch: 1,
            }),
            ("Apple glass", || Fx::AppleGlass(AppleGlass::default())),
        ]
    }
}

fn identity_matrix() -> [f32; 20] {
    [
        1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0,
        1.0, 0.0,
    ]
}

pub fn apply(pm: &mut Pixmap, stack: &FilterStack) {
    if stack.independent() {
        let content = pm.clone();
        pm.fill(tiny_skia::Color::TRANSPARENT);
        composite(
            pm,
            content,
            stack,
            tiny_skia::Transform::identity(),
            tiny_skia::BlendMode::SourceOver,
            1.,
            1.,
            false,
            None,
        );
        return;
    }
    if stack.is_empty() {
        return;
    }
    for fx in &stack.items {
        apply_one(pm, fx);
    }
}

pub(crate) fn apply_one(pm: &mut Pixmap, fx: &Fx) {
    match *fx {
        Fx::Blur { std } => blur(pm, std.max(0.0)),
        Fx::Shadow {
            dx,
            dy,
            blur: b,
            color,
            ..
        } => drop_shadow(pm, dx, dy, b, color),
        Fx::InnerShadow {
            dx,
            dy,
            blur: b,
            color,
            ..
        } => inner_shadow(pm, dx, dy, b, color),
        Fx::OuterGlow { .. } | Fx::InnerGlow { .. } | Fx::ColorOverlay { .. } => {
            if let Some(effect) = effect_pixels(pm, fx) {
                let (blend, opacity) = fx.appearance().unwrap();
                pm.draw_pixmap(
                    0,
                    0,
                    effect.as_ref(),
                    &tiny_skia::PixmapPaint {
                        blend_mode: blend.to_skia(),
                        opacity,
                        ..Default::default()
                    },
                    tiny_skia::Transform::identity(),
                    None,
                );
            }
        }
        Fx::Offset { dx, dy } => offset(pm, dx, dy),
        Fx::Morphology { erode, radius } => morphology(pm, erode, radius.max(0.0)),
        Fx::Saturate { amount } => color_matrix(pm, &saturate_matrix(amount)),
        Fx::HueRotate { degrees } => color_matrix(pm, &hue_matrix(degrees)),
        Fx::Brightness { amount } => color_matrix(pm, &brightness_matrix(amount)),
        Fx::Contrast { amount } => color_matrix(pm, &contrast_matrix(amount)),
        Fx::Invert { amount } => color_matrix(pm, &invert_matrix(amount.clamp(0.0, 1.0))),
        Fx::ColorMatrix { values } => color_matrix(pm, &values),
        Fx::Turbulence {
            fractal,
            base,
            octaves,
            seed,
        } => turbulence(pm, fractal, base.max(0.001), octaves.max(1), seed),
        Fx::Displacement { scale, x_ch, y_ch } => displacement(pm, scale, x_ch.min(3), y_ch.min(3)),
        Fx::AppleGlass(glass) => glass::apply(pm, &glass),
    }
}

fn blur(pm: &mut Pixmap, sigma: f32) {
    if sigma < 0.15 {
        return;
    }
    let r = (sigma * 1.35).round().max(1.0) as i32;
    // Both box kernels have finite support. Outside this expanded nonzero
    // rectangle every input and intermediate sample is exactly transparent.
    // Preserve the original image edge by clipping the rectangle to the image.
    if pm.data().len() >= 256 * 1024 {
        let width = pm.width() as usize;
        let height = pm.height() as usize;
        let (mut left, mut top, mut right, mut bottom) = (width, height, 0, 0);
        for (y, row) in pm.data().chunks_exact(width * 4).enumerate() {
            let pixels = row.as_chunks::<4>().0;
            if let Some(first) = pixels.iter().position(|pixel| *pixel != [0; 4]) {
                left = left.min(first);
                top = top.min(y);
                right = right.max(pixels.iter().rposition(|pixel| *pixel != [0; 4]).unwrap() + 1);
                bottom = y + 1;
            }
        }
        if right == 0 {
            return;
        }
        let reach = r as usize + (r - 1).max(1) as usize;
        left = left.saturating_sub(reach);
        top = top.saturating_sub(reach);
        right = right.saturating_add(reach).min(width);
        bottom = bottom.saturating_add(reach).min(height);
        let area = (right - left) * (bottom - top);
        if area < width * height / 2 {
            let rect = tiny_skia::IntRect::from_xywh(
                left as i32,
                top as i32,
                (right - left) as u32,
                (bottom - top) as u32,
            )
            .unwrap();
            if let Some(mut cropped) = pm.clone_rect(rect) {
                box_blur_pair(&mut cropped, r, (r - 1).max(1));
                let row_bytes = (right - left) * 4;
                for (y, row) in cropped.data().chunks_exact(row_bytes).enumerate() {
                    let start = ((top + y) * width + left) * 4;
                    pm.data_mut()[start..start + row_bytes].copy_from_slice(row);
                }
                return;
            }
        }
    }
    box_blur_pair(pm, r, (r - 1).max(1));
}

#[inline(always)]
fn kernel_recip(divisor: i32) -> u64 {
    if divisor <= 4096 {
        (1u64 << 32) / divisor as u64 + 1
    } else {
        0
    }
}

#[inline(always)]
fn div_kernel(sum: i32, divisor: i32, recip: u64) -> u8 {
    if recip != 0 {
        ((sum as u64 * recip) >> 32) as u8
    } else {
        (sum / divisor) as u8
    }
}

/// Tint replaces RGB completely, so its blur input needs only the alpha plane.
/// Keep the same two kernels, transparent padding and division at every pass.
fn blur_alpha(pm: &mut Pixmap, sigma: f32) {
    if sigma < 0.15 {
        return;
    }
    let radius = (sigma * 1.35).round().max(1.0) as i32;
    let width = pm.width() as usize;
    let height = pm.height() as usize;
    let mut alpha: Vec<_> = pm.data().as_chunks::<4>().0.iter().map(|pixel| pixel[3]).collect();
    let mut temporary = vec![0u8; alpha.len()];
    let mut sums = vec![0i32; width];
    for radius in [radius, (radius - 1).max(1)] {
        let r = radius as usize;
        let divisor = (2 * r + 1) as i32;
        let recip = kernel_recip(divisor);
        for (source, destination) in alpha
            .chunks_exact(width)
            .zip(temporary.chunks_exact_mut(width))
        {
            let mut sum: i32 = source[..(r + 1).min(width)]
                .iter()
                .map(|value| *value as i32)
                .sum();
            if width > 2 * r + 1 {
                for x in 0..r {
                    destination[x] = div_kernel(sum, divisor, recip);
                    sum += source[x + r + 1] as i32;
                }
                for x in r..width - r - 1 {
                    destination[x] = div_kernel(sum, divisor, recip);
                    sum += source[x + r + 1] as i32 - source[x - r] as i32;
                }
                for x in width - r - 1..width {
                    destination[x] = div_kernel(sum, divisor, recip);
                    sum -= source[x - r] as i32;
                }
            } else {
                for (x, value) in destination.iter_mut().enumerate() {
                    *value = div_kernel(sum, divisor, recip);
                    if x + r + 1 < width {
                        sum += source[x + r + 1] as i32;
                    }
                    if x >= r {
                        sum -= source[x - r] as i32;
                    }
                }
            }
        }
        sums.fill(0);
        for row in temporary[..(r + 1).min(height) * width].chunks_exact(width) {
            for (sum, value) in sums.iter_mut().zip(row) {
                *sum += *value as i32;
            }
        }
        for (y, row) in alpha.chunks_exact_mut(width).enumerate() {
            for (value, sum) in row.iter_mut().zip(&sums) {
                *value = div_kernel(*sum, divisor, recip);
            }
            if y + r + 1 < height {
                for (sum, value) in sums
                    .iter_mut()
                    .zip(&temporary[(y + r + 1) * width..][..width])
                {
                    *sum += *value as i32;
                }
            }
            if y >= r {
                for (sum, value) in sums.iter_mut().zip(&temporary[(y - r) * width..][..width]) {
                    *sum -= *value as i32;
                }
            }
        }
    }
    for (pixel, alpha) in pm.data_mut().as_chunks_mut::<4>().0.iter_mut().zip(alpha) {
        pixel[3] = alpha;
    }
}

fn box_blur_pair(pm: &mut Pixmap, r1: i32, r2: i32) {
    let stride = pm.width() as usize * 4;
    let mut tmp = vec![0u8; pm.data().len()];
    let mut sums = vec![0i32; stride];
    box_blur_with_scratch(pm, r1, &mut tmp, &mut sums);
    box_blur_with_scratch(pm, r2, &mut tmp, &mut sums);
}

#[cfg(test)]
fn box_blur(pm: &mut Pixmap, radius: i32) {
    let stride = pm.width() as usize * 4;
    let mut tmp = vec![0u8; pm.data().len()];
    let mut sums = vec![0i32; stride];
    box_blur_with_scratch(pm, radius, &mut tmp, &mut sums);
}

fn box_blur_with_scratch(pm: &mut Pixmap, radius: i32, tmp: &mut [u8], sums: &mut [i32]) {
    let r = radius.max(1) as usize;
    let n = (2 * r + 1) as i32;
    let recip = kernel_recip(n);
    let w = pm.width() as usize;
    let h = pm.height() as usize;
    let stride = w * 4;
    // Keep the original zero padding and integer rounding at each pass, but
    // visit adjacent RGBA pixels together instead of rescanning each channel.
    for (src, dst) in pm
        .data()
        .chunks_exact(stride)
        .zip(tmp.chunks_exact_mut(stride))
    {
        let mut acc = [0i32; 4];
        for pixel in src[..(r + 1).min(w) * 4].as_chunks::<4>().0 {
            for c in 0..4 {
                acc[c] += pixel[c] as i32;
            }
        }
        if w > 2 * r + 1 {
            for x in 0..r {
                let pixel = &mut dst[x * 4..][..4];
                for c in 0..4 {
                    pixel[c] = div_kernel(acc[c], n, recip);
                }
                let entering = &src[(x + r + 1) * 4..][..4];
                for c in 0..4 {
                    acc[c] += entering[c] as i32;
                }
            }
            for x in r..w - r - 1 {
                let pixel = &mut dst[x * 4..][..4];
                for c in 0..4 {
                    pixel[c] = div_kernel(acc[c], n, recip);
                }
                let entering = &src[(x + r + 1) * 4..][..4];
                let leaving = &src[(x - r) * 4..][..4];
                for c in 0..4 {
                    acc[c] += entering[c] as i32 - leaving[c] as i32;
                }
            }
            for x in w - r - 1..w {
                let pixel = &mut dst[x * 4..][..4];
                for c in 0..4 {
                    pixel[c] = div_kernel(acc[c], n, recip);
                }
                let leaving = &src[(x - r) * 4..][..4];
                for c in 0..4 {
                    acc[c] -= leaving[c] as i32;
                }
            }
        } else {
            for (x, pixel) in dst.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                for c in 0..4 {
                    pixel[c] = div_kernel(acc[c], n, recip);
                }
                if x + r + 1 < w {
                    let entering = &src[(x + r + 1) * 4..][..4];
                    for c in 0..4 {
                        acc[c] += entering[c] as i32;
                    }
                }
                if x >= r {
                    let leaving = &src[(x - r) * 4..][..4];
                    for c in 0..4 {
                        acc[c] -= leaving[c] as i32;
                    }
                }
            }
        }
    }
    // A row of column sums makes the vertical pass contiguous too. Its input
    // is now entirely in tmp, so write directly back without another pixmap.
    sums.fill(0);
    for row in tmp[..(r + 1).min(h) * stride].chunks_exact(stride) {
        for (sum, value) in sums.iter_mut().zip(row) {
            *sum += *value as i32;
        }
    }
    for (y, row) in pm.data_mut().chunks_exact_mut(stride).enumerate() {
        for (value, sum) in row.iter_mut().zip(sums.iter()) {
            *value = div_kernel(*sum, n, recip);
        }
        if y + r + 1 < h {
            let entering = &tmp[(y + r + 1) * stride..][..stride];
            for (sum, value) in sums.iter_mut().zip(entering) {
                *sum += *value as i32;
            }
        }
        if y >= r {
            let leaving = &tmp[(y - r) * stride..][..stride];
            for (sum, value) in sums.iter_mut().zip(leaving) {
                *sum -= *value as i32;
            }
        }
    }
}

#[cfg(test)]
fn sample(data: &[u8], w: i32, h: i32, x: i32, y: i32, c: i32) -> u8 {
    if x < 0 || y < 0 || x >= w || y >= h {
        0
    } else {
        data[idx(w, x, y, c)]
    }
}

fn idx(w: i32, x: i32, y: i32, c: i32) -> usize {
    ((y * w + x) * 4 + c) as usize
}

fn offset(pm: &mut Pixmap, dx: f32, dy: f32) {
    let w = pm.width() as i64;
    let h = pm.height() as i64;
    let ox = dx.round() as i32 as i64;
    let oy = dy.round() as i32 as i64;
    if ox == 0 && oy == 0 {
        return;
    }
    let mut out = vec![0u8; pm.data().len()];
    let x0 = ox.max(0);
    let x1 = (w + ox).min(w);
    if x1 > x0 {
        let row_bytes = (x1 - x0) as usize * 4;
        for y in oy.max(0)..(h + oy).min(h) {
            let destination = ((y * w + x0) * 4) as usize;
            let source = (((y - oy) * w + x0 - ox) * 4) as usize;
            out[destination..destination + row_bytes]
                .copy_from_slice(&pm.data()[source..source + row_bytes]);
        }
    }
    pm.data_mut().copy_from_slice(&out);
}

fn drop_shadow(pm: &mut Pixmap, dx: f32, dy: f32, sigma: f32, color: Rgba) {
    let src = pm.clone();
    tint_alpha(pm, color);
    blur(pm, sigma);
    offset(pm, dx, dy);
    blit_over(pm, &src);
}

fn inner_shadow(pm: &mut Pixmap, dx: f32, dy: f32, sigma: f32, color: Rgba) {
    let src = pm.clone();
    invert_alpha(pm);
    offset(pm, dx, dy);
    blur_alpha(pm, sigma);
    tint_alpha(pm, color);
    clip_to_alpha(pm, &src);
    blit_under(pm, &src);
}

fn tint_alpha(pm: &mut Pixmap, color: Rgba) {
    let cr = color.r as f32 / 255.0;
    let cg = color.g as f32 / 255.0;
    let cb = color.b as f32 / 255.0;
    let ca = color.a as f32 / 255.0;
    let lut: [[u8; 4]; 256] = std::array::from_fn(|alpha| {
        let a = (alpha as f32 / 255.0) * ca;
        [
            (cr * a * 255.0).round() as u8,
            (cg * a * 255.0).round() as u8,
            (cb * a * 255.0).round() as u8,
            (a * 255.0).round() as u8,
        ]
    });
    for px in pm.data_mut().as_chunks_mut::<4>().0 {
        *px = lut[px[3] as usize];
    }
}

fn invert_alpha(pm: &mut Pixmap) {
    let data = pm.data_mut();
    for px in data.as_chunks_mut::<4>().0 {
        px[3] = 255u8.saturating_sub(px[3]);
        let a = px[3] as f32 / 255.0;
        px[0] = (px[0] as f32 * a) as u8;
        px[1] = (px[1] as f32 * a) as u8;
        px[2] = (px[2] as f32 * a) as u8;
    }
}

fn clip_to_alpha(pm: &mut Pixmap, mask: &Pixmap) {
    let m = mask.data();
    let data = pm.data_mut();
    for (i, px) in data.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let ma = m[i * 4 + 3] as f32 / 255.0;
        px[0] = (px[0] as f32 * ma) as u8;
        px[1] = (px[1] as f32 * ma) as u8;
        px[2] = (px[2] as f32 * ma) as u8;
        px[3] = (px[3] as f32 * ma) as u8;
    }
}

fn blit_over(dst: &mut Pixmap, src: &Pixmap) {
    let s = src.data();
    let d = dst.data_mut();
    for (di, si) in d.as_chunks_mut::<4>().0.iter_mut().zip(s.as_chunks::<4>().0) {
        if si[3] == 0 {
            continue;
        }
        if si[3] == 255 {
            *di = *si;
            continue;
        }
        let sa = si[3] as f32 / 255.0;
        let da = di[3] as f32 / 255.0;
        let out_a = sa + da * (1.0 - sa);
        if out_a < 1e-6 {
            di.copy_from_slice(&[0, 0, 0, 0]);
            continue;
        }
        let inv_sa = 1.0 - sa;
        for c in 0..3 {
            let sc = si[c] as f32;
            let dc = di[c] as f32;
            di[c] = (sc + dc * inv_sa).round().clamp(0.0, 255.0) as u8;
        }
        di[3] = (out_a * 255.0).round() as u8;
    }
}

/// Composite `dst` over `backdrop` in place without cloning `dst`.
fn blit_under(dst: &mut Pixmap, backdrop: &Pixmap) {
    let b = backdrop.data();
    let d = dst.data_mut();
    for (si, bi) in d.as_chunks_mut::<4>().0.iter_mut().zip(b.as_chunks::<4>().0) {
        if si[3] == 0 {
            *si = *bi;
            continue;
        }
        if si[3] == 255 {
            continue;
        }
        let sa = si[3] as f32 / 255.0;
        let da = bi[3] as f32 / 255.0;
        let out_a = sa + da * (1.0 - sa);
        if out_a < 1e-6 {
            si.copy_from_slice(&[0, 0, 0, 0]);
            continue;
        }
        let inv_sa = 1.0 - sa;
        for c in 0..3 {
            let sc = si[c] as f32;
            let dc = bi[c] as f32;
            si[c] = (sc + dc * inv_sa).round().clamp(0.0, 255.0) as u8;
        }
        si[3] = (out_a * 255.0).round() as u8;
    }
}

fn morphology(pm: &mut Pixmap, erode: bool, radius: f32) {
    let r = radius.round().clamp(0.0, 64.0) as i32;
    if r <= 0 {
        return;
    }
    let w = pm.width() as usize;
    let h = pm.height() as usize;
    if w == 0 || h == 0 {
        return;
    }
    let src = pm.data().to_vec();
    let Some((bx0, by0, bx1, by1)) = opaque_bounds(&src, w, h) else {
        return;
    };
    let x0 = bx0.saturating_sub(r as usize);
    let y0 = by0.saturating_sub(r as usize);
    let x1 = (bx1 + r as usize).min(w - 1);
    let y1 = (by1 + r as usize).min(h - 1);
    let hy0 = y0.saturating_sub(r as usize);
    let hy1 = (y1 + r as usize).min(h - 1);
    let spec = ExtremumSpec { w, h, r, erode };
    let horizontal = extremum_axis(&src, spec, [x0, x1], [hy0, hy1], true);
    let winners = extremum_axis(&horizontal, spec, [x0, x1], [y0, y1], false);
    let mut out = src.clone();
    for y in y0..=y1 {
        for x in x0..=x1 {
            let i = (y * w + x) * 4;
            if erode {
                write_erode(&mut out[i..i + 4], &src[i..i + 4], winners[i + 3]);
            } else {
                out[i..i + 4].copy_from_slice(&winners[i..i + 4]);
            }
        }
    }
    pm.data_mut().copy_from_slice(&out);
}

fn opaque_bounds(src: &[u8], w: usize, h: usize) -> Option<(usize, usize, usize, usize)> {
    let mut min_x = w;
    let mut min_y = h;
    let mut max_x = 0usize;
    let mut max_y = 0usize;
    let mut any = false;
    for y in 0..h {
        for x in 0..w {
            if src[(y * w + x) * 4 + 3] > 0 {
                any = true;
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x);
                max_y = max_y.max(y);
            }
        }
    }
    any.then_some((min_x, min_y, max_x, max_y))
}

#[derive(Clone, Copy)]
struct ExtremumSpec {
    w: usize,
    h: usize,
    r: i32,
    erode: bool,
}

fn extremum_axis(
    src: &[u8],
    spec: ExtremumSpec,
    xs: [usize; 2],
    ys: [usize; 2],
    horizontal: bool,
) -> Vec<u8> {
    let ExtremumSpec { w, .. } = spec;
    let [x0, x1] = xs;
    let [y0, y1] = ys;
    let mut out = src.to_vec();
    if horizontal {
        let rows: Vec<(usize, Vec<u8>)> = (y0..=y1)
            .into_par_iter()
            .map(|y| {
                let mut row = vec![0u8; (x1 - x0 + 1) * 4];
                for (n, x) in (x0..=x1).enumerate() {
                    let px = nearest_extremum(src, spec, [x as i32, y as i32], true);
                    row[n * 4..n * 4 + 4].copy_from_slice(&px);
                }
                (y, row)
            })
            .collect();
        for (y, row) in rows {
            for (n, x) in (x0..=x1).enumerate() {
                let i = (y * w + x) * 4;
                out[i..i + 4].copy_from_slice(&row[n * 4..n * 4 + 4]);
            }
        }
    } else {
        let cols: Vec<(usize, Vec<u8>)> = (x0..=x1)
            .into_par_iter()
            .map(|x| {
                let mut col = vec![0u8; (y1 - y0 + 1) * 4];
                for (n, y) in (y0..=y1).enumerate() {
                    let px = nearest_extremum(src, spec, [x as i32, y as i32], false);
                    col[n * 4..n * 4 + 4].copy_from_slice(&px);
                }
                (x, col)
            })
            .collect();
        for (x, col) in cols {
            for (n, y) in (y0..=y1).enumerate() {
                let i = (y * w + x) * 4;
                out[i..i + 4].copy_from_slice(&col[n * 4..n * 4 + 4]);
            }
        }
    }
    out
}

fn nearest_extremum(src: &[u8], spec: ExtremumSpec, pos: [i32; 2], horizontal: bool) -> [u8; 4] {
    let ExtremumSpec { w, h, r, erode } = spec;
    let [x, y] = pos;
    let mut best = pixel_at(src, w, h, x, y);
    let mut best_a = best[3];
    for d in 1..=r {
        for sign in [-1, 1] {
            let (sx, sy) = if horizontal {
                (x + sign * d, y)
            } else {
                (x, y + sign * d)
            };
            let px = pixel_at(src, w, h, sx, sy);
            let better = if erode {
                px[3] < best_a
            } else {
                px[3] > best_a
            };
            if better {
                best = px;
                best_a = px[3];
            }
        }
    }
    best
}

fn pixel_at(src: &[u8], w: usize, h: usize, x: i32, y: i32) -> [u8; 4] {
    if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 {
        return [0, 0, 0, 0];
    }
    let i = (y as usize * w + x as usize) * 4;
    [src[i], src[i + 1], src[i + 2], src[i + 3]]
}

fn write_erode(dst: &mut [u8], src: &[u8], new_a: u8) {
    let old_a = src[3];
    if new_a >= old_a {
        dst.copy_from_slice(&src[..4]);
    } else if new_a == 0 || old_a == 0 {
        dst.fill(0);
    } else {
        for c in 0..3 {
            dst[c] = ((src[c] as u16 * new_a as u16) / old_a as u16) as u8;
        }
        dst[3] = new_a;
    }
}

fn color_matrix(pm: &mut Pixmap, m: &[f32; 20]) {
    let data = pm.data_mut();
    for px in data.as_chunks_mut::<4>().0 {
        let a = px[3] as f32 / 255.0;
        if a < 1e-6 {
            continue;
        }
        let r = (px[0] as f32 / 255.0) / a.max(1e-6);
        let g = (px[1] as f32 / 255.0) / a.max(1e-6);
        let b = (px[2] as f32 / 255.0) / a.max(1e-6);
        let nr = m[0] * r + m[1] * g + m[2] * b + m[3] * a + m[4];
        let ng = m[5] * r + m[6] * g + m[7] * b + m[8] * a + m[9];
        let nb = m[10] * r + m[11] * g + m[12] * b + m[13] * a + m[14];
        let na = (m[15] * r + m[16] * g + m[17] * b + m[18] * a + m[19]).clamp(0.0, 1.0);
        px[0] = (nr.clamp(0.0, 1.0) * na * 255.0).round() as u8;
        px[1] = (ng.clamp(0.0, 1.0) * na * 255.0).round() as u8;
        px[2] = (nb.clamp(0.0, 1.0) * na * 255.0).round() as u8;
        px[3] = (na * 255.0).round() as u8;
    }
}

fn saturate_matrix(s: f32) -> [f32; 20] {
    // SVG feColorMatrix saturate
    let s = s.max(0.0);
    let ir = 0.213;
    let ig = 0.715;
    let ib = 0.072;
    [
        ir * (1.0 - s) + s,
        ig * (1.0 - s),
        ib * (1.0 - s),
        0.0,
        0.0,
        ir * (1.0 - s),
        ig * (1.0 - s) + s,
        ib * (1.0 - s),
        0.0,
        0.0,
        ir * (1.0 - s),
        ig * (1.0 - s),
        ib * (1.0 - s) + s,
        0.0,
        0.0,
        0.0,
        0.0,
        0.0,
        1.0,
        0.0,
    ]
}

fn hue_matrix(deg: f32) -> [f32; 20] {
    let a = deg.to_radians();
    let c = a.cos();
    let s = a.sin();
    [
        0.213 + 0.787 * c - 0.213 * s,
        0.715 - 0.715 * c - 0.715 * s,
        0.072 - 0.072 * c + 0.928 * s,
        0.0,
        0.0,
        0.213 - 0.213 * c + 0.143 * s,
        0.715 + 0.285 * c + 0.140 * s,
        0.072 - 0.072 * c - 0.283 * s,
        0.0,
        0.0,
        0.213 - 0.213 * c - 0.787 * s,
        0.715 - 0.715 * c + 0.715 * s,
        0.072 + 0.928 * c + 0.072 * s,
        0.0,
        0.0,
        0.0,
        0.0,
        0.0,
        1.0,
        0.0,
    ]
}

fn brightness_matrix(a: f32) -> [f32; 20] {
    [
        a, 0.0, 0.0, 0.0, 0.0, 0.0, a, 0.0, 0.0, 0.0, 0.0, 0.0, a, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        0.0,
    ]
}

fn contrast_matrix(a: f32) -> [f32; 20] {
    let t = 0.5 * (1.0 - a);
    [
        a, 0.0, 0.0, 0.0, t, 0.0, a, 0.0, 0.0, t, 0.0, 0.0, a, 0.0, t, 0.0, 0.0, 0.0, 1.0, 0.0,
    ]
}

fn invert_matrix(t: f32) -> [f32; 20] {
    let s = 1.0 - 2.0 * t;
    let o = t;
    [
        s, 0.0, 0.0, 0.0, o, 0.0, s, 0.0, 0.0, o, 0.0, 0.0, s, 0.0, o, 0.0, 0.0, 0.0, 1.0, 0.0,
    ]
}

fn turbulence(pm: &mut Pixmap, fractal: bool, base: f32, octaves: u32, seed: u32) {
    let w = pm.width();
    let h = pm.height();
    let data = pm.data_mut();
    for y in 0..h {
        for x in 0..w {
            let mut amp = 1.0f32;
            let mut freq = base;
            let mut v = 0.0f32;
            let mut max = 0.0;
            for o in 0..octaves {
                let n = noise(x as f32 * freq, y as f32 * freq, seed.wrapping_add(o * 19));
                let t = if fractal { n * 0.5 + 0.5 } else { n.abs() };
                v += t * amp;
                max += amp;
                amp *= 0.5;
                freq *= 2.0;
            }
            let g = (v / max.max(1e-6) * 255.0).round().clamp(0.0, 255.0) as u8;
            let i = ((y * w + x) * 4) as usize;
            data[i] = g;
            data[i + 1] = g;
            data[i + 2] = g;
            data[i + 3] = 255;
        }
    }
}

fn noise(x: f32, y: f32, seed: u32) -> f32 {
    let x0 = x.floor() as i32;
    let y0 = y.floor() as i32;
    let fx = x - x0 as f32;
    let fy = y - y0 as f32;
    let sx = fx * fx * (3.0 - 2.0 * fx);
    let sy = fy * fy * (3.0 - 2.0 * fy);
    let n00 = hash(x0, y0, seed);
    let n10 = hash(x0 + 1, y0, seed);
    let n01 = hash(x0, y0 + 1, seed);
    let n11 = hash(x0 + 1, y0 + 1, seed);
    let nx0 = n00 + (n10 - n00) * sx;
    let nx1 = n01 + (n11 - n01) * sx;
    nx0 + (nx1 - nx0) * sy
}

fn hash(x: i32, y: i32, seed: u32) -> f32 {
    let mut n = (x as u32)
        .wrapping_mul(374761393)
        .wrapping_add((y as u32).wrapping_mul(668265263))
        .wrapping_add(seed.wrapping_mul(1274126177));
    n = (n ^ (n >> 13)).wrapping_mul(1274126177);
    n = n ^ (n >> 16);
    (n as f32 / u32::MAX as f32) * 2.0 - 1.0
}

fn displacement(pm: &mut Pixmap, scale: f32, x_ch: u8, y_ch: u8) {
    let w = pm.width() as i32;
    let h = pm.height() as i32;
    let src = pm.data().to_vec();
    let mut out = vec![0u8; src.len()];
    let xc = x_ch.min(3) as i32;
    let yc = y_ch.min(3) as i32;
    for y in 0..h {
        for x in 0..w {
            let i = idx(w, x, y, 0);
            let dx = (src[i + xc as usize] as f32 / 255.0 - 0.5) * scale;
            let dy = (src[i + yc as usize] as f32 / 255.0 - 0.5) * scale;
            let sx = (x as f32 + dx).round() as i32;
            let sy = (y as f32 + dy).round() as i32;
            if sx >= 0 && sy >= 0 && sx < w && sy < h {
                let si = idx(w, sx, sy, 0);
                out[i..i + 4].copy_from_slice(&src[si..si + 4]);
            }
        }
    }
    pm.data_mut().copy_from_slice(&out);
}

/// Extra user-space padding a stack needs so blur/offset is not clipped.
pub fn svg_pad(stack: &FilterStack) -> f32 {
    if stack.is_empty() {
        return 0.0;
    }
    let mut pad = 8.0f32;
    for fx in &stack.items {
        match fx {
            Fx::Blur { std } => pad += std.max(0.0) * 4.0,
            Fx::Shadow {
                dx,
                dy,
                blur,
                spread: extent,
                ..
            }
            | Fx::InnerShadow {
                dx,
                dy,
                blur,
                choke: extent,
                ..
            } => {
                pad += blur.max(0.0) * 4.0 + dx.abs() + dy.abs() + extent.max(0.);
            }
            Fx::OuterGlow { blur, spread, .. } => pad += blur.max(0.) * 4. + spread.max(0.),
            Fx::InnerGlow { .. } | Fx::ColorOverlay { .. } => {}
            Fx::Offset { dx, dy } => pad += dx.abs() + dy.abs(),
            Fx::Morphology { radius, .. } => pad += radius.max(0.0),
            Fx::Displacement { scale, .. } => pad += scale.abs(),
            Fx::AppleGlass(glass) => {
                let blur = glass.blur.max(0.0);
                pad += blur * 4.0 + blur * glass.split.abs();
            }
            _ => {}
        }
    }
    pad
}

/// SVG `<filter>` for this stack. `region` is `[x, y, width, height]` in user space.
pub fn svg_filter(id: &str, stack: &FilterStack, region: [f32; 4]) -> Option<String> {
    if stack.is_empty() {
        return None;
    }
    let mut body = String::new();
    let mut last = "SourceGraphic".to_string();
    let mut n = 0u32;
    let mut next = || {
        n += 1;
        format!("a{n}")
    };
    for fx in &stack.items {
        let out = next();
        match fx {
            Fx::Blur { std } => {
                body.push_str(&format!(
                    "<feGaussianBlur in=\"{last}\" stdDeviation=\"{:.3}\" result=\"{out}\"/>\n",
                    std.max(0.0)
                ));
            }
            Fx::Shadow {
                dx,
                dy,
                blur,
                color,
                ..
            } => {
                // SVG 1.1 chain. feDropShadow is SVG 2; many Linux viewers drop the
                // whole filter when they see it, and you get the raw shape.
                let blur_id = next();
                let off = next();
                let flood = next();
                let sh = next();
                body.push_str(&format!(
                    "<feGaussianBlur in=\"{last}\" stdDeviation=\"{:.3}\" result=\"{blur_id}\"/>\n\
                     <feOffset in=\"{blur_id}\" dx=\"{dx:.2}\" dy=\"{dy:.2}\" result=\"{off}\"/>\n\
                     <feFlood flood-color=\"#{:02X}{:02X}{:02X}\" flood-opacity=\"{:.3}\" result=\"{flood}\"/>\n\
                     <feComposite in=\"{flood}\" in2=\"{off}\" operator=\"in\" result=\"{sh}\"/>\n\
                     <feComposite in=\"{last}\" in2=\"{sh}\" operator=\"over\" result=\"{out}\"/>\n",
                    blur.max(0.0),
                    color.r,
                    color.g,
                    color.b,
                    color.a as f32 / 255.0
                ));
            }
            Fx::InnerShadow {
                dx,
                dy,
                blur,
                color,
                ..
            } => {
                let a = next();
                let b = next();
                let c = next();
                body.push_str(&format!(
                    "<feOffset in=\"{last}\" dx=\"{dx:.2}\" dy=\"{dy:.2}\" result=\"{a}\"/>\n\
                     <feGaussianBlur in=\"{a}\" stdDeviation=\"{:.3}\" result=\"{b}\"/>\n\
                     <feComposite in=\"{b}\" in2=\"{last}\" operator=\"arithmetic\" k2=\"-1\" k3=\"1\" result=\"{c}\"/>\n\
                     <feFlood flood-color=\"#{:02X}{:02X}{:02X}\" flood-opacity=\"{:.3}\"/>\n\
                     <feComposite in2=\"{c}\" operator=\"in\" result=\"{out}\"/>\n\
                     <feComposite in=\"{out}\" in2=\"{last}\" operator=\"over\" result=\"{out}\"/>\n",
                    blur.max(0.0),
                    color.r,
                    color.g,
                    color.b,
                    color.a as f32 / 255.0
                ));
            }
            Fx::OuterGlow { .. } | Fx::InnerGlow { .. } | Fx::ColorOverlay { .. } => {
                body.push_str(&svg_effect_primitives(fx, &last, &out));
            }
            Fx::Offset { dx, dy } => {
                body.push_str(&format!(
                    "<feOffset in=\"{last}\" dx=\"{dx:.2}\" dy=\"{dy:.2}\" result=\"{out}\"/>\n"
                ));
            }
            Fx::Morphology { erode, radius } => {
                let op = if *erode { "erode" } else { "dilate" };
                body.push_str(&format!(
                    "<feMorphology in=\"{last}\" operator=\"{op}\" radius=\"{:.2}\" result=\"{out}\"/>\n",
                    radius.max(0.0)
                ));
            }
            Fx::Saturate { amount } => {
                body.push_str(&format!(
                    "<feColorMatrix in=\"{last}\" type=\"saturate\" values=\"{amount:.3}\" result=\"{out}\"/>\n"
                ));
            }
            Fx::HueRotate { degrees } => {
                body.push_str(&format!(
                    "<feColorMatrix in=\"{last}\" type=\"hueRotate\" values=\"{degrees:.2}\" result=\"{out}\"/>\n"
                ));
            }
            Fx::Brightness { amount } => {
                body.push_str(&format!(
                    "<feComponentTransfer in=\"{last}\" result=\"{out}\"><feFuncR type=\"linear\" slope=\"{amount:.3}\"/><feFuncG type=\"linear\" slope=\"{amount:.3}\"/><feFuncB type=\"linear\" slope=\"{amount:.3}\"/></feComponentTransfer>\n"
                ));
            }
            Fx::Contrast { amount } => {
                let t = 0.5 * (1.0 - amount);
                body.push_str(&format!(
                    "<feComponentTransfer in=\"{last}\" result=\"{out}\"><feFuncR type=\"linear\" slope=\"{amount:.3}\" intercept=\"{t:.3}\"/><feFuncG type=\"linear\" slope=\"{amount:.3}\" intercept=\"{t:.3}\"/><feFuncB type=\"linear\" slope=\"{amount:.3}\" intercept=\"{t:.3}\"/></feComponentTransfer>\n"
                ));
            }
            Fx::Invert { amount } => {
                let s = 1.0 - 2.0 * amount;
                body.push_str(&format!(
                    "<feComponentTransfer in=\"{last}\" result=\"{out}\"><feFuncR type=\"linear\" slope=\"{s:.3}\" intercept=\"{amount:.3}\"/><feFuncG type=\"linear\" slope=\"{s:.3}\" intercept=\"{amount:.3}\"/><feFuncB type=\"linear\" slope=\"{s:.3}\" intercept=\"{amount:.3}\"/></feComponentTransfer>\n"
                ));
            }
            Fx::ColorMatrix { values } => {
                let v: String = values.iter().map(|x| format!("{x:.4} ")).collect();
                body.push_str(&format!(
                    "<feColorMatrix in=\"{last}\" type=\"matrix\" values=\"{v}\" result=\"{out}\"/>\n"
                ));
            }
            Fx::Turbulence {
                fractal,
                base,
                octaves,
                seed,
            } => {
                let ty = if *fractal {
                    "fractalNoise"
                } else {
                    "turbulence"
                };
                body.push_str(&format!(
                    "<feTurbulence type=\"{ty}\" baseFrequency=\"{base:.4}\" numOctaves=\"{octaves}\" seed=\"{seed}\" result=\"{out}\"/>\n"
                ));
            }
            Fx::Displacement { scale, x_ch, y_ch } => {
                let ch = |c: u8| match c {
                    1 => "G",
                    2 => "B",
                    3 => "A",
                    _ => "R",
                };
                body.push_str(&format!(
                    "<feDisplacementMap in=\"{last}\" in2=\"{last}\" scale=\"{scale:.2}\" xChannelSelector=\"{}\" yChannelSelector=\"{}\" result=\"{out}\"/>\n",
                    ch(*x_ch),
                    ch(*y_ch)
                ));
            }
            Fx::AppleGlass(glass) => {
                body.push_str(&format!(
                    "<feGaussianBlur in=\"{last}\" stdDeviation=\"{:.3}\" result=\"{out}\"/>\n",
                    glass.blur.max(0.0)
                ));
            }
        }
        last = out;
    }
    let [x, y, w, h] = region;
    Some(format!(
        "<filter id=\"{id}\" filterUnits=\"userSpaceOnUse\" primitiveUnits=\"userSpaceOnUse\" x=\"{x:.1}\" y=\"{y:.1}\" width=\"{w:.1}\" height=\"{h:.1}\" color-interpolation-filters=\"sRGB\">\n{body}</filter>\n"
    ))
}

/// Notes for effects an SVG file can only approximate.
///
/// `stack` is the filter stack being exported. Each string is a warning a
/// caller can show next to the file. The Apple glass note names that effect.
pub fn export_notes(stack: &FilterStack) -> Vec<String> {
    let mut notes = Vec::new();
    if stack.items.iter().any(|fx| matches!(fx, Fx::AppleGlass(_))) {
        notes.push(
            "Apple glass is a lens on the canvas and in PNG. SVG uses a mild blur instead.".into(),
        );
    }
    if stack.independent() {
        notes.push("SVG preserves separate effect blend modes. Its Gaussian blur can differ slightly from the native blur; partial object opacity is approximated by SVG group opacity, which isolates blending in some viewers.".into());
    }
    notes
}

pub(crate) use appearance::{CompositeOpts, composite_cached};
/// Scale effect distances for placement or rendering.
/// `stack` is updated in place; `scale` is the document-to-output size ratio. Returns no value.
pub fn scale(stack: &mut crate::filter::FilterStack, scale: f32) {
    use crate::filter::Fx;
    for effect in &mut stack.items {
        match effect {
            Fx::Blur { std } => *std *= scale,
            Fx::Shadow {
                dx,
                dy,
                blur,
                spread: extent,
                ..
            }
            | Fx::InnerShadow {
                dx,
                dy,
                blur,
                choke: extent,
                ..
            } => {
                *extent *= scale;
                *dx *= scale;
                *dy *= scale;
                *blur *= scale;
            }
            Fx::OuterGlow { blur, spread, .. }
            | Fx::InnerGlow {
                blur,
                choke: spread,
                ..
            } => {
                *blur *= scale;
                *spread *= scale;
            }
            Fx::Offset { dx, dy } => {
                *dx *= scale;
                *dy *= scale;
            }
            Fx::Morphology { radius, .. } => *radius *= scale,
            Fx::Displacement { scale: amount, .. } => *amount *= scale,
            Fx::AppleGlass(glass) => {
                glass.edge_width *= scale;
                glass.blur *= scale;
                glass.falloff *= scale;
            }
            Fx::Turbulence { base, .. } => *base /= scale,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(r: u8, g: u8, b: u8, a: u8) -> Pixmap {
        let mut pm = Pixmap::new(16, 16).unwrap();
        for px in pm.data_mut().as_chunks_mut::<4>().0 {
            let af = a as f32 / 255.0;
            px[0] = (r as f32 * af) as u8;
            px[1] = (g as f32 * af) as u8;
            px[2] = (b as f32 * af) as u8;
            px[3] = a;
        }
        pm
    }

    #[test]
    fn box_blur_matches_separable_reference_at_edges_and_large_radii() {
        // Deliberately direct scalar oracle: both passes divide independently,
        // including transparent samples beyond every edge of the pixmap.
        fn reference(pm: &Pixmap, radius: i32) -> Pixmap {
            let r = radius.max(1);
            let n = 2 * r + 1;
            let w = pm.width() as i32;
            let h = pm.height() as i32;
            let mut tmp = vec![0; pm.data().len()];
            let mut out = pm.clone();
            for y in 0..h {
                for x in 0..w {
                    for c in 0..4 {
                        let sum: i32 = (-r..=r)
                            .map(|k| sample(pm.data(), w, h, x + k, y, c) as i32)
                            .sum();
                        tmp[idx(w, x, y, c)] = (sum / n) as u8;
                    }
                }
            }
            for y in 0..h {
                for x in 0..w {
                    for c in 0..4 {
                        let sum: i32 = (-r..=r)
                            .map(|k| sample(&tmp, w, h, x, y + k, c) as i32)
                            .sum();
                        out.data_mut()[idx(w, x, y, c)] = (sum / n) as u8;
                    }
                }
            }
            out
        }
        let mut state = 0x719eaf31_u32;
        for (w, h) in [(1, 1), (1, 17), (53, 2), (2, 53), (71, 37)] {
            let mut source = Pixmap::new(w, h).unwrap();
            for pixel in source.data_mut().as_chunks_mut::<4>().0 {
                state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                let alpha = (state >> 24) as u8;
                pixel.copy_from_slice(&[
                    (state as u8).min(alpha),
                    ((state >> 8) as u8).min(alpha),
                    ((state >> 16) as u8).min(alpha),
                    alpha,
                ]);
            }
            for radius in [-1, 0, 1, 2, 6, 20, 100] {
                let expected = reference(&source, radius);
                let mut actual = source.clone();
                box_blur(&mut actual, radius);
                assert_eq!(actual.data(), expected.data(), "{w}x{h}, radius {radius}");
                box_blur(&mut actual, (radius - 1).max(1));
                let expected_twice = reference(&expected, (radius - 1).max(1));
                assert_eq!(
                    actual.data(),
                    expected_twice.data(),
                    "second pass {w}x{h}, radius {radius}"
                );
            }
        }
    }

    #[test]
    fn alpha_blur_before_tint_matches_full_rgba_blur() {
        let mut state = 0x381ef523_u32;
        for (w, h) in [(1, 1), (1, 19), (41, 2), (2, 41), (71, 37)] {
            let mut source = Pixmap::new(w, h).unwrap();
            for value in source.data_mut() {
                state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                *value = (state >> 24) as u8;
            }
            for sigma in [-1., 0., 0.149, 0.15, 1., 2.5, 12.2, 50., 100.] {
                for color in [Rgba::BLACK, Rgba::WHITE, Rgba::new(191, 73, 29, 157)] {
                    let mut expected = source.clone();
                    blur(&mut expected, sigma);
                    tint_alpha(&mut expected, color);
                    let mut actual = source.clone();
                    blur_alpha(&mut actual, sigma);
                    tint_alpha(&mut actual, color);
                    assert_eq!(actual.data(), expected.data(), "{w}x{h}, sigma {sigma}");
                }
            }
        }
    }

    #[test]
    fn sparse_blur_retains_full_image_kernel_domain_and_rounding() {
        for region in [
            (120, 80, 7, 11),
            (0, 0, 7, 11),
            (290, 279, 10, 21),
            (0, 137, 300, 1),
        ] {
            let mut source = Pixmap::new(300, 300).unwrap();
            let (x0, y0, width, height) = region;
            for y in y0..y0 + height {
                for x in x0..x0 + width {
                    let start = (y * 300 + x) * 4;
                    // Include nonzero RGB at alpha zero: every channel matters.
                    source.data_mut()[start..start + 4].copy_from_slice(&[91, 73, 211, 0]);
                }
            }
            for sigma in [0.15, 1., 8., 12.2, 34., 100.] {
                let radius = (sigma * 1.35_f32).round().max(1.) as i32;
                let mut expected = source.clone();
                box_blur(&mut expected, radius);
                box_blur(&mut expected, (radius - 1).max(1));
                let mut actual = source.clone();
                blur(&mut actual, sigma);
                assert_eq!(
                    actual.data(),
                    expected.data(),
                    "region {region:?}, sigma {sigma}"
                );
            }
        }
        let mut empty = Pixmap::new(300, 300).unwrap();
        blur(&mut empty, 10.);
        assert!(empty.data().iter().all(|value| *value == 0));
    }

    #[test]
    fn offset_row_copies_preserve_rounding_clipping_and_all_channels() {
        let mut source = Pixmap::new(31, 19).unwrap();
        for (index, value) in source.data_mut().iter_mut().enumerate() {
            *value = index.wrapping_mul(71) as u8;
        }
        for dx in [-50.0_f32, -30., -8.5, -0.49, 0., 0.5, 7., 30., 50.] {
            for dy in [-50.0_f32, -18., -4.5, 0., 0.5, 18., 50.] {
                let mut expected = Pixmap::new(31, 19).unwrap();
                for y in 0..19 {
                    for x in 0..31 {
                        for channel in 0..4 {
                            expected.data_mut()[idx(31, x, y, channel)] = sample(
                                source.data(),
                                31,
                                19,
                                x - dx.round() as i32,
                                y - dy.round() as i32,
                                channel,
                            );
                        }
                    }
                }
                let mut actual = source.clone();
                offset(&mut actual, dx, dy);
                assert_eq!(actual.data(), expected.data(), "offset {dx},{dy}");
            }
        }
    }

    #[test]
    fn blur_changes_pixels() {
        let mut pm = Pixmap::new(32, 32).unwrap();
        pm.data_mut().fill(0);
        let i = ((8 * 32 + 8) * 4) as usize;
        pm.data_mut()[i..i + 4].copy_from_slice(&[255, 0, 0, 255]);
        let before = pm.data().to_vec();
        blur(&mut pm, 3.0);
        assert_ne!(pm.data(), before.as_slice());
        assert!(pm.data()[3] > 0 || pm.data()[((8 * 32 + 9) * 4) + 3] > 0);
    }

    fn round_cover(x: u32, y: u32, w: u32, h: u32) -> bool {
        let px = x as f32 + 0.5 - w as f32 * 0.5;
        let py = y as f32 + 0.5 - h as f32 * 0.5;
        let radius = 8.0;
        let hx = w as f32 * 0.5 - 4.0;
        let hy = h as f32 * 0.5 - 4.0;
        let qx = px.abs() - hx + radius;
        let qy = py.abs() - hy + radius;
        qx.max(qy).min(0.0) + qx.max(0.0).hypot(qy.max(0.0)) - radius <= 0.0
    }

    fn paint(w: u32, h: u32, pixel: impl Fn(u32, u32) -> [u8; 4]) -> Pixmap {
        let mut pm = Pixmap::new(w, h).unwrap();
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                pm.data_mut()[i..i + 4].copy_from_slice(&pixel(x, y));
            }
        }
        pm
    }

    #[test]
    fn apple_glass_lens_shifts_a_gradient_and_matches_twelveux_defaults() {
        let glass = AppleGlass::default();
        assert_eq!(glass.ior, 2.0);
        assert_eq!(glass.chromatic, 0.13);
        assert_eq!(glass.edge_width, 200.0);
        assert_eq!(glass.spec_power, 55.61);
        assert_eq!(glass.spec_intensity, 0.96);
        assert_eq!(glass.fresnel_intensity, 1.2);
        assert_eq!(glass.blur, 1.2);
        assert_eq!(glass.split, 0.45);
        assert_eq!(glass.split_angle, 130.0);
        assert_eq!(glass.falloff, 168.0);
        let made = Fx::catalog()
            .iter()
            .find(|(name, _)| *name == "Apple glass")
            .unwrap()
            .1();
        assert_eq!(made, Fx::AppleGlass(AppleGlass::default()));

        let w = 64u32;
        let h = 48u32;
        assert!(round_cover(w / 2, h / 2, w, h));
        assert!(!round_cover(0, 0, w, h));
        let mut pm = paint(w, h, |x, y| {
            let a = if round_cover(x, y, w, h) { 255 } else { 0 };
            [(x * 255 / (w - 1)) as u8, (y * 255 / (h - 1)) as u8, 40, a]
        });
        let before = pm.data().to_vec();
        let stack = FilterStack {
            enabled: true,
            legacy_composite: false,
            items: vec![Fx::AppleGlass(AppleGlass::default())],
        };
        apply(&mut pm, &stack);
        let mut shifted = 0i32;
        for (old, new) in before.as_chunks::<4>().0.iter().zip(pm.data().as_chunks::<4>().0) {
            if old[3] == 0 {
                assert_eq!(old, new);
            } else {
                shifted = shifted.max(
                    (0..3)
                        .map(|c| (old[c] as i32 - new[c] as i32).abs())
                        .max()
                        .unwrap(),
                );
            }
        }
        assert!(shifted >= 8, "refracted shift was only {shifted}");

        let mut flat = paint(48, 48, |x, y| {
            let a = if round_cover(x, y, 48, 48) { 255 } else { 0 };
            [24, 70, 180, a]
        });
        let flat_before = flat.data().to_vec();
        apply(&mut flat, &stack);
        let brighter = flat_before
            .as_chunks::<4>().0.iter()
            .zip(flat.data().as_chunks::<4>().0)
            .any(|(old, new)| old[3] > 0 && (0..3).any(|c| new[c] > old[c]));
        assert!(brighter, "flat glass showed no highlight");

        let svg = svg_filter("glass", &stack, [0.0, 0.0, 32.0, 32.0]).unwrap();
        assert!(svg.contains("<feGaussianBlur"));
        assert!(svg.contains("stdDeviation=\"1.200\""));
        assert!(!svg.contains("feTurbulence"));
        assert!(!svg.contains("feDisplacementMap"));
        let notes = export_notes(&stack);
        assert!(notes.iter().any(|note| note.contains("Apple glass")));
    }

    #[test]
    fn apple_glass_round_trips_and_old_scale_fields_still_load() {
        let fx = Fx::AppleGlass(AppleGlass::default());
        let json = serde_json::to_string(&fx).unwrap();
        assert_eq!(serde_json::from_str::<Fx>(&json).unwrap(), fx);
        let old: Fx =
            serde_json::from_str(r#"{"AppleGlass":{"scale":18.0,"frequency":0.04}}"#).unwrap();
        assert_eq!(old, Fx::AppleGlass(AppleGlass::default()));
        let partial: Fx =
            serde_json::from_str(r#"{"AppleGlass":{"ior":1.25,"scale":9.0}}"#).unwrap();
        match partial {
            Fx::AppleGlass(glass) => {
                assert_eq!(glass.ior, 1.25);
                assert_eq!(glass.edge_width, 200.0);
                assert_eq!(glass.chromatic, 0.13);
                assert_eq!(glass.falloff, 168.0);
            }
            other => panic!("expected Apple glass, got {other:?}"),
        }
    }

    #[test]
    fn saturate_zero_is_grey() {
        let mut pm = solid(255, 0, 0, 255);
        color_matrix(&mut pm, &saturate_matrix(0.0));
        let p = &pm.data()[0..4];
        assert!((p[0] as i32 - p[1] as i32).abs() < 8);
    }

    #[test]
    fn svg_emits_primitives() {
        let mut s = FilterStack::default();
        s.items.push(Fx::Blur { std: 4.0 });
        s.items.push(Fx::Shadow {
            blend: crate::color::Blend::Normal,
            opacity: 1.,
            knockout: true,
            spread: 0.,
            dx: 2.0,
            dy: 3.0,
            blur: 5.0,
            color: Rgba::new(0, 0, 0, 128),
        });
        let svg = svg_filter("fx1", &s, [-40.0, -40.0, 180.0, 180.0]).unwrap();
        assert!(svg.contains("feGaussianBlur"));
        assert!(svg.contains("feOffset"));
        assert!(svg.contains("feFlood"));
        assert!(svg.contains("feComposite"));
        assert!(!svg.contains("feDropShadow"));
        assert!(svg.contains("userSpaceOnUse"));
    }

    fn cutout(w: u32, h: u32, x0: u32, y0: u32, x1: u32, y1: u32) -> Pixmap {
        let mut pm = Pixmap::new(w, h).unwrap();
        for y in y0..y1 {
            for x in x0..x1 {
                let i = ((y * w + x) * 4) as usize;
                pm.data_mut()[i..i + 4].copy_from_slice(&[200, 10, 20, 255]);
            }
        }
        pm
    }

    fn px(pm: &Pixmap, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * pm.width() + x) * 4) as usize;
        pm.data()[i..i + 4].try_into().unwrap()
    }

    #[test]
    fn dilate_grows_a_hard_cutout_without_moving_its_interior() {
        let mut pm = cutout(32, 32, 8, 8, 24, 24);
        morphology(&mut pm, false, 2.0);
        assert_eq!(px(&pm, 16, 16), [200, 10, 20, 255]);
        assert_eq!(px(&pm, 6, 16), [200, 10, 20, 255]);
        assert_eq!(px(&pm, 5, 16), [0, 0, 0, 0]);
        assert_eq!(px(&pm, 0, 0), [0, 0, 0, 0]);
    }

    #[test]
    fn erode_shrinks_a_hard_cutout_and_leaves_the_middle_put() {
        let mut pm = cutout(32, 32, 8, 8, 24, 24);
        morphology(&mut pm, true, 2.0);
        assert_eq!(px(&pm, 16, 16), [200, 10, 20, 255]);
        assert_eq!(px(&pm, 8, 16), [0, 0, 0, 0]);
        assert_eq!(px(&pm, 9, 16), [0, 0, 0, 0]);
        assert_eq!(px(&pm, 11, 16), [200, 10, 20, 255]);
    }

    #[test]
    fn erode_does_not_blank_a_solid_image() {
        let mut pm = solid(0, 180, 40, 255);
        morphology(&mut pm, true, 1.0);
        assert_eq!(px(&pm, 8, 8), [0, 180, 40, 255]);
        assert_eq!(px(&pm, 0, 0)[3], 0);
    }

    #[test]
    fn morphology_on_a_large_cutout_stays_responsive() {
        let mut pm = cutout(480, 320, 40, 30, 440, 290);
        let started = std::time::Instant::now();
        morphology(&mut pm, false, 12.0);
        morphology(&mut pm, true, 12.0);
        assert!(
            started.elapsed() < std::time::Duration::from_secs(2),
            "morphology took {:?}",
            started.elapsed()
        );
        assert_eq!(px(&pm, 240, 160), [200, 10, 20, 255]);
    }
}
