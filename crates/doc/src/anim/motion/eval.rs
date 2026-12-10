//! Evaluating keyframes and clips at a point in time.
//!
//! Nothing here mutates the stored document. Two levels of API, cheapest first:
//!
//! * [`evaluate_node`]: pure function of one node and a time, returns the animated property values
//!   as an [`EvaluatedNode`] (only the properties that are animated are `Some`).
//! * [`evaluate`]: one-shot convenience that returns an evaluated *copy* of the document.
//!
//! ## How a node's transform is animated
//!
//! `Node::transform` is decomposed around the node's centre `h = size / 2`:
//!
//! ```text
//! transform = T(position + h) * R(rotation) * S(scale) * T(-h)        (shear of the base is kept)
//! ```
//!
//! so `position` is the layout position of the unrotated, unscaled box (the X/Y fields), and
//! rotation and scale pivot about the centre without moving `position`.

use super::clip::ClipKind;
use super::track::TextUnit;
use super::value::{AnimProperty, AnimValue};
use crate::{Blur, Document, Effect, EffectKind, LetterSpacing, LineHeight, Node, NodeId, Shadow, TextAlignH, TextAutoResize, TextStyle};
use figcraft_color::{Color, Gradient, PaintKind};
use figcraft_geom::{Affine, Vec2};
use std::collections::BTreeMap;

/// Animated property values of one node at one time. A field is `Some` only when the node has a
/// keyframe track or a visible clip for it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EvaluatedNode {
    pub position: Option<Vec2>,
    pub scale: Option<Vec2>,
    /// Degrees, counter-clockwise positive.
    pub rotation: Option<f64>,
    pub width: Option<f64>,
    pub height: Option<f64>,
    pub opacity: Option<f64>,
    pub corner_radius: Option<f64>,
    /// Font size, letter spacing and line height of a text layer; the spacing and line height in
    /// the unit of their track.
    pub font_size: Option<f64>,
    pub letter_spacing: Option<f64>,
    pub line_height: Option<f64>,
    pub letter_spacing_unit: TextUnit,
    pub line_height_unit: TextUnit,
    pub fill_color: Option<Color>,
    /// Stop positions and colours of the first gradient fill, by stop index.
    pub gradient_stop_positions: BTreeMap<u8, f64>,
    pub gradient_stop_colors: BTreeMap<u8, Color>,
    /// Start, end and width handles of the first gradient fill, in the unit box.
    pub gradient_start: Option<Vec2>,
    pub gradient_end: Option<Vec2>,
    pub gradient_width: Option<Vec2>,
    pub stroke_color: Option<Color>,
    pub stroke_weight: Option<f64>,
    /// Offset (x), offset (y), blur and colour of the first drop shadow.
    pub shadow_x: Option<f64>,
    pub shadow_y: Option<f64>,
    pub shadow_blur: Option<f64>,
    pub shadow_color: Option<Color>,
    /// Radius of the first layer blur.
    pub blur_radius: Option<f64>,
    /// The time a text layer whose clips split it into units was evaluated at: the text layout
    /// animates each unit ([`super::Clip::units_at_ms`]).
    pub units_at_ms: Option<f64>,
}

impl EvaluatedNode {
    pub fn is_empty(&self) -> bool {
        *self == EvaluatedNode::default()
    }

    /// The evaluated value of `property`, if it is animated.
    pub fn get(&self, property: AnimProperty) -> Option<AnimValue> {
        Some(match property {
            AnimProperty::Position => AnimValue::Vec2(self.position?),
            AnimProperty::Scale => AnimValue::Vec2(self.scale?),
            AnimProperty::Rotation => AnimValue::Scalar(self.rotation?),
            AnimProperty::Width => AnimValue::Scalar(self.width?),
            AnimProperty::Height => AnimValue::Scalar(self.height?),
            AnimProperty::Opacity => AnimValue::Scalar(self.opacity?),
            AnimProperty::CornerRadius => AnimValue::Scalar(self.corner_radius?),
            AnimProperty::FontSize => AnimValue::Scalar(self.font_size?),
            AnimProperty::LetterSpacing => AnimValue::Scalar(self.letter_spacing?),
            AnimProperty::LineHeight => AnimValue::Scalar(self.line_height?),
            AnimProperty::FillColor => AnimValue::Color(self.fill_color?),
            AnimProperty::GradientStopPosition(i) => AnimValue::Scalar(*self.gradient_stop_positions.get(&i)?),
            AnimProperty::GradientStopColor(i) => AnimValue::Color(*self.gradient_stop_colors.get(&i)?),
            AnimProperty::GradientStart => AnimValue::Vec2(self.gradient_start?),
            AnimProperty::GradientEnd => AnimValue::Vec2(self.gradient_end?),
            AnimProperty::GradientWidth => AnimValue::Vec2(self.gradient_width?),
            AnimProperty::StrokeColor => AnimValue::Color(self.stroke_color?),
            AnimProperty::StrokeWeight => AnimValue::Scalar(self.stroke_weight?),
            AnimProperty::ShadowX => AnimValue::Scalar(self.shadow_x?),
            AnimProperty::ShadowY => AnimValue::Scalar(self.shadow_y?),
            AnimProperty::ShadowBlur => AnimValue::Scalar(self.shadow_blur?),
            AnimProperty::ShadowColor => AnimValue::Color(self.shadow_color?),
            AnimProperty::BlurRadius => AnimValue::Scalar(self.blur_radius?),
        })
    }

    /// Sets `property`; a value of the wrong shape is ignored.
    pub fn set(&mut self, property: AnimProperty, value: AnimValue) {
        match (property, value) {
            (AnimProperty::Position, AnimValue::Vec2(v)) => self.position = Some(v),
            (AnimProperty::Scale, AnimValue::Vec2(v)) => self.scale = Some(v),
            (AnimProperty::Rotation, AnimValue::Scalar(v)) => self.rotation = Some(v),
            (AnimProperty::Width, AnimValue::Scalar(v)) => self.width = Some(v),
            (AnimProperty::Height, AnimValue::Scalar(v)) => self.height = Some(v),
            (AnimProperty::Opacity, AnimValue::Scalar(v)) => self.opacity = Some(v),
            (AnimProperty::CornerRadius, AnimValue::Scalar(v)) => self.corner_radius = Some(v),
            (AnimProperty::FontSize, AnimValue::Scalar(v)) => self.font_size = Some(v),
            (AnimProperty::LetterSpacing, AnimValue::Scalar(v)) => self.letter_spacing = Some(v),
            (AnimProperty::LineHeight, AnimValue::Scalar(v)) => self.line_height = Some(v),
            (AnimProperty::FillColor, AnimValue::Color(v)) => self.fill_color = Some(v),
            (AnimProperty::GradientStopPosition(i), AnimValue::Scalar(v)) => {
                self.gradient_stop_positions.insert(i, v);
            }
            (AnimProperty::GradientStopColor(i), AnimValue::Color(v)) => {
                self.gradient_stop_colors.insert(i, v);
            }
            (AnimProperty::GradientStart, AnimValue::Vec2(v)) => self.gradient_start = Some(v),
            (AnimProperty::GradientEnd, AnimValue::Vec2(v)) => self.gradient_end = Some(v),
            (AnimProperty::GradientWidth, AnimValue::Vec2(v)) => self.gradient_width = Some(v),
            (AnimProperty::StrokeColor, AnimValue::Color(v)) => self.stroke_color = Some(v),
            (AnimProperty::StrokeWeight, AnimValue::Scalar(v)) => self.stroke_weight = Some(v),
            (AnimProperty::ShadowX, AnimValue::Scalar(v)) => self.shadow_x = Some(v),
            (AnimProperty::ShadowY, AnimValue::Scalar(v)) => self.shadow_y = Some(v),
            (AnimProperty::ShadowBlur, AnimValue::Scalar(v)) => self.shadow_blur = Some(v),
            (AnimProperty::ShadowColor, AnimValue::Color(v)) => self.shadow_color = Some(v),
            (AnimProperty::BlurRadius, AnimValue::Scalar(v)) => self.blur_radius = Some(v),
            _ => {}
        }
    }

    /// Writes the animated stops and handles onto the first gradient fill `g`. A stop the gradient
    /// no longer has is skipped; positions stay within the gradient, colours within 0..=1.
    fn apply_gradient(&self, g: &mut Gradient) {
        for (i, v) in self.gradient_stop_positions.iter().filter(|(_, v)| v.is_finite()) {
            if let Some(s) = g.stops.get_mut(*i as usize) {
                s.position = v.clamp(0.0, 1.0) as f32;
            }
        }
        for (i, c) in &self.gradient_stop_colors {
            if let Some(s) = g.stops.get_mut(*i as usize) {
                s.color = c.sanitized();
            }
        }
        let finite = |v: Option<Vec2>| v.filter(|v| v.x.is_finite() && v.y.is_finite()).map(|v| (v.x, v.y));
        if let Some(v) = finite(self.gradient_start) {
            g.from = v;
        }
        if let Some(v) = finite(self.gradient_end) {
            g.to = v;
        }
        if let Some(v) = finite(self.gradient_width) {
            g.width = v;
        }
    }

    /// Writes the animated values onto `out`, computing transform parts relative to `base`. An
    /// auto-size text keeps its box: [`Self::apply_to_measured`] sizes it to its animated text.
    pub fn apply_to(&self, base: &Node, out: &mut Node) {
        self.apply_to_measured(base, out, &NoMeasure);
    }

    /// [`Self::apply_to`], with `measure` giving an animated text layer the box its resize mode
    /// calls for and the height of its Auto lines.
    pub fn apply_to_measured(&self, base: &Node, out: &mut Node, measure: &dyn TextMeasure) {
        if let Some(t) = self.units_at_ms {
            for c in out.motion.clips.iter_mut().filter(|c| c.visible && c.is_split()) {
                c.units_at_ms = Some(t);
            }
        }
        if let Some(o) = self.opacity {
            out.opacity = if o.is_finite() { o.clamp(0.0, 1.0) as f32 } else { base.opacity };
        }
        if let Some(r) = self.corner_radius.filter(|r| r.is_finite()) {
            out.corners.radii = [r.max(0.0); 4];
        }
        if let (Some(c), Some(i)) = (self.fill_color, first_solid(&base.fills))
            && let Some(p) = out.fills.get_mut(i)
        {
            p.kind = PaintKind::Solid { color: c };
        }
        if let Some(i) = first_gradient(&base.fills)
            && let Some(PaintKind::Gradient(g)) = out.fills.get_mut(i).map(|p| &mut p.kind)
        {
            self.apply_gradient(g);
        }
        if let (Some(c), Some(i)) = (self.stroke_color, first_solid(&base.strokes))
            && let Some(p) = out.strokes.get_mut(i)
        {
            p.kind = PaintKind::Solid { color: c };
        }
        if let Some(w) = self.stroke_weight.filter(|w| w.is_finite()) {
            out.stroke.weight = w.max(0.0);
        }
        if let Some(i) = first_drop_shadow(&base.effects)
            && let Some(Effect { kind: EffectKind::DropShadow(s), .. }) = out.effects.get_mut(i)
        {
            if let Some(v) = self.shadow_x.filter(|v| v.is_finite()) {
                s.offset.0 = v;
            }
            if let Some(v) = self.shadow_y.filter(|v| v.is_finite()) {
                s.offset.1 = v;
            }
            if let Some(v) = self.shadow_blur.filter(|v| v.is_finite()) {
                s.radius = v.max(0.0);
            }
            if let Some(c) = self.shadow_color {
                s.color = c;
            }
        }
        if let (Some(r), Some(i)) = (self.blur_radius.filter(|r| r.is_finite()), first_layer_blur(&base.effects))
            && let Some(Effect { kind: EffectKind::LayerBlur(b), .. }) = out.effects.get_mut(i)
        {
            b.radius = r.max(0.0);
        }
        // A text laid out again at its animated style: its auto-size box follows, resized as an
        // edit resizes it, and the transform tracks then apply to that box.
        let resized;
        let base = match self.text_box(base, out, measure) {
            Some(b) => {
                resized = b;
                &resized
            }
            None => base,
        };
        let size = Vec2::new(
            self.width.filter(|v| v.is_finite()).map_or(base.width, |v| v.max(0.0)),
            self.height.filter(|v| v.is_finite()).map_or(base.height, |v| v.max(0.0)),
        );
        let transform_touched =
            self.position.is_some() || self.scale.is_some() || self.rotation.is_some() || self.width.is_some() || self.height.is_some();
        if !transform_touched {
            (out.width, out.height, out.transform) = (base.width, base.height, base.transform);
            return;
        }
        out.width = size.x;
        out.height = size.y;
        let pos = self.position.filter(|p| p.x.is_finite() && p.y.is_finite()).unwrap_or_else(|| base_position(base));
        let dtheta = self.rotation.filter(|r| r.is_finite()).map_or(0.0, |r| -(r - base_rotation_deg(base)).to_radians());
        let k = self.scale.filter(|s| s.x.is_finite() && s.y.is_finite()).unwrap_or(Vec2::new(1.0, 1.0));
        let c = base.transform.as_coeffs();
        let linear = Affine::new([c[0], c[1], c[2], c[3], 0.0, 0.0]);
        let l = Affine::rotate(dtheta) * linear * Affine::scale_non_uniform(k.x, k.y);
        let lc = l.as_coeffs();
        let h = Vec2::new(size.x * 0.5, size.y * 0.5);
        out.transform =
            Affine::new([lc[0], lc[1], lc[2], lc[3], pos.x + h.x - (lc[0] * h.x + lc[2] * h.y), pos.y + h.y - (lc[1] * h.x + lc[3] * h.y)]);
    }
}

impl EvaluatedNode {
    fn touches_text(&self) -> bool {
        self.font_size.is_some() || self.letter_spacing.is_some() || self.line_height.is_some()
    }

    /// Writes the text properties onto `out` and, where `measure` gives one, returns `base` with
    /// the box the animated text calls for (a width or height track still wins). The box is
    /// resized as an edit resizes it: in the layer's own frame, an auto-width text growing from
    /// the side its alignment keeps.
    fn text_box(&self, base: &Node, out: &mut Node, measure: &dyn TextMeasure) -> Option<Node> {
        if !self.apply_text(base, out, measure) {
            return None;
        }
        // An auto-height text wraps at its animated width.
        out.width = self.width.filter(|v| v.is_finite()).map_or(base.width, |v| v.max(0.0));
        let (w, h) = measure.size(out).filter(|(w, h)| w.is_finite() && h.is_finite())?;
        let mut b = base.clone();
        if self.width.is_none() {
            let dw = w.max(0.0) - base.width;
            b.transform = base.transform * Affine::translate((-dw * share_of_growth_to_the_left(out), 0.0));
            b.width = w.max(0.0);
        }
        if self.height.is_none() {
            b.height = h.max(0.0);
        }
        Some(b)
    }

    /// Writes the text properties onto `out`'s chars, relative to `base`'s layer style, so text of
    /// mixed sizes, line heights or spacing keeps its proportions. Line height and letter spacing
    /// are written in their track's unit, whatever unit the chars had, so a key lays out the same
    /// however the layer's own unit changes. Whether `out` is a text whose style changed.
    fn apply_text(&self, base: &Node, out: &mut Node, measure: &dyn TextMeasure) -> bool {
        if !self.touches_text() {
            return false;
        }
        let (Some(b), Some(t)) = (base.kind.text(), out.kind.text_mut()) else { return false };
        let b = &b.style;
        let styles = std::iter::once(&mut t.style).chain(t.runs.iter_mut().map(|r| &mut r.style));
        let (size, spacing, height) =
            (self.font_size.filter(|v| v.is_finite()), self.letter_spacing.filter(|v| v.is_finite()), self.line_height.filter(|v| v.is_finite()));
        let (lh_unit, ls_unit) = (self.line_height_unit, self.letter_spacing_unit);
        // The layer's own values, in the tracks' units: each char keeps its offset from them.
        let line_from = height.and_then(|_| in_unit(line_height_px(b, measure)?, b.font_size, lh_unit));
        let spacing_from = spacing.and_then(|_| in_unit(b.letter_spacing.resolve(b.font_size), b.font_size, ls_unit));
        for s in styles {
            let own_line = height.and_then(|_| in_unit(line_height_px(s, measure)?, s.font_size, lh_unit));
            let own_spacing = spacing.and_then(|_| in_unit(s.letter_spacing.resolve(s.font_size), s.font_size, ls_unit));
            if let Some(v) = size {
                let v = if b.font_size > 0.0 { s.font_size * v / b.font_size } else { v };
                s.font_size = v.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE);
            }
            if let Some(v) = height {
                let value = match (line_from, own_line) {
                    // The offset first: the layer's own style lands exactly on the key.
                    (Some(from), Some(own)) => Some(v + (own - from)),
                    // Both Auto, with no font to measure them by: the key gives the value.
                    _ if b.line_height == LineHeight::Auto && s.line_height == LineHeight::Auto => Some(v),
                    _ => None,
                };
                if let Some(x) = value.map(|x| x.max(0.0)) {
                    s.line_height = match lh_unit {
                        TextUnit::Pixels => LineHeight::Pixels(x),
                        TextUnit::Percent => LineHeight::Percent(x),
                    };
                }
            }
            if let (Some(v), Some(from), Some(own)) = (spacing, spacing_from, own_spacing) {
                let x = v + (own - from);
                s.letter_spacing = match ls_unit {
                    TextUnit::Pixels => LetterSpacing::Pixels(x),
                    TextUnit::Percent => LetterSpacing::Percent(x),
                };
            }
        }
        true
    }
}

/// The line height of `style` in px: an Auto one as `measure` lays it out, `None` when it can't.
fn line_height_px(style: &TextStyle, measure: &dyn TextMeasure) -> Option<f64> {
    match style.line_height {
        LineHeight::Auto => measure.auto_line_height(style).filter(|v| v.is_finite()),
        lh => Some(lh.resolve(style.font_size, 1.0)),
    }
}

/// `px` in `unit` for a font of `font_size` (`None`: a percentage of no font size).
fn in_unit(px: f64, font_size: f64, unit: TextUnit) -> Option<f64> {
    match unit {
        TextUnit::Pixels => Some(px),
        TextUnit::Percent => (font_size > 0.0).then(|| px / font_size * 100.0),
    }
}

/// The font sizes an animated text keeps to, the range the font size commands allow.
const MIN_FONT_SIZE: f64 = 1.0;
const MAX_FONT_SIZE: f64 = 5000.0;

/// What the text layout knows and the document does not, for laying an animated text out again.
/// The engine's implementation lays the text out; [`NoMeasure`] knows nothing.
pub trait TextMeasure {
    /// The box a text layer whose style changed calls for by its resize mode (`None`: keep the box,
    /// as a fixed-size text does).
    fn size(&self, node: &Node) -> Option<(f64, f64)>;
    /// The height in px of one line of `style` with an Auto line height, which its font sets.
    fn auto_line_height(&self, style: &TextStyle) -> Option<f64>;
}

/// Measures nothing: boxes keep their size, and Auto line heights have no number.
pub struct NoMeasure;

impl TextMeasure for NoMeasure {
    fn size(&self, _: &Node) -> Option<(f64, f64)> {
        None
    }
    fn auto_line_height(&self, _: &TextStyle) -> Option<f64> {
        None
    }
}

/// The unit `property`'s values take on `node`: its track's, or, for a track still to be made, the
/// unit the layer's style sets it in (an Auto line height: %). Percent for the other properties.
pub fn text_unit(node: &Node, property: AnimProperty) -> TextUnit {
    if let Some(t) = node.motion.track(property) {
        return t.unit;
    }
    match (property, node.kind.text().map(|t| &t.style)) {
        (AnimProperty::LineHeight, Some(s)) if matches!(s.line_height, LineHeight::Pixels(_)) => TextUnit::Pixels,
        (AnimProperty::LetterSpacing, Some(s)) if matches!(s.letter_spacing, LetterSpacing::Pixels(_)) => TextUnit::Pixels,
        _ => TextUnit::Percent,
    }
}

/// The layer's own line height or letter spacing in the unit its keys take ([`text_unit`]): the
/// style's number when the units agree, else the same length converted (a px track over a 135%
/// style shows its px). An Auto line height takes `measure`; `None` when it has no number.
pub fn text_base_value(node: &Node, property: AnimProperty, measure: &dyn TextMeasure) -> Option<f64> {
    let style = &node.kind.text()?.style;
    let unit = text_unit(node, property);
    let fs = style.font_size;
    match (property, style.line_height, style.letter_spacing) {
        (AnimProperty::LineHeight, LineHeight::Pixels(v), _) if unit == TextUnit::Pixels => Some(v),
        (AnimProperty::LineHeight, LineHeight::Percent(v), _) if unit == TextUnit::Percent => Some(v),
        (AnimProperty::LineHeight, ..) => in_unit(line_height_px(style, measure)?, fs, unit),
        (AnimProperty::LetterSpacing, _, LetterSpacing::Pixels(v)) if unit == TextUnit::Pixels => Some(v),
        (AnimProperty::LetterSpacing, _, LetterSpacing::Percent(v)) if unit == TextUnit::Percent => Some(v),
        (AnimProperty::LetterSpacing, _, ls) => in_unit(ls.resolve(fs), fs, unit),
        _ => None,
    }
    .filter(|v| v.is_finite())
}

/// How much of a width change auto-width text takes on its left: all of it when right aligned
/// (it keeps its right edge), half when centred, none otherwise; the same as an edit to it.
fn share_of_growth_to_the_left(n: &Node) -> f64 {
    match n.kind.text() {
        Some(t) if t.auto_resize == TextAutoResize::WidthAndHeight => match t.align_h {
            TextAlignH::Right => 1.0,
            TextAlignH::Center => 0.5,
            _ => 0.0,
        },
        _ => 0.0,
    }
}

/// Why `node` cannot animate `property`, `None` when it can: the text properties take a text layer.
pub fn refusal(node: &Node, property: AnimProperty) -> Option<&'static str> {
    (property.is_text() && node.kind.text().is_none()).then_some("only a text layer has a font size, letter spacing and line height")
}

fn first_solid(paints: &[figcraft_color::Paint]) -> Option<usize> {
    paints.iter().position(|p| matches!(p.kind, PaintKind::Solid { .. }))
}

/// Index of the first gradient paint, the one the gradient properties animate.
pub fn first_gradient(paints: &[figcraft_color::Paint]) -> Option<usize> {
    paints.iter().position(|p| matches!(p.kind, PaintKind::Gradient(_)))
}

/// Index of the first drop shadow, the one the shadow properties animate.
pub fn first_drop_shadow(effects: &[Effect]) -> Option<usize> {
    effects.iter().position(|e| matches!(e.kind, EffectKind::DropShadow(_)))
}

/// Index of the first layer blur, the one [`AnimProperty::BlurRadius`] animates.
pub fn first_layer_blur(effects: &[Effect]) -> Option<usize> {
    effects.iter().position(|e| matches!(e.kind, EffectKind::LayerBlur(_)))
}

/// The node's static layout position.
pub fn base_position(node: &Node) -> Vec2 {
    let c = node.transform.as_coeffs();
    let (hx, hy) = (node.width * 0.5, node.height * 0.5);
    Vec2::new(c[4] - hx + (c[0] * hx + c[2] * hy), c[5] - hy + (c[1] * hx + c[3] * hy))
}

/// The node's static rotation in degrees, counter-clockwise positive.
pub fn base_rotation_deg(node: &Node) -> f64 {
    let c = node.transform.as_coeffs();
    -c[1].atan2(c[0]).to_degrees()
}

/// The static (un-animated) value of `property` on `node`.
pub fn base_value(node: &Node, property: AnimProperty) -> Option<AnimValue> {
    Some(match property {
        AnimProperty::Position => AnimValue::Vec2(base_position(node)),
        AnimProperty::Scale => AnimValue::Vec2(Vec2::new(1.0, 1.0)),
        AnimProperty::Rotation => AnimValue::Scalar(base_rotation_deg(node)),
        AnimProperty::Width => AnimValue::Scalar(node.width),
        AnimProperty::Height => AnimValue::Scalar(node.height),
        AnimProperty::Opacity => AnimValue::Scalar(node.opacity as f64),
        AnimProperty::CornerRadius => AnimValue::Scalar(node.corners.radii[0]),
        AnimProperty::FontSize => AnimValue::Scalar(node.kind.text()?.style.font_size),
        // In the unit its keys take ([`text_unit`]). An Auto line height comes from the font,
        // which only the text layout knows: the keyframe command resolves it.
        AnimProperty::LineHeight | AnimProperty::LetterSpacing => AnimValue::Scalar(text_base_value(node, property, &NoMeasure)?),
        AnimProperty::FillColor => match node.fills.get(first_solid(&node.fills)?)?.kind {
            PaintKind::Solid { color } => AnimValue::Color(color),
            _ => return None,
        },
        AnimProperty::GradientStopPosition(_)
        | AnimProperty::GradientStopColor(_)
        | AnimProperty::GradientStart
        | AnimProperty::GradientEnd
        | AnimProperty::GradientWidth => {
            let PaintKind::Gradient(g) = &node.fills.get(first_gradient(&node.fills)?)?.kind else {
                return None;
            };
            let v = |(x, y): (f64, f64)| AnimValue::Vec2(Vec2::new(x, y));
            match property {
                AnimProperty::GradientStopPosition(i) => AnimValue::Scalar(g.stops.get(i as usize)?.position as f64),
                AnimProperty::GradientStopColor(i) => AnimValue::Color(g.stops.get(i as usize)?.color),
                AnimProperty::GradientStart => v(g.from),
                AnimProperty::GradientEnd => v(g.to),
                _ => v(g.width),
            }
        }
        AnimProperty::StrokeColor => match node.strokes.get(first_solid(&node.strokes)?)?.kind {
            PaintKind::Solid { color } => AnimValue::Color(color),
            _ => return None,
        },
        AnimProperty::StrokeWeight => AnimValue::Scalar(node.stroke.weight),
        AnimProperty::ShadowX | AnimProperty::ShadowY | AnimProperty::ShadowBlur | AnimProperty::ShadowColor => {
            let Effect { kind: EffectKind::DropShadow(Shadow { color, offset, radius, .. }), .. } =
                node.effects.get(first_drop_shadow(&node.effects)?)?
            else {
                return None;
            };
            match property {
                AnimProperty::ShadowX => AnimValue::Scalar(offset.0),
                AnimProperty::ShadowY => AnimValue::Scalar(offset.1),
                AnimProperty::ShadowBlur => AnimValue::Scalar(*radius),
                _ => AnimValue::Color(*color),
            }
        }
        AnimProperty::BlurRadius => {
            let Effect { kind: EffectKind::LayerBlur(Blur { radius, .. }), .. } = node.effects.get(first_layer_blur(&node.effects)?)? else {
                return None;
            };
            AnimValue::Scalar(*radius)
        }
    })
}

/// Evaluates a node's keyframes and clips at `t_ms`.
pub fn evaluate_node(node: &Node, t_ms: f64) -> EvaluatedNode {
    let mut ev = EvaluatedNode::default();
    let m = &node.motion;
    if m.is_empty() {
        return ev;
    }
    let t = if t_ms.is_finite() { t_ms.max(0.0) } else { 0.0 };
    for tr in m.tracks.iter().filter(|tr| tr.visible) {
        if let Some(v) = tr.value_at(t) {
            ev.set(tr.property, v);
        }
        match tr.property {
            AnimProperty::LineHeight => ev.line_height_unit = tr.unit,
            AnimProperty::LetterSpacing => ev.letter_spacing_unit = tr.unit,
            _ => {}
        }
    }
    let text = node.kind.text().is_some();
    for c in m.clips.iter().filter(|c| c.visible) {
        // The text layout moves its units one by one; on any other layer it moves the whole.
        if text && c.is_split() {
            ev.units_at_ms = Some(t);
            continue;
        }
        let v = c.value_at(t);
        match c.kind {
            ClipKind::Position => {
                let cur = ev.position.unwrap_or_else(|| base_position(node));
                ev.position = Some(Vec2::new(cur.x + v.x, cur.y + v.y));
            }
            ClipKind::Rotation => ev.rotation = Some(ev.rotation.unwrap_or_else(|| base_rotation_deg(node)) + v.x),
            ClipKind::Scale => {
                let cur = ev.scale.unwrap_or(Vec2::new(1.0, 1.0));
                ev.scale = Some(Vec2::new(cur.x * v.x, cur.y * v.y));
            }
            ClipKind::Size => {
                ev.width = Some(ev.width.unwrap_or(node.width) * v.x);
                ev.height = Some(ev.height.unwrap_or(node.height) * v.y);
            }
            ClipKind::Opacity => ev.opacity = Some((ev.opacity.unwrap_or(node.opacity as f64) * v.x).clamp(0.0, 1.0)),
        }
    }
    ev
}

/// Value of `property` at `t_ms` including clips.
pub fn value_at(node: &Node, property: AnimProperty, t_ms: f64) -> Option<AnimValue> {
    evaluate_node(node, t_ms).get(property).or_else(|| base_value(node, property))
}

/// Value of `property` at `t_ms` from its keyframe track alone (clips ignored).
pub fn keyframed_value_at(node: &Node, property: AnimProperty, t_ms: f64) -> Option<AnimValue> {
    let t = if t_ms.is_finite() { t_ms.max(0.0) } else { 0.0 };
    node.motion.track(property).and_then(|tr| tr.value_at(t)).or_else(|| base_value(node, property))
}

/// Ids of the nodes below `page` (and the page itself) that have keyframes or clips, in paint order.
pub fn animated_nodes(doc: &Document, page: NodeId) -> Vec<NodeId> {
    doc.subtree(page).into_iter().filter(|id| doc.node(*id).is_some_and(|n| !n.motion.is_empty())).collect()
}

/// Evaluated nodes of one page at one time, sorted by id.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MotionFrame {
    pub t_ms: f64,
    pub nodes: Vec<(NodeId, EvaluatedNode)>,
}

impl MotionFrame {
    pub fn get(&self, id: NodeId) -> Option<&EvaluatedNode> {
        self.nodes.binary_search_by_key(&id, |(i, _)| *i).ok().map(|i| &self.nodes[i].1)
    }

    /// Writes the frame onto `out`, a copy of `base`.
    pub fn apply(&self, base: &Document, out: &mut Document) {
        self.apply_measured(base, out, &NoMeasure);
    }

    /// [`Self::apply`], laying animated text out again with `measure`.
    pub fn apply_measured(&self, base: &Document, out: &mut Document, measure: &dyn TextMeasure) {
        for (id, ev) in &self.nodes {
            let b = base.node(*id).cloned();
            if let (Some(b), Some(o)) = (b, out.node_mut(*id)) {
                ev.apply_to_measured(&b, o, measure);
            }
        }
    }
}

/// Evaluates every animated node of `page` at `t_ms` without touching `doc`.
pub fn evaluate_frame(doc: &Document, page: NodeId, t_ms: f64) -> MotionFrame {
    let mut nodes: Vec<(NodeId, EvaluatedNode)> = animated_nodes(doc, page)
        .into_iter()
        .filter_map(|id| doc.node(id).map(|n| (id, evaluate_node(n, t_ms))))
        .filter(|(_, e)| !e.is_empty())
        .collect();
    nodes.sort_by_key(|(id, _)| *id);
    MotionFrame { t_ms, nodes }
}

/// A copy of `doc` with the animation of `page` evaluated at `t_ms` baked into the node properties.
pub fn evaluate(doc: &Document, page: NodeId, t_ms: f64) -> Document {
    evaluate_measured(doc, page, t_ms, &NoMeasure)
}

/// [`evaluate`], with `measure` laying each animated text out again: its auto-size box follows its
/// animated font size, line height and letter spacing.
pub fn evaluate_measured(doc: &Document, page: NodeId, t_ms: f64, measure: &dyn TextMeasure) -> Document {
    let mut out = doc.clone();
    evaluate_frame(doc, page, t_ms).apply_measured(doc, &mut out, measure);
    out
}

#[cfg(test)]
mod tests {
    use super::super::clip::{Clip, ClipKind, ClipMode, ClipRepeat};
    use super::super::track::Keyframe;
    use super::super::value::AnimProperty;
    use super::{AnimValue, Color, Document, Effect, NodeId, Vec2, base_position, base_value, evaluate, evaluate_node};
    use crate::NodeKind;

    fn doc_with_rect() -> (Document, NodeId, NodeId) {
        let mut d = Document::new("t");
        let page = d.first_page().unwrap();
        let id = d.create(page, NodeKind::Rectangle, "Card", 100.0, 50.0, 80.0, 40.0).unwrap();
        (d, page, id)
    }

    #[test]
    fn keyframes_move_the_layout_position() {
        let (mut d, page, id) = doc_with_rect();
        let n = d.node_mut(id).unwrap();
        let tr = n.motion.ensure_track(AnimProperty::Position);
        tr.set_key(0, AnimValue::Vec2(Vec2::new(100.0, 50.0)), None);
        tr.set_key(1000, AnimValue::Vec2(Vec2::new(300.0, 50.0)), None);
        let n = d.node(id).unwrap();
        let ev = evaluate_node(n, 500.0);
        assert_eq!(ev.position, Some(Vec2::new(200.0, 50.0)));
        let out = evaluate(&d, page, 500.0);
        let moved = out.node(id).unwrap();
        assert!((base_position(moved).x - 200.0).abs() < 1e-6);
        assert!((moved.width - 80.0).abs() < 1e-6);
    }

    #[test]
    fn a_clip_by_word_leaves_the_text_layer_to_its_layout() {
        use crate::anim::motion::TextSplit;
        let mut d = Document::new("t");
        let page = d.first_page().unwrap();
        let text = d.create(page, NodeKind::Text(crate::TextData::new("one two").into()), "T", 0.0, 0.0, 80.0, 20.0).unwrap();
        let slide = Clip::new(ClipKind::Position, ClipMode::In).dur(1000).split_by(TextSplit::Word);
        d.node_mut(text).unwrap().motion.clips.push(slide.clone());
        // On a text layer the layer stays put: the layout moves its words at the evaluated time.
        let out = evaluate(&d, page, 250.0);
        let n = out.node(text).unwrap();
        assert_eq!(base_position(n), base_position(d.node(text).unwrap()));
        assert_eq!(n.motion.clips[0].units_at_ms, Some(250.0));
        assert_eq!(d.node(text).unwrap().motion.clips[0].units_at_ms, None, "the document itself is at rest");
        // Anywhere else the clip moves the whole layer.
        let (mut d, page, rect) = doc_with_rect();
        d.node_mut(rect).unwrap().motion.clips.push(slide);
        assert!(evaluate_node(d.node(rect).unwrap(), 250.0).position.is_some());
        assert_eq!(evaluate(&d, page, 250.0).node(rect).unwrap().motion.clips[0].units_at_ms, None);
    }

    #[test]
    fn a_clip_fades_in() {
        let (mut d, page, id) = doc_with_rect();
        let n = d.node_mut(id).unwrap();
        n.motion.clips.push(Clip::new(ClipKind::Opacity, ClipMode::In).amount(0.0).dur(1000));
        let out = evaluate(&d, page, 500.0);
        let o = out.node(id).unwrap();
        assert!(o.opacity > 0.0 && o.opacity < 1.0, "{}", o.opacity);
        let end = evaluate(&d, page, 2000.0);
        assert!((end.node(id).unwrap().opacity - 1.0).abs() < 1e-6);
    }

    #[test]
    fn every_property_lands_on_its_last_keyframe() {
        let (mut d, page, id) = doc_with_rect();
        let n = d.node_mut(id).unwrap();
        n.fills = vec![figcraft_color::Paint::solid(Color::new(1.0, 0.0, 0.0, 1.0)), linear_gradient()];
        n.strokes = vec![figcraft_color::Paint::solid(Color::new(0.0, 0.0, 1.0, 1.0))];
        n.stroke.weight = 2.0;
        n.effects = vec![Effect::drop_shadow(), Effect::layer_blur()];
        // The text properties take a text layer: `text_properties_animate_and_resize_an_auto_width_box`.
        let every: Vec<AnimProperty> = AnimProperty::ALL.into_iter().filter(|p| !p.is_text()).chain(AnimProperty::gradient_stops(2)).collect();
        for prop in every.iter().copied() {
            let from = base_value(n, prop).unwrap_or_else(|| panic!("{prop:?} reads back from the layer"));
            let to = match from {
                AnimValue::Scalar(v) => AnimValue::Scalar(v * 0.5 + 0.1),
                AnimValue::Vec2(v) => AnimValue::Vec2(Vec2::new(v.x + 10.0, v.y + 10.0)),
                AnimValue::Color(_) => AnimValue::Color(Color::new(0.1, 0.6, 0.3, 1.0)),
            };
            let tr = n.motion.ensure_track(prop);
            tr.set_key(0, from, None);
            tr.set_key(1000, to, None);
        }
        let out = evaluate(&d, page, 1000.0);
        let (before, after) = (d.node(id).unwrap(), out.node(id).unwrap());
        // Scale reads back as 1 against the layer's own transform, so it has no base to compare.
        for prop in every.into_iter().filter(|p| *p != AnimProperty::Scale) {
            assert_ne!(base_value(before, prop), base_value(after, prop), "{prop:?} moved to its key");
        }
        assert_eq!(base_value(before, AnimProperty::Opacity), Some(AnimValue::Scalar(1.0)), "the base is untouched");
    }

    /// A text "Hello" at (100, 50), 10 px, line height 100% and letter spacing 0%, auto width,
    /// with its font size, line height and letter spacing keyed from those at 0 to 30 px, 200% and
    /// 4% at 1000 ms.
    fn doc_with_text(align: crate::TextAlignH) -> (Document, NodeId, NodeId) {
        use crate::{LetterSpacing, LineHeight, TextAutoResize, TextData};
        let mut d = Document::new("t");
        let page = d.first_page().unwrap();
        let mut td = TextData::new("Hello");
        td.style.font_size = 10.0;
        td.style.letter_spacing = LetterSpacing::Percent(0.0);
        td.style.line_height = LineHeight::Percent(100.0);
        td.auto_resize = TextAutoResize::WidthAndHeight;
        td.align_h = align;
        let id = d.create(page, NodeKind::Text(td.into()), "Title", 100.0, 50.0, 25.0, 10.0).unwrap();
        let n = d.node_mut(id).unwrap();
        for (prop, from, to) in
            [(AnimProperty::FontSize, 10.0, 30.0), (AnimProperty::LineHeight, 100.0, 200.0), (AnimProperty::LetterSpacing, 0.0, 4.0)]
        {
            let tr = n.motion.ensure_track(prop);
            tr.set_key(0, AnimValue::Scalar(from), None);
            tr.set_key(1000, AnimValue::Scalar(to), None);
        }
        (d, page, id)
    }

    /// The layer style's line height and letter spacing in px (Auto: 1.2 × the font size).
    fn spacing_px(n: &crate::Node) -> (f64, f64) {
        let s = &n.kind.text().unwrap().style;
        (s.line_height.resolve(s.font_size, 1.2), s.letter_spacing.resolve(s.font_size))
    }

    /// A stand-in for the text layout: one line, each char as wide as half the font size plus the
    /// letter spacing, as tall as the line height; an Auto line is 1.2 × the font size.
    struct Stand;

    impl super::TextMeasure for Stand {
        fn size(&self, n: &crate::Node) -> Option<(f64, f64)> {
            let t = n.kind.text()?;
            let (lh, ls) = spacing_px(n);
            Some((t.characters.chars().count() as f64 * (t.style.font_size * 0.5 + ls), lh))
        }
        fn auto_line_height(&self, style: &crate::TextStyle) -> Option<f64> {
            Some(style.font_size * 1.2)
        }
    }

    #[test]
    fn text_properties_animate_and_resize_an_auto_width_box() {
        use crate::{LetterSpacing, LineHeight, StyleRun};
        let (mut d, page, id) = doc_with_text(crate::TextAlignH::Left);
        // The first char is twice the layer's size: it stays twice as large.
        let run_style = crate::TextStyle { font_size: 20.0, ..d.node(id).unwrap().kind.text().unwrap().style.clone() };
        d.node_mut(id).unwrap().kind.text_mut().unwrap().runs = vec![StyleRun { start: 0, end: 1, style: run_style }];
        let ev = evaluate_node(d.node(id).unwrap(), 500.0);
        assert_eq!((ev.font_size, ev.line_height, ev.letter_spacing), (Some(20.0), Some(150.0), Some(2.0)), "halfway between the keys");

        let out = super::evaluate_measured(&d, page, 500.0, &Stand);
        let n = out.node(id).unwrap();
        let t = n.kind.text().unwrap();
        assert_eq!((t.style.font_size, t.style.line_height, t.style.letter_spacing), (20.0, LineHeight::Percent(150.0), LetterSpacing::Percent(2.0)));
        assert_eq!(t.runs[0].style.font_size, 40.0, "the larger char keeps its proportion");
        assert_eq!((n.width, n.height), (5.0 * (10.0 + 0.4), 30.0), "the auto-width box follows the text");
        assert!((base_position(n).x - 100.0).abs() < 1e-9 && (base_position(n).y - 50.0).abs() < 1e-9, "left aligned text grows right");
        let end = super::evaluate_measured(&d, page, 1000.0, &Stand);
        assert!((end.node(id).unwrap().width - 5.0 * (15.0 + 1.2)).abs() < 1e-9);
        // The stored layer is untouched, and without a measure the box stays as it was.
        assert_eq!(d.node(id).unwrap().kind.text().unwrap().style.font_size, 10.0);
        let unmeasured = evaluate(&d, page, 500.0);
        assert_eq!((unmeasured.node(id).unwrap().width, unmeasured.node(id).unwrap().height), (25.0, 10.0));
    }

    #[test]
    fn right_aligned_auto_width_text_keeps_its_right_edge() {
        let (d, page, id) = doc_with_text(crate::TextAlignH::Right);
        let out = super::evaluate_measured(&d, page, 500.0, &Stand);
        let n = out.node(id).unwrap();
        assert!((base_position(n).x + n.width - 125.0).abs() < 1e-9, "right edge at {}", base_position(n).x + n.width);
    }

    #[test]
    fn rotated_right_aligned_text_keeps_its_right_edge_in_its_own_frame() {
        let (mut d, page, id) = doc_with_text(crate::TextAlignH::Right);
        let n = d.node_mut(id).unwrap();
        n.transform *= figcraft_geom::Affine::rotate(std::f64::consts::FRAC_PI_3);
        let corner = n.transform * figcraft_geom::Point::new(25.0, 0.0);
        let still = super::evaluate_measured(&d, page, 500.0, &Stand);
        let n = still.node(id).unwrap();
        let moved = n.transform * figcraft_geom::Point::new(n.width, 0.0);
        assert!(n.width > 25.0 && (moved - corner).hypot() < 1e-9, "top-right corner {moved:?}, was {corner:?}");
    }

    #[test]
    fn keys_keep_their_unit_when_the_base_unit_changes() {
        use super::super::track::TextUnit;
        use crate::{LetterSpacing, LineHeight};
        let (mut d, page, id) = doc_with_text(crate::TextAlignH::Left);
        // A track made on a px style keeps px: 13.5 px lines stay 13.5 px, not a percentage the
        // layout would round to whole pixels.
        let n = d.node_mut(id).unwrap();
        let s = &mut n.kind.text_mut().unwrap().style;
        (s.line_height, s.letter_spacing) = (LineHeight::Pixels(13.5), LetterSpacing::Pixels(0.7));
        n.motion.tracks.clear();
        for prop in [AnimProperty::LineHeight, AnimProperty::LetterSpacing] {
            assert_eq!(super::text_unit(n, prop), TextUnit::Pixels, "{prop:?} on a px style");
            let (unit, v) = (super::text_unit(n, prop), base_value(n, prop).unwrap());
            let tr = n.motion.ensure_track(prop);
            tr.unit = unit;
            tr.set_key(1000, v, None);
        }
        // The playhead on the keys, whatever unit the layer goes to.
        let shown = |d: &Document| {
            let s = evaluate(d, page, 1000.0).node(id).unwrap().kind.text().unwrap().style.clone();
            (s.line_height, s.letter_spacing)
        };
        let keyed = (LineHeight::Pixels(13.5), LetterSpacing::Pixels(0.7));
        assert_eq!(shown(&d), keyed, "the key lays out as the style it was read from");
        for (lh, ls) in [
            (LineHeight::Percent(80.0), LetterSpacing::Percent(-2.0)),
            (LineHeight::Auto, LetterSpacing::Percent(3.0)),
            (LineHeight::Pixels(20.0), LetterSpacing::Pixels(2.0)),
        ] {
            let s = &mut d.node_mut(id).unwrap().kind.text_mut().unwrap().style;
            (s.line_height, s.letter_spacing) = (lh, ls);
            assert_eq!(shown(&d), keyed, "the layer at {lh:?} / {ls:?}");
            assert_eq!(super::text_unit(d.node(id).unwrap(), AnimProperty::LineHeight), TextUnit::Pixels, "the track keeps its unit");
        }
        // A % track stays a percentage over a px layer.
        let (mut d, page, id) = doc_with_text(crate::TextAlignH::Left);
        let s = &mut d.node_mut(id).unwrap().kind.text_mut().unwrap().style;
        (s.line_height, s.letter_spacing) = (LineHeight::Pixels(13.5), LetterSpacing::Pixels(0.7));
        let s = evaluate(&d, page, 1000.0).node(id).unwrap().kind.text().unwrap().style.clone();
        assert_eq!((s.line_height, s.letter_spacing), (LineHeight::Percent(200.0), LetterSpacing::Percent(4.0)));
    }

    #[test]
    fn a_hidden_track_reads_the_layer_in_its_own_unit() {
        use super::super::track::TextUnit;
        use crate::{LetterSpacing, LineHeight};
        let (mut d, page, id) = doc_with_text(crate::TextAlignH::Left);
        let n = d.node_mut(id).unwrap();
        for prop in [AnimProperty::LineHeight, AnimProperty::LetterSpacing] {
            let tr = n.motion.track_mut(prop).unwrap();
            (tr.unit, tr.visible) = (TextUnit::Pixels, false);
        }
        // A 10 px font at 135% and 2%: 13.5 px lines and 0.2 px spacing, as px keys would take.
        let s = &mut n.kind.text_mut().unwrap().style;
        (s.line_height, s.letter_spacing) = (LineHeight::Percent(135.0), LetterSpacing::Percent(2.0));
        let n = d.node(id).unwrap();
        let at = |prop| match super::value_at(n, prop, 500.0) {
            Some(AnimValue::Scalar(v)) => v,
            v => panic!("{prop:?}: {v:?}"),
        };
        assert!((at(AnimProperty::LineHeight) - 13.5).abs() < 1e-9, "not 135 px");
        assert!((at(AnimProperty::LetterSpacing) - 0.2).abs() < 1e-9, "not 2 px");
        // The hidden tracks leave the layer as it is.
        let s = evaluate(&d, page, 500.0).node(id).unwrap().kind.text().unwrap().style.clone();
        assert_eq!((s.line_height, s.letter_spacing), (LineHeight::Percent(135.0), LetterSpacing::Percent(2.0)));

        // An Auto line height has a number only where the font is measured: 1.2 × 10 px here.
        let n = d.node_mut(id).unwrap();
        n.kind.text_mut().unwrap().style.line_height = LineHeight::Auto;
        assert_eq!(super::value_at(n, AnimProperty::LineHeight, 500.0), None);
        assert!(super::text_base_value(n, AnimProperty::LineHeight, &Stand).is_some_and(|v| (v - 12.0).abs() < 1e-9));
        n.motion.track_mut(AnimProperty::LineHeight).unwrap().unit = TextUnit::Percent;
        assert!(super::text_base_value(n, AnimProperty::LineHeight, &Stand).is_some_and(|v| (v - 120.0).abs() < 1e-9));
    }

    #[test]
    fn auto_and_explicit_line_heights_follow_together() {
        use super::super::track::TextUnit;
        use crate::{LineHeight, StyleRun, TextStyle};
        // An Auto layer (12 px at 10 px) with a 20 px run, keyed 120% → 180%: the run keeps its
        // 80% more, as the text layout measures the Auto lines.
        let (mut d, page, id) = doc_with_text(crate::TextAlignH::Left);
        let n = d.node_mut(id).unwrap();
        let t = n.kind.text_mut().unwrap();
        t.style.line_height = LineHeight::Auto;
        t.runs = vec![StyleRun { start: 0, end: 2, style: TextStyle { line_height: LineHeight::Pixels(20.0), ..t.style.clone() } }];
        n.motion.tracks.retain(|t| t.property == AnimProperty::LineHeight);
        let tr = n.motion.track_mut(AnimProperty::LineHeight).unwrap();
        tr.set_key(0, AnimValue::Scalar(120.0), None);
        tr.set_key(1000, AnimValue::Scalar(180.0), None);
        let out = super::evaluate_measured(&d, page, 1000.0, &Stand);
        let t = out.node(id).unwrap().kind.text().unwrap();
        assert_eq!((t.style.line_height, t.runs[0].style.line_height), (LineHeight::Percent(180.0), LineHeight::Percent(260.0)));

        // A 12 px layer with an Auto run (12 px too), keyed in px 12 → 18: the run follows.
        let n = d.node_mut(id).unwrap();
        let t = n.kind.text_mut().unwrap();
        t.style.line_height = LineHeight::Pixels(12.0);
        t.runs[0].style.line_height = LineHeight::Auto;
        let tr = n.motion.track_mut(AnimProperty::LineHeight).unwrap();
        tr.unit = TextUnit::Pixels;
        tr.set_key(0, AnimValue::Scalar(12.0), None);
        tr.set_key(1000, AnimValue::Scalar(18.0), None);
        let out = super::evaluate_measured(&d, page, 1000.0, &Stand);
        let t = out.node(id).unwrap().kind.text().unwrap();
        assert_eq!((t.style.line_height, t.runs[0].style.line_height), (LineHeight::Pixels(18.0), LineHeight::Pixels(18.0)));
    }

    #[test]
    fn text_properties_are_refused_on_a_rectangle() {
        let (mut d, page, rect) = doc_with_rect();
        let (td, _, text) = doc_with_text(crate::TextAlignH::Left);
        let text = td.node(text).unwrap();
        for prop in [AnimProperty::FontSize, AnimProperty::LineHeight, AnimProperty::LetterSpacing] {
            assert!(super::refusal(d.node(rect).unwrap(), prop).is_some(), "{prop:?} on a rectangle");
            assert_eq!(super::refusal(text, prop), None);
            assert_eq!(base_value(d.node(rect).unwrap(), prop), None);
        }
        assert_eq!(super::refusal(d.node(rect).unwrap(), AnimProperty::Opacity), None);
        // A text track that reached a rectangle anyway (an old collaborator, a hand-edited file)
        // changes nothing on it.
        let tr = d.node_mut(rect).unwrap().motion.ensure_track(AnimProperty::FontSize);
        tr.set_key(0, AnimValue::Scalar(10.0), None);
        tr.set_key(1000, AnimValue::Scalar(30.0), None);
        let out = super::evaluate_measured(&d, page, 500.0, &Stand);
        assert_eq!(out.node(rect), d.node(rect));
    }

    #[test]
    fn an_auto_line_height_is_keyed_as_a_percentage() {
        let (mut d, page, id) = doc_with_text(crate::TextAlignH::Left);
        let n = d.node_mut(id).unwrap();
        n.kind.text_mut().unwrap().style.line_height = crate::LineHeight::Auto;
        assert_eq!(base_value(n, AnimProperty::LineHeight), None, "the font sets it: the keyframe command resolves it");
        let out = evaluate(&d, page, 500.0);
        assert_eq!(out.node(id).unwrap().kind.text().unwrap().style.line_height, crate::LineHeight::Percent(150.0));
    }

    /// Black (opaque) to white at half alpha, from the top to the bottom of the box.
    fn black_to_white() -> super::Gradient {
        super::Gradient {
            kind: figcraft_color::GradientKind::Linear,
            stops: vec![
                figcraft_color::ColorStop { position: 0.0, color: Color::BLACK },
                figcraft_color::ColorStop { position: 1.0, color: Color::new(1.0, 1.0, 1.0, 0.5) },
            ],
            from: (0.5, 0.0),
            to: (0.5, 1.0),
            width: (0.0, 0.0),
        }
    }

    fn linear_gradient() -> figcraft_color::Paint {
        figcraft_color::Paint { kind: figcraft_color::PaintKind::Gradient(black_to_white()), ..figcraft_color::Paint::solid(Color::BLACK) }
    }

    fn gradient_of(doc: &Document, id: NodeId) -> super::Gradient {
        let n = doc.node(id).unwrap();
        let g = n.fills.get(super::first_gradient(&n.fills).unwrap()).and_then(|p| match &p.kind {
            figcraft_color::PaintKind::Gradient(g) => Some(g.clone()),
            _ => None,
        });
        g.unwrap()
    }

    #[test]
    fn a_gradients_stops_and_handles_interpolate_at_a_mid_time() {
        let (mut d, page, id) = doc_with_rect();
        let n = d.node_mut(id).unwrap();
        // A solid fill first: the gradient properties take the first *gradient* fill.
        n.fills = vec![figcraft_color::Paint::solid(Color::new(0.0, 1.0, 0.0, 1.0)), linear_gradient()];
        let mut key = |prop: AnimProperty, a: AnimValue, b: AnimValue| {
            let tr = n.motion.ensure_track(prop);
            tr.set_key(0, a, None);
            tr.set_key(1000, b, None);
        };
        key(AnimProperty::GradientStopColor(0), AnimValue::Color(Color::BLACK), AnimValue::Color(Color::new(1.0, 0.0, 0.0, 1.0)));
        key(AnimProperty::GradientStopColor(1), AnimValue::Color(Color::new(1.0, 1.0, 1.0, 0.5)), AnimValue::Color(Color::new(1.0, 1.0, 1.0, 1.0)));
        key(AnimProperty::GradientStopPosition(0), AnimValue::Scalar(0.0), AnimValue::Scalar(0.4));
        key(AnimProperty::GradientStart, AnimValue::Vec2(Vec2::new(0.5, 0.0)), AnimValue::Vec2(Vec2::new(0.0, 0.5)));
        key(AnimProperty::GradientEnd, AnimValue::Vec2(Vec2::new(0.5, 1.0)), AnimValue::Vec2(Vec2::new(1.0, 0.5)));
        key(AnimProperty::GradientWidth, AnimValue::Vec2(Vec2::new(0.0, 0.0)), AnimValue::Vec2(Vec2::new(0.2, 0.4)));

        let g = gradient_of(&evaluate(&d, page, 500.0), id);
        assert!((g.stops[0].color.r - 0.5).abs() < 1e-3 && g.stops[0].color.g.abs() < 1e-3, "stop 1 half way to red: {:?}", g.stops[0].color);
        assert!((g.stops[1].color.a - 0.75).abs() < 1e-3, "stop 2's alpha half way: {:?}", g.stops[1].color);
        assert!((g.stops[0].position - 0.2).abs() < 1e-6, "stop 1 half way along: {}", g.stops[0].position);
        assert_eq!(g.stops[1].position, 1.0, "an unkeyed stop keeps its position");
        assert_eq!((g.from, g.to), ((0.25, 0.25), (0.75, 0.75)), "handles half way");
        assert!((g.width.0 - 0.1).abs() < 1e-9 && (g.width.1 - 0.2).abs() < 1e-9, "{:?}", g.width);
        let out = evaluate(&d, page, 500.0);
        assert!(
            matches!(out.node(id).unwrap().fills[0].kind, figcraft_color::PaintKind::Solid { color } if color == Color::new(0.0, 1.0, 0.0, 1.0)),
            "the solid fill before it is untouched"
        );
        assert_eq!(gradient_of(&d, id), black_to_white(), "the stored gradient is untouched");
    }

    #[test]
    fn gradient_segments_take_bezier_and_spring_easing() {
        let (mut d, page, id) = doc_with_rect();
        let n = d.node_mut(id).unwrap();
        n.fills = vec![linear_gradient()];
        let ease_in = super::super::easing::Ease::bezier(0.9, 0.0, 1.0, 1.0);
        let pos = n.motion.ensure_track(AnimProperty::GradientStopPosition(1));
        pos.set_key(0, AnimValue::Scalar(1.0), Some(ease_in));
        pos.set_key(1000, AnimValue::Scalar(0.0), None);
        let spring = super::super::easing::Ease::spring(0.8);
        let end = n.motion.ensure_track(AnimProperty::GradientEnd);
        end.set_key(0, AnimValue::Vec2(Vec2::new(0.5, 1.0)), Some(spring));
        end.set_key(1000, AnimValue::Vec2(Vec2::new(0.5, 0.0)), None);

        let g = gradient_of(&evaluate(&d, page, 500.0), id);
        // A slow-starting curve has covered well under half the way at half the time.
        assert!(g.stops[1].position > 0.6, "eased in: {}", g.stops[1].position);
        let linear = 1.0 - 0.5;
        let expected = 1.0 - spring.ease(0.5) as f64;
        assert!((g.to.1 - expected).abs() < 1e-5 && (g.to.1 - linear).abs() > 1e-3, "sprung: {} (spring {expected})", g.to.1);
    }

    #[test]
    fn a_layer_without_a_gradient_fill_has_no_gradient_to_animate() {
        let (mut d, page, id) = doc_with_rect();
        let n = d.node_mut(id).unwrap();
        n.fills = vec![figcraft_color::Paint::solid(Color::BLACK)];
        for prop in [AnimProperty::GradientStart, AnimProperty::GradientStopColor(0), AnimProperty::GradientStopPosition(0)] {
            assert_eq!(base_value(n, prop), None, "{prop:?}");
        }
        n.fills = vec![linear_gradient()];
        assert!(base_value(n, AnimProperty::GradientStopColor(1)).is_some());
        assert_eq!(base_value(n, AnimProperty::GradientStopColor(2)), None, "a stop the gradient doesn't have");
        // A track left over after the gradient went away changes nothing.
        let tr = n.motion.ensure_track(AnimProperty::GradientStopPosition(5));
        tr.set_key(0, AnimValue::Scalar(0.3), None);
        let before = gradient_of(&d, id);
        assert_eq!(gradient_of(&evaluate(&d, page, 0.0), id), before);
        d.node_mut(id).unwrap().fills = vec![figcraft_color::Paint::solid(Color::BLACK)];
        let out = evaluate(&d, page, 0.0);
        assert!(matches!(out.node(id).unwrap().fills[0].kind, figcraft_color::PaintKind::Solid { .. }));
    }

    #[test]
    fn a_hidden_track_is_ignored() {
        let (mut d, page, id) = doc_with_rect();
        let n = d.node_mut(id).unwrap();
        let tr = n.motion.ensure_track(AnimProperty::Opacity);
        tr.set_key(0, AnimValue::Scalar(0.0), None);
        tr.set_key(1000, AnimValue::Scalar(1.0), None);
        tr.visible = false;
        let out = evaluate(&d, page, 500.0);
        assert!((out.node(id).unwrap().opacity - 1.0).abs() < 1e-6);
    }

    #[test]
    fn a_clip_repeat_stays_finite() {
        let c = Clip::new(ClipKind::Position, ClipMode::In).amount(50.0).dur(100).repeat(ClipRepeat::Times(3));
        for t in [0.0, 50.0, 250.0, 400.0] {
            let v = c.value_at(t);
            assert!(v.x.is_finite() && v.y.is_finite());
        }
        let _ = Keyframe { time_ms: 0, value: AnimValue::Scalar(0.0), easing: super::super::easing::Ease::Linear };
    }
}
