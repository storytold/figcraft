//! Backdrops: what lies under a layer, for the effects that show it (background blur and glass).
//!
//! A render draws some layers into surfaces of their own (opacity, blend modes and effects,
//! clipping frames, masks) and composites each onto the surface below once it is done. A layer's
//! backdrop is everything drawn under it so far on all of those surfaces, composited the way they
//! will be: the frame's own fill under a clipped child, the page under that. [`Under`] records the
//! stack of surfaces as the render descends; [`backdrop`] flattens it for a rectangle.
//!
//! The PDF and SVG exports, which have no pixels to read, render what lies under the layer instead
//! ([`effects_beneath`]) and draw the same [`effects`] from it.

use figcraft_doc::{Document, Effect, EffectKind, Node, NodeId, NodeKind};
use figcraft_geom::{Affine, Rect};
use tiny_skia::{Mask, Pixmap, PixmapPaint, Transform};

use crate::shadow::{Outline, spread_alpha};

/// Deepest ancestry walked (the renderer's nesting limit).
const MAX_DEPTH: usize = 256;
use crate::{View, fx, glass};

/// The layer and backdrop geometry shared by backdrop effects.
#[derive(Clone, Copy)]
pub struct EffectFrame<'a> {
    /// The layer's shape in local coordinates.
    pub shape: &'a Outline,
    /// Pixels behind the layer, padded beyond its bounds.
    pub back: &'a Pixmap,
    /// Backdrop padding in pixels on each side.
    pub pad: u32,
    /// Layer dimensions in pixels.
    pub size: (u32, u32),
    /// Local-to-layer pixel transform.
    pub xf: Affine,
    /// Device pixels per document unit.
    pub scale: f64,
    /// Leave the effects at full strength all over the layer, for a caller that cuts them by the
    /// shape together with what is drawn over them.
    pub uncut: bool,
    /// What a background blur or a glass' frost takes in, in layer pixels, if not all of `back`: the pixels at the
    /// edges of it go on past them ([`seen`]).
    pub seen: Option<Rect>,
}

/// One isolated surface of a render, and how it will be composited onto the surface below.
#[derive(Clone, Copy)]
pub struct Under<'a> {
    /// The surface below.
    pub pix: &'a Pixmap,
    /// Where this surface's top-left pixel lands on `pix`.
    pub at: (i32, i32),
    pub opacity: f32,
    pub blend: figcraft_color::BlendMode,
    /// It goes on as the system's own graphics blend it
    /// ([`figcraft_doc::Document::system_drawing`]).
    pub system_drawing: bool,
    /// What this surface is clipped by when composited, in its own pixels.
    pub clip: Option<&'a Mask>,
    /// The surface started as a copy of `pix` there and goes back in its place through `clip`
    /// (a clipping frame's children: clipping doesn't isolate them), instead of over it.
    pub replaces: bool,
    /// The surface under `pix`, if `pix` is itself an isolated surface.
    pub below: Option<&'a Under<'a>>,
}

impl<'a> Under<'a> {
    /// A surface drawn at `at` onto `pix` (itself over `below`), as is.
    pub fn new(pix: &'a Pixmap, at: (i32, i32), below: Option<&'a Under<'a>>) -> Self {
        Under { pix, at, opacity: 1.0, blend: figcraft_color::BlendMode::Normal, system_drawing: false, clip: None, replaces: false, below }
    }
}

/// Multiply `p` (the pixels at `(x, y)` of a surface) by the coverage of `m` (that surface's clip).
fn clip_at(p: &mut Pixmap, m: &Mask, x: i32, y: i32) {
    let (mw, mh) = (i64::from(m.width()), i64::from(m.height()));
    let w = p.width() as usize;
    let md = m.data();
    for (i, px) in p.data_mut().as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let (mx, my) = (i64::from(x) + (i % w) as i64, i64::from(y) + (i / w) as i64);
        let c = if mx >= 0 && my >= 0 && mx < mw && my < mh { u32::from(md.get((my * mw + mx) as usize).copied().unwrap_or(0)) } else { 0 };
        if c < 255 {
            for v in px.iter_mut() {
                *v = ((u32::from(*v) * c + 127) / 255) as u8;
            }
        }
    }
}

/// The backdrop of the `w` × `h` pixel rectangle at `(x, y)` of `pix`: what is drawn on `pix` so
/// far, over everything under it.
pub fn backdrop(pix: &Pixmap, under: Option<&Under>, x: i32, y: i32, w: u32, h: u32) -> Option<Pixmap> {
    onto(copy_rect(pix, x, y, w, h)?, under, x, y)
}

/// The `w` × `h` pixels of `pix` at `(x, y)` (transparent past its edges).
fn copy_rect(pix: &Pixmap, x: i32, y: i32, w: u32, h: u32) -> Option<Pixmap> {
    let mut part = Pixmap::new(w, h)?;
    let copy = PixmapPaint { blend_mode: tiny_skia::BlendMode::Source, ..Default::default() };
    part.draw_pixmap(x.checked_neg()?, y.checked_neg()?, pix.as_ref(), &copy, Transform::identity(), None);
    Some(part)
}

/// `part`, the pixels at `(x, y)` of a surface, composited onto the surfaces `under` it.
fn onto(mut part: Pixmap, under: Option<&Under>, x: i32, y: i32) -> Option<Pixmap> {
    let Some(u) = under else { return Some(part) };
    let (w, h) = (part.width(), part.height());
    let (ux, uy) = (x.checked_add(u.at.0)?, y.checked_add(u.at.1)?);
    if u.replaces {
        // `part` takes the place of `u.pix`'s pixels through the clip, then goes where they go.
        let mut merged = copy_rect(u.pix, ux, uy, w, h)?;
        replace(&mut merged, (0, 0), &part, u.clip.map(|m| (m, (x, y))));
        return onto(merged, u.below, ux, uy);
    }
    let mut out = backdrop(u.pix, u.below, ux, uy, w, h)?;
    if let Some(m) = u.clip {
        clip_at(&mut part, m, x, y);
    }
    crate::paint::composite_on(u.system_drawing, &mut out, (0, 0), &part, u.opacity, u.blend);
    Some(out)
}

/// Put `src` in place of the pixels of `dst` at `at`, through `clip` (a mask and where `src`'s
/// top-left lies on it): `dst` keeps what the clip leaves out, and pixels past either edge are
/// dropped.
pub(crate) fn replace(dst: &mut Pixmap, at: (i32, i32), src: &Pixmap, clip: Option<(&Mask, (i32, i32))>) {
    fx::overlap_rows(dst, at, src, |dp, sp, r, c0| {
        let Some((m, (mx, my))) = clip else { return dp.copy_from_slice(sp) };
        let (mw, mh, my) = (i64::from(m.width()), i64::from(m.height()), r + i64::from(my));
        // Most rows of a clip lie wholly inside it (or outside): copied (or kept) in one piece.
        let cols = (dp.len() / 4) as i64;
        let first = c0 + i64::from(mx);
        if my >= 0
            && my < mh
            && first >= 0
            && first + cols <= mw
            && let Some(row) = m.data().get((my * mw + first) as usize..(my * mw + first + cols) as usize)
        {
            if row.iter().all(|k| *k == 255) {
                return dp.copy_from_slice(sp);
            }
            if row.iter().all(|k| *k == 0) {
                return;
            }
        }
        for (c, (d, s)) in (c0..).zip(dp.chunks_exact_mut(4).zip(sp.chunks_exact(4))) {
            let mx = c + i64::from(mx);
            let k = if mx >= 0 && my >= 0 && mx < mw && my < mh { u32::from(m.data().get((my * mw + mx) as usize).copied().unwrap_or(0)) } else { 0 };
            for (d, s) in d.iter_mut().zip(s) {
                *d = ((u32::from(*d) * (255 - k) + u32::from(*s) * k + 127) / 255) as u8;
            }
        }
    });
}

/// What a background blur takes in on a page the system's own graphics draw
/// ([`Document::system_drawing`]): what lies in the box of its layer's `shape`, drawn through `xf`.
pub fn seen(shape: &Outline, xf: Affine) -> Rect {
    use figcraft_geom::kurbo::Shape;
    xf.transform_rect_bbox(shape.0.bounding_box())
}

/// The whole canvas of a render, in pixels of `pix`, a surface of it over what is `under` it.
pub fn canvas(pix: &Pixmap, under: Option<&Under>) -> Rect {
    let (mut pix, mut under, mut at) = (pix, under, (0.0, 0.0));
    while let Some(u) = under {
        (pix, under, at) = (u.pix, u.below, (at.0 - f64::from(u.at.0), at.1 - f64::from(u.at.1)));
    }
    Rect::from_origin_size(at, (f64::from(pix.width()), f64::from(pix.height())))
}

/// Where the box of a layer's `shape` starts, in the pixels `xf` maps to: a wide blur's larger pixels
/// line up with it, wherever a view or a band of one cuts the layer off.
pub(crate) fn corner(shape: &Outline, xf: Affine) -> (f64, f64) {
    let b = seen(shape, xf);
    (b.x0, b.y0)
}

/// Give the pixels of `p` outside `r` (in its pixels) the colour of the nearest one inside.
pub(crate) fn extend_from(p: &mut Pixmap, r: Rect) {
    let (w, h) = (p.width() as usize, p.height() as usize);
    // The first and last pixel it reaches into.
    let span = |a: f64, b: f64, n: usize| {
        let (a, b) = ((a + 0.01).floor().max(0.0), (b - 0.01).ceil().min(n as f64));
        (b > a).then_some((a as usize, b as usize - 1))
    };
    let (Some((x0, x1)), Some((y0, y1))) = (span(r.x0, r.x1, w), span(r.y0, r.y1, h)) else { return };
    let px = p.data_mut().as_chunks_mut::<4>().0;
    for row in px.chunks_exact_mut(w).take(y1 + 1).skip(y0) {
        if let (Some(a), Some(b)) = (row.get(x0).copied(), row.get(x1).copied()) {
            row.iter_mut().take(x0).for_each(|v| *v = a);
            row.iter_mut().skip(x1 + 1).for_each(|v| *v = b);
        }
    }
    for y in 0..y0 {
        px.copy_within(y0 * w..(y0 + 1) * w, y * w);
    }
    for y in y1 + 1..h {
        px.copy_within(y1 * w..(y1 + 1) * w, y * w);
    }
}

/// Whether a node has a visible background blur or glass.
pub fn has_effects(n: &Node) -> bool {
    n.effects.iter().any(|e| e.visible && matches!(&e.kind, EffectKind::Glass(_)) || e.backdrop_radius() > 0.0 || saturates(e))
}

/// Whether `e` is a background blur that changes how colourful the backdrop is, blurred or not.
fn saturates(e: &Effect) -> bool {
    e.visible && matches!(&e.kind, EffectKind::BackgroundBlur(b) if b.sanitized().saturation != 1.0)
}

/// Whether `n`'s backdrop effects only blur, in no blend mode of their own.
pub fn only_blurs(n: &Node) -> bool {
    use figcraft_color::BlendMode;
    matches!(n.blend, BlendMode::Normal | BlendMode::PassThrough)
        && n.effects.iter().any(|e| e.backdrop_radius() > 0.0)
        && !n.effects.iter().any(|e| e.visible && matches!(e.kind, EffectKind::Glass(_)))
}

/// Put the blurred `back` in the place of the pixels of `dst` at `at`, `opacity` of it, through the
/// layer's `shape` (`xf`: local → the pixels of `back`).
pub fn put_through(dst: &mut Pixmap, at: (i32, i32), back: &Pixmap, (shape, xf): (&Outline, Affine), opacity: f32) {
    let Some(cover) = spread_alpha(std::slice::from_ref(shape), 0.0, xf, back.width(), back.height()) else { return };
    let Some(size) = tiny_skia::IntSize::from_wh(cover.width(), cover.height()) else { return };
    let part = |c: &[u8; 4]| (f32::from(c[3]) * opacity).round() as u8;
    let Some(mask) = Mask::from_vec(cover.data().as_chunks::<4>().0.iter().map(part).collect(), size) else { return };
    replace(dst, at, back, Some((&mask, (0, 0))));
}

/// Pixels around a layer its backdrop effects read at `scale`.
pub fn pad(n: &Node, scale: f64) -> u32 {
    let r = n.effects.iter().map(|e| crate::backdrop_reach(e.backdrop_radius(), scale)).fold(0.0, f64::max);
    if r.is_finite() { r.ceil().clamp(0.0, 2048.0) as u32 } else { 0 }
}

/// A node's backdrop effects (background blurs and glass, in list order) for its `w` × `h` layer,
/// from `back`: its backdrop around the layer, `pad` pixels more each way. `shape` maps through
/// `xf` (local → layer pixels) at `scale` device pixels per unit. `None` when nothing shows.
pub fn effects(n: &Node, frame: EffectFrame<'_>) -> Option<Pixmap> {
    let EffectFrame { shape, back, pad, size: (w, h), xf, scale, uncut, seen } = frame;
    let pad_i = i32::try_from(pad).ok()?;
    let mut out: Option<Pixmap> = None;
    let mut cov: Option<Pixmap> = None;
    for e in n.effects.iter().filter(|e| e.visible) {
        let layer = match &e.kind {
            EffectKind::BackgroundBlur(blur) if blur.max_radius() > 0.0 || saturates(e) => {
                let mut b = back.clone();
                if let Some(r) = seen {
                    extend_from(&mut b, r + figcraft_geom::kurbo::Vec2::new(f64::from(pad), f64::from(pad)));
                }
                let at = Affine::translate((f64::from(pad), f64::from(pad))) * xf;
                match seen.filter(|_| !blur.is_progressive()) {
                    Some(_) => fx::system_blur(&mut b, blur.sanitized().radius / 2.0 * scale, corner(shape, xf), pad),
                    None => crate::blur::apply(&mut b, blur, (n.width, n.height), at, scale),
                }
                fx::saturate(&mut b, blur.sanitized().saturation as f32, fx::REC_709);
                let mut l = Pixmap::new(w, h)?;
                let copy = PixmapPaint { blend_mode: tiny_skia::BlendMode::Source, ..Default::default() };
                l.draw_pixmap(-pad_i, -pad_i, b.as_ref(), &copy, Transform::identity(), None);
                if !uncut {
                    if cov.is_none() {
                        cov = spread_alpha(std::slice::from_ref(shape), 0.0, xf, w, h);
                    }
                    fx::mask_by(&mut l, cov.as_ref()?, false);
                }
                l
            }
            EffectKind::Glass(g) => glass::glass(g, frame, glass::RoundedRect::of(n))?,
            _ => continue,
        };
        match out.as_mut() {
            Some(o) => o.draw_pixmap(0, 0, layer.as_ref(), &PixmapPaint::default(), Transform::identity(), None),
            None => out = Some(layer),
        }
    }
    out
}

/// Hide node `id` and everything painted after it (later siblings up its ancestry, the later
/// `roots` and the strokes its ancestors paint over their children): what is left is its backdrop
/// on the page made of `roots` (in z-order).
pub fn hide_above(doc: &mut Document, id: NodeId, roots: &[NodeId]) {
    let mut hide: Vec<NodeId> = vec![id];
    let mut cur = id;
    for _ in 0..=MAX_DEPTH {
        if let Some(i) = roots.iter().position(|r| *r == cur) {
            hide.extend(roots.iter().skip(i + 1));
            break;
        }
        let Some(parent) = doc.node(cur).and_then(|n| n.parent) else { break };
        if let Some(p) = doc.node(parent) {
            hide.extend(p.paint_order().skip_while(|c| *c != cur).skip(1));
        }
        if let Some(pn) = doc.node_mut(parent) {
            pn.strokes.clear();
        }
        cur = parent;
    }
    for h in hide {
        if let Some(n) = doc.node_mut(h) {
            n.visible = false;
        }
    }
}

/// What lies under node `id` when `roots` (in z-order) are drawn into `view`: every layer drawn
/// before it, its ancestors' own fills included (see [`hide_above`]), the way the renderer's
/// [`backdrop`] sees it.
pub fn render_beneath(doc: &Document, roots: &[NodeId], id: NodeId, view: &View) -> Option<Pixmap> {
    let mut beneath = doc.clone();
    hide_above(&mut beneath, id, roots);
    let mut pix = Pixmap::new(view.width.clamp(1, 16_384), view.height.clamp(1, 16_384))?;
    // The page's own layers, not the exported layer's: they count their depth from the roots.
    crate::draw::at_layer_depth(0, || crate::render_nodes_into(&beneath, roots, view, &mut pix));
    Some(pix)
}

/// The shape a node's backdrop effects show through: its outline; a group is no outline of its
/// own, so the outlines of the layers in it, together.
pub fn outline(doc: &Document, n: &Node) -> Option<Outline> {
    match n.kind {
        NodeKind::Group => crate::subtree_outline(doc, n, 0).filter(|(p, _)| !p.elements().is_empty()),
        _ => crate::node_outline(doc, n),
    }
}

/// Where node `id`'s shape lies on its page (what its backdrop effects cover).
pub fn shape_bounds(doc: &Document, id: NodeId) -> Option<Rect> {
    let shape = outline(doc, doc.node(id)?)?;
    Some(figcraft_geom::transform_rect_bbox(doc.world_transform(id), figcraft_geom::Shape::bounding_box(&shape.0)))
}

/// Node `id`'s backdrop effects as `view`'s pixels (a view of its [`shape_bounds`]), drawn from a
/// render of what lies under it when `roots` are drawn ([`render_beneath`]): how exports, which
/// have no canvas to read, draw background blur and glass. Nothing lies outside `keep` (page
/// coordinates), when given.
pub fn effects_beneath(doc: &Document, roots: &[NodeId], id: NodeId, view: &View, keep: Option<Rect>) -> Option<Pixmap> {
    let n = doc.node(id)?;
    let shape = outline(doc, n)?;
    let pad = pad(n, view.scale);
    let p = f64::from(pad) / view.scale.max(1e-9);
    let around = View {
        origin: (view.origin.0 - p, view.origin.1 - p),
        scale: view.scale,
        width: view.width.saturating_add(pad * 2),
        height: view.height.saturating_add(pad * 2),
    };
    let mut back = render_beneath(doc, roots, id, &around)?;
    if let Some(k) = keep {
        let s = view.scale;
        let (ox, oy) = around.origin;
        keep_inside(&mut back, Rect::new((k.x0 - ox) * s, (k.y0 - oy) * s, (k.x1 - ox) * s, (k.y1 - oy) * s));
    }
    let xf = view.transform() * doc.world_transform(id);
    // What isn't kept is cleared: the blur goes on from the edge of what is.
    let kept = keep.map(|k| view.transform().transform_rect_bbox(k));
    let seen = |r: Rect| kept.map(|k| r.intersect(k)).filter(|r| r.width() > 0.0 && r.height() > 0.0).unwrap_or(r);
    effects(
        n,
        EffectFrame {
            shape: &shape,
            back: &back,
            pad,
            size: (view.width, view.height),
            xf,
            scale: view.scale,
            uncut: false,
            seen: doc.system_drawing(id).then(|| seen(self::seen(&shape, xf))),
        },
    )
}

/// Node `id` drawn by itself into `view` with all its effects, its backdrop effects in it too:
/// they read what lies under it from a render of `roots` beneath it ([`render_beneath`]), as the
/// canvas reads its own pixels, so the layer effects drawn after them (a shader) work on them as
/// on the canvas. Only the layer's pixels are in the result, with its opacity but not its blend
/// mode: an export places it over its own drawing of what lies under it. Nothing lies outside
/// `keep` (page coordinates), when given. `in_mask`: as for [`crate::render_alone`].
pub fn render_with_backdrop(doc: &Document, roots: &[NodeId], id: NodeId, view: &View, keep: Option<Rect>, in_mask: bool) -> Option<Pixmap> {
    let n = doc.node(id)?;
    let pad = pad(n, view.scale);
    let p = f64::from(pad) / view.scale.max(1e-9);
    let around = View {
        origin: (view.origin.0 - p, view.origin.1 - p),
        scale: view.scale,
        width: view.width.saturating_add(pad * 2),
        height: view.height.saturating_add(pad * 2),
    };
    let mut back = render_beneath(doc, roots, id, &around)?;
    if let Some(k) = keep {
        let s = view.scale;
        let (ox, oy) = around.origin;
        keep_inside(&mut back, Rect::new((k.x0 - ox) * s, (k.y0 - oy) * s, (k.x1 - ox) * s, (k.y1 - oy) * s));
    }
    let mut tmp = doc.clone();
    tmp.node_mut(id)?.is_mask = false;
    let mut pix = Pixmap::new(view.width.clamp(1, 16_384), view.height.clamp(1, 16_384))?;
    // The layer's top-left pixel is `pad` pixels into what lies beneath.
    let at = i32::try_from(pad).ok()?;
    let under = Under::new(&back, (at, at), None);
    crate::nodes_into(&tmp, &[id], view, &mut pix, crate::Live::default(), Some(&under), in_mask);
    Some(pix)
}

/// Clear the pixels of `p` outside `r` (pixel coordinates).
fn keep_inside(p: &mut Pixmap, r: Rect) {
    let w = p.width() as usize;
    for (i, px) in p.data_mut().as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let (x, y) = ((i % w) as f64 + 0.5, (i / w) as f64 + 0.5);
        if !(x >= r.x0 && x < r.x1 && y >= r.y0 && y < r.y1) {
            *px = [0; 4];
        }
    }
}
