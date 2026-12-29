use super::scroll::{apply_scroll, clamp_scroll, fit_viewport, raise_fixed};
use super::{
    Action, Anim, Arc, Document, Easing, HashMap, HashSet, NodeId, Presenter, Scroller, Snapshot, Transition, Trigger, Value, VecDeque, Visit, json,
};

impl Presenter {
    /// The last frame the renderer showed, which can precede the navigation destination.
    pub fn shown_frame(&self) -> Option<NodeId> {
        self.visible_frame
    }

    /// Move to the adjacent top-level frame on this page, remembering the frame being left.
    pub fn step_frame(&mut self, forward: bool, now: f64) -> bool {
        let Some(doc) = &self.doc else { return false };
        let frames = doc.top_frames(doc.page_of(self.current).unwrap_or(self.current));
        let Some(index) = frames.iter().position(|id| *id == self.current) else { return false };
        let next = if forward { frames.get(index + 1) } else { index.checked_sub(1).and_then(|i| frames.get(i)) };
        let Some(&frame) = next else { return false };
        self.go(frame, Transition::Instant, 0.0, Easing::Linear, now, true, false);
        true
    }

    /// Follow the prototype's Back action, including its overlay and history handling.
    pub fn back(&mut self, now: f64) {
        self.perform(&Action::Back, self.current, Transition::Instant, 0.0, Easing::Linear, None, now);
    }

    /// Close the top overlay; it animates out with its opening transition reversed.
    pub(super) fn close_overlay(&mut self, now: f64) -> bool {
        let Some(o) = self.overlays.pop() else { return false };
        if !matches!(o.transition, Transition::Instant) && o.dur > 0.0 {
            // An overlay closed mid-opening reverses from where it got to.
            let shown = ((now - o.opened) / o.dur).clamp(0.0, 1.0);
            self.closing.push((now - (1.0 - shown) * o.dur, o));
        }
        self.hovered.clear();
        true
    }

    /// Follow the editor's document: copy it the first time and whenever it changed, keeping the
    /// screen, the overlays and the scroll offsets that still exist (a deleted screen goes back to
    /// the start). Runtime state (variables set, variants changed) starts over from the edit.
    pub fn sync(&mut self, doc: &Arc<Document>, now: f64) {
        if self.source.as_ref().is_some_and(|s| Arc::ptr_eq(s, doc)) {
            return;
        }
        let first = self.source.is_none();
        // Use the starting page until it's deleted, then keep the surviving screen's page.
        if self.settings_page.is_none_or(|page| !doc.pages.contains(&page)) {
            self.settings_page = doc.page_of(self.current).or_else(|| doc.page_of(self.start));
        }
        self.source = Some(doc.clone());
        let copy = Document::clone(doc);
        self.original = Some(copy.clone());
        self.design = Some(copy);
        self.relayout();
        if first {
            self.arrived = now;
            self.timeline_since = now;
            return;
        }
        if !doc.contains(self.current) {
            if doc.contains(self.start) {
                self.restart(self.start, now);
            }
            return;
        }
        self.history.retain(|v| doc.contains(v.frame));
        self.overlays.retain(|o| doc.contains(o.id));
        self.closing.retain(|(_, o)| doc.contains(o.id));
        // These hold states of the document before the edit.
        self.temp = None;
        // The edit's variants replace the runtime ones: their swap times no longer apply.
        self.swapped.clear();
        self.anim = None;
        self.anim_patch = None;
        self.scroll_anim = None;
        self.stop_scrolling();
        // The edit's playback options replace what video actions set.
        self.reset_media(now);
        self.scroll.retain(|f, _| doc.contains(*f));
        if let Some(laid) = self.base() {
            let clamped: Vec<(NodeId, (f64, f64))> = self.scroll.iter().map(|(f, s)| (*f, clamp_scroll(*s, self.range(laid, *f)))).collect();
            self.scroll.extend(clamped);
        }
        self.rev += 1;
    }

    /// Lay the document out for the screen: `design` with the presented frame resized to `fit`
    /// when the prototype is responsive (its constraints and auto layout respond), instances
    /// playing their variants' interactions and fixed layers on top.
    pub(super) fn relayout(&mut self) {
        let mut d = self.design.clone();
        if let Some(d) = d.as_mut() {
            if let Some(size) = self.fit {
                figcraft_engine::cmd::proto::respond(d, self.current, size);
            }
            figcraft_engine::proto_run::play_interactions(d);
            raise_fixed(d);
        }
        self.uses_pads = d.as_ref().is_some_and(figcraft_doc::proto::uses_gamepad);
        self.doc = d;
        self.replay_timelines();
    }

    /// The timelines play on the current layout, for the screen shown.
    fn replay_timelines(&mut self) {
        self.rev += 1;
        self.timeline_frames.clear();
        self.animated = None;
        self.step_timelines();
    }

    /// After an action changed layers of `design` (since `before`): text resizes to what it shows,
    /// instances follow and auto layout reflows, as after an edit on the canvas; then
    /// [`relayout`](Self::relayout).
    pub(super) fn settle(&mut self, before: &Document) {
        if let Some(d) = self.design.as_mut() {
            figcraft_engine::normalize(d, before);
        }
        self.relayout();
    }

    /// Responsive prototypes: resize the presented frame to a screen of `size` (None: frames
    /// keep their size). Lays out again only when it changes.
    pub(super) fn respond_to(&mut self, size: Option<(f64, f64)>) {
        if self.fit != size {
            self.fit = size;
            self.relayout();
        }
    }

    /// The player's document with the Motion timelines shown at the player's clock, scroll offsets
    /// applied and the presented frame sized to the device's screen (cached per revision; a
    /// timeline's next frame is a new one).
    pub(crate) fn display(&mut self) -> Option<Document> {
        self.step_timelines();
        if let Some((r, d)) = &self.display
            && *r == self.rev
        {
            return Some(d.clone());
        }
        // After the timeline step and the layout's screen, either of which may narrow a range.
        self.clamp_settled_scroll();
        // The timeline first: scrolling then moves the animated layers with their frame, and the
        // screen clips the frame at its animated size.
        let shown = self.base()?;
        let mut d = apply_scroll(shown, &self.scroll);
        if let Some(vp) = self.screen(shown) {
            fit_viewport(&mut d, self.current, vp);
        }
        self.apply_media(&mut d);
        self.display = Some((self.rev, d.clone()));
        Some(d)
    }

    /// The player's state for `ui.inspect`.
    pub fn inspect(&self) -> Value {
        let doc = self.base();
        let pan = self.offset(Scroller::View);
        let settings = doc.map(|d| self.settings(d)).unwrap_or_default();
        json!({
            "current": self.current,
            "name": doc.and_then(|d| d.node(self.current)).map(|n| n.name.as_str()),
            "start": self.start,
            "history": self.history.iter().map(|v| v.frame).collect::<Vec<_>>(),
            "overlays": self.overlays.iter().map(|o| o.id).collect::<Vec<_>>(),
            "scroll": self.scroll.get(&self.current).map_or([0.0, 0.0], |s| [s.0, s.1]),
            "scrollRange": doc.map(|d| { let r = self.range(d, self.current); [r.0, r.1] }),
            "device": settings.device().map(|d| d.name),
            "landscape": settings.landscape(),
            "viewport": doc.and_then(|d| self.device_viewport(d)).map(|v| [v.0, v.1]),
            "scale": self.view.scale.id(),
            "deviceFrame": self.view.device_frame,
            "comments": self.view.comments,
            "hotspotHints": self.view.hotspot_hints,
            "hotspots": self.hot.iter().map(|(id, r)| json!({"id": id, "rect": [r.min.x, r.min.y, r.max.x, r.max.y]})).collect::<Vec<_>>(),
            "hotspotFlash": self.flash_until > self.clock,
            "waiting": self.waiting.len(),
            "held": self.held.iter().map(|h| h.name.as_str()).collect::<Vec<_>>(),
            "videos": self.media_json(),
            "timelines": self.timelines_json(),
            "inspect": self.view.inspect,
            "inspected": self.inspected,
            "hideUi": self.view.hide_ui,
            "deviceColor": settings.device_color().map(|c| c.name),
            "responsive": self.fit.map(|f| [f.0, f.1]),
            "frameSize": doc.and_then(|d| d.node(self.current)).map(|n| [n.width, n.height]),
            "pan": [pan.0, pan.1],
            "panRange": [self.pan_range.0, self.pan_range.1],
            "zoom": self.zoom,
            "flinging": self.fling.is_some(),
            "gamepad": self.uses_pads,
            "linkNotice": self.link_notice.as_ref().map(|(url, ..)| url),
        })
    }

    pub(super) fn snapshot(&self) -> Option<Snapshot> {
        Some(Snapshot {
            current: self.current,
            doc: self.design.clone()?,
            overlays: self.overlays.clone(),
            history: self.history.clone(),
            scroll: self.scroll.clone(),
            swapped: self.swapped.clone(),
            delays_fired: self.delays_fired.clone(),
        })
    }

    /// Start a transition from the state as it is now; call before changing the state.
    pub(super) fn begin(&mut self, transition: Transition, dur: f64, easing: Easing, now: f64) {
        let Some(from_doc) = self.display() else { return };
        let from_tex = self.textures.get(&self.current).cloned();
        self.anim = if matches!(transition, Transition::Instant) || dur <= 0.0 {
            None
        } else {
            Some(Anim { from_doc, from_frame: self.current, from_tex, transition, start: now, dur, easing, follow: None, shown: false, whole: false })
        };
        if self.anim.is_none() {
            self.anim_patch = None;
        }
    }

    fn arrive(&mut self, now: f64) {
        if let Some(doc) = self.doc.as_ref() {
            figcraft_engine::proto_run::remember_sections(doc, self.current, &mut self.sections);
        }
        self.arrived = now;
        self.timeline_since = now;
        self.delays_fired.clear();
        self.media.clear();
        self.media_seen.clear();
        self.swapped.clear();
        self.waiting.clear();
        self.hovered.clear();
        self.anim_patch = None;
        self.rev += 1;
    }

    /// Show `frame`. It starts scrolled to the top unless `preserve` keeps the scroll position of
    /// the frame being left (as far as `frame` can scroll).
    pub(super) fn go(&mut self, frame: NodeId, transition: Transition, dur: f64, easing: Easing, now: f64, remember: bool, preserve: bool) {
        self.begin(transition, dur, easing, now);
        if remember {
            self.history.push(Visit { frame: self.current, transition, dur, easing });
        }
        let kept = self.scroll.get(&self.current).copied().filter(|_| preserve);
        self.overlays.clear();
        self.scroll.clear();
        self.scroll_anim = None;
        self.stop_scrolling();
        self.pan = None;
        self.temp = None;
        self.current = frame;
        // The destination's timeline starts now, so the kept offset fits its opening pose.
        self.timeline_since = now;
        // Only a responsive layout depends on the screen shown; laying out again walks the whole document.
        if self.fit.is_some() {
            self.relayout();
        } else {
            self.replay_timelines();
        }
        if let Some(s) = kept
            && let Some(doc) = self.base()
        {
            // Without a device the screen is the window, which the next layout measures for this
            // frame; `display()` clamps the offset then.
            let to = if self.device_viewport(doc).is_some() { clamp_scroll(s, self.range(doc, frame)) } else { s };
            self.scroll.insert(frame, to);
        }
        self.arrive(now);
    }

    /// Start over at `start` with the document as the editor has it.
    pub fn restart(&mut self, start: NodeId, now: f64) {
        if start != self.start {
            self.settings_page = self.original.as_ref().and_then(|doc| doc.page_of(start));
        }
        self.start = start;
        self.current = start;
        self.sections.clear();
        self.history.clear();
        self.overlays.clear();
        self.scroll.clear();
        self.scroll_anim = None;
        self.stop_scrolling();
        self.pan = None;
        self.anim = None;
        self.temp = None;
        self.held.clear();
        self.key_queue.clear();
        // The prototype starts over: typing in a widget's field, and widget events waiting for
        // the copy it is about to drop, go with it.
        self.field_edit = None;
        self.widget_events.clear();
        self.design = self.original.clone();
        // Widget timers asked for before the restart belong to the run it ends.
        self.widget_timers = figcraft_engine::widgets::CopyTimers::default();
        self.relayout();
        self.arrive(now);
    }

    pub(super) fn revert(&mut self, now: f64) {
        let Some(t) = self.temp.take() else { return };
        // The delays fired during the temporary change: inside an instance it changed the variant
        // of, a key names the temporary variant's interaction, not the restored one's, so drop it;
        // keep the others, and put back the ones the change cleared.
        let changed: Vec<NodeId> = self.swapped.iter().filter(|(i, at)| t.snap.swapped.get(*i) != Some(*at)).map(|(i, _)| *i).collect();
        let restored = &t.snap.doc;
        let during: Vec<(NodeId, usize)> = self.delays_fired.difference(&t.snap.delays_fired).copied().collect();
        let mut fired = t.snap.delays_fired.clone();
        fired.extend(during.into_iter().filter(|(id, _)| !changed.iter().any(|i| i == id || restored.is_ancestor(*i, *id))));
        // A layer the temporary change added is gone again (and its id may be issued anew).
        fired.retain(|(id, _)| restored.contains(*id));
        self.begin(t.transition.reversed(), t.dur, t.easing, now);
        // A screen put back shows its Motion timeline from the start; a change within it leaves it.
        if t.snap.current != self.current {
            self.timeline_since = now;
        }
        self.current = t.snap.current;
        self.design = Some(t.snap.doc);
        self.relayout();
        self.overlays = t.snap.overlays;
        self.history = t.snap.history;
        self.scroll = t.snap.scroll;
        self.swapped = t.snap.swapped;
        self.delays_fired = fired;
        self.stop_scrolling();
        self.hovered.clear();
        self.rev += 1;
    }
}

impl Presenter {
    /// The frames of the flow playing: [`flow_frames`] from where it started, with the frame on
    /// screen (wherever it came from).
    pub fn flow_frames(&self) -> Vec<NodeId> {
        let mut out = self.doc.as_ref().map(|d| flow_frames(d, self.start)).unwrap_or_default();
        if !out.contains(&self.current) {
            out.push(self.current);
        }
        out
    }
}

/// The screens a flow from `start` can reach: `start`, then every frame a "Navigate to" leads to
/// from a screen already reached or from an overlay one opens (overlays themselves aren't screens),
/// in the order they are reached. A destination counts as the player shows it: a section as its
/// first frame, a layer inside a frame as that frame.
pub fn flow_frames(doc: &Document, start: NodeId) -> Vec<NodeId> {
    let no_visits = HashMap::new();
    let mut screens = vec![start];
    // What has been walked for its interactions (screens and overlays alike); a frame first opened
    // as an overlay still becomes a screen when a "Navigate to" leads there.
    let mut walked: HashSet<NodeId> = HashSet::from([start]);
    let mut queue: VecDeque<NodeId> = VecDeque::from([start]);
    while let Some(root) = queue.pop_front() {
        for id in doc.subtree(root) {
            let Some(n) = doc.node(id) else { continue };
            for it in &n.interactions {
                for a in figcraft_doc::proto::walk(&it.actions) {
                    let (dest, screen) = match a {
                        Action::Navigate { dest, .. } => {
                            let Some(top) = figcraft_engine::proto_run::navigate_target(doc, *dest, &no_visits) else { continue };
                            (top, true)
                        }
                        Action::OpenOverlay { dest, .. } | Action::SwapOverlay { dest } => (*dest, false),
                        _ => continue,
                    };
                    if !doc.contains(dest) {
                        continue;
                    }
                    if screen && !screens.contains(&dest) {
                        screens.push(dest);
                    }
                    if walked.insert(dest) {
                        queue.push_back(dest);
                    }
                }
            }
        }
    }
    screens
}

/// The soonest "after delay" interaction in `root`'s subtree that hasn't fired yet, and the seconds
/// until it's due (zero or less: due now). Timers start when the screen arrives, an overlay's when
/// it opens.
pub(crate) fn next_delay(p: &Presenter, doc: &Document, root: NodeId, now: f64) -> Option<((NodeId, usize), f64)> {
    let since = p.overlays.last().filter(|o| o.id == root).map_or(p.arrived, |o| o.opened);
    let mut next: Option<((NodeId, usize), f64)> = None;
    for id in doc.subtree(root) {
        let Some(n) = doc.node(id) else { continue };
        for (k, it) in n.interactions.iter().enumerate() {
            if let Trigger::AfterDelay { ms } = it.trigger
                && !p.delays_fired.contains(&(id, k))
            {
                // Inside an instance that changed variant, the timer starts when it did.
                let from = p.swapped.iter().filter(|(inst, _)| doc.is_ancestor(**inst, id)).fold(since, |a, (_, t)| a.max(*t));
                let due = from + f64::from(ms) / 1000.0 - now;
                if next.is_none_or(|(_, d)| due < d) {
                    next = Some(((id, k), due));
                }
            }
        }
    }
    next
}
