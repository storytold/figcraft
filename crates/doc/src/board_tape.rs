//! Washi tape on boards: a see-through strip with zigzag short ends and a pattern on it, drawn
//! for FigCraft from straight lines and circles.

use figcraft_geom::kurbo::Circle;
use figcraft_geom::{BezPath, Point, Shape};
use serde::{Deserialize, Serialize};

/// How wide a strip of tape is.
pub const TAPE_WIDTH: f64 = 32.0;
/// The longest strip (a longer drag stops there).
pub const TAPE_MAX_LENGTH: f64 = 10_000.0;
/// How far the zigzag of a short end reaches in.
const TOOTH: f64 = 4.0;
/// The teeth along a short end.
const TEETH: usize = 4;
/// How far the pattern repeats along the strip.
const STEP: f64 = 12.0;
/// The most repeats a print has: as many as the longest strip, so a strip resized past it (or
/// made very thick) spaces its pattern further apart rather than drawing without bound.
const MAX_REPEATS: f64 = (TAPE_MAX_LENGTH + TAPE_WIDTH) / STEP;

/// What a strip of tape is printed with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TapePattern {
    #[default]
    Stripes,
    Dots,
    Grid,
    Plain,
    /// A picture tiled along the strip: the print layer holds it as an image fill.
    Image,
}

impl TapePattern {
    /// The patterns drawn here (an image pattern needs a picture, so it isn't one of them).
    pub const ALL: [TapePattern; 4] = [TapePattern::Stripes, TapePattern::Dots, TapePattern::Grid, TapePattern::Plain];

    pub fn id(self) -> &'static str {
        match self {
            TapePattern::Stripes => "stripes",
            TapePattern::Dots => "dots",
            TapePattern::Grid => "grid",
            TapePattern::Plain => "plain",
            TapePattern::Image => "image",
        }
    }

    pub fn from_id(s: &str) -> Option<TapePattern> {
        TapePattern::ALL.into_iter().chain([TapePattern::Image]).find(|t| t.id().eq_ignore_ascii_case(s))
    }

    pub fn label(self) -> &'static str {
        match self {
            TapePattern::Stripes => "Striped tape",
            TapePattern::Dots => "Dotted tape",
            TapePattern::Grid => "Grid tape",
            TapePattern::Plain => "Plain tape",
            TapePattern::Image => "Image tape",
        }
    }

    /// The print on a strip `len` long and `w` wide (filled), inside its zigzag ends; none for
    /// plain tape, and the whole strip for an image (which fills it).
    pub fn path(self, len: f64, w: f64) -> BezPath {
        if self == TapePattern::Image {
            return tape_outline(len, w);
        }
        let (x0, x1) = (TOOTH, (len - TOOTH).max(TOOTH));
        let mut p = BezPath::new();
        let rect = |p: &mut BezPath, a: Point, b: Point| {
            p.move_to(a);
            p.line_to((b.x, a.y));
            p.line_to(b);
            p.line_to((a.x, b.y));
            p.close_path();
        };
        // The repeat, widened past `STEP` only when the strip outgrows [`MAX_REPEATS`]: the repeats
        // and the stripes' lean back each stay within it whatever the size (none when not finite).
        let step = STEP.max((x1 - x0 + w.abs()) / MAX_REPEATS);
        if !step.is_finite() || !x1.is_finite() || !w.is_finite() {
            return p;
        }
        let steps = ((x1 - x0) / step).floor().max(0.0) as usize;
        match self {
            TapePattern::Plain | TapePattern::Image => {}
            TapePattern::Stripes => {
                // Slanted bands, half a step wide, cut off at the ends.
                let lean = w * 0.5;
                // Bands starting past the end still lean back into it.
                for i in 0..=steps + 1 + (lean / step).ceil() as usize {
                    let x = x0 + i as f64 * step;
                    let c = |v: f64| v.clamp(x0, x1);
                    let pts = [(c(x), 0.0), (c(x + step / 2.0), 0.0), (c(x + step / 2.0 - lean), w), (c(x - lean), w)];
                    if (pts[1].0 - pts[0].0).abs() + (pts[2].0 - pts[3].0).abs() < 0.5 {
                        continue;
                    }
                    p.move_to(pts[0]);
                    for q in &pts[1..] {
                        p.line_to(*q);
                    }
                    p.close_path();
                }
            }
            TapePattern::Dots => {
                // Two rows, the second offset by half a step.
                let r = w * 0.09;
                // As fine as on a strip of the usual width, relative to the dot: a dot of a very
                // thick strip takes no more pieces than one of a usual strip.
                let tolerance = 0.1 * (r / (TAPE_WIDTH * 0.09)).max(1.0);
                for (row, y) in [(0.0, w * 0.3), (step / 2.0, w * 0.7)] {
                    let mut x = x0 + step / 2.0 + row;
                    while x + r <= x1 {
                        p.extend(Circle::new((x, y), r).path_elements(tolerance));
                        x += step;
                    }
                }
            }
            TapePattern::Grid => {
                let t = 1.0;
                for y in [w / 3.0, w * 2.0 / 3.0] {
                    rect(&mut p, Point::new(x0, y - t / 2.0), Point::new(x1, y + t / 2.0));
                }
                for i in 1..=steps {
                    let x = x0 + i as f64 * step;
                    rect(&mut p, Point::new(x - t / 2.0, 0.0), Point::new(x + t / 2.0, w));
                }
            }
        }
        p
    }
}

/// A strip's outline, `len` long and `w` wide: straight long sides and zigzag (torn) short ends.
pub fn tape_outline(len: f64, w: f64) -> BezPath {
    let n = 2 * TEETH;
    let tooth = TOOTH.min(len / 4.0);
    let mut p = BezPath::new();
    p.move_to((0.0, 0.0));
    p.line_to((len, 0.0));
    for i in 1..=n {
        let y = w * i as f64 / n as f64;
        p.line_to((if i % 2 == 1 { len - tooth } else { len }, y));
    }
    p.line_to((0.0, w));
    for i in 1..n {
        let y = w - w * i as f64 / n as f64;
        p.line_to((if i % 2 == 1 { tooth } else { 0.0 }, y));
    }
    p.close_path();
    p
}
