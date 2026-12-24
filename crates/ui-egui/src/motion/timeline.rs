//! The Motion timeline: a 34 pt header of controls, a 205 pt left column of
//! layer / property / clip rows, and the ruler and tracks beside it.

use egui::{Align2, CornerRadius, Key, Rect, Sense, Shape, Stroke, Ui, pos2, vec2};
use figcraft_doc::anim::motion::{self, AnimProperty, Ease, TimelineSettings};
use figcraft_doc::{Document, NodeId};
use serde_json::{Value, json};

use std::collections::HashSet;

use crate::FigApp;
use crate::a11y;
use crate::i18n::tr;
use crate::icons::Icon;
use crate::motion::icon_button;
use crate::motion::{AudioDrag, ClipDrag, ClipEdge, LayerDrag, MotionUi, SelItem, SelectedKey, SelectedTrack};
use crate::theme::{Tokens, regular, semibold};
use crate::widgets;

/// The panel's height in points.
pub const HEIGHT: f32 = 309.0;

/// The docked height: whatever the top edge was dragged to, or [`HEIGHT`] until it is.
pub fn height(m: &crate::motion::MotionUi) -> f32 {
    if m.timeline_h > 0.0 { m.timeline_h } else { HEIGHT }
}

/// Smallest height the top edge can be dragged to.
pub const MIN_H: f32 = 160.0;
const HEADER_H: f32 = 47.0;
const ROW_H: f32 = 24.0;
const LEFT_W: f32 = 297.0;
const TIME_PAD: f32 = 9.5;
/// Row layout: 8 pt padding, a 16 pt fold arrow, 8 pt, a 16 pt kind icon, 8 pt, then the name.
const ROW_PAD: f32 = 8.0;
const ROW_ICON: f32 = 16.0;
const NAME_X: f32 = ROW_PAD + ROW_ICON + 8.0 + ROW_ICON + 8.0;
const KF_R: f32 = 5.0;
/// How far inside a clip's end a press trims that end instead of moving the clip.
const EDGE_HIT: f32 = 8.0;
/// The fastest the track scrolls while the duration edge is held in the scroll zone (px/s); the
/// zone ramps 0→1 across its last 48 pt.
const SCROLL_SPEED: f32 = 1200.0;

enum RowKind {
    Layer,
    Property(AnimProperty),
    /// The header the rows of a property group (Text) sit under.
    Group,
    Clip,
    /// One of the page's audio tracks.
    Audio,
}

enum RowData {
    Layer { span: Option<(u32, u32)> },
    Group,
    Property { keys: Vec<u32>, visible: bool },
    Clip { id: u32, start: u32, end: u32 },
    Audio(motion::AudioTrack),
}

struct Row {
    node: NodeId,
    kind: RowKind,
    label: String,
    data: RowData,
}

enum Act {
    Fold(NodeId),
    FoldAll,
    /// A click on a timeline item. The bool is the Shift modifier: with it the item is added to (or
    /// removed from) the selection; without it a click replaces the selection (and a layer expands to
    /// all its children), while re-clicking an already-selected item toggles just it off.
    Click(SelItem, bool),
    AddKey(NodeId, AnimProperty, u32),
    MoveKey(SelectedKey, u32),
    SetLoop(bool),
    Export,
    Play,
    AddKeyAtPlayhead,
    Seek(u32),
    ToggleKey(NodeId, AnimProperty),
    SetDuration(u32),
    ToggleVisible(NodeId),
    ToggleTrackVisible(NodeId, AnimProperty),
    /// Recompute a clip from the state it had when the drag began plus the pointer's total delta.
    ClipDrag {
        node: NodeId,
        id: u32,
        edge: ClipEdge,
        orig: motion::Clip,
        dx_ms: i64,
    },
    /// Recompute a layer's whole motion (move or stretch) from its state at the drag start.
    LayerDrag {
        node: NodeId,
        edge: ClipEdge,
        lo: u32,
        hi: u32,
        orig: motion::NodeMotion,
        dx_ms: i64,
    },
    /// Recompute an audio track (moved or trimmed) from its state at the drag start.
    AudioDrag {
        page: NodeId,
        edge: ClipEdge,
        orig: motion::AudioTrack,
        dx_ms: i64,
    },
    /// An audio track's volume (0–1), typed in its row.
    SetVolume(NodeId, u32, f32),
    /// A drag began: later edits go into this one undo step.
    BeginEdit(&'static str),
    /// The drag ended: commit the step (nothing changed records nothing).
    EndEdit,
    /// Clear every timeline selection (keyframe, track, clip) — a click on empty track lane.
    ClearSelection,
}

/// Writes one page's timeline settings through the engine command. A page that lands back on the
/// defaults leaves the map, so a file that was never retimed keeps no entry.
fn set_timeline(app: &mut FigApp, page: NodeId, settings: Value) {
    let mut params = json!({"page": page.0});
    if let (Some(p), Some(s)) = (params.as_object_mut(), settings.as_object()) {
        for (k, v) in s {
            p.insert(k.clone(), v.clone());
        }
    }
    app.run("motion.timeline", params);
}

fn set_duration(app: &mut FigApp, page: NodeId, ms: u32) {
    let ms = ms.max(100);
    set_timeline(app, page, json!({"duration": ms}));
    app.ui.motion.playhead_ms = app.ui.motion.playhead_ms.min(ms as f64);
}

/// Run `f` as one undo step named `label`; an edit that changes nothing records no step.
pub(crate) fn edit(app: &mut FigApp, label: &str, f: impl FnOnce(&mut FigApp)) {
    if app.session.begin_interaction(label).is_err() {
        return;
    }
    f(app);
    let _ = app.session.commit_interaction();
}

fn value_at_prop(app: &FigApp, node: NodeId, prop: AnimProperty) -> Option<motion::AnimValue> {
    let t = app.ui.motion.playhead_ms;
    app.session.doc().ok().and_then(|d| d.node(node)).and_then(|n| motion::value_at(n, prop, t))
}

fn value_text(prop: AnimProperty, v: motion::AnimValue) -> String {
    match v {
        motion::AnimValue::Scalar(x) => format!("{:.2}{}", x * prop.display_factor(), prop.unit()),
        // A gradient handle reads as percentages of the box, like its inspector fields.
        motion::AnimValue::Vec2(p) if prop.is_gradient() => {
            let f = prop.display_factor();
            format!("{:.1}{u}, {:.1}{u}", p.x * f, p.y * f, u = prop.unit())
        }
        motion::AnimValue::Vec2(p) => format!("{:.1}, {:.1}", p.x, p.y),
        // `#RRGGBBAA` when translucent, so an animated alpha reads as it changes.
        motion::AnimValue::Color(c) => c.to_css_hex(),
    }
}

fn page_settings(app: &FigApp, page: NodeId) -> TimelineSettings {
    app.session.doc().ok().and_then(|d| d.timelines.get(&page).copied()).unwrap_or_default()
}

fn build_rows(app: &FigApp, page: NodeId) -> Vec<Row> {
    let Ok(doc) = app.session.doc() else { return Vec::new() };
    let dur = doc.timelines.get(&page).map(|s| s.duration_ms).unwrap_or(2000);
    // Animated nodes, plus the selected ones so a layer can be animated from the timeline.
    let nodes: Vec<NodeId> = app.session.selection().into_iter().filter(|n| doc.node(*n).is_some()).collect();
    let mut rows = Vec::new();
    for id in nodes {
        let Some(n) = doc.node(id) else { continue };
        rows.push(Row { node: id, kind: RowKind::Layer, label: n.name.clone(), data: RowData::Layer { span: n.motion.span_ms(dur) } });
        if app.ui.motion.folded.contains(&id) {
            continue;
        }
        // Clips first, then the keyframe tracks.
        for c in &n.motion.clips {
            rows.push(Row {
                node: id,
                kind: RowKind::Clip,
                label: format!("{} · {}", tr(c.kind.name()), c.mode.label(c.kind)),
                data: RowData::Clip { id: c.id, start: c.delay_ms, end: c.end_ms(dur) },
            });
        }
        // The tracks in inspector order (a gradient's stops and handles under Fill), whatever order
        // they were keyed in; a group's (Text) under its header.
        let mut tracks: Vec<&motion::Track> = n.motion.tracks.iter().filter(|t| !t.is_empty()).collect();
        tracks.sort_by_key(|t| t.property);
        let mut header = None;
        for track in tracks {
            let group = track.property.group();
            if let Some(name) = group
                && header != group
            {
                rows.push(Row { node: id, kind: RowKind::Group, label: tr(name).to_string(), data: RowData::Group });
            }
            header = group;
            rows.push(Row {
                node: id,
                kind: RowKind::Property(track.property),
                label: tr(&track.property.name()).to_string(),
                data: RowData::Property { keys: track.keys.iter().map(|k| k.time_ms).collect(), visible: track.visible },
            });
        }
    }
    // The page's audio tracks, under the layers: they play with the whole page.
    for a in doc.node(page).map(motion::audio_of).unwrap_or_default() {
        rows.push(Row { node: page, kind: RowKind::Audio, label: a.name.clone(), data: RowData::Audio(a.clone()) });
    }
    rows
}

/// The labels of the rows the timeline lists on `page`, top to bottom.
#[cfg(test)]
pub(crate) fn row_labels(app: &FigApp, page: NodeId) -> Vec<String> {
    build_rows(app, page).into_iter().map(|r| r.label).collect()
}

pub fn panel(app: &mut FigApp, ui: &mut Ui) {
    let t = Tokens::get(ui.ctx());
    let Ok(page) = app.session.page() else { return };
    let settings = page_settings(app, page);
    advance(app, ui, &settings);
    // Count the new canvas images playback puts on screen, on the app's frame clock; a stopped
    // timeline forgets them, so the readout hides and nothing is measured (or asked for) while idle.
    // Only a frame's first pass looks: it runs before the canvas, so it sees the image the last
    // frame presented, and images a rerun pass took in between were never presented on their own.
    if app.ui.motion.playing {
        if ui.ctx().current_pass_index() == 0 {
            let (seq, now) = (app.canvas.tex_seq(), app.clock.now());
            app.ui.motion.fps.tick(seq, now);
        }
    } else {
        app.ui.motion.fps.reset();
    }

    let full = ui.max_rect();
    app.ui.motion.area = Some(full);
    take_dropped_audio(app, ui, page, &settings, full);
    app.ui.motion.scrubbing = false;
    a11y::container(ui, egui::accesskit::Role::Pane, tr("Animation"));
    ui.painter().rect_filled(full, CornerRadius::ZERO, t.panel);
    let header = Rect::from_min_size(full.min, vec2(full.width(), HEADER_H));
    let body = Rect::from_min_max(pos2(full.min.x, header.bottom()), full.max);
    // Vertical scroll: clamp to the content and take the wheel over the rows.
    let content = build_rows(app, page).len() as f32 * ROW_H + 8.0;
    let max_scroll = (content - body.height()).max(0.0);
    if ui.rect_contains_pointer(body) {
        let dy = ui.input(|i| i.smooth_scroll_delta.y);
        if dy != 0.0 {
            app.ui.motion.scroll_y -= dy;
        }
    }
    app.ui.motion.scroll_y = app.ui.motion.scroll_y.clamp(0.0, max_scroll);
    // Rows first, then the header and ruler, so scrolled rows never bleed into them.
    let mut acts = body_rows(app, ui, body, header.top(), &t, page, &settings);
    // Register the ruler first so the Close button above it wins the click (#3722).
    acts.extend(ruler(app, ui, header, &t, &settings));
    acts.extend(header_row(app, ui, header, &t, &settings));
    apply(app, ui, page, full, acts);
    if !ui.input(|i| i.pointer.any_down()) {
        end_lost_audio_drag(app);
    }
    // The sound follows what the acts left: playing or not, and from where.
    let settings = page_settings(app, page);
    if let Ok(doc) = app.session.doc() {
        app.ui.motion.sound.sync(doc, page, &settings, app.ui.motion.playing, app.ui.motion.playhead_ms);
    }
    if app.ui.motion.sound.waiting() {
        // Decoding finishes on its own thread, and a file refused for want of memory may fit now
        // that tracks went: look again soon to draw the waveform.
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
    }
    // Border on the top edge, like the other panels.
    ui.painter().line_segment([full.left_top(), full.right_top()], Stroke::new(1.0, t.border));
}

fn advance(app: &mut FigApp, ui: &Ui, settings: &TimelineSettings) {
    if !app.ui.motion.playing {
        return;
    }
    let dt = ui.ctx().input(|i| i.stable_dt) as f64 * 1000.0;
    let dur = app.ui.motion.drag_duration.unwrap_or(settings.duration_ms).max(1) as f64;
    // While audio plays, its clock moves the playhead, so the picture keeps with the sound.
    let mut ph = app.ui.motion.sound.clock_ms().unwrap_or(app.ui.motion.playhead_ms + dt);
    if ph >= dur {
        if settings.looping {
            ph %= dur;
        } else {
            ph = dur;
            app.ui.motion.playing = false;
        }
    }
    app.ui.motion.playhead_ms = ph;
    ui.ctx().request_repaint();
}

fn close_rect(header: Rect) -> Rect {
    Rect::from_center_size(pos2(header.right() - 18.0, header.center().y), vec2(24.0, 24.0))
}

fn header_row(app: &mut FigApp, ui: &mut Ui, header: Rect, t: &Tokens, settings: &TimelineSettings) -> Vec<Act> {
    let mut acts = Vec::new();
    let cy = header.top() + HEADER_H / 2.0;
    let at = |cx: f32, w: f32, h: f32| Rect::from_center_size(pos2(header.left() + cx, cy), vec2(w, h));
    let playing = app.ui.motion.playing;

    // Play / pause.
    let icon = if playing { Icon::Pause } else { Icon::Play };
    if icon_button(ui, at(15.0, 22.0, 24.0), icon, "play", if playing { tr("Pause") } else { tr("Play") }, false, t).clicked() {
        acts.push(Act::Play);
    }
    // Add a keyframe at the playhead for the selected layer's animated properties.
    if icon_button(ui, at(38.0, 22.0, 24.0), Icon::Plus, "add_key", tr("Add keyframe"), false, t).clicked() {
        acts.push(Act::AddKeyAtPlayhead);
    }
    // Current time and duration fields.
    let time = format!("{:.2}", app.ui.motion.playhead_ms / 1000.0);
    if let Some(v) = time_field(ui, at(68.0, 38.0, 20.0), "cur", &time, t) {
        acts.push(Act::Seek((v * 1000.0).max(0.0) as u32));
    }
    if let Some(v) = time_field(ui, at(108.0, 38.0, 20.0), "dur", &format!("{:.2}", settings.duration_ms as f64 / 1000.0), t) {
        // The same ceiling the drag and `TimelineSettings` use: typing a duration the drag can reach
        // must not silently shorten it.
        acts.push(Act::SetDuration((v * 1000.0).clamp(100.0, TimelineSettings::MAX_DURATION_MS as f64) as u32));
    }
    // Loop.
    if icon_button(ui, at(140.0, 22.0, 24.0), Icon::Reset, "loop", tr("Loop"), settings.looping, t).clicked() {
        acts.push(Act::SetLoop(!settings.looping));
    }
    // Collapse / expand every layer.
    if icon_button(ui, at(163.0, 22.0, 24.0), Icon::ChevronUp, "fold", tr("Collapse layers"), false, t).clicked() {
        acts.push(Act::FoldAll);
    }
    // Keyframes from the selected frame to another one, picked in a dialog.
    let label = crate::i18n::command("motion.fromStates", "Keyframes from two states");
    if icon_button(ui, at(186.0, 22.0, 24.0), Icon::Prototype, "from_states", &label, false, t).clicked() {
        crate::menus::invoke(app, "motion.fromStates");
    }
    // Export the page's animation (`motion.export`).
    if icon_button(ui, at(209.0, 22.0, 24.0), Icon::Export, "export", tr("Export as GIF"), false, t).clicked() {
        acts.push(Act::Export);
    }
    // While it plays: the frames per second actually drawn, next to the page's target.
    if playing {
        let text = fps_text(app.ui.motion.fps.fps(), settings.fps);
        let right = header.left() + LEFT_W - 10.0;
        let galley = ui.painter().layout_no_wrap(text.clone(), regular(10.0), t.text_secondary);
        let r = Rect::from_min_size(pos2(right - galley.size().x, cy - galley.size().y / 2.0), galley.size());
        ui.painter().galley(r.min, galley, t.text_secondary);
        let resp = ui.interact(r, ui.scope_id().with("motion_fps"), Sense::hover());
        a11y::label(&resp, &text);
    }
    // Collapse the whole panel.
    if icon_button(ui, close_rect(header), Icon::Close, "collapse", tr("Close"), false, t).clicked() {
        crate::motion::set_open(app, false);
        app.ui.motion.playing = false;
    }
    // Separator under the header and after the left column.
    ui.painter().line_segment([pos2(header.left(), header.bottom()), pos2(header.right(), header.bottom())], Stroke::new(1.0, t.border));
    ui.painter()
        .line_segment([pos2(header.left() + LEFT_W, header.top()), pos2(header.left() + LEFT_W, header.bottom())], Stroke::new(1.0, t.border));
    acts
}

/// The frame-rate readout: the measured rate, rounded, over the page's target ("58 / 60 fps"), or a
/// dash until two frames have been drawn. Under one frame a second it keeps two decimals
/// ("0.25 / 60 fps"), so a crawl doesn't read as 0 or 1.
fn fps_text(measured: Option<f64>, target: u32) -> String {
    match measured {
        Some(f) if f < 1.0 => format!("{f:.2} / {target} fps"),
        Some(f) => format!("{:.0} / {target} fps", f.round()),
        None => format!("– / {target} fps"),
    }
}

/// A small editable time box (seconds). Returns the typed value on Enter or when it loses focus.
fn time_field(ui: &mut Ui, rect: Rect, key: &str, text: &str, t: &Tokens) -> Option<f64> {
    let id = ui.scope_id().with(("motion_time_field", key));
    let mut buf = ui.data_mut(|d| d.get_temp::<String>(id)).unwrap_or_else(|| text.to_string());
    ui.painter().rect_filled(rect, CornerRadius::same(4), t.field);
    let mut child =
        ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(vec2(4.0, 1.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
    let resp = child.add_sized(
        rect.size() - vec2(8.0, 2.0),
        egui::TextEdit::singleline(&mut buf).font(egui::FontId::proportional(10.0)).align(egui::Align2::CENTER_TOP).frame(egui::Frame::NONE),
    );
    let lost = resp.lost_focus();
    if !resp.has_focus() && !lost {
        buf = text.to_string();
    }
    ui.data_mut(|d| d.insert_temp(id, buf.clone()));
    let commit = lost || (resp.has_focus() && ui.input(|i| i.key_pressed(Key::Enter)));
    commit.then(|| buf.trim().trim_end_matches('%').trim().parse::<f64>().ok()).flatten()
}

/// Milliseconds per point, the same in the ruler and the tracks. The small right pad leaves just
/// enough room for the duration handle's grab zone; the content reaches the lane's right edge so the
/// keyframes and playhead line up with the track background instead of stopping short of it.
fn pxms(track_x: f32, right: f32, duration_ms: u32) -> f32 {
    ((right - track_x - TIME_PAD - 16.0).max(40.0)) / duration_ms.max(1) as f32
}

/// The length the ruler and lanes are scaled to: while an audio track is dragged, the length the
/// drag began at, so the track stays under the pointer as the timeline grows to hold it.
fn drawn_duration(app: &FigApp, settings: &TimelineSettings) -> u32 {
    app.ui.motion.audio_drag.as_ref().map_or(settings.duration_ms, |d| d.duration_ms)
}

/// The time ruler: the top-right band beside the header controls (same height as the header).
fn ruler(app: &mut FigApp, ui: &mut Ui, header: Rect, t: &Tokens, settings: &TimelineSettings) -> Vec<Act> {
    let track_x = header.left() + LEFT_W;
    let ruler = Rect::from_min_max(pos2(track_x, header.top()), pos2(header.right(), header.bottom()));
    let dur = settings.duration_ms.max(1) as f64;
    let scale = pxms(track_x, header.right(), drawn_duration(app, settings));
    let scroll = app.ui.motion.scroll_x;
    let x_of = |time: f64| track_x + TIME_PAD + (time as f32) * scale - scroll;
    let step = tick_step(dur).max(1.0);
    let step_u = step as u32;
    let minor = if step_u.is_multiple_of(5) {
        step_u / 5
    } else if step_u.is_multiple_of(2) {
        step_u / 2
    } else {
        step_u
    };
    let base = ruler.bottom();
    let mut tick = 0u32;
    let end = dur + step + (scroll.max(0.0) / scale) as f64;
    while (tick as f64) <= end {
        let x = x_of(tick as f64);
        if x >= ruler.left() && x <= ruler.right() {
            let major = tick.is_multiple_of(step_u);
            let h = if major { 6.0 } else { 3.0 };
            ui.painter().line_segment([pos2(x, base - h), pos2(x, base)], Stroke::new(1.0, if major { t.text_tertiary } else { t.border }));
            if major {
                // Keep the full time scale, but omit a label that would run under Close.
                let label = ui.painter().layout_no_wrap(format!("{:.2}s", tick as f64 / 1000.0), regular(10.0), t.text_secondary);
                let at = pos2(x + 3.0, ruler.top() + 17.0 - label.size().y / 2.0);
                if at.x + label.size().x <= close_rect(header).left() {
                    ui.painter().galley(at, label, t.text_secondary);
                }
            }
        }
        tick = tick.saturating_add(minor.max(1));
    }
    let rresp = ui.interact(ruler, ui.scope_id().with("motion_ruler"), Sense::click_and_drag());
    if rresp.clicked() || rresp.dragged() {
        app.ui.motion.scrubbing = true;
    }
    if (rresp.clicked() || rresp.dragged())
        && let Some(p) = rresp.interact_pointer_pos()
    {
        let time = ((p.x - track_x - TIME_PAD + scroll) / scale) as f64;
        app.ui.motion.playhead_ms = settings.snap_to_frame(time.clamp(0.0, dur) as f32) as f64;
    }
    Vec::new()
}

/// Per-row geometry shared by the row painters.
#[derive(Copy, Clone)]
struct RowGeom {
    i: usize,
    y: f32,
    rect: Rect,
    cy: f32,
    eye: Rect,
    name_x: f32,
    track_x: f32,
    track_right: f32,
    scale: f32,
    scroll: f32,
    /// The row's painted background: the selection tint, else the panel.
    ground: egui::Color32,
}

/// The body: the duration edge, the layer/property/clip rows, and the playhead.
fn body_rows(app: &mut FigApp, ui: &mut Ui, body: Rect, header_top: f32, t: &Tokens, page: NodeId, settings: &TimelineSettings) -> Vec<Act> {
    let mut acts = duration_handle(app, ui, body, settings, t);
    let rows = build_rows(app, page);
    let rows_top = body.min.y + 8.0 - app.ui.motion.scroll_y;
    acts.extend(draw_rows(app, ui, &rows, rows_top, body, header_top, settings, t));
    acts
}

/// The duration edge under the track (drag to resize the timeline) plus the empty-lane click that
/// clears the timeline selection.
fn duration_handle(app: &mut FigApp, ui: &mut Ui, body: Rect, settings: &TimelineSettings, _t: &Tokens) -> Vec<Act> {
    let mut acts = Vec::new();
    let track_x = body.min.x + LEFT_W;
    let track_right = body.max.x;
    // A press on the empty track lane (no keyframe or segment under it) clears the selection.
    // Registered before the rows so every row, keyframe and segment stays on top and keeps its own
    // press — this only fires where nothing else is.
    let lane = Rect::from_min_max(pos2(track_x, body.min.y), pos2(track_right, body.max.y));
    if ui.interact(lane, ui.scope_id().with("motion_lane"), Sense::click()).clicked() {
        acts.push(Act::ClearSelection);
    }
    let scale = pxms(track_x, track_right, drawn_duration(app, settings));
    // The duration edge sets a new length, so it may pass the current one (up to the model's cap):
    // clamping to `dur` here is what stopped the drag dead at the current length.
    let snap_dur = |time: f64| settings.snap_to_frame(time.clamp(0.0, TimelineSettings::MAX_DURATION_MS as f64) as f32) as f64;
    // The handle's grab zone sits at the committed duration's x (before any scroll this frame).
    let grab_x = track_x + TIME_PAD + settings.duration_ms as f32 * scale - app.ui.motion.scroll_x;
    let handle = Rect::from_min_max(pos2(grab_x - 8.0, body.min.y), pos2(grab_x + 8.0, body.max.y));
    let hresp = ui.interact(handle, ui.scope_id().with("motion_duration_handle"), Sense::drag());
    if hresp.hovered() || hresp.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }
    if hresp.drag_started() {
        app.ui.motion.scroll_x = 0.0;
        app.ui.motion.drag_duration = Some(settings.duration_ms);
        acts.push(Act::BeginEdit("Animation duration"));
    }
    if hresp.dragged()
        && let Some(p) = hresp.interact_pointer_pos()
    {
        // The last 48 pt of the track is the scroll zone: the speed ramps 0→1 across it, and the
        // track keeps scrolling while the pointer is held there — `request_repaint` is what keeps
        // the frames coming (without it the scroll only advanced when the mouse moved).
        let zone = 48.0_f32.min(track_right - track_x - TIME_PAD).max(1.0);
        if p.x > track_right - zone {
            let ramp = ((p.x - (track_right - zone)) / zone).clamp(0.0, 1.0);
            let dt = ui.ctx().input(|i| i.stable_dt).max(0.0);
            app.ui.motion.scroll_x += ramp * SCROLL_SPEED * dt;
            ui.ctx().request_repaint();
        }
        let t = ((p.x.min(track_right) - track_x - TIME_PAD + app.ui.motion.scroll_x) / scale).max(0.0) as f64;
        app.ui.motion.drag_duration = Some(snap_dur(t).clamp(100.0, TimelineSettings::MAX_DURATION_MS as f64) as u32);
    }
    if hresp.drag_stopped() {
        app.ui.motion.scroll_x = 0.0;
        if let Some(ms) = app.ui.motion.drag_duration.take() {
            acts.push(Act::SetDuration(ms));
        }
        acts.push(Act::EndEdit);
    }
    acts
}

/// The frame a body row draws in: the band it sits in, whether Shift was held for its press, the
/// time scale its lane maps through, and what it paints with. Bundling them keeps the row painters a
/// readable width, and each one under clippy's argument limit without an `allow`.
struct RowFrame<'a> {
    /// The body band; its left edge starts the name column.
    body: Rect,
    /// Shift was down at the press, so a click on the row extends the selection.
    shift: bool,
    /// Pixels per millisecond, and the horizontal scroll the lanes are drawn at.
    scale: f32,
    scroll: f32,
    /// The page's timeline, for its duration and frame rate.
    settings: &'a TimelineSettings,
    t: &'a Tokens,
}

fn draw_rows(
    app: &mut FigApp,
    ui: &mut Ui,
    rows: &[Row],
    rows_top: f32,
    body: Rect,
    header_top: f32,
    settings: &TimelineSettings,
    t: &Tokens,
) -> Vec<Act> {
    let mut acts = Vec::new();
    let shift = ui.input(|i| i.modifiers.shift);
    let track_x = body.min.x + LEFT_W;
    let track_right = body.max.x;
    let scale = pxms(track_x, track_right, drawn_duration(app, settings));
    // Read the scroll *after* the duration drag updated it, so the rows and the ruler (drawn next)
    // agree: one frame of lag between them is what made the ruler stutter while the edge was held out.
    let scroll = app.ui.motion.scroll_x;
    let x_of = |time: f64| track_x + TIME_PAD + (time as f32) * scale - scroll;
    // Past the duration the track area is shaded; its edge drags to resize the timeline.
    let shown = app.ui.motion.drag_duration.unwrap_or(settings.duration_ms);
    let end_x = x_of(shown as f64);
    if end_x < track_right {
        let outside = Rect::from_min_max(pos2(end_x.max(track_x), body.min.y), pos2(track_right, body.max.y));
        ui.painter().rect_filled(outside, CornerRadius::ZERO, t.border.gamma_multiply(0.35));
        ui.painter().line_segment([pos2(end_x, body.min.y), pos2(end_x, body.max.y)], Stroke::new(1.0, t.border_strong));
    }
    let f = RowFrame { body, shift, scale, scroll, settings, t };
    for (i, row) in rows.iter().enumerate() {
        let y = rows_top + i as f32 * ROW_H;
        if y + ROW_H < body.min.y {
            continue;
        }
        if y > body.max.y {
            break;
        }
        let rect = Rect::from_min_max(pos2(body.min.x, y), pos2(track_right, y + ROW_H));
        let cy = rect.center().y;
        let eye = Rect::from_center_size(pos2(body.min.x + LEFT_W - 15.0, cy), vec2(16.0, 16.0));
        let name_x = body.min.x + NAME_X;
        // All selection state now lives in `selection`; read it directly here. Scoped so the borrow
        // ends before the row painters take `app` mutably.
        let bg = {
            let sel = &app.ui.motion.selection;
            let layer_sel = sel.contains(&SelItem::Layer(row.node));
            let prop = prop_of(row);
            let track_sel = matches!(&row.data, RowData::Property { .. }) && sel.contains(&SelItem::Track(row.node, prop));
            let clip_sel = if let RowData::Clip { id, .. } = &row.data { sel.contains(&SelItem::Clip(row.node, *id)) } else { false };
            let prop_has_item = matches!(&row.data, RowData::Property { .. })
                && sel.iter().any(|s| matches!(s, SelItem::Key(n, p, _) | SelItem::Segment(n, p, _) if *n == row.node && *p == prop));
            // `selected_row` and `selected_row_child` swap which is darker between the themes, so pick by
            // luminance: the selected parent block reads deeper, its children take the lighter "big
            // background" tint (matching the layers list). A layer selected pulls in every child, so the
            // layer row is the deep block and each child row the light one; picking a single child with no
            // parent just lights that row with the deep colour.
            let lum = |c: egui::Color32| -> f32 { 0.2126 * c.r() as f32 + 0.7152 * c.g() as f32 + 0.0722 * c.b() as f32 };
            let (main_bg, big_bg) = if lum(t.selected_row) <= lum(t.selected_row_child) {
                (t.selected_row, t.selected_row_child)
            } else {
                (t.selected_row_child, t.selected_row)
            };
            match &row.data {
                RowData::Layer { .. } => layer_sel.then_some(main_bg),
                RowData::Group => layer_sel.then_some(big_bg),
                RowData::Property { .. } => {
                    if layer_sel {
                        Some(big_bg)
                    } else if track_sel || prop_has_item {
                        Some(t.selected_row)
                    } else {
                        None
                    }
                }
                RowData::Clip { .. } => {
                    if layer_sel {
                        Some(big_bg)
                    } else if clip_sel {
                        Some(t.selected_row)
                    } else {
                        None
                    }
                }
                RowData::Audio(a) => sel.contains(&SelItem::Audio(row.node, a.id)).then_some(t.selected_row),
            }
        };
        if let Some(bg) = bg {
            ui.painter().rect_filled(rect, CornerRadius::ZERO, bg);
        }
        let g = RowGeom { i, y, rect, cy, eye, name_x, track_x, track_right, scale, scroll, ground: bg.unwrap_or(t.panel) };
        match &row.data {
            RowData::Layer { span } => draw_layer_row(app, ui, row, &g, &f, span, &mut acts),
            RowData::Group => {
                let name = widgets::elide(ui, &row.label, LEFT_W - NAME_X - 30.0);
                ui.painter().text(pos2(name_x, cy), Align2::LEFT_CENTER, name, semibold(10.0), t.text_secondary);
            }
            RowData::Property { keys, visible } => draw_property_row(app, ui, row, &g, &f, keys, *visible, &mut acts),
            RowData::Clip { id, start, end } => draw_clip_row(app, ui, row, &g, &f, *id, *start, *end, &mut acts),
            RowData::Audio(track) => draw_audio_row(app, ui, row, &g, &f, track, &mut acts),
        }
    }
    // Vertical divider after the left column, and the playhead over everything.
    ui.painter().line_segment([pos2(track_x, body.min.y), pos2(track_x, body.max.y)], Stroke::new(1.0, t.border));
    let px = x_of(app.ui.motion.playhead_ms);
    // The head sits on the ruler's tick line (bottom of the header) so the axis reads against the
    // time scale instead of floating at the top of the band.
    let y0 = header_top + HEADER_H - 6.0;
    let head = crate::theme::accent_mark(t, t.panel);
    ui.painter().line_segment([pos2(px, y0), pos2(px, body.max.y)], Stroke::new(1.0, head));
    ui.painter().circle_filled(pos2(px, y0 + 1.0), 5.5, head);
    acts
}

fn draw_layer_row(app: &mut FigApp, ui: &mut Ui, row: &Row, g: &RowGeom, f: &RowFrame, span: &Option<(u32, u32)>, acts: &mut Vec<Act>) {
    let RowFrame { body, shift, t, .. } = *f;
    let RowGeom { i, y, rect, cy, eye, name_x, track_x, scale, .. } = *g;
    // Fold chevron centred at +16, the kind's slot at +40, the name at +56, the eye at right-15.
    let c = pos2(body.min.x + ROW_PAD + ROW_ICON / 2.0, cy);
    let ar = Rect::from_center_size(c, vec2(ROW_ICON, ROW_ICON));
    let chevron = if app.ui.motion.folded.contains(&row.node) { Icon::ChevronRight } else { Icon::Chevron };
    crate::icons::paint(ui.painter(), Rect::from_center_size(c, vec2(13.0, 13.0)), chevron, t.icon_secondary);
    if ui.interact(ar, ui.scope_id().with(("motion_fold", i)), Sense::click()).clicked() {
        acts.push(Act::Fold(row.node));
    }
    // Row click covers the left column only, so the summary bar keeps its drags.
    let left_row = Rect::from_min_max(pos2(body.min.x, y), pos2(body.min.x + LEFT_W, y + ROW_H));
    let lresp = ui.interact(left_row, ui.scope_id().with(("motion_layer", i)), Sense::click());
    if lresp.clicked() {
        acts.push(Act::Click(SelItem::Layer(row.node), shift));
    }
    // The kind's icon at +40, the one the layers panel uses for it.
    let kind = app.session.doc().ok().map_or(Icon::Frame, |d| crate::panels::layers::node_icon(d, row.node));
    let kc = pos2(body.min.x + ROW_PAD + ROW_ICON + 8.0 + ROW_ICON / 2.0, cy);
    crate::icons::paint(ui.painter(), Rect::from_center_size(kc, vec2(13.0, 13.0)), kind, t.icon_secondary);
    let name = widgets::elide(ui, &row.label, (LEFT_W - NAME_X - 30.0).max(20.0));
    ui.painter().text(pos2(name_x, cy), Align2::LEFT_CENTER, name, semibold(10.5), t.text);
    if let Some((a, b)) = span {
        let x_of = |time: f64| track_x + TIME_PAD + (time as f32) * scale - g.scroll;
        // A 24 pt row, the rounded bar 22 (one point in from the top and bottom).
        let x0 = x_of(*a as f64);
        let x1 = x_of(*b as f64).max(x0 + 3.0);
        let r = Rect::from_min_max(pos2(x0, cy - 11.0), pos2(x1, cy + 11.0));
        // A tint that shows on the panel, edged when the accent is the panel's own colour, so even a
        // span too short for grips stays visible.
        ui.painter().rect_filled(r, CornerRadius::same(4), crate::theme::accent_tint(t, t.panel, 0.45));
        ui.painter().rect_stroke(r, CornerRadius::same(4), Stroke::new(1.0, t.accent_edge), egui::StrokeKind::Inside);
        // The grips: 4 pt in from each end, 2 wide, 14 tall, rounded.
        if x1 - x0 >= 20.0 {
            for gx in [x0 + 4.0, x1 - 6.0] {
                ui.painter().rect_filled(Rect::from_min_size(pos2(gx, cy - 7.0), vec2(2.0, 14.0)), CornerRadius::same(1), egui::Color32::WHITE);
            }
        }
        // One hit test on the whole bar: the outer 8 pt of each end time-stretches the layer about
        // the other end, the middle slides the whole animation. A press records the motion as it was,
        // and every frame recomputes it from that original plus the pointer's total delta, so the span
        // keeps its width when it cannot move left.
        let sresp = ui.interact(r, ui.scope_id().with(("motion_summary", i)), Sense::click_and_drag());
        let hit = |x: f32| bar_edge(x0, x1, x);
        if let Some(p) = sresp.hover_pos().or_else(|| sresp.interact_pointer_pos()) {
            let e = app.ui.motion.layer_drag.as_ref().map_or_else(|| hit(p.x), |d| d.edge);
            ui.ctx().set_cursor_icon(match e {
                ClipEdge::Move => egui::CursorIcon::Move,
                _ => egui::CursorIcon::ResizeHorizontal,
            });
        }
        if sresp.drag_started()
            && let Some(p) = ui.ctx().input(|i| i.pointer.press_origin()).or_else(|| sresp.interact_pointer_pos())
        {
            let orig = app.session.doc().ok().and_then(|d| d.node(row.node)).map(|n| n.motion.clone());
            if let Some(orig) = orig {
                // The press position decides the end, matching the hover cursor.
                app.ui.motion.layer_drag = Some(LayerDrag { node: row.node, edge: hit(p.x), origin_x: p.x, lo: *a, hi: *b, orig });
                acts.push(Act::BeginEdit("Edit animation span"));
            }
        }
        if sresp.dragged()
            && let (Some(drag), Some(p)) = (app.ui.motion.layer_drag.clone(), sresp.interact_pointer_pos())
        {
            app.ui.motion.scrubbing = true;
            let dx = ((p.x - drag.origin_x) / scale) as i64;
            acts.push(Act::LayerDrag { node: drag.node, edge: drag.edge, lo: drag.lo, hi: drag.hi, orig: drag.orig, dx_ms: dx });
        }
        if sresp.drag_stopped() {
            app.ui.motion.layer_drag = None;
            acts.push(Act::EndEdit);
        }
    }
    if ui.rect_contains_pointer(rect) {
        let shown = app.session.doc().ok().and_then(|d| d.node(row.node)).is_none_or(|n| n.visible);
        let eye_icon = if shown { Icon::Eye } else { Icon::EyeOff };
        crate::icons::paint(ui.painter(), Rect::from_center_size(eye.center(), vec2(13.0, 13.0)), eye_icon, t.icon_secondary);
        if ui.interact(eye, ui.scope_id().with(("motion_layer_eye", i)), Sense::click()).clicked() {
            acts.push(Act::ToggleVisible(row.node));
        }
    }
}

fn draw_property_row(app: &mut FigApp, ui: &mut Ui, row: &Row, g: &RowGeom, f: &RowFrame, keys: &[u32], visible: bool, acts: &mut Vec<Act>) {
    draw_property_keys(app, ui, row, g, f, keys, visible, acts);
    draw_property_track(app, ui, row, g, f, keys, visible, acts);
}

/// The left-column controls of a property row: name, prev/playhead/next steppers, the keyframe
/// diamond, the value, and the visibility eye.
fn draw_property_keys(app: &mut FigApp, ui: &mut Ui, row: &Row, g: &RowGeom, f: &RowFrame, keys: &[u32], visible: bool, acts: &mut Vec<Act>) {
    let RowFrame { body, shift, settings, t, .. } = *f;
    let RowGeom { i, rect, cy, eye, name_x, .. } = *g;
    let rresp = ui.interact(rect, ui.scope_id().with(("motion_prop", i)), Sense::click());
    // A press on the left column picks the track; one on the empty track lane clears the selection
    // (the keyframe and segment widgets above it still win their own presses, so this only fires on
    // truly empty lane).
    if rresp.clicked() {
        let px = rresp.interact_pointer_pos().map(|p| p.x).unwrap_or(rect.right());
        if px <= body.min.x + LEFT_W {
            acts.push(Act::Click(SelItem::Track(row.node, prop_of(row)), shift));
        } else {
            acts.push(Act::ClearSelection);
        }
    }
    let name = widgets::elide(ui, &row.label, 50.0);
    ui.painter().text(pos2(name_x, cy), Align2::LEFT_CENTER, name, regular(10.0), if visible { t.text_secondary } else { t.text_tertiary });
    // Previous / current / next keyframe controls at +95 / +109 / +123.
    let pr = Rect::from_center_size(pos2(body.min.x + 95.0, cy), vec2(14.0, ROW_H));
    let dr = Rect::from_center_size(pos2(body.min.x + 109.0, cy), vec2(14.0, ROW_H));
    let nr = Rect::from_center_size(pos2(body.min.x + 123.0, cy), vec2(14.0, ROW_H));
    let prev = keys.iter().copied().filter(|k| *k < app.ui.motion.playhead_ms as u32).max();
    let next = keys.iter().copied().filter(|k| *k > app.ui.motion.playhead_ms as u32).min();
    let on_key = keys.contains(&(app.ui.motion.playhead_ms.max(0.0) as u32));
    if ui.interact(pr, ui.scope_id().with(("motion_prev", i)), Sense::click()).clicked()
        && let Some(p) = prev
    {
        acts.push(Act::Seek(p));
    }
    let pc = if prev.is_some() { t.icon_secondary } else { t.text_tertiary };
    crate::icons::paint(ui.painter(), Rect::from_center_size(pr.center(), vec2(11.0, 11.0)), Icon::ChevronLeft, pc);
    let dresp = ui.interact(dr, ui.scope_id().with(("motion_diamond", i)), Sense::click());
    // Lit whenever the track already has a keyframe (it is animated); the diamond is solid only while
    // the playhead is parked on one.
    let has_keys = !keys.is_empty();
    let mark = crate::theme::accent_mark(t, t.panel);
    let dcol = if has_keys {
        mark
    } else if dresp.hovered() {
        t.icon
    } else {
        t.icon_secondary
    };
    ui.painter().add(Shape::convex_polygon(
        vec![dr.center() + vec2(0.0, -3.5), dr.center() + vec2(3.5, 0.0), dr.center() + vec2(0.0, 3.5), dr.center() + vec2(-3.5, 0.0)],
        if on_key { mark } else { egui::Color32::TRANSPARENT },
        Stroke::new(1.0, dcol),
    ));
    if dresp.clicked() {
        acts.push(Act::ToggleKey(row.node, prop_of(row)));
    }
    if ui.interact(nr, ui.scope_id().with(("motion_next", i)), Sense::click()).clicked()
        && let Some(p) = next
    {
        acts.push(Act::Seek(p));
    }
    let nc = if next.is_some() { t.icon_secondary } else { t.text_tertiary };
    crate::icons::paint(ui.painter(), Rect::from_center_size(nr.center(), vec2(11.0, 11.0)), Icon::ChevronRight, nc);
    if let Some(v) = value_at_prop(app, row.node, prop_of(row)) {
        let s = widgets::elide(ui, &value_text(prop_of(row), v), (LEFT_W - 137.0 - 20.0).max(20.0));
        ui.painter().text(pos2(body.min.x + 137.0, cy), Align2::LEFT_CENTER, s, regular(10.0), t.text_secondary);
    }
    if ui.rect_contains_pointer(rect) {
        let eye_icon = if visible { Icon::Eye } else { Icon::EyeOff };
        crate::icons::paint(ui.painter(), Rect::from_center_size(eye.center(), vec2(13.0, 13.0)), eye_icon, t.icon_secondary);
        if ui.interact(eye, ui.scope_id().with(("motion_track_eye", i)), Sense::click()).clicked() {
            acts.push(Act::ToggleTrackVisible(row.node, prop_of(row)));
        }
    }
    if rresp.double_clicked()
        && let Some(p) = rresp.interact_pointer_pos()
    {
        let time_of = |x: f32| (((x - g.track_x - TIME_PAD + g.scroll) / g.scale).max(0.0)) as f64;
        let dur = settings.duration_ms.max(1) as f64;
        let snap = |time: f64| settings.snap_to_frame(time.clamp(0.0, dur) as f32) as f64;
        acts.push(Act::AddKey(row.node, prop_of(row), snap(time_of(p.x)) as u32));
    }
}

/// The track baseline, the segment links (with their easing badge) and the keyframe diamonds of a
/// property row.
fn draw_property_track(app: &mut FigApp, ui: &mut Ui, row: &Row, g: &RowGeom, f: &RowFrame, keys: &[u32], visible: bool, acts: &mut Vec<Act>) {
    let RowFrame { shift, scale, scroll, settings, t, .. } = *f;
    let RowGeom { i, cy, track_x, track_right, .. } = *g;
    let alpha = if visible { 1.0 } else { 0.35 };
    let x_of = |time: f64| track_x + TIME_PAD + (time as f32) * scale - scroll;
    let time_of = |x: f32| (((x - track_x - TIME_PAD + scroll) / scale).max(0.0)) as f64;
    let dur = settings.duration_ms.max(1) as f64;
    let snap = |time: f64| settings.snap_to_frame(time.clamp(0.0, dur) as f32) as f64;
    let prop = prop_of(row);
    let sel = &app.ui.motion.selection;
    // The track's baseline.
    ui.painter().line_segment([pos2(track_x + TIME_PAD, cy), pos2(track_right, cy)], Stroke::new(1.0, t.border.gamma_multiply(alpha)));
    // Times whose diamonds light up: any selected key, plus both ends of any selected segment on this
    // track.
    let mut lit: HashSet<u32> = HashSet::new();
    for &k in keys {
        if sel.contains(&SelItem::Key(row.node, prop, k)) {
            lit.insert(k);
        }
    }
    let mut seg_starts: Vec<u32> = Vec::new();
    for s in sel.iter() {
        if let SelItem::Segment(n, p, tt) = *s
            && n == row.node
            && p == prop
        {
            seg_starts.push(tt);
            lit.insert(tt);
            if let Some(pos) = keys.iter().position(|&k| k == tt)
                && let Some(&next) = keys.get(pos + 1)
            {
                lit.insert(next);
            }
        }
    }
    for (ki, w) in keys.windows(2).enumerate() {
        let (xa, xb) = (x_of(w[0] as f64), x_of(w[1] as f64));
        // A selected Segment item lights its segment; the Easing panel shows only when exactly one
        // segment is selected (set by `sync_caches`).
        let seg_sel = seg_starts.contains(&w[0]);
        // The link between two keys is always there — only its weight and the mid-point curve badge
        // change with the selection.
        let mark = crate::theme::accent_mark(t, t.panel);
        let line = if seg_sel { Stroke::new(2.0, mark) } else { Stroke::new(1.0, crate::theme::accent_tint(t, t.panel, 0.35).gamma_multiply(alpha)) };
        // Run from the diamonds' left/right tips, not their centres, so a hollow key's interior is not
        // crossed by the line.
        let off = KF_R.min((xb - xa) / 2.0);
        ui.painter().line_segment([pos2(xa + off, cy), pos2(xb - off, cy)], line);
        if seg_sel && xb - xa > 24.0 {
            // A rounded block at the midpoint, holding a mini easing curve.
            let c = pos2((xa + xb) / 2.0, cy);
            let gr = Rect::from_center_size(c, vec2(16.0, 16.0));
            ui.painter().rect_filled(gr, CornerRadius::same(3), t.panel);
            ui.painter().rect_stroke(gr, CornerRadius::same(3), Stroke::new(1.0, mark), egui::StrokeKind::Inside);
            if let Some(ease) = seg_easing(app, row.node, prop, w[0]) {
                mini_curve(ui.painter(), c, ease, t.text);
            }
        }
        let seg = Rect::from_min_max(pos2(xa, cy - 5.0), pos2(xb, cy + 5.0));
        let sresp = ui.interact(seg, ui.scope_id().with(("motion_seg", i, ki)), Sense::click());
        if sresp.clicked() {
            acts.push(Act::Click(SelItem::Segment(row.node, prop, w[0]), shift));
        }
    }
    for (ki, &time) in keys.iter().enumerate() {
        let c = pos2(x_of(time as f64), cy);
        let hit = Rect::from_center_size(c, vec2(KF_R * 2.0 + 6.0, KF_R * 2.0 + 6.0));
        // Keyed by index, not time: an id that changes mid-drag drops the drag.
        let kresp = ui.interact(hit, ui.scope_id().with(("motion_kf", i, ki)), Sense::click_and_drag());
        let selected = lit.contains(&time);
        // Two states: selected is a solid accent diamond; every other key is a hollow one with the same
        // accent outline — green either way, never a dim grey.
        let mark = crate::theme::accent_mark(t, t.panel);
        let fill = if selected { mark.gamma_multiply(alpha) } else { egui::Color32::TRANSPARENT };
        let edge = Stroke::new(1.0, mark.gamma_multiply(alpha));
        ui.painter().add(Shape::convex_polygon(
            vec![c + vec2(0.0, -KF_R), c + vec2(KF_R, 0.0), c + vec2(0.0, KF_R), c + vec2(-KF_R, 0.0)],
            fill,
            edge,
        ));
        if kresp.clicked() {
            acts.push(Act::Click(SelItem::Key(row.node, prop_of(row), time), shift));
        }
        if kresp.drag_started() {
            acts.push(Act::BeginEdit("Move keyframe"));
        }
        if kresp.dragged() {
            // Dragging a keyframe keeps the canvas previewing.
            app.ui.motion.scrubbing = true;
        }
        if kresp.dragged()
            && let Some(p) = kresp.interact_pointer_pos()
        {
            acts.push(Act::MoveKey(SelectedKey { node: row.node, property: prop_of(row), time_ms: time }, snap(time_of(p.x)) as u32));
        }
        if kresp.drag_stopped() {
            acts.push(Act::EndEdit);
        }
    }
}

fn draw_clip_row(app: &mut FigApp, ui: &mut Ui, row: &Row, g: &RowGeom, f: &RowFrame, id: u32, start: u32, end: u32, acts: &mut Vec<Act>) {
    let RowFrame { shift, scale, scroll, t, .. } = *f;
    let RowGeom { i, cy, name_x, track_x, ground, .. } = *g;
    let name = widgets::elide(ui, &row.label, (LEFT_W - NAME_X - 30.0).max(20.0));
    ui.painter().text(pos2(name_x, cy), Align2::LEFT_CENTER, name, regular(10.0), t.text_secondary);
    let x_of = |time: f64| track_x + TIME_PAD + (time as f32) * scale - scroll;
    let a = x_of(start as f64);
    let b = x_of(end as f64).max(a + 6.0);
    let r = Rect::from_min_max(pos2(a, cy - 11.0), pos2(b, cy + 11.0));
    let tint = crate::theme::accent_tint(t, ground, 0.36);
    ui.painter().rect_filled(r, CornerRadius::same(4), tint);
    ui.painter().rect_stroke(r, CornerRadius::same(4), Stroke::new(1.0, crate::theme::accent_mark(t, ground)), egui::StrokeKind::Inside);
    // The grips: 4 pt in from each end, 2 wide, the 22 pt bar less 8 (14) tall, rounded.
    if b - a >= 20.0 {
        for gx in [a + 4.0, b - 6.0] {
            ui.painter().rect_filled(Rect::from_min_size(pos2(gx, cy - 7.0), vec2(2.0, 14.0)), CornerRadius::same(1), egui::Color32::WHITE);
        }
    }
    let kind = row.label.split(" · ").next().unwrap_or(&row.label);
    let label = widgets::elide(ui, kind, (r.width() - 14.0).max(0.0));
    // The label sits on the tint over the row, not on the solid accent `accent_on` is made for.
    let ink = crate::theme::text_ink(t.accent_on, crate::theme::over(tint, ground));
    ui.painter().text(r.center(), Align2::CENTER_CENTER, label, regular(9.0), ink);
    // One hit test on the whole bar: the outer 8 pt of each end trims that end, the middle slides the
    // clip. A press records the clip as it was, and every frame recomputes it from that original plus
    // the pointer's total delta, so frames never accumulate drift and a middle drag never changes the
    // length.
    let cresp = ui.interact(r, ui.scope_id().with(("motion_clip", i)), Sense::click_and_drag());
    let hit = |x: f32| bar_edge(a, b, x);
    // `hover_pos` shows the cursor before the press; `interact_pointer_pos` only has a value once the
    // button is down.
    if let Some(p) = cresp.hover_pos().or_else(|| cresp.interact_pointer_pos()) {
        let edge = app.ui.motion.clip_drag.as_ref().map_or_else(|| hit(p.x), |d| d.edge);
        ui.ctx().set_cursor_icon(match edge {
            ClipEdge::Move => egui::CursorIcon::Move,
            ClipEdge::TrimStart | ClipEdge::TrimEnd => egui::CursorIcon::ResizeHorizontal,
        });
    }
    if cresp.drag_started()
        && let Some(p) = ui.ctx().input(|i| i.pointer.press_origin()).or_else(|| cresp.interact_pointer_pos())
    {
        let orig = app.session.doc().ok().and_then(|d| d.node(row.node)).and_then(|n| n.motion.clips.iter().find(|c| c.id == id)).cloned();
        if let Some(orig) = orig {
            // The edge comes from where the button went down, not from where the drag threshold was
            // crossed — otherwise a press on an end that moves a few points inward turns into a move
            // and the cursor lied.
            app.ui.motion.clip_drag = Some(ClipDrag { node: row.node, id, edge: hit(p.x), origin_x: p.x, orig });
            // Select on drag start only when the clip is not selected yet: a click on a selected clip
            // takes it out of the selection, and a drag must not.
            if !app.ui.motion.selection.contains(&SelItem::Clip(row.node, id)) {
                acts.push(Act::Click(SelItem::Clip(row.node, id), shift));
            }
            acts.push(Act::BeginEdit("Edit animation clip"));
        }
    }
    if cresp.dragged()
        && let (Some(drag), Some(p)) = (app.ui.motion.clip_drag.clone(), cresp.interact_pointer_pos())
    {
        app.ui.motion.scrubbing = true;
        let dx = ((p.x - drag.origin_x) / scale) as i64;
        acts.push(Act::ClipDrag { node: drag.node, id: drag.id, edge: drag.edge, orig: drag.orig, dx_ms: dx });
    }
    if cresp.drag_stopped() {
        app.ui.motion.clip_drag = None;
        acts.push(Act::EndEdit);
    }
    if cresp.clicked() {
        acts.push(Act::Click(SelItem::Clip(row.node, id), shift));
    }
}

/// The part of a bar from `a` to `b` a press at `x` grabs: 8 pt in from each end trims that end,
/// the middle moves. Capped at a third of the width, so a bar narrower than 24 pt still has two
/// ends and a middle to move it by.
fn bar_edge(a: f32, b: f32, x: f32) -> ClipEdge {
    let edge = EDGE_HIT.min((b - a).max(1.0) / 3.0);
    if x - a <= edge {
        ClipEdge::TrimStart
    } else if b - x <= edge {
        ClipEdge::TrimEnd
    } else {
        ClipEdge::Move
    }
}

/// An audio track: its speaker, name, why it is silent here when it is, and its volume on the
/// left; on the lane, the waveform of the part of the file it plays, slid by the middle and
/// trimmed by its ends.
fn draw_audio_row(app: &mut FigApp, ui: &mut Ui, row: &Row, g: &RowGeom, f: &RowFrame, track: &motion::AudioTrack, acts: &mut Vec<Act>) {
    let RowFrame { body, shift, scale, scroll, t, .. } = *f;
    let RowGeom { i, y, cy, name_x, track_x, track_right, ground, .. } = *g;
    let page = row.node;
    let item = SelItem::Audio(page, track.id);
    let left = Rect::from_min_max(pos2(body.min.x, y), pos2(body.min.x + LEFT_W, y + ROW_H));
    if ui.interact(left, ui.scope_id().with(("motion_audio_row", i)), Sense::click()).clicked() {
        acts.push(Act::Click(item, shift));
    }
    let kc = pos2(body.min.x + ROW_PAD + ROW_ICON + 8.0 + ROW_ICON / 2.0, cy);
    crate::icons::paint(ui.painter(), Rect::from_center_size(kc, vec2(13.0, 13.0)), Icon::Sound, t.icon_secondary);
    let name = widgets::elide(ui, &row.label, 110.0);
    ui.painter().text(pos2(name_x, cy), Align2::LEFT_CENTER, name, regular(10.0), t.text_secondary);
    // Why it is quiet here: the build or the system has no sound, or this file can't be played.
    let clip = match app.session.doc() {
        Ok(doc) => app.ui.motion.sound.clip(doc, &track.source),
        Err(_) => Ok(None),
    };
    let silent = app.ui.motion.sound.silent_reason().map(|why| {
        (
            why.to_string(),
            tr("The track keeps its place and timing here, and plays with the preview in the desktop app on Windows and macOS.").to_string(),
        )
    });
    let status = silent.or_else(|| clip.as_ref().err().map(|why| (tr("Can't be played").to_string(), why.clone())));
    if let Some((label, tip)) = status {
        let at = pos2(name_x + 116.0, cy);
        let shown = widgets::elide(ui, &label, (LEFT_W - 60.0 - (at.x - body.min.x)).max(20.0));
        let r = ui.painter().text(at, Align2::LEFT_CENTER, shown, regular(9.5), t.text_tertiary);
        let resp = ui.interact(r, ui.scope_id().with(("motion_audio_silent", i)), Sense::hover()).on_hover_text(&tip);
        a11y::label(&resp, &label);
    }
    let vol = format!("{:.0}%", track.volume * 100.0);
    let vr = Rect::from_center_size(pos2(body.min.x + LEFT_W - 30.0, cy), vec2(38.0, 18.0));
    if let Some(v) = time_field(ui, vr, &format!("audio_volume_{}", track.id), &vol, t) {
        acts.push(Act::SetVolume(page, track.id, (v / 100.0).clamp(0.0, 1.0) as f32));
    }

    // The bar over the part of the file that plays.
    let x_of = |time: f64| track_x + TIME_PAD + (time as f32) * scale - scroll;
    let a = x_of(f64::from(track.start_ms));
    let b = x_of(f64::from(track.end_ms())).max(a + 6.0);
    let r = Rect::from_min_max(pos2(a, cy - 11.0), pos2(b, cy + 11.0));
    let selected = app.ui.motion.selection.contains(&item);
    // Shades of the accent that show on the row as painted, as a clip's bar does: an accent in the
    // timeline's own colour still leaves the bar, its waveform and its edge in sight.
    let tint = crate::theme::accent_tint(t, ground, 0.18);
    ui.painter().rect_filled(r, CornerRadius::same(4), tint);
    let wave = crate::theme::accent_mark(t, crate::theme::over(tint, ground));
    if let Ok(Some(c)) = &clip {
        // One line every 2 pt across the part of the bar in view, as loud as the file is there.
        let (x0, x1) = (r.left().max(track_x), r.right().min(track_right));
        let half = r.height() / 2.0 - 3.0;
        let mut x = x0;
        while x < x1 {
            let at = f64::from((x - track_x - TIME_PAD + scroll) / scale);
            if let Some(ms) = track.source_ms(at) {
                let h = (c.peak_at(ms) * half).max(0.5);
                ui.painter().line_segment([pos2(x, cy - h), pos2(x, cy + h)], Stroke::new(1.0, wave));
            }
            x += 2.0;
        }
    }
    // A selected track's edge is the heavier one (its row takes the selection tint too).
    let edge = Stroke::new(if selected { 1.5 } else { 1.0 }, crate::theme::accent_mark(t, ground));
    ui.painter().rect_stroke(r, CornerRadius::same(4), edge, egui::StrokeKind::Inside);
    let resp = ui.interact(r, ui.scope_id().with(("motion_audio", i)), Sense::click_and_drag());
    a11y::button(&resp, &row.label);
    let hit = |x: f32| bar_edge(a, b, x);
    if let Some(p) = resp.hover_pos().or_else(|| resp.interact_pointer_pos()) {
        let edge = app.ui.motion.audio_drag.as_ref().map_or_else(|| hit(p.x), |d| d.edge);
        ui.ctx().set_cursor_icon(if edge == ClipEdge::Move { egui::CursorIcon::Move } else { egui::CursorIcon::ResizeHorizontal });
    }
    if resp.drag_started()
        && let Some(p) = ui.ctx().input(|i| i.pointer.press_origin()).or_else(|| resp.interact_pointer_pos())
    {
        app.ui.motion.audio_drag = Some(AudioDrag { page, edge: hit(p.x), origin_x: p.x, duration_ms: f.settings.duration_ms, orig: track.clone() });
        if !selected {
            acts.push(Act::Click(item, shift));
        }
        acts.push(Act::BeginEdit("Edit audio track"));
    }
    if resp.dragged()
        && let (Some(drag), Some(p)) = (app.ui.motion.audio_drag.clone(), resp.interact_pointer_pos())
    {
        let dx_ms = ((p.x - drag.origin_x) / scale) as i64;
        acts.push(Act::AudioDrag { page: drag.page, edge: drag.edge, orig: drag.orig, dx_ms });
    }
    if resp.drag_stopped() {
        app.ui.motion.audio_drag = None;
        acts.push(Act::EndEdit);
    }
    if resp.clicked() {
        acts.push(Act::Click(item, shift));
    }
}

/// The audio track as moved or trimmed by `dx_ms` from its state at the start of the drag:
/// `Move` slides it, `TrimStart` cuts or brings back the file's start, `TrimEnd` its end.
fn audio_dragged(orig: &motion::AudioTrack, edge: ClipEdge, dx_ms: i64) -> motion::AudioTrack {
    let by = |t: u32| ms(i64::from(t).saturating_add(dx_ms));
    match edge {
        ClipEdge::Move => orig.moved_to(by(orig.start_ms)),
        ClipEdge::TrimStart => orig.trimmed_start(by(orig.start_ms)),
        ClipEdge::TrimEnd => orig.trimmed_end(by(orig.end_ms())),
    }
}

/// Whether `path` names a sound file the timeline takes.
pub(crate) fn is_audio(path: &std::path::Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| figcraft_format::audio::EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

/// The timeline, while sound files are dragged over it: the canvas shows its drop overlay there.
pub fn audio_drop_target(app: &FigApp, ctx: &egui::Context) -> Option<Rect> {
    let area = app.ui.motion.area?;
    let over = ctx.input(|i| i.pointer.latest_pos().or(i.pointer.hover_pos())).is_some_and(|p| area.contains(p));
    let sound = ctx.input(|i| !i.raw.hovered_files.is_empty() && i.raw.hovered_files.iter().all(|f| f.path.as_deref().is_some_and(is_audio)));
    (over && sound).then_some(area)
}

/// Sound files let go over the timeline become audio tracks of the page, starting where they were
/// let go on the lane (at 0 over the rows' names), behind the card other dropped files wait behind.
fn take_dropped_audio(app: &mut FigApp, ui: &Ui, page: NodeId, settings: &TimelineSettings, area: Rect) {
    let pos = ui.input(|i| i.pointer.latest_pos().or(i.pointer.hover_pos())).filter(|p| area.contains(*p));
    if pos.is_none() || ui.input(|i| i.raw.dropped_files.is_empty()) {
        return;
    }
    let dropped = ui.ctx().input_mut(|i| {
        let (mine, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut i.raw.dropped_files).into_iter().partition(|f| is_audio(f.path()));
        i.raw.dropped_files = rest;
        mine
    });
    let track_x = area.left() + LEFT_W;
    let scale = pxms(track_x, area.right(), settings.duration_ms);
    let start =
        pos.filter(|p| p.x > track_x).map_or(0.0, |p| settings.snap_to_frame(((p.x - track_x - TIME_PAD + app.ui.motion.scroll_x) / scale).max(0.0)));
    let Some((uid, file)) = app.session.ds().ok().map(|d| (d.uid, d.doc.name.clone())) else { return };
    for f in dropped {
        let path = f.path().to_path_buf();
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let mut params = json!({"page": page.0, "name": name, "start": start.round()});
        let read = if path.exists() {
            params["path"] = json!(path.to_string_lossy());
            None
        } else {
            Some(crate::dropped_bytes(&f, &name))
        };
        let target = crate::pending_open::ImportTarget { uid, page, name: file.clone() };
        app.ui.pending_opens.push(crate::pending_open::PendingOpen {
            label: name,
            params,
            command: "motion.audio",
            target: Some(target),
            read,
            opened: None,
        });
    }
}

fn prop_of(row: &Row) -> AnimProperty {
    match row.kind {
        RowKind::Property(p) => p,
        _ => AnimProperty::Opacity,
    }
}

/// The easing applied to the segment that starts at `time_ms` (the start keyframe's easing).
fn seg_easing(app: &FigApp, node: NodeId, prop: AnimProperty, time_ms: u32) -> Option<Ease> {
    app.session.doc().ok().and_then(|d| d.node(node)).and_then(|n| n.motion.track(prop)).and_then(|tr| tr.key_at(time_ms)).map(|k| k.easing)
}

/// The easing's curve drawn at 10×7 inside a segment's style block.
fn mini_curve(p: &egui::Painter, c: egui::Pos2, ease: Ease, col: egui::Color32) {
    let (lo, hi) = ease.value_range();
    let span = (hi - lo).max(1e-3);
    let (w, h) = (10.0, 7.0);
    let pts: Vec<egui::Pos2> = ease.sample(14).iter().map(|q| pos2(c.x - w / 2.0 + q[0] * w, c.y + h / 2.0 - (q[1] - lo) / span * h)).collect();
    p.add(Shape::line(pts, Stroke::new(1.0, col)));
}

fn settings_fps(app: &FigApp, page: NodeId) -> u32 {
    app.session.doc().ok().and_then(|d| d.timelines.get(&page).copied()).map(|s| s.fps).unwrap_or(60)
}

fn settings_dur(app: &FigApp, page: NodeId) -> u32 {
    app.session.doc().ok().and_then(|d| d.timelines.get(&page).copied()).map(|s| s.duration_ms).unwrap_or(2000)
}

fn acts2_play(app: &mut FigApp) {
    app.ui.motion.playing = !app.ui.motion.playing;
}

/// The items a click on `item` adds to the selection. A layer pulls in every track and clip under it,
/// so selecting a parent carries all its children; every other item adds just itself.
fn expand(app: &FigApp, _page: NodeId, item: SelItem) -> Vec<SelItem> {
    if let SelItem::Layer(n) = item {
        let mut v = vec![SelItem::Layer(n)];
        if let Ok(doc) = app.session.doc()
            && let Some(node) = doc.node(n)
        {
            for tr in node.motion.tracks.iter().filter(|t| !t.is_empty()) {
                v.push(SelItem::Track(n, tr.property));
            }
            for c in &node.motion.clips {
                v.push(SelItem::Clip(n, c.id));
            }
        }
        v
    } else {
        vec![item]
    }
}

/// Reconciles the single-item caches (which the inspector and keyframe ops read) from the `selection`
/// set. `selected_clip` is left alone so the inspector's own clip pick isn't overwritten every frame.
fn sync_caches(app: &mut FigApp) {
    let sel = &app.ui.motion.selection;
    app.ui.motion.easing_target = sel.iter().filter(|s| matches!(s, SelItem::Segment(..))).count() == 1;
    app.ui.motion.selected = sel.iter().find_map(|s| match s {
        SelItem::Key(n, p, t) => Some(SelectedKey { node: *n, property: *p, time_ms: *t }),
        SelItem::Segment(n, p, t) => Some(SelectedKey { node: *n, property: *p, time_ms: *t }),
        _ => None,
    });
    app.ui.motion.selected_track =
        sel.iter().find_map(|s| if let SelItem::Track(n, p) = s { Some(SelectedTrack { node: *n, property: *p }) } else { None });
}

/// Applies the acts collected while drawing the body: a selection prune, then each act, then the
/// keyboard shortcuts and the Delete/Backspace handling.
fn apply(app: &mut FigApp, ui: &Ui, page: NodeId, area: Rect, acts: Vec<Act>) {
    // Drop selections whose layer is no longer in the canvas/document selection, so rows that vanished
    // don't keep stale highlights.
    let live = app.session.selection();
    app.ui.motion.selection.retain(|s| matches!(s, SelItem::Audio(p, _) if *p == page) || live.contains(&s.node()));
    for act in acts {
        apply_one(app, page, act);
    }
    apply_keys(app, ui, page, area);
}

/// One act. A drag rejected by the read-only check records nothing, so its frames are skipped here
/// instead of failing a command each frame.
fn apply_one(app: &mut FigApp, page: NodeId, act: Act) {
    match act {
        Act::Fold(id) => {
            if !app.ui.motion.folded.remove(&id) {
                app.ui.motion.folded.insert(id);
            }
        }
        Act::FoldAll => {
            if app.ui.motion.folded.is_empty() {
                if let Ok(doc) = app.session.doc() {
                    for id in motion::animated_nodes(doc, page) {
                        app.ui.motion.folded.insert(id);
                    }
                }
            } else {
                app.ui.motion.folded.clear();
            }
        }
        Act::Click(item, shift) => apply_click(app, page, item, shift),
        Act::AddKey(node, prop, time) => edit(app, "Add keyframe", |a| add_key(a, node, prop, time)),
        Act::MoveKey(k, time) => {
            if app.ui.motion.edit_blocked {
                return;
            }
            // Keep the moved key (and its segment, if selected) under its new time.
            let had_seg =
                app.ui.motion.selection.iter().any(|s| matches!(s, SelItem::Segment(n, p, t) if *n == k.node && *p == k.property && *t == k.time_ms));
            app.ui
                .motion
                .selection
                .retain(|s| !matches!(s, SelItem::Key(n, p, t) | SelItem::Segment(n, p, t) if *n == k.node && *p == k.property && *t == k.time_ms));
            let time = move_key(app, k, time);
            app.ui.motion.selection.insert(SelItem::Key(k.node, k.property, time));
            if had_seg {
                app.ui.motion.selection.insert(SelItem::Segment(k.node, k.property, time));
            }
            app.ui.motion.selected = Some(SelectedKey { node: k.node, property: k.property, time_ms: time });
        }
        Act::SetLoop(on) => edit(app, "Loop animation", |a| set_loop(a, page, on)),
        // The page stays the one the button was on, whichever is open when the dialog answers.
        Act::Export => crate::menus::export_motion_gif(app, Some(page)),
        Act::Play => {
            if app.ui.motion.playing {
                app.ui.motion.playing = false;
            } else {
                // Pressing play on the last frame restarts from the top instead of twitching.
                let settings = app.session.doc().ok().and_then(|d| d.timelines.get(&page).copied()).unwrap_or_default();
                if app.ui.motion.playhead_ms >= settings.duration_ms as f64 && !settings.looping {
                    app.ui.motion.playhead_ms = 0.0;
                }
                app.ui.motion.playing = true;
            }
        }
        Act::AddKeyAtPlayhead => {
            if let Some(id) = app.session.selection().first().copied() {
                let time = app.ui.motion.playhead_ms.max(0.0) as u32;
                edit(app, "Add keyframe", |a| add_key_for_layer(a, id, time));
            }
        }
        Act::Seek(t) => app.ui.motion.playhead_ms = t as f64,
        Act::SetDuration(ms) => edit(app, "Animation duration", |a| set_duration(a, page, ms)),
        Act::ClearSelection => {
            // Clear only the timeline selection, not the canvas/document one: clicking blank leaves the
            // layers where they are (rule: blank = no timeline selection).
            app.ui.motion.selection.clear();
            app.ui.motion.selected = None;
            app.ui.motion.selected_track = None;
            app.ui.motion.selected_clip = None;
            app.ui.motion.easing_target = false;
            app.ui.motion.clip_popover = None;
            app.ui.motion.clip_pop = None;
        }
        Act::ToggleVisible(n) => {
            let visible = app.session.doc().ok().and_then(|d| d.node(n)).is_some_and(|nd| nd.visible);
            app.set_props(&[n], json!({"visible": !visible}));
        }
        Act::LayerDrag { node, edge, lo, hi, orig, dx_ms } => {
            if app.ui.motion.edit_blocked {
                return;
            }
            let m = layer_dragged(&orig, lo, hi, edge, dx_ms);
            app.run("motion.replace", json!({"node": node.0, "motion": m}));
        }
        Act::ClipDrag { node, id, edge, orig, dx_ms } => {
            if app.ui.motion.edit_blocked {
                return;
            }
            let c = clip_dragged(&orig, edge, dx_ms);
            app.run("motion.clipUpdate", json!({"node": node.0, "id": id, "clip": c}));
        }
        Act::AudioDrag { page, edge, orig, dx_ms } => {
            if app.ui.motion.edit_blocked {
                return;
            }
            let a = audio_dragged(&orig, edge, dx_ms);
            app.run("motion.audioUpdate", json!({"page": page.0, "id": a.id, "start": a.start_ms, "trimIn": a.trim_in_ms, "trimOut": a.trim_out_ms}));
        }
        Act::SetVolume(page, id, volume) => edit(app, "Audio volume", |a| {
            a.run("motion.audioUpdate", json!({"page": page.0, "id": id, "volume": volume}));
        }),
        Act::ToggleTrackVisible(n, prop) => {
            if app.session.begin_interaction("Toggle track visibility").is_ok() {
                app.run("motion.track", json!({"node": n.0, "property": prop.name()}));
                let _ = app.session.commit_interaction();
            }
        }
        Act::ToggleKey(node, prop) => {
            let time = app.ui.motion.playhead_ms.max(0.0) as u32;
            let exists =
                app.session.doc().ok().and_then(|d| d.node(node)).and_then(|n| n.motion.track(prop)).is_some_and(|tr| tr.key_at(time).is_some());
            if exists {
                edit(app, "Delete keyframe", |a| delete_key(a, SelectedKey { node, property: prop, time_ms: time }));
                app.ui.motion.selected = None;
            } else {
                edit(app, "Add keyframe", |a| add_key(a, node, prop, time));
            }
        }
        Act::BeginEdit(label) => {
            // A document that refuses the gesture (read-only, or a preview) records nothing: the drag's
            // frames then skip their command instead of failing one per frame.
            app.ui.motion.edit_blocked = app.session.begin_interaction(label).is_err();
        }
        Act::EndEdit => end_edit(app),
    }
}

fn end_edit(app: &mut FigApp) {
    let _ = app.session.commit_interaction();
    app.ui.motion.edit_blocked = false;
}

/// Ends an audio track drag whose row never saw the release (scrolled away, or the timeline
/// hidden or closed first), so the timeline doesn't stay drawn at the drag's scale.
pub(crate) fn end_lost_audio_drag(app: &mut FigApp) {
    if app.ui.motion.audio_drag.take().is_some() {
        end_edit(app);
    }
}

/// A click on a timeline item: expand a layer to its children, toggle a re-clicked item off, extend
/// with Shift, and keep the canvas layer visible.
fn apply_click(app: &mut FigApp, page: NodeId, item: SelItem, shift: bool) {
    // A layer click expands to every track and clip under it (rule: picking a parent selects all its
    // children together).
    let add = expand(app, page, item);
    let primary_in = app.ui.motion.selection.contains(&item);
    if primary_in {
        // Re-clicking a selected item toggles just it (and its expansion) off.
        for s in &add {
            app.ui.motion.selection.remove(s);
        }
        if let SelItem::Clip(n, cid) = item {
            if app.ui.motion.selected_clip == Some((n, cid)) {
                app.ui.motion.selected_clip = None;
            }
            if app.ui.motion.clip_popover == Some((n, cid)) {
                app.ui.motion.clip_popover = None;
                app.ui.motion.clip_pop = None;
            }
        }
    } else if shift {
        // Shift extends the selection instead of replacing it.
        for s in &add {
            app.ui.motion.selection.insert(*s);
        }
        if let SelItem::Clip(n, cid) = item {
            app.ui.motion.selected_clip = Some((n, cid));
            app.ui.motion.clip_popover = Some((n, cid));
            app.ui.motion.clip_just_opened = true;
        }
    } else {
        // Plain click: a single, unique selection.
        app.ui.motion.selection.clear();
        for s in &add {
            app.ui.motion.selection.insert(*s);
        }
        if let SelItem::Clip(n, cid) = item {
            app.ui.motion.selected_clip = Some((n, cid));
            app.ui.motion.clip_popover = Some((n, cid));
            app.ui.motion.clip_just_opened = true;
        } else {
            app.ui.motion.selected_clip = None;
        }
    }
    // Keep the layer visible: mirror a layer pick into the canvas selection without ever removing from it.
    if let SelItem::Layer(n) = item {
        let mut sel = app.session.selection();
        if !sel.contains(&n) {
            sel.push(n);
            app.session.set_selection(sel);
        }
    }
    sync_caches(app);
}

/// Keyboard shortcuts (Space/Comma/Period/Home/End) and Delete/Backspace, only when no text field
/// holds the keyboard.
fn apply_keys(app: &mut FigApp, ui: &Ui, page: NodeId, area: Rect) {
    // The canvas holding the keyboard is no field: the timeline's keys still work then.
    let typing = a11y::field_focused(ui.ctx());
    // Shortcuts, only when no text field has the keyboard: Space plays, , / . step one frame.
    if !typing {
        let step = 1000.0 / settings_fps(app, page).max(1) as f64;
        // Only while the pointer is over the timeline: Space also pans the canvas when held.
        if ui.rect_contains_pointer(area) && ui.input(|i| i.key_pressed(Key::Space)) {
            acts2_play(app);
        }
        if ui.input(|i| i.key_pressed(Key::Comma)) {
            app.ui.motion.playhead_ms = (app.ui.motion.playhead_ms - step).max(0.0);
        }
        if ui.input(|i| i.key_pressed(Key::Period)) {
            app.ui.motion.playhead_ms += step;
        }
        if ui.input(|i| i.key_pressed(Key::Home)) {
            app.ui.motion.playhead_ms = 0.0;
        }
        if ui.input(|i| i.key_pressed(Key::End)) {
            app.ui.motion.playhead_ms = settings_dur(app, page) as f64;
        }
    }
    // Read the key before consuming it: consuming first made the check below see it as gone, so Delete
    // never removed the selected keyframe. A field that holds the keyboard keeps its own Delete and
    // Backspace, so the timeline leaves them alone then.
    let del = !typing && ui.input(|i| i.key_pressed(Key::Delete) || i.key_pressed(Key::Backspace));
    if del && !app.ui.motion.selection.is_empty() {
        // Swallow the key so the global shortcut does not delete the whole layer.
        ui.input_mut(|i| {
            i.consume_key(egui::Modifiers::NONE, Key::Delete);
            i.consume_key(egui::Modifiers::NONE, Key::Backspace);
        });
    }
    if del {
        // Everything the selection holds goes in one undo step: keyframes and segments first, then clips.
        let keys: Vec<SelectedKey> = app
            .ui
            .motion
            .selection
            .iter()
            .filter_map(|s| match *s {
                SelItem::Key(n, p, t) | SelItem::Segment(n, p, t) => Some(SelectedKey { node: n, property: p, time_ms: t }),
                _ => None,
            })
            .collect();
        let clips: Vec<(NodeId, u32)> =
            app.ui.motion.selection.iter().filter_map(|s| if let SelItem::Clip(n, cid) = *s { Some((n, cid)) } else { None }).collect();
        let audio: Vec<(NodeId, u32)> =
            app.ui.motion.selection.iter().filter_map(|s| if let SelItem::Audio(p, id) = *s { Some((p, id)) } else { None }).collect();
        let label = match (keys.is_empty(), clips.is_empty()) {
            (false, _) => "Delete keyframe",
            (true, false) => "Delete animation clip",
            (true, true) => "Delete audio track",
        };
        edit(app, label, |app| {
            for k in keys {
                delete_key(app, k);
            }
            for &(n, cid) in &clips {
                delete_clip(app, n, cid);
            }
            for (p, id) in audio {
                app.run("motion.audioDelete", json!({"page": p.0, "id": id}));
                app.ui.motion.selection.remove(&SelItem::Audio(p, id));
            }
        });
        for (n, cid) in clips {
            if app.ui.motion.selected_clip == Some((n, cid)) {
                app.ui.motion.selected_clip = None;
            }
            if app.ui.motion.clip_popover == Some((n, cid)) {
                app.ui.motion.clip_popover = None;
                app.ui.motion.clip_pop = None;
            }
        }
    }
}

/// Adds a keyframe for every property the layer already animates (the header's "+" button).
fn add_key_for_layer(app: &mut FigApp, node: NodeId, time_ms: u32) {
    app.run("motion.keyframe", json!({"ids": [node.0], "time": time_ms, "all": true}));
}

fn add_key(app: &mut FigApp, node: NodeId, prop: AnimProperty, time_ms: u32) {
    app.run("motion.keyframe", json!({"ids": [node.0], "property": prop.name(), "time": time_ms}));
    app.ui.motion.selection.insert(SelItem::Key(node, prop, time_ms));
    app.ui.motion.selected = Some(SelectedKey { node, property: prop, time_ms });
}

/// Moves a keyframe to `time_ms`, clamped between its neighbours. Returns the time it landed on, so
/// the selection follows the key that exists rather than the time the pointer asked for.
fn move_key(app: &mut FigApp, k: SelectedKey, time_ms: u32) -> u32 {
    let params = json!({"node": k.node.0, "property": k.property.name(), "time": k.time_ms, "to": time_ms});
    app.run("motion.keyframeMove", params).and_then(|v| v.get("time").and_then(Value::as_u64)).map_or(k.time_ms, |t| t as u32)
}

fn delete_key(app: &mut FigApp, k: SelectedKey) {
    app.run("motion.keyframeDelete", json!({"node": k.node.0, "property": k.property.name(), "time": k.time_ms}));
    app.ui
        .motion
        .selection
        .retain(|s| !matches!(s, SelItem::Key(n, p, t) | SelItem::Segment(n, p, t) if *n == k.node && *p == k.property && *t == k.time_ms));
    if app.ui.motion.selected == Some(k) {
        app.ui.motion.selected = None;
    }
}

fn delete_clip(app: &mut FigApp, node: NodeId, id: u32) {
    app.run("motion.clipDelete", json!({"node": node.0, "id": id}));
    app.ui.motion.selection.remove(&SelItem::Clip(node, id));
}

/// The clip as moved / trimmed by `dx_ms` from its state at the start of the drag.
///
/// `Move` slides the whole clip (delay only), `TrimStart` moves the start and keeps the end,
/// `TrimEnd` moves the end and keeps the start. Recomputing from the original each frame (rather
/// than adding a per-frame delta) is what keeps a move from drifting the length.
/// A drag result in ms, clamped into what a clip or key can store.
fn ms(v: i64) -> u32 {
    v.clamp(0, i64::from(u32::MAX)) as u32
}

fn clip_dragged(orig: &motion::Clip, edge: ClipEdge, dx_ms: i64) -> motion::Clip {
    let mut c = orig.clone();
    let d0 = orig.duration_ms.max(1) as i64;
    let cycles = match orig.repeat {
        motion::ClipRepeat::Times(n) => n.max(1) as i64,
        _ => 1,
    };
    // A stored file may hold `u32::MAX` for both: saturate rather than overflow, then clamp back.
    let total = d0.saturating_mul(cycles);
    let delay = i64::from(orig.delay_ms);
    match edge {
        ClipEdge::Move => {
            c.delay_ms = ms(delay.saturating_add(dx_ms));
        }
        ClipEdge::TrimStart => {
            let end = delay.saturating_add(total);
            let start = delay.saturating_add(dx_ms).clamp(0, end - cycles);
            c.delay_ms = ms(start);
            c.duration_ms = ms(((end - start) / cycles).max(1));
        }
        ClipEdge::TrimEnd => {
            let end = delay.saturating_add(total).saturating_add(dx_ms).max(delay + cycles);
            c.duration_ms = ms(((end - delay) / cycles).max(1));
        }
    }
    c
}

/// The layer's whole motion as moved or time-stretched by `dx_ms` from its state at the drag start.
/// `Move` slides everything by one delta clamped by the earliest item, so the span keeps its width;
/// the ends stretch the clips and keys about the other end.
fn layer_dragged(orig: &motion::NodeMotion, lo: u32, hi: u32, edge: ClipEdge, dx_ms: i64) -> motion::NodeMotion {
    let mut m = orig.clone();
    let min_start = m.clips.iter().map(|c| c.delay_ms).chain(m.tracks.iter().flat_map(|t| t.keys.iter().map(|k| k.time_ms))).min().unwrap_or(0);
    if edge == ClipEdge::Move {
        let d = dx_ms.max(-i64::from(min_start));
        for c in &mut m.clips {
            c.delay_ms = ms(i64::from(c.delay_ms).saturating_add(d));
        }
        for t in &mut m.tracks {
            for k in &mut t.keys {
                k.time_ms = ms(i64::from(k.time_ms).saturating_add(d));
            }
        }
        return m;
    }
    // A span with no width — one keyframe at 0 ms, which is where the playhead starts — has
    // nothing to stretch. Returning it unchanged also keeps the clamps below ordered: trimming
    // the start would otherwise clamp to `hi - 1`, and `Ord::clamp` panics when its bounds cross.
    if hi <= lo {
        return m;
    }
    let span = (hi - lo) as f64;
    let (new_lo, new_hi) = if edge == ClipEdge::TrimStart {
        (ms(i64::from(lo).saturating_add(dx_ms).clamp(0, i64::from(hi) - 1)), hi)
    } else {
        (lo, ms(i64::from(hi).saturating_add(dx_ms).max(i64::from(lo) + 1)))
    };
    let f = (new_hi - new_lo) as f64 / span;
    let map = |t: u32| ((new_lo as f64 + (t as f64 - lo as f64) * f).round().max(0.0)) as u32;
    for c in &mut m.clips {
        let start = map(c.delay_ms);
        let end = map(c.delay_ms.saturating_add(c.duration_ms.max(1)));
        c.delay_ms = start;
        c.duration_ms = end.saturating_sub(start).max(1);
    }
    for t in &mut m.tracks {
        for k in &mut t.keys {
            k.time_ms = map(k.time_ms);
        }
    }
    m
}

fn set_loop(app: &mut FigApp, page: NodeId, on: bool) {
    set_timeline(app, page, json!({"loop": on}));
}

/// A ruler step that gives about six ticks over `duration` ms.
fn tick_step(duration_ms: f64) -> f64 {
    let raw = (duration_ms / 6.0).max(1.0);
    let p = 10f64.powf(raw.log10().floor());
    let n = raw / p;
    let m = if n <= 1.0 {
        1.0
    } else if n <= 2.0 {
        2.0
    } else if n <= 5.0 {
        5.0
    } else {
        10.0
    };
    (m * p).max(10.0)
}

/// The timeline of `doc`'s page, for the inspector and tests.
pub fn settings_of(doc: &Document, page: NodeId) -> TimelineSettings {
    doc.timelines.get(&page).copied().unwrap_or_default()
}

/// Keeps the shared state type visible to the module tree.
pub type State = MotionUi;

#[cfg(test)]
mod tests {
    use super::{clip_dragged, fps_text, layer_dragged, settings_of, tick_step};

    #[test]
    fn close_leaves_motion_without_seeking_the_ruler_underneath() {
        let mut u = crate::layers_drag_tests::Ui::new(figcraft_engine::Session::new());
        let width = u.app.ui.right_width;
        crate::motion::set_open(&mut u.app, true);
        u.frame(vec![]);
        u.frame(vec![]);
        let area = u.app.ui.motion.area.unwrap();
        let click = |u: &mut crate::layers_drag_tests::Ui, at| {
            u.frame(vec![egui::Event::PointerMoved(at)]);
            u.button(at, true);
            u.button(at, false);
            u.frame(vec![]);
        };
        let y = area.top() + super::HEADER_H / 2.0;
        click(&mut u, egui::pos2(area.center().x, y));
        let time = u.app.ui.motion.playhead_ms;
        assert!(time > 0.0 && u.app.ui.motion_open, "the ruler still seeks");
        click(&mut u, egui::pos2(area.right() - 18.0, y));
        assert!(!u.app.ui.motion_open, "Close should leave Motion");
        assert_eq!(u.app.ui.motion.playhead_ms, time, "closing must not seek");
        assert_eq!(u.app.ui.right_width, width);
    }

    #[test]
    fn a_frame_rate_under_one_keeps_its_fraction() {
        let shown = |f: f64| -> f64 { fps_text(Some(f), 24).split(" / ").next().unwrap().parse().unwrap() };
        for f in [0.5, 0.25, 0.04] {
            assert!((shown(f) - f).abs() < 0.01, "{f} shows as {}", fps_text(Some(f), 24));
        }
        assert!((shown(58.4) - 58.0).abs() < f64::EPSILON, "{}", fps_text(Some(58.4), 24));
    }
    use crate::motion::ClipEdge;
    use figcraft_doc::Document;
    use figcraft_doc::anim::motion;
    use figcraft_doc::anim::motion::{AnimProperty, AnimValue};

    #[test]
    fn stretching_a_zero_width_layer_span_keeps_the_motion() {
        // One keyframe at 0 ms — where the playhead starts — leaves a span with no width. Stretching
        // it has nothing to scale, and trimming its start would clamp to `hi - 1`, whose bounds
        // cross at `hi == 0` and panic.
        let mut m = motion::NodeMotion::default();
        m.ensure_track(AnimProperty::Position).set_key(0, AnimValue::Vec2(figcraft_geom::Vec2::new(4.0, 6.0)), None);
        for edge in [ClipEdge::TrimStart, ClipEdge::TrimEnd] {
            assert_eq!(layer_dragged(&m, 0, 0, edge, 40), m, "{edge:?}: nothing to stretch");
            assert_eq!(layer_dragged(&m, 0, 0, edge, -40), m, "{edge:?}: nor backwards");
        }
    }

    /// A text layer's text tracks sit under a Text row in inspector order, after its other tracks,
    /// whatever order they were keyed in.
    #[test]
    fn text_tracks_list_under_a_text_group_in_inspector_order() {
        let mut s = figcraft_engine::Session::new();
        let created = s.execute("text.create", &serde_json::json!({"text": "Hello", "x": 0, "y": 0})).unwrap();
        let layer = figcraft_doc::NodeId(created["id"].as_u64().unwrap());
        s.execute("select.set", &serde_json::json!({"ids": [layer]})).unwrap();
        let mut u = crate::layers_drag_tests::Ui::new(s);
        crate::motion::set_open(&mut u.app, true);
        for (prop, v) in
            [(AnimProperty::LineHeight, 150.0), (AnimProperty::Opacity, 0.5), (AnimProperty::FontSize, 20.0), (AnimProperty::LetterSpacing, 2.0)]
        {
            crate::motion::inspector::commit_anim_value(&mut u.app, layer, prop, AnimValue::Scalar(v));
        }
        let page = u.app.session.page().unwrap();
        let rows: Vec<String> = super::build_rows(&u.app, page)
            .iter()
            .map(|r| match r.kind {
                super::RowKind::Group => format!("[{}]", r.label),
                _ => r.label.clone(),
            })
            .collect();
        assert_eq!(rows[1..], ["Opacity", "[Text]", "Font size", "Line height", "Letter spacing"], "{rows:?}");
    }

    #[test]
    fn property_rows_follow_the_inspector_with_the_gradient_under_fill() {
        let mut s = figcraft_engine::Session::new();
        let made = s.execute("node.create", &serde_json::json!({"type": "rectangle", "x": 0, "y": 0, "width": 10, "height": 10})).unwrap();
        let layer = figcraft_doc::NodeId(made["id"].as_u64().unwrap());
        let page = s.page().unwrap();
        {
            let n = s.doc_mut().unwrap().node_mut(layer).unwrap();
            // Keyed out of order: stroke, a stop's colour, the end handle, the solid fill, a stop's position.
            let c = AnimValue::Color(figcraft_color::Color::BLACK);
            let v = AnimValue::Vec2(figcraft_geom::Vec2::ZERO);
            for (p, val) in [
                (AnimProperty::StrokeColor, c),
                (AnimProperty::GradientStopColor(1), c),
                (AnimProperty::GradientEnd, v),
                (AnimProperty::FillColor, c),
                (AnimProperty::GradientStopPosition(1), AnimValue::Scalar(0.5)),
                (AnimProperty::GradientStopColor(0), c),
                (AnimProperty::Opacity, AnimValue::Scalar(1.0)),
            ] {
                n.motion.ensure_track(p).set_key(0, val, None);
            }
        }
        s.execute("select.set", &serde_json::json!({"ids": [layer]})).unwrap();
        let u = crate::layers_drag_tests::Ui::new(s);
        let rows: Vec<String> =
            super::build_rows(&u.app, page).into_iter().filter(|r| matches!(r.kind, super::RowKind::Property(_))).map(|r| r.label).collect();
        assert_eq!(rows, ["Opacity", "Fill", "Stop 1 color", "Stop 2 position", "Stop 2 color", "Gradient end", "Stroke"]);
    }

    #[test]
    fn a_colour_value_shows_its_alpha() {
        let half = AnimValue::Color(figcraft_color::Color::new(1.0, 1.0, 1.0, 0.5));
        let opaque = AnimValue::Color(figcraft_color::Color::new(1.0, 1.0, 1.0, 1.0));
        let stop = AnimProperty::GradientStopColor(0);
        assert_eq!(super::value_text(stop, opaque), "#FFFFFF");
        assert_eq!(super::value_text(stop, half), "#FFFFFF80", "a fade in alpha alone still reads");
    }

    #[test]
    fn tick_step_gives_about_six_ticks() {
        for dur in [500.0, 2000.0, 10_000.0, 60_000.0] {
            let ticks = dur / tick_step(dur);
            assert!((2.0..=12.0).contains(&ticks), "{dur}: {ticks} ticks");
        }
    }

    #[test]
    fn settings_default_to_two_seconds() {
        let d = Document::new("t");
        let page = d.first_page().unwrap();
        let s = settings_of(&d, page);
        assert_eq!((s.duration_ms, s.fps, s.looping), (2000, 60, false));
    }

    fn clip() -> motion::Clip {
        motion::Clip::new(motion::ClipKind::Position, motion::ClipMode::In)
    }

    #[test]
    fn moving_a_clip_never_changes_its_length() {
        let orig = clip().delay(1000).dur(500);
        let m = clip_dragged(&orig, ClipEdge::Move, 250);
        assert_eq!((m.delay_ms, m.duration_ms), (1250, 500));
        let m = clip_dragged(&orig, ClipEdge::Move, -300);
        assert_eq!((m.delay_ms, m.duration_ms), (700, 500));
        // It never goes before 0.
        let m = clip_dragged(&orig, ClipEdge::Move, -5000);
        assert_eq!((m.delay_ms, m.duration_ms), (0, 500));
    }

    #[test]
    fn trimming_a_clip_end_keeps_the_other_end() {
        let orig = clip().delay(1000).dur(500);
        // Right end right: only longer.
        let t = clip_dragged(&orig, ClipEdge::TrimEnd, 200);
        assert_eq!((t.delay_ms, t.duration_ms), (1000, 700));
        // Right end left: only shorter — it must not move the clip.
        let t = clip_dragged(&orig, ClipEdge::TrimEnd, -300);
        assert_eq!((t.delay_ms, t.duration_ms), (1000, 200));
        // Left end left: the start moves, the end stays.
        let t = clip_dragged(&orig, ClipEdge::TrimStart, -150);
        assert_eq!((t.delay_ms, t.duration_ms), (850, 650));
        // Left end right: the start moves, the end stays.
        let t = clip_dragged(&orig, ClipEdge::TrimStart, 100);
        assert_eq!((t.delay_ms, t.duration_ms), (1100, 400));
    }

    #[test]
    fn dragging_a_clip_with_huge_stored_values_stays_in_range() {
        let orig = clip().delay(u32::MAX).dur(u32::MAX).repeat(motion::ClipRepeat::Times(u32::MAX));
        for edge in [ClipEdge::Move, ClipEdge::TrimStart, ClipEdge::TrimEnd] {
            for dx in [i64::MIN, -1, 0, 1, i64::MAX] {
                let c = clip_dragged(&orig, edge, dx);
                assert!(c.duration_ms >= 1, "{edge:?} {dx}");
            }
        }
        let m = motion::NodeMotion { tracks: Vec::new(), clips: vec![orig] };
        for edge in [ClipEdge::Move, ClipEdge::TrimStart, ClipEdge::TrimEnd] {
            for dx in [i64::MIN, i64::MAX] {
                let out = layer_dragged(&m, 0, u32::MAX, edge, dx);
                assert_eq!(out.clips.len(), 1);
            }
        }
    }

    #[test]
    fn clip_ends_clamp_without_moving_the_other() {
        let orig = clip().delay(0).dur(300);
        let t = clip_dragged(&orig, ClipEdge::TrimStart, -100);
        assert_eq!((t.delay_ms, t.duration_ms), (0, 300), "the start cannot go before 0");
        let t = clip_dragged(&orig, ClipEdge::TrimEnd, -1000);
        assert_eq!(t.duration_ms, 1, "a clip keeps at least 1 ms");
    }

    /// A save dialog that always answers `0`.
    struct SaveTo(std::path::PathBuf);
    impl crate::Services for SaveTo {
        fn pick_save(&mut self, _title: &str, _name: &str, _exts: &[&str]) -> crate::DialogFuture {
            Box::pin(std::future::ready(Some(self.0.clone())))
        }
    }

    /// A frame named `name`, `width` wide at `x`, whose rectangle moves over the first second of
    /// the page's timeline; its id.
    fn animated_frame(s: &mut figcraft_engine::Session, x: f64, width: f64, name: &str) -> serde_json::Value {
        use serde_json::json;
        let frame = s.execute("frame.create", &json!({"x": x, "y": 0, "width": width, "height": 40})).unwrap()["id"].clone();
        s.execute("node.set", &json!({"ids": [frame], "props": {"name": name}})).unwrap();
        let rect = s.execute("shape.rectangle", &json!({"parent": frame, "x": x, "y": 15, "width": 10, "height": 10})).unwrap()["id"].clone();
        for (t, to) in [(0, x), (1000, x + width - 10.0)] {
            let key = json!({"ids": [rect], "property": "Position", "time": t, "value": {"Vec2": {"x": to, "y": 15.0}}});
            s.execute("motion.keyframe", &key).unwrap();
        }
        frame
    }

    /// A page with one [`animated_frame`].
    fn moving_rectangle() -> figcraft_engine::Session {
        let mut s = figcraft_engine::Session::new();
        animated_frame(&mut s, 0.0, 100.0, "Slide");
        s
    }

    /// The GIF `motion.export` makes with `params`.
    fn gif_of(s: &mut figcraft_engine::Session, params: serde_json::Value) -> Vec<u8> {
        use base64::Engine as _;
        let r = s.execute("motion.export", &params).unwrap();
        base64::engine::general_purpose::STANDARD.decode(r["data"].as_str().unwrap()).unwrap()
    }

    /// The dialog answers asynchronously and the GIF is drawn on a worker: later frames take the
    /// answer, then the export ends.
    fn finish_export(u: &mut crate::layers_drag_tests::Ui) {
        for _ in 0..3 {
            u.frame(vec![]);
        }
        crate::control_async::finish_video(&mut u.app);
        assert!(u.app.ui.last_error.is_none(), "{:?}", u.app.ui.last_error);
    }

    /// The header's Export button on the timeline as the editor makes it (60 fps, faster than a
    /// GIF plays) asks for a lower rate, then where to save, and writes the GIF `motion.export`
    /// makes at that rate, drawn off the UI thread.
    #[test]
    fn the_export_button_saves_the_timelines_gif() {
        use egui::{Event, Modifiers, PointerButton, pos2};
        use serde_json::json;
        let mut s = moving_rectangle();
        let expected = gif_of(&mut s, json!({"fps": 30}));

        let path = std::env::temp_dir().join(format!("figcraft-timeline-export-{}.gif", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let mut u = crate::layers_drag_tests::Ui::new(s);
        u.app.services = Box::new(SaveTo(path.clone()));
        crate::motion::set_open(&mut u.app, true);
        u.frame(vec![]);
        // The button, in the header at the top of the 309 pt panel on the 900 pt test screen.
        let at = pos2(209.0, 900.0 - super::HEIGHT + super::HEADER_H / 2.0);
        u.frame(vec![Event::PointerMoved(at)]);
        u.frame(vec![Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }]);
        u.frame(vec![Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }]);
        assert!(matches!(u.app.ui.menu_input, Some(crate::dialogs::MenuInput::GifExport { fps: 60, .. })), "asks for a rate first");
        assert!(!path.exists(), "nothing written before the choice");
        crate::missing_fonts_tests::click_button(&mut u, "Export at 30 fps");
        finish_export(&mut u);
        let written = std::fs::read(&path).expect("the button writes the GIF where the dialog said");
        let _ = std::fs::remove_file(&path);
        assert_eq!(written, expected);
    }

    /// File ▸ Export animation as GIF… exports the page it started on even when another page (with
    /// no animation) is open by the time the save dialog answers; a timeline a GIF plays at its
    /// own rate asks for no rate. The dialog starts from the timeline's looping, and playing this
    /// GIF once leaves the timeline looping.
    #[test]
    fn the_gif_menu_item_saves_the_starting_pages_gif() {
        use serde_json::json;
        let mut s = moving_rectangle();
        s.execute("motion.timeline", &json!({"duration": 1000, "fps": 30, "loop": true})).unwrap();
        let page = s.page().unwrap();
        let expected = gif_of(&mut s, json!({"loop": false}));
        assert_ne!(expected, gif_of(&mut s, json!({})), "the timeline's own GIF repeats");

        let path = std::env::temp_dir().join(format!("figcraft-menu-gif-export-{}.gif", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let mut u = crate::layers_drag_tests::Ui::new(s);
        u.app.services = Box::new(SaveTo(path.clone()));
        u.frame(vec![]);
        assert!(crate::menus::available("motion.exportGif"));
        crate::menus::invoke(&mut u.app, "motion.exportGif");
        assert!(
            matches!(u.app.ui.menu_input, Some(crate::dialogs::MenuInput::GifExport { looping: true, .. })),
            "asks how it plays, as the timeline does at first"
        );
        crate::missing_fonts_tests::click_button(&mut u, "Play once");
        crate::missing_fonts_tests::click_button(&mut u, "Export GIF");
        let other = u.app.session.execute("page.add", &json!({"name": "Still"})).unwrap()["id"].clone();
        u.app.session.execute("page.select", &json!({"id": other})).unwrap();
        finish_export(&mut u);
        let written = std::fs::read(&path).expect("the export writes the GIF where the dialog said");
        let _ = std::fs::remove_file(&path);
        assert_eq!(written, expected);
        assert!(u.app.session.doc().unwrap().timelines[&page].looping, "the timeline still loops");
    }

    /// A page with two animated frames: the export asks which one, and writes that one's GIF.
    #[test]
    fn the_export_asks_which_animated_frame() {
        use serde_json::json;
        let mut s = figcraft_engine::Session::new();
        animated_frame(&mut s, 0.0, 100.0, "Intro");
        let outro = animated_frame(&mut s, 200.0, 140.0, "Outro");
        s.execute("motion.timeline", &json!({"duration": 1000, "fps": 30})).unwrap();
        let expected = gif_of(&mut s, json!({"node": outro}));
        assert_ne!(expected, gif_of(&mut s, json!({})), "the frames' GIFs differ");

        let path = std::env::temp_dir().join(format!("figcraft-gif-pick-frame-{}.gif", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let mut u = crate::layers_drag_tests::Ui::new(s);
        u.app.services = Box::new(SaveTo(path.clone()));
        u.frame(vec![]);
        crate::menus::invoke(&mut u.app, "motion.exportGif");
        assert!(matches!(&u.app.ui.menu_input, Some(crate::dialogs::MenuInput::GifExport { frames, .. }) if frames.len() == 2), "asks which frame");
        // Nothing to export until a frame is picked.
        crate::missing_fonts_tests::click_button(&mut u, "Export GIF");
        assert!(u.app.ui.menu_input.is_some() && !path.exists(), "no frame picked yet");
        crate::missing_fonts_tests::click_button(&mut u, "Outro");
        crate::missing_fonts_tests::click_button(&mut u, "Export GIF");
        finish_export(&mut u);
        let written = std::fs::read(&path).expect("the picked frame's GIF");
        let _ = std::fs::remove_file(&path);
        assert_eq!(written, expected);
    }

    /// The rate is asked of the file the export began in: picked after another file came to the
    /// front, it still exports the first file's timeline, and the file in front stays in front.
    #[test]
    fn the_rate_picked_after_switching_files_exports_the_first_file() {
        use serde_json::json;
        let mut s = moving_rectangle();
        let expected = gif_of(&mut s, json!({"fps": 30}));
        let first = s.ds().unwrap().uid;
        let path = std::env::temp_dir().join(format!("figcraft-gif-other-tab-{}.gif", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let mut u = crate::layers_drag_tests::Ui::new(s);
        u.app.services = Box::new(SaveTo(path.clone()));
        u.frame(vec![]);
        crate::menus::invoke(&mut u.app, "motion.exportGif");
        assert!(u.app.ui.menu_input.is_some(), "asks for a rate");
        // Another file, with an animation of its own, in front before the rate is picked.
        u.app.session.execute("file.new", &json!({})).unwrap();
        let other = animated_frame(&mut u.app.session, 0.0, 300.0, "Other");
        let second = u.app.session.ds().unwrap().uid;
        assert_ne!(first, second);
        assert!(other.is_number());
        crate::missing_fonts_tests::click_button(&mut u, "Export at 30 fps");
        finish_export(&mut u);
        assert_eq!(u.app.session.ds().unwrap().uid, second, "the file in front stays in front");
        let written = std::fs::read(&path).expect("the first file's GIF");
        let _ = std::fs::remove_file(&path);
        assert_eq!(written, expected);
    }

    /// The file whose tab moves to a window of its own while the rate is asked is still the one
    /// exported, though the save dialog opens in the window it left, with another file in front.
    #[test]
    fn the_rate_picked_after_its_tab_moved_away_exports_its_file() {
        use serde_json::json;
        let mut s = moving_rectangle();
        let expected = gif_of(&mut s, json!({"fps": 30}));
        let first = s.ds().unwrap().uid;
        let path = std::env::temp_dir().join(format!("figcraft-gif-moved-tab-{}.gif", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let mut u = crate::layers_drag_tests::Ui::new(s);
        u.app.services = Box::new(SaveTo(path.clone()));
        u.frame(vec![]);
        crate::menus::invoke(&mut u.app, "motion.exportGif");
        assert!(u.app.ui.menu_input.is_some(), "asks for a rate");
        // Another animated file, then the first file's tab moves to a new window.
        u.app.session.execute("file.new", &json!({})).unwrap();
        animated_frame(&mut u.app.session, 0.0, 300.0, "Other");
        let second = u.app.session.ds().unwrap().uid;
        let w = crate::windows::push(&mut u.app, crate::UiState::default(), Default::default());
        crate::windows::take_tabs(&mut u.app, w, &[first], Some(first));
        assert!(!u.app.shows(first) && u.app.shows(second), "the first file left this window");
        crate::missing_fonts_tests::click_button(&mut u, "Export at 30 fps");
        finish_export(&mut u);
        assert_eq!(u.app.session.ds().unwrap().uid, second, "the file in front stays in front");
        let written = std::fs::read(&path).expect("the first file's GIF");
        let _ = std::fs::remove_file(&path);
        assert_eq!(written, expected);
    }

    /// Where files are saved as downloads (the browser), the GIF is made a step a frame, so the
    /// editor keeps drawing while it is made, and then downloaded.
    #[test]
    fn a_downloaded_gif_is_made_a_step_a_frame() {
        use serde_json::json;
        type Handed = std::rc::Rc<std::cell::RefCell<Vec<(String, Vec<u8>)>>>;
        struct Downloads(Handed);
        impl crate::Services for Downloads {
            fn downloads(&self) -> bool {
                true
            }
            fn download(&mut self, name: &str, bytes: &[u8]) -> bool {
                self.0.borrow_mut().push((name.to_string(), bytes.to_vec()));
                true
            }
        }
        let mut s = moving_rectangle();
        s.execute("motion.timeline", &json!({"duration": 500, "fps": 10})).unwrap();
        let expected = gif_of(&mut s, json!({}));
        let handed = Handed::default();
        let mut u = crate::layers_drag_tests::Ui::new(s);
        u.app.services = Box::new(Downloads(handed.clone()));
        u.frame(vec![]);
        crate::menus::invoke(&mut u.app, "motion.exportGif");
        crate::missing_fonts_tests::click_button_now(&mut u, "Export GIF");
        assert!(u.app.ui.gif_export.is_some(), "under way");
        u.frame(vec![]);
        assert!(u.app.ui.gif_export.is_some() && handed.borrow().is_empty(), "one step a frame: not done after one");
        let mut frames = 1;
        while u.app.ui.gif_export.is_some() {
            u.frame(vec![]);
            frames += 1;
            assert!(frames < 100, "it ends");
        }
        assert!(frames >= 10, "a step a frame: {frames}");
        assert!(u.app.ui.last_error.is_none(), "{:?}", u.app.ui.last_error);
        let handed = handed.borrow();
        assert_eq!(handed.len(), 1);
        assert!(handed[0].0.ends_with(".gif"), "{}", handed[0].0);
        assert_eq!(handed[0].1, expected);
    }
}
