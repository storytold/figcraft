//! Edges as the system's own graphics draw them, on pages that come from an app that draws with it
//! ([`Document::system_drawing`](figcraft_doc::Document::system_drawing)). tiny-skia works a path's
//! edges out in quarters of a pixel, both ways: a straight edge a third of the way into a pixel
//! covers a quarter or a half of it, and a small icon's curves come out uneven. Such a page's exports
//! fill small paths at [`FINER`] times the size and average that, so an edge lands within a
//! sixteenth, and draw curves as the system does ([`crate::system_curves`]).

use crate::system_curves::chords;
use tiny_skia::{FillRule, Mask, Paint, PathBuilder, Pixmap, PixmapPaint, Rect, Transform};

/// How many times finer than tiny-skia's own quarters outlines that may overlap are drawn, each way,
/// to see where they do.
const FINER: u32 = 4;
/// How far (of 255) the exact cover may be from that before it counts as an overlap.
const OVERLAP: u8 = 24;
/// The most device pixels drawn finer at once: a larger path goes by bands of rows.
const BAND_PIXELS: f32 = 512.0 * 512.0;
/// The largest path (device pixels it takes up) whose edges are drawn finer: anything up to a page of
/// text. A larger one keeps tiny-skia's edges, so a render of huge shapes takes no longer.
const MAX_PIXELS: f32 = 2048.0 * 2048.0;

/// Fills `path` as [`Pixmap::fill_path`] does; `system`: with curves as the straight pieces of
/// [`chords`], and finer edges where it is small enough. Which paths are goes by the path alone, so a
/// band or patch of a render draws them as the whole does.
pub(crate) fn fill(pix: &mut Pixmap, path: &tiny_skia::Path, paint: &Paint, rule: FillRule, xf: Transform, system: bool) {
    if !system {
        return pix.fill_path(path, paint, rule, xf, None);
    }
    let pieces = chords(path, xf);
    let path = pieces.as_ref().unwrap_or(path);
    if fill_finer(pix, path, paint, rule, xf).is_none() {
        pix.fill_path(path, paint, rule, xf, None);
    }
}

/// Fills the empty `mask` with `path`'s coverage, its edges as [`fill`] draws them.
pub(crate) fn clip(mask: &mut Mask, path: &tiny_skia::Path, rule: FillRule, xf: Transform, system: bool) {
    if !system {
        return mask.fill_path(path, rule, true, xf);
    }
    let pieces = chords(path, xf);
    let path = pieces.as_ref().unwrap_or(path);
    let size = (mask.width() as i32, mask.height() as i32);
    let drawn = finer(path, rule, xf, size, |edges, (x, y)| {
        let (w, into) = (mask.width() as usize, mask.data_mut());
        for (row, y) in edges.data().chunks_exact(edges.width() as usize).zip(y..) {
            for (v, x) in row.iter().zip(x..) {
                if (0..size.0).contains(&x)
                    && (0..size.1).contains(&y)
                    && let Some(o) = into.get_mut(y as usize * w + x as usize)
                {
                    *o = *v;
                }
            }
        }
        Some(())
    });
    if drawn.is_none() {
        mask.fill_path(path, rule, true, xf);
    }
}

/// [`fill`] with finer edges, or `None` (nothing drawn) for a path that keeps tiny-skia's.
fn fill_finer(pix: &mut Pixmap, path: &tiny_skia::Path, paint: &Paint, rule: FillRule, xf: Transform) -> Option<()> {
    use tiny_skia::BlendMode as B;
    // The paint alone, already cut to the edges, gives the same by these: what they give goes from
    // the backdrop to the blend in step with the paint's coverage. Clearing is taking it out.
    let onto = match paint.blend_mode {
        b @ (B::SourceOver
        | B::Plus
        | B::Multiply
        | B::Screen
        | B::Overlay
        | B::Darken
        | B::Lighten
        | B::ColorDodge
        | B::ColorBurn
        | B::HardLight
        | B::SoftLight
        | B::Difference
        | B::Exclusion
        | B::Hue
        | B::Saturation
        | B::Color
        | B::Luminosity) => b,
        B::Clear => B::DestinationOut,
        _ => return None,
    };
    if !paint.anti_alias {
        return None;
    }
    let size = (pix.width() as i32, pix.height() as i32);
    finer(path, rule, xf, size, |edges, at| paint_through(pix, &edges, at, paint, onto, xf))
}

/// Fills what `edges` cover, its top-left at `at`, with `paint`, `onto` what is there; the paint is
/// placed by `xf`.
fn paint_through(pix: &mut Pixmap, edges: &Mask, at: (i32, i32), paint: &Paint, onto: tiny_skia::BlendMode, xf: Transform) -> Option<()> {
    let (x, y) = at;
    if let tiny_skia::Shader::SolidColor(color) = &paint.shader
        && crate::levels::fill(pix, at, edges, *color, onto)
    {
        return Some(());
    }
    let mut alone = Pixmap::new(edges.width(), edges.height())?;
    let mut paint = Paint { blend_mode: tiny_skia::BlendMode::SourceOver, ..paint.clone() };
    paint.shader.transform(xf.post_translate(-(x as f32), -(y as f32)));
    let all = PathBuilder::from_rect(Rect::from_xywh(0.0, 0.0, edges.width() as f32, edges.height() as f32)?);
    alone.fill_path(&all, &paint, FillRule::Winding, Transform::identity(), None);
    crate::levels::cut(&mut alone, edges);
    if crate::levels::onto(pix, at, &alone, 1.0, onto) {
        return Some(());
    }
    let over = PixmapPaint { blend_mode: onto, ..Default::default() };
    pix.draw_pixmap(x, y, alone.as_ref(), &over, Transform::identity(), None);
    Some(())
}

/// Gives `draw` the finer coverage of `path` round where it lies on a `size` image, and where that
/// is: a band of rows at a time, none that lie off the image. `None` for a path that keeps
/// tiny-skia's edges, with nothing drawn.
fn finer(
    path: &tiny_skia::Path,
    rule: FillRule,
    xf: Transform,
    size: (i32, i32),
    mut draw: impl FnMut(Mask, (i32, i32)) -> Option<()>,
) -> Option<()> {
    if on_pixels(path, xf) {
        // A box of whole pixels covers each it takes in.
        let b = path.bounds().transform(xf)?;
        let (x0, x1) = (b.left().round().max(0.0) as i32, b.right().round().min(size.0 as f32) as i32);
        let (y0, y1) = (b.top().round().max(0.0) as i32, b.bottom().round().min(size.1 as f32) as i32);
        if x1 <= x0 || y1 <= y0 {
            return Some(());
        }
        let rows = (BAND_PIXELS as i32 / (x1 - x0)).max(1);
        for top in (y0..y1).step_by(rows as usize) {
            let mut edges = Mask::new((x1 - x0) as u32, rows.min(y1 - top) as u32)?;
            edges.data_mut().fill(255);
            draw(edges, (x0, top))?;
        }
        return Some(());
    }
    let b = path.bounds().transform(xf)?;
    // Whole pixels, with one to spare: the finer copy's rounding stays inside.
    let (x0, y0) = (b.left().floor() - 1.0, b.top().floor() - 1.0);
    let (w, h) = (b.right().ceil() + 1.0 - x0, b.bottom().ceil() + 1.0 - y0);
    if !(x0.abs() < 1e6 && y0.abs() < 1e6 && w * h <= MAX_PIXELS) {
        return None;
    }
    let (x, y, w, h) = (x0 as i32, y0 as i32, w as u32, h as u32);
    if x >= size.0 || x + w as i32 <= 0 {
        return Some(());
    }
    let lines = crate::area::Lines::new(path, xf);
    let plain = is_box(path, xf);
    let rows = ((BAND_PIXELS / w as f32) as u32).max(1);
    for top in (0..h).step_by(rows as usize) {
        let (at, h) = (y + top as i32, rows.min(h - top));
        if at >= size.1 || at + h as i32 <= 0 {
            continue;
        }
        let mut edges = Mask::new(w, h)?;
        let cover = lines.cover((x, at), (w as usize, h as usize));
        for (o, c) in edges.data_mut().iter_mut().zip(&cover) {
            *o = if plain { crate::area::box_level(*c) } else { crate::area::level(*c) };
        }
        // Outlines that overlap, or cross themselves, cover a pixel no more than once, and a hole in one is a hole.
        if lines.outlines > 1 || lines.crossed || cover.iter().any(|c| c.abs() > 1.0 + 1e-6) {
            let mut fine = Mask::new(w * FINER, h * FINER)?;
            fine.fill_path(path, rule, true, xf.post_translate(-x0, -(at as f32)).post_scale(FINER as f32, FINER as f32));
            let mut once = Mask::new(w, h)?;
            average(&fine, &mut once);
            for (o, v) in edges.data_mut().iter_mut().zip(once.data()) {
                if o.abs_diff(*v) > OVERLAP {
                    *o = *v;
                }
            }
        }
        draw(edges, (x, at))?;
    }
    Some(())
}

/// Whether `path` is a box whose sides fall on whole pixels: it has no edge to draw finer.
fn on_pixels(path: &tiny_skia::Path, xf: Transform) -> bool {
    let whole = |v: f32| (v - v.round()).abs() < 1e-3;
    path.bounds().transform(xf).is_some_and(|b| [b.left(), b.top(), b.right(), b.bottom()].into_iter().all(whole)) && is_box(path, xf)
}

/// Whether `path` is an upright box.
fn is_box(path: &tiny_skia::Path, xf: Transform) -> bool {
    path.verbs().len() <= 5
        && !xf.has_skew()
        && path.points().iter().all(|p| {
            let b = path.bounds();
            (p.x == b.left() || p.x == b.right()) && (p.y == b.top() || p.y == b.bottom())
        })
        // All four corners: one that goes back the way it came holds nothing.
        && [(false, false), (true, false), (true, true), (false, true)].iter().all(|(right, low)| {
            let b = path.bounds();
            let corner = (if *right { b.right() } else { b.left() }, if *low { b.bottom() } else { b.top() });
            path.points().iter().any(|p| (p.x, p.y) == corner)
        })
        // Each side along one of the box's: a triangle has corners of it too.
        && path.points().iter().zip(path.points().iter().cycle().skip(1)).all(|(a, b)| a.x == b.x || a.y == b.y)
}

/// Each pixel of `to` as the mean of its [`FINER`] × [`FINER`] pixels of `from`.
fn average(from: &Mask, to: &mut Mask) {
    let (k, w) = (FINER as usize, to.width() as usize);
    let mut sums = vec![0u32; w];
    for (rows, out) in from.data().chunks_exact(w * k * k).zip(to.data_mut().chunks_exact_mut(w)) {
        sums.fill(0);
        for row in rows.chunks_exact(w * k) {
            for (sum, cells) in sums.iter_mut().zip(row.chunks_exact(k)) {
                *sum += cells.iter().map(|c| u32::from(*c)).sum::<u32>();
            }
        }
        let all = FINER * FINER;
        for (o, sum) in out.iter_mut().zip(&sums) {
            *o = ((sum + all / 2) / all) as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn black() -> Paint<'static> {
        Paint { anti_alias: true, ..Paint::default() }
    }

    fn slab(x0: f32, x1: f32) -> tiny_skia::Path {
        PathBuilder::from_rect(Rect::from_ltrb(x0, 2.0, x1, 18.0).unwrap())
    }

    #[test]
    fn an_edge_covers_its_share_of_a_pixel() {
        for part in [0.1f32, 0.3, 0.45, 0.6, 0.85] {
            let mut pix = Pixmap::new(20, 20).unwrap();
            fill(&mut pix, &slab(4.0, 10.0 + part), &black(), FillRule::Winding, Transform::identity(), true);
            let got = f32::from(pix.pixel(10, 10).unwrap().alpha()) / 255.0;
            assert!((got - part).abs() <= 1.0 / 32.0 + 0.01, "{part}: {got}");
            assert_eq!([3, 4, 9, 11].map(|x| pix.pixel(x, 10).unwrap().alpha()), [0, 255, 255, 0]);
        }
    }

    /// A path along the sides of a box and back the same way holds nothing.
    #[test]
    fn a_path_back_the_way_it_came_is_no_box() {
        let mut pb = PathBuilder::new();
        pb.move_to(1.0, 1.0);
        pb.line_to(4.0, 1.0);
        pb.line_to(4.0, 4.0);
        pb.line_to(4.0, 1.0);
        pb.close();
        let mut pix = Pixmap::new(6, 6).unwrap();
        fill(&mut pix, &pb.finish().unwrap(), &black(), FillRule::Winding, Transform::identity(), true);
        assert!(pix.data().iter().all(|v| *v == 0));
    }

    /// Two lobes of one outline that run opposite ways, within one pixel: each covers a quarter of it.
    #[test]
    fn an_outline_that_crosses_itself_covers_both_its_lobes() {
        let mut pb = PathBuilder::new();
        pb.move_to(2.0, 2.0);
        pb.line_to(3.0, 3.0);
        pb.line_to(2.0, 3.0);
        pb.line_to(3.0, 2.0);
        pb.close();
        let path = pb.finish().unwrap();
        for rule in [FillRule::Winding, FillRule::EvenOdd] {
            let mut pix = Pixmap::new(6, 6).unwrap();
            fill(&mut pix, &path, &black(), rule, Transform::identity(), true);
            let got = pix.pixel(2, 2).unwrap().alpha();
            assert!(got.abs_diff(128) < 20, "{rule:?}: {got}");
        }
    }

    /// Three corners of a box on whole pixels are no box: the slanted side has edges.
    #[test]
    fn a_triangle_on_whole_pixels_has_an_edge() {
        let mut pb = PathBuilder::new();
        pb.move_to(2.0, 2.0);
        pb.line_to(9.0, 2.0);
        pb.line_to(2.0, 5.0);
        pb.close();
        let path = pb.finish().unwrap();
        let mut pix = Pixmap::new(12, 8).unwrap();
        fill(&mut pix, &path, &black(), FillRule::Winding, Transform::identity(), true);
        // The side runs from 9 to 2 as it goes from 2 to 5 down.
        for y in 2..5u32 {
            let ink: f32 = (0..12).map(|x| f32::from(pix.pixel(x, y).unwrap().alpha()) / 255.0).sum();
            let want = 7.0 - 7.0 * (y as f32 - 1.5) / 3.0;
            assert!((ink - want).abs() < 0.05, "row {y}: {ink}, not {want}");
        }
        assert!(on_pixels(&slab(4.0, 10.0), Transform::identity()));
    }

    /// Whatever a paint blends by, a side covering part of a pixel takes it that part of the way.
    #[test]
    fn an_edge_covers_its_share_whatever_the_blend() {
        use tiny_skia::{BlendMode, Color};
        let (part, back) = (0.3, Color::from_rgba8(180, 120, 60, 255));
        for blend_mode in [
            BlendMode::Multiply,
            BlendMode::Screen,
            BlendMode::Overlay,
            BlendMode::Darken,
            BlendMode::Lighten,
            BlendMode::ColorDodge,
            BlendMode::ColorBurn,
            BlendMode::HardLight,
            BlendMode::SoftLight,
            BlendMode::Difference,
            BlendMode::Exclusion,
            BlendMode::Hue,
            BlendMode::Saturation,
            BlendMode::Color,
            BlendMode::Luminosity,
        ] {
            let mut pix = Pixmap::new(20, 20).unwrap();
            pix.fill(back);
            let mut paint = Paint { blend_mode, ..black() };
            paint.set_color_rgba8(90, 200, 240, 255);
            fill(&mut pix, &slab(4.0, 10.0 + part), &paint, FillRule::Winding, Transform::identity(), true);
            let at = |x: u32| pix.pixel(x, 10).map(|p| [p.red(), p.green(), p.blue()].map(f32::from)).unwrap();
            for ((under, all), edge) in at(15).into_iter().zip(at(7)).zip(at(10)) {
                let want = under + (all - under) * part;
                assert!((edge - want).abs() <= 1.5 + (all - under).abs() * 0.04, "{blend_mode:?}: {edge}, not {want} ({under} to {all})");
            }
        }
    }

    /// Wherever a render is cut, the same path draws the same pixels.
    #[test]
    fn a_cut_render_draws_the_same_edges() {
        let mut pb = PathBuilder::new();
        pb.push_circle(30.3, 30.7, 17.4);
        let path = pb.finish().unwrap();
        let mut whole = Pixmap::new(64, 64).unwrap();
        fill(&mut whole, &path, &black(), FillRule::Winding, Transform::identity(), true);
        let mut cut = Pixmap::new(20, 64).unwrap();
        fill(&mut cut, &path, &black(), FillRule::Winding, Transform::from_translate(-25.0, 0.0), true);
        for (x, y) in (0..64).flat_map(|y| (0..20).map(move |x| (x, y))) {
            assert_eq!(cut.pixel(x, y), whole.pixel(x + 25, y), "({x}, {y})");
        }
    }

    #[test]
    fn a_gradient_stays_where_it_was() {
        use tiny_skia::{Color, GradientStop, LinearGradient, Point, SpreadMode};
        let shader = || {
            let stops = vec![GradientStop::new(0.0, Color::BLACK), GradientStop::new(1.0, Color::WHITE)];
            LinearGradient::new(Point::from_xy(0.0, 0.0), Point::from_xy(10.0, 0.0), stops, SpreadMode::Pad, Transform::identity()).unwrap()
        };
        let xf = Transform::from_row(4.0, 0.0, 0.0, 1.0, 11.0, 0.0);
        let path = slab(0.1, 9.9);
        let (mut a, mut b) = (Pixmap::new(64, 20).unwrap(), Pixmap::new(64, 20).unwrap());
        fill(&mut a, &path, &Paint { shader: shader(), ..black() }, FillRule::Winding, xf, true);
        b.fill_path(&path, &Paint { shader: shader(), ..black() }, FillRule::Winding, xf, None);
        for x in 13..49 {
            assert!(a.pixel(x, 10).unwrap().red().abs_diff(b.pixel(x, 10).unwrap().red()) <= 1, "{x}");
        }
    }

    #[test]
    fn far_huge_and_odd_paths_are_safe() {
        let mut pix = Pixmap::new(20, 20).unwrap();
        let before = pix.clone();
        for xf in [Transform::from_translate(1e9, 0.0), Transform::from_translate(500.0, 0.0), Transform::from_scale(1e-9, 1e-9)] {
            fill(&mut pix, &slab(4.2, 10.3), &black(), FillRule::Winding, xf, true);
        }
        assert!(pix.data() == before.data());
        fill(&mut pix, &slab(4.2, 10.3), &black(), FillRule::Winding, Transform::from_scale(1e5, 1e5), true);
        fill(&mut pix, &slab(4.2, 10.3), &black(), FillRule::Winding, Transform::from_scale(f32::NAN, 1.0), true);
    }
}
