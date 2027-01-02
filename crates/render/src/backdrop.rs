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

use figcraft_doc::{Document, EffectKind, Node, NodeId, NodeKind};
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
    /// What this surface is clipped by when composited, in its own pixels.
    pub clip: Option<&'a Mask>,
    /// The surface started as a copy of `pix` there and goes back in its place through `clip`
    /// (a clipping frame's children: clipping doesn't isolate them), instead of over it.
    pub replaces: bool,
    /// `pix` shows the page around the image being rendered, past its edges, and not the layers drawn there.
    pub around: bool,
    /// The surface under `pix`, if `pix` is itself an isolated surface.
    pub below: Option<&'a Under<'a>>,
}

impl<'a> Under<'a> {
    /// A surface drawn at `at` onto `pix` (itself over `below`), as is.
    pub fn new(pix: &'a Pixmap, at: (i32, i32), below: Option<&'a Under<'a>>) -> Self {
        Under { pix, at, opacity: 1.0, blend: figcraft_color::BlendMode::Normal, clip: None, replaces: false, around: false, below }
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

/// Continue `back`, the [`backdrop`] at `(x, y)` of `pix`, past the edges of the render as it is along them (nothing is
/// drawn there): what a mask's background blur and glass read, so that they mask at those edges as they do further in.
pub(crate) fn extend_edges(back: &mut Pixmap, pix: &Pixmap, under: Option<&Under>, x: i32, y: i32) {
    // The lowest surface layers are drawn on is the whole render.
    let (mut root, mut at, mut next) = (pix, (i64::from(x), i64::from(y)), under);
    while let Some(u) = next.filter(|u| !u.around) {
        (root, at, next) = (u.pix, (at.0 + i64::from(u.at.0), at.1 + i64::from(u.at.1)), u.below);
    }
    // Where it lies on `back`.
    let span = |at: i64, len: u32, size: u32| {
        let (a, b) = ((-at).max(0), (i64::from(len) - at).min(i64::from(size)));
        (a < b).then_some((a as usize, b as usize))
    };
    let (w, h) = (back.width(), back.height());
    let (Some((x0, x1)), Some((y0, y1))) = (span(at.0, root.width(), w), span(at.1, root.height(), h)) else { return };
    let (w, h) = (w as usize, h as usize);
    if (x0, x1, y0, y1) == (0, w, 0, h) {
        return;
    }
    let px = back.data_mut();
    for row in px.chunks_exact_mut(w * 4).take(y1).skip(y0) {
        for c in 0..x0 {
            row.copy_within(x0 * 4..x0 * 4 + 4, c * 4);
        }
        for c in x1..w {
            row.copy_within(x1 * 4 - 4..x1 * 4, c * 4);
        }
    }
    for r in (0..y0).chain(y1..h) {
        let from = r.clamp(y0, y1 - 1) * w * 4;
        px.copy_within(from..from + w * 4, r * w * 4);
    }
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
    crate::paint::composite(&mut out, (0, 0), &part, u.opacity, u.blend);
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

/// Whether a node has a visible background blur or glass.
pub fn has_effects(n: &Node) -> bool {
    n.effects.iter().any(|e| (e.visible && matches!(e.kind, EffectKind::Glass(_))) || e.backdrop_radius() > 0.0)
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
    let EffectFrame { shape, back, pad, size: (w, h), xf, scale } = frame;
    let pad_i = i32::try_from(pad).ok()?;
    let mut out: Option<Pixmap> = None;
    let mut cov: Option<Pixmap> = None;
    for e in n.effects.iter().filter(|e| e.visible) {
        let layer = match &e.kind {
            EffectKind::BackgroundBlur(blur) if blur.max_radius() > 0.0 => {
                let mut b = back.clone();
                crate::blur::apply(&mut b, blur, (n.width, n.height), Affine::translate((f64::from(pad), f64::from(pad))) * xf, scale);
                let mut l = Pixmap::new(w, h)?;
                let copy = PixmapPaint { blend_mode: tiny_skia::BlendMode::Source, ..Default::default() };
                l.draw_pixmap(-pad_i, -pad_i, b.as_ref(), &copy, Transform::identity(), None);
                if cov.is_none() {
                    cov = spread_alpha(std::slice::from_ref(shape), 0.0, xf, w, h);
                }
                fx::mask_by(&mut l, cov.as_ref()?, false);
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
/// `roots`, and the strokes and shadows its ancestors paint after their children): what is left is
/// its backdrop on the page made of `roots` (in z-order).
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
            // By mask runs: a mask lies under what it masks in a reversed auto layout too.
            let drawn = doc.paint_runs(p).into_iter().flatten().filter_map(|i| p.children.get(i).copied());
            hide.extend(drawn.skip_while(|c| *c != cur).skip(1));
        }
        let shadows_first = doc.node(parent).is_some_and(|p| crate::draw::shadows_first(doc, p));
        if let Some(pn) = doc.node_mut(parent) {
            if !pn.strokes_under_children() {
                pn.strokes.clear();
            }
            let group = matches!(pn.kind, NodeKind::Group);
            pn.effects.retain(|e| match e.kind {
                EffectKind::InnerShadow(_) => !group,
                EffectKind::DropShadow(_) => shadows_first,
                _ => true,
            });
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
    effects(
        n,
        EffectFrame {
            shape: &shape,
            back: &back,
            pad,
            size: (view.width, view.height),
            xf: view.transform() * doc.world_transform(id),
            scale: view.scale,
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
    let mut tmp = doc.clone();
    let n = tmp.node_mut(id)?;
    (n.is_mask, n.blend) = (false, figcraft_color::BlendMode::Normal);
    over_backdrop(doc, roots, id, view, keep, |under| {
        let mut pix = Pixmap::new(view.width.clamp(1, 16_384), view.height.clamp(1, 16_384))?;
        crate::nodes_into(&tmp, &[id], view, &mut pix, crate::Live::default(), Some(under), in_mask);
        Some(pix)
    })
}

/// The pixels mask `id` masks with in `view`, as on the canvas, reading what lies under it as [`render_with_backdrop`] does.
pub fn mask_with_backdrop(doc: &Document, roots: &[NodeId], id: NodeId, view: &View, keep: Option<Rect>) -> Option<Pixmap> {
    let size = (view.width.clamp(1, 16_384), view.height.clamp(1, 16_384));
    let xf = view.transform() * crate::parent_transform(doc, id);
    over_backdrop(doc, roots, id, view, keep, |under| {
        crate::with_ctx(doc, view, crate::Live::default(), Some(under), true, |ctx| {
            crate::draw::mask_pixels(ctx, doc.node(id)?, size, xf, crate::layer_depth())
        })
    })
}

/// `draw` node `id` into `view` over what lies under it when `roots` are drawn (see [`render_with_backdrop`]).
fn over_backdrop(
    doc: &Document,
    roots: &[NodeId],
    id: NodeId,
    view: &View,
    keep: Option<Rect>,
    draw: impl FnOnce(&Under) -> Option<Pixmap>,
) -> Option<Pixmap> {
    // The layers in it read what lies under it too.
    let reading = |i: &NodeId| doc.node(*i).filter(|n| n.visible && has_effects(n)).map(|n| pad(n, view.scale));
    let pad = doc.subtree(id).iter().filter_map(reading).max().unwrap_or(0);
    let p = f64::from(pad) / view.scale.max(1e-9);
    let around = View {
        origin: (view.origin.0 - p, view.origin.1 - p),
        scale: view.scale,
        width: view.width.saturating_add(pad * 2),
        height: view.height.saturating_add(pad * 2),
    };
    let mut back = render_beneath(doc, roots, id, &around)?;
    // The layer's top-left pixel is `pad` pixels into what lies beneath.
    let pad = i32::try_from(pad).ok()?;
    let mut at = (pad, pad);
    if let Some(k) = keep {
        // Cut to the pixels whose middle is inside: the render ends there (see [`extend_edges`]).
        let px = |v: f64, from: f64, len: u32| ((v - from) * view.scale - 0.5).ceil().clamp(0.0, f64::from(len)) as i32;
        let ((ox, oy), (w, h)) = (around.origin, (back.width(), back.height()));
        let (x0, y0, x1, y1) = (px(k.x0, ox, w), px(k.y0, oy, h), px(k.x1, ox, w), px(k.y1, oy, h));
        back = back.clone_rect(tiny_skia::IntRect::from_ltrb(x0, y0, x1, y1)?)?;
        at = (pad - x0, pad - y0);
    }
    draw(&Under::new(&back, at, None))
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
