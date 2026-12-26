use std::sync::Arc;

use figcraft_doc::Node;

use super::{
    Action, Document, Easing, FrameTex, NodeId, NodeKind, OverlayAnchor, OverlayPosition, OverlayState, Presenter, Rect, ScrollAnim, Temp,
    Transition, Trigger, Waiting,
};

/// What [`Presenter::click_widgets`] did after a frame.
#[derive(Debug, Default)]
pub struct WidgetRun {
    /// What went wrong, for a toast.
    pub error: Option<String>,
    /// A click or a timer changed the player's copy: it draws again.
    pub changed: bool,
    /// How long until the copy's next widget timer is due.
    pub next: Option<std::time::Duration>,
}

#[derive(Clone, Copy)]
struct ActionTiming {
    transition: Transition,
    duration: f64,
    easing: Easing,
    rect: Option<Rect>,
    now: f64,
    depth: usize,
}

impl Presenter {
    /// A mouse enter, leave, down or up on `node` (shown on `root`) met its interaction `k`: its
    /// actions run now, or after its delay while `root` is still what shows (again once only
    /// while it waits).
    pub(super) fn gesture(&mut self, node: NodeId, k: usize, rect: Option<Rect>, now: f64, root: NodeId) -> bool {
        let delay = self.doc.as_ref().and_then(|d| d.node(node)).and_then(|n| n.interactions.get(k)).map_or(0.0, |it| it.delay_secs());
        if delay <= 0.0 {
            return self.fire(node, k, rect, now);
        }
        if !self.waiting.iter().any(|w| (w.node, w.k) == (node, k)) {
            self.waiting.push(Waiting { node, k, rect, root, due: now + delay });
        }
        false
    }

    /// Run the delayed mouse triggers that are due (those whose screen or overlay went away are
    /// dropped). True when one changed what shows.
    pub(super) fn fire_waiting(&mut self, root: NodeId, now: f64) -> bool {
        let (due, later): (Vec<Waiting>, Vec<Waiting>) = std::mem::take(&mut self.waiting).into_iter().partition(|w| w.due <= now);
        self.waiting = later;
        self.waiting.retain(|w| w.root == root);
        let mut did = false;
        for w in due.into_iter().filter(|w| w.root == root) {
            // An earlier one may have left the screen: the rest are dropped with it. The gesture
            // is long over: what these open is not the viewer's doing (#1096).
            did = did || self.fire_from(w.node, w.k, w.rect, now, false);
        }
        did
    }

    /// Run the actions of interaction `k` on `node`. `rect` is the layer's screen rect.
    pub(crate) fn fire(&mut self, node: NodeId, k: usize, rect: Option<Rect>, now: f64) -> bool {
        self.fire_from(node, k, rect, now, true)
    }

    /// [`fire`](Self::fire); `live`: the viewer's input fired it just now (not a delay it waited
    /// out). The links it opens are the viewer's own only when live from a click, press, drag or
    /// key: a delay, the pointer passing over a layer and a timed mouse trigger fire without the
    /// viewer asking for anything ([`Presenter::urls`], #1096).
    fn fire_from(&mut self, node: NodeId, k: usize, rect: Option<Rect>, now: f64, live: bool) -> bool {
        let Some(it) = self.doc.as_ref().and_then(|d| d.node(node)).and_then(|n| n.interactions.get(k)).cloned() else { return false };
        let dur = it.easing.seconds(it.duration_ms);
        let temp = match it.trigger {
            Trigger::OnHover => Some(false),
            Trigger::OnPress => Some(true),
            _ => None,
        };
        let snap = if temp.is_some() && self.temp.is_none() { self.snapshot() } else { None };
        let mut did = false;
        let first_link = self.urls.len();
        for a in &it.actions {
            did |= self.perform(a, node, it.transition, dur, it.easing, rect, now);
        }
        let asked = live
            && matches!(
                it.trigger,
                Trigger::OnClick
                    | Trigger::OnPress
                    | Trigger::OnDrag
                    | Trigger::MouseDown
                    | Trigger::MouseUp
                    | Trigger::KeyPress { .. }
                    | Trigger::KeyRelease { .. }
            );
        for link in self.urls.iter_mut().skip(first_link) {
            link.1 = asked;
        }
        if did && let (Some(press), Some(snap), Some(rect)) = (temp, snap, rect) {
            self.temp = Some(Temp { rect, press, snap, transition: it.transition, dur, easing: it.easing });
        }
        did
    }

    /// Run the widget clicks the player took and the values typed into widgets' fields, in the
    /// order they happened: each calls its plugin back on the player's copy (the prototype's own
    /// state of the widget), as on the canvas but without touching the file. Then the widget
    /// timers on the copy that are due fire (only those that asked to fire while presenting are
    /// kept).
    pub fn click_widgets(&mut self, s: &mut figcraft_engine::Session) -> WidgetRun {
        let mut run = WidgetRun::default();
        for ev in std::mem::take(&mut self.widget_events) {
            let Some(doc) = self.design.clone() else { break };
            let timers = &mut self.widget_timers;
            let done = match &ev {
                super::WidgetEvent::Click(id, target) => figcraft_engine::widgets::click_on(s, doc, *id, target, timers),
                super::WidgetEvent::Text(layer, value) => figcraft_engine::widgets::set_text_on(s, doc, *layer, value, timers),
                super::WidgetEvent::Edit(w, field, nth) => {
                    // The field as its widget is now: typing in what an earlier callback removed
                    // starts nowhere.
                    let shown = self.doc.as_ref();
                    if let Some((d, layer)) = shown.and_then(|d| Some((d, figcraft_engine::widgets::field_layer(d, (*w, field, *nth))?))) {
                        self.field_edit = Some(super::FieldEdit::new(d, layer));
                    }
                    continue;
                }
            };
            match done {
                Ok((d, _)) => {
                    self.design = Some(d);
                    self.relayout();
                    run.changed = true;
                }
                Err(e) => run.error = Some(e.to_string()),
            }
        }
        // Timers wait while a field is typed in, as on the canvas: their redraw would replace the
        // field's layer. Ending the typing runs this again, which fires them.
        let typing = self.field_edit.is_some();
        if !typing
            && self.widget_timers.due()
            && let Some(doc) = self.design.clone()
        {
            match figcraft_engine::widgets::fire_on(s, doc, &mut self.widget_timers) {
                Ok((d, fired)) => {
                    if let Some(e) = fired.iter().find_map(|f| f["error"].as_str()) {
                        run.error = Some(e.to_string());
                    }
                    run.changed |= !fired.is_empty();
                    self.design = Some(d);
                    self.relayout();
                }
                Err(e) => run.error = Some(e.to_string()),
            }
        }
        run.next = self.widget_timers.next().filter(|_| !typing);
        run
    }

    pub(crate) fn perform(&mut self, a: &Action, node: NodeId, tr: Transition, dur: f64, easing: Easing, rect: Option<Rect>, now: f64) -> bool {
        self.perform_at(a, node, ActionTiming { transition: tr, duration: dur, easing, rect, now, depth: 0 })
    }

    /// One action; `depth` counts the conditional actions it is inside.
    fn perform_at(&mut self, a: &Action, node: NodeId, timing: ActionTiming) -> bool {
        let ActionTiming { transition: tr, duration: dur, easing, rect, now, depth } = timing;
        let Some(doc) = self.doc.clone() else { return false };
        match a {
            Action::Navigate { dest, preserve_scroll } => {
                let Some(top) = figcraft_engine::proto_run::navigate_target(&doc, *dest, &self.sections) else { return false };
                if !doc.contains(top) || (top == self.current && self.overlays.is_empty()) {
                    return false;
                }
                self.go(top, tr, dur, easing, now, true, *preserve_scroll);
                true
            }
            Action::Back => {
                if self.close_overlay(now) {
                    return true;
                }
                match self.history.pop() {
                    Some(v) => {
                        self.go(v.frame, v.transition.reversed(), v.dur, v.easing, now, false, false);
                        true
                    }
                    None => false,
                }
            }
            Action::ScrollTo { dest, offset } => {
                let frames = self.base().map(|b| self.scroll_to_layer(b, *dest, *offset)).unwrap_or_default();
                if frames.is_empty() {
                    return false;
                }
                if matches!(tr, Transition::Instant) || dur <= 0.0 {
                    self.scroll.extend(frames.iter().map(|(f, _, to)| (*f, *to)));
                    self.rev += 1;
                } else {
                    self.scroll_anim = Some(ScrollAnim { frames, start: now, dur, easing });
                }
                true
            }
            Action::OpenOverlay { dest, position, close_on_outside, background, offset, anchor } => {
                let at = self.page_rect(rect);
                if !doc.contains(*dest) {
                    return false;
                }
                self.delays_fired.retain(|(id, _)| !doc.is_ancestor(*dest, *id));
                self.reset_media_in(&doc, *dest);
                self.overlays.push(OverlayState {
                    id: *dest,
                    position: *position,
                    close_on_outside: *close_on_outside,
                    background: *background,
                    anchor: at,
                    offset: *offset,
                    anchor_to: *anchor,
                    opened: now,
                    transition: tr,
                    dur,
                    easing,
                });
                self.hovered.clear();
                true
            }
            Action::SwapOverlay { dest } => {
                let at = self.page_rect(rect);
                if !doc.contains(*dest) {
                    return false;
                }
                self.delays_fired.retain(|(id, _)| !doc.is_ancestor(*dest, *id));
                self.reset_media_in(&doc, *dest);
                match self.overlays.last_mut() {
                    Some(o) => {
                        o.id = *dest;
                        o.opened = now;
                        o.transition = tr;
                        o.dur = dur;
                        o.easing = easing;
                    }
                    None => self.overlays.push(OverlayState {
                        id: *dest,
                        position: OverlayPosition::Center,
                        close_on_outside: true,
                        background: None,
                        anchor: at,
                        offset: None,
                        anchor_to: OverlayAnchor::Screen,
                        opened: now,
                        transition: tr,
                        dur,
                        easing,
                    }),
                }
                self.hovered.clear();
                true
            }
            Action::CloseOverlay => self.close_overlay(now),
            Action::OpenUrl { url, new_tab } => {
                // The URL comes from the document and this action fires from whatever trigger the
                // prototype sets, including a delay, so no click is implied: only a web or mail
                // link is kept, as not the viewer's doing until `fire_from` says otherwise.
                if figcraft_engine::doc_urls::openable(url) {
                    self.urls.push((url.clone(), false, *new_tab));
                }
                true
            }
            Action::ChangeTo { dest } => {
                let Some(inst) = figcraft_engine::proto_run::change_to_target(&doc, node, *dest) else { return false };
                if !doc.contains(*dest) {
                    return false;
                }
                self.begin(tr, dur, easing, now);
                let Some(d) = self.design.as_mut() else { return false };
                let before = d.clone();
                if let Some(n) = d.node_mut(inst)
                    && let NodeKind::Instance { component, .. } = &mut n.kind
                {
                    *component = *dest;
                }
                // `settle` rebuilds a nested copy through the instances around it, and one whose main
                // is gone keeps its layers as they are.
                let orphaned = d
                    .ancestors(inst)
                    .into_iter()
                    .any(|a| matches!(d.node(a).map(|n| &n.kind), Some(NodeKind::Instance { component, .. }) if !d.contains(*component)));
                self.settle(&before);
                // Rebuild that copy itself and settle again so layout follows its new size. With no
                // main layer to compare against, normalising takes the variant's look for overrides:
                // keep the copy's own, or changing back would keep that look.
                if orphaned && let Some(d) = self.design.as_mut() {
                    let rebuilt = d.clone();
                    figcraft_engine::components::sync_instance(d, inst);
                    let own: Vec<_> = d.subtree(inst).into_iter().filter_map(|i| d.node(i).map(|n| (i, n.overrides.clone()))).collect();
                    self.settle(&rebuilt);
                    if let Some(d) = self.design.as_mut() {
                        for (i, o) in own {
                            if let Some(n) = d.node_mut(i) {
                                n.overrides = o;
                            }
                        }
                        d.take_dirty();
                    }
                }
                // The new variant's After delay interactions are fresh: they count from now.
                self.delays_fired.retain(|(id, _)| !doc.is_ancestor(inst, *id));
                self.swapped.insert(inst, now);
                true
            }
            Action::SetVariable { variable, value, expr } => {
                let Some(d) = self.design.as_mut() else { return false };
                let before = d.clone();
                let set = figcraft_engine::proto_run::set_variable(d, node, variable, value, expr.as_ref());
                if set {
                    self.settle(&before);
                }
                set
            }
            Action::SetVariableMode { collection, mode } => {
                let Some(d) = self.design.as_mut() else { return false };
                let before = d.clone();
                let set = figcraft_engine::proto_run::set_mode_by_id(d, self.current, collection, mode);
                if set {
                    self.settle(&before);
                }
                set
            }
            Action::Conditional { blocks } => {
                if depth >= figcraft_doc::proto::MAX_ACTION_DEPTH {
                    return false;
                }
                // Evaluated now: earlier actions of the interaction may have changed variables.
                let mut did = false;
                for inner in figcraft_engine::proto_run::branch(&doc, node, blocks) {
                    did |= self.perform_at(&inner, node, ActionTiming { depth: depth + 1, ..timing });
                }
                did
            }
            Action::Video { dest, op, secs } => self.video_action(&doc, *dest, *op, *secs, now),
        }
    }

    /// Seconds into the frame's animated GIFs and code shaders with the pointer they read, and the
    /// picture of them showing (see [`Self::texture`]).
    pub(super) fn frame_clock(&self, ctx: &egui::Context, doc: &Document, id: NodeId, now: f64) -> (figcraft_render::Live, Option<(u64, f64)>) {
        // Animated GIFs play from when the frame arrived: a new texture when one of them moves on,
        // and a wake-up for that moment (nothing else draws frames while it shows). egui wakes a
        // display frame before the time asked for, a little earlier still at times: ask that much
        // later, and count a frame due within a few milliseconds as due.
        let t = self.media_clock(doc, id, now);
        let mut clock = figcraft_render::images::animation_clock(doc, id, t);
        // A video held still has nothing due.
        if let Some((_, next)) = clock.filter(|c| c.1.is_finite()) {
            crate::repaint_in(ctx, next + f64::from(ctx.input(|i| i.predicted_dt)));
        }
        let pointer = self.pointers.iter().find(|(root, _)| *root == id).map(|(_, at)| *at);
        // A shader reading time draws a new picture every display frame, one reading the pointer
        // each time the pointer moves (or leaves).
        let (time, follows) = figcraft_render::shader::reads_live(doc, id);
        let mut mix = |bits: u64| {
            let (key, next) = clock.unwrap_or((0, f64::INFINITY));
            clock = Some((key.wrapping_mul(31).wrapping_add(bits), next));
        };
        if time {
            mix(t.to_bits());
            ctx.request_repaint();
        }
        if follows {
            let (x, y) = pointer.map_or((f64::NAN, f64::NAN), |p| (p.x, p.y));
            mix(x.to_bits());
            mix(y.to_bits());
        }
        (figcraft_render::Live { time: t, pointer }, clock)
    }

    /// The part of the frame `id` (its whole texture covering `whole`, page units) in view
    /// (`visible`) at the full pixel scale `px`, for a frame whose whole texture is capped below it
    /// (see [`detail_plan`]). It is rendered on a worker ([`super::detail`]) once the view is still
    /// (not `moving`); until it arrives the last detail at this scale stands in while it covers the
    /// whole view (a step behind after an edit or a GIF's next frame), else the capped texture
    /// shows alone (no sharp edge across the view).
    pub(super) fn detail_texture(
        &mut self,
        ctx: &egui::Context,
        doc: &Document,
        id: NodeId,
        px: f64,
        whole: figcraft_geom::Rect,
        visible: figcraft_geom::Rect,
        moving: bool,
        now: f64,
    ) -> Option<FrameTex> {
        // Converted back from the screen, the view can stand a rounding error outside the frame,
        // which a detail (always inside the frame) never covers: a still view would then render a
        // new detail every frame.
        let visible = visible.intersect(whole);
        let (live, clock) = self.frame_clock(ctx, doc, id, now);
        let key = (self.rev, px.to_bits(), clock.map_or(0, |c| c.0));
        let covers = |b: &figcraft_geom::Rect| b.x0 <= visible.x0 && b.y0 <= visible.y0 && b.x1 >= visible.x1 && b.y1 >= visible.y1;
        self.take_detail(ctx);
        // Text laid out before a font loaded is stale: a detail asked then is asked again. Read
        // before the request, so a font loading while the worker renders leaves it stale.
        let fonts = figcraft_text::layout_generation();
        let asked = self.detail_asked.is_some_and(|a| a.id == id && a.key == key && a.fonts == fonts && covers(&a.bounds));
        // A detail of this view still rendering is waited for, not replaced, when only its GIFs or
        // code shaders moved on: replaced every display frame, a render slower than one would never
        // be shown. The details then advance as fast as they render.
        let rendering = self.detail_asked.is_some_and(|a| {
            a.id == id
                && a.key.0 == key.0
                && a.key.1 == key.1
                && a.fonts == fonts
                && covers(&a.bounds)
                && self.detail_worker.as_ref().is_some_and(|w| w.waiting(a.seq))
        });
        let side = ctx.input(|i| i.max_texture_side) as f64 - 2.0;
        // No detail is needed (the frame now fits one texture, or none of it is in view): an
        // earlier one at this scale must not stand in over the whole-frame texture.
        let rect = detail_plan(whole, visible, px, side)?;
        if !moving && !asked && !rendering {
            let ask = super::detail::Ask { doc: doc.clone(), id, rect, scale: texture_scale_for(rect, px, side), live };
            let seq = self.detail_worker.get_or_insert_with(|| super::detail::DetailWorker::new(ctx)).submit(ask);
            self.detail_asked = Some(super::detail::Asked { seq, id, key, bounds: rect, fonts });
            self.take_detail(ctx);
        }
        // A detail drawn before the Motion timeline's current frame shows the layers where they
        // were: the whole-frame texture, which is current, shows alone instead.
        let timeline_rev = self.timeline_rev;
        self.detail.as_ref().filter(|(did, d)| *did == id && d.key.1 == key.1 && d.key.0 >= timeline_rev && covers(&d.bounds)).map(|(_, d)| d.clone())
    }

    /// The worker's answer to the last detail asked, as the detail (none when it failed: the capped
    /// texture then shows, and the same request is not asked again).
    fn take_detail(&mut self, ctx: &egui::Context) {
        if let Some(answer) = self.detail_worker.as_mut().and_then(super::detail::DetailWorker::poll) {
            self.use_detail(ctx, answer);
        }
    }

    fn use_detail(&mut self, ctx: &egui::Context, answer: super::detail::Answer) {
        let Some(super::detail::Asked { seq, id, key, bounds, fonts }) = self.detail_asked else { return };
        if answer.seq != seq {
            return;
        }
        self.detail = answer.image.map(|img| {
            let tex = ctx.load_texture(format!("present-detail-{}", id.0), img, egui::TextureOptions::LINEAR);
            (id, FrameTex { key, tex, bounds, doc: None, fonts, used: 0 })
        });
    }

    /// Wait for the detail asked last and take it (tests: the worker renders on its own thread).
    #[cfg(test)]
    pub(super) fn settle_detail(&mut self, ctx: &egui::Context) {
        if let Some(answer) = self.detail_worker.as_mut().and_then(super::detail::DetailWorker::wait) {
            self.use_detail(ctx, answer);
        }
    }

    pub(super) fn texture(&mut self, ctx: &egui::Context, doc: &Document, id: NodeId, px_scale: f64, now: f64) -> Option<FrameTex> {
        self.texture_tick += 1;
        let tick = self.texture_tick;
        let (live, clock) = self.frame_clock(ctx, doc, id, now);
        let key = (self.rev, px_scale.to_bits(), clock.map_or(0, |c| c.0));
        // Text drawn with fonts since added lays out differently. Read before the render, so a font
        // that loads during it makes the texture stale rather than passing as current.
        let fonts = figcraft_text::layout_generation();
        if let Some(cached) = self.textures.get_mut(&id)
            && cached.key.1 == key.1
            && cached.key.2 == key.2
            && cached.fonts == fonts
            && (cached.key.0 == key.0 || cached.doc.as_deref().is_some_and(|old| same_picture(old, doc, id)))
        {
            // An edit elsewhere leaves the frame as it was: the texture stands, and the next edit is
            // compared with the same picture.
            cached.key.0 = key.0;
            cached.used = tick;
            return Some(cached.clone());
        }
        let bounds = figcraft_render::export_bounds(doc, id)?;
        let pix = figcraft_render::render_node_at(doc, id, texture_scale(ctx, bounds, px_scale), live)?;
        let img = crate::render_worker::screen_image(&pix, doc.color_profile);
        #[cfg(test)]
        self.uploaded.push((Some(id), img.clone()));
        let tex = ctx.load_texture(format!("present-{}", id.0), img, egui::TextureOptions::LINEAR);
        let ft = FrameTex { key, tex, bounds, doc: Some(Arc::new(doc.clone())), fonts, used: tick };
        self.textures.insert(id, ft.clone());
        self.evict_textures(id);
        Some(ft)
    }

    /// Keeps at most [`MAX_TEXTURES`] whole-frame textures, the least recently drawn let go first.
    /// Each keeps the document it was drawn from, so an unbounded set would hold a copy per frame
    /// presented; a frame let go is only drawn again, which costs time.
    fn evict_textures(&mut self, keep: NodeId) {
        while self.textures.len() > MAX_TEXTURES {
            let Some(old) =
                self.textures.iter().filter(|(id, _)| **id != keep && **id != self.current).min_by_key(|(_, t)| t.used).map(|(id, _)| *id)
            else {
                break;
            };
            self.textures.remove(&old);
        }
    }
}

/// The most containers above a frame [`same_picture`] looks through.
const MAX_DEPTH: usize = 1024;

/// Frame `id` draws the same in `a` and `b`: its layers, the containers it sits in (each one as it
/// is: a turn, a fade, a clip or a variable mode there changes its pixels), and the file's variables,
/// styles, colour profile and images (compared by their size and bytes) are the same. A change to a
/// node it doesn't contain, or to another frame, leaves it the same, except a pattern fill's source:
/// a pattern draws the layer it names wherever that is, so a frame with a pattern is never the same.
pub(crate) fn same_picture(a: &Document, b: &Document, id: NodeId) -> bool {
    // Images compare by key, size and bytes (`ImageData`'s equality): a key that isn't a content hash
    // doesn't promise its bytes, and a collaborator can give an image new bytes or a new size under it.
    if a.variables != b.variables || a.styles != b.styles || a.color_profile != b.color_profile || a.images != b.images {
        return false;
    }
    let (mut pa, mut pb) = (a.node(id).and_then(|n| n.parent), b.node(id).and_then(|n| n.parent));
    for _ in 0..MAX_DEPTH {
        match (pa.and_then(|p| a.node(p)), pb.and_then(|p| b.node(p))) {
            (None, None) => break,
            (Some(x), Some(y)) if pa == pb && x == y => (pa, pb) = (x.parent, y.parent),
            _ => return false,
        }
    }
    // A chain longer than the walk has ancestors nobody compared.
    if pa.is_some() || pb.is_some() {
        return false;
    }
    // A layer an edit didn't touch is the same shared node in both: no need to compare it.
    let same = |x: Option<&Node>, y: Option<&Node>| match (x, y) {
        (Some(x), Some(y)) => std::ptr::eq(x, y) || x == y,
        (x, y) => x == y,
    };
    let (sa, sb) = (a.subtree(id), b.subtree(id));
    let patterned = |d: &Document, ids: &[NodeId]| {
        ids.iter().any(|x| d.node(*x).is_some_and(|n| figcraft_render::retained::pattern_sources_of(n).next().is_some()))
    };
    if patterned(a, &sa) || patterned(b, &sb) {
        return false;
    }
    // A frame's edges snap to the sibling boxes that meet them (see `snapped_box`): such a sibling
    // that moves, resizes or changes its fill or opacity changes the frame's pixels, though the frame
    // didn't change. Only siblings within a unit of the frame can meet its edges (the snap tolerance
    // is far smaller), so the others are left out.
    if let Some((frame, _)) = a.node(id).and_then(figcraft_render::retained::snap_edge_of) {
        let near = |e: Option<(figcraft_geom::Rect, bool)>| {
            e.is_some_and(|(r, _)| r.x0 <= frame.x1 + 1.0 && r.x1 >= frame.x0 - 1.0 && r.y0 <= frame.y1 + 1.0 && r.y1 >= frame.y0 - 1.0)
        };
        let siblings = a.node(id).and_then(|n| n.parent).and_then(|p| a.node(p)).map_or(&[][..], |p| p.children.as_slice());
        let others = || siblings.iter().filter(|c| **c != id);
        let edge = |d: &Document, c: &NodeId| d.node(*c).and_then(figcraft_render::retained::snap_edge_of);
        // A neighbour that meets the frame's edges can share one merged edge with others on its
        // line, and the merged edge's opacity is all of theirs. So once one meets it, every
        // sibling counts, not only the ones that meet it.
        let meets = others().any(|c| near(edge(a, c)) || near(edge(b, c)));
        if meets && others().any(|c| edge(a, c) != edge(b, c)) {
            return false;
        }
    }
    sa.len() == sb.len() && sa.iter().zip(&sb).all(|(x, y)| x == y && same(a.node(*x), b.node(*y)))
}

/// The most whole-frame textures the presenter keeps (see [`Presenter::evict_textures`]).
pub(super) const MAX_TEXTURES: usize = 16;

/// The most pixels a presented frame's texture holds (bigger prototypes, at 100% or filling the
/// window, are drawn from a smaller texture scaled up).
const MAX_TEXTURE_PIXELS: f64 = 16_777_216.0;

/// The most pixels a detail's margin grows it to (see [`detail_plan`]): half the whole-frame cap,
/// since the whole texture, the detail texture and the worker's render and its converted image of
/// the detail are held at once (#2879).
const MAX_DETAIL_PIXELS: f64 = MAX_TEXTURE_PIXELS / 2.0;

/// The pixel scale, at most `px`, at which `bounds` makes a texture the GPU takes (no side past
/// its limit) of at most [`MAX_TEXTURE_PIXELS`].
pub(super) fn texture_scale(ctx: &egui::Context, bounds: figcraft_geom::Rect, px: f64) -> f64 {
    texture_scale_for(bounds, px, ctx.input(|i| i.max_texture_side) as f64 - 2.0)
}

/// [`texture_scale`] for a GPU taking textures up to `side` pixels a side.
pub(super) fn texture_scale_for(bounds: figcraft_geom::Rect, px: f64, side: f64) -> f64 {
    let (w, h) = (bounds.width().max(1.0), bounds.height().max(1.0));
    let s = px.min(side / w.max(h)).min((MAX_TEXTURE_PIXELS / (w * h)).sqrt());
    if s.is_finite() && s > 0.0 { s } else { 1e-3 }
}

/// The page area to draw at the full pixel scale `px` over the whole frame's capped texture, when
/// that texture is below `px`: the part in `visible` with a margin (a quarter of its size each
/// way, shrunk until the area makes a texture the GPU takes of at most [`MAX_DETAIL_PIXELS`]),
/// inside `bounds`. `None` when the whole frame is already at `px`, or nothing of it is in view.
/// When the view alone is past the caps it is returned all the same, and drawn at the scale
/// [`texture_scale_for`] gives it (so a view up to [`MAX_TEXTURE_PIXELS`] stays at `px`). Its
/// edges sit on the device pixels counted from `bounds`' corner, where the whole frame's texture
/// starts, so drawn on whole device pixels the two line up (#3049).
pub(super) fn detail_plan(bounds: figcraft_geom::Rect, visible: figcraft_geom::Rect, px: f64, side: f64) -> Option<figcraft_geom::Rect> {
    if texture_scale_for(bounds, px, side) >= px || !(px.is_finite() && px > 0.0) {
        return None;
    }
    let view = visible.intersect(bounds);
    if !(view.width() > 0.0 && view.height() > 0.0 && view.width().is_finite() && view.height().is_finite()) {
        return None;
    }
    // Grown out to the grid (never inside the view, so a still view keeps being covered).
    let on_grid = |r: figcraft_geom::Rect| {
        let (o, px1) = ((bounds.x0, bounds.y0), 1.0 / px);
        let (x0, y0) = (o.0 + ((r.x0 - o.0) * px).floor() * px1, o.1 + ((r.y0 - o.1) * px).floor() * px1);
        let (x1, y1) = (o.0 + ((r.x1 - o.0) * px).ceil() * px1, o.1 + ((r.y1 - o.1) * px).ceil() * px1);
        figcraft_geom::Rect::new(x0.min(r.x0), y0.min(r.y0), x1.max(r.x1).min(bounds.x1), y1.max(r.y1).min(bounds.y1))
    };
    let fits = |r: &figcraft_geom::Rect| r.width() * px <= side && r.height() * px <= side && r.area() * px * px <= MAX_DETAIL_PIXELS;
    let mut margin = 0.25;
    for _ in 0..8 {
        let r = on_grid(view.inflate(view.width() * margin, view.height() * margin).intersect(bounds));
        if fits(&r) {
            return Some(r);
        }
        margin /= 2.0;
    }
    Some(on_grid(view))
}

/// The first interaction index on `id` whose trigger satisfies `want`.
pub(super) fn find_trigger(doc: &Document, id: NodeId, want: impl Fn(&Trigger) -> bool) -> Option<usize> {
    doc.node(id)?.interactions.iter().position(|it| want(&it.trigger))
}
