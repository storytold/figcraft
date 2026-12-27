//! Gradients as the system's graphics (Core Graphics into an 8-bit bitmap) draw them, for pages it
//! draws ([`figcraft_doc::Document::system_drawing`]). It works the colours out ahead, in a table as
//! long as the gradient, takes the nearest entry for each pixel and spreads what the 8 bits can't
//! hold over the neighbouring pixels by a fixed 16 × 16 pattern. All measured on what the public
//! framework draws from gradients made for it: lengths, directions, stops and alphas.

use figcraft_color::{Color, ColorStop, Gradient, GradientKind};
use figcraft_geom::{Affine, Point};
use tiny_skia::{IntRect, Pixmap};

/// The order in which the pixels of a 16 × 16 tile take the higher of two levels as a colour goes
/// from one to the other: 255 first.
#[rustfmt::skip]
const PATTERN: [u8; 256] = [
    244, 188, 16, 150, 107, 199, 156, 243, 118, 176, 46, 154, 202, 7, 136, 216,
    158, 64, 132, 249, 217, 72, 27, 135, 3, 98, 237, 110, 38, 180, 104, 78,
    42, 206, 92, 51, 5, 184, 112, 229, 205, 53, 144, 220, 84, 254, 196, 28,
    114, 172, 226, 121, 164, 79, 61, 171, 31, 191, 74, 22, 168, 60, 148, 234,
    139, 13, 99, 197, 21, 142, 253, 125, 88, 159, 248, 128, 210, 120, 11, 90,
    69, 247, 36, 151, 238, 45, 209, 8, 231, 101, 17, 65, 177, 33, 224, 185,
    201, 161, 213, 57, 85, 179, 109, 187, 41, 149, 198, 93, 239, 106, 155, 47,
    19, 75, 117, 1, 134, 223, 67, 137, 77, 215, 49, 165, 4, 81, 251, 131,
    97, 175, 235, 189, 105, 25, 167, 241, 12, 119, 227, 113, 143, 193, 55, 218,
    29, 145, 62, 37, 203, 255, 52, 153, 32, 181, 59, 23, 207, 39, 126, 182,
    89, 240, 122, 160, 83, 129, 211, 95, 195, 133, 87, 245, 170, 71, 232, 15,
    204, 44, 221, 10, 183, 30, 73, 111, 233, 0, 157, 103, 9, 138, 108, 152,
    166, 102, 68, 115, 246, 147, 225, 173, 43, 63, 200, 222, 76, 190, 50, 252,
    2, 194, 140, 208, 58, 6, 100, 18, 141, 250, 123, 26, 162, 34, 214, 86,
    54, 230, 24, 82, 169, 127, 192, 219, 163, 80, 186, 94, 242, 116, 174, 146,
    124, 96, 178, 40, 236, 48, 91, 35, 66, 212, 14, 130, 56, 228, 70, 20,
];

/// The longest table, for gradients of any length.
const MAX_TABLE: usize = 1 << 16;

/// The length the table is made for at least, in pixels. The framework makes one as short as the
/// gradient; the exports of an app that draws with it show this one however short theirs are.
const SHORTEST: f64 = 1024.0;

/// The entries of the table for a gradient `length` pixels long.
fn entries(length: f64) -> usize {
    let length = length.max(SHORTEST);
    ((((length - 1e-9).ceil() + 2.0) / 16.0).ceil() * 16.0 - 2.0).clamp(14.0, MAX_TABLE as f64) as usize
}

/// How a row of pixels steps through [`PATTERN`]'s columns.
#[derive(Clone, Copy)]
enum Walk {
    /// Pixel by pixel.
    Each,
    /// Two pixels a column, but for the first.
    Pairs,
    /// Where all of a row has one colour: four pixels at a time.
    Fours,
}

impl Walk {
    fn column(self, x: usize) -> usize {
        match self {
            Walk::Each => x % 16,
            Walk::Pairs => x.div_ceil(2) % 16,
            Walk::Fours => (x / 4 + (x & 1) + (x >> 1 & 1)) % 16,
        }
    }
}

/// The colour of `stops` (in order) at `t`.
fn color_at(stops: &[ColorStop], t: f64) -> [f64; 4] {
    let of = |c: Color| [c.r, c.g, c.b, c.a].map(f64::from);
    let after = stops.partition_point(|s| f64::from(s.position) <= t);
    match (after.checked_sub(1).and_then(|i| stops.get(i)), stops.get(after)) {
        (Some(a), Some(b)) => {
            let (from, to) = (f64::from(a.position), f64::from(b.position));
            let k = if to > from { (t - from) / (to - from) } else { 0.0 };
            let (a, b) = (of(a.color), of(b.color));
            std::array::from_fn(|i| a[i] + (b[i] - a[i]) * k)
        }
        (Some(s), None) | (None, Some(s)) => of(s.color),
        (None, None) => [0.0; 4],
    }
}

/// `c` premultiplied, in levels.
fn levels([r, g, b, a]: [f64; 4]) -> [f64; 4] {
    [r * a, g * a, b * a, a].map(|v| v.clamp(0.0, 1.0) * 255.0)
}

/// Gradient `g` of a `w` × `h` box at `opacity`, drawn by `xf` (local → device): its pixels in `area`.
/// The pattern starts from `corner`, wherever `area` does. `None` for the kinds and shapes that aren't known: an angular
/// or diamond gradient, and one that a layer or its handles skew or stretch.
pub(crate) fn system(g: &Gradient, (w, h): (f64, f64), opacity: f32, xf: Affine, area: IntRect, corner: (i32, i32)) -> Option<Pixmap> {
    let at = |p: (f64, f64)| xf * Point::new(p.0 * w, p.1 * h);
    let (from, to, side) = (at(g.from), at(g.to), at(g.width));
    let (along, across) = (to - from, side - from);
    let length = along.hypot();
    let square = along.dot(across).abs() <= 1e-4 * length * across.hypot();
    let even = (across.hypot() - length).abs() <= 1e-4 * length;
    let known = match g.kind {
        GradientKind::Linear => square && across.hypot() > 1e-6,
        GradientKind::Radial => square && even,
        _ => false,
    };
    if !known || !length.is_finite() || length < 1e-6 {
        return None;
    }
    let stops = g.sorted_stops();
    let n = entries(length);
    let color = |t: f64| {
        let mut c = color_at(&stops, t);
        c[3] *= f64::from(opacity);
        levels(c)
    };
    let table: Vec<[f64; 4]> = (0..n).map(|k| color((k as f64 + 0.5) / n as f64)).collect();
    let (first, last) = (color(0.0), color(1.0));
    let radial = g.kind == GradientKind::Radial;
    let past = |at: i32, from: i32| at.saturating_sub(from).max(0) as usize;
    let (left_of, above) = (past(area.x(), corner.0), past(area.y(), corner.1));
    // How far short of an entry's start its colour already shows: the framework's own rounding.
    let short = if radial { 2.5e-3 } else { 1e-4 };
    let mut out = Pixmap::new(area.width(), area.height())?;
    let (width, top, left) = (area.width() as usize, f64::from(area.y()), f64::from(area.x()));
    for (y, row) in out.data_mut().as_chunks_mut::<4>().0.chunks_exact_mut(width).enumerate() {
        let py = top + y as f64 + 0.5;
        let walk = match g.kind {
            GradientKind::Radial if (py - from.y).abs() > length => Walk::Fours,
            GradientKind::Radial => Walk::Pairs,
            _ if along.x.abs() < 1e-9 => Walk::Fours,
            _ => Walk::Each,
        };
        for (x, px) in row.iter_mut().enumerate() {
            let p = Point::new(left + x as f64 + 0.5, py) - from;
            let t = if radial { p.hypot() / length } else { p.dot(along) / (length * length) };
            let c = if t <= 0.0 {
                &first
            } else if t > 1.0 {
                &last
            } else {
                table.get(((t * n as f64 - short).max(0.0) as usize).min(n - 1)).unwrap_or(&last)
            };
            let up = PATTERN.get((y + above) % 16 * 16 + walk.column(x + left_of)).map_or(0.5, |v| (f64::from(*v) + 0.5) / 256.0);
            let c = c.map(|v| (v + up) as u8);
            *px = [c[0].min(c[3]), c[1].min(c[3]), c[2].min(c[3]), c[3]];
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use figcraft_color::Paint;
    use figcraft_doc::{Document, NodeKind};

    /// Black to white over the 64 pixels of a box 32 high, from side to side or `down` it, on a page
    /// drawn as the `system` draws or not: the levels of its pixels.
    fn ramp(system: bool, down: bool) -> Vec<u8> {
        let mut d = Document::new("gradient");
        let page = d.first_page().unwrap();
        if let NodeKind::Page { system_drawing, .. } = &mut d.get_mut(page).unwrap().kind {
            *system_drawing = system;
        }
        let mut g = Gradient::default_for(GradientKind::Linear, Color::BLACK);
        g.stops = [(0.0, Color::BLACK), (1.0, Color::WHITE)].map(|(position, color)| ColorStop { position, color }).into();
        (g.from, g.to, g.width) = if down { ((0.5, 0.0), (0.5, 1.0), (1.5, 0.0)) } else { ((0.0, 0.5), (1.0, 0.5), (0.0, 1.5)) };
        let id = d.create(page, NodeKind::Rectangle, "R", 0.0, 0.0, 64.0, 64.0).unwrap();
        d.get_mut(id).unwrap().fills = vec![Paint { kind: figcraft_color::PaintKind::Gradient(g), ..Paint::solid(Color::BLACK) }];
        let view = crate::View { origin: (0.0, 0.0), scale: 1.0, width: 64, height: 64 };
        let pix = crate::render_view(&d, page, &view, &crate::Options { lod: false, ..Default::default() }).unwrap();
        pix.pixels().iter().map(|p| p.red()).collect()
    }

    #[test]
    fn the_table_is_a_little_longer_than_the_gradient() {
        assert_eq!([1.0, 300.0, 1024.0].map(entries), [1038; 3]);
        assert_eq!([1030.0, 1038.0, 1038.5, 2000.0].map(entries), [1038, 1038, 1054, 2014]);
    }

    /// Each pixel is at one of the two levels round its colour, and across a tile of the pattern they
    /// come to the colour itself.
    #[test]
    fn what_eight_bits_cannot_hold_is_spread_over_the_pixels() {
        for down in [false, true] {
            let px = ramp(true, down);
            for at in 0..64 {
                let line: Vec<f64> = (0..64).map(|i| f64::from(px[if down { at * 64 + i } else { i * 64 + at }])).collect();
                let want = (at as f64 + 0.5) / 64.0 * 255.0;
                assert!(line.iter().all(|v| (v - want).abs() < 1.2), "{at}: {want}, {line:?}");
                let mean = line.iter().sum::<f64>() / 64.0;
                assert!((mean - want).abs() < 0.5, "{at}: {mean}, not {want}");
            }
            assert!((0..64).any(|at| px[at * 64] != px[at * 64 + 1] || px[at] != px[64 + at]));
        }
        // Elsewhere all pixels at one place along it are alike.
        assert!(ramp(false, false).chunks(64).all(|r| r == &ramp(false, false)[..64]));
    }

    /// The first rows of the pattern, as black to white over 256 pixels shows them at mid grey.
    #[test]
    fn the_pattern_starts_at_the_layers_corner() {
        let g = Gradient::default_for(GradientKind::Linear, Color::new(0.5, 0.5, 0.5, 1.0));
        let g = Gradient {
            stops: vec![ColorStop { position: 0.0, color: Color::new(0.5, 0.5, 0.5, 1.0) }],
            from: (0.0, 0.5),
            to: (1.0, 0.5),
            width: (0.0, 1.5),
            ..g
        };
        for corner in [0, 5] {
            let area = IntRect::from_xywh(corner, 3, 16, 16).unwrap();
            let px = system(&g, (64.0, 64.0), 1.0, Affine::IDENTITY, area, (corner, 3)).unwrap();
            let row: Vec<u8> = px.pixels()[..8].iter().map(|p| p.red()).collect();
            // A part of it has the same pixels.
            let part = IntRect::from_xywh(corner + 5, 9, 4, 4).unwrap();
            let cut = system(&g, (64.0, 64.0), 1.0, Affine::IDENTITY, part, (corner, 3)).unwrap();
            assert!((0..4).all(|y| (0..4).all(|x| cut.pixel(x, y) == px.pixel(x + 5, y + 6))));
            // 127.5: the higher level where the pattern is past its middle.
            assert_eq!(row, [128, 128, 127, 128, 127, 128, 128, 128], "from {corner}");
        }
    }

    /// An export starts the pattern where it starts, where the layer began before that; a part of a view
    /// has the pixels the whole view has there.
    #[test]
    fn exports_and_views_start_the_pattern_differently() {
        let mut d = Document::new("cut");
        let page = d.first_page().unwrap();
        if let NodeKind::Page { system_drawing, .. } = &mut d.get_mut(page).unwrap().kind {
            *system_drawing = true;
        }
        let f = d.create(page, NodeKind::Frame, "F", 0.0, 0.0, 32.0, 32.0).unwrap();
        d.get_mut(f).unwrap().fills = vec![];
        let id = d.create(f, NodeKind::Rectangle, "R", -5.0, -3.0, 64.0, 64.0).unwrap();
        let g = Gradient::default_for(GradientKind::Linear, Color::new(0.5, 0.5, 0.5, 1.0));
        let g = Gradient {
            stops: vec![ColorStop { position: 0.0, color: Color::new(0.5, 0.5, 0.5, 1.0) }],
            from: (0.0, 0.5),
            to: (1.0, 0.5),
            width: (0.0, 1.5),
            ..g
        };
        d.get_mut(id).unwrap().fills = vec![Paint { kind: figcraft_color::PaintKind::Gradient(g), ..Paint::solid(Color::BLACK) }];
        let up = |x: usize, y: usize| 127 + u8::from(PATTERN[y % 16 * 16 + x % 16] >= 128);
        let export = crate::render_node(&d, f, 1.0).unwrap();
        let view = |x: u32| {
            let v = crate::View { origin: (f64::from(x), 0.0), scale: 1.0, width: 16, height: 16 };
            crate::render_view(&d, page, &v, &crate::Options { lod: false, ..Default::default() }).unwrap()
        };
        for (x, y) in [(0_u32, 0_u32), (3, 7), (15, 9)] {
            assert_eq!(export.pixel(x, y).unwrap().red(), up(x as usize, y as usize), "{x}, {y}");
            assert_eq!(view(0).pixel(x, y).unwrap().red(), up(x as usize + 5, y as usize + 3), "{x}, {y}");
            assert_eq!(view(4).pixel(x, y).unwrap().red(), up(x as usize + 9, y as usize + 3), "{x}, {y}");
        }
    }
}
