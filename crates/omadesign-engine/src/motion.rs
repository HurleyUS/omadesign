//! Motion clip: rest pose stays in the document, view pose is evaluated at t.
//!
//! Tracks are offsets from rest (X/Y/rotation/gradient angle/stroke width),
//! multipliers (scale, width, height), or a color (fill). Opacity is absolute.
//! Animated SVG is CSS @keyframes. Lottie is the Bodymovin 5.x shape subset.
//! A `.lottie` file is that JSON inside a dotLottie zip.

use crate::color::Rgba;
use crate::document::{Cap, Document, Fill, Join, Shape, Stroke, Style};
use crate::geom::{Anchor, Geom, Pt};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;

pub mod compositions;
pub mod expressions;

/// Refuse exchanges that traverse only ordinary document layers.
/// Args: editable document and writer name. Returns a named error before nested artwork or 3D is omitted.
#[doc(hidden)]
pub fn require_flat_artwork(doc: &Document, writer: &str) -> Result<(), String> {
    if !doc.motion.compositions.is_empty() || doc.motion.scene3d.is_some() {
        return Err(format!(
            "MotionUnsupported: {writer} cannot preserve nested compositions or 3D artwork. Save .oma or .omamotion, or export an explicit rendered animation."
        ));
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Prop {
    X,
    Y,
    Rotation,
    Scale,
    Opacity,
    StrokeReveal,
    FillReveal,
    GradientAngle,
    Width,
    Height,
    StrokeWidth,
    Fill,
    Dash,
    Gap,
    DashLength,
}

impl Prop {
    pub fn name(self) -> &'static str {
        match self {
            Prop::X => "X",
            Prop::Y => "Y",
            Prop::Rotation => "Rotate",
            Prop::Scale => "Scale",
            Prop::Opacity => "Opacity",
            Prop::StrokeReveal => "Draw stroke",
            Prop::FillReveal => "Fill reveal",
            Prop::GradientAngle => "Gradient",
            Prop::Width => "Width",
            Prop::Height => "Height",
            Prop::StrokeWidth => "Stroke width",
            Prop::Fill => "Fill",
            Prop::Dash => "Dash",
            Prop::Gap => "Gap",
            Prop::DashLength => "Dash length",
        }
    }

    pub fn identity(self) -> f32 {
        match self {
            Prop::Scale | Prop::Width | Prop::Height => 1.0,
            Prop::Opacity | Prop::StrokeReveal | Prop::FillReveal => 1.0,
            Prop::GradientAngle
            | Prop::StrokeWidth
            | Prop::Fill
            | Prop::Dash
            | Prop::Gap
            | Prop::DashLength => 0.0,
            _ => 0.0,
        }
    }

    pub fn all() -> [Prop; 15] {
        [
            Prop::X,
            Prop::Y,
            Prop::Rotation,
            Prop::Scale,
            Prop::Opacity,
            Prop::StrokeReveal,
            Prop::FillReveal,
            Prop::GradientAngle,
            Prop::Width,
            Prop::Height,
            Prop::StrokeWidth,
            Prop::Fill,
            Prop::Dash,
            Prop::Gap,
            Prop::DashLength,
        ]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Ease {
    Linear,
    EaseIn,
    EaseOut,
    EaseInOut,
    Hold,
    CubicBezier { x1: f32, y1: f32, x2: f32, y2: f32 },
}

impl Ease {
    pub fn name(self) -> &'static str {
        match self {
            Ease::Linear => "Linear",
            Ease::EaseIn => "In",
            Ease::EaseOut => "Out",
            Ease::EaseInOut => "In-Out",
            Ease::Hold => "Hold",
            Ease::CubicBezier { .. } => "Bezier",
        }
    }

    pub fn apply(self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Ease::Linear => t,
            Ease::EaseIn => t * t,
            Ease::EaseOut => 1.0 - (1.0 - t) * (1.0 - t),
            Ease::EaseInOut => t * t * (3.0 - 2.0 * t),
            Ease::Hold => {
                if t >= 1. {
                    1.
                } else {
                    0.
                }
            }
            Ease::CubicBezier { x1, y1, x2, y2 } => {
                if t <= 0. || t >= 1. {
                    return t;
                }
                let curve = |u: f32, a: f32, b: f32| {
                    3. * (1. - u) * (1. - u) * u * a + 3. * (1. - u) * u * u * b + u * u * u
                };
                let (mut lo, mut hi) = (0., 1.);
                for _ in 0..24 {
                    let u = (lo + hi) * 0.5;
                    if curve(u, x1, x2) < t {
                        lo = u;
                    } else {
                        hi = u;
                    }
                }
                curve((lo + hi) * 0.5, y1, y2)
            }
        }
    }

    pub fn css(self) -> &'static str {
        match self {
            Ease::Linear => "linear",
            Ease::EaseIn => "ease-in",
            Ease::EaseOut => "ease-out",
            Ease::EaseInOut => "ease-in-out",
            Ease::Hold => "steps(1, end)",
            Ease::CubicBezier { .. } => "linear",
        }
    }

    pub fn cycle(self) -> Self {
        match self {
            Ease::Linear => Ease::EaseIn,
            Ease::EaseIn => Ease::EaseOut,
            Ease::EaseOut => Ease::EaseInOut,
            Ease::EaseInOut => Ease::Hold,
            Ease::Hold | Ease::CubicBezier { .. } => Ease::Linear,
        }
    }

    /// Check a normalized temporal curve.
    /// Args: curve controls. Returns whether its x controls are monotonic and all values finite.
    pub fn valid(self) -> bool {
        match self {
            Self::CubicBezier { x1, y1, x2, y2 } => {
                [x1, y1, x2, y2]
                    .iter()
                    .all(|v| v.is_finite() && v.abs() <= 10_000.)
                    && (0.0..=1.).contains(&x1)
                    && (0.0..=1.).contains(&x2)
            }
            _ => true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Key {
    pub t: f32,
    pub value: f32,
    pub ease: Ease,
    /// Fill keys carry a color. Every other channel leaves this empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Rgba>,
}

impl Key {
    /// A number key. Fill uses [`Key::color_at`].
    pub fn at(t: f32, value: f32, ease: Ease) -> Self {
        Self {
            t,
            value,
            ease,
            color: None,
        }
    }

    /// A fill-color key.
    pub fn color_at(t: f32, color: Rgba, ease: Ease) -> Self {
        Self {
            t,
            value: 0.0,
            ease,
            color: Some(color),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub shape: u64,
    pub prop: Prop,
    pub keys: Vec<Key>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Motion {
    pub duration: f32,
    pub fps: f32,
    pub looped: bool,
    #[serde(default)]
    pub tracks: Vec<Track>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub expressions: Vec<expressions::Expression>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub compositions: Vec<compositions::Composition>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scene3d: Option<crate::scene3d::Scene>,
}

impl Default for Motion {
    fn default() -> Self {
        Self {
            duration: 2.0,
            fps: 30.0,
            looped: true,
            tracks: vec![],
            expressions: vec![],
            compositions: vec![],
            scene3d: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub dx: f32,
    pub dy: f32,
    pub rotation: f32,
    pub scale: f32,
    /// Multiplier on the designed width. 1 leaves it alone.
    pub width_scale: f32,
    /// Multiplier on the designed height. 1 leaves it alone.
    pub height_scale: f32,
    pub opacity: Option<f32>,
    pub stroke_reveal: Option<f32>,
    pub fill_reveal: Option<f32>,
    pub gradient_angle: Option<f32>,
    /// Added to the designed stroke width, in pixels.
    pub stroke_width: Option<f32>,
    /// Replaces the designed fill color while this key is active.
    pub fill_color: Option<Rgba>,
    /// Added to the designed dash length, in pixels.
    pub dash: Option<f32>,
    /// Added to the designed gap length, in pixels.
    pub gap: Option<f32>,
    /// Added to the designed dash offset, in pixels.
    pub dash_length: Option<f32>,
}

impl Pose {
    fn set_numeric(&mut self, prop: Prop, value: f32) {
        match prop {
            Prop::X => self.dx = value,
            Prop::Y => self.dy = value,
            Prop::Rotation => self.rotation = value,
            Prop::Scale => self.scale = value,
            Prop::Width => self.width_scale = value,
            Prop::Height => self.height_scale = value,
            Prop::Opacity => self.opacity = Some(value.clamp(0., 1.)),
            Prop::StrokeReveal => self.stroke_reveal = Some(value.clamp(0., 1.)),
            Prop::FillReveal => self.fill_reveal = Some(value.clamp(0., 1.)),
            Prop::GradientAngle => self.gradient_angle = Some(value),
            Prop::StrokeWidth => self.stroke_width = Some(value),
            Prop::Dash => self.dash = Some(value),
            Prop::Gap => self.gap = Some(value),
            Prop::DashLength => self.dash_length = Some(value),
            Prop::Fill => (),
        }
    }
    pub fn identity() -> Self {
        Self {
            dx: 0.0,
            dy: 0.0,
            rotation: 0.0,
            scale: 1.0,
            width_scale: 1.0,
            height_scale: 1.0,
            opacity: None,
            stroke_reveal: None,
            fill_reveal: None,
            gradient_angle: None,
            stroke_width: None,
            fill_color: None,
            dash: None,
            gap: None,
            dash_length: None,
        }
    }

    pub fn is_identity(self) -> bool {
        self.dx.abs() < 1e-5
            && self.dy.abs() < 1e-5
            && self.rotation.abs() < 1e-5
            && (self.scale - 1.0).abs() < 1e-5
            && (self.width_scale - 1.0).abs() < 1e-5
            && (self.height_scale - 1.0).abs() < 1e-5
            && self.opacity.is_none()
            && self.stroke_reveal.is_none()
            && self.fill_reveal.is_none()
            && self.gradient_angle.is_none()
            && self.stroke_width.is_none()
            && self.fill_color.is_none()
            && self.dash.is_none()
            && self.gap.is_none()
            && self.dash_length.is_none()
    }

    pub fn map(self, center: Pt, p: Pt) -> Pt {
        let mut q = p - center;
        q.x *= self.scale * self.width_scale;
        q.y *= self.scale * self.height_scale;
        q = q.rotate(self.rotation);
        q + center + Pt::new(self.dx, self.dy)
    }

    pub fn unmap(self, center: Pt, p: Pt) -> Pt {
        let mut q = p - Pt::new(self.dx, self.dy) - center;
        q = q.rotate(-self.rotation);
        let sx = self.scale * self.width_scale;
        let sy = self.scale * self.height_scale;
        if sx.abs() > 1e-6 {
            q.x /= sx;
        }
        if sy.abs() > 1e-6 {
            q.y /= sy;
        }
        q + center
    }

    pub fn map_bounds(self, b: crate::geom::Bounds) -> crate::geom::Bounds {
        let c = b.center();
        let corners = [
            Pt::new(b.min.x, b.min.y),
            Pt::new(b.max.x, b.min.y),
            Pt::new(b.max.x, b.max.y),
            Pt::new(b.min.x, b.max.y),
        ];
        let mut out = crate::geom::Bounds::from_pt(self.map(c, corners[0]));
        for p in corners.iter().skip(1) {
            out.union_pt(self.map(c, *p));
        }
        out
    }

    pub fn to_skia(self, center: Pt) -> tiny_skia::Transform {
        use tiny_skia::Transform;
        if self.is_identity() {
            return Transform::identity();
        }
        let deg = self.rotation.to_degrees();
        let mut t = Transform::from_translate(-center.x, -center.y);
        t = Transform::from_scale(
            self.scale * self.width_scale,
            self.scale * self.height_scale,
        )
        .pre_concat(t);
        if deg.abs() > 1e-5 {
            t = Transform::from_rotate(deg).pre_concat(t);
        }
        Transform::from_translate(center.x + self.dx, center.y + self.dy).pre_concat(t)
    }
}

impl Motion {
    pub fn is_empty(&self) -> bool {
        self.tracks.iter().all(|t| t.keys.is_empty())
            && !self.expressions.iter().any(|e| e.enabled)
            && self.compositions.is_empty()
            && self.scene3d.as_ref().is_none_or(|s| s.objects.is_empty())
    }

    pub fn value(&self, shape: u64, prop: Prop, t: f32) -> Option<f32> {
        if self
            .expressions
            .iter()
            .any(|e| e.shape == shape && e.prop == prop && e.enabled)
        {
            return expressions::Evaluation::new(self, t, &mut || true)
                .value(shape, prop)
                .ok()
                .flatten()
                .or_else(|| self.key_value(shape, prop, t));
        }
        self.key_value(shape, prop, t)
    }

    fn key_value(&self, shape: u64, prop: Prop, t: f32) -> Option<f32> {
        let track = self
            .tracks
            .iter()
            .find(|tr| tr.shape == shape && tr.prop == prop)?;
        eval_keys(&track.keys, t, self.duration)
    }

    pub fn pose(&self, shape: u64, t: f32) -> Pose {
        let mut pose = self.keyed_pose(shape, t);
        let mut keep = || true;
        let mut evaluation = expressions::Evaluation::new(self, t, &mut keep);
        for expression in self
            .expressions
            .iter()
            .filter(|e| e.shape == shape && e.enabled)
        {
            if let Ok(Some(value)) = evaluation.value(shape, expression.prop) {
                pose.set_numeric(expression.prop, value);
            }
        }
        pose
    }

    fn keyed_pose(&self, shape: u64, t: f32) -> Pose {
        Pose {
            dx: self.key_value(shape, Prop::X, t).unwrap_or(0.0),
            dy: self.key_value(shape, Prop::Y, t).unwrap_or(0.0),
            rotation: self.key_value(shape, Prop::Rotation, t).unwrap_or(0.0),
            scale: self.key_value(shape, Prop::Scale, t).unwrap_or(1.0),
            width_scale: self.key_value(shape, Prop::Width, t).unwrap_or(1.0),
            height_scale: self.key_value(shape, Prop::Height, t).unwrap_or(1.0),
            opacity: self.key_value(shape, Prop::Opacity, t),
            stroke_reveal: self.key_value(shape, Prop::StrokeReveal, t),
            fill_reveal: self.key_value(shape, Prop::FillReveal, t),
            gradient_angle: self.key_value(shape, Prop::GradientAngle, t),
            stroke_width: self.key_value(shape, Prop::StrokeWidth, t),
            fill_color: self.color_value(shape, Prop::Fill, t),
            dash: self.key_value(shape, Prop::Dash, t),
            gap: self.key_value(shape, Prop::Gap, t),
            dash_length: self.key_value(shape, Prop::DashLength, t),
        }
    }

    /// Evaluate all expression targets under one cancellable frame budget.
    /// Args: sample time and keep-going callback. Returns pose overrides or a named error.
    pub fn evaluate_frame(
        &self,
        time: f32,
        keep: &mut dyn FnMut() -> bool,
    ) -> Result<HashMap<u64, Pose>, expressions::Error> {
        let mut poses = HashMap::new();
        let mut evaluation = expressions::Evaluation::new(self, time, keep);
        if self.expressions.len() > expressions::MAX_EXPRESSIONS {
            return Err(expressions::Error {
                code: expressions::ErrorCode::WorkLimit,
                shape: 0,
                prop: Prop::X,
                message: "at most 256 expressions per composition".into(),
            });
        }
        for expression in self.expressions.iter().filter(|e| e.enabled) {
            let value = evaluation.value(expression.shape, expression.prop)?;
            if let Some(value) = value {
                poses
                    .entry(expression.shape)
                    .or_insert_with(|| self.keyed_pose(expression.shape, time))
                    .set_numeric(expression.prop, value);
            }
        }
        Ok(poses)
    }

    /// Replace a numeric expression while preserving keys underneath it.
    /// Args: persistent id, channel and optional source. Returns validation errors without mutation.
    pub fn set_expression(
        &mut self,
        shape: u64,
        prop: Prop,
        source: Option<String>,
    ) -> Result<(), String> {
        if prop == Prop::Fill {
            return Err("Fill expressions require a numeric channel".into());
        }
        if source
            .as_ref()
            .is_some_and(|s| s.len() > expressions::MAX_SOURCE)
        {
            return Err("WorkLimit: expression exceeds 4096 bytes".into());
        }
        if source.is_some()
            && self.expressions.len() >= expressions::MAX_EXPRESSIONS
            && !self
                .expressions
                .iter()
                .any(|e| e.shape == shape && e.prop == prop)
        {
            return Err("WorkLimit: at most 256 expressions per composition".into());
        }
        self.expressions
            .retain(|e| e.shape != shape || e.prop != prop);
        if let Some(source) = source.filter(|s| !s.trim().is_empty()) {
            self.expressions.push(expressions::Expression {
                shape,
                prop,
                source,
                enabled: true,
            });
        }
        Ok(())
    }

    /// Sample a fill color. Empty when this shape has no fill keys.
    pub fn color_value(&self, shape: u64, prop: Prop, t: f32) -> Option<Rgba> {
        let track = self
            .tracks
            .iter()
            .find(|tr| tr.shape == shape && tr.prop == prop)?;
        eval_color(&track.keys, t, self.duration)
    }

    /// Key a fill color. The first key away from zero keeps the designed color at the start.
    pub fn set_color_key(&mut self, shape: u64, t: f32, color: Rgba, ease: Ease) {
        let duration = self.duration.max(0.05);
        let t = t.clamp(0.0, duration);
        let idx = self.ensure_track(shape, Prop::Fill);
        let keys = &mut self.tracks[idx].keys;
        if let Some(k) = keys.iter_mut().find(|k| (k.t - t).abs() < 1.0 / 120.0) {
            k.color = Some(color);
            k.ease = ease;
        } else {
            keys.push(Key::color_at(t, color, ease));
            keys.sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap_or(std::cmp::Ordering::Equal));
        }
    }

    pub fn set_key(&mut self, shape: u64, prop: Prop, t: f32, value: f32, ease: Ease) {
        let duration = self.duration.max(0.05);
        let t = t.clamp(0.0, duration);
        let idx = self.ensure_track(shape, prop);
        let keys = &mut self.tracks[idx].keys;
        if keys.is_empty() && t > 1e-3 {
            keys.push(Key::at(0.0, prop.identity(), ease));
        }
        if let Some(k) = keys.iter_mut().find(|k| (k.t - t).abs() < 1.0 / 120.0) {
            k.value = value;
            k.ease = ease;
        } else {
            keys.push(Key::at(t, value, ease));
            keys.sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap_or(std::cmp::Ordering::Equal));
        }
    }

    pub fn remove_key(&mut self, shape: u64, prop: Prop, index: usize) {
        if let Some(track) = self
            .tracks
            .iter_mut()
            .find(|tr| tr.shape == shape && tr.prop == prop)
            && index < track.keys.len()
        {
            track.keys.remove(index);
        }
        self.tracks.retain(|tr| !tr.keys.is_empty());
    }

    pub fn has_shape(&self, id: u64) -> bool {
        self.tracks.iter().any(|tr| tr.shape == id)
            || self.expressions.iter().any(|e| e.shape == id)
    }

    pub fn key_after_remove(
        &self,
        shape: u64,
        prop: Prop,
        index: usize,
    ) -> Option<(u64, Prop, usize)> {
        if let Some(track) = self
            .tracks
            .iter()
            .find(|tr| tr.shape == shape && tr.prop == prop)
            && !track.keys.is_empty()
        {
            return Some((shape, prop, index.min(track.keys.len() - 1)));
        }
        self.tracks
            .iter()
            .find(|tr| tr.shape == shape && !tr.keys.is_empty())
            .map(|tr| (shape, tr.prop, 0))
    }

    pub fn drop_shape(&mut self, id: u64) {
        self.tracks.retain(|tr| tr.shape != id);
        self.expressions.retain(|e| e.shape != id);
    }

    pub fn drop_shapes(&mut self, ids: &[u64]) {
        self.tracks.retain(|tr| !ids.contains(&tr.shape));
        self.expressions.retain(|e| !ids.contains(&e.shape));
    }

    pub fn shapes(&self) -> Vec<u64> {
        let mut ids: Vec<u64> = self.tracks.iter().map(|t| t.shape).collect();
        ids.extend(self.expressions.iter().map(|e| e.shape));
        ids.sort_unstable();
        ids.dedup();
        ids
    }

    pub fn key_times(&self, shape: u64) -> Vec<f32> {
        let mut ts: Vec<f32> = self
            .tracks
            .iter()
            .filter(|tr| tr.shape == shape)
            .flat_map(|tr| tr.keys.iter().map(|k| k.t))
            .collect();
        ts.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        ts.dedup_by(|a, b| (*a - *b).abs() < 1e-4);
        ts
    }

    fn ensure_track(&mut self, shape: u64, prop: Prop) -> usize {
        if let Some(i) = self
            .tracks
            .iter()
            .position(|tr| tr.shape == shape && tr.prop == prop)
        {
            i
        } else {
            self.tracks.push(Track {
                shape,
                prop,
                keys: vec![],
            });
            self.tracks.len() - 1
        }
    }

    pub fn sample_times(&self, shape: u64) -> Vec<f32> {
        let mut times = self.key_times(shape);
        if self
            .expressions
            .iter()
            .any(|e| e.shape == shape && e.enabled)
        {
            let count = (self.duration * self.fps).ceil().clamp(1., 10_000.) as usize;
            times.extend((0..=count).map(|i| self.duration * i as f32 / count as f32));
        }
        if times.is_empty() {
            return times;
        }
        times.extend([0.0, self.duration.max(0.05)]);
        for track in self.tracks.iter().filter(|track| track.shape == shape) {
            for pair in track.keys.windows(2) {
                if pair[0].ease == Ease::Hold {
                    times.push((pair[1].t - 0.00001).max(pair[0].t));
                }
                if pair[0].ease != Ease::Linear {
                    for i in 1..16 {
                        times.push(pair[0].t + (pair[1].t - pair[0].t) * i as f32 / 16.0);
                    }
                }
            }
        }
        times.retain(|time| time.is_finite() && *time >= 0.0 && *time <= self.duration.max(0.05));
        times.sort_by(f32::total_cmp);
        times.dedup_by(|a, b| (*a - *b).abs() < 1e-5);
        times
    }

    pub fn css_keyframes(&self, shape: u64, name: &str, rest_opacity: f32) -> Option<String> {
        let times = self.sample_times(shape);
        if times.is_empty() {
            return None;
        }
        let duration = self.duration.max(0.05);
        let mut css = format!("@keyframes {name} {{\n");
        let mut opacity = format!("@keyframes {name}-opacity {{\n");
        for time in times {
            let pose = self.pose(shape, time);
            let percent = (time / duration * 100.0).clamp(0.0, 100.0);
            css.push_str(&format!(
                "  {percent:.5}% {{ transform: translate({:.4}px, {:.4}px) rotate({:.4}deg) scale({:.5}, {:.5}); }}\n",
                pose.dx,
                pose.dy,
                pose.rotation.to_degrees(),
                pose.scale * pose.width_scale,
                pose.scale * pose.height_scale
            ));
            opacity.push_str(&format!(
                "  {percent:.5}% {{ opacity: {:.5}; }}\n",
                pose.opacity.unwrap_or(rest_opacity)
            ));
        }
        css.push_str("}\n");
        opacity.push_str("}\n");
        css.push_str(&opacity);
        Some(css)
    }
}

fn eval_keys(keys: &[Key], t: f32, duration: f32) -> Option<f32> {
    if keys.is_empty() {
        return None;
    }
    let t = t.clamp(0.0, duration.max(keys.last().map(|k| k.t).unwrap_or(0.0)));
    if t <= keys[0].t {
        return Some(keys[0].value);
    }
    let last = keys.last().unwrap();
    if t >= last.t {
        return Some(last.value);
    }
    for w in keys.windows(2) {
        if t >= w[0].t && t <= w[1].t {
            let span = (w[1].t - w[0].t).max(1e-9);
            let u = w[0].ease.apply((t - w[0].t) / span);
            return Some(w[0].value + (w[1].value - w[0].value) * u);
        }
    }
    Some(last.value)
}

fn eval_color(keys: &[Key], t: f32, duration: f32) -> Option<Rgba> {
    if keys.is_empty() || keys.iter().any(|key| key.color.is_none()) {
        return None;
    }
    let t = t.clamp(0.0, duration.max(keys.last().map(|k| k.t).unwrap_or(0.0)));
    if t <= keys[0].t {
        return keys[0].color;
    }
    let last = keys.last().unwrap();
    if t >= last.t {
        return last.color;
    }
    for pair in keys.windows(2) {
        if t >= pair[0].t && t <= pair[1].t {
            let span = (pair[1].t - pair[0].t).max(1e-9);
            let u = pair[0].ease.apply((t - pair[0].t) / span);
            return Some(lerp_rgba(pair[0].color.unwrap(), pair[1].color.unwrap(), u));
        }
    }
    last.color
}

fn lerp_rgba(from: Rgba, to: Rgba, u: f32) -> Rgba {
    let channel =
        |start: u8, end: u8| (start as f32 + (end as f32 - start as f32) * u).round() as u8;
    Rgba::new(
        channel(from.r, to.r),
        channel(from.g, to.g),
        channel(from.b, to.b),
        channel(from.a, to.a),
    )
}

/// A real path-length reveal shared by the native renderer and export helpers.
/// Contours are traversed in document order; completed closed contours close,
/// while the currently drawing contour keeps an open cap at its endpoint.
pub fn trimmed_stroke_path(shape: &Shape, progress: f32) -> Option<tiny_skia::Path> {
    let progress = progress.clamp(0.0, 1.0);
    if progress <= 0.0 {
        return None;
    }
    let contours = shape.world_contours(128);
    let closed = shape.geom.is_closed();
    let total: f32 = contours
        .iter()
        .map(|points| {
            points
                .windows(2)
                .map(|pair| (pair[1] - pair[0]).length())
                .sum::<f32>()
                + if closed && points.len() > 1 {
                    (points[0] - points[points.len() - 1]).length()
                } else {
                    0.0
                }
        })
        .sum();
    let mut remaining = total * progress;
    let mut path = tiny_skia::PathBuilder::new();
    for points in contours.iter().filter(|points| points.len() >= 2) {
        if remaining <= 0.0 {
            break;
        }
        path.move_to(points[0].x, points[0].y);
        let edge_count = points.len() - usize::from(!closed);
        let mut complete = true;
        for index in 0..edge_count {
            let a = points[index];
            let b = points[(index + 1) % points.len()];
            let length = (b - a).length();
            if length <= 1e-6 {
                continue;
            }
            if remaining + 1e-5 >= length {
                path.line_to(b.x, b.y);
                remaining -= length;
            } else {
                let endpoint = a.lerp(b, (remaining / length).clamp(0.0, 1.0));
                path.line_to(endpoint.x, endpoint.y);
                remaining = 0.0;
                complete = false;
                break;
            }
        }
        if closed && complete {
            path.close();
        }
    }
    path.finish()
}

/// Resolve an editable canvas selection to its persistent animation target.
/// Raster selections use RASTER_ID, but tracks must use the layer's unique ID.
pub fn target(doc: &Document, layer: usize, id: u64) -> Option<crate::motion_presets::Target> {
    if !doc.layer_editable(layer) {
        return None;
    }
    let layer = doc.layers.get(layer)?;
    if id == crate::document::RASTER_ID {
        Some(crate::motion_presets::Target {
            id: layer.id,
            bounds: layer.kind.raster_bounds()?,
            opacity: layer.opacity,
        })
    } else {
        let shape = layer.find(id)?;
        (shape.visible && !shape.locked && !shape.guide).then(|| crate::motion_presets::Target {
            id,
            bounds: shape.world_bbox(),
            opacity: shape.opacity,
        })
    }
}

/// Convert a persisted track target back into a canvas selection.
pub fn selection(doc: &Document, id: u64) -> Option<(usize, u64)> {
    doc.layers.iter().enumerate().find_map(|(li, layer)| {
        if layer.id == id && layer.kind.pixels().is_some() {
            Some((li, crate::document::RASTER_ID))
        } else {
            layer.find(id).map(|_| (li, id))
        }
    })
}

pub fn hit_test(
    doc: &Document,
    t: f32,
    overrides: &HashMap<u64, Pose>,
    p: Pt,
    slack: f32,
) -> Option<(usize, u64)> {
    for (li, layer) in doc.layers.iter().enumerate().rev() {
        if !doc.layer_editable(li) {
            continue;
        }
        if !crate::compositor::clipping_visible_at(doc, li, p, Some(t), Some(overrides)) {
            continue;
        }
        if let Some(bounds) = layer.kind.raster_bounds() {
            let pose = overrides
                .get(&layer.id)
                .copied()
                .unwrap_or_else(|| doc.motion.pose(layer.id, t));
            if layer.kind.raster_contains(pose.unmap(bounds.center(), p)) {
                return Some((li, crate::document::RASTER_ID));
            }
        }
        if let Some(shapes) = layer.kind.shapes() {
            for index in doc.layout_paint_order(li).into_iter().rev() {
                let shape = &shapes[index];
                if !shape.visible || shape.locked || (shape.guide && !doc.ruler.guides_visible) {
                    continue;
                }
                let pose = overrides
                    .get(&shape.id)
                    .copied()
                    .unwrap_or_else(|| doc.motion.pose(shape.id, t));
                let sample = |id| {
                    overrides
                        .get(&id)
                        .copied()
                        .unwrap_or_else(|| doc.motion.pose(id, t))
                };
                let Some(point) = doc.layout_hit_point_with(li, shape.id, p, sample) else {
                    continue;
                };
                let Some(inverse) = pose.to_skia(shape.world_bbox().center()).invert() else {
                    continue;
                };
                let mut q = tiny_skia::Point::from_xy(point.x, point.y);
                inverse.map_point(&mut q);
                let q = Pt::new(q.x, q.y);
                let s = slack / (pose.scale * pose.width_scale.max(pose.height_scale)).max(0.05);
                if (!shape.guide && shape.contains_world(q)) || shape.dist_world(q) <= s {
                    return Some((li, shape.id));
                }
            }
        }
    }
    None
}

pub fn hits_in_rect(
    doc: &Document,
    t: f32,
    overrides: &HashMap<u64, Pose>,
    r: crate::geom::Bounds,
) -> Vec<(usize, u64)> {
    let mut out = vec![];
    for (li, layer) in doc.layers.iter().enumerate() {
        if !doc.layer_editable(li) {
            continue;
        }
        if let Some(bounds) = layer.kind.raster_bounds() {
            let pose = overrides
                .get(&layer.id)
                .copied()
                .unwrap_or_else(|| doc.motion.pose(layer.id, t));
            if pose.map_bounds(bounds).intersects(r) {
                out.push((li, crate::document::RASTER_ID));
            }
        }
        if let Some(shapes) = layer.kind.shapes() {
            for shape in shapes {
                if !shape.visible || shape.locked || (shape.guide && !doc.ruler.guides_visible) {
                    continue;
                }
                let pose = overrides
                    .get(&shape.id)
                    .copied()
                    .unwrap_or_else(|| doc.motion.pose(shape.id, t));
                let parent =
                    crate::compositor::shape_parent_transform_with(doc, li, shape.id, |id| {
                        overrides
                            .get(&id)
                            .copied()
                            .unwrap_or_else(|| doc.motion.pose(id, t))
                    });
                let transform = parent.pre_concat(pose.to_skia(shape.world_bbox().center()));
                let mut b = None;
                for point in shape.world_contours(32).into_iter().flatten() {
                    let mut point = tiny_skia::Point::from_xy(point.x, point.y);
                    transform.map_point(&mut point);
                    let point = Pt::new(point.x, point.y);
                    b.get_or_insert_with(|| crate::geom::Bounds::from_pt(point))
                        .union_pt(point);
                }
                let Some(b) = b else {
                    continue;
                };
                if b.intersects(r) {
                    out.push((li, shape.id));
                }
            }
        }
    }
    out
}

/// Lottie shape export. Unsupported raster masks/effects fail explicitly;
/// animated SVG remains the complete document export for those compositions.
pub fn export_lottie(doc: &Document) -> Result<String, String> {
    doc.require_no_layer_clipping("Lottie")?;
    if doc.layers.iter().any(|l| {
        l.svg_filter.is_some()
            || l.kind.shapes().is_some_and(|shapes| {
                shapes
                    .iter()
                    .any(|s| matches!(s.style.fill, Fill::Pattern(_)))
            })
    }) {
        return Err("Lottie cannot preserve SVG patterns or source filter graphs. Export SVG to retain them.".into());
    }
    if !doc.mask_sources().is_empty() {
        return Err(
            "Lottie cannot preserve live artwork masks here. Export animated SVG to keep them."
                .into(),
        );
    }
    if doc.motion.scene3d.is_some() {
        return Err("SceneUnsupported: Lottie cannot preserve model scenes; use motion project or raster animation".into());
    }
    compositions::validate(doc)?;
    for id in doc.motion.shapes() {
        for time in doc.motion.sample_times(id) {
            doc.motion
                .evaluate_frame(time, &mut || true)
                .map_err(|e| e.to_string())?;
        }
    }
    let fps = doc.motion.fps.clamp(1.0, 120.0);
    let op = (doc.motion.duration * fps).max(1.0);
    let mut layers = Vec::new();
    let mut assets = Vec::new();
    let mut ind = 1i32;
    for layer in doc.layers.iter().rev() {
        if !layer.visible || layer.opacity <= 0.0 || crate::compositor::is_paper_raster(layer) {
            continue;
        }
        let Some(shapes) = layer.kind.shapes() else {
            if layer
                .kind
                .pixels()
                .is_some_and(|pixels| pixels.is_invisible())
            {
                continue;
            }
            return Err("Lottie cannot preserve pixel layers here. Export animated SVG to keep the complete composition.".into());
        };
        if !shapes.iter().any(|shape| shape.visible && !shape.guide) {
            continue;
        }
        if layer.mask.is_some() || !layer.artwork_masks.is_empty() || layer.filters.active() {
            return Err("Lottie cannot preserve layer masks or effects here. Export animated SVG to keep them.".into());
        }
        let mut parts = Vec::new();
        for shape in shapes
            .iter()
            .rev()
            .filter(|shape| shape.visible && !shape.guide)
        {
            if shape.filters.active()
                || shape.mask.is_some()
                || !shape.artwork_masks.is_empty()
                || shape
                    .style
                    .stroke
                    .as_ref()
                    .is_some_and(|s| s.alignment != crate::document::StrokeAlignment::Center)
            {
                return Err(
                    "Lottie cannot preserve object masks, aligned strokes or effects here. Export animated SVG to keep them."
                        .into(),
                );
            }
            if shape
                .style
                .fill
                .gradient()
                .into_iter()
                .chain(shape.style.stroke.as_ref().and_then(|s| s.gradient.clone()))
                .any(|g| {
                    matches!(
                        g.kind,
                        crate::gradient::GradientKind::Shape | crate::gradient::GradientKind::Conic
                    )
                })
            {
                return Err("Lottie does not support shape or conic gradients. Export animated SVG to preserve them.".into());
            }
            // Stroke sits above fill. Separate layers let a fill mask leave the outline intact.
            for stroke in [true, false] {
                if let Some(part) = shape_layer(shape, &doc.motion, fps, op, ind, stroke) {
                    parts.push(part);
                    ind += 1;
                }
            }
        }
        if parts.is_empty() {
            continue;
        }
        if layer.opacity < 1.0 || layer.blend != crate::color::Blend::Normal {
            let id = format!("layer-{}", layer.id);
            assets.push(json!({"id": id, "w": doc.width, "h": doc.height, "layers": parts}));
            let blend = crate::color::Blend::ALL
                .iter()
                .position(|b| *b == layer.blend)
                .unwrap_or(0);
            layers.push(json!({"ty":0,"ind":ind,"refId":id,"nm":layer.name,"sr":1,"ip":0,"op":op,"st":0,"w":doc.width,"h":doc.height,"bm":blend,
                "ks":{"p":{"a":0,"k":[0,0,0]},"a":{"a":0,"k":[0,0,0]},"s":{"a":0,"k":[100,100,100]},"r":{"a":0,"k":0},"o":{"a":0,"k":layer.opacity*100.0}}}));
            ind += 1;
        } else {
            layers.extend(parts);
        }
    }
    compositions::append_lottie(doc, fps, &mut assets, &mut layers, ind)?;
    serde_json::to_string_pretty(&json!({
        "v":"5.7.4","fr":fps,"ip":0,"op":op,"w":doc.width.round() as i32,"h":doc.height.round() as i32,
        "nm":doc.name,"ddd":0,"assets":assets,"layers":layers
    })).map_err(|error| error.to_string())
}

/// dotLottie zip for `doc`.
///
/// Writes `manifest.json` and `animations/animation.json`. The animation file
/// is the JSON from [`export_lottie`]. Returns the zip bytes, or that export's
/// error when the composition cannot be preserved.
pub fn export_dotlottie(doc: &Document) -> Result<Vec<u8>, String> {
    let animation = export_lottie(doc)?;
    let manifest = r#"{"version":"1.0","revision":1,"generator":"omadesign","animations":[{"id":"animation"}]}"#;
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    zip.start_file("manifest.json", options)
        .map_err(|error| error.to_string())?;
    std::io::Write::write_all(&mut zip, manifest.as_bytes()).map_err(|error| error.to_string())?;
    zip.start_file(
        "animations/animation.json",
        zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated),
    )
    .map_err(|error| error.to_string())?;
    std::io::Write::write_all(&mut zip, animation.as_bytes()).map_err(|error| error.to_string())?;
    Ok(zip
        .finish()
        .map_err(|error| error.to_string())?
        .into_inner())
}

fn shape_layer(
    shape: &Shape,
    motion: &Motion,
    fps: f32,
    op: f32,
    ind: i32,
    stroke: bool,
) -> Option<Value> {
    let center = shape.world_bbox().center();
    let mut items = lottie_paths(shape, center);
    if items.is_empty() {
        return None;
    }
    if stroke {
        let outline = shape.style.stroke.as_ref().filter(|outline| {
            outline.width > 0.0
                && (outline.color.a > 0
                    || outline
                        .gradient
                        .as_ref()
                        .is_some_and(|g| g.stops.iter().any(|s| s.color.a > 0)))
        })?;
        let mut paint = lottie_stroke(outline, 1.0);
        if let Some(gradient) = &outline.gradient {
            let mut g = lottie_gradient(gradient, shape, center, 1);
            g["ty"] = json!("gs");
            for field in ["w", "lc", "lj", "ml", "d"] {
                if let Some(value) = paint.get(field) {
                    g[field] = value.clone();
                }
            }
            paint = g;
        }
        items.push(paint);
        if motion.value(shape.id, Prop::StrokeReveal, 0.0).is_some() {
            let times = motion.sample_times(shape.id);
            items.push(json!({"ty":"tm","nm":"Draw stroke","s":{"a":0,"k":0},
                "e":lottie_scalar_anim(&times,fps,|t|motion.pose(shape.id,t).stroke_reveal.unwrap_or(1.0).clamp(0.0,1.0)*100.0),
                "o":{"a":0,"k":0},"m":2,"hd":false}));
        }
    } else {
        if !shape.geom.is_closed() {
            return None;
        }
        items.push(lottie_fill_style(shape, center)?);
    }
    items.push(json!({"ty":"tr","p":{"a":0,"k":[0,0]},"a":{"a":0,"k":[0,0]},"s":{"a":0,"k":[100,100]},"r":{"a":0,"k":0},"o":{"a":0,"k":100},"sk":{"a":0,"k":0},"sa":{"a":0,"k":0}}));
    let mut layer = json!({"ddd":0,"ind":ind,"ty":4,"nm":format!("{} · {}",shape.name,if stroke {"Stroke"} else {"Fill"}),"sr":1,
        "ks":lottie_transform(shape,motion,fps,center),"ao":0,"shapes":[{"ty":"gr","nm":shape.name,"it":items,"hd":false}],
        "ip":0,"op":op,"st":0,"bm":0});
    if !stroke && motion.value(shape.id, Prop::FillReveal, 0.0).is_some() {
        let times = motion.sample_times(shape.id);
        let bounds = shape.world_bbox();
        let sample = |t| {
            let progress = motion
                .pose(shape.id, t)
                .fill_reveal
                .unwrap_or(1.0)
                .clamp(0.0, 1.0);
            let y = bounds.max.y - bounds.height() * progress;
            json!({"c":true,"v":[[bounds.min.x-center.x,y-center.y],[bounds.max.x-center.x,y-center.y],[bounds.max.x-center.x,bounds.max.y-center.y],[bounds.min.x-center.x,bounds.max.y-center.y]],"i":[[0,0],[0,0],[0,0],[0,0]],"o":[[0,0],[0,0],[0,0],[0,0]]})
        };
        let keys: Vec<_> = times.iter().enumerate().map(|(index,time)| {
            let mut key = json!({"t":time*fps,"s":[sample(*time)],"i":{"x":0.667,"y":0.667},"o":{"x":0.333,"y":0.333}});
            if let Some(next) = times.get(index+1) { key["e"] = json!([sample(*next)]); }
            key
        }).collect();
        layer["hasMask"] = json!(true);
        layer["masksProperties"] = json!([{"inv":false,"nm":"Fill up","mode":"a","pt":{"a":1,"k":keys},"o":{"a":0,"k":100},"x":{"a":0,"k":0}}]);
    }
    Some(layer)
}

fn lottie_paths(shape: &Shape, center: Pt) -> Vec<Value> {
    let closed = shape.geom.is_closed();
    let mut paths = Vec::new();
    if let Geom::Path { anchors, .. } = &shape.geom {
        if anchors.len() < 2 {
            return paths;
        }
        let rotation_center = shape.geom.bbox().center();
        let vertices: Vec<_> = anchors
            .iter()
            .map(|anchor| {
                let p = anchor.pt.rotate_about(rotation_center, shape.rotation) - center;
                json!([p.x, p.y])
            })
            .collect();
        let incoming: Vec<_> = anchors
            .iter()
            .map(|anchor| {
                let p = anchor.h_in.rotate(shape.rotation);
                json!([p.x, p.y])
            })
            .collect();
        let outgoing: Vec<_> = anchors
            .iter()
            .map(|anchor| {
                let p = anchor.h_out.rotate(shape.rotation);
                json!([p.x, p.y])
            })
            .collect();
        paths.push(json!({"ty":"sh","nm":"Path","ks":{"a":0,"k":{"c":closed,"v":vertices,"i":incoming,"o":outgoing}},"hd":false}));
    } else {
        for contour in shape
            .world_contours(128)
            .into_iter()
            .filter(|contour| contour.len() >= 2)
        {
            let vertices: Vec<_> = contour
                .iter()
                .map(|p| json!([p.x - center.x, p.y - center.y]))
                .collect();
            let tangents: Vec<_> = contour.iter().map(|_| json!([0, 0])).collect();
            paths.push(json!({"ty":"sh","nm":"Path","ks":{"a":0,"k":{"c":closed,"v":vertices,"i":tangents,"o":tangents}},"hd":false}));
        }
    }
    paths
}

fn lottie_fill_style(shape: &Shape, center: Pt) -> Option<Value> {
    let rule = if matches!(shape.geom, Geom::Poly { winding: true, .. }) {
        1
    } else {
        2
    };
    match &shape.style.fill {
        Fill::Gradient(g) => Some(lottie_gradient(g, shape, center, rule)),
        Fill::None | Fill::Pattern(_) => None,
        Fill::Solid(color) => {
            let mut fill = lottie_fill(*color, 1.0);
            fill["r"] = json!(rule);
            Some(fill)
        }
        fill => {
            let bounds = shape.geom.bbox();
            let (start, end, c0, c1, kind) = match fill {
                Fill::Linear { from, to, c0, c1 } => (
                    Pt::new(
                        bounds.min.x + from[0] * bounds.width(),
                        bounds.min.y + from[1] * bounds.height(),
                    ),
                    Pt::new(
                        bounds.min.x + to[0] * bounds.width(),
                        bounds.min.y + to[1] * bounds.height(),
                    ),
                    c0,
                    c1,
                    1,
                ),
                Fill::Radial { c0, c1 } => (
                    bounds.center(),
                    bounds.center() + Pt::new(bounds.width().max(bounds.height()) * 0.5, 0.0),
                    c0,
                    c1,
                    2,
                ),
                _ => unreachable!(),
            };
            let start = start.rotate_about(bounds.center(), shape.rotation) - center;
            let end = end.rotate_about(bounds.center(), shape.rotation) - center;
            let channel = |value: u8| value as f32 / 255.0;
            Some(
                json!({"ty":"gf","nm":"Gradient fill","t":kind,"r":rule,"o":{"a":0,"k":100},"s":{"a":0,"k":[start.x,start.y]},"e":{"a":0,"k":[end.x,end.y]},"h":{"a":0,"k":0},"a":{"a":0,"k":0},
                "g":{"p":2,"k":{"a":0,"k":[0,channel(c0.r),channel(c0.g),channel(c0.b),1,channel(c1.r),channel(c1.g),channel(c1.b),0,channel(c0.a),1,channel(c1.a)]}}}),
            )
        }
    }
}

fn lottie_gradient(
    gradient: &crate::gradient::Gradient,
    shape: &Shape,
    center: Pt,
    rule: u8,
) -> Value {
    let mut gradient = gradient.clone();
    gradient.normalize();
    let bounds = shape.geom.bbox();
    let (a, b) = gradient.endpoints(bounds);
    let a = a.rotate_about(bounds.center(), shape.rotation) - center;
    let b = b.rotate_about(bounds.center(), shape.rotation) - center;
    let mut stops = Vec::new();
    for stop in &gradient.stops {
        stops.extend([
            stop.offset,
            stop.color.r as f32 / 255.,
            stop.color.g as f32 / 255.,
            stop.color.b as f32 / 255.,
        ]);
    }
    for stop in &gradient.stops {
        stops.extend([stop.offset, stop.color.a as f32 / 255.]);
    }
    json!({"ty":"gf","nm":"Gradient fill","t":if gradient.kind==crate::gradient::GradientKind::Linear {1} else {2},"r":rule,"o":{"a":0,"k":100},"s":{"a":0,"k":[a.x,a.y]},"e":{"a":0,"k":[b.x,b.y]},"h":{"a":0,"k":0},"a":{"a":0,"k":0},"g":{"p":gradient.stops.len(),"k":{"a":0,"k":stops}}})
}

fn lottie_fill(c: Rgba, opacity: f32) -> Value {
    json!({
        "ty": "fl",
        "nm": "Fill",
        "c": {"a": 0, "k": [c.r as f32 / 255.0, c.g as f32 / 255.0, c.b as f32 / 255.0, 1.0]},
        "o": {"a": 0, "k": (c.a as f32 / 255.0) * opacity * 100.0},
        "r": 1,
        "bm": 0,
        "hd": false
    })
}

fn lottie_stroke(st: &Stroke, opacity: f32) -> Value {
    let cap = match st.cap {
        Cap::Butt => 1,
        Cap::Round => 2,
        Cap::Square => 3,
    };
    let join = match st.join {
        Join::Miter => 1,
        Join::Round => 2,
        Join::Bevel => 3,
    };
    let mut value = json!({
        "ty": "st",
        "nm": "Stroke",
        "c": {"a": 0, "k": [
            st.color.r as f32 / 255.0,
            st.color.g as f32 / 255.0,
            st.color.b as f32 / 255.0,
            1.0
        ]},
        "o": {"a": 0, "k": (st.color.a as f32 / 255.0) * opacity * 100.0},
        "w": {"a": 0, "k": st.width},
        "lc": cap,
        "lj": join,
        "ml": 4,
        "bm": 0,
        "hd": false
    });
    if let Some((on, off)) = st.dash {
        value["d"] = json!([{"n":"d","v":{"a":0,"k":on}},{"n":"g","v":{"a":0,"k":off}}]);
    }
    value
}

fn lottie_transform(shape: &Shape, motion: &Motion, fps: f32, center: Pt) -> Value {
    let times = motion.sample_times(shape.id);
    let mut result = json!({
        "o":lottie_scalar_anim(&times,fps,|t|motion.pose(shape.id,t).opacity.unwrap_or(shape.opacity)*100.0),
        "r":lottie_scalar_anim(&times,fps,|t|motion.pose(shape.id,t).rotation.to_degrees()),
        "p":lottie_vec2_anim(&times,fps,|t|{let pose=motion.pose(shape.id,t);[center.x+pose.dx,center.y+pose.dy]}),
        "a":{"a":0,"k":[0,0,0]},
        "s":lottie_vec2_anim(&times,fps,|t|{let pose=motion.pose(shape.id,t);[pose.scale*pose.width_scale*100.0, pose.scale*pose.height_scale*100.0]})
    });
    for (field, prop, factor) in [
        ("r", Prop::Rotation, 180. / std::f32::consts::PI),
        ("o", Prop::Opacity, 100.),
    ] {
        if let Some(channel) = lottie_native_channel(motion, shape.id, prop, fps, 0., factor) {
            result[field] = channel;
        }
    }
    let x =
        lottie_native_channel(motion, shape.id, Prop::X, fps, center.x, 1.).unwrap_or_else(|| {
            lottie_scalar_anim(&times, fps, |t| center.x + motion.pose(shape.id, t).dx)
        });
    let y =
        lottie_native_channel(motion, shape.id, Prop::Y, fps, center.y, 1.).unwrap_or_else(|| {
            lottie_scalar_anim(&times, fps, |t| center.y + motion.pose(shape.id, t).dy)
        });
    result["p"] = json!({"s":true,"x":x,"y":y});
    result
}

fn lottie_native_channel(
    motion: &Motion,
    id: u64,
    prop: Prop,
    fps: f32,
    offset: f32,
    factor: f32,
) -> Option<Value> {
    if motion
        .expressions
        .iter()
        .any(|e| e.shape == id && e.prop == prop && e.enabled)
    {
        return None;
    }
    let track = motion
        .tracks
        .iter()
        .find(|t| t.shape == id && t.prop == prop && !t.keys.is_empty())?;
    let keys: Vec<_> = track
        .keys
        .iter()
        .enumerate()
        .map(|(i, k)| {
            let mut v = json!({"t":k.t*fps,"s":[offset+k.value*factor]});
            if let Some(next) = track.keys.get(i + 1) {
                v["e"] = json!([offset + next.value * factor]);
            }
            let controls = match k.ease {
                Ease::Hold => {
                    v["h"] = json!(1);
                    None
                }
                Ease::CubicBezier { x1, y1, x2, y2 } => Some((x1, y1, x2, y2)),
                Ease::Linear => Some((0., 0., 1., 1.)),
                Ease::EaseIn => Some((1. / 3., 0., 2. / 3., 1. / 3.)),
                Ease::EaseOut => Some((1. / 3., 2. / 3., 2. / 3., 1.)),
                Ease::EaseInOut => Some((1. / 3., 0., 2. / 3., 1.)),
            };
            if let Some((x1, y1, x2, y2)) = controls {
                v["o"] = json!({"x":[x1],"y":[y1]});
                v["i"] = json!({"x":[x2],"y":[y2]});
            }
            v
        })
        .collect();
    Some(json!({"a":1,"k":keys}))
}

fn lottie_vec2_anim(times: &[f32], fps: f32, sample: impl Fn(f32) -> [f32; 2]) -> Value {
    let initial = sample(times.first().copied().unwrap_or(0.0));
    if times.len() < 2 || times.iter().all(|t| sample(*t) == initial) {
        return json!({"a":0,"k":[initial[0],initial[1],0]});
    }
    let keys:Vec<_>=times.iter().enumerate().map(|(index,time)|{
        let value=sample(*time);
        let mut key=json!({"t":time*fps,"s":[value[0],value[1],0],"i":{"x":[0.667],"y":[0.667]},"o":{"x":[0.333],"y":[0.333]}});
        if let Some(next)=times.get(index+1){let end=sample(*next);key["e"]=json!([end[0],end[1],0]);}
        key
    }).collect();
    json!({"a":1,"k":keys})
}

fn lottie_scalar_anim(times: &[f32], fps: f32, sample: impl Fn(f32) -> f32) -> Value {
    let initial = sample(times.first().copied().unwrap_or(0.0));
    if times.len() < 2 || times.iter().all(|t| sample(*t) == initial) {
        return json!({"a":0,"k":initial});
    }
    let keys:Vec<_>=times.iter().enumerate().map(|(index,time)|{
        let mut key=json!({"t":time*fps,"s":[sample(*time)],"i":{"x":[0.667],"y":[0.667]},"o":{"x":[0.333],"y":[0.333]}});
        if let Some(next)=times.get(index+1){key["e"]=json!([sample(*next)]);}
        key
    }).collect();
    json!({"a":1,"k":keys})
}

pub struct LottieImport {
    pub width: f32,
    pub height: f32,
    pub motion: Motion,
    pub shapes: Vec<Shape>,
}

/// Import a Lottie 5.x JSON. Shape layers (ty=4) with path/ellipse/rect.
///
/// `json` is the file text. Returns the shapes and timeline, or an error.
/// A JSON object with no `v`, no `fr` and no `layers` array is not a Lottie.
/// A Lottie whose layers produce no vectors says so.
pub fn import_lottie(json: &str) -> Result<LottieImport, String> {
    let json = json.trim_start_matches('\u{feff}');
    let v: Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    import_lottie_value(&v, 0, &mut vec![])
}

fn import_lottie_value(
    v: &Value,
    depth: usize,
    active: &mut Vec<String>,
) -> Result<LottieImport, String> {
    let Some(layers) = v.get("layers").and_then(Value::as_array) else {
        return Err(import_failure(&v));
    };
    let w = js_f32(&v["w"]).unwrap_or(1280.0);
    let h = js_f32(&v["h"]).unwrap_or(800.0);
    let fps = js_f32(&v["fr"]).unwrap_or(30.0).clamp(1.0, 120.0);
    let op = js_f32(&v["op"]).unwrap_or(fps * 2.0);
    let ip = js_f32(&v["ip"]).unwrap_or(0.0);
    let duration = ((op - ip) / fps).max(0.1);
    let mut motion = Motion {
        duration,
        fps,
        looped: true,
        tracks: vec![],
        ..Motion::default()
    };
    let mut seen_artwork = false;
    for layer in layers {
        if layer["ty"] == 0 && seen_artwork {
            return Err("CompositionUnsupported: interleaved vector and precomposition layers require a unified layer stack".into());
        }
        if layer["ty"] == 4 {
            seen_artwork = true;
        }
    }
    let mut shapes = Vec::new();
    for layer in layers.iter().rev() {
        let ty = js_f32(&layer["ty"]).unwrap_or(-1.0) as i32;
        if ty == 0 {
            let comp = compositions::lottie_composition(layer, v, fps, ip, depth + 1, active)?;
            apply_lottie_transform(
                &mut motion,
                comp.id,
                &layer["ks"],
                fps,
                ip,
                comp.position,
                comp.opacity,
            );
            motion.compositions.push(comp);
            continue;
        }
        if ty != 4 {
            if layers.iter().all(|l| l["ty"] != 0 && l["ty"] != 4) {
                return Err(import_failure(v));
            }
            return Err(format!("CompositionUnsupported: Lottie layer type {ty}"));
        }
        let Some((geom, fill, stroke)) = layer_geom(layer) else {
            continue;
        };
        let mut shape = Shape::new(geom, Style { fill, stroke });
        if let Some(nm) = layer["nm"].as_str() {
            shape.name = nm.to_string();
        }
        let ks = &layer["ks"];
        let rest = if ks["p"]["s"].as_bool() == Some(true) {
            Pt::new(
                parse_anim_scalar(&ks["p"]["x"])
                    .first()
                    .map(|(_, v)| *v)
                    .unwrap_or(0.),
                parse_anim_scalar(&ks["p"]["y"])
                    .first()
                    .map(|(_, v)| *v)
                    .unwrap_or(0.),
            )
        } else {
            parse_anim_vec2(&ks["p"])
                .first()
                .map(|(_, p)| *p)
                .or_else(|| js_vec2(&ks["p"]))
                .unwrap_or(Pt::ZERO)
        };
        shape.geom.translate(rest);
        apply_lottie_transform(&mut motion, shape.id, ks, fps, ip, rest, shape.opacity);
        shapes.push(shape);
    }
    if shapes.is_empty() && motion.compositions.is_empty() {
        return Err(import_failure(&v));
    }
    Ok(LottieImport {
        width: w,
        height: h,
        motion,
        shapes,
    })
}

/// Import Lottie JSON or a dotLottie zip from `bytes`.
///
/// JSON may start with whitespace. A zip (`PK`) is read from the animation
/// named in `manifest.json`, or from `animations/*.json`. Returns the same
/// import as [`import_lottie`], or an error containing "not a Lottie" when
/// the bytes are neither.
pub fn import_lottie_bytes(bytes: &[u8]) -> Result<LottieImport, String> {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    if starts_with_json_object(bytes) {
        let json = std::str::from_utf8(bytes).map_err(|_| "not a Lottie".to_string())?;
        return import_lottie(json);
    }
    if bytes.starts_with(b"PK") {
        let json = animation_json_from_dotlottie(bytes)?;
        return import_lottie(&json);
    }
    Err("not a Lottie".into())
}

fn starts_with_json_object(bytes: &[u8]) -> bool {
    bytes
        .iter()
        .find(|byte| !byte.is_ascii_whitespace())
        .copied()
        == Some(b'{')
}

fn import_failure(value: &Value) -> String {
    let marked = |key: &str| value.get(key).is_some_and(|item| !item.is_null());
    let has_layers = value.get("layers").is_some_and(Value::is_array);
    if !has_layers && !marked("v") && !marked("fr") {
        "not a Lottie".into()
    } else {
        "no vector layers".into()
    }
}

fn animation_json_from_dotlottie(bytes: &[u8]) -> Result<String, String> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes))
        .map_err(|_| "not a Lottie".to_string())?;
    if archive.is_empty() || archive.len() > 4_096 {
        return Err("not a Lottie".into());
    }
    let mut stored = HashMap::<String, String>::new();
    for index in 0..archive.len() {
        let file = archive
            .by_index(index)
            .map_err(|_| "not a Lottie".to_string())?;
        if file.is_dir() {
            continue;
        }
        let Some(key) = normalize_zip_path(file.name()) else {
            continue;
        };
        stored.insert(key, file.name().to_string());
    }
    let mut paths = Vec::new();
    if let Some(manifest) = zip_text(&mut archive, &stored, "manifest.json")? {
        if let Ok(manifest) = serde_json::from_str::<Value>(&manifest) {
            for path in manifest_animation_paths(&manifest) {
                push_new(&mut paths, path);
            }
        }
    }
    let mut found: Vec<String> = stored
        .keys()
        .filter(|name| is_packaged_animation(name))
        .cloned()
        .collect();
    found.sort();
    for path in found {
        push_new(&mut paths, path);
    }
    for path in paths {
        if let Some(json) = zip_text(&mut archive, &stored, &path)? {
            return Ok(json);
        }
    }
    Err("not a Lottie".into())
}

fn push_new(paths: &mut Vec<String>, path: String) {
    if !paths.iter().any(|have| have == &path) {
        paths.push(path);
    }
}

fn manifest_animation_paths(manifest: &Value) -> Vec<String> {
    let Some(animation) = preferred_animation(manifest) else {
        return Vec::new();
    };
    let mut paths = Vec::new();
    if let Some(file) = animation
        .get("file")
        .or_else(|| animation.get("path"))
        .and_then(Value::as_str)
    {
        if let Some(file) = normalize_zip_path(file) {
            paths.push(file);
        }
    }
    if let Some(id) = animation.get("id").and_then(Value::as_str) {
        if animation_id_ok(id) {
            paths.push(format!("animations/{id}.json"));
            paths.push(format!("a/{id}.json"));
        }
    }
    paths
}

fn preferred_animation(manifest: &Value) -> Option<&Value> {
    let animations = manifest.get("animations")?.as_array()?;
    let preferred = manifest
        .get("activeAnimationId")
        .and_then(Value::as_str)
        .or_else(|| {
            manifest
                .pointer("/initial/animation")
                .and_then(Value::as_str)
        });
    preferred
        .and_then(|id| {
            animations
                .iter()
                .find(|animation| animation.get("id").and_then(Value::as_str) == Some(id))
        })
        .or_else(|| animations.first())
}

fn animation_id_ok(id: &str) -> bool {
    !id.is_empty() && !id.contains(['/', '\\', '\0']) && id != "." && id != ".."
}

fn is_packaged_animation(name: &str) -> bool {
    let Some((dir, file)) = name.rsplit_once('/') else {
        return false;
    };
    if dir != "animations" && dir != "a" {
        return false;
    }
    let Some(stem) = file.strip_suffix(".json") else {
        return false;
    };
    !stem.is_empty() && stem != "." && stem != ".."
}

fn normalize_zip_path(name: &str) -> Option<String> {
    if name.contains('\0') {
        return None;
    }
    let mut name = name.replace('\\', "/");
    while let Some(rest) = name.strip_prefix("./") {
        name = rest.to_string();
    }
    let name = name.trim_start_matches('/');
    if name.is_empty()
        || name
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return None;
    }
    Some(name.to_string())
}

fn zip_text<R: std::io::Read + std::io::Seek>(
    archive: &mut zip::ZipArchive<R>,
    stored: &HashMap<String, String>,
    name: &str,
) -> Result<Option<String>, String> {
    use std::io::Read;
    let Some(key) = normalize_zip_path(name) else {
        return Ok(None);
    };
    let Some(raw) = stored.get(&key) else {
        return Ok(None);
    };
    let mut file = match archive.by_name(raw) {
        Ok(file) => file,
        Err(zip::result::ZipError::FileNotFound) => return Ok(None),
        Err(_) => return Err("not a Lottie".into()),
    };
    const LIMIT: u64 = 32 * 1024 * 1024;
    if file.size() > LIMIT {
        return Err("not a Lottie".into());
    }
    let mut buf = Vec::new();
    file.by_ref()
        .take(LIMIT + 1)
        .read_to_end(&mut buf)
        .map_err(|_| "not a Lottie".to_string())?;
    if buf.len() as u64 > LIMIT {
        return Err("not a Lottie".into());
    }
    String::from_utf8(buf)
        .map(Some)
        .map_err(|_| "not a Lottie".to_string())
}

fn lottie_ease(value: &Value, frame: f32, component: usize) -> Ease {
    let Some(key) = value["k"].as_array().and_then(|keys| {
        keys.iter()
            .find(|k| js_f32(&k["t"]).is_some_and(|t| (t - frame).abs() < 1e-4))
    }) else {
        return Ease::Linear;
    };
    if key["h"].as_i64() == Some(1) {
        return Ease::Hold;
    }
    let control = |side: &str, axis: &str, default: f32| {
        let v = &key[side][axis];
        js_f32(v)
            .or_else(|| {
                v.as_array()
                    .and_then(|a| a.get(component).or_else(|| a.first()))
                    .and_then(js_f32)
            })
            .unwrap_or(default)
    };
    let ease = Ease::CubicBezier {
        x1: control("o", "x", 0.333),
        y1: control("o", "y", 0.333),
        x2: control("i", "x", 0.667),
        y2: control("i", "y", 0.667),
    };
    if ease.valid() { ease } else { Ease::Linear }
}

fn apply_lottie_transform(
    motion: &mut Motion,
    id: u64,
    ks: &Value,
    fps: f32,
    ip: f32,
    rest: Pt,
    rest_opacity: f32,
) {
    if ks["p"]["s"].as_bool() == Some(true) {
        for (axis, prop, base) in [("x", Prop::X, rest.x), ("y", Prop::Y, rest.y)] {
            for (t, v) in parse_anim_scalar(&ks["p"][axis]) {
                motion.set_key(
                    id,
                    prop,
                    frame_to_t(t, fps, ip),
                    v - base,
                    lottie_ease(&ks["p"][axis], t, 0),
                );
            }
        }
    } else {
        for (t, p) in parse_anim_vec2(&ks["p"]) {
            motion.set_key(
                id,
                Prop::X,
                frame_to_t(t, fps, ip),
                p.x - rest.x,
                lottie_ease(&ks["p"], t, 0),
            );
            motion.set_key(
                id,
                Prop::Y,
                frame_to_t(t, fps, ip),
                p.y - rest.y,
                lottie_ease(&ks["p"], t, 1),
            );
        }
    }
    for (t, v) in parse_anim_scalar(&ks["r"]) {
        motion.set_key(
            id,
            Prop::Rotation,
            frame_to_t(t, fps, ip),
            v.to_radians(),
            lottie_ease(&ks["r"], t, 0),
        );
    }
    for (t, p) in parse_anim_vec2(&ks["s"]) {
        motion.set_key(
            id,
            Prop::Width,
            frame_to_t(t, fps, ip),
            p.x / 100.,
            lottie_ease(&ks["s"], t, 0),
        );
        motion.set_key(
            id,
            Prop::Height,
            frame_to_t(t, fps, ip),
            p.y / 100.,
            lottie_ease(&ks["s"], t, 1),
        );
    }
    for (t, v) in parse_anim_scalar(&ks["o"]) {
        if (v / 100. - rest_opacity).abs() > 0.0001 || parse_anim_scalar(&ks["o"]).len() > 1 {
            motion.set_key(
                id,
                Prop::Opacity,
                frame_to_t(t, fps, ip),
                (v / 100.).clamp(0., 1.),
                lottie_ease(&ks["o"], t, 0),
            );
        }
    }
}

fn frame_to_t(frame: f32, fps: f32, ip: f32) -> f32 {
    ((frame - ip) / fps.max(1.0)).max(0.0)
}

fn layer_geom(layer: &Value) -> Option<(Geom, Fill, Option<Stroke>)> {
    let shapes = layer["shapes"].as_array()?;
    let mut geom = None;
    let mut fill = Fill::Solid(Rgba::from_hex(0x4F8CFF));
    let mut stroke = None;
    fn walk(
        items: &[Value],
        geom: &mut Option<Geom>,
        fill: &mut Fill,
        stroke: &mut Option<Stroke>,
    ) {
        for it in items {
            match it["ty"].as_str().unwrap_or("") {
                "gr" => {
                    if let Some(inner) = it["it"].as_array() {
                        walk(inner, geom, fill, stroke);
                    }
                }
                "sh" => {
                    if geom.is_none() {
                        *geom = lottie_path_to_geom(&it["ks"]);
                    }
                }
                "el" => {
                    if geom.is_none() {
                        let p = js_vec2(&it["p"]).unwrap_or(Pt::ZERO);
                        let s = js_vec2(&it["s"]).unwrap_or(Pt::new(40.0, 40.0));
                        *geom = Some(Geom::Ellipse {
                            center: p,
                            radii: Pt::new(s.x.abs() * 0.5, s.y.abs() * 0.5),
                        });
                    }
                }
                "rc" => {
                    if geom.is_none() {
                        let p = js_vec2(&it["p"]).unwrap_or(Pt::ZERO);
                        let s = js_vec2(&it["s"]).unwrap_or(Pt::new(40.0, 40.0));
                        let r = js_f32(&it["r"]["k"])
                            .or_else(|| js_f32(&it["r"]))
                            .unwrap_or(0.0);
                        *geom = Some(Geom::Rect {
                            origin: Pt::new(p.x - s.x.abs() * 0.5, p.y - s.y.abs() * 0.5),
                            size: Pt::new(s.x.abs(), s.y.abs()),
                            radius: r,
                        });
                    }
                }
                "fl" => {
                    if let Some(c) = js_color(&it["c"]) {
                        let a = js_f32(&it["o"]["k"]).unwrap_or(100.0) / 100.0;
                        *fill = Fill::Solid(Rgba::new(c.r, c.g, c.b, (a * 255.0).round() as u8));
                    }
                }
                "st" => {
                    if let Some(c) = js_color(&it["c"]) {
                        let w = js_f32(&it["w"]["k"])
                            .or_else(|| js_f32(&it["w"]))
                            .unwrap_or(2.0);
                        let a = js_f32(&it["o"]["k"]).unwrap_or(100.0) / 100.0;
                        *stroke = Some(Stroke {
                            alignment: crate::document::StrokeAlignment::Center,
                            gradient: None,
                            color: Rgba::new(c.r, c.g, c.b, (a * 255.0).round() as u8),
                            width: w,
                            cap: Cap::Round,
                            join: Join::Round,
                            dash: None,
                            dash_offset: 0.0,
                        });
                    }
                }
                _ => {}
            }
        }
    }
    walk(shapes, &mut geom, &mut fill, &mut stroke);
    Some((geom?, fill, stroke))
}

fn lottie_path_to_geom(ks: &Value) -> Option<Geom> {
    let k = if ks["a"].as_i64() == Some(1) {
        ks["k"].as_array()?.first()?
    } else {
        &ks["k"]
    };
    let data = if k.get("s").is_some() { &k["s"] } else { k };
    let vs = data["v"].as_array()?;
    let ins = data["i"].as_array();
    let outs = data["o"].as_array();
    let closed = data["c"].as_bool().unwrap_or(true);
    let mut anchors = Vec::new();
    for (n, v) in vs.iter().enumerate() {
        let pt = js_pt(v)?;
        let h_in = ins
            .and_then(|a| a.get(n))
            .and_then(js_pt)
            .unwrap_or(Pt::ZERO);
        let h_out = outs
            .and_then(|a| a.get(n))
            .and_then(js_pt)
            .unwrap_or(Pt::ZERO);
        anchors.push(Anchor {
            pt,
            h_in,
            h_out,
            radius: 0.0,
        });
    }
    if anchors.len() < 2 {
        return None;
    }
    Some(Geom::Path { anchors, closed })
}

fn parse_anim_vec2(v: &Value) -> Vec<(f32, Pt)> {
    if v.is_null() {
        return vec![];
    }
    if v["a"].as_i64() == Some(1)
        || v["k"]
            .as_array()
            .is_some_and(|a| a.first().is_some_and(|x| x.get("t").is_some()))
    {
        let mut out = vec![];
        if let Some(arr) = v["k"].as_array() {
            for kf in arr {
                let t = js_f32(&kf["t"]).unwrap_or(0.0);
                if let Some(p) = js_vec_from(&kf["s"]).or_else(|| js_vec2(kf)) {
                    out.push((t, p));
                }
            }
        }
        return out;
    }
    if let Some(p) = js_vec2(&v["k"]).or_else(|| js_vec2(v)) {
        return vec![(0.0, p)];
    }
    vec![]
}

fn parse_anim_scalar(v: &Value) -> Vec<(f32, f32)> {
    if v.is_null() {
        return vec![];
    }
    if v["a"].as_i64() == Some(1)
        || v["k"]
            .as_array()
            .is_some_and(|a| a.first().is_some_and(|x| x.get("t").is_some()))
    {
        let mut out = vec![];
        if let Some(arr) = v["k"].as_array() {
            for kf in arr {
                let t = js_f32(&kf["t"]).unwrap_or(0.0);
                if let Some(s) = js_f32(&kf["s"])
                    .or_else(|| kf["s"].as_array().and_then(|a| a.first()).and_then(js_f32))
                {
                    out.push((t, s));
                }
            }
        }
        return out;
    }
    if let Some(s) =
        js_f32(&v["k"]).or_else(|| v["k"].as_array().and_then(|a| a.first()).and_then(js_f32))
    {
        return vec![(0.0, s)];
    }
    vec![]
}

fn js_f32(v: &Value) -> Option<f32> {
    v.as_f64()
        .map(|x| x as f32)
        .or_else(|| v.as_i64().map(|x| x as f32))
        .or_else(|| v.as_u64().map(|x| x as f32))
        .or_else(|| v.as_array().and_then(|a| a.first()).and_then(js_f32))
}

fn js_pt(v: &Value) -> Option<Pt> {
    let a = v.as_array()?;
    Some(Pt::new(js_f32(&a[0])?, js_f32(a.get(1)?)?))
}

fn js_vec2(v: &Value) -> Option<Pt> {
    if let Some(p) = js_pt(v) {
        return Some(p);
    }
    js_pt(&v["k"]).or_else(|| {
        v["k"].as_array().and_then(|a| {
            if a.first().is_some_and(|x| x.get("t").is_some()) {
                a.first().and_then(|kf| js_pt(&kf["s"]))
            } else {
                js_pt(&Value::Array(a.clone()))
            }
        })
    })
}

fn js_vec_from(v: &Value) -> Option<Pt> {
    js_pt(v)
}

fn js_color(v: &Value) -> Option<Rgba> {
    let a = if let Some(arr) = v["k"].as_array() {
        if arr.first().is_some_and(|x| x.get("t").is_some()) {
            arr.first()?.get("s")?.as_array()?
        } else {
            arr
        }
    } else {
        v.as_array()?
    };
    let r = js_f32(&a[0])?;
    let g = js_f32(&a[1])?;
    let b = js_f32(&a[2])?;
    let scale = if r > 1.0 || g > 1.0 || b > 1.0 {
        1.0
    } else {
        255.0
    };
    Some(Rgba::rgb(
        (r * scale).round().clamp(0.0, 255.0) as u8,
        (g * scale).round().clamp(0.0, 255.0) as u8,
        (b * scale).round().clamp(0.0, 255.0) as u8,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{Cmd, apply};

    #[test]
    fn ease_endpoints() {
        for e in [Ease::Linear, Ease::EaseIn, Ease::EaseOut, Ease::EaseInOut] {
            assert!((e.apply(0.0) - 0.0).abs() < 1e-6);
            assert!((e.apply(1.0) - 1.0).abs() < 1e-6);
        }
        assert!(Ease::EaseIn.apply(0.5) < 0.5);
        assert!(Ease::EaseOut.apply(0.5) > 0.5);
    }

    #[test]
    fn pose_eval_lerps() {
        let mut m = Motion::default();
        m.set_key(1, Prop::X, 0.0, 0.0, Ease::Linear);
        m.set_key(1, Prop::X, 2.0, 100.0, Ease::Linear);
        let p = m.pose(1, 1.0);
        assert!((p.dx - 50.0).abs() < 0.01);
        assert!((p.scale - 1.0).abs() < 1e-6);
    }

    #[test]
    fn first_key_inserts_rest_at_zero() {
        let mut m = Motion::default();
        m.set_key(7, Prop::Y, 1.0, 40.0, Ease::EaseInOut);
        let y0 = m.value(7, Prop::Y, 0.0).unwrap();
        let y1 = m.value(7, Prop::Y, 1.0).unwrap();
        assert!((y0 - 0.0).abs() < 1e-5);
        assert!((y1 - 40.0).abs() < 1e-5);
    }

    #[test]
    fn removing_a_key_selects_a_neighbor_then_another_channel() {
        let mut m = Motion::default();
        m.set_key(3, Prop::X, 0.0, 0.0, Ease::Linear);
        m.set_key(3, Prop::X, 1.0, 10.0, Ease::Linear);
        m.set_key(3, Prop::X, 2.0, 20.0, Ease::Linear);
        m.set_key(3, Prop::Y, 0.0, 0.0, Ease::Linear);
        m.remove_key(3, Prop::X, 2);
        assert_eq!(m.key_after_remove(3, Prop::X, 2), Some((3, Prop::X, 1)));
        m.remove_key(3, Prop::X, 0);
        m.remove_key(3, Prop::X, 0);
        assert_eq!(m.key_after_remove(3, Prop::X, 0), Some((3, Prop::Y, 0)));
        m.remove_key(3, Prop::Y, 0);
        assert_eq!(m.key_after_remove(3, Prop::Y, 0), None);
        assert!(!m.has_shape(3));
    }

    #[test]
    fn width_and_height_scale_on_their_own_axes() {
        let mut motion = Motion::default();
        motion.set_key(1, Prop::Width, 1.0, 2.0, Ease::Linear);
        motion.set_key(1, Prop::Height, 1.0, 0.5, Ease::Linear);
        let pose = motion.pose(1, 1.0);
        let center = Pt::new(0.0, 0.0);
        let right = pose.map(center, Pt::new(10.0, 0.0));
        let up = pose.map(center, Pt::new(0.0, 10.0));
        assert!((right.x - 20.0).abs() < 0.01);
        assert!(right.y.abs() < 0.01);
        assert!(up.x.abs() < 0.01);
        assert!((up.y - 5.0).abs() < 0.01);
        assert!((motion.pose(1, 0.0).width_scale - 1.0).abs() < 0.01);
        assert!((motion.pose(1, 0.0).height_scale - 1.0).abs() < 0.01);
    }

    #[test]
    fn fill_color_holds_the_design_then_moves() {
        let mut motion = Motion::default();
        let rest = Rgba::rgb(255, 0, 0);
        let next = Rgba::rgb(0, 0, 255);
        motion.set_color_key(1, 0.0, rest, Ease::Linear);
        motion.set_color_key(1, 1.0, next, Ease::Linear);
        assert_eq!(motion.pose(1, 0.0).fill_color, Some(rest));
        let mid = motion.pose(1, 0.5).fill_color.unwrap();
        assert!(mid.r > 100 && mid.b > 100);
        assert_eq!(motion.pose(1, 1.0).fill_color, Some(next));
    }

    #[test]
    fn stroke_width_is_an_offset_from_the_design() {
        let mut motion = Motion::default();
        motion.set_key(1, Prop::StrokeWidth, 1.0, 12.0, Ease::Linear);
        assert!(motion.pose(1, 0.0).stroke_width.unwrap().abs() < 0.01);
        assert!((motion.pose(1, 1.0).stroke_width.unwrap() - 12.0).abs() < 0.01);
    }

    #[test]
    fn dash_array_and_length_key_apart() {
        let mut motion = Motion::default();
        motion.set_key(1, Prop::Dash, 1.0, 8.0, Ease::Linear);
        motion.set_key(1, Prop::Gap, 1.0, 4.0, Ease::Linear);
        motion.set_key(1, Prop::DashLength, 1.0, 3.0, Ease::Linear);
        let start = motion.pose(1, 0.0);
        assert!(start.dash.unwrap().abs() < 0.01);
        assert!(start.gap.unwrap().abs() < 0.01);
        assert!(start.dash_length.unwrap().abs() < 0.01);
        let end = motion.pose(1, 1.0);
        assert!((end.dash.unwrap() - 8.0).abs() < 0.01);
        assert!((end.gap.unwrap() - 4.0).abs() < 0.01);
        assert!((end.dash_length.unwrap() - 3.0).abs() < 0.01);
    }

    #[test]
    fn gradient_angle_is_a_key_on_the_pose() {
        let mut motion = Motion::default();
        motion.set_key(7, Prop::GradientAngle, 1.0, 90.0, Ease::Linear);
        assert!(motion.pose(7, 0.0).gradient_angle.unwrap().abs() < 0.01);
        assert!((motion.pose(7, 1.0).gradient_angle.unwrap() - 90.0).abs() < 0.01);
    }

    #[test]
    fn pose_map_roundtrip() {
        let pose = Pose {
            dx: 12.0,
            dy: -8.0,
            rotation: 0.4,
            scale: 1.25,
            opacity: None,
            ..Pose::identity()
        };
        let c = Pt::new(100.0, 80.0);
        let p = Pt::new(130.0, 60.0);
        let q = pose.unmap(c, pose.map(c, p));
        assert!((q.x - p.x).abs() < 0.02);
        assert!((q.y - p.y).abs() < 0.02);
    }

    #[test]
    fn lottie_roundtrip_keeps_motion() {
        let mut doc = Document::new("clip", 400.0, 300.0, 72.0);
        let mut shape = Shape::new(
            Geom::Rect {
                origin: Pt::new(40.0, 40.0),
                size: Pt::new(80.0, 50.0),
                radius: 0.0,
            },
            Style::default(),
        );
        shape.name = "Moving rectangle".into();
        let id = shape.id;
        apply(&mut doc, &Cmd::AddShape { layer: 1, shape });
        doc.motion.set_key(id, Prop::X, 0.0, 0.0, Ease::Linear);
        doc.motion.set_key(id, Prop::X, 2.0, 60.0, Ease::Linear);
        doc.motion
            .set_key(id, Prop::Rotation, 0.0, 0.0, Ease::EaseInOut);
        doc.motion
            .set_key(id, Prop::Rotation, 2.0, 0.5, Ease::EaseInOut);
        let json = export_lottie(&doc).unwrap();
        assert!(json.contains("\"ty\": 4"));
        let imported = import_lottie(&json).unwrap();
        assert!(!imported.shapes.is_empty());
        assert!((imported.motion.duration - 2.0).abs() < 0.05);
        assert_eq!(imported.shapes.len(), 3);
        assert_eq!(
            imported
                .shapes
                .iter()
                .filter(|shape| shape.name.starts_with("Moving rectangle · "))
                .count(),
            2
        );
        let nid = imported
            .shapes
            .iter()
            .find(|shape| shape.name == "Moving rectangle · Fill")
            .unwrap()
            .id;
        let background = imported
            .shapes
            .iter()
            .find(|shape| !shape.name.starts_with("Moving rectangle · "))
            .unwrap();
        assert_eq!(background.style.fill, Fill::Solid(Rgba::WHITE));
        assert_eq!(imported.motion.pose(background.id, 2.).dx, 0.);
        let p = imported.motion.pose(nid, 2.0);
        assert!(p.dx.abs() > 40.0, "expected travel, got dx={}", p.dx);
        assert!(
            p.rotation.abs() > 0.3,
            "expected rotation, got {}",
            p.rotation
        );
    }

    #[test]
    fn export_sampling_stops_at_a_shortened_clip_and_keeps_independent_easing() {
        let mut motion = Motion::default();
        motion.set_key(1, Prop::X, 0.0, 0.0, Ease::EaseIn);
        motion.set_key(1, Prop::X, 2.0, 100.0, Ease::Linear);
        motion.set_key(1, Prop::Y, 0.0, 0.0, Ease::EaseOut);
        motion.set_key(1, Prop::Y, 2.0, 100.0, Ease::Linear);
        motion.duration = 1.0;
        let times = motion.sample_times(1);
        assert_eq!(times.first(), Some(&0.0));
        assert_eq!(times.last(), Some(&1.0));
        assert!(times.len() > 2);
        let position = lottie_vec2_anim(&times, 30.0, |t| {
            let pose = motion.pose(1, t);
            [pose.dx, pose.dy]
        });
        let last = position["k"].as_array().unwrap().last().unwrap();
        assert_eq!(last["s"], json!([25.0, 75.0, 0]));
    }

    #[test]
    fn reveal_exports_keep_compound_paths_gradients_opacity_and_separate_channels() {
        let mut doc = Document::new("Reveal export", 200.0, 200.0, 72.0);
        let mut shape = Shape::new(
            Geom::Poly {
                contours: vec![
                    vec![
                        Pt::new(10.0, 10.0),
                        Pt::new(90.0, 10.0),
                        Pt::new(90.0, 90.0),
                        Pt::new(10.0, 90.0),
                    ],
                    vec![
                        Pt::new(30.0, 30.0),
                        Pt::new(70.0, 30.0),
                        Pt::new(70.0, 70.0),
                        Pt::new(30.0, 70.0),
                    ],
                ],
                winding: false,
            },
            Style {
                fill: Fill::Linear {
                    from: [0.0, 0.0],
                    to: [1.0, 0.0],
                    c0: Rgba::rgb(255, 0, 0),
                    c1: Rgba::rgb(255, 255, 0),
                },
                stroke: Some(Stroke {
                    width: 4.0,
                    dash: Some((8.0, 4.0)),
                    ..Default::default()
                }),
            },
        );
        shape.opacity = 0.4;
        shape.name = "Compound reveal".into();
        let id = shape.id;
        let mut guide = shape.clone();
        guide.id += 1000;
        guide.guide = true;
        apply(&mut doc, &Cmd::AddShape { layer: 1, shape });
        apply(
            &mut doc,
            &Cmd::AddShape {
                layer: 1,
                shape: guide,
            },
        );
        for prop in [Prop::StrokeReveal, Prop::FillReveal] {
            doc.motion.set_key(id, prop, 0.0, 0.0, Ease::EaseInOut);
            doc.motion.set_key(id, prop, 2.0, 1.0, Ease::Linear);
        }
        let exported: Value = serde_json::from_str(&export_lottie(&doc).unwrap()).unwrap();
        let all_layers = exported["layers"].as_array().unwrap();
        assert_eq!(
            all_layers.len(),
            3,
            "preserve one vector background and two authored paint layers"
        );
        let layers: Vec<_> = all_layers
            .iter()
            .filter(|layer| {
                layer["nm"]
                    .as_str()
                    .is_some_and(|name| name.starts_with("Compound reveal · "))
            })
            .collect();
        assert_eq!(layers.len(), 2, "guides must not create paint layers");
        let stroke = &layers[0];
        let fill = &layers[1];
        assert!(
            stroke["masksProperties"].is_null(),
            "fill reveal must not clip the stroke"
        );
        for layer in &layers {
            let items = layer["shapes"][0]["it"].as_array().unwrap();
            assert_eq!(
                items.iter().filter(|item| item["ty"] == "sh").count(),
                2,
                "keep holes/compound contours"
            );
            assert!((layer["ks"]["o"]["k"].as_f64().unwrap() - 40.0).abs() < 1e-5);
        }
        let stroke_items = stroke["shapes"][0]["it"].as_array().unwrap();
        let trim = stroke_items.iter().find(|item| item["ty"] == "tm").unwrap();
        assert_eq!(trim["m"], 2, "contours draw sequentially");
        let middle = trim["e"]["k"]
            .as_array()
            .unwrap()
            .iter()
            .find(|key| key["t"] == 30.0)
            .unwrap();
        assert_eq!(middle["s"][0], 50.0);
        let outline = stroke_items.iter().find(|item| item["ty"] == "st").unwrap();
        assert_eq!(outline["d"][0]["v"]["k"], 8.0);
        assert_eq!(
            outline["o"]["k"], 100.0,
            "object opacity must not be applied twice"
        );
        let fill_items = fill["shapes"][0]["it"].as_array().unwrap();
        let gradient = fill_items.iter().find(|item| item["ty"] == "gf").unwrap();
        assert_eq!(gradient["g"]["p"], 2);
        assert_eq!(gradient["r"], 2);
        let mask_keys = fill["masksProperties"][0]["pt"]["k"].as_array().unwrap();
        let middle = mask_keys.iter().find(|key| key["t"] == 30.0).unwrap();
        assert_eq!(
            middle["s"][0]["v"][0][1], 0.0,
            "half fill starts at object centre"
        );
        let svg = crate::svg::export_animated(&doc).unwrap();
        assert!(svg.contains("<linearGradient"));
        assert!(svg.contains("attributeName=\"height\""));
        assert!(svg.contains("attributeName=\"stroke-dashoffset\""));
        assert!(
            svg.contains("stroke-dasharray=\"8 4\""),
            "keep the actual dashed stroke beneath reveal mask"
        );
        assert!(
            svg.contains("opacity: 0.40000"),
            "transform/reveal-only tracks keep rest opacity"
        );
        assert!(svg.contains("transform-origin: 50.0000px 50.0000px"));
        assert!(svg.contains("fill-rule=\"evenodd\""));
        assert_eq!(
            svg.matches("class=\"oma-a\"").count(),
            3,
            "one transform and separate fill/stroke opacity groups"
        );
    }

    #[test]
    fn unsupported_lottie_masks_fail_without_losing_animated_svg_layers() {
        let mut doc = Document::new("Masked motion", 80.0, 80.0, 72.0);
        let shape = Shape::new(
            Geom::Rect {
                origin: Pt::new(10.0, 10.0),
                size: Pt::new(30.0, 30.0),
                radius: 0.0,
            },
            Style::default(),
        );
        let id = shape.id;
        apply(&mut doc, &Cmd::AddShape { layer: 1, shape });
        doc.layers[1].mask = Some(
            crate::document::Pixels::from_rgba(80, 80, [255, 255, 255, 255].repeat(80 * 80))
                .unwrap(),
        );
        doc.motion
            .set_key(id, Prop::FillReveal, 0.0, 0.0, Ease::Linear);
        doc.motion
            .set_key(id, Prop::FillReveal, 2.0, 1.0, Ease::Linear);
        let error = export_lottie(&doc).unwrap_err();
        assert!(error.contains("animated SVG"));
        let svg = crate::svg::export_animated(&doc).unwrap();
        assert!(svg.contains("mask-type=\"luminance\""));
        assert!(svg.contains("data:image/png;base64,"));
        assert!(svg.contains("attributeName=\"height\""));
    }

    fn rotating_rect() -> Document {
        let mut doc = Document::new("spin", 160.0, 90.0, 72.0);
        let mut shape = Shape::new(
            Geom::Rect {
                origin: Pt::new(20.0, 16.0),
                size: Pt::new(48.0, 32.0),
                radius: 0.0,
            },
            Style {
                fill: Fill::Solid(Rgba::rgb(79, 140, 255)),
                stroke: None,
            },
        );
        shape.name = "Animated rectangle".into();
        let id = shape.id;
        apply(&mut doc, &Cmd::AddShape { layer: 1, shape });
        doc.motion
            .set_key(id, Prop::Rotation, 0.0, 0.0, Ease::Linear);
        doc.motion
            .set_key(id, Prop::Rotation, doc.motion.duration, 1.0, Ease::Linear);
        doc
    }

    fn vector_shape_count(doc: &Document) -> usize {
        doc.layers
            .iter()
            .filter_map(|layer| layer.kind.shapes())
            .map(|shapes| shapes.len())
            .sum()
    }

    fn vector_layer_count(doc: &Document) -> usize {
        doc.layers
            .iter()
            .filter(|layer| layer.kind.shapes().is_some_and(|shapes| !shapes.is_empty()))
            .count()
    }

    fn assert_spin(doc: &Document, imported: &LottieImport) {
        assert_eq!(imported.shapes.len(), vector_shape_count(doc));
        assert_eq!(imported.shapes.len(), vector_layer_count(doc));
        assert!((imported.motion.duration - doc.motion.duration).abs() < 1e-3);
        let id = imported
            .shapes
            .iter()
            .find(|shape| shape.name == "Animated rectangle · Fill")
            .unwrap()
            .id;
        let background = imported.shapes.iter().find(|shape| shape.id != id).unwrap();
        assert_eq!(background.style.fill, Fill::Solid(Rgba::WHITE));
        assert_eq!(
            imported
                .motion
                .pose(background.id, imported.motion.duration)
                .rotation,
            0.
        );
        let start = imported.motion.pose(id, 0.0).rotation;
        let end = imported.motion.pose(id, imported.motion.duration).rotation;
        assert!(start.abs() < 1e-3, "start rotation {start}");
        assert!(
            (end - 1.0).abs() < 1e-3,
            "rotation should change over the clip, end {end}"
        );
    }

    #[test]
    fn export_lottie_import_bytes_keeps_shapes_duration_and_rotation() {
        let doc = rotating_rect();
        let json = export_lottie(&doc).unwrap();
        let exported: Value = serde_json::from_str(&json).unwrap();
        let imported = import_lottie_bytes(json.as_bytes()).unwrap();
        assert_eq!(
            imported.shapes.len(),
            exported["layers"].as_array().unwrap().len()
        );
        assert_spin(&doc, &imported);
    }

    #[test]
    fn export_dotlottie_is_a_zip_and_imports() {
        use std::io::Read;
        let doc = rotating_rect();
        let bytes = export_dotlottie(&doc).unwrap();
        assert!(bytes.starts_with(b"PK"), "dotLottie is a zip");
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes.as_slice())).unwrap();
        let mut manifest = String::new();
        archive
            .by_name("manifest.json")
            .unwrap()
            .read_to_string(&mut manifest)
            .unwrap();
        assert_eq!(
            manifest,
            r#"{"version":"1.0","revision":1,"generator":"omadesign","animations":[{"id":"animation"}]}"#
        );
        let mut animation = String::new();
        archive
            .by_name("animations/animation.json")
            .unwrap()
            .read_to_string(&mut animation)
            .unwrap();
        assert_eq!(animation, export_lottie(&doc).unwrap());
        let imported = import_lottie_bytes(&bytes).unwrap();
        assert_spin(&doc, &imported);
    }

    fn expect_err(result: Result<LottieImport, String>) -> String {
        match result {
            Err(error) => error,
            Ok(_) => panic!("expected a Lottie error"),
        }
    }

    #[test]
    fn plain_object_is_not_a_lottie() {
        let err = expect_err(import_lottie(r#"{"hello":1}"#));
        assert!(err.contains("not a Lottie"), "{err}");
        let err = expect_err(import_lottie_bytes(br#"{"hello":1}"#));
        assert!(err.contains("not a Lottie"), "{err}");
        let err = expect_err(import_lottie_bytes(b"\n  {\"hello\":1}"));
        assert!(err.contains("not a Lottie"), "{err}");
        let err = expect_err(import_lottie_bytes(b"hello"));
        assert!(err.contains("not a Lottie"), "{err}");
    }

    #[test]
    fn image_only_lottie_reports_no_vector_layers() {
        let json = r#"{"v":"5.7.4","fr":30,"ip":0,"op":30,"w":100,"h":100,"layers":[{"ty":2,"nm":"photo"}]}"#;
        let err = expect_err(import_lottie(json));
        assert!(err.contains("no vector layers"), "{err}");
        assert!(!err.contains("not a Lottie"), "{err}");
    }

    #[test]
    fn third_party_rect_lottie_imports_from_json_and_dotlottie() {
        let json = r#"{"v":"5.5.7","fr":30,"ip":0,"op":60,"w":200,"h":200,"nm":"box","layers":[{"ddd":0,"ind":1,"ty":4,"nm":"Rectangle","sr":1,"ks":{"o":{"a":0,"k":100},"r":{"a":1,"k":[{"t":0,"s":[0]},{"t":60,"s":[90]}]},"p":{"a":0,"k":[100,100,0]},"a":{"a":0,"k":[0,0,0]},"s":{"a":0,"k":[100,100,100]}},"ao":0,"shapes":[{"ty":"gr","it":[{"ty":"rc","p":{"a":0,"k":[0,0]},"s":{"a":0,"k":[80,40]},"r":{"a":0,"k":0}},{"ty":"fl","c":{"a":0,"k":[0.31,0.55,1,1]},"o":{"a":0,"k":100}},{"ty":"tr","p":{"a":0,"k":[0,0]},"a":{"a":0,"k":[0,0]},"s":{"a":0,"k":[100,100]},"r":{"a":0,"k":0},"o":{"a":0,"k":100}}],"nm":"Rect"}],"ip":0,"op":60,"st":0,"bm":0}]}"#;
        let imported = import_lottie_bytes(json.as_bytes()).unwrap();
        assert_eq!(imported.shapes.len(), 1);
        assert!((imported.motion.duration - 2.0).abs() < 1e-3);
        match &imported.shapes[0].geom {
            Geom::Rect { size, .. } => {
                assert!((size.x - 80.0).abs() < 0.01);
                assert!((size.y - 40.0).abs() < 0.01);
            }
            other => panic!("expected a rect, got {other:?}"),
        }
        let id = imported.shapes[0].id;
        let start = imported.motion.pose(id, 0.0).rotation;
        let end = imported.motion.pose(id, 2.0).rotation;
        assert!(start.abs() < 1e-3, "{start}");
        assert!(
            (end - std::f32::consts::FRAC_PI_2).abs() < 1e-3,
            "rotation should change, end {end}"
        );

        let packaged = zip_files(&[
            (
                "manifest.json",
                r#"{"version":"1.0","animations":[{"id":"box","file":"animations/box.json"}]}"#,
            ),
            ("animations/aaa.json", r#"{"hello":1}"#),
            ("animations/box.json", json),
        ]);
        assert!(packaged.starts_with(b"PK"));
        let from_zip = import_lottie_bytes(&packaged).unwrap();
        assert_eq!(from_zip.shapes.len(), 1);
        assert!((from_zip.motion.duration - 2.0).abs() < 1e-3);

        let bare = zip_files(&[("animations/box.json", json)]);
        let from_dir = import_lottie_bytes(&bare).unwrap();
        assert_eq!(from_dir.shapes.len(), 1);
        assert!((from_dir.motion.duration - imported.motion.duration).abs() < 1e-3);
    }

    fn zip_files(files: &[(&str, &str)]) -> Vec<u8> {
        use std::io::Write;
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        for (name, body) in files {
            zip.start_file(*name, options).unwrap();
            zip.write_all(body.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }
}
