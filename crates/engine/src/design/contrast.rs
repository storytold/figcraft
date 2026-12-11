//! The WCAG 2 contrast of a layer's fill against what is behind it: `inspect.contrast` and the
//! colour picker's contrast row read it from here.

use figcraft_color::{BlendMode, Color, Hsb, Paint, PaintKind};
use figcraft_doc::{Document, Node, NodeId, NodeKind};
use serde::{Deserialize, Serialize};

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
    /// What the layer is judged as when no category is picked by hand: its text by size, else
    /// graphics.
    pub fn category(&self) -> Category {
        match self.large_text {
            Some(true) => Category::LargeText,
            Some(false) => Category::NormalText,
            None => Category::Graphics,
        }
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

/// What a contrast is judged as, which sets the ratio it needs: large or normal text, or graphics
/// (icons, borders and other objects that aren't text).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Category {
    #[serde(rename = "large")]
    LargeText,
    #[serde(rename = "normal")]
    NormalText,
    #[serde(rename = "graphics")]
    Graphics,
}

impl Category {
    pub const ALL: [Category; 3] = [Category::LargeText, Category::NormalText, Category::Graphics];

    /// The ratio WCAG asks of this category at AA, or AAA when `aaa`.
    pub fn needed(self, aaa: bool) -> f32 {
        let large_text = match self {
            Category::LargeText => Some(true),
            Category::NormalText => Some(false),
            Category::Graphics => None,
        };
        needed(large_text, aaa)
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
    let (fills, large) = layer_fills(n, at)?;
    let behind = backdrop(doc, n)?;
    let mut color = behind;
    let mut painted = false;
    for p in fills.iter().filter(|p| p.visible) {
        color = blend(solid(p)?, color);
        painted = true;
    }
    if !painted {
        return None;
    }
    let color = blend(color.with_alpha(n.opacity), behind);
    Some(Contrast { ratio: color.contrast(behind), color, backdrop: behind, large_text: large })
}

/// The fills that paint layer `n` (the characters' at `at` for a text) and, for a text, whether it
/// counts as large.
fn layer_fills(n: &Node, at: Option<usize>) -> Option<(Vec<Paint>, Option<bool>)> {
    Some(match (&n.kind, at) {
        (NodeKind::Text(t), Some(at)) => {
            let s = t.style_at(at);
            (s.fills.clone().unwrap_or_else(|| n.fills.clone()), Some(large_text(s.font_size, s.weight())))
        }
        (NodeKind::Text(t), None) => (crate::cmd::lists::character_fills(n)?, Some(large_text(t.style.font_size, t.style.weight()))),
        _ => (n.fills.clone(), None),
    })
}

/// A fill's colour with its paint opacity as alpha, when it is solid and in the normal blend mode.
fn solid(p: &Paint) -> Option<Color> {
    let PaintKind::Solid { color: c } = &p.kind else { return None };
    (p.blend == BlendMode::Normal).then(|| c.with_alpha(c.a * p.opacity))
}

/// What the contrast of a layer depends on besides the colour of one of its fills: the fills under
/// and over that one, the layer's opacity and the colour behind it. The colour picker tries colours
/// for the fill it edits with it, to draw where they start to pass.
#[derive(Clone, Debug, PartialEq)]
pub struct FillProbe {
    /// The edited fill's colour, its paint opacity as alpha.
    pub fill: Color,
    /// The visible fills under the edited one, composited over the backdrop.
    under: Color,
    /// The visible fills over it, bottom first, each with its paint opacity as alpha.
    over: Vec<Color>,
    opacity: f32,
    behind: Color,
    large_text: Option<bool>,
}

/// The [`FillProbe`] of fill `index` of layer `id` (of the characters at `at` for a text), or, with
/// `index` `None`, of one fill that replaces them all (what a text range's colour picker writes).
/// `None` where [`of_layer`] can't tell a ratio, and when the edited fill is hidden or blends.
pub fn probe(doc: &Document, id: NodeId, at: Option<usize>, index: Option<usize>) -> Option<FillProbe> {
    let n = doc.node(id)?;
    if !matches!(n.blend, BlendMode::Normal | BlendMode::PassThrough) {
        return None;
    }
    let (fills, large) = layer_fills(n, at)?;
    let behind = backdrop(doc, n)?;
    // The edited paint: fill `index`, or the first, which a text range's picker edits and writes
    // in place of them all, keeping its visibility and blend mode.
    let edited = fills.get(index.unwrap_or(0))?;
    if !edited.visible {
        return None;
    }
    let fill = solid(edited)?;
    let (mut under, mut over) = (behind, Vec::new());
    if let Some(index) = index {
        for (i, p) in fills.iter().enumerate().filter(|(i, p)| *i != index && p.visible) {
            let c = solid(p)?;
            if i < index {
                under = blend(c, under);
            } else {
                over.push(c);
            }
        }
    }
    Some(FillProbe { fill, under, over, opacity: n.opacity, behind, large_text: large })
}

impl FillProbe {
    /// The layer's contrast with its edited fill painting `fill` (its alpha the paint's opacity).
    pub fn contrast(&self, fill: Color) -> Contrast {
        let color = self.over.iter().fold(blend(fill, self.under), |c, o| blend(*o, c));
        let color = blend(color.with_alpha(self.opacity), self.behind);
        Contrast { ratio: color.contrast(self.behind), color, backdrop: self.behind, large_text: self.large_text }
    }

    /// The opaque colour to paint the edited fill with, at `alpha`, so the layer's contrast reaches
    /// `needed`, rounded to 8 bits a channel as hex keeps it: `from` itself when it already does
    /// once rounded, else the step of hue `from.h` nearest `from` on the saturation by brightness
    /// square (1% steps each way) that does. `None` when no colour of that hue and alpha does.
    /// Steps are ranked by where their rounded colour sits on the square, as the picker shows it.
    pub fn nearest_passing(&self, from: Hsb, alpha: f32, needed: f32) -> Option<Color> {
        const STEPS: u8 = 100;
        let passes = |c: Color| self.contrast(c.with_alpha(alpha)).ratio >= needed;
        let rounded = |c: Hsb| {
            let [r, g, b, _] = c.to_color().to_rgba8();
            Color::from_rgba8(r, g, b, 255)
        };
        if passes(rounded(from)) {
            return Some(rounded(from));
        }
        let step = |i: u8| f32::from(i) / f32::from(STEPS);
        let far = |c: Color| {
            let c = Hsb::from_color(c);
            (c.s - from.s).powi(2) + (c.b - from.b).powi(2)
        };
        (0..=STEPS)
            .flat_map(|i| (0..=STEPS).map(move |k| rounded(Hsb { h: from.h, s: step(i), b: step(k) })))
            .filter(|c| passes(*c))
            .min_by(|a, b| far(*a).total_cmp(&far(*b)))
    }

    /// The lines on a saturation (x, 0..=1) by brightness (y, 0..=1) square of `hue` where the
    /// layer's contrast, its fill at `alpha`, crosses `needed`: one under which darker colours pass,
    /// one over which lighter colours pass, each broken where a column has no such crossing. Points go
    /// from saturation 0 to 1, `columns` + 1 of them at most.
    pub fn level_lines(&self, hue: f32, alpha: f32, needed: f32, columns: usize) -> Vec<Vec<(f32, f32)>> {
        // Brightness steps a column is searched in, then halvings to the crossing.
        const STEPS: usize = 32;
        const HALVINGS: usize = 16;
        let columns = columns.max(1);
        let passes = |s: f32, b: f32| self.contrast(Hsb { h: hue, s, b }.to_color().with_alpha(alpha)).ratio >= needed;
        // The lines being drawn (dark, light) and the ones finished.
        let mut open: [Vec<(f32, f32)>; 2] = [Vec::new(), Vec::new()];
        let mut done = Vec::new();
        for i in 0..=columns {
            let s = i as f32 / columns as f32;
            let mut found = [None, None];
            let mut prev = (0.0, passes(s, 0.0));
            for k in 1..=STEPS {
                let b = k as f32 / STEPS as f32;
                let now = passes(s, b);
                if now != prev.1 {
                    // Brightness raises the luminance, so the ratio falls to 1 at the backdrop's and
                    // rises past it: a pass turning to a fail is the dark line, the reverse the light one.
                    let (mut lo, mut hi) = (prev.0, b);
                    for _ in 0..HALVINGS {
                        let mid = (lo + hi) / 2.0;
                        if passes(s, mid) == prev.1 {
                            lo = mid;
                        } else {
                            hi = mid;
                        }
                    }
                    found[usize::from(!prev.1)] = Some((lo + hi) / 2.0);
                }
                prev = (b, now);
            }
            for (line, at) in open.iter_mut().zip(found) {
                match at {
                    Some(b) => line.push((s, b)),
                    None if line.len() > 1 => done.push(std::mem::take(line)),
                    None => line.clear(),
                }
            }
        }
        done.extend(open.into_iter().filter(|l| l.len() > 1));
        done
    }
}
