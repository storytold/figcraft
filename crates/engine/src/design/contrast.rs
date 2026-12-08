//! The WCAG 2 contrast of a layer's fill against what is behind it: `inspect.contrast` and the
//! colour picker's contrast row read it from here.

use figcraft_color::{BlendMode, Color, PaintKind};
use figcraft_doc::{Document, NodeId, NodeKind};

use super::audit::{backdrop, blend};

/// A layer's fill as it shows over its backdrop, and the ratio between the two.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Contrast {
    pub ratio: f32,
    /// The fill composited over the backdrop (its alpha, its paint and layer opacity).
    pub color: Color,
    pub backdrop: Color,
    /// `None` for a layer that isn't text; else whether its text counts as large.
    pub large_text: Option<bool>,
}

impl Contrast {
    /// The ratio WCAG asks of this layer at AA, or AAA when `aaa`.
    pub fn needed(&self, aaa: bool) -> f32 {
        needed(self.large_text, aaa)
    }

    pub fn passes(&self, aaa: bool) -> bool {
        self.ratio >= self.needed(aaa)
    }
}

/// `ratio` rounded down to `places` decimals, so a ratio just short of a level never reads as
/// reaching it (4.48 is "4.4", not "4.5"); the float noise of an exact 21 stays 21.
pub fn floor_to(ratio: f32, places: i32) -> f64 {
    let p = 10f64.powi(places);
    (f64::from(ratio) * p + 1e-3).floor() / p
}

/// Large text in WCAG terms: 18pt (24px), or 14pt (18.66px) bold.
pub fn large_text(size: f64, weight: u16) -> bool {
    size >= 24.0 || (size >= 18.66 && weight >= 700)
}

/// The ratio WCAG asks for: text (`Some(large)`) by size at AA or AAA; anything else 3:1, the
/// non-text contrast of graphical objects, at both levels.
pub fn needed(large_text: Option<bool>, aaa: bool) -> f32 {
    match (large_text, aaa) {
        (None, _) | (Some(true), false) => 3.0,
        (Some(true), true) | (Some(false), false) => 4.5,
        (Some(false), true) => 7.0,
    }
}

/// The contrast of layer `id`'s fills against its backdrop; for a text layer, of the characters at
/// `at` when given. `None` when it can't be told without guessing: a gradient, image or blend mode
/// in the fills, no visible fill, mixed character fills, or no solid colour behind the layer.
pub fn of_layer(doc: &Document, id: NodeId, at: Option<usize>) -> Option<Contrast> {
    let n = doc.node(id)?;
    if !matches!(n.blend, BlendMode::Normal | BlendMode::PassThrough) {
        return None;
    }
    let (fills, large) = match (&n.kind, at) {
        (NodeKind::Text(t), Some(at)) => {
            let s = t.style_at(at);
            (s.fills.clone().unwrap_or_else(|| n.fills.clone()), Some(large_text(s.font_size, s.weight())))
        }
        (NodeKind::Text(t), None) => (crate::cmd::lists::character_fills(n)?, Some(large_text(t.style.font_size, t.style.weight()))),
        _ => (n.fills.clone(), None),
    };
    let behind = backdrop(doc, n)?;
    let mut color = behind;
    let mut painted = false;
    for p in fills.iter().filter(|p| p.visible) {
        let PaintKind::Solid { color: c } = &p.kind else { return None };
        if p.blend != BlendMode::Normal {
            return None;
        }
        color = blend(c.with_alpha(c.a * p.opacity), color);
        painted = true;
    }
    if !painted {
        return None;
    }
    let color = blend(color.with_alpha(n.opacity), behind);
    Some(Contrast { ratio: color.contrast(behind), color, backdrop: behind, large_text: large })
}
