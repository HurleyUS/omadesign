//! Coordinate space and admitted bilinear coverage resampling shared by selection, export, and ML cutouts.

use crate::resources::{self, Allocation, CancellationCheck};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SelectionSpace {
    pub w: u32,
    pub h: u32,
    pub transform: tiny_skia::Transform,
}

pub fn valid_placement(transform: tiny_skia::Transform) -> bool {
    transform.is_finite()
        && (f64::from(transform.sx) * f64::from(transform.sy)
            - f64::from(transform.kx) * f64::from(transform.ky))
            != 0.
        && transform
            .invert()
            .is_some_and(|inverse| inverse.is_finite())
}

fn count(w: u32, h: u32, channels: usize) -> Result<usize, String> {
    if w == 0 || h == 0 {
        return Err("Pixel dimensions must be positive".into());
    }
    (w as usize)
        .checked_mul(h as usize)
        .and_then(|n| n.checked_mul(channels))
        .filter(|n| *n <= isize::MAX as usize / std::mem::size_of::<f32>())
        .ok_or_else(|| "Pixel dimensions overflow addressable memory".into())
}

/// Reject damaged coverage without clamping accepted authored values.
/// Args: unit samples. Returns an error for nonfinite or out-of-range data.
pub fn validate_coverage(values: &[f32]) -> Result<(), String> {
    if values
        .iter()
        .any(|v| !v.is_finite() || !(0. ..=1.).contains(v))
    {
        Err("Selection coverage must be finite and between zero and one".into())
    } else {
        Ok(())
    }
}

/// Sample a scalar grid at pixel centers with transparent samples beyond its edge.
/// Args: coverage, grid and pixel coordinate. Returns bilinear float coverage.
pub fn sample_coverage(values: &[f32], w: u32, h: u32, x: f32, y: f32) -> f32 {
    if !x.is_finite() || !y.is_finite() {
        return 0.;
    }
    let x = x - 0.5;
    let y = y - 0.5;
    let ix = x.floor();
    let iy = y.floor();
    let fx = x - ix;
    let fy = y - iy;
    let at = |dx, dy| {
        let x = ix + dx as f32;
        let y = iy + dy as f32;
        if x >= 0. && y >= 0. && x < w as f32 && y < h as f32 {
            values[y as usize * w as usize + x as usize]
        } else {
            0.
        }
    };
    if fx == 0. && fy == 0. {
        return at(0, 0);
    }
    let mix = |a: f32, b: f32, t: f32| {
        if t == 0. {
            a
        } else if t == 1. {
            b
        } else {
            a + (b - a) * t
        }
    };
    mix(mix(at(0, 0), at(1, 0), fx), mix(at(0, 1), at(1, 1), fx), fy).clamp(0., 1.)
}

/// Map a complete selection between its actual document coordinate systems.
/// Args: original samples, source and target grids, cancellation. Returns admitted full-depth coverage.
pub fn resample_coverage(
    values: &[f32],
    source: SelectionSpace,
    target: SelectionSpace,
    cancel: &dyn CancellationCheck,
) -> Result<Arc<Allocation<f32>>, String> {
    if values.len() != count(source.w, source.h, 1)?
        || !valid_placement(source.transform)
        || !valid_placement(target.transform)
    {
        return Err("Invalid selection dimensions or placement".into());
    }
    validate_coverage(values)?;
    if source == target {
        return resources::global().copy_now(values, cancel).map(Arc::new);
    }
    let transform = source
        .transform
        .invert()
        .ok_or("Selection transform is singular")?
        .pre_concat(target.transform);
    let mut out =
        resources::global().allocate_now::<f32, _>(count(target.w, target.h, 1)?, cancel)?;
    for y in 0..target.h {
        cancel.check()?;
        for x in 0..target.w {
            let mut p = tiny_skia::Point::from_xy(x as f32 + 0.5, y as f32 + 0.5);
            transform.map_point(&mut p);
            out.as_mut_slice()[(y * target.w + x) as usize] =
                sample_coverage(values, source.w, source.h, p.x, p.y);
        }
    }
    Ok(Arc::new(out))
}
