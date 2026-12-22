//! The stamp and emote wheel (hold Y over a board: the stamps on an outer ring, the emotes on an
//! inner one; over a design file in a live session: the emotes alone) and the emote bursts it and
//! others in the live session start. A stamp goes on through `board.stamp`, as from the Stamp tool;
//! an emote plays through `board.emote` on a board and `collab.emote` in a design file, and one
//! picked with a click goes on playing at the pointer while the button stays down.

use egui::{Color32, CornerRadius, Event, Key, Pos2, Rect, Sense, Stroke, Vec2, pos2, vec2};
use figcraft_doc::{NodeId, Stamp};
use figcraft_engine::board::{EMOTE_GAP, EMOTE_SECS, Emote};
use figcraft_geom::BezPath;
use serde_json::json;

use crate::FigApp;
use crate::a11y;
use crate::board_bar::{Mark, paint_choice};
use crate::i18n::{tr, tr_noop};
use crate::icons;
use crate::theme::{Tokens, semibold};

/// The held key that opens the wheel (E is the Eraser's on boards).
pub const KEY: Key = Key::Y;
/// The empty middle (a release there cancels), the emote ring's outer edge and the stamp ring's.
const HOLE: f32 = 28.0;
const INNER: f32 = 74.0;
const OUTER: f32 = 126.0;
/// A release this soon after the press (with nothing picked) leaves the wheel open, for a click
/// or the keys (seconds).
const TAP: f64 = 0.3;

/// What a segment of the wheel holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Stamp(Stamp),
    Emote(Emote),
}

/// The segments in keyboard order: on a board the stamps (outer ring), then the emotes (inner ring);
/// elsewhere the emotes alone.
pub fn slots(board: bool) -> impl Iterator<Item = Slot> {
    let stamps: &[Stamp] = if board { &Stamp::ALL } else { &[] };
    stamps.iter().copied().map(Slot::Stamp).chain(Emote::ALL.into_iter().map(Slot::Emote))
}

/// How many stamps the wheel has: a board's all of them, a design file's none.
fn stamps_in(board: bool) -> usize {
    if board { Stamp::ALL.len() } else { 0 }
}

/// How many segments the wheel has.
fn count(board: bool) -> usize {
    stamps_in(board) + Emote::ALL.len()
}

/// The wheel's outer edge: the stamp ring's on a board, else the emote ring's.
fn edge(board: bool) -> f32 {
    if board { OUTER } else { INNER }
}

impl Slot {
    /// Its name for screen readers and under the wheel.
    pub fn name(self) -> &'static str {
        tr(match self {
            Slot::Stamp(Stamp::ThumbsUp) => tr_noop("Thumbs up stamp"),
            Slot::Stamp(Stamp::Heart) => tr_noop("Heart stamp"),
            Slot::Stamp(Stamp::PlusOne) => tr_noop("Plus one stamp"),
            Slot::Stamp(Stamp::Star) => tr_noop("Star stamp"),
            Slot::Stamp(Stamp::Question) => tr_noop("Question stamp"),
            Slot::Stamp(Stamp::Check) => tr_noop("Check stamp"),
            Slot::Emote(Emote::Heart) => tr_noop("Heart emote"),
            Slot::Emote(Emote::ThumbsUp) => tr_noop("Thumbs up emote"),
            Slot::Emote(Emote::Laugh) => tr_noop("Laugh emote"),
            Slot::Emote(Emote::Fire) => tr_noop("Fire emote"),
            Slot::Emote(Emote::Clap) => tr_noop("Clap emote"),
        })
    }

    /// Its ring (radii) and its place on it: (inner radius, outer radius, index, count).
    fn ring(i: usize, board: bool) -> (f32, f32, usize, usize) {
        let stamps = stamps_in(board);
        if i < stamps { (INNER, OUTER, i, stamps) } else { (HOLE, INNER, i - stamps, Emote::ALL.len()) }
    }
}

/// The middle of segment `i`'s arc, as an angle (radians, clockwise from straight up on screen).
fn angle_of(i: usize, board: bool) -> f32 {
    let (_, _, k, n) = Slot::ring(i, board);
    k as f32 * std::f32::consts::TAU / n as f32
}

/// The segment at `offset` from the middle of a board's wheel (`board`) or a design file's: by the
/// ring its distance falls in (past the outer edge still the outer ring's), then its angle. None in
/// the middle.
pub fn slot_at(offset: Vec2, board: bool) -> Option<usize> {
    let r = offset.length();
    if r < HOLE {
        return None;
    }
    let (first, n) = if r < INNER || !board { (stamps_in(board), Emote::ALL.len()) } else { (0, Stamp::ALL.len()) };
    let a = offset.x.atan2(-offset.y).rem_euclid(std::f32::consts::TAU);
    let step = std::f32::consts::TAU / n as f32;
    Some(first + ((a / step).round() as usize) % n)
}

/// The segment a click at `offset` from the wheel's middle lands on: None in the middle or
/// outside the wheel.
pub fn click_at(offset: Vec2, board: bool) -> Option<usize> {
    if offset.length() > edge(board) {
        return None;
    }
    slot_at(offset, board)
}

/// The open wheel.
#[derive(Clone, Copy, Debug)]
pub struct Wheel {
    /// Its middle on screen, and the page point it places at.
    pub at: Pos2,
    page: (f64, f64),
    /// The document and page it was opened on: it closes when either changes.
    of: (u64, NodeId),
    /// The highlighted segment.
    pub hi: Option<usize>,
    opened: f64,
    /// The key is still down since it opened it.
    held: bool,
    pointer: Option<Pos2>,
    /// The keys moved the highlight: its segment takes the keyboard.
    keyed: bool,
    /// A board's wheel, with the stamps; a design file's has the emotes alone.
    pub board: bool,
}

/// The wheel is open: the canvas tools and shortcuts leave the pointer and keys to it.
pub fn open(app: &FigApp) -> bool {
    app.canvas.wheel.is_some()
}

/// Open the wheel at `at` on screen (the point it places at).
pub fn open_at(app: &mut FigApp, at: Pos2, now: f64, held: bool) {
    let Ok(of) = app.session.ds().map(|d| (d.uid, d.page)) else { return };
    let board = app.session.doc().is_ok_and(figcraft_engine::board::is_board);
    let p = app.to_page(at);
    app.canvas.wheel = Some(Wheel { at, page: (p.x, p.y), of, hi: None, opened: now, held, pointer: None, keyed: false, board });
}

/// Whether the wheel's key went down this frame, with no modifiers.
fn key_pressed(ctx: &egui::Context) -> bool {
    ctx.input(|i| i.events.iter().any(|e| matches!(e, Event::Key { key: KEY, pressed: true, repeat: false, modifiers, .. } if modifiers.is_none())))
}

/// Open it when its key goes down over a board, or over a design file whose live session takes
/// emotes (the pointer over the canvas, or the canvas with the keyboard: its middle), not while
/// typing, with a dialog or menu open, or in the middle of a gesture on the canvas (which would
/// then miss its release).
fn try_open(app: &mut FigApp, ctx: &egui::Context) {
    let editing = app.session.ds().is_ok_and(|d| d.text_edit.is_some());
    let board = app.session.doc().is_ok_and(figcraft_engine::board::is_board);
    if !(board || app.session.emote_blocker().is_none())
        || editing
        || gesture(app, ctx)
        || a11y::field_focused(ctx)
        || a11y::overlay_open(app, ctx)
        || !key_pressed(ctx)
    {
        return;
    }
    let canvas = app.canvas.rect;
    let focused = a11y::canvas_id(ctx).is_some_and(|c| ctx.memory(|m| m.has_focus(c)));
    let Some(at) = ctx.input(|i| i.pointer.hover_pos()).filter(|p| canvas.contains(*p)).or(focused.then(|| canvas.center())) else { return };
    open_at(app, at, ctx.input(|i| i.time), true);
}

/// A press, drag, pan or edit on the canvas is under way: a button is down, or the canvas or the
/// document has a gesture going.
fn gesture(app: &FigApp, ctx: &egui::Context) -> bool {
    let c = &app.canvas;
    c.dragging
        || c.middle_pan.is_some()
        || c.zoom_drag.is_some()
        || app.session.ds().is_ok_and(|d| d.interaction.is_some())
        || ctx.input(|i| i.pointer.any_down())
}

/// Each frame: open, follow the pointer and keys, pick or cancel, and draw the wheel.
pub fn show(app: &mut FigApp, ctx: &egui::Context) {
    stream(app, ctx);
    if app.canvas.wheel.is_none() {
        try_open(app, ctx);
    }
    let Some(mut w) = app.canvas.wheel else { return };
    if app.session.ds().map(|d| (d.uid, d.page)).ok() != Some(w.of) {
        close(app, ctx, false);
        return;
    }
    ctx.request_repaint();
    let (now, pointer, down, clicked) = ctx.input(|i| (i.time, i.pointer.hover_pos(), i.key_down(KEY), last_press(i).map(|(_, at)| at)));
    if pointer.is_some() && pointer != w.pointer {
        if w.pointer.is_some() {
            w.hi = pointer.and_then(|p| slot_at(p - w.at, w.board));
            w.keyed = false;
        }
        w.pointer = pointer;
    }
    // Its keys are taken out of the input: the shortcuts (which may run after the canvas) never
    // see them, so Escape doesn't also deselect nor an arrow nudge.
    let take = |k: Key| ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, k));
    let step: i32 = [(Key::ArrowRight, 1), (Key::ArrowDown, 1), (Key::ArrowLeft, -1), (Key::ArrowUp, -1)]
        .into_iter()
        .filter(|(k, _)| take(*k))
        .map(|(_, s)| s)
        .sum();
    if step != 0 {
        // The arrows are the wheel's: egui doesn't move the keyboard to another control.
        ctx.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
        let from = w.hi.map_or(if step > 0 { -1 } else { 0 }, |h| h as i32);
        w.hi = Some((from + step).rem_euclid(count(w.board) as i32) as usize);
        w.keyed = true;
    }
    let (escape, enter) = (take(Key::Escape), take(Key::Enter));
    let pick = if escape {
        Some(None)
    } else if let Some(at) = clicked {
        // A click picks the segment under it; outside the wheel it cancels (only a held key let
        // go goes by direction past the edge).
        Some(click_at(at - w.at, w.board))
    } else if enter {
        Some(w.hi)
    } else if w.held && !down {
        w.held = false;
        // A quick tap leaves it open for a click or the keys; a hold let go picks what it's on.
        (w.hi.is_some() || now - w.opened > TAP).then_some(w.hi)
    } else {
        None
    };
    app.canvas.wheel = Some(w);
    match pick {
        Some(choice) => {
            close(app, ctx, w.keyed);
            if let Some(i) = choice {
                let played = place(app, i, w.page, w.board).is_some();
                // An emote clicked streams from the pointer while the button stays down.
                if played && clicked.is_some() && press_held(ctx) && matches!(slots(w.board).nth(i), Some(Slot::Emote(_))) {
                    app.canvas.emote_stream = Some(Stream { slot: i, board: w.board, of: w.of, due: now + EMOTE_GAP });
                }
            }
        }
        None => draw(ctx, &w),
    }
}

/// A primary-button release, or the window losing focus (a release may then go to another window).
fn ends_press(e: &Event) -> bool {
    matches!(e, Event::PointerButton { button: egui::PointerButton::Primary, pressed: false, .. } | Event::WindowFocused(false))
}

/// This frame's last primary press: its place among the frame's events and where it went down
/// (later moves in the frame don't change that).
fn last_press(i: &egui::InputState) -> Option<(usize, Pos2)> {
    i.events.iter().enumerate().rev().find_map(|(n, e)| match e {
        Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: true, .. } => Some((n, *pos)),
        _ => None,
    })
}

/// Whether this frame's last primary press is still held at its end: nothing after it in the frame
/// let it go or took the focus away.
fn press_held(ctx: &egui::Context) -> bool {
    ctx.input(|i| i.focused && i.pointer.primary_down() && last_press(i).is_some_and(|(p, _)| !i.events[p + 1..].iter().any(ends_press)))
}

/// Whether an emote stream is going on. One whose press ended this frame stops here, before the
/// canvas sees the frame's input, so a new press in the same frame reaches the canvas's tool.
pub fn streaming(app: &mut FigApp, ctx: &egui::Context) -> bool {
    let Some(s) = app.canvas.emote_stream else { return false };
    let ended = ctx.input(|i| !i.pointer.primary_down() || !i.focused || i.events.iter().any(ends_press));
    if ended || app.session.ds().map(|d| (d.uid, d.page)).ok() != Some(s.of) {
        app.canvas.emote_stream = None;
    }
    app.canvas.emote_stream.is_some()
}

/// Close the wheel; the canvas takes the keyboard back when one of its segments had it.
fn close(app: &mut FigApp, ctx: &egui::Context, refocus: bool) {
    app.canvas.wheel = None;
    if refocus && let Some(c) = a11y::canvas_id(ctx) {
        ctx.memory_mut(|m| m.request_focus(c));
    }
}

/// Segment `i`'s stamp at `page`, stuck to the object there (as the Stamp tool places it), or its
/// emote there: a board's wheel (`board`) or a design file's, whose emotes go to its live session.
/// None when it failed (and said why).
pub fn place(app: &mut FigApp, i: usize, (x, y): (f64, f64), board: bool) -> Option<serde_json::Value> {
    match slots(board).nth(i) {
        Some(Slot::Stamp(s)) => app.run("board.stamp", json!({"x": x, "y": y, "stamp": s.id()})),
        Some(Slot::Emote(e)) if board => app.run("board.emote", json!({"kind": e.id(), "x": x, "y": y})),
        Some(Slot::Emote(e)) => app.run("collab.emote", json!({"kind": e.id(), "x": x, "y": y})),
        None => None,
    }
}

/// An emote picked with a click on the wheel, played again at the pointer while that button stays
/// down: segment `slot` of a board's wheel (`board`) or a design file's, on the document and page
/// it was picked on.
#[derive(Clone, Copy, Debug)]
pub struct Stream {
    slot: usize,
    board: bool,
    of: (u64, NodeId),
    /// The input time the next burst is due at.
    due: f64,
}

/// Each frame of a stream: when a burst is due ([`EMOTE_GAP`] after the last, so a live session
/// isn't flooded; the command enforces it too), the emote again at the pointer over the canvas. It
/// ends when the press that picked it ends (the button let go, even if pressed again in the same
/// frame), the window loses focus (the release may go to another window), the document or page
/// changes, or an emote fails.
fn stream(app: &mut FigApp, ctx: &egui::Context) {
    if !streaming(app, ctx) {
        return;
    }
    let Some(mut s) = app.canvas.emote_stream else { return };
    let (time, pointer) = ctx.input(|i| (i.time, i.pointer.hover_pos()));
    if time < s.due {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(s.due - time));
        return;
    }
    let Some(at) = pointer.filter(|p| app.canvas.rect.contains(*p)) else {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(EMOTE_GAP));
        return;
    };
    let p = app.to_page(at);
    let Some(r) = place(app, s.slot, (p.x, p.y), s.board) else {
        app.canvas.emote_stream = None;
        return;
    };
    // Played: the next is a gap away. Held back by the command's own cap (its clock ahead of this
    // frame's): the next try is when the command says one would play.
    let wait = if r["played"] == false { r["retryIn"].as_f64().unwrap_or(EMOTE_GAP).clamp(0.0, EMOTE_GAP) } else { EMOTE_GAP };
    s.due = time + wait;
    app.canvas.emote_stream = Some(s);
    ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait));
}

/// The wheel: a disc with the stamps around its edge (a board's) and the emotes inside, the
/// highlighted segment lit and named under it. Each segment is a menu item for screen readers; the
/// one the keys moved to has the keyboard.
fn draw(ctx: &egui::Context, w: &Wheel) {
    let t = Tokens::get(ctx);
    let size = Vec2::splat(edge(w.board) * 2.0 + 8.0);
    egui::Area::new(egui::Id::unique("stamp_wheel")).order(egui::Order::Foreground).fixed_pos(w.at - size / 2.0).show(ctx, |ui| {
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        let c = rect.center();
        let p = ui.painter();
        p.circle(c, edge(w.board), t.menu, Stroke::new(1.0, t.border));
        if w.board {
            p.circle_stroke(c, INNER, Stroke::new(1.0, t.border));
        }
        p.circle_stroke(c, HOLE, Stroke::new(1.0, t.border));
        for (i, slot) in slots(w.board).enumerate() {
            let (r0, r1, _, n) = Slot::ring(i, w.board);
            let a = angle_of(i, w.board);
            if w.hi == Some(i) {
                p.add(egui::Shape::convex_polygon(sector(c, r0, r1, a, std::f32::consts::TAU / n as f32), t.menu_hover, Stroke::NONE));
            }
            let mid = c + (r0 + r1) / 2.0 * vec2(a.sin(), -a.cos());
            let cell = Rect::from_center_size(mid, Vec2::splat((r1 - r0) * 0.62));
            let resp = ui.interact(cell, ui.scope_id().with(("slot", i)), Sense::focusable_noninteractive());
            a11y::menu_item(&resp, slot.name(), "", None);
            a11y::own_focus(&resp);
            if w.keyed && w.hi == Some(i) && !resp.has_focus() {
                resp.request_focus();
            }
            match slot {
                Slot::Stamp(s) => paint_choice(p, cell, &Mark::Stamp(s), t.menu_text),
                Slot::Emote(e) => paint_emote(p, cell, e, 1.0),
            }
        }
        if let Some(name) = w.hi.and_then(|i| slots(w.board).nth(i)).map(Slot::name) {
            let g = p.layout_no_wrap(name.to_string(), semibold(11.5), t.menu_text);
            let at = pos2(c.x, rect.max.y + 6.0);
            let pill = Rect::from_center_size(at + vec2(0.0, g.size().y / 2.0 + 4.0), g.size() + vec2(16.0, 8.0));
            p.rect_filled(pill, CornerRadius::same(6), t.menu);
            p.galley(pill.center() - g.size() / 2.0, g, t.menu_text);
        }
    });
}

/// An annular sector around `c` from radius `r0` to `r1`, `span` wide about angle `a`.
fn sector(c: Pos2, r0: f32, r1: f32, a: f32, span: f32) -> Vec<Pos2> {
    const STEPS: usize = 12;
    let at = |r: f32, k: usize| {
        let b = a - span / 2.0 + span * k as f32 / STEPS as f32;
        c + r * vec2(b.sin(), -b.cos())
    };
    (0..=STEPS).map(|k| at(r1, k)).chain((0..=STEPS).rev().map(|k| at(r0, k))).collect()
}

/// An emote's picture on a 40-unit box: its parts as (SVG path data, filled), their colour, and a
/// disc behind them (the laughing face's).
fn emote_art(e: Emote) -> (&'static [(&'static str, bool)], Color32, Option<Color32>) {
    const RED: Color32 = Color32::from_rgb(0xE5, 0x48, 0x5F);
    const BLUE: Color32 = Color32::from_rgb(0x3B, 0x82, 0xE8);
    const INK: Color32 = Color32::from_rgb(0x4A, 0x32, 0x12);
    const GOLD: Color32 = Color32::from_rgb(0xF6, 0xC3, 0x2E);
    const ORANGE: Color32 = Color32::from_rgb(0xF2, 0x6B, 0x1D);
    const AMBER: Color32 = Color32::from_rgb(0xE8, 0x9A, 0x1C);
    match e {
        Emote::Heart => {
            (&[("M20 33 C9 26 4 20.5 5.4 14 C6.8 7.6 14.6 5.8 20 12 C25.4 5.8 33.2 7.6 34.6 14 C36 20.5 31 26 20 33 Z", true)], RED, None)
        }
        // A cuff and a fist with its thumb raised.
        Emote::ThumbsUp => (
            &[
                ("M6 18 H12.5 V33 H6 Z", true),
                (
                    "M14.5 18 L20.6 7.2 C22 4.8 26.4 6 25.8 9.4 L24.6 15 H31.6 C34 15 35.6 17.2 34.9 19.4 L32 29.8 C31.4 31.6 30 32.6 28.2 32.6 H14.5 Z",
                    true,
                ),
            ],
            BLUE,
            None,
        ),
        // Squeezed-shut eyes and a wide open mouth on a round face.
        Emote::Laugh => (
            &[
                ("M11 16.5 Q14 12.5 17 16.5", false),
                ("M23 16.5 Q26 12.5 29 16.5", false),
                ("M10.5 21 H29.5 C29.5 27 25.5 31 20 31 C14.5 31 10.5 27 10.5 21 Z", true),
            ],
            INK,
            Some(GOLD),
        ),
        // A flame licking up to a point, leaning a little.
        Emote::Fire => (
            &[(
                "M21 3.5 C23 10 31 13.5 31 23.5 C31 30.5 26.2 35.5 20 35.5 C13.8 35.5 9 30.5 9 24 C9 18.5 12 15.5 14.6 12.4 C15 16.6 16.8 19 19 19.4 C19.6 13.6 18.4 9 21 3.5 Z",
                true,
            )],
            ORANGE,
            None,
        ),
        // Two palms meeting, with lines flying off.
        Emote::Clap => (
            &[
                (
                    "M9 33 L15.6 14.4 C16.6 11.8 20.4 12.6 19.8 15.4 L18.6 20.4 L24.6 8.8 C26 6.4 29.6 7.8 28.6 10.6 L23.4 24.8 C21.4 30.4 17.6 34.6 12.4 34.6 Z",
                    true,
                ),
                ("M30 20 L35 17.5 M31 25.5 L36.5 25.5 M29 30.5 L33.5 33.5 M8 12 L5 7.5 M12.5 9.5 L12 4", false),
            ],
            AMBER,
            None,
        ),
    }
}

/// Emote `e` in `r`, `alpha` opaque.
fn paint_emote(p: &egui::Painter, r: Rect, e: Emote, alpha: f32) {
    let (parts, ink, disc) = emote_art(e);
    if let Some(d) = disc {
        p.circle_filled(r.center(), r.width().min(r.height()) * 0.44, d.gamma_multiply(alpha));
    }
    let paths: Vec<(BezPath, bool)> = parts.iter().filter_map(|(d, f)| BezPath::from_svg(d).ok().map(|b| (b, *f))).collect();
    let refs: Vec<(&BezPath, bool)> = paths.iter().map(|(b, f)| (b, *f)).collect();
    icons::paint_outlines(p, r, 40.0, &refs, ink.gamma_multiply(alpha), 2.6);
}

/// The copies of an emote in a burst, each (sideways drift in points, delay in seconds).
const COPIES: [(f32, f64); 5] = [(0.0, 0.0), (-22.0, 0.12), (20.0, 0.22), (-9.0, 0.34), (11.0, 0.45)];

/// How far past the canvas a burst's point may be and still show some of it (its copies rise,
/// drift and grow, its sender's name hangs under it; points).
const BURST_REACH: f32 = 160.0;

/// Where a burst at page point (`x`, `y`) shows on screen, when any of it shows within `clip`: a
/// point that lands far off the canvas, or past what screen coordinates hold, has none.
pub fn burst_at(app: &FigApp, clip: Rect, x: f64, y: f64) -> Option<Pos2> {
    let at = app.to_screen(x, y);
    (at.x.is_finite() && at.y.is_finite() && clip.expand(BURST_REACH).contains(at)).then_some(at)
}

/// The emote bursts on the page shown: a few copies of the reaction float up from their point and
/// fade (with Reduce motion, one stays put and fades).
pub fn emotes(app: &FigApp, painter: &egui::Painter, ctx: &egui::Context) {
    let Ok(ds) = app.session.ds() else { return };
    let reduce = app.reduce_motion();
    let t = Tokens::get(ctx);
    let mut live = false;
    for b in ds.emotes.iter().filter(|b| b.page == ds.page) {
        let age = b.age();
        if age >= EMOTE_SECS {
            continue;
        }
        live = true;
        let Some(at) = burst_at(app, painter.clip_rect(), b.x, b.y) else { continue };
        let copies = if reduce { &COPIES[..1] } else { &COPIES[..] };
        for (dx, delay) in copies {
            let life = EMOTE_SECS - delay;
            let t = ((age - delay) / life).clamp(0.0, 1.0) as f32;
            if age < *delay {
                continue;
            }
            let rise = if reduce { 0.0 } else { 90.0 * t };
            let sway = if reduce { 0.0 } else { 4.0 * (t * 9.0 + dx).sin() };
            let size = if reduce { 28.0 } else { 22.0 + 8.0 * (t * 4.0).min(1.0) };
            let r = Rect::from_center_size(at + vec2(dx * t + sway, -rise), Vec2::splat(size));
            paint_emote(painter, r, b.emote, 1.0 - t * t);
        }
        // Someone else's: their name under it.
        if let Some(name) = &b.by {
            let a = 1.0 - (age / EMOTE_SECS) as f32;
            let g = painter.layout_no_wrap(name.clone(), semibold(10.0), t.menu_text.gamma_multiply(a));
            let pill = Rect::from_center_size(at + vec2(0.0, 20.0 + g.size().y / 2.0), g.size() + vec2(12.0, 6.0));
            painter.rect_filled(pill, CornerRadius::same(5), t.menu.gamma_multiply(a));
            painter.galley(pill.center() - g.size() / 2.0, g, t.menu_text);
        }
    }
    if live {
        ctx.request_repaint();
    }
}
