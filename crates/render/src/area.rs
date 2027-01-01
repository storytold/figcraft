//! How much of each pixel a path covers, worked out exactly: each straight piece adds the part of a
//! pixel to its right that it bounds, signed by the way it runs. The system's graphics (Core
//! Graphics) cover pixels this way; the numbers were measured on what that public framework draws.

use tiny_skia::{Path, PathSegment, Point, Transform};

/// A straight piece of an outline in device pixels.
#[derive(Clone, Copy)]
struct Line {
    from: (f64, f64),
    to: (f64, f64),
}

/// The straight pieces of a path without curves, placed in device pixels.
pub(crate) struct Lines {
    lines: Vec<Line>,
    /// How many closed outlines they make up.
    pub outlines: usize,
    /// Whether an outline turns round more or less than once: it crosses itself then, and parts of it
    /// that run opposite ways would cancel each other out.
    pub crossed: bool,
}

/// Whether the closed outline `lines` turns round once, either way, as one that doesn't cross itself does.
fn turns_once(lines: &[Line]) -> bool {
    let ways: Vec<(f64, f64)> = lines.iter().map(|l| (l.to.0 - l.from.0, l.to.1 - l.from.1)).filter(|w| *w != (0.0, 0.0)).collect();
    let next = ways.iter().cycle().skip(1);
    let turn: f64 = ways.iter().zip(next).map(|(a, b)| (a.0 * b.1 - a.1 * b.0).atan2(a.0 * b.0 + a.1 * b.1)).sum();
    (turn.abs() / std::f64::consts::TAU - 1.0).abs() < 0.5
}

impl Lines {
    pub fn new(path: &Path, xf: Transform) -> Self {
        let place = |p: Point| {
            // A render's bands and patches place a path whole pixels apart: rounded, they agree.
            let on = |x: f32, y: f32, t: f32| {
                let at = f64::from(x) * f64::from(p.x) + f64::from(y) * f64::from(p.y) + f64::from(t);
                (at * 4096.0).round() / 4096.0
            };
            (on(xf.sx, xf.kx, xf.tx), on(xf.ky, xf.sy, xf.ty))
        };
        let mut lines = Vec::with_capacity(path.points().len());
        let mut outlines = 0;
        let (mut at, mut start) = ((0.0, 0.0), (0.0, 0.0));
        for s in path.segments() {
            match s {
                PathSegment::MoveTo(p) => {
                    // An open outline is filled as if closed.
                    lines.push(Line { from: at, to: start });
                    (at, start) = (place(p), place(p));
                    outlines += 1;
                }
                PathSegment::LineTo(p) | PathSegment::QuadTo(_, p) | PathSegment::CubicTo(_, _, p) => {
                    let to = place(p);
                    lines.push(Line { from: at, to });
                    at = to;
                }
                PathSegment::Close => {
                    lines.push(Line { from: at, to: start });
                    at = start;
                }
            }
        }
        lines.push(Line { from: at, to: start });
        let crossed = outlines == 1 && !turns_once(&lines);
        lines.retain(|l| l.from.1 != l.to.1);
        Self { lines, outlines, crossed }
    }

    /// The share of each pixel of the `w` × `h` ones from (`x`, `y`) they cover, row by row: how many
    /// times over, where outlines running the same way overlap, and less by those running the other.
    pub fn cover(&self, (x, y): (i32, i32), (w, h): (usize, usize)) -> Vec<f64> {
        // One column more than the pixels: what a piece adds right of the last goes there.
        let stride = w + 1;
        let mut sums = vec![0.0f64; stride * h];
        let (left, top) = (f64::from(x), f64::from(y));
        for l in &self.lines {
            let (way, a, b) = if l.from.1 < l.to.1 { (1.0, l.from, l.to) } else { (-1.0, l.to, l.from) };
            let slope = (b.0 - a.0) / (b.1 - a.1);
            let (first, last) = ((a.1 - top).max(0.0).floor(), (b.1 - top).min(h as f64).ceil());
            if first >= last {
                continue;
            }
            for (row, sums) in sums.chunks_exact_mut(stride).enumerate().take(last as usize).skip(first as usize) {
                let (y0, y1) = ((top + row as f64).max(a.1), (top + row as f64 + 1.0).min(b.1));
                let at = |y: f64| a.0 + (y - a.1) * slope - left;
                let (p, q) = (at(y0), at(y1));
                add(sums, p.min(q), p.max(q), (y1 - y0) * way);
            }
        }
        for row in sums.chunks_exact_mut(stride) {
            let mut sum = 0.0;
            for v in row {
                sum += *v;
                *v = sum;
            }
        }
        // Without the spare column.
        let mut at = 0;
        sums.retain(|_| {
            at += 1;
            at % stride != 0
        });
        sums
    }
}

/// Adds to a row of pixels what a piece as high as `d` (signed) that crosses it from `x0` to `x1`
/// bounds of each, as the change from the pixel before it.
fn add(row: &mut [f64], x0: f64, x1: f64, d: f64) {
    let last = row.len() as f64 - 1.0;
    // Left of the row it bounds whole pixels, right of it none.
    if x1 <= 0.0 {
        if let Some(v) = row.first_mut() {
            *v += d;
        }
        return;
    }
    if x0 >= last {
        return;
    }
    // The part of the pixels left of `x` that lies right of the piece.
    let run = x1 - x0;
    let before = |x: f64| -> f64 {
        if x <= x0 {
            0.0
        } else if x >= x1 || run <= 0.0 {
            (x - (x0 + x1) / 2.0) * d
        } else {
            (x - x0) * (x - x0) / (2.0 * run) * d
        }
    };
    let (first, end) = (x0.floor().max(0.0), x1.ceil().min(last));
    let (mut area, mut was) = (before(first), 0.0);
    let mut i = first;
    while i <= end {
        let next = before(i + 1.0);
        let share = next - area;
        if let Some(v) = row.get_mut(i as usize) {
            *v += share - was;
        }
        (area, was) = (next, share);
        i += 1.0;
    }
}

/// A share of a pixel as the system's graphics round it: to a sixteenth of a level, then down.
pub(crate) fn level(share: f64) -> u8 {
    ((share.abs() * 4096.0).round() / 16.0).min(255.0) as u8
}

/// [`level`] in an upright box, where a share that is a whole level comes out the one below it.
pub(crate) fn box_level(share: f64) -> u8 {
    (((share.abs() * 4096.0).round() - 1.0).max(0.0) / 16.0).min(255.0) as u8
}
