//! Letters placed on device pixels as the system's own text drawing (Core Text into a Core
//! Graphics bitmap) places them, for text that came from an app that draws with it
//! ([`TextData::system_text`](figcraft_doc::TextData::system_text)). Every rule was measured on
//! what those public frameworks draw at sizes from 6 to 60 pixels, not read from any code:
//!
//! - the baseline is on a whole pixel, the first at or below its place;
//! - a letter starts on a whole pixel or, at small sizes, on a fraction of one no coarser than 3%
//!   of the size, but never on more than five places in a pixel;
//! - at whole sizes from 7 to 18 pixels the small letters' and the capitals' heights are stretched to
//!   whole pixels, where that changes them little; only of a font that names a glyph `o`;
//! - curves are drawn as chords at most a fifth of a pixel off, across and down.

use figcraft_geom::kurbo::{ParamCurve, PathEl, QuadBez, Shape};
use figcraft_geom::{Affine, BezPath, Point};

use crate::fontdb::{Coords, Face};
use crate::layout::Glyph;

/// The sizes (device pixels) letters' heights are fitted at.
const FITTED: std::ops::RangeInclusive<f64> = 7.0..=18.0;
/// How far above the baseline a letter stays as designed, and how far below their height the
/// capitals move as one, in font sizes.
const KEPT: f64 = 0.0387;
/// How far a chord may lie from its curve, across and down (device pixels), and the most chords a
/// curve takes.
const CHORD_OFF: f64 = 0.2;
const MAX_CHORDS: u32 = 256;
/// Rounding slack for positions that should sit exactly on a step.
const HAIR: f64 = 1e-3;
/// How far short of a step across (device pixels) a letter still starts on it.
const SHORT: f64 = 1e-3;

impl Glyph {
    /// The glyph's outline in layout coordinates, moved and fitted to the pixels `xf` (layout to
    /// device) puts it on. `None` where the rules don't apply and [`Glyph::path`] draws: text that
    /// is turned, mirrored, stretched or on a path.
    pub fn pixel_path(&self, xf: Affine) -> Option<BezPath> {
        let [a, b, c, d, ..] = xf.as_coeffs();
        let upright = b == 0.0 && c == 0.0 && a > 0.0 && (a - d).abs() < 1e-9 * a;
        let px = self.size * a;
        let at = xf * Point::new(self.x, self.y);
        if !upright || self.warp != Affine::IDENTITY || !(px.is_finite() && px > 0.0 && at.is_finite()) {
            return None;
        }
        let steps = steps(px);
        let at = Point::new(((at.x + SHORT) * steps).floor() / steps, (at.y - HAIR).ceil());
        let mut p = (*self.face.outline_at(self.gid, &self.coords)).clone();
        p.apply_affine(Affine::scale(px / self.face.upem));
        if (px - px.round()).abs() < 1e-3
            && FITTED.contains(&px.round())
            && let Some(h) = Heights::of(&self.face, &self.coords, px)
        {
            p = moved(&p, |q| Point::new(q.x, -h.fitted(-q.y)));
        }
        let mut p = chords(&p);
        p.apply_affine(xf.inverse() * Affine::translate((at.x, at.y)));
        Some(p)
    }
}

/// How many places a letter `px` pixels tall can start at within a pixel.
fn steps(px: f64) -> f64 {
    (1.0 / (0.03 * px) - HAIR).ceil().clamp(1.0, 5.0)
}

/// The heights (device pixels above the baseline) of a face's small letters and capitals, as
/// designed and as drawn.
pub(crate) struct Heights {
    pub(crate) kept: f64,
    pub(crate) small: f64,
    pub(crate) capital: f64,
    pub(crate) drawn_small: f64,
    pub(crate) drawn_capital: f64,
    /// The top of the font's tallest glyph.
    pub(crate) top: f64,
}

impl Heights {
    /// The heights of `face` at `px` pixels, off its round `o` and flat `X`. `None` for a face
    /// without both, one taller than the other, and for one that doesn't name its `o`.
    fn of(face: &Face, coords: &Coords, px: f64) -> Option<Self> {
        if !face.names_small_o() {
            return None;
        }
        let top = |c: char| face.has_char(c).then(|| -face.outline_at(face.glyph_for(c), coords).bounding_box().y0 * px / face.upem);
        let (small, capital) = (top('o')?, top('X')?);
        if !(small > 1.0 && capital > small + 0.5) {
            return None;
        }
        let (drawn_small, drawn_capital) = whole_heights(small, capital, px);
        Some(Self { kept: KEPT * px, top: face.top * px / face.upem, small, capital, drawn_small, drawn_capital })
    }

    /// Where height `y` is drawn. What moves the tops of the small letters and of the capitals
    /// grows evenly from just above the baseline, and between the two; from the capitals to the top of the
    /// font's tallest glyph it fades.
    pub(crate) fn fitted(&self, y: f64) -> f64 {
        let (small, capital) = (self.drawn_small - self.small, self.drawn_capital - self.capital);
        // Where the two are too close for it, the capitals' move starts at their own height.
        let level = self.capital - self.kept;
        let stops = [
            (self.kept, 0.0),
            (self.small, small),
            (if level > self.small { level } else { self.capital }, capital),
            (self.capital, capital),
            // Past where the capitals are drawn, so that what is higher stays higher.
            (self.top.max(self.capital.max(self.drawn_capital) + self.kept), 0.0),
        ];
        let Some(next) = stops.iter().position(|&(at, _)| y < at) else { return y };
        if next == 0 {
            return y;
        }
        let ((from, a), (to, b)) = (stops[next - 1], stops[next]);
        y + a + (b - a) * (y - from) / (to - from)
    }
}

/// The heights small letters and capitals designed `small` and `capital` pixels tall are drawn at,
/// at a size of `px` pixels. Small letters take a whole number of pixels, sooner the next one up
/// than the nearest; the capitals follow only while their distance to the small letters stays
/// close to the designed one. The limits are what separated the measured cases.
pub(crate) fn whole_heights(small: f64, capital: f64, px: f64) -> (f64, f64) {
    let near = |v: f64| (v + 0.5).floor();
    // Heights round up from 0.5 less about 3% of the size.
    let (up, nearest, capital_up) = (near(small + 0.0304 * px), near(small), near(capital + 0.0272 * px));
    let apart = capital - small;
    let keeps_apart =
        |s: f64, c: f64, less: f64| c - s >= 1.0 && apart - (c - s) <= 0.0233 * px + 0.057 - less && (c - s) - apart <= 0.0386 * px - 0.07;
    if up == nearest {
        return (up, if keeps_apart(up, capital_up, 0.0) { capital_up } else { capital });
    }
    let barely = small - nearest < 0.225 + 1.115 / px;
    if barely && keeps_apart(nearest, near(capital), 0.0153 * px) {
        return (nearest, near(capital));
    }
    if keeps_apart(up, capital_up, 0.0) {
        return (up, capital_up);
    }
    // Small letters aren't taller than the capitals.
    (if barely || up > capital { nearest } else { up }, capital)
}

/// `p` with every point moved by `f`.
fn moved(p: &BezPath, f: impl Fn(Point) -> Point) -> BezPath {
    p.elements()
        .iter()
        .map(|e| match *e {
            PathEl::MoveTo(a) => PathEl::MoveTo(f(a)),
            PathEl::LineTo(a) => PathEl::LineTo(f(a)),
            PathEl::QuadTo(a, b) => PathEl::QuadTo(f(a), f(b)),
            PathEl::CurveTo(a, b, c) => PathEl::CurveTo(f(a), f(b), f(c)),
            PathEl::ClosePath => PathEl::ClosePath,
        })
        .collect()
}

/// `p` with its quadratic curves cut in half until every chord is within [`CHORD_OFF`]. Cubic
/// curves (fonts with PostScript outlines) stay.
fn chords(p: &BezPath) -> BezPath {
    let mut out = BezPath::new();
    let mut from = Point::ZERO;
    for e in p.elements() {
        match *e {
            PathEl::QuadTo(c, to) => {
                let (mut n, mut off) = (1, (from.x - 2.0 * c.x + to.x).abs().max((from.y - 2.0 * c.y + to.y).abs()) / 4.0);
                while off > CHORD_OFF && n < MAX_CHORDS {
                    (n, off) = (n * 2, off / 4.0);
                }
                let q = QuadBez::new(from, c, to);
                (1..n).for_each(|i| out.line_to(q.eval(f64::from(i) / f64::from(n))));
                out.line_to(to);
                from = to;
            }
            other => {
                out.push(other);
                if let PathEl::MoveTo(p) | PathEl::LineTo(p) | PathEl::CurveTo(_, _, p) = other {
                    from = p;
                }
            }
        }
    }
    out
}
