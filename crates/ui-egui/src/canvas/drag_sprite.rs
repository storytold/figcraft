//! The dragged-subtree sprite (#2033). The selection outline is drawn from the live document every
//! frame, but the canvas shows the last image the render worker finished, so while a layer is
//! dragged the content trails the outline by the render time of every pointer move. When a
//! gesture only translates plain layers ([`crate::selection_cache::moved`]), the layers are
//! rendered once into a texture of their own (the sprite) and drawn each frame at the same
//! shifted place as the outline, while the base render is made once without them
//! ([`figcraft_render::Options::skip`]) from the document the gesture started from, so no render
//! is requested again until the gesture ends.
//!
//! A layer's own effects are in the sprite. A background blur or glass in it reads what lies under
//! it where it is now (#2853): a thread of the sprite's own renders it again, from the start
//! document, for the latest place the drag moved it to, while the sprite keeps up with the pointer
//! every frame showing the last of those renders (no canvas render either way).
//!
//! The sprite draws above everything, so it stands aside once the layers would meet one the page
//! draws above them (#3051): from there the gesture keeps the old way. Blends against what lies
//! under them are approximated, and a layer that doesn't qualify (see [`plan`]) keeps the old way.

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Weak};

use egui::{Color32, Rect, pos2};
use figcraft_color::BlendMode;
use figcraft_doc::{Document, EffectKind, Node, NodeId, NodeKind};
use web_time::Instant;

use super::{CanvasState, FigApp};

/// The sprite is at most this many times the canvas in pixels.
const MAX_AREA_FACTOR: f64 = 4.0;

pub(super) struct Sprite {
    tex: egui::TextureHandle,
    /// The dragged layers.
    roots: Vec<NodeId>,
    /// Where the first of them was, in page units (the final shift is read off its move).
    root_at: (f64, f64),
    /// The page area the sprite shows when not shifted, and its pixels.
    view: figcraft_render::View,
    /// The pointer-driven shift (page units) while it drags, then the final one.
    delta: (f64, f64),
    zoom: f64,
    ppp: f32,
    /// The document the gesture started from (held, so no other document can take its address).
    base: Arc<Document>,
    /// The document and page the sprite belongs to: another one on screen ends it.
    of: (u64, NodeId),
    /// Page rectangle the layers are clipped to (the clipping frames above them).
    clip: Option<figcraft_geom::Rect>,
    /// What the layers paint, unshifted (page units), and what the page draws above them.
    bounds: figcraft_geom::Rect,
    above: Vec<figcraft_geom::Rect>,
    /// The gesture is over (or the plan stopped holding): the sprite stays until the image of the
    /// document without a skip, asked for at or after `release`, is on screen.
    ending: bool,
    release: Option<Instant>,
    /// A background blur or glass is in it: what it reads under it as it moves.
    live: Option<Live>,
}

/// A sprite with backdrop effects, rendered again as it moves (see [`live`]).
struct Live {
    /// Where the layers are now, to the thread that renders them there.
    to: Sender<(f64, f64)>,
    /// Its finished renders, and the shift each is of.
    from: Receiver<((f64, f64), egui::ColorImage)>,
    /// The shift last sent, and the one the texture shows.
    sent: (f64, f64),
    shown: (f64, f64),
}

/// Start the thread that renders the `roots` of `base` (over the `page` layers, in `bounds` at
/// `scale`) moved by each shift it is sent, the latest first; it ends with the sprite.
fn live(ctx: &egui::Context, base: &Arc<Document>, roots: &[NodeId], page: Vec<NodeId>, bounds: figcraft_geom::Rect, scale: f64) -> Option<Live> {
    let (to, shifts) = channel::<(f64, f64)>();
    let (done, from) = channel();
    let (ctx, base, roots) = (ctx.clone(), base.clone(), roots.to_vec());
    let render = move || {
        while let Ok(first) = shifts.recv() {
            let by = shifts.try_iter().last().unwrap_or(first);
            let Some(pix) = figcraft_render::render_area_moved(&base, &roots, &page, bounds, scale, by) else { continue };
            if done.send((by, crate::render_worker::screen_image(&pix, base.color_profile))).is_err() {
                return;
            }
            ctx.request_repaint();
        }
    };
    std::thread::Builder::new().name("figcraft-drag-sprite".into()).stack_size(figcraft_render::RENDER_STACK).spawn(render).ok()?;
    Some(Live { to, from, sent: (0.0, 0.0), shown: (0.0, 0.0) })
}

impl Sprite {
    /// A live sprite: ask for a render of where it is now, and show the newest one finished.
    fn follow(&mut self) {
        let Some(live) = self.live.as_mut() else { return };
        if live.sent != self.delta && live.to.send(self.delta).is_ok() {
            live.sent = self.delta;
        }
        // The same area at the same scale: as many pixels as the first render.
        if let Some((by, image)) = live.from.try_iter().last()
            && image.size == [self.view.width as usize, self.view.height as usize]
        {
            self.tex.set(image, egui::TextureOptions::LINEAR);
            live.shown = by;
        }
    }

    fn rect(&self, app: &FigApp, ppp: f32) -> Rect {
        let tl = app.to_screen(self.view.origin.0 + self.delta.0, self.view.origin.1 + self.delta.1);
        let zoom = app.session.ds().map(|d| d.view.zoom).unwrap_or(self.zoom);
        super::presented_image_rect(tl, &self.view, zoom, ppp, false)
    }
}

/// The shift a live sprite's texture shows its layers at, if it has one.
#[cfg(test)]
pub(super) fn shown_shift(app: &FigApp) -> Option<(f64, f64)> {
    app.canvas.sprite.as_ref()?.live.as_ref().map(|l| l.shown)
}

/// Where the sprite shows on screen now, if there is one (tests compare it with the outline).
#[cfg(test)]
pub(super) fn screen_rect(app: &FigApp, ppp: f32) -> Option<Rect> {
    app.canvas.sprite.as_ref().map(|s| s.rect(app, ppp))
}

/// Draw the sprite, above the canvas image.
pub(super) fn draw(app: &FigApp, painter: &egui::Painter, ppp: f32) {
    let Some(s) = &app.canvas.sprite else { return };
    let r = s.rect(app, ppp);
    let painter = match s.clip {
        Some(c) => {
            let (a, b) = (app.to_screen(c.x0, c.y0), app.to_screen(c.x1, c.y1));
            painter.with_clip_rect(painter.clip_rect().intersect(Rect::from_two_pos(a, b)))
        }
        None => painter.clone(),
    };
    painter.image(s.tex.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
}

/// A finished image of the canvas, asked for at `at`, is on screen: a sprite that is ending goes.
pub(super) fn arrived(c: &mut CanvasState, at: Instant, coarse: bool) {
    if !coarse && c.sprite.as_ref().is_some_and(|s| s.ending && s.release.is_some_and(|r| at >= r)) {
        c.sprite = None;
    }
}

/// A job without a skip was asked for at `at`: what an ending sprite waits for.
pub(super) fn released_at(c: &mut CanvasState, at: Instant) {
    if let Some(s) = c.sprite.as_mut().filter(|s| s.ending) {
        s.release = Some(at);
    }
}

/// An ending sprite no job waits on goes (nothing would ever replace it).
pub(super) fn drop_orphan(c: &mut CanvasState) {
    if c.sprite.as_ref().is_some_and(|s| s.ending && s.release.is_none()) {
        c.sprite = None;
    }
}

/// Bring the sprite in line with the gesture; the document and layers the canvas render is to be
/// made from, with the layers skipped, while it shows them.
pub(super) fn sync(app: &mut FigApp, ctx: &egui::Context, ppp: f32, max_side: u32) -> Option<(Arc<Document>, Vec<NodeId>)> {
    if cfg!(target_arch = "wasm32") {
        return None;
    }
    let Ok(ds) = app.session.ds() else {
        app.canvas.sprite = None;
        return None;
    };
    let moved = crate::selection_cache::moved(ds);
    if moved.is_none() {
        app.canvas.sprite_declined = None;
    }
    if app.canvas.sprite.as_ref().is_some_and(|s| s.of != (ds.uid, ds.page)) {
        app.canvas.sprite = None;
    }
    let zoom = ds.view.zoom;
    let view_ok = view_allows(ds);
    if let Some(s) = app.canvas.sprite.as_mut().filter(|s| !s.ending) {
        let same = moved.as_ref().filter(|(b, _)| Arc::ptr_eq(b, &s.base));
        let covered = same.is_some_and(|(_, d)| covers(s.bounds, s.clip, &s.above, *d));
        if let Some((base, d)) = same
            && zoom.to_bits() == s.zoom.to_bits()
            && ppp.to_bits() == s.ppp.to_bits()
            && view_ok
            && !covered
        {
            s.delta = *d;
            s.follow();
            return Some((base.clone(), s.roots.clone()));
        }
        // The gesture ended or the plan stopped holding (then not again in this gesture): freeze
        // where the layers are now.
        if let Some((b, _)) = same {
            app.canvas.sprite_declined = Some(Arc::downgrade(b));
        }
        match s.roots.first().filter(|r| ds.doc.contains(**r)) {
            Some(r) => {
                // Moved under a layer drawn above them: they wait at their last place clear of it,
                // since the sprite would draw over it until the in-order render shows (#3051).
                if !covered {
                    let t = ds.doc.world_transform(*r).translation();
                    s.delta = (t.x - s.root_at.0, t.y - s.root_at.1);
                }
                s.ending = true;
                s.release = None;
            }
            None => app.canvas.sprite = None,
        }
    }
    // Ending, it still asks for and shows a backdrop render of where it stopped until the canvas
    // render takes over: one still on its way would leave it showing an older place's backdrop.
    if let Some(s) = app.canvas.sprite.as_mut().filter(|s| s.ending) {
        s.follow();
    }
    let (base, _) = moved?;
    if app.canvas.sprite_declined.as_ref().is_some_and(|d| Weak::ptr_eq(d, &Arc::downgrade(&base))) || !view_ok {
        return None;
    }
    let canvas_px = f64::from(app.canvas.rect.width() * ppp) * f64::from(app.canvas.rect.height() * ppp);
    match plan(ctx, &base, &ds.selection, (ds.uid, ds.page), zoom, ppp, max_side, canvas_px) {
        Some(s) => {
            let out = (base, s.roots.clone());
            app.canvas.sprite = Some(s);
            Some(out)
        }
        None => {
            app.canvas.sprite_declined = Some(Arc::downgrade(&base));
            None
        }
    }
}

/// What the canvas shows that the sprite can't stand in for.
fn view_allows(ds: &figcraft_engine::DocState) -> bool {
    !ds.view.outlines
        && !ds.view.outlines_selection
        && !ds.view.outline_hidden
        && ds.focused().is_none()
        && ds.view.pixel_preview_scale().is_none()
        && !(ds.view.proof_srgb && !ds.doc.color_profile.is_srgb())
}

/// The largest scale `figcraft_render::render_area` renders at (it clamps to this).
const RENDER_AREA_MAX_SCALE: f64 = 64.0;

/// Normal, or the pass-through of groups and frames (which draws like it unless the layers in them blend).
fn ordinary(b: BlendMode) -> bool {
    matches!(b, BlendMode::Normal | BlendMode::PassThrough)
}

/// Whether a shadow of `n`, or of a visible layer inside it that draws through it (pass-through),
/// blends by another mode with what lies beneath, which the sprite's transparent surface doesn't hold.
fn shadow_blends_beneath(doc: &Document, n: &Node) -> bool {
    n.effects
        .iter()
        .any(|e| e.visible && matches!(&e.kind, EffectKind::DropShadow(s) | EffectKind::InnerShadow(s) if !ordinary(s.blend) && s.color.a > 0.0))
        || (n.blend == BlendMode::PassThrough && n.children.iter().filter_map(|c| doc.node(*c)).any(|c| c.visible && shadow_blends_beneath(doc, c)))
}

/// [`plain_in`] for one layer on its own.
#[cfg(test)]
fn plain(doc: &Document, id: NodeId, clip: &mut Option<figcraft_geom::Rect>) -> bool {
    plain_in(doc, id, clip, &mut Masked::default())
}

/// Per container, its layers above a mask (a mask masks the layers above it in its container),
/// worked out once for all the dragged layers: going over the siblings once per dragged layer
/// would hold up the start of a drag of thousands of them (#3414).
#[derive(Default)]
struct Masked(HashMap<NodeId, HashSet<NodeId>>);

impl Masked {
    fn above_a_mask(&mut self, doc: &Document, container: &Node, child: NodeId) -> bool {
        self.0
            .entry(container.id)
            .or_insert_with(|| container.children.iter().skip_while(|c| !doc.node(**c).is_some_and(|c| c.is_mask)).skip(1).copied().collect())
            .contains(&child)
    }
}

/// Whether layer `id` can be drawn apart from the rest: it blends normally and what it sits in is
/// plain (its own effects are drawn with it, unless a shadow blends with what lies beneath, see
/// [`shadow_blends_beneath`]). `masked` keeps what is known of the masks for the next layer.
fn plain_in(doc: &Document, id: NodeId, clip: &mut Option<figcraft_geom::Rect>, masked: &mut Masked) -> bool {
    let Some(n) = doc.node(id) else { return false };
    // Its own effects are drawn into the sprite (backdrop ones read where it is: see [`Live`]).
    if !ordinary(n.blend) || n.is_mask || shadow_blends_beneath(doc, n) {
        return false;
    }
    if n.parent.and_then(|p| doc.node(p)).is_none() {
        return false;
    }
    let mut at = n.parent;
    let mut child = id;
    while let Some(a) = at.and_then(|a| doc.node(a)) {
        // A move inside a main also changes its instances. The sprite would leave them
        // frozen in the document the drag started from (#3353).
        if matches!(a.kind, NodeKind::Component { .. }) {
            return false;
        }
        // At every level, the page included: inside a boolean result, or above a mask (a mask
        // masks the layers above it in its container), the layer doesn't draw on its own.
        if matches!(a.kind, NodeKind::BooleanOp { .. }) || masked.above_a_mask(doc, a, child) {
            return false;
        }
        if matches!(a.kind, NodeKind::Page { .. }) {
            break;
        }
        if !a.effects.is_empty() || !ordinary(a.blend) || a.opacity.is_nan() || a.opacity < 1.0 || a.is_mask {
            return false;
        }
        if a.clip && a.kind.is_frame_like() {
            // The sprite is clipped to a rectangle: a rounded frame clips to a shape it can't follow.
            if a.corners.radii.iter().any(|r| *r != 0.0) {
                return false;
            }
            // Its world box is the clip only when the frame is axis-aligned: for a rotated or skewed
            // one it is just the box around the real clip, and the layers would paint outside it.
            if !figcraft_geom::is_axis_aligned(doc.world_transform(a.id)) {
                return false;
            }
            let Some(b) = doc.world_bounds(a.id) else { return false };
            *clip = Some(clip.map_or(b, |c| c.intersect(b)));
        }
        child = a.id;
        at = a.parent;
    }
    true
}

/// Whether layers painting `bounds` (clipped to `clip`), shifted by `d`, would show over one of the
/// `above` areas, which the page draws above them.
fn covers(bounds: figcraft_geom::Rect, clip: Option<figcraft_geom::Rect>, above: &[figcraft_geom::Rect], d: (f64, f64)) -> bool {
    let at = bounds + figcraft_geom::Vec2::new(d.0, d.1);
    let at = clip.map_or(at, |c| c.intersect(at));
    above.iter().any(|a| {
        let i = a.intersect(at);
        i.width() > 0.0 && i.height() > 0.0
    })
}

/// The page areas of what draws above the `roots` (not in `sel`): at every level up to the page, the
/// visible layers painted after the one holding a root (in its parent's paint order).
///
/// Each parent is gone over once, from the lowest of its children that holds a root: with
/// thousands of layers dragged side by side, going over the siblings once per root would hold up
/// the start of every drag (#3414).
fn above(doc: &Document, roots: &[NodeId], sel: &[NodeId]) -> Vec<figcraft_geom::Rect> {
    let sel: HashSet<NodeId> = sel.iter().copied().collect();
    // The parents in the order first reached, and the children of each that hold a root.
    let mut parents: Vec<NodeId> = Vec::new();
    let mut holding: HashMap<NodeId, HashSet<NodeId>> = HashMap::new();
    for r in roots {
        let mut child = *r;
        while let Some(p) = doc.node(child).and_then(|n| n.parent).and_then(|p| doc.node(p)) {
            let held = holding.entry(p.id).or_insert_with(|| {
                parents.push(p.id);
                HashSet::new()
            });
            // Reached from here before: the levels above are already gathered.
            if !held.insert(child) || matches!(p.kind, NodeKind::Page { .. }) {
                break;
            }
            child = p.id;
        }
    }
    let mut out = Vec::new();
    for p in parents.iter().filter_map(|p| doc.node(*p)) {
        let Some(held) = holding.get(&p.id) else { continue };
        let later = p.paint_order().skip_while(|c| !held.contains(c)).skip(1);
        out.extend(later.filter(|c| !sel.contains(c) && doc.node(*c).is_some_and(|n| n.visible)).filter_map(|c| doc.world_render_bounds(c)));
    }
    out
}

/// The clipping frames above layer `id`, nearest first.
fn clippers(doc: &Document, id: NodeId) -> Vec<NodeId> {
    doc.ancestors(id).into_iter().filter(|a| doc.node(*a).is_some_and(|n| n.clip && n.kind.is_frame_like())).collect()
}

/// Render the dragged layers of `base` into a sprite, if they qualify: the roots are plain (see
/// [`plain_in`]), none inside another, and the sprite fits a texture and a few canvases of pixels.
#[allow(clippy::too_many_arguments)]
fn plan(
    ctx: &egui::Context,
    base: &Arc<Document>,
    sel: &[NodeId],
    of: (u64, NodeId),
    zoom: f64,
    ppp: f32,
    max_side: u32,
    canvas_px: f64,
) -> Option<Sprite> {
    if sel.is_empty() || !zoom.is_finite() || zoom <= 0.0 {
        return None;
    }
    // The sprite is an export-style render: on a dark interface a section in it (or under a
    // background blur or glass in it, which shows the page beneath) would show its light colours,
    // not the dark tones the canvas draws.
    if crate::theme::Tokens::get(ctx).dark {
        let section = |i: NodeId| base.node(i).is_some_and(|n| matches!(n.kind, NodeKind::Section { .. }));
        let dragged = || sel.iter().flat_map(|i| base.subtree(*i));
        let reads_page = dragged().any(|i| base.node(i).is_some_and(figcraft_render::backdrop::has_effects));
        let page = || base.page_of(sel[0]).map(|p| base.subtree(p)).unwrap_or_default();
        if dragged().any(section) || (reads_page && page().into_iter().any(section)) {
            return None;
        }
    }
    let mut clip = None;
    // Layers under different clipping frames would need a clip each; one shared (intersected) clip
    // could hide both, so the sprite stands aside.
    if let Some((first, rest)) = sel.split_first() {
        let first = clippers(base, *first);
        if rest.iter().any(|o| clippers(base, *o) != first) {
            return None;
        }
    }
    // Looked up in a set: thousands of layers can be dragged at once (#3414).
    let set: HashSet<NodeId> = sel.iter().copied().collect();
    let mut masked = Masked::default();
    for id in sel {
        if !plain_in(base, *id, &mut clip, &mut masked) || base.ancestors(*id).iter().any(|a| set.contains(a)) {
            return None;
        }
    }
    // Bottom to top, as the page draws them.
    let page = base.page_of(sel[0])?;
    let order = base.subtree(page);
    let roots: Vec<NodeId> = order.iter().copied().filter(|i| set.contains(i)).collect();
    // Not all on the page of the first (or not in the document): the old way, rather than a guessed order.
    if roots.len() != sel.len() {
        return None;
    }
    let bounds = roots.iter().filter_map(|i| base.world_render_bounds(*i)).reduce(|a, b| a.union(b))?;
    let above = above(base, &roots, sel);
    if covers(bounds, clip, &above, (0.0, 0.0)) {
        return None;
    }
    let scale = zoom * f64::from(ppp);
    // `render_area` renders at most at this scale; past it the sprite would draw smaller than the layers.
    if scale > RENDER_AREA_MAX_SCALE {
        return None;
    }
    let (w, h) = ((bounds.width() * scale).ceil(), (bounds.height() * scale).ceil());
    let side = f64::from(max_side);
    if !(w >= 1.0 && h >= 1.0 && w <= side && h <= side && w * h <= canvas_px * MAX_AREA_FACTOR) {
        return None;
    }
    let page_layers = base.node(page).map(|p| p.children.clone()).unwrap_or_default();
    let pix = figcraft_render::render_area_over(base, &roots, &page_layers, bounds, scale)?;
    // What came back is what the texture is made of: the same limits again.
    let (pw, ph) = (f64::from(pix.width()), f64::from(pix.height()));
    if !(pw <= side && ph <= side && pw * ph <= canvas_px * MAX_AREA_FACTOR) {
        return None;
    }
    let view = figcraft_render::View { origin: (bounds.x0, bounds.y0), scale, width: pix.width(), height: pix.height() };
    let tex = ctx.load_texture("figcraft-drag-sprite", crate::render_worker::screen_image(&pix, base.color_profile), egui::TextureOptions::LINEAR);
    let t = base.world_transform(roots[0]).translation();
    let reads_under =
        roots.iter().flat_map(|i| base.subtree(*i)).any(|i| base.node(i).is_some_and(|n| n.visible && figcraft_render::backdrop::has_effects(n)));
    let live = if reads_under { live(ctx, base, &roots, page_layers, bounds, scale) } else { None };
    Some(Sprite {
        tex,
        root_at: (t.x, t.y),
        roots,
        view,
        delta: (0.0, 0.0),
        zoom,
        ppp,
        base: base.clone(),
        of,
        clip,
        bounds,
        above,
        ending: false,
        release: None,
        live,
    })
}

#[cfg(test)]
mod plain_tests {
    use super::plain;
    use figcraft_engine::Session;
    use serde_json::{Value, json};

    fn id(v: &Value) -> figcraft_doc::NodeId {
        figcraft_engine::params::id_of(&v["id"]).or_else(|| figcraft_engine::params::id_of(&v["ids"][0])).unwrap()
    }

    fn rect(s: &mut Session, x: f64) -> figcraft_doc::NodeId {
        id(&s.execute("shape.rectangle", &json!({"x": x, "y": 0, "width": 40, "height": 40})).unwrap())
    }

    #[test]
    fn a_layer_in_a_group_inside_a_boolean_is_not_plain() {
        let mut s = Session::new();
        let (a, b, c) = (rect(&mut s, 0.0), rect(&mut s, 20.0), rect(&mut s, 60.0));
        let g = id(&s.execute("object.group", &json!({"ids": [a, b]})).unwrap());
        assert!(plain(s.doc().unwrap(), a, &mut None), "in a plain group it is plain");
        s.execute("bool.union", &json!({"ids": [g, c]})).unwrap();
        let doc = s.doc().unwrap();
        assert!(doc.ancestors(a).iter().any(|p| matches!(doc.node(*p).map(|n| &n.kind), Some(figcraft_doc::NodeKind::BooleanOp { .. }))));
        assert!(!plain(doc, a, &mut None), "its group sits in a boolean result");
    }

    #[test]
    fn a_layer_in_a_group_beside_a_mask_is_not_plain() {
        let mut s = Session::new();
        let m = rect(&mut s, 0.0);
        let (a, b) = (rect(&mut s, 10.0), rect(&mut s, 30.0));
        let g = id(&s.execute("object.group", &json!({"ids": [a, b]})).unwrap());
        s.execute("object.mask", &json!({"ids": [m, g]})).unwrap();
        let doc = s.doc().unwrap();
        assert!(doc.node(m).is_some_and(|n| n.is_mask), "the bottom layer masks");
        assert!(!plain(doc, a, &mut None), "its group is masked");
    }

    fn frame_with_child(s: &mut Session, props: Value) -> (figcraft_doc::NodeId, figcraft_doc::NodeId) {
        let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 200, "height": 200})).unwrap());
        s.execute("node.set", &json!({"id": f, "props": props})).unwrap();
        let c = id(&s.execute("shape.rectangle", &json!({"x": 10, "y": 10, "width": 40, "height": 40, "parent": f})).unwrap());
        (f, c)
    }

    #[test]
    fn dragging_a_component_child_shows_the_live_instance_before_release() {
        use figcraft_engine::tools::{PointerEvent, PointerKind};
        let mut s = Session::new();
        let (frame, child) = frame_with_child(&mut s, json!({"clip": false}));
        let main = id(&s.execute("component.create", &json!({"ids": [frame]})).unwrap());
        let copy = id(&s.execute("instance.place", &json!({"component": main, "x": 450, "y": 100})).unwrap());
        s.execute("select.set", &json!({"ids": [child]})).unwrap();
        s.ds_mut().unwrap().view.snap_objects = false;
        let base = s.ds().unwrap().doc.clone();
        let mirror = base.node(copy).unwrap().children[0];
        let before = base.world_bounds(mirror).unwrap();
        let at = base.world_bounds(child).unwrap().center();
        s.pointer(&PointerEvent::at(PointerKind::Down, at.x, at.y, 1.0)).unwrap();
        s.pointer(&PointerEvent::at(PointerKind::Move, at.x + 30.0, at.y + 20.0, 1.0)).unwrap();
        let ds = s.ds().unwrap();
        let (start, _) = crate::selection_cache::moved(ds).expect("a plain translation");
        assert_ne!(ds.doc.world_bounds(mirror).unwrap(), before, "the preview moved the instance child");
        let ctx = egui::Context::default();
        let sprite = |layer| super::plan(&ctx, &start, &[layer], (ds.uid, ds.page), 1.0, 1.0, 4096, 1e9);
        assert!(sprite(main).is_some(), "moving the whole main does not move its copies");
        assert!(sprite(child).is_none(), "using the start document would freeze the instance");
    }

    #[test]
    fn what_the_sprite_cannot_stand_in_for_is_not_plain() {
        let mut s = Session::new();
        let (_, c) = frame_with_child(&mut s, json!({"clip": false}));
        assert!(plain(s.doc().unwrap(), c, &mut None), "a layer in a plain frame is plain");
        for props in [
            json!({"opacity": 0.5}),
            json!({"blend": "multiply"}),
            json!({"effects": [{"type": "dropShadow", "color": "#00000066", "offset": [0, 8], "radius": 24}]}),
        ] {
            let mut s = Session::new();
            let (f, c) = frame_with_child(&mut s, props.clone());
            let n = s.doc().unwrap().node(f).unwrap();
            assert!(n.opacity < 1.0 || !n.effects.is_empty() || n.blend != figcraft_color::BlendMode::PassThrough, "{props} took");
            assert!(!plain(s.doc().unwrap(), c, &mut None), "an ancestor with {props}");
        }
    }

    #[test]
    fn a_layers_own_opacity_is_drawn_by_the_sprite() {
        // `render_area` draws the layer as the page does, its opacity included.
        let mut s = Session::new();
        let r = rect(&mut s, 0.0);
        s.execute("node.set", &json!({"id": r, "props": {"opacity": 0.5}})).unwrap();
        assert!(s.doc().unwrap().node(r).unwrap().opacity < 1.0);
        assert!(plain(s.doc().unwrap(), r, &mut None));
    }

    #[test]
    fn only_the_layers_above_a_mask_are_masked() {
        // A mask set in place (one layer, no group made): it masks the layers above it in its
        // container, as `Document::paint_runs` draws it; the layers below it draw on their own.
        let mut s = Session::new();
        let (below, m, above) = (rect(&mut s, 0.0), rect(&mut s, 50.0), rect(&mut s, 100.0));
        s.execute("object.mask", &json!({"ids": [m]})).unwrap();
        let doc = s.doc().unwrap();
        assert!(doc.node(m).is_some_and(|n| n.is_mask), "the middle layer masks in place");
        let parent = |i| doc.node(i).and_then(|n| n.parent);
        assert!(parent(below) == parent(m) && parent(above) == parent(m), "one container");
        assert!(!plain(doc, above, &mut None), "above the mask: masked");
        assert!(plain(doc, below, &mut None), "below it nothing is masked");
    }

    #[test]
    fn a_rounded_clipping_ancestor_is_not_plain_a_square_one_is_clipped_to() {
        let mut s = Session::new();
        let (f, c) = frame_with_child(&mut s, json!({"clip": true}));
        let mut clip = None;
        assert!(plain(s.doc().unwrap(), c, &mut clip));
        assert_eq!(clip, s.doc().unwrap().world_bounds(f));
        let mut s = Session::new();
        let (_, c) = frame_with_child(&mut s, json!({"clip": true, "cornerRadius": 12}));
        assert!(!plain(s.doc().unwrap(), c, &mut None), "a rounded frame clips to a shape the sprite can't follow");
    }

    #[test]
    fn a_rotated_clipping_ancestor_is_not_plain() {
        let mut s = Session::new();
        let (f, c) = frame_with_child(&mut s, json!({"clip": true}));
        assert!(plain(s.doc().unwrap(), c, &mut None), "axis-aligned: plain");
        s.execute("transform.rotate", &json!({"ids": [f], "degrees": 30})).unwrap();
        assert!(!plain(s.doc().unwrap(), c, &mut None), "its world box is not its clip");
    }

    #[test]
    fn what_draws_above_follows_a_reversed_stacking() {
        // #3051: an auto layout frame whose first child paints on top draws its children in reverse.
        let mut s = Session::new();
        let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 200, "height": 200})).unwrap());
        s.execute("node.set", &json!({"ids": [f], "props": {"layoutMode": "HORIZONTAL"}})).unwrap();
        let first = id(&s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 40, "height": 40, "parent": f})).unwrap());
        let last = id(&s.execute("shape.rectangle", &json!({"x": 50, "y": 0, "width": 40, "height": 40, "parent": f})).unwrap());
        let bounds = |doc: &figcraft_doc::Document, i| doc.world_render_bounds(i).unwrap();
        let doc = s.doc().unwrap();
        assert_eq!(super::above(doc, &[first], &[first]), vec![bounds(doc, last)], "in order: the last child is above the first");
        assert!(super::above(doc, &[last], &[last]).is_empty());
        s.execute("node.set", &json!({"ids": [f], "props": {"reverseZ": true}})).unwrap();
        let doc = s.doc().unwrap();
        assert_eq!(super::above(doc, &[last], &[last]), vec![bounds(doc, first)], "reversed: the first child is above the last");
        assert!(super::above(doc, &[first], &[first]).is_empty());
    }

    #[test]
    fn layers_under_different_clipping_frames_decline_the_sprite() {
        let ctx = egui::Context::default();
        let mut s = Session::new();
        let (_, a) = frame_with_child(&mut s, json!({"clip": true}));
        let f2 = id(&s.execute("frame.create", &json!({"x": 300, "y": 0, "width": 200, "height": 200})).unwrap());
        s.execute("node.set", &json!({"id": f2, "props": {"clip": true}})).unwrap();
        let b = id(&s.execute("shape.rectangle", &json!({"x": 310, "y": 10, "width": 40, "height": 40, "parent": f2})).unwrap());
        let base = std::sync::Arc::new(s.doc().unwrap().clone());
        let of = (0, base.page_of(a).unwrap());
        assert!(super::plan(&ctx, &base, &[a], of, 1.0, 1.0, 4096, 1e9).is_some(), "one clipping frame: a sprite");
        assert!(super::plan(&ctx, &base, &[a, b], of, 1.0, 1.0, 4096, 1e9).is_none(), "two: no shared clip");
    }

    #[test]
    fn a_section_declines_the_sprite_on_a_dark_interface() {
        let ctx = egui::Context::default();
        let mut s = Session::new();
        let sec = id(&s.execute("node.create", &json!({"type": "section", "x": 0, "y": 0, "width": 200, "height": 200})).unwrap());
        let base = std::sync::Arc::new(s.doc().unwrap().clone());
        let of = (0, base.page_of(sec).unwrap());
        assert!(super::plan(&ctx, &base, &[sec], of, 1.0, 1.0, 4096, 1e9).is_some(), "light: a sprite");
        crate::theme::apply(&ctx, crate::theme::Tokens::dark());
        assert!(super::plan(&ctx, &base, &[sec], of, 1.0, 1.0, 4096, 1e9).is_none(), "dark: the canvas draws its dark tones");
    }

    #[test]
    fn a_layer_whose_shadow_blends_by_another_mode_is_not_plain() {
        // A multiply shadow darkens what lies under it, which the sprite's transparent surface lacks.
        let mut s = Session::new();
        let r = rect(&mut s, 0.0);
        let mut doc = s.doc().unwrap().clone();
        for e in [figcraft_doc::Effect::drop_shadow(), figcraft_doc::Effect::inner_shadow()] {
            doc.node_mut(r).unwrap().effects = vec![e];
            assert!(plain(&doc, r, &mut None), "a normal shadow is drawn with the layer");
            if let figcraft_doc::EffectKind::DropShadow(sh) | figcraft_doc::EffectKind::InnerShadow(sh) =
                &mut doc.node_mut(r).unwrap().effects[0].kind
            {
                sh.blend = figcraft_color::BlendMode::Multiply;
            }
            assert!(!plain(&doc, r, &mut None), "a multiply shadow keeps the old way");
        }
    }

    #[test]
    fn a_frame_whose_child_shadow_blends_through_it_is_not_plain() {
        // The child's multiply shadow draws through a pass-through frame onto what lies beneath it.
        let mut s = Session::new();
        let (f, c) = frame_with_child(&mut s, json!({"clip": false}));
        let mut doc = s.doc().unwrap().clone();
        let mut shadow = figcraft_doc::Effect::drop_shadow();
        if let figcraft_doc::EffectKind::DropShadow(sh) = &mut shadow.kind {
            sh.blend = figcraft_color::BlendMode::Multiply;
        }
        doc.node_mut(c).unwrap().effects = vec![shadow];
        for (blend, through) in [(figcraft_color::BlendMode::PassThrough, true), (figcraft_color::BlendMode::Normal, false)] {
            doc.node_mut(f).unwrap().blend = blend;
            assert_eq!(plain(&doc, f, &mut None), !through, "{blend:?}: the frame isolates its children only when not pass-through");
        }
        doc.node_mut(f).unwrap().blend = figcraft_color::BlendMode::PassThrough;
        doc.node_mut(c).unwrap().visible = false;
        assert!(plain(&doc, f, &mut None), "a hidden child draws no shadow");
    }

    #[test]
    fn a_glass_drags_as_a_sprite_but_not_over_a_section_on_a_dark_interface() {
        // #2853: the glass is drawn into the sprite from the page under it, which on a dark
        // interface would show the section in its light colours.
        let ctx = egui::Context::default();
        let mut s = Session::new();
        id(&s.execute("node.create", &json!({"type": "section", "x": 0, "y": 0, "width": 200, "height": 200})).unwrap());
        let r = rect(&mut s, 300.0);
        let plain_base = std::sync::Arc::new(s.doc().unwrap().clone());
        s.execute("node.set", &json!({"id": r, "props": {"effects": [{"type": "glass"}]}})).unwrap();
        let base = std::sync::Arc::new(s.doc().unwrap().clone());
        assert!(!base.node(r).unwrap().effects.is_empty(), "the glass took");
        let of = (0, base.page_of(r).unwrap());
        assert!(super::plan(&ctx, &base, &[r], of, 1.0, 1.0, 4096, 1e9).is_some(), "light: a sprite");
        crate::theme::apply(&ctx, crate::theme::Tokens::dark());
        assert!(super::plan(&ctx, &plain_base, &[r], of, 1.0, 1.0, 4096, 1e9).is_some(), "dark, no backdrop effect: a sprite");
        assert!(super::plan(&ctx, &base, &[r], of, 1.0, 1.0, 4096, 1e9).is_none(), "dark: the glass shows the section");
    }

    #[test]
    fn what_draws_above_many_dragged_layers_is_gathered_once() {
        // #3414: going over the siblings once per dragged layer made the start of a drag of
        // thousands of layers hang.
        let mut s = Session::new();
        let dragged: Vec<_> = (0..12).map(|i| rect(&mut s, f64::from(i) * 50.0)).collect();
        let top = rect(&mut s, 0.0);
        let doc = s.doc().unwrap();
        assert_eq!(super::above(doc, &dragged, &dragged), vec![doc.world_render_bounds(top).unwrap()], "the one layer above them, once");
        // Every other one dragged: the undragged ones above the lowest are above too, once each.
        let every_other: Vec<_> = dragged.iter().step_by(2).copied().collect();
        let above = super::above(doc, &every_other, &every_other);
        let undragged = dragged.iter().skip(1).step_by(2).count() + 1;
        assert_eq!(above.len(), undragged, "each undragged layer above the lowest, the top one too");
    }

    #[test]
    fn a_layer_above_a_mask_among_many_declines_the_sprite() {
        // What the masks mask is worked out once for all the dragged layers: the one above the mask
        // still counts, however many come before it.
        let ctx = egui::Context::default();
        let mut s = Session::new();
        let below: Vec<_> = (0..4).map(|i| rect(&mut s, f64::from(i) * 50.0)).collect();
        let m = rect(&mut s, 200.0);
        let over = rect(&mut s, 250.0);
        s.execute("object.mask", &json!({"ids": [m]})).unwrap();
        let base = std::sync::Arc::new(s.doc().unwrap().clone());
        assert!(base.node(m).is_some_and(|n| n.is_mask), "the mask set in place");
        let of = (0, base.page_of(m).unwrap());
        assert!(super::plan(&ctx, &base, &below, of, 1.0, 1.0, 4096, 1e9).is_some(), "below the mask: a sprite");
        let with_over: Vec<_> = below.iter().copied().chain([over]).collect();
        assert!(super::plan(&ctx, &base, &with_over, of, 1.0, 1.0, 4096, 1e9).is_none(), "one above the mask: the old way");
    }
}
