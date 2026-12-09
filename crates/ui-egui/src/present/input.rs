use super::actions::find_trigger;
use super::chrome::layer_at;
use super::layout::{Layout, Place, hotspots};
use super::navigate::next_delay;
use super::scroll::{COAST_MIN, DECAY_DRAG, DECAY_WHEEL, RUBBER_PTS, clamp_scroll, page_settings, rubber_band, scrollers_at, units_per_point};
use super::transition::{direction_vec, lerp};
use super::{Document, Easing, FLASH_SECS, Fling, Held, KeyEvent, KeyMods, NodeId, Pos2, Presenter, Rect, Scroller, Transition, Trigger, Vec2, vec2};
use figcraft_doc::proto::Interaction;

/// Keep a key the prototype used from reaching the editor's shortcuts.
fn consume_key(ctx: &egui::Context, key: egui::Key) {
    ctx.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Key { key: k, .. } if *k == key)));
}

/// A transition a drag started follows the pointer while it stays down, then plays on from there.
fn follow_drag(p: &mut Presenter, pos: Option<egui::Pos2>, down: bool, now: f64) {
    if let Some(a) = p.anim.as_mut()
        && let Some((from, dir, len)) = a.follow
    {
        match pos.filter(|_| down) {
            Some(q) => a.start = now - f64::from(((q - from).dot(dir) / len).clamp(0.0, 1.0)) * a.dur,
            None => a.follow = None,
        }
    }
}

/// A drag that scrolled lets go: it carries on at the pointer's speed (and springs back from
/// past the ends).
fn release_drag_scroll(p: &mut Presenter, l: &Layout, down: bool, velocity: Vec2, now: f64) {
    if !down && let Some((t, _)) = p.drag_scroll.take() {
        let u = units_per_point(t, l.scale);
        let r = p.doc.as_ref().map_or((0.0, 0.0), |b| p.limits(b, t));
        let along = |v: f32, r: f64| if r > 0.0 { -f64::from(v) * u } else { 0.0 };
        p.fling = Some(Fling { target: t, vel: (along(velocity.x, r.0), along(velocity.y, r.1)), decay: DECAY_DRAG, bounce: true, at: now });
    }
}

/// Without clicks (the comment mode) or while two fingers touch (a pinch), forget a press in
/// progress and what it began: a drag-scroll (which springs back if it was past an end) and a
/// transition following the pointer.
fn drop_press(p: &mut Presenter, l: &Layout, cancel: bool, now: f64) {
    if !cancel {
        return;
    }
    p.press = None;
    release_drag_scroll(p, l, false, Vec2::ZERO, now);
    if let Some(a) = p.anim.as_mut() {
        a.follow = None;
    }
}

/// Notes whether a finger drives the pointer (a mouse moving hands it back) and returns whether
/// two or more fingers touch. A finger has no hover: it neither enters nor leaves layers. Its
/// press can come a frame before its touch event, but unlike a mouse's it comes from nowhere: the
/// pointer had no position and doesn't move there first.
fn track_touch(p: &mut Presenter, ctx: &egui::Context) -> bool {
    let (touched, moved, pressed, here, pinch) = ctx.input(|i| {
        let touched = i.events.iter().any(|e| matches!(e, egui::Event::Touch { .. }));
        let moved = i.events.iter().any(|e| matches!(e, egui::Event::PointerMoved(_)));
        let pressed = i.events.iter().any(|e| matches!(e, egui::Event::PointerButton { pressed: true, .. }));
        (touched || i.any_touches(), moved, pressed, i.pointer.hover_pos().is_some(), i.multi_touch().is_some())
    });
    if touched || (pressed && !moved && !p.had_pointer) {
        p.touch = true;
    } else if moved {
        p.touch = false;
    }
    p.had_pointer = here;
    pinch
}

/// Enter, leave and "While hovering" on the layers under the pointer, `hits` (top-most first); a
/// finger hovers nothing. True when one fired.
fn hover(p: &mut Presenter, doc: &Document, root: NodeId, hits: &[(NodeId, Rect)], now: f64) -> bool {
    if p.touch {
        p.hovered.clear();
    }
    let hits = if p.touch { &[][..] } else { hits };
    let ids: Vec<NodeId> = hits.iter().map(|h| h.0).collect();
    let entered: Vec<(NodeId, Rect)> = hits.iter().filter(|(id, _)| !p.hovered.contains(id)).copied().collect();
    let left: Vec<NodeId> = p.hovered.iter().filter(|id| !ids.contains(id)).copied().collect();
    p.hovered = ids;
    for id in left {
        if let Some(k) = find_trigger(doc, id, |t| *t == Trigger::MouseLeave)
            && p.gesture(id, k, None, now, root)
        {
            return true;
        }
    }
    for (id, r) in &entered {
        if let Some(k) = find_trigger(doc, *id, |t| *t == Trigger::MouseEnter)
            && p.gesture(*id, k, Some(*r), now, root)
        {
            return true;
        }
    }
    // The top-most layer that reacts to hovering, if the pointer just entered it.
    p.temp.is_none()
        && !entered.is_empty()
        && hits
            .iter()
            .find_map(|(id, r)| find_trigger(doc, *id, |t| *t == Trigger::OnHover).map(|k| (*id, k, *r)))
            .is_some_and(|(id, k, r)| entered.iter().any(|e| e.0 == id) && p.fire(id, k, Some(r), now))
}

/// Scrolls the first of `targets` the wheel can still move, and smooths the wheel's speed over
/// ~50 ms whatever the frame rate.
fn wheel_scroll(p: &mut Presenter, l: &Layout, base: &Document, targets: Vec<Scroller>, wheel: Vec2, dt: f64) {
    let mut moved = None;
    for t in targets {
        let u = units_per_point(t, l.scale);
        let cur = p.offset(t);
        let next = clamp_scroll((cur.0 - f64::from(wheel.x) * u, cur.1 - f64::from(wheel.y) * u), p.limits(base, t));
        if (next.0 - cur.0).abs() > 1e-6 || (next.1 - cur.1).abs() > 1e-6 {
            p.set_offset(t, next);
            p.scroll_anim = None;
            p.fling = None;
            moved = Some((t, ((next.0 - cur.0) / dt, (next.1 - cur.1) / dt)));
            break;
        }
    }
    // The wheel's speed, smoothed over ~50 ms whatever the frame rate.
    p.wheel = moved.map(|(t, inst)| {
        let prev = p.wheel.filter(|w| w.0 == t).map_or(inst, |w| w.1);
        let a = 1.0 - (-dt / 0.05).exp();
        (t, (lerp(prev.0, inst.0, a), lerp(prev.1, inst.1, a)))
    });
}

/// A drag begun inside a mobile screen moves its content, even if the pointer leaves the
/// screen. The device body stays in place even when the drag begins outside its screen.
/// Panning the whole view remains available only without a mobile device.
fn begin_drag_scroll(p: &mut Presenter, doc: &Document, root: NodeId, place: &Place, start: Pos2, d: Vec2) {
    if let Some(base) = p.doc.clone() {
        let horizontal = d.x.abs() >= d.y.abs();
        let scrolls = scrollers_at(p, &base, doc, root, place, start);
        let on_axis = |range: (f64, f64)| if horizontal { range.0 > 0.0 } else { range.1 > 0.0 };
        let mobile = page_settings(&base, root).device().is_some_and(|device| device.rotates);
        let target = scrolls
            .iter()
            .copied()
            .find(|f| on_axis(p.range(&base, *f)))
            .or_else(|| scrolls.first().copied())
            .map(Scroller::Frame)
            .or((!mobile && p.pan_range != (0.0, 0.0)).then_some(Scroller::View));
        if let Some(t) = target {
            p.fling = None;
            p.drag_scroll = Some((t, clamp_scroll(p.offset(t), p.limits(&base, t))));
        }
    }
}

/// Dragging scrolls with the pointer; past the ends it stretches.
fn drag_scrolls(p: &mut Presenter, ctx: &egui::Context, l: &Layout, down: bool, pos: Option<Pos2>) {
    if down
        && let (Some((t, from)), Some(start), Some(q)) = (p.drag_scroll, p.press, pos)
        && let Some(base) = p.doc.as_ref()
    {
        let (d, u) = (q - start, units_per_point(t, l.scale));
        let r = p.limits(base, t);
        let limit = RUBBER_PTS * u;
        let to = (rubber_band(from.0 - f64::from(d.x) * u, r.0, limit), rubber_band(from.1 - f64::from(d.y) * u, r.1, limit));
        p.set_offset(t, to);
        p.scroll_anim = None;
        ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
    }
}

/// The player's own keys, when the prototype doesn't use them: R restarts, Z cycles the
/// full-window presenter's size options. True when `key` was used.
fn player_key(p: &mut Presenter, ctx: &egui::Context, l: &Layout, key: &egui::Key, mods: &egui::Modifiers, pane: bool, now: f64) -> bool {
    if mods.is_none() {
        match key {
            egui::Key::R => {
                p.restart(p.start, now);
                consume_key(ctx, *key);
                return true;
            }
            // (A responsive frame filling the window has no size options.)
            egui::Key::Z if !pane && (l.device.is_some() || p.fit.is_none()) => {
                p.set_scale(p.view.scale.next(l.device.is_some()));
                consume_key(ctx, *key);
                return true;
            }
            _ => {}
        }
    }
    false
}

/// The arrows (and Space or N forward) step through top-level frames when nothing else uses
/// them. True when `key` stepped.
fn step_frames(p: &mut Presenter, ctx: &egui::Context, key: &egui::Key, mods: &egui::Modifiers, now: f64) -> bool {
    let forward = match key {
        egui::Key::ArrowRight => Some(true),
        egui::Key::Space | egui::Key::N if mods.is_none() => Some(true),
        egui::Key::ArrowLeft => Some(false),
        _ => None,
    };
    if let Some(forward) = forward
        && p.overlays.is_empty()
        && let Some(base) = p.doc.as_ref()
    {
        let frames = base.top_frames(base.page_of(p.current).unwrap_or(p.current));
        if let Some(i) = frames.iter().position(|f| *f == p.current) {
            let next = if forward { frames.get(i + 1) } else { i.checked_sub(1).and_then(|j| frames.get(j)) };
            if let Some(n) = next.copied() {
                p.go(n, Transition::Instant, 0.0, Easing::Linear, now, true, false);
                consume_key(ctx, *key);
                return true;
            }
        }
    }
    false
}

/// Controller buttons the player can't take now (no frame shows, or a link notice does): their
/// presses and releases, new and queued, are dropped, and those held are let go of without playing
/// their releases, so their hold times cancel (as the keyboard's do when the player loses it).
pub(super) fn drop_pads(p: &mut Presenter) {
    p.pads.clear();
    p.key_queue.retain(|e| e.key.is_some());
    p.held.retain(|h| h.key.is_some());
}

/// Fires the soonest key/gamepad press whose hold time ran out by `at` (and that its held key
/// hasn't fired yet). True when one fired.
fn fire_due_hold(p: &mut Presenter, doc: &Document, root: NodeId, at: f64, now: f64) -> bool {
    let Some((i, id, k, due)) = next_hold(p, doc, root, at) else { return false };
    if due > HOLD_SLACK {
        return false;
    }
    p.held[i].fired.push((id, k));
    p.fire(id, k, None, now)
}

/// Some slack for the player's clock adding up frame times (seconds).
const HOLD_SLACK: f64 = 1e-6;

/// The first interaction on a layer of `root` (in layer order) that `want` takes.
fn find_key(doc: &Document, root: NodeId, want: impl Fn(&Interaction) -> bool) -> Option<(NodeId, usize)> {
    doc.subtree(root).into_iter().find_map(|id| doc.node(id)?.interactions.iter().position(&want).map(|k| (id, k)))
}

/// Whether a layer of `root` has a key/gamepad press or release on `name` pressed with `mods`.
fn owns_key(doc: &Document, root: NodeId, name: &str, mods: KeyMods) -> bool {
    find_key(doc, root, |it| it.trigger.fires_on_key(name, mods) || it.trigger.fires_on_key_release(name, mods)).is_some()
}

/// Keys the prototype has a press or release on are kept from the editor's shortcuts in the frame
/// they arrive, even when playing them waits for a later frame: those going down and up this frame
/// (`now`), and the keyboard's repeats of one held or waiting its turn (repeats neither fire again
/// nor restart a hold time). An arrow key the prototype uses never nudges the selection.
/// The decision is the one the prototype keeps: an event claimed here plays on whatever shows when
/// its turn comes, and one left to the editor never plays.
fn claim_keys(p: &mut Presenter, ctx: &egui::Context, doc: &Document, root: NodeId, repeats: &[egui::Key], now: f64) {
    let owned_down = |e: &KeyEvent| {
        e.down
            && (e.claimed
                || e.key.is_some_and(|(k, m)| owns_key(doc, root, k.name(), KeyMods { ctrl: m.ctrl, alt: m.alt, shift: m.shift, cmd: m.mac_cmd })))
    };
    // Held, or going down in the queue, as the prototype's.
    let owned: Vec<egui::Key> = p
        .held
        .iter()
        .filter(|h| h.owned)
        .filter_map(|h| h.key)
        .chain(p.key_queue.iter().filter(|e| owned_down(e)).filter_map(|e| e.key.map(|(k, _)| k)))
        .collect();
    for e in p.key_queue.iter_mut().filter(|e| e.at == now) {
        if let Some((key, _)) = e.key
            && owned.contains(&key)
        {
            e.claimed = true;
            consume_key(ctx, key);
        }
    }
    for key in repeats {
        if owned.contains(key) {
            consume_key(ctx, *key);
        }
    }
}

/// The key or controller button `name` (`key`: the keyboard's) went down with `mods`: it is held
/// from now, for hold times and its release, and a key/gamepad press on it without a hold time
/// fires. Returns whether that fired, and whether the prototype has a press or release on it.
fn key_down(p: &mut Presenter, doc: &Document, root: NodeId, name: &str, key: Option<egui::Key>, mods: KeyMods, now: f64) -> (bool, bool) {
    let used = owns_key(doc, root, name, mods);
    p.held.retain(|h| h.name != name);
    p.held.push(Held { name: name.to_string(), key, mods, since: now, fired: Vec::new(), owned: used });
    let now_one = find_key(doc, root, |it| it.hold_secs() <= 0.0 && it.trigger.fires_on_key(name, mods));
    (now_one.is_some_and(|(id, k)| p.fire(id, k, None, now)), used)
}

/// The held key or controller button `name` came back up at `at`: of the key/gamepad releases on
/// it that it was held long enough for, the one asking the longest hold fires (so a long hold
/// doesn't also play a short one's). One the player didn't see go down, or that went down as the
/// editor's, is let go of silently. True when one fired.
fn key_up(p: &mut Presenter, doc: &Document, root: NodeId, name: &str, at: f64, now: f64) -> bool {
    let Some(i) = p.held.iter().position(|h| h.name == name) else { return false };
    let h = p.held.remove(i);
    if !h.owned {
        return false;
    }
    let held_for = at - h.since + HOLD_SLACK;
    let mut best: Option<(NodeId, usize, f64)> = None;
    for id in doc.subtree(root) {
        for (k, it) in doc.node(id).map_or(&[][..], |n| &n.interactions[..]).iter().enumerate() {
            let hold = it.hold_secs();
            if hold <= held_for && it.trigger.fires_on_key_release(&h.name, h.mods) && best.is_none_or(|b| hold > b.2) {
                best = Some((id, k, hold));
            }
        }
    }
    best.is_some_and(|(id, k, _)| p.fire(id, k, None, now))
}

/// The soonest key/gamepad press with a hold time that a held key hasn't fired yet: which held
/// key, the layer and interaction, and how long until it is due (seconds; 0 or less: due). A key
/// that went down as the editor's never times a hold, even on a frame that binds it.
pub(super) fn next_hold(p: &Presenter, doc: &Document, root: NodeId, now: f64) -> Option<(usize, NodeId, usize, f64)> {
    if !p.held.iter().any(|h| h.owned) {
        return None;
    }
    let layers = doc.subtree(root);
    let mut best: Option<(usize, NodeId, usize, f64)> = None;
    for (i, h) in p.held.iter().enumerate().filter(|(_, h)| h.owned) {
        for &id in &layers {
            for (k, it) in doc.node(id).map_or(&[][..], |n| &n.interactions[..]).iter().enumerate() {
                let hold = it.hold_secs();
                if hold > 0.0 && it.trigger.fires_on_key(&h.name, h.mods) && !h.fired.contains(&(id, k)) {
                    let due = h.since + hold - now;
                    if best.is_none_or(|b| due < b.3) {
                        best = Some((i, id, k, due));
                    }
                }
            }
        }
    }
    best
}

/// Keys and controller buttons in the order they went down and up (a key the prototype has a
/// press or release on is its own; the player's keys take the others), then hold times: a
/// key/gamepad press whose key has been held its hold time fires (each once per press; letting go
/// sooner cancels it). A hold that ran out before an event fires first, even when that event lets
/// its key go. True when one fired or the player took a key: the events after it wait for the next
/// frame, played on what shows then and timed from when they happened.
fn play_keys(p: &mut Presenter, ctx: &egui::Context, l: &Layout, root: NodeId, pane: bool, now: f64) -> bool {
    let doc = &l.disp;
    while let Some(at) = p.key_queue.first().map(|e| e.at) {
        if fire_due_hold(p, doc, root, at, now) {
            return true;
        }
        let e = p.key_queue.remove(0);
        // A key left to the editor as it arrived, on an earlier frame: the editor has had it.
        if !e.claimed && e.at != now {
            continue;
        }
        if !e.down {
            if key_up(p, doc, root, &e.name, e.at, now) {
                return true;
            }
            continue;
        }
        let mods = e.key.map_or(KeyMods::default(), |(_, m)| KeyMods { ctrl: m.ctrl, alt: m.alt, shift: m.shift, cmd: m.mac_cmd });
        let (fired, used) = key_down(p, doc, root, &e.name, e.key.map(|(k, _)| k), mods, e.at);
        // Whose it is was decided as it arrived: a key the prototype took is its own for the whole
        // hold, wherever it plays (a controller button always is).
        if e.claimed
            && let Some(h) = p.held.last_mut()
        {
            h.owned = true;
        }
        if let Some((key, _)) = e.key
            && (fired || used)
        {
            // Fired, or waiting out a hold time or for its release: not the editor's.
            consume_key(ctx, key);
        }
        if fired {
            return true;
        }
        // A key the prototype doesn't use goes to the player's own keys in the frame it arrives;
        // played later, the editor has already had it.
        if let Some((key, m)) = e.key
            && !used
            && e.at == now
            && (player_key(p, ctx, l, &key, &m, pane, now) || step_frames(p, ctx, &key, &m, now))
        {
            return true;
        }
    }
    fire_due_hold(p, doc, root, now, now)
}

/// A click at `q` on a widget: its clickable part calls its plugin back (after the frame, with the
/// session), and its editable field takes typing in a box over it. Whether a widget took it.
fn widget_click(p: &mut Presenter, doc: &Document, root: NodeId, place: &Place, q: Pos2) -> bool {
    let Some(hit) = layer_at(doc, root, place, q) else { return false };
    let at = place.page(q);
    if let Some((w, target)) = figcraft_engine::widgets::target_at(doc, hit, at) {
        // A field typed in hands its value on first: the click's callback sees it in the state.
        p.end_field_edit();
        p.widget_events.push(super::WidgetEvent::Click(w, target));
        return true;
    }
    let Some(f) = figcraft_engine::widgets::field_at(doc, hit, at) else { return false };
    // The field already typed in keeps its typing; another one's value is handed on first.
    // Behind values still to reach their widgets, it opens once they did: their redraw may replace
    // the field's layer.
    if p.field_edit.as_ref().is_none_or(|e| e.layer != f) {
        p.end_field_edit();
        if p.widget_events.is_empty() {
            p.field_edit = Some(super::FieldEdit::new(doc, f));
        } else if let Some((w, field, nth)) = figcraft_engine::widgets::field_place(doc, f) {
            p.widget_events.push(super::WidgetEvent::Edit(w, field, nth));
        }
    }
    true
}

/// Pointer, wheel, keys and timers. `over_area`: the pointer is over the player; `keys_on`: the
/// player takes the keyboard; `pane`: it plays in the preview pane (which always fits).
pub(super) struct InputMode {
    pub over_area: bool,
    /// Presses reach the prototype: false in the presenter's comment mode, where a click places a
    /// comment (hover and the wheel still work).
    pub clicks: bool,
    pub keys_on: bool,
    pub pane: bool,
    pub now: f64,
}

pub(super) fn input(p: &mut Presenter, ctx: &egui::Context, l: &Layout, mode: InputMode) {
    let InputMode { over_area, clicks, keys_on, pane, now } = mode;
    let (pos, pressed, released, down, wheel, velocity, dt, (keys, repeats), focused, keys_down) = ctx.input(|i| {
        // The keyboard repeating a held key.
        let repeats: Vec<egui::Key> = i
            .events
            .iter()
            .filter_map(|e| match e {
                egui::Event::Key { key, pressed: true, repeat: true, .. } => Some(*key),
                _ => None,
            })
            .collect();
        // Keys going down and up, in order.
        let keys: Vec<(egui::Key, egui::Modifiers, bool)> = i
            .events
            .iter()
            .filter_map(|e| match e {
                egui::Event::Key { key, pressed, repeat: false, modifiers, .. } => Some((*key, *modifiers, *pressed)),
                _ => None,
            })
            .collect();
        let released = i.pointer.button_released(egui::PointerButton::Primary);
        (
            // A finger lifting takes the pointer away in the same frame: its release is still at
            // where it lifted.
            i.pointer.hover_pos().or_else(|| i.pointer.interact_pos().filter(|_| released)),
            i.pointer.button_pressed(egui::PointerButton::Primary),
            released,
            i.pointer.primary_down(),
            i.smooth_scroll_delta,
            i.pointer.velocity(),
            f64::from(i.unstable_dt).clamp(1.0 / 500.0, 0.1),
            (keys, repeats),
            i.focused,
            i.keys_down.clone(),
        )
    });
    let keys = if keys_on { keys } else { Vec::new() };
    // Keys held while the player stops taking the keyboard (and anything held while the window
    // loses the focus) are let go of without playing their releases: their hold times cancel.
    if !focused {
        p.held.clear();
        p.key_queue.clear();
    } else if !keys_on {
        p.held.retain(|h| h.key.is_none());
        p.key_queue.retain(|e| e.key.is_none());
    }
    let pinch = track_touch(p, ctx);
    let pressed = pressed && clicks && !pinch;
    // A press already in progress when the comment mode starts is dropped, so its release is no
    // click; so is one a second finger joins (a pinch neither drags, scrolls nor taps).
    drop_press(p, l, !clicks || pinch, now);
    // Controller buttons pressed while a link notice shows are dropped, as keys are.
    if p.link_notice.is_some() {
        drop_pads(p);
    }
    // Controller buttons, then keys, wait their turn in the order they went down and up.
    let pads = std::mem::take(&mut p.pads).into_iter().map(|(name, down)| KeyEvent { name, key: None, down, at: now, claimed: true });
    let keys = keys.into_iter().map(|(key, m, down)| KeyEvent { name: key.name().to_string(), key: Some((key, m)), down, at: now, claimed: false });
    p.key_queue.extend(pads.chain(keys));
    // A key let go of without its release reaching the player is no longer held (silently).
    p.held.retain(|h| h.key.is_none_or(|k| keys_down.contains(&k) || p.key_queue.iter().any(|e| e.name == h.name)));
    follow_drag(p, pos, down, now);
    let pos = pos.filter(|_| over_area || p.press.is_some());
    release_drag_scroll(p, l, down, velocity, now);
    // The active layer: the top overlay, else the frame.
    let (root, place, clip) = l.active(p.current);
    let doc = &l.disp;
    let hot = hotspots(doc, root, &place, clip);
    p.hot.clone_from(&hot);
    if keys_on {
        claim_keys(p, ctx, doc, root, &repeats, now);
    }
    if p.fire_waiting(root, now) {
        return;
    }
    // "While hovering / pressing" reverts.
    if let Some(tmp) = &p.temp {
        let leave = if tmp.press { released || !down } else { pos.is_none_or(|q| !tmp.rect.contains(q)) };
        if leave {
            p.revert(now);
            return;
        }
    }
    // The wheel scrolls the innermost frame under the pointer that can still move that way, else
    // pans a view bigger than the window. When it stops it coasts on, slowing down.
    if wheel != Vec2::ZERO
        && let Some(q) = pos
        && let Some(base) = p.doc.clone()
    {
        let mut targets: Vec<Scroller> = scrollers_at(p, &base, doc, root, &place, q).into_iter().map(Scroller::Frame).collect();
        if p.pan_range != (0.0, 0.0) {
            targets.push(Scroller::View);
        }
        wheel_scroll(p, l, &base, targets, wheel, dt);
    } else if wheel == Vec2::ZERO
        && let Some((t, v)) = p.wheel.take()
        && v.0.hypot(v.1) > COAST_MIN * units_per_point(t, l.scale)
    {
        p.fling = Some(Fling { target: t, vel: v, decay: DECAY_WHEEL, bounce: false, at: now });
    }
    let hits: Vec<(NodeId, Rect)> = hot.iter().rev().filter(|(_, r)| pos.is_some_and(|q| r.contains(q))).copied().collect();
    if !hits.is_empty() {
        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    // First (top-most) hit that has a matching trigger.
    let pick = |want: &dyn Fn(&Trigger) -> bool| -> Option<(NodeId, usize, Rect)> {
        hits.iter().find_map(|(id, r)| find_trigger(doc, *id, want).map(|k| (*id, k, *r)))
    };
    if hover(p, doc, root, &hits, now) {
        return;
    }
    // Press / drag / release.
    if pressed && pos.is_some() && over_area {
        p.press = pos;
        p.dragged = false;
        // Pressing catches a fling (one springing back from past an end carries on).
        let overscrolled = |f: &Fling| p.doc.as_ref().is_some_and(|b| clamp_scroll(p.offset(f.target), p.limits(b, f.target)) != p.offset(f.target));
        p.fling = p.fling.filter(overscrolled);
        p.wheel = None;
        if let (Some((_, _, orect)), Some(o), Some(q)) = (l.overlays.last(), p.overlays.last(), pos)
            && !orect.contains(q)
        {
            if o.close_on_outside {
                p.close_overlay(now);
                p.press = None;
                p.hovered.clear();
            }
            return;
        }
        if let Some((id, k, r)) = pick(&|t| *t == Trigger::MouseDown)
            && p.gesture(id, k, Some(r), now, root)
        {
            return;
        }
        if let Some((id, k, r)) = pick(&|t| *t == Trigger::OnPress)
            && p.fire(id, k, Some(r), now)
        {
            return;
        }
    }
    if down
        && !p.dragged
        && let (Some(start), Some(q)) = (p.press, pos)
        && start.distance(q) > 6.0
    {
        p.dragged = true;
        let at_start: Vec<(NodeId, Rect)> = hot.iter().rev().filter(|(_, r)| r.contains(start)).copied().collect();
        // A directional transition starts only on a drag its way (else the drag may scroll).
        let d = q - start;
        let drags =
            |id: NodeId| doc.node(id)?.interactions.iter().position(|it| it.trigger == Trigger::OnDrag && it.transition.accepts_drag(d.x, d.y));
        if let Some((id, k, r)) = at_start.iter().find_map(|(id, r)| drags(*id).map(|k| (*id, k, *r)))
            && p.fire(id, k, Some(r), now)
        {
            p.press = None;
            // The transition it started follows the pointer: along its direction, else the drag's
            // main axis, completing over the screen's size that way.
            if let Some(a) = p.anim.as_mut().filter(|a| a.start == now) {
                let (x, y) = a
                    .transition
                    .direction()
                    .map_or_else(|| if d.x.abs() >= d.y.abs() { (d.x.signum(), 0.0) } else { (0.0, d.y.signum()) }, direction_vec);
                let len = if x != 0.0 { l.screen.width() } else { l.screen.height() };
                a.follow = Some((start, vec2(x, y), len.max(1.0)));
            }
            return;
        }
        // A drag begun inside a mobile screen moves its content, even if the pointer leaves the
        // screen. The device body stays in place even when the drag begins outside its screen.
        // Panning the whole view remains available only without a mobile device.
        begin_drag_scroll(p, doc, root, &place, start, d);
    }
    // Dragging scrolls with the pointer; past the ends it stretches.
    drag_scrolls(p, ctx, l, down, pos);
    if released && p.press.is_some() {
        let dragged = p.dragged;
        p.press = None;
        p.dragged = false;
        p.drag_scroll = None;
        if let Some((id, k, r)) = pick(&|t| *t == Trigger::MouseUp)
            && p.gesture(id, k, Some(r), now, root)
        {
            return;
        }
        if !dragged {
            if let Some((id, k, r)) = pick(&|t| *t == Trigger::OnClick)
                && p.fire(id, k, Some(r), now)
            {
                return;
            }
            if pos.is_some_and(|q| widget_click(p, doc, root, &place, q)) {
                return;
            }
            // Clicking where nothing reacts flashes the hotspots.
            if p.view.hotspot_hints {
                p.flash_until = now + FLASH_SECS;
            }
        }
    }
    // Controller buttons and keys, then hold times.
    if play_keys(p, ctx, l, root, pane, now) {
        return;
    }
    // After delay (timers start when the frame appears; not while animating).
    if p.anim.is_none()
        && let Some(((id, k), due)) = next_delay(p, doc, root, now)
        && due <= 0.0
    {
        p.delays_fired.insert((id, k));
        p.fire(id, k, None, now);
        return;
    }
    // Video triggers (as their videos come round; not while animating), on the screen and every
    // overlay shown: the videos under the top overlay play on.
    if p.anim.is_none() {
        for r in p.media_roots() {
            if p.fire_media(doc, r, now) {
                break;
            }
        }
    }
}
