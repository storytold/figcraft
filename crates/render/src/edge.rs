//! A layer's surface cut by its edge once. Glass, fills and inner shadows all end at the same
//! outline; antialiased one by one, a pixel the outline half covers takes half of each on top of
//! the others, and comes out darker (or lighter) than either side of the edge. Here they are drawn
//! past the edge at full strength, and the outline then cuts what they come to.

use figcraft_geom::{Affine, BezPath, Shape};
use tiny_skia::{FillRule, IntRect, Mask, MaskType, Paint, Path, PathBuilder, Pixmap, PixmapPaint, Rect, Transform};

use crate::draw::ts_transform;

/// Draws a layer's inner shadows onto a pixmap that has the layer's origin at the given place,
/// `uncut` or each within the layer's shape.
pub(crate) type Inner<'a> = &'a dyn Fn(&mut Pixmap, (i32, i32), bool);

/// A layer's backdrop effects (from the layer's origin): at full strength all over with the
/// coverage of the shape to cut them by, or already cut with none.
pub(crate) type Back<'a> = (&'a Pixmap, Option<&'a Pixmap>);

/// Draws what a frame clips onto a pixmap (placed by the transform) that started as the pixels at
/// the given place of the one below, and goes back there through the mask.
pub(crate) type Contents<'a> = &'a dyn Fn(&mut Pixmap, Affine, &Pixmap, (i32, i32), &Mask);

/// What a layer paints besides its fills, within the same outline.
#[derive(Clone, Copy, Default)]
pub(crate) struct Surface<'a> {
    /// The layer's backdrop effects, under the fills.
    pub back: Option<Back<'a>>,
    /// Its inner shadows, over the fills.
    pub inner: Option<Inner<'a>>,
    /// What it clips, over all that, where the outline cuts it with the rest.
    pub contents: Option<Contents<'a>>,
    /// Cut each inner shadow by the outline on its own, over what the outline left of the fills, as
    /// the system's graphics do: along the edge their alphas add up.
    pub apart: bool,
}

impl Surface<'_> {
    /// Whether there is more than the fills to cut by the outline.
    pub fn shares_edge(&self) -> bool {
        self.back.is_some_and(|(_, cover)| cover.is_some()) || self.inner.is_some() || self.contents.is_some()
    }

    /// The backdrop effects alone, cut by the shape, onto the layer's empty pixmap.
    pub fn draw_back(&self, pix: &mut Pixmap) {
        if let Some(b) = self.back {
            lay_under(pix, b);
        }
    }

    /// The inner shadows, each cut by the shape.
    pub fn draw_inner(&self, pix: &mut Pixmap) {
        if let Some(f) = self.inner {
            f(pix, (0, 0), false);
        }
    }

    /// Draw the backdrop effects, `fills`, inner shadows and contents onto `pix`, cut together by `path`
    /// (by `rule`, placed by `xf`). `fills` paints the path it is given, which covers all of the
    /// pixmap it draws into, placed by the transform. False, with nothing drawn, when it can't
    /// (past the layer budget). `system`: the edge is as the system's graphics draw it
    /// ([`crate::fine_edges`]).
    pub fn draw_cut(
        &self,
        pix: &mut Pixmap,
        (path, rule): (&BezPath, FillRule),
        xf: Affine,
        system: bool,
        fills: impl Fn(&mut Pixmap, &Path, Affine),
    ) -> bool {
        let Some((edge, area)) = placed(pix, path, xf, system) else { return true };
        let Some(cover) = covered(&edge, rule, area, system) else { return false };
        let (x, y) = (area.x(), area.y());
        let paint = |drawn: &mut Pixmap, everywhere: &Path, at: Affine| {
            if let Some((b, _)) = self.back {
                drawn.draw_pixmap(-x, -y, b.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
            }
            fills(drawn, everywhere, at);
        };
        let clip = || Mask::from_pixmap(cover.as_ref(), MaskType::Alpha);
        let Some(inner) = self.inner.filter(|_| self.apart) else {
            return through(pix, &cover, (x, y), xf, |below, drawn, everywhere, at| {
                paint(drawn, everywhere, at);
                if let Some(f) = self.inner {
                    f(drawn, (-x, -y), true);
                }
                if let Some(f) = self.contents {
                    f(drawn, at, below, (x, y), &clip());
                }
            });
        };
        // What the frame clips is cut with the fills, whatever the shadows left along the edge.
        let (mut before, mut held) = (None, None);
        if self.contents.is_some() {
            held = crate::layer_budget::Held::take(area.width(), area.height(), 4);
            before = held.as_ref().and_then(|_| copy(pix, area));
            if before.is_none() {
                return false;
            }
        }
        if !through(pix, &cover, (x, y), xf, |_, drawn, everywhere, at| paint(drawn, everywhere, at)) {
            return false;
        }
        inner(pix, (0, 0), false);
        if let (Some(contents), Some(before), Some(everywhere)) = (self.contents, before, everywhere(&cover, xf, (x, y))) {
            let at = Affine::translate((-f64::from(x), -f64::from(y))) * xf;
            let mut whole = before.clone();
            paint(&mut whole, &everywhere, at);
            // Inside, the shadows lie over the fills; along the edge the contents see the fills alone.
            // Past it, where the outline has yet to cut either, both go on.
            let mut past = whole.clone();
            inner(&mut past, (-x, -y), true);
            let mut drawn = before.clone();
            for (((d, w), c), p) in drawn
                .data_mut()
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(whole.data().as_chunks::<4>().0)
                .zip(cover.data().as_chunks::<4>().0)
                .zip(copy(pix, area).iter().flat_map(|p| p.data().as_chunks::<4>().0.to_vec()))
            {
                *d = if alpha(c) == 255 { p } else { *w };
            }
            for ((d, o), c) in
                drawn.data_mut().as_chunks_mut::<4>().0.iter_mut().zip(past.data().as_chunks::<4>().0).zip(cover.data().as_chunks::<4>().0)
            {
                if alpha(c) == 0 {
                    *d = *o;
                }
            }
            let was = drawn.clone();
            contents(&mut drawn, at, pix, (x, y), &clip());
            let (w, stride) = (area.width() as usize, pix.width() as usize);
            let rows = pix.data_mut().as_chunks_mut::<4>().0.chunks_exact_mut(stride).skip(y as usize);
            let parts = drawn.data().as_chunks::<4>().0.chunks_exact(w).zip(was.data().as_chunks::<4>().0.chunks_exact(w));
            let parts = parts.zip(before.data().as_chunks::<4>().0.chunks_exact(w).zip(cover.data().as_chunks::<4>().0.chunks_exact(w)));
            for (row, ((drawn, was), (before, cover))) in rows.zip(parts) {
                for (((to, d), w), (b, c)) in row.iter_mut().skip(x as usize).zip(drawn).zip(was).zip(before.iter().zip(cover)) {
                    if d != w {
                        let c = alpha(c);
                        *to = std::array::from_fn(|i| ((u32::from(b[i]) * (255 - c) + u32::from(d[i]) * c + 127) / 255) as u8);
                    }
                }
            }
        }
        drop(held);
        true
    }

    /// Draw the contents over the rest of the surface, which `layer` (the layer's own pixels)
    /// already holds, cut by the same outline: one cut for both, for inner shadows cast from what
    /// the outline left of the fills. Pixels the contents don't change stay as they are. Arguments
    /// and result as for [`Surface::draw_cut`].
    pub fn draw_contents_over(&self, layer: &mut Pixmap, (path, rule): (&BezPath, FillRule), xf: Affine, system: bool) -> bool {
        let Some(contents) = self.contents else { return true };
        let Some((edge, area)) = placed(layer, path, xf, system) else { return true };
        let (x, y) = (area.x(), area.y());
        let Some(_held) = crate::layer_budget::Held::take(area.width(), area.height(), 4) else { return false };
        let (Some(was), Some(cover)) = (copy(layer, area), covered(&edge, rule, area, system)) else { return false };
        let mut drawn = was.clone();
        // What the outline left of an edge pixel, back at full strength.
        for (d, c) in drawn.data_mut().as_chunks_mut::<4>().0.iter_mut().zip(cover.data().as_chunks::<4>().0) {
            *d = whole(*d, alpha(c));
        }
        // The layer is empty there again, as before the surface.
        let clear = PixmapPaint { blend_mode: tiny_skia::BlendMode::Clear, ..Default::default() };
        layer.draw_pixmap(x, y, cover.as_ref(), &clear, Transform::identity(), None);
        let at = Affine::translate((-f64::from(x), -f64::from(y))) * xf;
        contents(&mut drawn, at, layer, (x, y), &Mask::from_pixmap(cover.as_ref(), MaskType::Alpha));
        mix(layer, (x as u32, y as u32), &drawn, &cover);
        // Where the contents paint nothing the two cuts make no difference, but an inner shadow can
        // have left more in an edge pixel than the outline covers of it.
        let (w, stride) = (area.width() as usize, layer.width() as usize);
        let rows = layer.data_mut().as_chunks_mut::<4>().0.chunks_exact_mut(stride).skip(y as usize);
        let (was, drawn, cover) = (was.data().as_chunks::<4>().0, drawn.data().as_chunks::<4>().0, cover.data().as_chunks::<4>().0);
        for (((row, was), drawn), cover) in rows.zip(was.chunks_exact(w)).zip(drawn.chunks_exact(w)).zip(cover.chunks_exact(w)) {
            for (((to, was), drawn), c) in row.iter_mut().skip(x as usize).zip(was).zip(drawn).zip(cover) {
                if *drawn == whole(*was, alpha(c)) {
                    *to = *was;
                }
            }
        }
        true
    }
}

/// Pixel `px` with what an edge that covers `c` of 255 of it left out put back.
fn whole(px: [u8; 4], c: u32) -> [u8; 4] {
    if c == 0 {
        return px;
    }
    let whole = |v: u8| ((u32::from(v) * 255 + c / 2) / c).min(255) as u8;
    let a = whole(px[3]);
    [whole(px[0]).min(a), whole(px[1]).min(a), whole(px[2]).min(a), a]
}

/// `path` placed by `xf`, and the pixels of `pix` it touches; `None` where there are none.
fn placed(pix: &Pixmap, path: &BezPath, xf: Affine, system: bool) -> Option<(Path, IntRect)> {
    let edge = if system { crate::draw::ts_path(&(xf * path.clone())) } else { lines(path, xf) }?;
    let area = pixels(edge.bounds(), pix)?;
    Some((edge, area))
}

/// How much of each pixel of `area` `edge` covers.
fn covered(edge: &Path, rule: FillRule, area: IntRect, system: bool) -> Option<Pixmap> {
    let mut cover = Pixmap::new(area.width(), area.height())?;
    let to = Transform::from_translate(-area.x() as f32, -area.y() as f32);
    crate::fine_edges::fill(&mut cover, edge, &white(), rule, to, system);
    Some(cover)
}

/// `draw` onto the pixels of `pix` at `place` (whole ones of it), as far as `cover` goes: it gets
/// `pix`, a copy of those pixels to draw on, and a path that covers all of them, placed by the
/// transform (`xf`, there). False, with nothing drawn, past the layer budget.
fn through(pix: &mut Pixmap, cover: &Pixmap, place: (i32, i32), xf: Affine, draw: impl FnOnce(&Pixmap, &mut Pixmap, &Path, Affine)) -> bool {
    let (w, h) = (cover.width(), cover.height());
    let at = Affine::translate((-f64::from(place.0), -f64::from(place.1))) * xf;
    let Some(everywhere) = everywhere(cover, xf, place) else { return false };
    let Some(_held) = crate::layer_budget::Held::take(w, h, 3) else { return false };
    let Some(mut drawn) = IntRect::from_xywh(place.0, place.1, w, h).and_then(|area| copy(pix, area)) else { return false };
    draw(pix, &mut drawn, &everywhere, at);
    mix(pix, (place.0 as u32, place.1 as u32), &drawn, cover);
    true
}

/// A path that covers all of `cover`, which lies at `place`, before it is placed by `xf` there.
fn everywhere(cover: &Pixmap, xf: Affine, place: (i32, i32)) -> Option<Path> {
    let at = Affine::translate((-f64::from(place.0), -f64::from(place.1))) * xf;
    let r = Rect::from_ltrb(-1.0, -1.0, cover.width() as f32 + 1.0, cover.height() as f32 + 1.0)?;
    PathBuilder::from_rect(r).transform(ts_transform(at).invert()?)
}

fn white() -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color_rgba8(255, 255, 255, 255);
    p.anti_alias = true;
    p
}

/// `path` placed by `xf`, its curves as lines: the rasteriser steps along a curve from where the
/// pixmap cuts it, so a band's edge would come out unlike the whole render's.
fn lines(path: &BezPath, xf: Affine) -> Option<Path> {
    let device = xf * path.clone();
    let side = device.bounding_box().size().max_side();
    if !side.is_finite() {
        return None;
    }
    let mut out = BezPath::new();
    figcraft_geom::kurbo::flatten(device, CURVE_PX.max(side * CURVE_SHARE), |el| out.push(el));
    crate::draw::ts_path(&out)
}

/// How far from a curve, in pixels, the lines that stand for it may run.
const CURVE_PX: f64 = 0.02;
/// The same as a share of the path's longer side, which counts past 100,000 pixels: zoomed far in, a curve keeps a bounded number of lines.
const CURVE_SHARE: f64 = 2e-7;

/// The pixels of `pix` that `b` touches.
fn pixels(b: Rect, pix: &Pixmap) -> Option<IntRect> {
    let (w, h) = (pix.width() as f32, pix.height() as f32);
    let (l, t) = (b.left().floor().clamp(0.0, w), b.top().floor().clamp(0.0, h));
    let (r, b) = (b.right().ceil().clamp(0.0, w), b.bottom().ceil().clamp(0.0, h));
    IntRect::from_xywh(l as i32, t as i32, (r - l) as u32, (b - t) as u32)
}

/// The pixels of `p` in `area` (empty where it lies outside).
fn copy(p: &Pixmap, area: IntRect) -> Option<Pixmap> {
    let mut out = Pixmap::new(area.width(), area.height())?;
    let source = PixmapPaint { blend_mode: tiny_skia::BlendMode::Source, ..Default::default() };
    out.draw_pixmap(-area.x(), -area.y(), p.as_ref(), &source, Transform::identity(), None);
    Some(out)
}

fn alpha(px: &[u8; 4]) -> u32 {
    u32::from(px[3])
}

/// Turn `pix` at `at` into `drawn` as far as `cover` goes.
fn mix(pix: &mut Pixmap, (x, y): (u32, u32), drawn: &Pixmap, cover: &Pixmap) {
    let (w, stride) = (drawn.width() as usize * 4, pix.width() as usize * 4);
    let rows = pix.data_mut().chunks_exact_mut(stride).skip(y as usize);
    for ((row, d), c) in rows.zip(drawn.data().chunks_exact(w)).zip(cover.data().chunks_exact(w)) {
        let Some(row) = row.get_mut(x as usize * 4..x as usize * 4 + w) else { continue };
        for ((to, from), c) in row.as_chunks_mut::<4>().0.iter_mut().zip(d.as_chunks::<4>().0).zip(c.as_chunks::<4>().0) {
            let c = alpha(c);
            for (t, f) in to.iter_mut().zip(from) {
                *t = ((u32::from(*t) * (255 - c) + u32::from(*f) * c + 127) / 255) as u8;
            }
        }
    }
}

/// Lay backdrop effects under a layer's own pixels `layer`, which end at the same edge: along it
/// the two share one pixel, so the backdrop shows as far as the shape covers more of it than the
/// layer paints.
pub(crate) fn lay_under(layer: &mut Pixmap, (back, cover): Back) {
    let Some(cover) = cover else {
        let under = PixmapPaint { blend_mode: tiny_skia::BlendMode::DestinationOver, ..Default::default() };
        layer.draw_pixmap(0, 0, back.as_ref(), &under, Transform::identity(), None);
        return;
    };
    let px = layer.data_mut().as_chunks_mut::<4>().0.iter_mut();
    for ((l, b), c) in px.zip(back.data().as_chunks::<4>().0).zip(cover.data().as_chunks::<4>().0) {
        let shows = alpha(c).saturating_sub(alpha(l));
        for (l, b) in l.iter_mut().zip(b) {
            *l = (u32::from(*l) + (u32::from(*b) * shows + 127) / 255).min(255) as u8;
        }
    }
}
