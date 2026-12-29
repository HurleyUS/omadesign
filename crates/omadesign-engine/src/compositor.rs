//! One geometry, two outputs: the live canvas and PNG export.
mod artwork_masks;
#[doc(hidden)]
pub use artwork_masks::raster_export_document;

#[cfg(test)]
mod appearance_tests;
mod bounded_blit;
pub(crate) mod cache_admission;
#[cfg(feature = "test-support")]
#[doc(hidden)]
pub mod effects_cache;
#[cfg(not(feature = "test-support"))]
mod effects_cache;
mod frames;
mod groups;
#[doc(hidden)]
pub mod layer_merge;
mod mask_cache;
mod motion_scene;
mod svg_effects;
thread_local! {static MOTION_ERROR:std::cell::RefCell<Option<String>>=const {std::cell::RefCell::new(None)};}

/// Read the last live scene error. Returns a named error for the motion controls.
pub fn motion_error() -> Option<String> {
    MOTION_ERROR.with(|e| e.borrow().clone())
}
#[doc(hidden)]
pub mod interaction;
#[cfg(test)]
mod performance_tests;
#[cfg(feature = "test-support")]
#[doc(hidden)]
pub mod surface_cache;
#[cfg(not(feature = "test-support"))]
mod surface_cache;

/// Give a newly active or edited document an immediate chance to populate the
/// bounded effect caches without discarding exact pixels that remain useful.
#[doc(hidden)]
pub fn reset_effect_admission() {
    effects_cache::reset_admission();
    surface_cache::reset_admission();
    crate::filter::reset_appearance_admission();
}

use crate::color::Rgba;
use crate::document::{Document, Fill, Layer, LayerKind, Shape};
use crate::geom::{Geom, Pt};
use crate::motion::Pose;
use std::collections::HashMap;
use tiny_skia::{
    FillRule, GradientStop, LinearGradient, Paint, PathBuilder, Pixmap, PixmapPaint, Point,
    RadialGradient, SpreadMode, Stroke as SkStroke, StrokeDash, Transform,
};

/// Canvas camera. `offset` is in **canvas-widget pixels** (0,0 = top-left of
/// the canvas, not the window). Mixing window coordinates here is what made
/// selection handles sit off the filled shape.
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct View {
    pub scale: f32,
    pub offset: Pt,
}

impl Default for View {
    fn default() -> Self {
        Self {
            scale: 1.0,
            offset: Pt::ZERO,
        }
    }
}

impl View {
    pub fn to_screen(self, p: Pt) -> Pt {
        Pt::new(
            p.x * self.scale + self.offset.x,
            p.y * self.scale + self.offset.y,
        )
    }

    pub fn to_world(self, p: Pt) -> Pt {
        Pt::new(
            (p.x - self.offset.x) / self.scale,
            (p.y - self.offset.y) / self.scale,
        )
    }

    /// Window-space pointer → world, given the canvas widget's top-left.
    pub fn pointer_to_world(self, canvas_origin: Pt, pointer: Pt) -> Pt {
        self.to_world(Pt::new(
            pointer.x - canvas_origin.x,
            pointer.y - canvas_origin.y,
        ))
    }

    /// World → window-space, given the canvas widget's top-left.
    pub fn world_to_window(self, canvas_origin: Pt, world: Pt) -> Pt {
        let s = self.to_screen(world);
        Pt::new(s.x + canvas_origin.x, s.y + canvas_origin.y)
    }

    pub fn zoom_at(&mut self, screen: Pt, factor: f32) {
        let world = self.to_world(screen);
        self.scale = (self.scale * factor).clamp(0.000001, 64.0);
        self.offset = screen - world * self.scale;
    }

    pub fn fit(&mut self, doc: Pt, viewport: crate::geom::Bounds) {
        if viewport.width() < 1.0 || viewport.height() < 1.0 {
            return;
        }
        self.scale = ((viewport.width() / doc.x).min(viewport.height() / doc.y) * 0.90)
            .clamp(0.000001, 64.0);
        let scaled = doc * self.scale;
        self.offset = viewport.center() - scaled * 0.5;
    }

    /// Fit `world` into the canvas viewport (canvas-local pixels, origin at 0).
    pub fn zoom_to(&mut self, world: crate::geom::Bounds, viewport: crate::geom::Bounds) {
        let ww = world.width();
        let wh = world.height();
        if ww < 1e-3 || wh < 1e-3 || viewport.width() < 1.0 || viewport.height() < 1.0 {
            return;
        }
        self.scale = (viewport.width() / ww)
            .min(viewport.height() / wh)
            .clamp(0.000001, 64.0);
        self.offset = viewport.center() - world.center() * self.scale;
    }

    fn transform(self) -> Transform {
        Transform::from_row(
            self.scale,
            0.0,
            0.0,
            self.scale,
            self.offset.x,
            self.offset.y,
        )
    }
}

const CHECKER_A: Rgba = Rgba {
    r: 0xE9,
    g: 0xE9,
    b: 0xE9,
    a: 255,
};
const CHECKER_B: Rgba = Rgba {
    r: 0xCF,
    g: 0xCF,
    b: 0xCF,
    a: 255,
};

static CANVAS_BG_PACKED: std::sync::atomic::AtomicU32 =
    std::sync::atomic::AtomicU32::new(0x00_22_26_2C);

pub fn set_canvas_bg(r: u8, g: u8, b: u8) {
    CANVAS_BG_PACKED.store(
        ((r as u32) << 16) | ((g as u32) << 8) | b as u32,
        std::sync::atomic::Ordering::Relaxed,
    );
}

fn canvas_bg() -> Rgba {
    let n = CANVAS_BG_PACKED.load(std::sync::atomic::Ordering::Relaxed);
    Rgba::rgb(
        ((n >> 16) & 0xFF) as u8,
        ((n >> 8) & 0xFF) as u8,
        (n & 0xFF) as u8,
    )
}

pub struct Draft<'a> {
    pub preview: Option<&'a Shape>,
    pub brush: Option<(usize, &'a Pixmap, f32)>,
}

impl Draft<'static> {
    pub fn none() -> Self {
        Self {
            preview: None,
            brush: None,
        }
    }
}

/// The color a person sees at `at`, from every visible layer. Empty space outside
/// the page is `None`. Artboard paper counts.
pub fn sample_color(doc: &Document, at: Pt) -> Option<Rgba> {
    let mut pm = Pixmap::new(1, 1)?;
    let view = View {
        scale: 1.0,
        offset: Pt::new(0.5 - at.x, 0.5 - at.y),
    };
    draw_plates(&mut pm, doc, view);
    groups::draw(&mut pm, doc, view.transform(), &Draft::none(), None, None).ok()?;
    motion_scene::draw(
        &mut pm,
        doc,
        motion_scene::DrawFrame {
            transform: view.transform(),
            time: 0.,
            depth: 0,
            poses: &HashMap::new(),
        },
        &mut || true,
        &mut motion_scene::Budget::default(),
    )
    .ok()?;
    let px = pm.pixel(0, 0)?;
    if px.alpha() == 0 {
        return None;
    }
    let color = px.demultiply();
    Some(Rgba::new(
        color.red(),
        color.green(),
        color.blue(),
        color.alpha(),
    ))
}

pub fn render_view(
    doc: &Document,
    view: View,
    screen_w: u32,
    screen_h: u32,
    draft: Draft<'_>,
) -> Option<Pixmap> {
    render_view_posed(doc, view, screen_w, screen_h, draft, None, None)
}

pub fn render_view_posed(
    doc: &Document,
    view: View,
    screen_w: u32,
    screen_h: u32,
    draft: Draft<'_>,
    motion_t: Option<f32>,
    overrides: Option<&HashMap<u64, Pose>>,
) -> Option<Pixmap> {
    let mut pm = Pixmap::new(screen_w, screen_h)?;
    fill_solid(
        &mut pm,
        0.0,
        0.0,
        screen_w as f32,
        screen_h as f32,
        canvas_bg(),
    );
    draw_plates(&mut pm, doc, view);

    let t = view.transform();
    let mut poses = motion_t
        .and_then(|time| doc.motion.evaluate_frame(time, &mut || true).ok())
        .unwrap_or_default();
    if let Some(overrides) = overrides {
        poses.extend(overrides.iter().map(|(id, pose)| (*id, *pose)));
    }
    if let Err(error) = groups::draw(&mut pm, doc, t, &draft, motion_t, Some(&poses)) {
        MOTION_ERROR.with(|current| *current.borrow_mut() = Some(error));
        return None;
    }
    let scene_result = motion_scene::draw(
        &mut pm,
        doc,
        motion_scene::DrawFrame {
            transform: t,
            time: motion_t.unwrap_or(0.),
            depth: 0,
            poses: &poses,
        },
        &mut || true,
        &mut motion_scene::Budget::default(),
    );
    MOTION_ERROR.with(|e| *e.borrow_mut() = scene_result.err());
    crate::deep_color::tagged::finish(&mut pm, doc.color_tag);
    crate::channels::spot::overlay(&mut pm, &doc.channels, t);
    Some(pm)
}

#[doc(hidden)]
pub fn render_export(doc: &Document, scale: u32) -> Result<Pixmap, String> {
    render_export_sized(doc, crate::export::RenderSize::legacy(doc, scale))
}

/// Draw the existing still frame at a checked pixel size and fractional scale.
/// Args: document and resolved output size. Returns the same plates, layer tree and time-zero scene.
pub(crate) fn render_export_sized(
    doc: &Document,
    size: crate::export::RenderSize,
) -> Result<Pixmap, String> {
    admit_precise_export(doc)?;
    let (s, w, h) = (size.factor, size.width, size.height);
    if (doc.motion.scene3d.is_some() || !doc.motion.compositions.is_empty())
        && w as u64 * h as u64 > 16_000_000
    {
        return Err("ScenePixels: at most 16 million output pixels".into());
    }
    let mut pm = Pixmap::new(w, h).ok_or("could not allocate export pixmap")?;
    draw_export_plates(&mut pm, doc, s);
    let t = Transform::from_scale(s, s);
    groups::draw(&mut pm, doc, t, &Draft::none(), None, None)?;
    let spot_view = t;
    motion_scene::draw(
        &mut pm,
        doc,
        motion_scene::DrawFrame {
            transform: t,
            time: 0.,
            depth: 0,
            poses: &HashMap::new(),
        },
        &mut || true,
        &mut motion_scene::Budget::default(),
    )?;
    crate::deep_color::tagged::finish(&mut pm, doc.color_tag);
    crate::channels::spot::overlay(&mut pm, &doc.channels, spot_view);
    Ok(pm)
}

/// Refuse an authored native document at an RGBA8 render boundary.
/// Args: original document. Returns an explicit precision error before any fallback work.
pub(crate) fn admit_precise_export(doc: &Document) -> Result<(), String> {
    if crate::motion::compositions::documents(doc)?
        .into_iter()
        .any(crate::deep_color::has_native)
    {
        return Err("This RGBA8 renderer cannot preserve native pixel or mask precision. Use the float compositor, PSD or TIFF, or convert an explicit document copy to 8-bit.".into());
    }
    Ok(())
}

/// Bounded still preview using exactly the still export's plates and scene.
#[doc(hidden)]
pub fn render_export_preview(doc: &Document, max_edge: u32) -> Result<Pixmap, String> {
    let s = (max_edge.max(1) as f32 / doc.width.max(doc.height).max(1.)).min(1.);
    let w = (doc.width * s).round().max(1.) as u32;
    let h = (doc.height * s).round().max(1.) as u32;
    let mut pm = Pixmap::new(w, h).ok_or("Could not allocate export preview")?;
    draw_export_plates(&mut pm, doc, s);
    groups::draw(
        &mut pm,
        doc,
        Transform::from_scale(s, s),
        &Draft::none(),
        None,
        None,
    )?;
    motion_scene::draw(
        &mut pm,
        doc,
        motion_scene::DrawFrame {
            transform: Transform::from_scale(s, s),
            time: 0.,
            depth: 0,
            poses: &HashMap::new(),
        },
        &mut || true,
        &mut motion_scene::Budget::default(),
    )?;
    crate::deep_color::tagged::finish(&mut pm, doc.color_tag);
    crate::channels::spot::overlay(&mut pm, &doc.channels, Transform::from_scale(s, s));
    Ok(pm)
}

/// Export one frame at a motion time.
///
/// Same plates and `groups::draw` as still export, with the pose evaluated at `time`.
/// Transparent frames stay empty behind the artwork. Opaque frames are painted on white first.
pub fn render_export_at(
    doc: &Document,
    scale: f32,
    time: f32,
    transparent: bool,
) -> Result<Pixmap, String> {
    render_export_at_cancellable(doc, scale, time, transparent, &mut || true)
}

/// Render a motion frame with a shared expression budget and cancellation.
/// Args: document, scale, sample time, alpha policy and keep-going callback. Returns pixels or a named error.
pub fn render_export_at_cancellable(
    doc: &Document,
    scale: f32,
    time: f32,
    transparent: bool,
    keep: &mut dyn FnMut() -> bool,
) -> Result<Pixmap, String> {
    crate::motion::compositions::validate(doc)?;
    admit_precise_export(doc)?;
    if !keep() {
        return Err("Cancelled: render cancelled".into());
    }
    let s = if scale.is_finite() {
        scale.clamp(0.1, 8.0)
    } else {
        1.0
    };
    let time = if time.is_finite() { time } else { 0.0 };
    let poses = doc
        .motion
        .evaluate_frame(time, keep)
        .map_err(|e| e.to_string())?;
    let w = (doc.width * s).round().max(1.0) as u32;
    let h = (doc.height * s).round().max(1.0) as u32;
    if (doc.motion.scene3d.is_some() || !doc.motion.compositions.is_empty())
        && w as u64 * h as u64 > 16_000_000
    {
        return Err("ScenePixels: at most 16 million output pixels".into());
    }
    let mut pm = Pixmap::new(w, h).ok_or("could not allocate export pixmap")?;
    if !transparent {
        pm.fill(tiny_skia::Color::WHITE);
        if !doc.transparent {
            draw_export_plates(&mut pm, doc, s);
        }
    }
    let t = Transform::from_scale(s, s);
    groups::draw(&mut pm, doc, t, &Draft::none(), Some(time), Some(&poses))?;
    motion_scene::draw(
        &mut pm,
        doc,
        motion_scene::DrawFrame {
            transform: t,
            time,
            depth: 0,
            poses: &poses,
        },
        keep,
        &mut motion_scene::Budget::default(),
    )?;
    if !keep() {
        return Err("Cancelled: render cancelled".into());
    }
    crate::deep_color::tagged::finish(&mut pm, doc.color_tag);
    crate::channels::spot::overlay(&mut pm, &doc.channels, t);
    Ok(pm)
}

pub fn export_png(doc: &Document, scale: u32) -> Result<Vec<u8>, String> {
    if crate::deep_color::has_native(doc) {
        return crate::export::encode(
            &crate::export::Source::Document(doc.clone()),
            crate::export::Settings {
                format: crate::export::Format::Png,
                scale,
                ai: None,
            },
            &crate::ml::NoProgress,
        )
        .map(|out| out.0);
    }
    let pm = render_export(doc, scale)?;
    if doc.color_tag == Some(crate::deep_color::tagged::ColorTag::Gray) {
        return crate::deep_color::tagged::encode_gray_png(&pm);
    }
    pm.encode_png().map_err(|e| e.to_string())
}

pub fn export_png_bounds(
    doc: &Document,
    scale: u32,
    bounds: crate::geom::Bounds,
) -> Result<Vec<u8>, String> {
    let s = scale.clamp(1, 8) as f32;
    let full = render_export(doc, scale)?;
    let x = (bounds.min.x * s).floor().max(0.0) as u32;
    let y = (bounds.min.y * s).floor().max(0.0) as u32;
    let w = (bounds.width() * s).ceil().max(1.0) as u32;
    let h = (bounds.height() * s).ceil().max(1.0) as u32;
    let w = w.min(full.width().saturating_sub(x)).max(1);
    let h = h.min(full.height().saturating_sub(y)).max(1);
    let mut crop = Pixmap::new(w, h).ok_or("could not allocate frame pixmap")?;
    crop.fill(tiny_skia::Color::TRANSPARENT);
    crop.draw_pixmap(
        -(x as i32),
        -(y as i32),
        full.as_ref(),
        &tiny_skia::PixmapPaint::default(),
        Transform::identity(),
        None,
    );
    crop.encode_png().map_err(|e| e.to_string())
}

/// Export only the selected frame and its descendants, independent of artboard bounds.
pub fn export_frame_png(
    doc: &Document,
    layer: usize,
    frame_id: u64,
    scale: u32,
) -> Result<Vec<u8>, String> {
    let frame = crate::layout_export::frame_document(doc, layer, frame_id)?;
    export_png(&frame, scale)
}

pub fn export_jpeg(doc: &Document, scale: u32, quality: u8) -> Result<Vec<u8>, String> {
    let pm = render_export(doc, scale)?;
    let mut rgb = Vec::with_capacity(pm.width() as usize * pm.height() as usize * 3);
    for pixel in pm.pixels() {
        let white = 255 - pixel.alpha();
        rgb.extend_from_slice(&[
            pixel.red().saturating_add(white),
            pixel.green().saturating_add(white),
            pixel.blue().saturating_add(white),
        ]);
    }
    let mut buf = Vec::new();
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, quality.max(1));
    enc.encode(
        &rgb,
        pm.width(),
        pm.height(),
        image::ExtendedColorType::Rgb8,
    )
    .map_err(|e| e.to_string())?;
    Ok(buf)
}

#[derive(Clone, Copy)]
struct LayerRender<'a> {
    brush: Option<(&'a Pixmap, f32)>,
    preview: Option<&'a Shape>,
    motion_t: Option<f32>,
    doc: &'a Document,
    overrides: Option<&'a HashMap<u64, Pose>>,
    sources: &'a std::collections::HashSet<crate::artwork_mask::MaskSource>,
}

fn draw_layer(pm: &mut Pixmap, layer: &Layer, t: Transform, ctx: LayerRender<'_>) {
    let LayerRender {
        motion_t,
        doc,
        overrides,
        ..
    } = ctx;
    let mask_view = t;
    let raster_pose = layer
        .kind
        .pixels()
        .map(|_| pose_of(layer.id, motion_t, doc, overrides));
    let t = if let Some(pose) = raster_pose {
        t.pre_concat(pose.to_skia(layer.kind.raster_bounds().unwrap().center()))
    } else {
        t
    };
    let opacity = raster_pose
        .and_then(|pose| pose.opacity)
        .unwrap_or(layer.opacity);
    if opacity <= 0.0 || masked_outside_view(layer, t, pm.width(), pm.height()) {
        return;
    }
    let mut filters = layer.filters.clone();
    crate::filter::scale(&mut filters, t.get_scale().0);
    let filtered = filters.active();
    // A regular layer is an isolated compositing container, including at 100%.
    // Without this, lowering opacity would change a child's blend backdrop.
    let blended_content = layer.kind.shapes().is_some_and(|shapes| {
        shapes.iter().any(|shape| {
            shape.blend != crate::color::Blend::Normal || shape.filters.blends_backdrop()
        })
    });
    if blended_content
        || layer.mask.is_some()
        || !layer.artwork_masks.is_empty()
        || filtered
        || layer.fill_opacity < 1.0
        || opacity < 1.0
        || layer.blend != crate::color::Blend::Normal
    {
        let Some(region) = layer_region(layer, t, ctx, [pm.width(), pm.height()]) else {
            return;
        };
        let placement = Transform::from_translate(region.x() as f32, region.y() as f32);
        let t = Transform::from_translate(-(region.x() as f32), -(region.y() as f32)).pre_concat(t);
        let Some(mut temp) = Pixmap::new(region.width(), region.height()) else {
            return;
        };
        draw_content(
            &mut temp,
            layer,
            t,
            1.0,
            tiny_skia::BlendMode::SourceOver,
            ctx,
        );
        if let Some(mask) = &layer.mask {
            let _ = mask.with_pm(|mask_pm| {
                let Some(mut placed) = Pixmap::new(temp.width(), temp.height()) else {
                    return;
                };
                placed.draw_pixmap(
                    0,
                    0,
                    mask_pm.as_ref(),
                    &PixmapPaint {
                        quality: tiny_skia::FilterQuality::Bilinear,
                        ..Default::default()
                    },
                    t.pre_concat(layer_pixel_transform(layer)),
                    None,
                );
                let m =
                    tiny_skia::Mask::from_pixmap(placed.as_ref(), tiny_skia::MaskType::Luminance);
                temp.apply_mask(&m);
            });
        }
        let live = artwork_masks::render(
            &layer.artwork_masks,
            doc,
            mask_view,
            pm.width(),
            pm.height(),
            motion_t,
            overrides,
        );
        if filters.independent() || layer.fill_opacity < 1. || layer.blend_interior {
            crate::filter::composite(
                pm,
                temp,
                &filters,
                placement,
                layer.blend.to_skia(),
                opacity,
                layer.fill_opacity,
                layer.blend_interior,
                live.as_ref(),
            );
            return;
        }
        let cached;
        let (pixels, coverage) = if filtered {
            cached = surface_cache::render(layer.id, temp, &filters);
            (cached.as_ref(), surface_cache::bounds(layer.id, &cached))
        } else {
            (&temp, bounded_blit::bounds(temp.as_ref()))
        };
        if let Some(mask) = &live {
            pm.draw_pixmap(
                0,
                0,
                pixels.as_ref(),
                &PixmapPaint {
                    opacity: opacity.clamp(0., 1.),
                    blend_mode: layer.blend.to_skia(),
                    ..Default::default()
                },
                placement,
                Some(mask),
            );
        } else {
            bounded_blit::draw(
                pm,
                pixels.as_ref(),
                coverage,
                opacity,
                layer.blend,
                placement,
            );
        }
    } else {
        draw_content(pm, layer, t, opacity, layer.blend.to_skia(), ctx);
    }
}

/// Isolated, unfiltered layers need transparent storage only around their content.
/// Frame hierarchies and layer effects keep the complete surface: their clipping,
/// sampling domain, and effect padding belong to the subtree as a whole.
fn layer_region(
    layer: &Layer,
    transform: Transform,
    ctx: LayerRender<'_>,
    extent: [u32; 2],
) -> Option<tiny_skia::IntRect> {
    let LayerRender {
        brush,
        preview,
        motion_t: motion,
        doc,
        overrides,
        ..
    } = ctx;
    let [width, height] = extent;
    let full = || tiny_skia::IntRect::from_xywh(0, 0, width, height);
    if layer.filters.active() {
        return full();
    }
    let bounds = match &layer.kind {
        LayerKind::Vector { shapes } => {
            if shapes
                .iter()
                .any(|shape| shape.layout.frame || shape.layout.parent.is_some())
            {
                return full();
            }
            let mut bounds: Option<crate::geom::Bounds> = None;
            for shape in shapes
                .iter()
                .chain(preview)
                .filter(|shape| shape.visible && !shape.guide)
            {
                let pose = pose_of(shape.id, motion, doc, overrides);
                if pose.opacity.unwrap_or(shape.opacity) <= 0.0 {
                    continue;
                }
                let Some(next) = shape_screen_bounds(shape, transform, pose) else {
                    return full();
                };
                bounds = Some(bounds.map_or(next, |bounds| bounds.union(next)));
                if bounds.is_some_and(|bounds| {
                    bounds.min.x <= 2.0
                        && bounds.min.y <= 2.0
                        && bounds.max.x >= width as f32 - 2.0
                        && bounds.max.y >= height as f32 - 2.0
                }) {
                    return full();
                }
            }
            bounds?
        }
        LayerKind::Raster { pixels, .. } => {
            let w = brush.map_or(pixels.w, |(pm, _)| pixels.w.max(pm.width()));
            let h = brush.map_or(pixels.h, |(pm, _)| pixels.h.max(pm.height()));
            let bounds = crate::geom::Bounds::from_min_size(
                Pt::new(-1.0, -1.0),
                Pt::new(w as f32 + 2.0, h as f32 + 2.0),
            );
            let Some(bounds) =
                transformed_bounds(bounds, transform.pre_concat(layer_pixel_transform(layer)))
            else {
                return full();
            };
            bounds
        }
    }
    .inflate(2.0);
    let left = bounds.min.x.floor().max(0.0).min(width as f32) as i32;
    let top = bounds.min.y.floor().max(0.0).min(height as f32) as i32;
    let right = bounds.max.x.ceil().max(0.0).min(width as f32) as i32;
    let bottom = bounds.max.y.ceil().max(0.0).min(height as f32) as i32;
    tiny_skia::IntRect::from_ltrb(left, top, right, bottom)
}

/// A mask bounds all output unless a filter expands or replaces the masked pixels.
fn masked_outside_view(layer: &Layer, view: Transform, width: u32, height: u32) -> bool {
    if layer.filters.active() || layer.svg_filter.is_some() {
        return false;
    }
    let Some(mask) = &layer.mask else {
        return false;
    };
    let mut corners = [
        tiny_skia::Point::from_xy(-1., -1.),
        tiny_skia::Point::from_xy(mask.w as f32 + 1., -1.),
        tiny_skia::Point::from_xy(mask.w as f32 + 1., mask.h as f32 + 1.),
        tiny_skia::Point::from_xy(-1., mask.h as f32 + 1.),
    ];
    view.pre_concat(layer_pixel_transform(layer))
        .map_points(&mut corners);
    corners.iter().all(|p| p.x < 0.)
        || corners.iter().all(|p| p.y < 0.)
        || corners.iter().all(|p| p.x > width as f32)
        || corners.iter().all(|p| p.y > height as f32)
}

/// Map a layer's native pixels (and its mask) into document coordinates.
pub fn layer_pixel_transform(layer: &Layer) -> Transform {
    let LayerKind::Raster {
        pixels,
        origin,
        size,
        rotation,
        shear,
    } = &layer.kind
    else {
        return if let Some(mask) = &layer.mask
            && layer.mask_size.x > 0.0
            && layer.mask_size.y > 0.0
        {
            Transform::from_translate(layer.mask_origin.x, layer.mask_origin.y).pre_scale(
                layer.mask_size.x / mask.w.max(1) as f32,
                layer.mask_size.y / mask.h.max(1) as f32,
            )
        } else {
            Transform::identity()
        };
    };
    let dimensions = if size.x.abs() > 0.5 && size.y.abs() > 0.5 {
        *size
    } else {
        Pt::new(pixels.w as f32, pixels.h as f32)
    };
    let mut transform = Transform::from_translate(origin.x, origin.y).pre_scale(
        dimensions.x / pixels.w.max(1) as f32,
        dimensions.y / pixels.h.max(1) as f32,
    );
    if rotation.abs() > 1e-5 {
        let centre = *origin + dimensions * 0.5;
        transform = Transform::from_translate(centre.x, centre.y)
            .pre_concat(Transform::from_rotate(rotation.to_degrees()))
            .pre_concat(Transform::from_translate(-centre.x, -centre.y))
            .pre_concat(transform);
    }
    if shear.abs() > 1e-4 {
        let slope = *shear / dimensions.y.max(1.0);
        let shear_xf = Transform::from_row(1.0, 0.0, slope, 1.0, -slope * origin.y, 0.0);
        transform = shear_xf.pre_concat(transform);
    }
    transform
}

fn draw_content(
    pm: &mut Pixmap,
    layer: &Layer,
    t: Transform,
    opacity: f32,
    blend: tiny_skia::BlendMode,
    ctx: LayerRender<'_>,
) {
    let LayerRender {
        brush,
        preview,
        motion_t,
        doc,
        overrides,
        sources,
    } = ctx;
    match &layer.kind {
        LayerKind::Vector { shapes } => {
            frames::draw(
                pm,
                shapes,
                frames::FrameStyle {
                    transform: t,
                    opacity,
                    blend,
                    mask: None,
                    view: t,
                    depth: 0,
                },
                frames::SceneContext {
                    motion: motion_t,
                    doc,
                    overrides,
                    sources,
                },
            );
            if let Some(p) = preview
                && p.visible
                && !p.guide
            {
                let pose = pose_of(p.id, motion_t, doc, overrides);
                draw_shape(pm, p, t, opacity * 0.85, blend, pose);
            }
        }
        LayerKind::Raster { pixels, .. } => {
            let xf = t.pre_concat(layer_pixel_transform(layer));
            let reveal = pose_of(layer.id, motion_t, doc, overrides)
                .fill_reveal
                .unwrap_or(1.0)
                .clamp(0.0, 1.0);
            if reveal <= 0.0 {
                return;
            }
            let mask = if reveal < 1.0 {
                let Some(mut mask) = tiny_skia::Mask::new(pm.width(), pm.height()) else {
                    return;
                };
                let rect = tiny_skia::Rect::from_xywh(
                    0.0,
                    pixels.h as f32 * (1.0 - reveal),
                    pixels.w as f32,
                    pixels.h as f32 * reveal,
                )
                .unwrap();
                mask.fill_path(
                    &tiny_skia::PathBuilder::from_rect(rect),
                    tiny_skia::FillRule::Winding,
                    true,
                    xf,
                );
                Some(mask)
            } else {
                None
            };
            let _ = pixels.with_pm(|src| {
                pm.draw_pixmap(
                    0,
                    0,
                    src.as_ref(),
                    &PixmapPaint {
                        opacity: opacity.clamp(0.0, 1.0),
                        blend_mode: blend,
                        quality: tiny_skia::FilterQuality::Bilinear,
                    },
                    xf,
                    mask.as_ref(),
                );
            });
            if let Some((buf, flow)) = brush {
                pm.draw_pixmap(
                    0,
                    0,
                    buf.as_ref(),
                    &PixmapPaint {
                        opacity: (opacity * flow).clamp(0.0, 1.0),
                        blend_mode: blend,
                        ..Default::default()
                    },
                    xf,
                    mask.as_ref(),
                );
            }
        }
    }
}

fn pose_of(
    id: u64,
    motion_t: Option<f32>,
    doc: &Document,
    overrides: Option<&HashMap<u64, Pose>>,
) -> Pose {
    if let Some(p) = overrides.and_then(|m| m.get(&id)).copied() {
        return p;
    }
    if let Some(t) = motion_t {
        return doc.motion.pose(id, t);
    }
    Pose::identity()
}

fn draw_shape(
    pm: &mut Pixmap,
    shape: &Shape,
    t: Transform,
    opacity: f32,
    blend: tiny_skia::BlendMode,
    pose: Pose,
) {
    draw_shape_masked(pm, shape, t, opacity, blend, pose, None);
}

#[doc(hidden)]
pub fn shape_mask_transform(shape: &Shape) -> Transform {
    let b = shape.geom.bbox();
    let mask = shape.mask.as_ref();
    let w = mask.map_or(b.width().ceil().max(1.0), |p| p.w as f32);
    let h = mask.map_or(b.height().ceil().max(1.0), |p| p.h as f32);
    Transform::from_rotate_at(shape.rotation.to_degrees(), b.center().x, b.center().y)
        .pre_translate(b.min.x, b.min.y)
        .pre_scale(b.width().max(1e-6) / w, b.height().max(1e-6) / h)
}

fn object_mask(
    pm: &Pixmap,
    shape: &Shape,
    t: Transform,
    pose: Pose,
    parent: Option<&tiny_skia::Mask>,
) -> Option<std::sync::Arc<tiny_skia::Mask>> {
    let pixels = shape.mask.as_ref()?;
    let transform = t
        .pre_concat(pose.to_skia(shape.world_bbox().center()))
        .pre_concat(shape_mask_transform(shape));
    let mut mask = pixels.with_pm(|source| {
        mask_cache::render(shape.id, source, pm.width(), pm.height(), transform)
    })??;
    if let Some(parent) = parent {
        // A parent's coverage can change independently. Keep the reusable own
        // mask immutable, and combine the current parent only for this draw.
        for (a, b) in std::sync::Arc::make_mut(&mut mask)
            .data_mut()
            .iter_mut()
            .zip(parent.data())
        {
            *a = ((u16::from(*a) * u16::from(*b) + 127) / 255) as u8;
        }
    }
    Some(mask)
}

/// Transform a shape's coordinates through its outer frame rotations.
#[doc(hidden)]
pub fn shape_parent_transform(doc: &Document, layer: usize, id: u64) -> Transform {
    shape_parent_transform_with(doc, layer, id, |_| Pose::identity())
}

/// Place a frame's contents in its caller's coordinate system.
/// Args: frame, inherited transform and current pose. Returns the same placement used by frame painting.
#[doc(hidden)]
pub fn frame_transform(shape: &Shape, inherited: Transform, pose: Pose) -> Transform {
    let center = shape.geom.bbox().center();
    inherited
        .pre_concat(pose.to_skia(shape.world_bbox().center()))
        .pre_concat(Transform::from_rotate_at(
            shape.rotation.to_degrees(),
            center.x,
            center.y,
        ))
}

/// Place coordinates through the current ancestor frames.
/// Args: document, layer, shape ID and pose sampler. Returns the inherited frame placement.
#[doc(hidden)]
pub fn shape_parent_transform_with(
    doc: &Document,
    layer: usize,
    id: u64,
    pose: impl Fn(u64) -> Pose,
) -> Transform {
    let mut transform = Transform::identity();
    let mut parent = doc.find_shape(layer, id).and_then(|s| s.layout.parent);
    for _ in 0..64 {
        let Some(frame) = parent.and_then(|id| doc.find_shape(layer, id)) else {
            break;
        };
        transform =
            frame_transform(frame, Transform::identity(), pose(frame.id)).pre_concat(transform);
        parent = frame.layout.parent;
    }
    transform
}

/// Transparent item silhouette, without canvas or artboard backgrounds.
#[doc(hidden)]
pub fn item_alpha(
    doc: &Document,
    index: usize,
    id: Option<u64>,
    transform: Transform,
    w: u32,
    h: u32,
) -> Option<Vec<u8>> {
    let mut pm = Pixmap::new(w, h)?;
    if let Some(id) = id {
        frames::draw_item(&mut pm, doc, index, id, transform, None, None);
    } else {
        groups::draw_item(&mut pm, doc, index, transform, None, None).ok()?;
    }
    groups::apply_clipping_mask(&mut pm, doc, index, transform, None, None).ok()?;
    Some(pm.pixels().iter().map(|p| p.alpha()).collect())
}

/// Test live clipping transparency at the same point used by native object selection.
/// Args: document, layer index, world point and optional current animation/poses. Returns false for hidden/empty clipping coverage.
pub(crate) fn clipping_visible_at(
    doc: &Document,
    index: usize,
    point: Pt,
    motion: Option<f32>,
    overrides: Option<&HashMap<u64, Pose>>,
) -> bool {
    for base in doc.clipping_bases(index) {
        if !doc.layer_visible(base) {
            return false;
        }
        let Some(mut pixels) = Pixmap::new(1, 1) else {
            return false;
        };
        let transform = Transform::from_translate(0.5 - point.x, 0.5 - point.y);
        if groups::clipping_base(&mut pixels, doc, base, transform, motion, overrides).is_err()
            || pixels.data()[3] <= 8
        {
            return false;
        }
    }
    true
}

/// Paint the keyed fill, stroke width, and gradient angle onto a copy of the design.
/// Apply the native animated paint channels.
/// Args: editable shape and sampled pose. Updates its gradient and stroke paint.
pub(crate) fn posed_paint(shape: &mut Shape, pose: Pose) {
    if let Some(offset) = pose.gradient_angle.filter(|offset| offset.abs() > 1e-3) {
        tilt_gradient(shape, offset);
    }
    if let Some(color) = pose.fill_color {
        recolor_fill(&mut shape.style.fill, color);
    }
    if let Some(stroke) = &mut shape.style.stroke {
        if let Some(extra) = pose.stroke_width.filter(|extra| extra.abs() > 1e-3) {
            stroke.width = (stroke.width + extra).max(0.0);
        }
        if pose.dash.is_some() || pose.gap.is_some() || pose.dash_length.is_some() {
            let (on, off) = stroke.dash.unwrap_or((0.0, 0.0));
            let on = (on + pose.dash.unwrap_or(0.0)).max(0.0);
            let off = (off + pose.gap.unwrap_or(0.0)).max(0.0);
            if on > 0.05 || off > 0.05 {
                stroke.dash = Some((on, off));
            }
            stroke.dash_offset += pose.dash_length.unwrap_or(0.0);
        }
    }
}

/// Replace the visible fill color and leave the fill type alone.
fn recolor_fill(fill: &mut Fill, color: crate::color::Rgba) {
    match fill {
        Fill::Solid(slot) => *slot = color,
        Fill::Linear { c0, .. } | Fill::Radial { c0, .. } => *c0 = color,
        Fill::Gradient(gradient) => {
            if let Some(stop) = gradient.stops.first_mut() {
                stop.color = color;
            }
        }
        Fill::None | Fill::Pattern(_) => *fill = Fill::Solid(color),
    }
}

/// Rotate a shape's gradient by `offset` degrees. The saved design stays put.
fn tilt_gradient(shape: &mut Shape, offset: f32) {
    let bounds = shape.geom.bbox();
    if let Fill::Gradient(gradient) = &mut shape.style.fill {
        let rest = gradient.angle(bounds);
        gradient.set_angle(rest + offset, bounds);
    }
    if let Some(stroke) = &mut shape.style.stroke
        && let Some(gradient) = &mut stroke.gradient
    {
        let rest = gradient.angle(bounds);
        gradient.set_angle(rest + offset, bounds);
    }
}

fn draw_shape_masked(
    pm: &mut Pixmap,
    shape: &Shape,
    t: Transform,
    opacity: f32,
    blend: tiny_skia::BlendMode,
    pose: Pose,
    mask: Option<&tiny_skia::Mask>,
) {
    let painted;
    let shape = if pose
        .gradient_angle
        .is_some_and(|offset| offset.abs() > 1e-3)
        || pose.fill_color.is_some()
        || pose.stroke_width.is_some_and(|extra| extra.abs() > 1e-3)
        || pose.dash.is_some()
        || pose.gap.is_some()
        || pose.dash_length.is_some()
    {
        let mut owned = shape.clone();
        posed_paint(&mut owned, pose);
        painted = owned;
        &painted
    } else {
        shape
    };
    let alpha = pose.opacity.unwrap_or(shape.opacity).clamp(0.0, 1.0);
    if alpha <= 0.0 {
        return;
    }
    // Reject invisible work before allocating object masks or effect buffers. Use
    // the actual cached path hull (including cubic controls), not sampled curves.
    let allocates_surface = shape.filters.active()
        || shape.mask.is_some()
        || shape.layout.image.is_some()
        || pose
            .fill_reveal
            .is_some_and(|reveal| reveal > 0.0 && reveal < 1.0)
        || shape
            .style
            .stroke
            .as_ref()
            .is_some_and(|stroke| stroke.alignment != crate::document::StrokeAlignment::Center);
    if allocates_surface && shape_outside_view(shape, t, pose, pm.width(), pm.height()) {
        return;
    }
    let own_mask = object_mask(pm, shape, t, pose, mask);
    let mask = own_mask.as_deref().or(mask);
    let blend = if shape.blend == crate::color::Blend::Normal {
        blend
    } else {
        shape.blend.to_skia()
    };
    if !shape.filters.active()
        && (mask.is_some()
            || alpha * shape.fill_opacity < 1.0
            || shape.blend != crate::color::Blend::Normal)
    {
        // Composite the complete fill/image/stroke once, using a bounded temporary.
        let pad = shape
            .style
            .stroke
            .as_ref()
            .map_or(2.0, |s| s.width * 5.0 + 2.0);
        let b = pose.map_bounds(shape.world_bbox().inflate(pad));
        let mut corners = [
            Point::from_xy(b.min.x, b.min.y),
            Point::from_xy(b.max.x, b.min.y),
            Point::from_xy(b.max.x, b.max.y),
            Point::from_xy(b.min.x, b.max.y),
        ];
        t.map_points(&mut corners);
        let x = corners
            .iter()
            .map(|p| p.x)
            .fold(f32::INFINITY, f32::min)
            .floor()
            .max(0.0);
        let y = corners
            .iter()
            .map(|p| p.y)
            .fold(f32::INFINITY, f32::min)
            .floor()
            .max(0.0);
        let right = corners
            .iter()
            .map(|p| p.x)
            .fold(f32::NEG_INFINITY, f32::max)
            .ceil()
            .min(pm.width() as f32);
        let bottom = corners
            .iter()
            .map(|p| p.y)
            .fold(f32::NEG_INFINITY, f32::max)
            .ceil()
            .min(pm.height() as f32);
        if right <= x || bottom <= y {
            return;
        }
        let size = [(right - x) as u32, (bottom - y) as u32];
        let local = Transform::from_translate(-x, -y).pre_concat(t);
        let temp = effects_cache::render_screen(shape, pose, local, size, || {
            let mut temp = Pixmap::new(size[0], size[1])?;
            let mut opaque_pose = pose;
            opaque_pose.opacity = Some(1.0);
            draw_shape_inner(
                &mut temp,
                shape,
                local,
                1.0,
                tiny_skia::BlendMode::SourceOver,
                opaque_pose,
                None,
            );
            Some(temp)
        });
        if let Some(temp) = temp {
            pm.draw_pixmap(
                x as i32,
                y as i32,
                temp.as_ref().as_ref(),
                &PixmapPaint {
                    opacity: (opacity * alpha * shape.fill_opacity).clamp(0.0, 1.0),
                    blend_mode: blend,
                    ..Default::default()
                },
                Transform::identity(),
                mask,
            );
        }
        return;
    }
    if shape.filters.active() {
        let pad = crate::filter::svg_pad(&shape.filters).ceil().max(8.0);
        // Keep filtered pixels in stable object-local coordinates. Translating
        // into and out of large world coordinates introduces cancellation noise
        // that invalidates blur/shadow caches during otherwise identical motion.
        let translation = Pt::new(pose.dx, pose.dy);
        let pose = Pose {
            dx: 0.,
            dy: 0.,
            ..pose
        };
        let b = pose.map_bounds(shape.world_bbox()).inflate(pad);
        let tw = b.width().ceil().max(1.0) as u32;
        let th = b.height().ceil().max(1.0) as u32;
        let xf = t.pre_concat(Transform::from_translate(
            b.min.x + translation.x,
            b.min.y + translation.y,
        ));
        // These stacks already combine locally before one bilinear canvas blit.
        // Reuse those exact pixels; backdrop-dependent appearance keeps its full
        // compositing path below, including per-effect blend and group opacity.
        let cacheable = shape.fill_opacity >= 1.0
            && !shape.blend_interior
            && (!shape.filters.independent()
                || (blend == tiny_skia::BlendMode::SourceOver
                    && mask.is_none()
                    && shape.filters.items.iter().all(|fx| {
                        fx.appearance().is_none_or(|(blend, opacity)| {
                            blend == crate::color::Blend::Normal && opacity >= 1.0
                        })
                    })));
        if cacheable {
            let cached = effects_cache::render(shape, pose, b, || {
                let mut temp = Pixmap::new(tw, th)?;
                let mut opaque_pose = pose;
                opaque_pose.opacity = Some(1.0);
                draw_shape_inner(
                    &mut temp,
                    shape,
                    Transform::from_translate(-b.min.x, -b.min.y),
                    1.0,
                    tiny_skia::BlendMode::SourceOver,
                    opaque_pose,
                    None,
                );
                crate::filter::apply(&mut temp, &shape.filters);
                Some(temp)
            });
            if let Some(temp) = cached {
                pm.draw_pixmap(
                    0,
                    0,
                    temp.as_ref().as_ref(),
                    &PixmapPaint {
                        opacity: (opacity * alpha).clamp(0.0, 1.0),
                        blend_mode: blend,
                        quality: tiny_skia::FilterQuality::Bilinear,
                    },
                    xf,
                    mask,
                );
            }
            return;
        }
        let prepared = effects_cache::prepared(shape, pose, b, || {
            let mut temp = Pixmap::new(tw, th)?;
            let local = Transform::from_translate(-b.min.x, -b.min.y);
            let opaque_pose = Pose {
                opacity: Some(1.),
                ..pose
            };
            draw_shape_inner(
                &mut temp,
                shape,
                local,
                1.,
                tiny_skia::BlendMode::SourceOver,
                opaque_pose,
                None,
            );
            if shape.filters.active() {
                for fx in &shape.filters.items {
                    if fx.appearance().is_none() {
                        crate::filter::apply_one(&mut temp, fx);
                    }
                }
            }
            Some(temp)
        });
        if let Some(temp) = prepared {
            crate::filter::composite_cached(
                pm,
                temp,
                &shape.filters,
                crate::filter::CompositeOpts {
                    transform: xf,
                    blend,
                    opacity: opacity * alpha,
                    fill_opacity: shape.fill_opacity,
                    interior: shape.blend_interior,
                    mask,
                },
            );
        }
        return;
    }
    draw_shape_inner(pm, shape, t, opacity, blend, pose, mask);
}

/// A conservative screen-space rejection only: no rendering resolution changes.
fn shape_outside_view(shape: &Shape, t: Transform, pose: Pose, width: u32, height: u32) -> bool {
    let Some(bounds) = shape_screen_bounds(shape, t, pose) else {
        return false;
    };
    // Two output pixels cover anti-aliasing and bilinear sampling at every zoom.
    bounds.max.x < -2.0
        || bounds.max.y < -2.0
        || bounds.min.x > width as f32 + 2.0
        || bounds.min.y > height as f32 + 2.0
}

fn shape_screen_bounds(shape: &Shape, t: Transform, pose: Pose) -> Option<crate::geom::Bounds> {
    let (bounds, transform) = if shape.filters.active() {
        // Effects are generated inside this exact local rectangle, even filters
        // such as turbulence or alpha-changing color matrices that fill it.
        let pad = crate::filter::svg_pad(&shape.filters).ceil().max(8.0);
        let mut bounds = pose.map_bounds(shape.world_bbox()).inflate(pad);
        bounds.max = bounds.min + Pt::new(bounds.width().ceil(), bounds.height().ceil());
        (bounds, t)
    } else {
        let path = shape.get_cached_path(96)?;
        let rect = path.bounds();
        let pad = shape.style.stroke.as_ref().map_or(0.0, |s| {
            (s.width.max(0.0) + pose.stroke_width.unwrap_or(0.0).max(0.0)) * 5.0
        });
        let bounds = crate::geom::Bounds {
            min: Pt::new(rect.left(), rect.top()),
            max: Pt::new(rect.right(), rect.bottom()),
        }
        .inflate(pad);
        let transform = if pose.is_identity() {
            t
        } else {
            t.pre_concat(pose.to_skia(shape.world_bbox().center()))
        };
        (bounds, transform)
    };
    transformed_bounds(bounds, transform)
}

fn transformed_bounds(
    bounds: crate::geom::Bounds,
    transform: Transform,
) -> Option<crate::geom::Bounds> {
    let mut corners = [
        Point::from_xy(bounds.min.x, bounds.min.y),
        Point::from_xy(bounds.max.x, bounds.min.y),
        Point::from_xy(bounds.max.x, bounds.max.y),
        Point::from_xy(bounds.min.x, bounds.max.y),
    ];
    transform.map_points(&mut corners);
    if corners.iter().any(|p| !p.x.is_finite() || !p.y.is_finite()) {
        return None;
    }
    let mut bounds = crate::geom::Bounds::from_pt(Pt::new(corners[0].x, corners[0].y));
    for p in &corners[1..] {
        bounds.union_pt(Pt::new(p.x, p.y));
    }
    Some(bounds)
}

/// Keep one-to-one glyph coverage stable when the viewport moves by whole pixels.
/// Args: destination, existing SVG text layout, world placement, authored rotation, opacity, blend and screen mask.
/// Returns true after drawing the original tree in its stable local pixel grid; other transforms retain the general route.
fn draw_svg_type_integer(
    pm: &mut Pixmap,
    layout: &crate::text::svg_type::Layout,
    world: Transform,
    rotation: Transform,
    opacity: f32,
    blend: tiny_skia::BlendMode,
    mask: Option<&tiny_skia::Mask>,
) -> bool {
    if world.sx != 1.
        || world.sy != 1.
        || world.kx != 0.
        || world.ky != 0.
        || !world.tx.is_finite()
        || !world.ty.is_finite()
        || world.tx.fract() != 0.
        || world.ty.fract() != 0.
    {
        return false;
    }
    let rect = layout.tree.root().abs_layer_bounding_box();
    let Some(bounds) = transformed_bounds(
        crate::geom::Bounds::from_min_size(
            Pt::new(rect.x(), rect.y()),
            Pt::new(rect.width(), rect.height()),
        ),
        rotation,
    ) else {
        return false;
    };
    let min = Pt::new(bounds.min.x.floor() - 2., bounds.min.y.floor() - 2.);
    let max = Pt::new(bounds.max.x.ceil() + 2., bounds.max.y.ceil() + 2.);
    let origin = min + Pt::new(world.tx, world.ty);
    if ![min.x, min.y, max.x, max.y, origin.x, origin.y]
        .into_iter()
        .all(f32::is_finite)
        || f64::from(origin.x).abs() >= f64::from(i32::MAX)
        || f64::from(origin.y).abs() >= f64::from(i32::MAX)
        || max.x - min.x <= 0.
        || max.y - min.y <= 0.
        || f64::from(max.x - min.x) >= f64::from(u32::MAX)
        || f64::from(max.y - min.y) >= f64::from(u32::MAX)
    {
        return false;
    }
    let (width, height) = ((max.x - min.x) as u32, (max.y - min.y) as u32);
    let Ok(bytes) = crate::deep_color::storage::count(width, height, 4) else {
        return false;
    };
    let Ok(_memory) = crate::resources::global().reserve_now(bytes as u64, &|| Ok(())) else {
        return false;
    };
    let Some(mut pixels) = Pixmap::new(width, height) else {
        return false;
    };
    let transform = Transform::from_translate(-min.x, -min.y).pre_concat(rotation);
    resvg::render(&layout.tree, transform, &mut pixels.as_mut());
    pm.draw_pixmap(
        origin.x as i32,
        origin.y as i32,
        pixels.as_ref(),
        &PixmapPaint {
            opacity,
            blend_mode: blend,
            ..Default::default()
        },
        Transform::identity(),
        mask,
    );
    true
}

#[derive(Clone, Copy)]
struct ShapePaint<'a> {
    transform: Transform,
    opacity: f32,
    blend: tiny_skia::BlendMode,
    mask: Option<&'a tiny_skia::Mask>,
}

fn draw_svg_type(
    pm: &mut Pixmap,
    shape: &Shape,
    run: &crate::geom::TypeRun,
    layout: &crate::text::svg_type::Layout,
    paint: ShapePaint<'_>,
    pose: Pose,
) {
    let ShapePaint {
        transform: t,
        opacity,
        blend,
        mask,
    } = paint;
    let center = shape.geom.bbox().center();
    let world = t.pre_concat(pose.to_skia(shape.world_bbox().center()));
    let xf = world.pre_concat(Transform::from_rotate_at(
        shape.rotation.to_degrees(),
        center.x,
        center.y,
    ));
    let op = (opacity * pose.opacity.unwrap_or(shape.opacity)).clamp(0., 1.);
    let fill = pose.fill_reveal.unwrap_or(1.).clamp(0., 1.);
    let stroke = pose.stroke_reveal.unwrap_or(1.).clamp(0., 1.);
    if fill >= 1.
        && stroke >= 1.
        && draw_svg_type_integer(
            pm,
            layout,
            world,
            Transform::from_rotate_at(shape.rotation.to_degrees(), center.x, center.y),
            op,
            blend,
            mask,
        )
    {
        return;
    }
    if fill >= 1.
        && stroke >= 1.
        && op >= 1.
        && blend == tiny_skia::BlendMode::SourceOver
        && mask.is_none()
    {
        resvg::render(&layout.tree, xf, &mut pm.as_mut());
        return;
    }
    let Some(mut buffer) = Pixmap::new(pm.width(), pm.height()) else {
        return;
    };
    if fill >= 1. && stroke >= 1. {
        resvg::render(&layout.tree, xf, &mut buffer.as_mut());
    } else {
        if fill > 0.
            && let Some(tree) = crate::text::svg_type::paint_tree(run, true)
        {
            if fill >= 1. {
                resvg::render(&tree, xf, &mut buffer.as_mut());
            } else if let Some(mut pixels) = Pixmap::new(pm.width(), pm.height())
                && let Some(mut clip) = tiny_skia::Mask::new(pm.width(), pm.height())
            {
                let b = shape.world_bbox();
                if let Some(rect) = tiny_skia::Rect::from_xywh(
                    b.min.x,
                    b.max.y - b.height() * fill,
                    b.width().max(0.001),
                    (b.height() * fill).max(0.001),
                ) {
                    clip.fill_path(
                        &PathBuilder::from_rect(rect),
                        FillRule::Winding,
                        true,
                        world,
                    );
                    resvg::render(&tree, xf, &mut pixels.as_mut());
                    buffer.draw_pixmap(
                        0,
                        0,
                        pixels.as_ref(),
                        &PixmapPaint::default(),
                        Transform::identity(),
                        Some(&clip),
                    );
                }
            }
        }
        if stroke > 0.
            && let Some(tree) = crate::text::svg_type::paint_tree(run, false)
        {
            if stroke >= 1. {
                resvg::render(&tree, xf, &mut buffer.as_mut());
            } else if let Some(path) = crate::motion::trimmed_stroke_path(shape, stroke)
                && let Some(outline) = path.stroke(
                    &tiny_skia::Stroke {
                        width: layout.stroke_width
                            + 2. / world.get_scale().0.max(world.get_scale().1).max(0.001),
                        line_cap: tiny_skia::LineCap::Round,
                        ..Default::default()
                    },
                    1.,
                )
                && let Some(mut pixels) = Pixmap::new(pm.width(), pm.height())
                && let Some(mut clip) = tiny_skia::Mask::new(pm.width(), pm.height())
            {
                clip.fill_path(&outline, FillRule::Winding, true, world);
                resvg::render(&tree, xf, &mut pixels.as_mut());
                buffer.draw_pixmap(
                    0,
                    0,
                    pixels.as_ref(),
                    &PixmapPaint::default(),
                    Transform::identity(),
                    Some(&clip),
                );
            }
        }
    }
    pm.draw_pixmap(
        0,
        0,
        buffer.as_ref(),
        &PixmapPaint {
            opacity: op,
            blend_mode: blend,
            ..Default::default()
        },
        Transform::identity(),
        mask,
    );
}

/// Paint a vector pattern using the object's shared bounds and current clipping.
/// Args: rotated path, whole shape, viewport, opacity/blend, reveal and parent mask.
/// Returns after painting the clipped pattern without applying glyph coverage twice.
fn draw_pattern_fill(
    pm: &mut Pixmap,
    pattern: &crate::svg_source::SvgPattern,
    path: &tiny_skia::Path,
    shape: &Shape,
    paint: ShapePaint<'_>,
    fill_reveal: f32,
    winding: bool,
) {
    let ShapePaint {
        transform: xf,
        opacity,
        blend,
        mask,
    } = paint;
    let center = shape.geom.bbox().center();
    let rotation = Transform::from_rotate_at(shape.rotation.to_degrees(), center.x, center.y);
    let Some(local_path) = path
        .clone()
        .transform(rotation.invert().unwrap_or_default())
    else {
        return;
    };
    let mut reveal = None;
    if fill_reveal < 1. {
        let bounds = shape.world_bbox();
        if let Some(rect) = tiny_skia::Rect::from_xywh(
            bounds.min.x,
            bounds.max.y - bounds.height() * fill_reveal,
            bounds.width().max(1e-5),
            (bounds.height() * fill_reveal).max(1e-5),
        ) {
            reveal = mask
                .cloned()
                .or_else(|| tiny_skia::Mask::new(pm.width(), pm.height()));
            if let Some(clip) = &mut reveal {
                if mask.is_some() {
                    clip.intersect_path(&PathBuilder::from_rect(rect), FillRule::Winding, true, xf);
                } else {
                    clip.fill_path(&PathBuilder::from_rect(rect), FillRule::Winding, true, xf);
                }
            }
        }
    }
    pattern.draw(
        pm,
        &local_path,
        shape.geom.bbox(),
        xf.pre_concat(rotation),
        opacity,
        blend,
        reveal.as_ref().or(mask),
        winding,
    );
}

fn draw_shape_inner(
    pm: &mut Pixmap,
    shape: &Shape,
    t: Transform,
    opacity: f32,
    blend: tiny_skia::BlendMode,
    pose: Pose,
    mask: Option<&tiny_skia::Mask>,
) {
    let painted_run = if let Geom::Text(run) = &shape.geom {
        run.svg_text
            .as_ref()
            .filter(|svg| shape.style.fill != svg.base_fill)
            .map(|_| crate::text::svg_type::object_paint(run, &shape.style.fill))
    } else {
        None
    };
    let rich = if let Geom::Text(run) = &shape.geom {
        let run = painted_run.as_ref().unwrap_or(run);
        run.svg_text
            .as_ref()
            .and_then(|_| crate::text::svg_type::layout(run).map(|layout| (run, layout)))
    } else {
        None
    };
    let Some(path) = shape.get_cached_path(96) else {
        return;
    };
    let shape_op = pose.opacity.unwrap_or(shape.opacity);
    let op = (opacity * shape_op).clamp(0.0, 1.0);
    let xf = if pose.is_identity() {
        t
    } else {
        t.pre_concat(pose.to_skia(shape.world_bbox().center()))
    };
    let fill_reveal = pose.fill_reveal.unwrap_or(1.0).clamp(0.0, 1.0);
    let painted = rich.is_none()
        && if let Geom::Text(run) = &shape.geom {
            crate::text::has_character_paint(run)
        } else {
            false
        };
    if painted && fill_reveal > 0. {
        let Geom::Text(run) = &shape.geom else {
            unreachable!()
        };
        for (fill, glyph_path) in crate::text::paint_paths(run, &shape.style.fill) {
            if fill.is_none() {
                continue;
            }
            let center = shape.geom.bbox().center();
            let Some(glyph_path) = crate::geom::path_geom(&glyph_path, false)
                .and_then(|geometry| crate::geom::curve_path(&geometry, center, shape.rotation))
            else {
                continue;
            };
            if let Fill::Pattern(pattern) = &fill {
                draw_pattern_fill(
                    pm,
                    pattern,
                    &glyph_path,
                    shape,
                    ShapePaint {
                        transform: xf,
                        opacity: op,
                        blend,
                        mask,
                    },
                    fill_reveal,
                    true,
                );
                continue;
            }
            let Some(mut clip) = tiny_skia::Mask::new(pm.width(), pm.height()) else {
                continue;
            };
            clip.fill_path(&glyph_path, FillRule::Winding, true, xf);
            if let Some(parent) = mask {
                for (a, b) in clip.data_mut().iter_mut().zip(parent.data()) {
                    *a = ((u16::from(*a) * u16::from(*b) + 127) / 255) as u8;
                }
            }
            if fill_reveal < 1. {
                let bounds = shape.world_bbox();
                if let Some(rect) = tiny_skia::Rect::from_xywh(
                    bounds.min.x,
                    bounds.max.y - bounds.height() * fill_reveal,
                    bounds.width().max(0.001),
                    bounds.height() * fill_reveal,
                ) {
                    clip.intersect_path(&PathBuilder::from_rect(rect), FillRule::Winding, true, xf);
                }
            }
            let texture = fill.gradient().and_then(|g| {
                crate::gradient::texture(&g, shape, 0., xf.get_scale().0.max(xf.get_scale().1))
            });
            let mut paint = fill_paint(&fill, &shape.geom, texture.as_ref());
            paint.blend_mode = blend;
            paint.shader.apply_opacity(op);
            if shape.rotation.abs() > 1e-5 {
                let center = shape.geom.bbox().center();
                paint.shader.transform(Transform::from_rotate_at(
                    shape.rotation.to_degrees(),
                    center.x,
                    center.y,
                ));
            }
            let bounds = glyph_path.bounds();
            if let Some(rect) = tiny_skia::Rect::from_xywh(
                bounds.x() - 1.,
                bounds.y() - 1.,
                bounds.width() + 2.,
                bounds.height() + 2.,
            ) {
                pm.fill_rect(rect, &paint, xf, Some(&clip));
            }
        }
    }
    if !painted
        && rich.is_none()
        && !shape.style.fill.is_none()
        && shape.geom.is_closed()
        && fill_reveal > 0.0
    {
        let texture = shape.style.fill.gradient().and_then(|g| {
            crate::gradient::texture(&g, shape, 0., xf.get_scale().0.max(xf.get_scale().1))
        });
        let mut paint = fill_paint(&shape.style.fill, &shape.geom, texture.as_ref());
        paint.blend_mode = blend;
        if shape.rotation.abs() > 1e-5 {
            let center = shape.geom.bbox().center();
            paint.shader.transform(Transform::from_rotate_at(
                shape.rotation.to_degrees(),
                center.x,
                center.y,
            ));
        }
        paint.shader.apply_opacity(op);
        let rule = match &shape.geom {
            crate::geom::Geom::Poly { winding: true, .. }
            | crate::geom::Geom::Paths { winding: true, .. } => FillRule::Winding,
            _ => FillRule::EvenOdd,
        };
        if let Fill::Pattern(pattern) = &shape.style.fill {
            draw_pattern_fill(
                pm,
                pattern,
                &path,
                shape,
                ShapePaint {
                    transform: xf,
                    opacity: op,
                    blend,
                    mask,
                },
                fill_reveal,
                shape.geom.nonzero_winding(),
            );
        } else if fill_reveal < 1.0 {
            let bounds = shape.world_bbox();
            if let Some(rect) = tiny_skia::Rect::from_xywh(
                bounds.min.x,
                bounds.max.y - bounds.height() * fill_reveal,
                bounds.width().max(1e-5),
                (bounds.height() * fill_reveal).max(1e-5),
            ) && let Some(mut clip) = mask
                .cloned()
                .or_else(|| tiny_skia::Mask::new(pm.width(), pm.height()))
            {
                if mask.is_some() {
                    clip.intersect_path(&PathBuilder::from_rect(rect), FillRule::Winding, true, xf);
                } else {
                    clip.fill_path(&PathBuilder::from_rect(rect), FillRule::Winding, true, xf);
                }
                pm.fill_path(&path, &paint, rule, xf, Some(&clip));
            }
        } else {
            pm.fill_path(&path, &paint, rule, xf, mask);
        }
    }
    if let Some((run, layout)) = &rich {
        draw_svg_type(
            pm,
            shape,
            run,
            layout,
            ShapePaint {
                transform: t,
                opacity,
                blend,
                mask,
            },
            pose,
        );
    }
    if let Geom::Text(run) = &shape.geom {
        for (fill, path) in crate::text::inline_paths(run) {
            if fill.is_none() {
                continue;
            }
            let mut paint = fill_paint(&fill, &shape.geom, None);
            paint.blend_mode = blend;
            paint.shader.apply_opacity(op);
            pm.fill_path(&path, &paint, FillRule::Winding, xf, mask);
        }
    }
    if shape.layout.image.is_some() {
        crate::layout_images::draw_with_blend(pm, shape, xf, op, blend, mask);
    }
    let stroke_reveal = pose.stroke_reveal.unwrap_or(1.0).clamp(0.0, 1.0);
    if let Some(stroke) = &shape.style.stroke
        && stroke.width > 0.0
        && stroke_reveal > 0.0
    {
        let trimmed;
        let stroke_path = if stroke_reveal < 1.0 {
            trimmed = crate::motion::trimmed_stroke_path(shape, stroke_reveal);
            let Some(path) = trimmed.as_ref() else {
                return;
            };
            path
        } else {
            &path
        };
        let texture = stroke.gradient.as_ref().and_then(|g| {
            crate::gradient::texture(
                g,
                shape,
                stroke.width + 1.,
                xf.get_scale().0.max(xf.get_scale().1),
            )
        });
        let mut paint = Paint {
            anti_alias: true,
            blend_mode: blend,
            ..Paint::default()
        };
        paint.shader = if let Some(texture) = &texture {
            crate::gradient::texture_shader(texture)
        } else if let Some(gradient) = &stroke.gradient {
            gradient.skia(shape.geom.bbox())
        } else {
            tiny_skia::Shader::SolidColor(stroke.color.to_skia())
        };
        if shape.rotation.abs() > 1e-5 {
            let center = shape.geom.bbox().center();
            paint.shader.transform(Transform::from_rotate_at(
                shape.rotation.to_degrees(),
                center.x,
                center.y,
            ));
        }
        paint.shader.apply_opacity(op);
        let mut sk = SkStroke {
            width: stroke.width,
            line_cap: stroke.cap.to_skia(),
            line_join: stroke.join.to_skia(),
            ..SkStroke::default()
        };
        if let Some((on, off)) = stroke.dash {
            sk.dash = StrokeDash::new(vec![on, off], stroke.dash_offset);
        }
        let aligned =
            shape.geom.is_closed() && stroke.alignment != crate::document::StrokeAlignment::Center;
        let mut clip = None;
        if aligned {
            sk.width *= 2.0;
            if let Some(mut region) = tiny_skia::Mask::new(pm.width(), pm.height()) {
                region.fill_path(
                    &path,
                    if matches!(
                        shape.geom,
                        Geom::Poly { winding: true, .. } | Geom::Paths { winding: true, .. }
                    ) {
                        FillRule::Winding
                    } else {
                        FillRule::EvenOdd
                    },
                    true,
                    xf,
                );
                if stroke.alignment == crate::document::StrokeAlignment::Outside {
                    for value in region.data_mut() {
                        *value = 255 - *value;
                    }
                }
                if let Some(parent) = mask {
                    for (value, parent) in region.data_mut().iter_mut().zip(parent.data()) {
                        *value = ((u16::from(*value) * u16::from(*parent) + 127) / 255) as u8;
                    }
                }
                clip = Some(region);
            }
        }
        pm.stroke_path(stroke_path, &paint, &sk, xf, clip.as_ref().or(mask));
    }
}

fn fill_paint<'a>(
    fill: &Fill,
    geom: &Geom,
    texture: Option<&'a (std::sync::Arc<Pixmap>, crate::geom::Bounds)>,
) -> Paint<'a> {
    let mut paint = Paint {
        anti_alias: true,
        ..Paint::default()
    };
    match fill {
        Fill::Gradient(gradient) => {
            paint.shader = texture
                .map(crate::gradient::texture_shader)
                .unwrap_or_else(|| gradient.skia(geom.bbox()));
        }
        Fill::None | Fill::Pattern(_) => {}
        Fill::Solid(c) => paint.set_color(c.to_skia()),
        Fill::Linear { from, to, c0, c1 } => {
            let b = geom.bbox();
            let p0 = Point::from_xy(
                b.min.x + from[0] * b.width(),
                b.min.y + from[1] * b.height(),
            );
            let p1 = Point::from_xy(b.min.x + to[0] * b.width(), b.min.y + to[1] * b.height());
            if let Some(shader) = LinearGradient::new(
                p0,
                p1,
                vec![
                    GradientStop::new(0.0, c0.to_skia()),
                    GradientStop::new(1.0, c1.to_skia()),
                ],
                SpreadMode::Pad,
                Transform::identity(),
            ) {
                paint.shader = shader;
            } else {
                paint.set_color(c0.to_skia());
            }
        }
        Fill::Radial { c0, c1 } => {
            let b = geom.bbox();
            let c = b.center();
            let r = b.width().max(b.height()) * 0.5;
            if let Some(shader) = RadialGradient::new(
                Point::from_xy(c.x, c.y),
                0.0,
                Point::from_xy(c.x, c.y),
                r.max(1.0),
                vec![
                    GradientStop::new(0.0, c0.to_skia()),
                    GradientStop::new(1.0, c1.to_skia()),
                ],
                SpreadMode::Pad,
                Transform::identity(),
            ) {
                paint.shader = shader;
            } else {
                paint.set_color(c0.to_skia());
            }
        }
    }
    paint
}

pub(crate) fn is_paper_raster(layer: &Layer) -> bool {
    if layer.mask.is_some()
        || !layer.artwork_masks.is_empty()
        || layer.parent.is_some()
        || layer.name != "Background"
    {
        return false;
    }
    let LayerKind::Raster { pixels, size, .. } = &layer.kind else {
        return false;
    };
    if size.x.abs() > 0.5 || size.y.abs() > 0.5 {
        return false;
    }
    let Some(c) = pixels.is_uniform() else {
        return false;
    };
    let paper = c.r > 250 && c.g > 250 && c.b > 250 && c.a > 250;
    if !paper {
        return false;
    }
    true
}

fn paper_color(doc: &Document) -> Rgba {
    if doc.transparent {
        CHECKER_A
    } else {
        Rgba::WHITE
    }
}

fn draw_plates(pm: &mut Pixmap, doc: &Document, view: View) {
    if doc.artboards.is_empty() {
        if doc.artboardless {
            return;
        }
        let origin = view.to_screen(Pt::ZERO);
        let size = Pt::new(doc.width * view.scale, doc.height * view.scale);
        if doc.transparent {
            draw_checker(pm, origin, size);
        } else {
            fill_solid(pm, origin.x, origin.y, size.x, size.y, Rgba::WHITE);
        }
        return;
    }
    let c = paper_color(doc);
    for a in &doc.artboards {
        let corners = a.corners().map(|p| view.to_screen(p));
        fill_quad(pm, corners, c);
    }
}

fn draw_export_plates(pm: &mut Pixmap, doc: &Document, scale: f32) {
    if doc.transparent {
        return;
    }
    if doc.artboards.is_empty() {
        pm.fill(tiny_skia::Color::WHITE);
        return;
    }
    for a in &doc.artboards {
        let corners = a.corners().map(|p| p * scale);
        fill_quad(pm, corners, Rgba::WHITE);
    }
}

fn fill_quad(pm: &mut Pixmap, pts: [Pt; 4], c: Rgba) {
    let mut pb = PathBuilder::new();
    pb.move_to(pts[0].x, pts[0].y);
    pb.line_to(pts[1].x, pts[1].y);
    pb.line_to(pts[2].x, pts[2].y);
    pb.line_to(pts[3].x, pts[3].y);
    pb.close();
    let Some(path) = pb.finish() else {
        return;
    };
    let mut paint = Paint {
        anti_alias: true,
        ..Paint::default()
    };
    paint.set_color(c.to_skia());
    pm.fill_path(
        &path,
        &paint,
        FillRule::Winding,
        Transform::identity(),
        None,
    );
}

fn fill_solid(pm: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, c: Rgba) {
    let Some(rect) = tiny_skia::Rect::from_xywh(x, y, w, h) else {
        return;
    };
    let mut paint = Paint::default();
    paint.set_color(c.to_skia());
    pm.fill_rect(rect, &paint, Transform::identity(), None);
}

fn draw_checker(pm: &mut Pixmap, origin: Pt, size: Pt) {
    fill_solid(pm, origin.x, origin.y, size.x, size.y, CHECKER_A);
    let cell = 16.0f32;
    // Zoom can make the artboard millions of pixels wide. Only visit cells
    // intersecting the output, keeping work bounded by the viewport.
    let x0 = ((-origin.x / cell).floor() as i32).max(0);
    let y0 = ((-origin.y / cell).floor() as i32).max(0);
    let x1 = ((pm.width() as f32 - origin.x).min(size.x) / cell).ceil() as i32;
    let y1 = ((pm.height() as f32 - origin.y).min(size.y) / cell).ceil() as i32;
    for gy in y0..y1 {
        for gx in x0..x1 {
            if (gx + gy) % 2 == 0 {
                continue;
            }
            fill_solid(
                pm,
                origin.x + gx as f32 * cell,
                origin.y + gy as f32 * cell,
                cell.min(size.x - gx as f32 * cell),
                cell.min(size.y - gy as f32 * cell),
                CHECKER_B,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{Cmd, Document, Shape, Style, apply};

    #[test]
    fn svg_type_integer_pan_is_exact_for_filled_and_stroked_glyphs() {
        let source = r##"<svg xmlns="http://www.w3.org/2000/svg" width="110" height="64"><text x="6" y="43" font-family="DejaVu Sans" font-size="18" fill="#246" stroke="#ddd" stroke-width="0.3">Native Ω</text></svg>"##;
        let (doc, _) = crate::formats::svg::read(source, "Integer text pan").unwrap();
        let mut initial = Pixmap::new(110, 64).unwrap();
        let mut moved = Pixmap::new(150, 90).unwrap();
        groups::draw(
            &mut initial,
            &doc,
            Transform::identity(),
            &Draft::none(),
            None,
            None,
        )
        .unwrap();
        groups::draw(
            &mut moved,
            &doc,
            Transform::from_translate(17., 11.),
            &Draft::none(),
            None,
            None,
        )
        .unwrap();
        let cropped: Vec<_> = moved
            .data()
            .as_chunks::<{ 150 * 4 }>().0.iter()
            .skip(11)
            .take(64)
            .flat_map(|row| row[17 * 4..127 * 4].iter().copied())
            .collect();
        assert!(initial.data().as_chunks::<4>().0.iter().any(|pixel| pixel[3] > 0));
        assert_eq!(initial.data(), cropped);
    }

    #[test]
    fn svg_type_native_character_patterns_share_object_placement_opacity_and_clips() {
        let pattern = Fill::Pattern(crate::svg_source::SvgPattern {
            definitions: r##"<pattern id="tile" patternUnits="userSpaceOnUse" width="0.16" height="0.3"><rect width="0.16" height="0.3" fill="#0044ee"/><rect width="0.08" height="0.3" fill="#ee2200"/></pattern>"##.into(),
            id: "tile".into(),
            transform: [1., 0., 0., 1., 0., 0.],
            opacity: 0.4,
        });
        let mut run = crate::geom::TypeRun {
            content: "MMMM".into(),
            origin: Pt::new(16., 24.),
            px: 38.,
            font: crate::test_support::ebgaramond_font().into(),
            transform: Some([1., 0.1, 0.2, 1., 8., 3.]),
            ..Default::default()
        };
        run.contours = crate::text::shape(&run);
        let plain = Shape::new(
            Geom::Text(run.clone()),
            Style {
                fill: pattern.clone(),
                stroke: None,
            },
        );
        run.set_character_style(0, 4, |span| span.fill = Some(pattern.clone()));
        let ranged = Shape::new(
            Geom::Text(run),
            Style {
                fill: Fill::Solid(Rgba::rgb(0, 255, 0)),
                stroke: None,
            },
        );
        let mut mask = tiny_skia::Mask::new(300, 180).unwrap();
        for (index, value) in mask.data_mut().iter_mut().enumerate() {
            *value = if index % 300 < 100 { 96 } else { 224 };
        }
        for rotation in [0., 0.23] {
            for reveal in [1., 0.55] {
                let render = |mut shape: Shape| {
                    shape.rotation = rotation;
                    let mut pixels = Pixmap::new(300, 180).unwrap();
                    draw_shape_inner(
                        &mut pixels,
                        &shape,
                        Transform::from_scale(1.3, 1.3),
                        0.7,
                        tiny_skia::BlendMode::SourceOver,
                        Pose {
                            dx: 7.,
                            dy: 4.,
                            scale: 1.1,
                            fill_reveal: Some(reveal),
                            ..Pose::identity()
                        },
                        Some(&mask),
                    );
                    pixels
                };
                let expected = render(plain.clone());
                let actual = render(ranged.clone());
                let differences: Vec<_> = actual
                    .data()
                    .iter()
                    .zip(expected.data())
                    .map(|(a, b)| a.abs_diff(*b))
                    .collect();
                let mean =
                    differences.iter().map(|v| *v as f64).sum::<f64>() / differences.len() as f64;
                assert!(
                    mean < 0.05 && *differences.iter().max().unwrap() <= 2,
                    "rotation={rotation}, reveal={reveal}, mean={mean}"
                );
                assert!(
                    actual
                        .pixels()
                        .iter()
                        .filter(|p| u16::from(p.red()) > u16::from(p.blue()) * 2 && p.alpha() > 10)
                        .count()
                        > 20
                );
                assert!(
                    actual
                        .pixels()
                        .iter()
                        .filter(|p| u16::from(p.blue()) > u16::from(p.red()) * 2 && p.alpha() > 10)
                        .count()
                        > 20
                );
                assert!(actual.pixels().iter().map(|p| p.alpha()).max().unwrap() <= 64);
            }
        }
    }

    #[test]
    fn svg_type_rich_fill_and_stroke_reveals_remain_independent() {
        let source = r##"<svg xmlns="http://www.w3.org/2000/svg" width="240" height="120"><text x="20" y="75" font-family="DejaVu Sans" font-size="48" fill="#d24" stroke="#248" stroke-width="3" transform="rotate(8 20 75)">Type</text></svg>"##;
        let (doc, _) = crate::formats::svg::read(source, "Reveal type").unwrap();
        let shape = doc
            .layers
            .iter()
            .filter_map(|l| l.kind.shapes())
            .flatten()
            .find(|s| matches!(&s.geom,Geom::Text(t) if t.svg_text.is_some()))
            .unwrap();
        let render = |fill, stroke| {
            let mut pixels = Pixmap::new(260, 140).unwrap();
            draw_shape(
                &mut pixels,
                shape,
                Transform::identity(),
                1.,
                tiny_skia::BlendMode::SourceOver,
                Pose {
                    dx: 5.,
                    dy: 3.,
                    fill_reveal: Some(fill),
                    stroke_reveal: Some(stroke),
                    ..Pose::identity()
                },
            );
            pixels
        };
        let ink = |pixels: &Pixmap| pixels.pixels().iter().filter(|p| p.alpha() > 0).count();
        assert_eq!(ink(&render(0., 0.)), 0);
        let fill = ink(&render(1., 0.));
        let stroke = ink(&render(0., 1.));
        assert!(fill > 0 && stroke > 0);
        let half_fill = ink(&render(0.5, 0.));
        let half_stroke = ink(&render(0., 0.5));
        assert!(half_fill > 0 && half_fill < fill);
        assert!(half_stroke > 0 && half_stroke < stroke);
        assert!(ink(&render(1., 1.)) > fill);
    }

    #[test]
    fn reveal_channels_clip_fill_and_trim_stroke_independently_under_motion() {
        let shape = Shape::new(
            Geom::Rect {
                origin: Pt::new(10.0, 10.0),
                size: Pt::new(40.0, 40.0),
                radius: 0.0,
            },
            Style {
                fill: Fill::Solid(Rgba::rgb(255, 0, 0)),
                stroke: Some(crate::document::Stroke {
                    color: Rgba::rgb(0, 0, 255),
                    width: 4.0,
                    ..Default::default()
                }),
            },
        );
        let render = |fill, stroke| {
            let mut pixels = Pixmap::new(80, 80).unwrap();
            draw_shape(
                &mut pixels,
                &shape,
                Transform::identity(),
                1.0,
                tiny_skia::BlendMode::SourceOver,
                Pose {
                    dx: 10.0,
                    dy: 5.0,
                    fill_reveal: Some(fill),
                    stroke_reveal: Some(stroke),
                    ..Pose::identity()
                },
            );
            pixels
        };
        let zero = render(0.0, 0.0);
        assert!(zero.data().iter().all(|byte| *byte == 0));
        let half_fill = render(0.5, 0.0);
        assert_eq!(half_fill.pixel(40, 25).unwrap().alpha(), 0);
        assert_eq!(half_fill.pixel(40, 45).unwrap().red(), 255);
        let quarter_stroke = render(0.0, 0.25);
        assert_eq!(quarter_stroke.pixel(40, 15).unwrap().blue(), 255);
        assert_eq!(quarter_stroke.pixel(40, 55).unwrap().alpha(), 0);
        let full = render(1.0, 1.0);
        assert_eq!(full.pixel(40, 25).unwrap().red(), 255);
        assert_eq!(full.pixel(40, 55).unwrap().blue(), 255);
    }

    #[test]
    fn filtered_motion_does_not_clip_travel_to_rest_bounds() {
        let mut shape = Shape::new(
            Geom::Rect {
                origin: Pt::new(5.0, 5.0),
                size: Pt::new(20.0, 20.0),
                radius: 0.0,
            },
            Style {
                fill: Fill::Solid(Rgba::rgb(255, 0, 0)),
                stroke: None,
            },
        );
        shape.filters.enabled = true;
        shape.filters.items = vec![crate::filter::Fx::Blur { std: 1.0 }];
        let mut pixels = Pixmap::new(100, 60).unwrap();
        draw_shape(
            &mut pixels,
            &shape,
            Transform::identity(),
            1.0,
            tiny_skia::BlendMode::SourceOver,
            Pose {
                dx: 60.0,
                ..Pose::identity()
            },
        );
        assert!(pixels.pixel(75, 15).unwrap().alpha() > 200);
        assert_eq!(pixels.pixel(15, 15).unwrap().alpha(), 0);
    }

    #[test]
    fn gradient_angle_offset_turns_the_fill() {
        let shape = Shape::new(
            Geom::Rect {
                origin: Pt::new(10.0, 10.0),
                size: Pt::new(40.0, 40.0),
                radius: 0.0,
            },
            Style {
                fill: Fill::Gradient(crate::gradient::Gradient::new(
                    crate::gradient::GradientKind::Linear,
                    Rgba::rgb(255, 0, 0),
                    Rgba::rgb(0, 0, 255),
                )),
                stroke: None,
            },
        );
        let render = |offset: Option<f32>| {
            let mut pixels = Pixmap::new(80, 80).unwrap();
            draw_shape(
                &mut pixels,
                &shape,
                Transform::identity(),
                1.0,
                tiny_skia::BlendMode::SourceOver,
                Pose {
                    gradient_angle: offset,
                    ..Pose::identity()
                },
            );
            pixels
        };
        let flat = render(None);
        let turned = render(Some(180.0));
        let left = flat.pixel(14, 30).unwrap();
        let left_turned = turned.pixel(14, 30).unwrap();
        assert!(left.red() > left.blue());
        assert!(left_turned.blue() > left_turned.red());
    }

    #[test]
    fn width_scale_stretches_without_changing_height() {
        let shape = Shape::new(
            Geom::Rect {
                origin: Pt::new(30.0, 30.0),
                size: Pt::new(20.0, 20.0),
                radius: 0.0,
            },
            Style {
                fill: Fill::Solid(Rgba::rgb(255, 0, 0)),
                stroke: None,
            },
        );
        let render = |width_scale: f32| {
            let mut pixels = Pixmap::new(100, 80).unwrap();
            draw_shape(
                &mut pixels,
                &shape,
                Transform::identity(),
                1.0,
                tiny_skia::BlendMode::SourceOver,
                Pose {
                    width_scale,
                    ..Pose::identity()
                },
            );
            pixels
        };
        let rest = render(1.0);
        let wide = render(2.0);
        assert_eq!(rest.pixel(22, 40).unwrap().alpha(), 0);
        assert!(wide.pixel(22, 40).unwrap().red() > 200);
        assert_eq!(wide.pixel(40, 18).unwrap().alpha(), 0);
    }

    #[test]
    fn keyed_fill_replaces_the_designed_color() {
        let shape = Shape::new(
            Geom::Rect {
                origin: Pt::new(10.0, 10.0),
                size: Pt::new(20.0, 20.0),
                radius: 0.0,
            },
            Style {
                fill: Fill::Solid(Rgba::rgb(255, 0, 0)),
                stroke: Some(crate::document::Stroke {
                    color: Rgba::rgb(0, 0, 255),
                    width: 2.0,
                    ..Default::default()
                }),
            },
        );
        let mut pixels = Pixmap::new(50, 40).unwrap();
        draw_shape(
            &mut pixels,
            &shape,
            Transform::identity(),
            1.0,
            tiny_skia::BlendMode::SourceOver,
            Pose {
                fill_color: Some(Rgba::rgb(0, 180, 0)),
                stroke_width: Some(8.0),
                ..Pose::identity()
            },
        );
        let fill = pixels.pixel(20, 20).unwrap();
        assert!(fill.green() > fill.red() && fill.green() > 150);
        let stroke = pixels.pixel(6, 20).unwrap();
        assert!(stroke.blue() > 150);
    }

    #[test]
    fn checker_clips_large_artboards_without_changing_pattern() {
        let mut near = Pixmap::new(64, 64).unwrap();
        let mut far = near.clone();
        draw_checker(&mut near, Pt::new(-29.0, -25.0), Pt::new(128.0, 128.0));
        draw_checker(
            &mut far,
            Pt::new(-999_997.0, -999_993.0),
            Pt::new(2_000_000.0, 2_000_000.0),
        );
        assert_eq!(near.data(), far.data());
    }

    #[test]
    fn gradient_fill_respects_shape_and_layer_opacity() {
        let mut shape = Shape::new(
            Geom::Rect {
                origin: Pt::ZERO,
                size: Pt::new(20.0, 20.0),
                radius: 0.0,
            },
            Style {
                fill: Fill::Linear {
                    from: [0.0, 0.0],
                    to: [1.0, 0.0],
                    c0: Rgba::rgb(255, 0, 0),
                    c1: Rgba::rgb(0, 0, 255),
                },
                stroke: None,
            },
        );
        shape.opacity = 0.5;
        let mut pm = Pixmap::new(20, 20).unwrap();
        draw_shape(
            &mut pm,
            &shape,
            Transform::identity(),
            0.5,
            tiny_skia::BlendMode::SourceOver,
            Pose::identity(),
        );
        assert!((pm.pixel(10, 10).unwrap().alpha() as i32 - 64).abs() <= 1);
    }
    use crate::geom::Geom;

    #[test]
    fn posed_draw_moves_pixels() {
        use crate::document::{Cmd, Shape, Style, apply};
        use crate::geom::Geom;
        use crate::motion::{Ease, Prop};
        let mut doc = Document::new("t", 80.0, 80.0, 72.0);
        let shape = Shape::new(
            Geom::Rect {
                origin: crate::geom::Pt::new(10.0, 10.0),
                size: crate::geom::Pt::new(20.0, 20.0),
                radius: 0.0,
            },
            Style::default(),
        );
        let id = shape.id;
        apply(&mut doc, &Cmd::AddShape { layer: 1, shape });
        doc.motion.set_key(id, Prop::X, 0.0, 0.0, Ease::Linear);
        doc.motion.set_key(id, Prop::X, 1.0, 30.0, Ease::Linear);
        let rest = render_view(&doc, View::default(), 80, 80, Draft::none()).unwrap();
        let posed = render_view_posed(
            &doc,
            View::default(),
            80,
            80,
            Draft::none(),
            Some(1.0),
            None,
        )
        .unwrap();
        assert_ne!(rest.data(), posed.data(), "a keyed translate must redraw");
    }

    #[test]
    fn artboardless_workspace_has_no_fallback_plate_but_explicit_boards_render() {
        let mut doc = Document::new("Layout", 80.0, 60.0, 72.0);
        doc.artboards.clear();
        doc.artboardless = true;
        doc.transparent = true;
        let mut pixels = Pixmap::new(80, 60).unwrap();
        draw_plates(&mut pixels, &doc, View::default());
        assert!(pixels.data().iter().all(|byte| *byte == 0));

        doc.artboards.push(crate::document::Artboard::new(
            0,
            Pt::new(20.0, 10.0),
            Pt::new(40.0, 30.0),
        ));
        draw_plates(&mut pixels, &doc, View::default());
        assert_eq!(pixels.pixel(0, 0).unwrap().alpha(), 0);
        assert_eq!(pixels.pixel(30, 20).unwrap().alpha(), 255);

        doc.artboards.clear();
        doc.artboardless = false;
        draw_plates(&mut pixels, &doc, View::default());
        assert_eq!(pixels.pixel(0, 0).unwrap().alpha(), 255);
    }

    #[test]
    fn artboard_plate_follows_origin() {
        let mut doc = Document::new("t", 80.0, 80.0, 72.0);
        doc.layers[0].visible = false;
        doc.width = 200.0;
        doc.artboards[0].origin = Pt::new(40.0, 0.0);
        doc.artboards[0].size = Pt::new(40.0, 80.0);
        let pm = render_view(&doc, View::default(), 80, 80, Draft::none()).unwrap();
        let left = pm.pixel(10, 40).unwrap();
        let right = pm.pixel(60, 40).unwrap();
        let bg = canvas_bg();
        assert!(
            (left.red() as i32 - bg.r as i32).abs() < 8,
            "left of the board must be pasteboard, got {} {} {}",
            left.red(),
            left.green(),
            left.blue()
        );
        assert!(
            right.red() > 240 && right.green() > 240 && right.blue() > 240,
            "plate must sit on the artboard, got {} {} {}",
            right.red(),
            right.green(),
            right.blue()
        );
    }

    #[test]
    fn export_images_preserve_dimensions_and_transparency() {
        let mut doc = Document::new("t", 64.0, 48.0, 72.0);
        doc.layers[0].visible = false;
        apply(
            &mut doc,
            &Cmd::AddShape {
                layer: 1,
                shape: Shape::new(
                    Geom::Rect {
                        origin: Pt::new(8.0, 8.0),
                        size: Pt::new(24.0, 16.0),
                        radius: 2.0,
                    },
                    Style::default(),
                ),
            },
        );
        let bytes = export_png(&doc, 1).unwrap();
        assert!(bytes.starts_with(b"\x89PNG"));
        let img = image::load_from_memory(&bytes).unwrap();
        assert_eq!(img.width(), 64);
        assert_eq!(img.height(), 48);
        let jpeg = image::load_from_memory(&export_jpeg(&doc, 2, 90).unwrap()).unwrap();
        assert_eq!((jpeg.width(), jpeg.height()), (128, 96));
        doc.transparent = true;
        doc.layers[1].kind.shapes_mut().unwrap()[0].opacity = 0.5;
        let png = image::load_from_memory(&export_png(&doc, 1).unwrap())
            .unwrap()
            .to_rgba8();
        assert_eq!(
            png.get_pixel(0, 0).0[3],
            0,
            "the editor checkerboard is not artwork"
        );
        assert!((png.get_pixel(16, 16).0[3] as i32 - 128).abs() <= 1);
        let jpeg = image::load_from_memory(&export_jpeg(&doc, 1, 100).unwrap())
            .unwrap()
            .to_rgb8();
        assert!(jpeg.get_pixel(0, 0).0.iter().all(|&channel| channel > 245));
    }

    #[test]
    fn pointer_and_overlay_share_canvas_space() {
        let v = View {
            scale: 2.0,
            offset: Pt::new(10.0, 20.0),
        };
        let canvas_origin = Pt::new(80.0, 48.0);
        let world = Pt::new(15.0, 25.0);
        let pix = v.to_screen(world);
        assert!((pix.x - 40.0).abs() < 1e-4 && (pix.y - 70.0).abs() < 1e-4);
        let win = v.world_to_window(canvas_origin, world);
        assert!((win.x - 120.0).abs() < 1e-4 && (win.y - 118.0).abs() < 1e-4);
        let back = v.pointer_to_world(canvas_origin, win);
        assert!((back.x - world.x).abs() < 1e-4 && (back.y - world.y).abs() < 1e-4);
    }

    #[test]
    fn fit_does_not_bake_in_a_window_origin() {
        let mut v = View::default();
        v.fit(
            Pt::new(200.0, 100.0),
            crate::geom::Bounds {
                min: Pt::ZERO,
                max: Pt::new(400.0, 300.0),
            },
        );
        let o = v.to_screen(Pt::ZERO);
        assert!(o.x >= 0.0 && o.x < 400.0, "origin x {o:?} left the canvas");
        assert!(o.y >= 0.0 && o.y < 300.0, "origin y {o:?} left the canvas");
    }

    #[test]
    fn large_canvas_fit_and_zoom_keep_the_artwork_in_view() {
        let mut view = View::default();
        let size = Pt::new(100000., 80000.);
        let viewport = crate::geom::Bounds::from_min_size(Pt::ZERO, Pt::new(1000., 800.));
        view.fit(size, viewport);
        assert!(view.scale < 0.02);
        let first = view.to_screen(Pt::ZERO);
        let last = view.to_screen(size);
        assert!(first.x >= 0. && first.y >= 0.);
        assert!(last.x <= viewport.max.x && last.y <= viewport.max.y);
        let center = viewport.center();
        let world = view.to_world(center);
        let scale = view.scale;
        view.zoom_at(center, 1.25);
        view.zoom_at(center, 0.8);
        assert!((view.scale - scale).abs() < 0.000001);
        assert!((view.to_world(center) - world).length() < 0.01);
        view.zoom_to(crate::geom::Bounds::from_min_size(Pt::ZERO, size), viewport);
        assert!(view.scale < 0.02);
        assert!(view.to_screen(size).x <= viewport.max.x);
        assert!(view.to_screen(size).y <= viewport.max.y);
    }

    #[test]
    fn zoom_to_fits_the_box_in_the_viewport() {
        let mut v = View::default();
        let world = crate::geom::Bounds {
            min: Pt::new(100.0, 50.0),
            max: Pt::new(200.0, 150.0),
        };
        let vp = crate::geom::Bounds {
            min: Pt::ZERO,
            max: Pt::new(400.0, 400.0),
        };
        v.zoom_to(world, vp);
        assert!((v.scale - 4.0).abs() < 1e-4, "scale {}", v.scale);
        let c = v.to_screen(world.center());
        assert!((c.x - 200.0).abs() < 1e-3 && (c.y - 200.0).abs() < 1e-3);
        let tl = v.to_screen(world.min);
        let br = v.to_screen(world.max);
        assert!((br.x - tl.x - 400.0).abs() < 1e-3);
        assert!((br.y - tl.y - 400.0).abs() < 1e-3);
    }

    #[test]
    fn pinch_keeps_the_point_under_the_cursor() {
        let mut v = View {
            scale: 1.0,
            offset: crate::geom::Pt::new(10.0, 20.0),
        };
        let screen = crate::geom::Pt::new(80.0, 40.0);
        let world = v.to_world(screen);
        // Wayland pinch is an absolute scale from begin; we feed the ratio.
        v.zoom_at(screen, 1.25);
        v.zoom_at(screen, 0.8);
        let back = v.to_world(screen);
        assert!((back.x - world.x).abs() < 1e-4 && (back.y - world.y).abs() < 1e-4);
        assert!((v.scale - 1.0).abs() < 1e-4);
    }
}
