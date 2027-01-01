//! The Prototype tab: interactions (with an editor popover), flow starting points, scroll
//! behaviour, overlay settings and prototype settings. Every edit runs a `proto.*` command or
//! `node.set`.

use egui::{Align2, Color32, CornerRadius, Id, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui, pos2, vec2};
use figcraft_color::Paint;
use figcraft_doc::proto::{
    Action, ConditionalBlock, Direction, Easing, GAMEPAD_BUTTONS, GAMEPAD_NAMES, Interaction, KeyMods, Overflow, OverlayAnchor, OverlayPosition,
    ScrollPosition, Transition, Trigger, is_gamepad_button,
};
use figcraft_doc::{Document, Node, NodeId, NodeKind, VariableValue, proto};
use figcraft_engine::Session;
use serde_json::{Value, json};

use crate::FigApp;
use crate::a11y::Tip;
use crate::canvas::proto_canvas::{flows_of, move_start, visible_flow_frames};
use crate::i18n::{tr, tr_noop, trf};
use crate::icons::{self, Icon};
use crate::proto_editor::{Cx, Slot, set_action};
use crate::right::{menu_item, menu_popup, row};
use crate::theme::{Tokens, regular, semibold};
use crate::widgets::{self, FIELD_H, FieldEdit, Lead, PAD};

/// The interaction whose editor popover is open in the current window: (layer, index). Each
/// window has its own, so one window's Prototype panel doesn't close another's editor.
fn editor_id(viewport: egui::ViewportId) -> Id {
    Id::unique("proto_editor").with(viewport)
}

/// Opening (or closing) the editor also ends a selection of several connections.
pub fn open_editor(ctx: &egui::Context, target: Option<(NodeId, usize)>) {
    open_editor_in(ctx, ctx.viewport_id(), target);
}

/// A control request can address a hidden window from outside its frame.
pub(crate) fn open_editor_in(ctx: &egui::Context, viewport: egui::ViewportId, target: Option<(NodeId, usize)>) {
    let id = editor_id(viewport);
    ctx.data_mut(|d| d.remove::<Picked>(picked_id(viewport)));
    ctx.data_mut(|d| match target {
        Some(t) => {
            d.insert_temp(id, t);
        }
        None => {
            d.remove::<(NodeId, usize)>(id);
        }
    });
}

pub fn editor(ctx: &egui::Context) -> Option<(NodeId, usize)> {
    editor_in(ctx, ctx.viewport_id())
}

fn editor_in(ctx: &egui::Context, viewport: egui::ViewportId) -> Option<(NodeId, usize)> {
    let id = editor_id(viewport);
    ctx.data(|d| d.get_temp(id))
}

/// The undo label of an overlay background's opacity scrub.
const OVBG_SCRUB: &str = "Overlay background";

/// The overlay background opacity scrub in progress.
#[derive(Clone)]
struct OvbgScrub {
    /// The file it edits (its uid).
    document: u64,
    slot: Slot,
    /// The window it is dragged in: only that window's frames can tell its row went away.
    viewport: egui::ViewportId,
    /// That window's pass its row was last drawn in.
    pass: u64,
    /// Its layers and its file after its last write. None once another action took its slot: the
    /// drag ended there, and the rest of the gesture is ignored.
    last: Option<ScrubWrite>,
}

/// The layers and the file as an opacity scrub's last write left them.
type ScrubWrite = (crate::colorpicker::OverlayOwner, std::sync::Arc<Document>);

/// The undo label of edits made elsewhere during an opacity scrub, split off it.
const JOINED: &str = "Edit";

fn ovbg_scrub_id() -> Id {
    Id::unique("proto_ovbg_scrub")
}

/// The scrub of `slot` in `document` held in this window.
fn held_scrub(ctx: &egui::Context, document: u64, slot: &Slot) -> Option<OvbgScrub> {
    ctx.data(|d| d.get_temp::<OvbgScrub>(ovbg_scrub_id())).filter(|s| s.document == document && s.slot == *slot && s.viewport == ctx.viewport_id())
}

/// Note the scrub of `slot` in `document` as going on, its row drawn this pass, with what its last
/// write left (`last`).
fn note_scrub(ctx: &egui::Context, document: u64, slot: &Slot, last: Option<ScrubWrite>) {
    let now = OvbgScrub { document, slot: slot.clone(), viewport: ctx.viewport_id(), pass: ctx.cumulative_pass_nr(), last };
    ctx.data_mut(|d| d.insert_temp(ovbg_scrub_id(), now));
}

/// What the scrub at `slot` just wrote.
fn scrub_write(app: &FigApp, slot: &Slot) -> Option<ScrubWrite> {
    Some((crate::colorpicker::OverlayOwner::for_slot(app, slot)?, app.session.ds().ok()?.doc.clone()))
}

/// The selection and page a file showed before a request edited it.
type Shown = (Vec<NodeId>, NodeId);

/// Run a control request beside the opacity scrub held in this window. A control queue can drain
/// several edits between frames: the first document change of the scrubbed file splits the scrub
/// there, so later requests run with normal command history until the drag resumes.
pub(crate) fn beside_scrub<T>(session: &mut Session, ctx: &egui::Context, run: impl FnOnce(&mut Session) -> Result<T, String>) -> Result<T, String> {
    let document = ctx.data(|d| d.get_temp::<OvbgScrub>(ovbg_scrub_id())).map(|s| s.document);
    let shown = document.and_then(|uid| session.docs.iter().find(|ds| ds.uid == uid)).map(|ds| (ds.selection.clone(), ds.page));
    let result = run(session)?;
    if let Some(shown) = shown {
        split_control_scrub(session, ctx, shown);
    }
    Ok(result)
}

/// Split the held scrub at the edit a control request made in its file, which showed `shown`
/// before the request.
fn split_control_scrub(session: &mut Session, ctx: &egui::Context, shown: Shown) {
    let Some(mut scrub) = ctx.data(|d| d.get_temp::<OvbgScrub>(ovbg_scrub_id())) else { return };
    let Some((_, after)) = &mut scrub.last else { return };
    let Some(index) = session.docs.iter().position(|ds| ds.uid == scrub.document) else { return };
    let ds = &mut session.docs[index];
    let Some(it) = ds.interaction.as_mut().filter(|it| it.label == OVBG_SCRUB) else { return };
    if std::sync::Arc::ptr_eq(&ds.doc, after) {
        return;
    }
    // Read receipts have no undo step. If only receipts changed, carry them into both
    // snapshots so the next scrub update and the eventual undo retain them.
    if ds.doc.comments.len() == after.comments.len() && ds.doc.comments.iter().zip(&after.comments).any(|(a, b)| a.read_by != b.read_by) {
        let mut with_receipts = (**after).clone();
        for (saved, current) in with_receipts.comments.iter_mut().zip(&ds.doc.comments) {
            saved.read_by.clone_from(&current.read_by);
        }
        if with_receipts == *ds.doc {
            std::sync::Arc::make_mut(&mut it.doc).comments.clone_from(&ds.doc.comments);
            *after = ds.doc.clone();
            ctx.data_mut(|d| d.insert_temp(ovbg_scrub_id(), scrub));
            // In a live file the receipts go out now, apart from the scrub's undo step.
            session.live_sync_gesture_start(session.docs[index].uid);
            return;
        }
    }
    // A batch may have switched tabs after editing the scrubbed file.
    let active = std::mem::replace(&mut session.active, index);
    split_changed_scrub(session, after.clone(), Some(shown));
    session.active = active;
}

fn split_changed_scrub(session: &mut Session, after: std::sync::Arc<Document>, shown: Option<Shown>) {
    if session.ds().is_ok_and(|d| !std::sync::Arc::ptr_eq(&d.doc, &after) && *d.doc != *after) {
        split_scrub(session, after, shown);
    }
}

/// Commit the open opacity scrub as its last write left the file (`after`), then what edits made
/// elsewhere joined its gesture since (another action moved into its slot) as a step of their own.
/// Both steps go back to `shown` when the file showed it before those edits; theirs is then
/// recorded as made there and landed on the page shown now (which they may have changed).
fn split_scrub(session: &mut Session, after: std::sync::Arc<Document>, shown: Option<Shown>) {
    let Ok(ds) = session.ds_mut() else { return };
    if ds.interaction.as_ref().is_none_or(|it| it.label != OVBG_SCRUB) {
        return;
    }
    let joined = std::mem::replace(&mut ds.doc, after);
    let made_on = shown.as_ref().map(|(_, page)| *page);
    let now = shown.map(|(selection, page)| (std::mem::replace(&mut ds.selection, selection), std::mem::replace(&mut ds.page, page)));
    let _ = session.commit_interaction();
    // Should the second step not open, the file still keeps the joined edits.
    let _ = session.begin_interaction(JOINED);
    if let Ok(ds) = session.ds_mut() {
        ds.doc = joined;
        if let Some((selection, page)) = now {
            (ds.selection, ds.page) = (selection, page);
        }
    }
    let _ = match made_on {
        Some(page) => session.commit_interaction_made_on(page),
        None => session.commit_interaction(),
    };
}

/// Finish an overlay background opacity scrub whose row went away before the drag ended: its
/// interaction editor closed or moved to another interaction, another file came to the front, or
/// the row wasn't drawn (the layer deselected, the interface hidden). It is committed as its own
/// undo step in the file it was made in, before any other edit or undo can join or drop it. Called
/// in the scrub's own window (other windows' frames say nothing of its row): as a frame starts,
/// where the row was drawn last frame if it still shows; and before the shortcuts and when Escape
/// closes the editor (`drawn_this_frame`), after the panels drew it this frame if it still shows.
pub(crate) fn finish_lost_scrub(app: &mut FigApp, ctx: &egui::Context, drawn_this_frame: bool) {
    let Some(scrub) = ctx.data(|d| d.get_temp::<OvbgScrub>(ovbg_scrub_id())) else { return };
    if scrub.viewport != crate::windows::viewport(app.windows.current) {
        return;
    }
    let now = ctx.cumulative_pass_nr();
    // A shortcut addressed to this window from outside its frame can close its editor,
    // but the other viewport's pass number says nothing about this row.
    let drawn = ctx.viewport_id() != scrub.viewport || if drawn_this_frame { scrub.pass >= now } else { scrub.pass + 1 >= now };
    let shown =
        drawn && app.session.ds().is_ok_and(|d| d.uid == scrub.document) && editor_in(ctx, scrub.viewport) == Some((scrub.slot.node, scrub.slot.k));
    if shown {
        return;
    }
    let document = scrub.document;
    ctx.data_mut(|d| d.remove::<OvbgScrub>(ovbg_scrub_id()));
    let Some(index) = app.session.docs.iter().position(|d| d.uid == document) else { return };
    if app.session.docs[index].interaction.as_ref().is_none_or(|it| it.label != OVBG_SCRUB) {
        return;
    }
    let active = app.session.active;
    app.session.active = index;
    // Edits made elsewhere since its last write (a reorder that took its row away) are a step of
    // their own.
    match scrub.last {
        Some((_, after)) => split_scrub(&mut app.session, after, None),
        None => {
            let _ = app.session.commit_interaction();
        }
    }
    app.session.active = active;
}

/// Connections (layer, interaction index) selected on the canvas.
fn picked_id(viewport: egui::ViewportId) -> Id {
    Id::unique("proto_picked").with(viewport)
}

#[derive(Clone)]
struct Picked {
    document: u64,
    wires: Vec<(NodeId, usize)>,
    // The exact interaction lists at selection and after each shared destination edit. History
    // owns the older documents while undo can reach them.
    current: std::sync::Arc<Document>,
    previous: Vec<std::sync::Weak<Document>>,
}

pub fn pick(app: &mut FigApp, ctx: &egui::Context, wires: Vec<(NodeId, usize)>) {
    let mut ids = Vec::new();
    for (n, _) in &wires {
        if !ids.contains(n) {
            ids.push(*n);
        }
    }
    app.session.set_selection(ids);
    open_editor(ctx, wires.first().copied().filter(|_| wires.len() == 1));
    if !wires.is_empty()
        && let Ok(ds) = app.session.ds()
    {
        let picked = Picked { document: ds.uid, wires, current: ds.doc.clone(), previous: vec![] };
        let id = picked_id(ctx.viewport_id());
        ctx.data_mut(|d| d.insert_temp(id, picked));
    }
}

pub fn picked(ctx: &egui::Context, viewport: egui::ViewportId, ds: &figcraft_engine::DocState) -> Vec<(NodeId, usize)> {
    let id = picked_id(viewport);
    let Some(p) = ctx.data(|d| d.get_temp::<Picked>(id)) else { return Vec::new() };
    let same_layers = ds.selection.iter().all(|s| p.wires.iter().any(|(n, _)| n == s)) && p.wires.iter().all(|(n, _)| ds.selection.contains(n));
    let matches = |doc: &std::sync::Arc<Document>| {
        std::sync::Arc::ptr_eq(doc, &ds.doc)
            || ds.selection.iter().all(|n| doc.node(*n).zip(ds.doc.node(*n)).is_some_and(|(a, b)| a.interactions == b.interactions))
    };
    if p.document == ds.uid && same_layers && (matches(&p.current) || p.previous.iter().filter_map(|v| v.upgrade()).any(|doc| matches(&doc))) {
        return p.wires;
    }
    ctx.data_mut(|d| d.remove::<Picked>(id));
    Vec::new()
}

/// The path (as `proto.action.set` takes it) of the action a connection on the canvas draws: the
/// first with a destination, in [`proto::walk`]'s order.
fn dest_path(actions: &[Action], depth: usize) -> Option<Vec<usize>> {
    for (i, a) in actions.iter().enumerate() {
        if a.dest().is_some() {
            return Some(vec![i]);
        }
        if let Action::Conditional { blocks } = a
            && depth < proto::MAX_ACTION_DEPTH
        {
            for (b, block) in blocks.iter().enumerate() {
                if let Some(rest) = dest_path(&block.actions, depth + 1) {
                    return Some([i, b].into_iter().chain(rest).collect());
                }
            }
        }
    }
    None
}

/// The action a connection on the canvas draws, and its path, when it leads to a frame (navigate,
/// open or swap overlay: any frame can take its place).
fn frame_action(doc: &Document, (n, k): (NodeId, usize)) -> Option<(Vec<usize>, &Action)> {
    let actions = &doc.node(n)?.interactions.get(k)?.actions;
    let path = dest_path(actions, 0)?;
    let a = figcraft_engine::cmd::proto_actions::action_at(actions, &path)?;
    matches!(a, Action::Navigate { .. } | Action::OpenOverlay { .. } | Action::SwapOverlay { .. }).then_some((path, a))
}

/// A connection's action pointed at frame `dest`, with its path.
fn retargeted(doc: &Document, c: (NodeId, usize), dest: NodeId) -> Option<(Vec<usize>, Action)> {
    let (path, a) = frame_action(doc, c)?;
    let mut a = a.clone();
    match &mut a {
        Action::Navigate { dest: d, .. } | Action::OpenOverlay { dest: d, .. } | Action::SwapOverlay { dest: d } => *d = dest,
        _ => return None,
    }
    Some((path, a))
}

/// Point every connection in `picked` at `dest`, in one undo step.
fn retarget(app: &mut FigApp, ctx: &egui::Context, doc: &std::sync::Arc<Document>, picked: &[(NodeId, usize)], dest: NodeId) {
    let steps: Vec<Value> = picked
        .iter()
        .filter_map(|&(n, k)| {
            let (path, action) = retargeted(doc, (n, k), dest)?;
            Some(json!({"command": "proto.action.set", "params": {"ids": [n], "index": k, "path": path, "action": action}}))
        })
        .collect();
    if app.run("command.batch", json!({"label": "Change destination", "commands": steps})).is_some()
        && let Ok(ds) = app.session.ds()
    {
        let id = picked_id(ctx.viewport_id());
        ctx.data_mut(|d| {
            if let Some(mut p) = d.get_temp::<Picked>(id) {
                p.previous.retain(|v| v.strong_count() > 0);
                p.previous.push(std::sync::Arc::downgrade(doc));
                p.current = ds.doc.clone();
                d.insert_temp(id, p);
            }
        });
    }
}

/// Delete the selected interaction (when one is active in the Prototype tab), or the connections
/// selected together. Returns true if an interaction was deleted.
pub fn delete_selected_interaction(app: &mut FigApp, ctx: &egui::Context) -> bool {
    if app.ui.right_tab != crate::RightTab::Prototype {
        return false;
    }
    let viewport = crate::windows::viewport(app.windows.current);
    let Ok(ds) = app.session.ds() else { return false };
    let mut wires = picked(ctx, viewport, ds);
    let single = editor_in(ctx, viewport);
    if wires.is_empty() && single.is_none() {
        return false;
    }
    open_editor_in(ctx, viewport, None);
    // A scrub held in the editor is its own undo step, before the delete; so is a drag in the
    // picker of an overlay background, which closes with the editor.
    finish_lost_scrub(app, ctx, true);
    let uid = app.session.ds().map_or(0, |d| d.uid);
    if matches!(&app.ui.picker, Some(crate::colorpicker::PickerTarget::OverlayBackground { document, .. }) if *document == uid) {
        crate::colorpicker::close(app);
    }
    if wires.len() > 1 {
        app.ui.pages_focus = None;
        wires.sort_by_key(|c| std::cmp::Reverse(c.1));
        let steps: Vec<Value> =
            wires.iter().map(|(n, k)| json!({"command": "proto.interaction.remove", "params": {"ids": [n], "index": k}})).collect();
        app.run("command.batch", json!({"label": "Remove interactions", "commands": steps}));
        return true;
    }
    let Some((node, index)) = single else { return false };
    if app.session.doc().ok().and_then(|d| d.node(node)).and_then(|n| n.interactions.get(index)).is_none() {
        return false;
    }
    // Delete went to the interaction, so a later one doesn't go to the Pages list.
    app.ui.pages_focus = None;
    let ids = targets_for(app, node);
    app.run("proto.interaction.remove", json!({"ids": ids, "index": index}));
    true
}

/// Close the interaction editor if open. Returns true if it was open.
pub fn close_editor(ctx: &egui::Context) -> bool {
    close_editor_in(ctx, ctx.viewport_id())
}

pub(crate) fn close_editor_in(ctx: &egui::Context, viewport: egui::ViewportId) -> bool {
    if capturing(ctx) || crate::variable_ui::picker_open(ctx) {
        return false;
    }
    if editor_in(ctx, viewport).is_some() || ctx.data(|d| d.get_temp::<Picked>(picked_id(viewport)).is_some()) {
        open_editor_in(ctx, viewport, None);
        true
    } else {
        false
    }
}

const TRIGGERS: [&str; 12] = [
    tr_noop("On click"),
    tr_noop("On drag"),
    tr_noop("While hovering"),
    tr_noop("While pressing"),
    tr_noop("Key/Gamepad"),
    tr_noop("Mouse enter"),
    tr_noop("Mouse leave"),
    tr_noop("Mouse down"),
    tr_noop("Mouse up"),
    tr_noop("After delay"),
    tr_noop("After video ends"),
    tr_noop("Video reaches a time"),
];

fn trigger_kind(t: &Trigger) -> &'static str {
    match t {
        Trigger::OnClick => "On click",
        Trigger::OnDrag => "On drag",
        Trigger::OnHover => "While hovering",
        Trigger::OnPress => "While pressing",
        Trigger::KeyPress { .. } | Trigger::KeyRelease { .. } => "Key/Gamepad",
        Trigger::MouseEnter => "Mouse enter",
        Trigger::MouseLeave => "Mouse leave",
        Trigger::MouseDown => "Mouse down",
        Trigger::MouseUp => "Mouse up",
        Trigger::AfterDelay { .. } => "After delay",
        Trigger::AfterVideoEnds => "After video ends",
        Trigger::VideoTime { .. } => "Video reaches a time",
    }
}

fn trigger_of(kind: &str, cur: &Trigger) -> Trigger {
    match kind {
        "On drag" => Trigger::OnDrag,
        "While hovering" => Trigger::OnHover,
        "While pressing" => Trigger::OnPress,
        "Key/Gamepad" => match cur {
            Trigger::KeyPress { .. } | Trigger::KeyRelease { .. } => cur.clone(),
            _ => Trigger::KeyPress { key: String::new() },
        },
        "Mouse enter" => Trigger::MouseEnter,
        "Mouse leave" => Trigger::MouseLeave,
        "Mouse down" => Trigger::MouseDown,
        "Mouse up" => Trigger::MouseUp,
        "After delay" => match cur {
            Trigger::AfterDelay { ms } => Trigger::AfterDelay { ms: *ms },
            _ => Trigger::AfterDelay { ms: 800 },
        },
        "After video ends" => Trigger::AfterVideoEnds,
        "Video reaches a time" => match cur {
            Trigger::VideoTime { secs } => Trigger::VideoTime { secs: *secs },
            _ => Trigger::VideoTime { secs: 1.0 },
        },
        _ => Trigger::OnClick,
    }
}

/// The trigger as the list shows it ("Key/Gamepad Space", "After delay 800ms").
fn trigger_summary(t: &Trigger) -> String {
    match t {
        Trigger::KeyPress { key } if key.is_empty() => tr("Key/Gamepad").into(),
        // A controller button names itself ("Gamepad A").
        Trigger::KeyPress { key } if is_gamepad_button(key) => key.clone(),
        Trigger::KeyPress { key } => trf("Key/Gamepad {key}", &[("key", key)]),
        Trigger::KeyRelease { key } if key.is_empty() => tr("Key/Gamepad release").into(),
        Trigger::KeyRelease { key } if is_gamepad_button(key) => trf("{key} release", &[("key", key)]),
        Trigger::KeyRelease { key } => trf("Key/Gamepad release {key}", &[("key", key)]),
        Trigger::AfterDelay { ms } => trf("After delay {ms}ms", &[("ms", ms)]),
        Trigger::VideoTime { secs } => trf("Video reaches {secs}s", &[("secs", secs)]),
        other => tr(trigger_kind(other)).into(),
    }
}

const TRANSITIONS: [&str; 8] = [
    tr_noop("Instant"),
    tr_noop("Dissolve"),
    tr_noop("Smart animate"),
    tr_noop("Move in"),
    tr_noop("Move out"),
    tr_noop("Push"),
    tr_noop("Slide in"),
    tr_noop("Slide out"),
];

fn transition_of(label: &str, cur: Transition) -> Transition {
    let d = cur.direction().unwrap_or_default();
    match label {
        "Dissolve" => Transition::Dissolve,
        "Smart animate" => Transition::SmartAnimate,
        "Move in" => Transition::MoveIn { direction: d },
        "Move out" => Transition::MoveOut { direction: d },
        "Push" => Transition::Push { direction: d },
        "Slide in" => Transition::SlideIn { direction: d },
        "Slide out" => Transition::SlideOut { direction: d },
        _ => Transition::Instant,
    }
}

/// Destinations a "Change to" can pick: the variants next to the layer's component.
fn variants_for(doc: &Document, id: NodeId) -> Vec<NodeId> {
    let comp = figcraft_engine::components::owning_component(doc, id).or_else(|| match doc.node(id).map(|n| &n.kind) {
        Some(NodeKind::Instance { component, .. }) => Some(*component),
        _ => None,
    });
    let set = comp
        .and_then(|c| doc.node(c))
        .and_then(|c| c.parent)
        .filter(|p| doc.node(*p).is_some_and(|n| matches!(n.kind, NodeKind::ComponentSet { .. })));
    match set.and_then(|s| doc.node(s)) {
        Some(s) => s.children.clone(),
        None => comp.into_iter().collect(),
    }
}

/// Destinations for navigate/overlay actions: the page's top-level frames.
fn frames_for(doc: &Document, page: NodeId) -> Vec<NodeId> {
    doc.top_frames(page)
}

/// Destinations for "Navigate to": the top-level frames, then the sections (navigating to a
/// section shows the frame of it shown last, else its first).
fn nav_targets(doc: &Document, page: NodeId) -> Vec<NodeId> {
    let mut v = frames_for(doc, page);
    v.extend(doc.sections_in(page));
    v
}

fn name_of(doc: &Document, id: NodeId) -> String {
    doc.node(id).map(|n| n.name.clone()).unwrap_or_else(|| tr("Missing layer").into())
}

/// One-line action summary ("Navigate to Frame 2").
pub(crate) fn action_summary(doc: &Document, a: &Action) -> String {
    let vars = &doc.variables;
    match a {
        Action::OpenUrl { url, .. } if !url.is_empty() => trf("Open link {url}", &[("url", url)]),
        Action::SetVariable { variable, expr, .. } => {
            let name = vars.get_by_id(variable).map_or(variable.as_str(), |v| v.name.as_str());
            match expr {
                Some(e) => trf("Set {name} to {value}", &[("name", &name), ("value", &e.display(vars))]),
                None => trf("Set variable {name}", &[("name", &name)]),
            }
        }
        Action::SetVariableMode { collection, mode } => {
            let c = vars.collection_by_id(collection);
            let mode = c.and_then(|c| c.modes.iter().find(|m| &m.id == mode)).map_or(mode.as_str(), |m| m.name.as_str());
            trf("Set {name} to {value}", &[("name", &c.map_or(collection.as_str(), |c| c.name.as_str())), ("value", &mode)])
        }
        Action::Conditional { blocks } => match blocks.first().and_then(|b| b.condition.as_ref()) {
            Some(c) => trf("If {condition}", &[("condition", &c.display(vars))]),
            None => tr(a.label()).to_string(),
        },
        other => match other.dest() {
            Some(d) => format!("{} {}", tr(other.label()), name_of(doc, d)),
            None => tr(other.label()).to_string(),
        },
    }
}

/// A plain variable value as commands take it (a set variable action, `variable.set`). References
/// and calculations give null: they have no plain form, so a caller resolves them first.
pub(crate) fn value_json(v: &VariableValue) -> Value {
    match v {
        VariableValue::Color(c) => json!(c.to_css_hex()),
        VariableValue::Number(n) => json!(n),
        VariableValue::Boolean(b) => json!(b),
        VariableValue::String(s) => json!(s),
        VariableValue::Easing(e) => json!(e),
        VariableValue::Alias(_) | VariableValue::ColorAlpha { .. } | VariableValue::ColorMix { .. } => Value::Null,
    }
}

/// A default action of the kind labelled `label` (None when it needs a destination and there is
/// none).
pub(crate) fn action_of(label: &str, doc: &Document, page: NodeId, node: NodeId, cur: Option<&Action>) -> Option<Action> {
    let own = doc.top_level_frame(node);
    let frames = frames_for(doc, page);
    let cur_dest = cur.and_then(|a| a.dest()).filter(|d| frames.contains(d));
    let frame_dest = cur_dest.or_else(|| frames.iter().copied().find(|f| Some(*f) != own)).or(frames.first().copied());
    Some(match label {
        "Navigate to" => Action::Navigate { dest: frame_dest?, preserve_scroll: matches!(cur, Some(Action::Navigate { preserve_scroll: true, .. })) },
        "Change to" => {
            let vs = variants_for(doc, node);
            let mine = figcraft_engine::components::owning_component(doc, node);
            Action::ChangeTo { dest: vs.iter().copied().find(|v| Some(*v) != mine).or(vs.first().copied())? }
        }
        "Back" => Action::Back,
        "Scroll to" => {
            let root = own?;
            let dest = doc.subtree(root).into_iter().skip(1).find(|i| *i != node)?;
            Action::ScrollTo { dest, offset: [0.0, 0.0] }
        }
        "Open link" => Action::OpenUrl { url: String::new(), new_tab: true },
        "Open overlay" => Action::OpenOverlay {
            dest: frame_dest?,
            position: OverlayPosition::Center,
            close_on_outside: true,
            background: None,
            offset: None,
            anchor: OverlayAnchor::Screen,
        },
        "Swap overlay" => Action::SwapOverlay { dest: frame_dest? },
        "Close overlay" => Action::CloseOverlay,
        "Set variable" => {
            let v = doc.variables.variables.first()?;
            let value = value_json(&figcraft_engine::cmd::proto_actions::start_value(&doc.variables, v));
            Action::SetVariable { variable: v.id.clone(), value, expr: None }
        }
        "Set variable mode" => {
            let c = doc.variables.collections.iter().find(|c| !c.modes.is_empty())?;
            // The mode after the default: switching to the default changes nothing.
            let m = c.modes.get(1).or(c.modes.first())?;
            Action::SetVariableMode { collection: c.id.clone(), mode: m.id.clone() }
        }
        "Conditional" => Action::Conditional {
            blocks: vec![ConditionalBlock {
                condition: Some(figcraft_engine::cmd::proto_actions::default_condition(&doc.variables)),
                actions: vec![],
            }],
        },
        _ => return crate::proto_media::video_action(label, doc, node, cur),
    })
}

/// The layers an edit of `node`'s interactions applies to: the whole selection when it includes
/// `node` and every selected layer has the same interactions, else just `node`.
pub(crate) fn targets_for(app: &FigApp, node: NodeId) -> Vec<NodeId> {
    let Ok(ds) = app.session.ds() else { return vec![node] };
    let sel = &ds.selection;
    let first = ds.doc.node(node).map(|n| &n.interactions);
    let same = sel.len() > 1 && sel.contains(&node) && sel.iter().all(|i| ds.doc.node(*i).map(|n| &n.interactions) == first);
    if same { sel.clone() } else { vec![node] }
}

fn patch(app: &mut FigApp, node: NodeId, index: usize, fields: Value) {
    let mut p = json!({"ids": targets_for(app, node), "index": index});
    if let (Some(o), Value::Object(f)) = (p.as_object_mut(), fields) {
        o.extend(f);
    }
    app.run("proto.interaction.set", p);
}

pub fn prototype(app: &mut FigApp, ui: &mut Ui) {
    let Ok(ds) = app.session.ds() else { return };
    let doc = ds.doc.clone();
    let sel = ds.selection.clone();
    let page = ds.page;
    if sel.is_empty() {
        open_editor(ui.ctx(), None);
        flows_overview(app, ui, &doc, page);
        widgets::separator(ui);
        settings(app, ui, &doc, page);
        return;
    }
    let picked = picked(ui.ctx(), ui.ctx().viewport_id(), ds);
    if picked.len() > 1 {
        picked_connections(app, ui, &doc, page, &picked);
        return;
    }
    let first = sel.first().copied().unwrap_or(NodeId(0));
    let Some(node) = doc.node(first).cloned() else { return };
    if let Some((n, _)) = editor(ui.ctx())
        && n != first
    {
        open_editor(ui.ctx(), None);
    }
    // Flow starting point (top-level frames).
    if doc.top_level_frame(first) == Some(first) {
        flow_section(app, ui, &doc, page, first);
        widgets::separator(ui);
    }
    let mixed = sel.iter().any(|i| doc.node(*i).map(|n| &n.interactions) != Some(&node.interactions));
    if mixed {
        mixed_interactions(app, ui, &doc, page, &sel);
    } else {
        interactions(app, ui, &doc, page, &node);
    }
    widgets::separator(ui);
    scroll_section(app, ui, &doc, &sel, &node);
    crate::proto_media::playback_section(app, ui, &doc, &sel);
}

/// Several layers with different interactions: "+" replaces them all with one click interaction
/// (one undo step); "Remove all" clears them.
fn mixed_interactions(app: &mut FigApp, ui: &mut Ui, doc: &Document, page: NodeId, sel: &[NodeId]) {
    let t = Tokens::get(ui.ctx());
    if widgets::section_header(ui, tr("Interactions"), &[(Icon::Plus, tr("Replace with a new interaction"))], false).is_some() {
        let first = sel.first().copied().unwrap_or(NodeId(0));
        let action = action_of("Navigate to", doc, page, first, None).unwrap_or(Action::Back);
        let steps = json!([
            {"command": "proto.interaction.clear", "params": {"ids": sel}},
            {"command": "proto.interaction.add", "params": {"ids": sel, "trigger": {"type": "onClick"}, "action": action}},
        ]);
        app.run("command.batch", json!({"label": "Replace interactions", "commands": steps}));
        open_editor(ui.ctx(), Some((first, 0)));
    }
    row(ui, 32.0, |ui| {
        widgets::label(ui, tr("Mixed interactions: click + to replace them"), t.text_secondary);
    });
    row(ui, 28.0, |ui| {
        if ui.add(egui::Button::new(egui::RichText::new(tr("Remove all")).font(regular(11.0)))).clicked() {
            app.run("proto.interaction.clear", json!({"ids": sel}));
        }
    });
}

/// Several connections selected on the canvas: one destination for them all (one undo step).
fn picked_connections(app: &mut FigApp, ui: &mut Ui, doc: &std::sync::Arc<Document>, page: NodeId, picked: &[(NodeId, usize)]) {
    let t = Tokens::get(ui.ctx());
    widgets::section_header(ui, tr("Interactions"), &[], false);
    row(ui, 32.0, |ui| {
        widgets::label(ui, &trf("Selected connections: {n}", &[("n", &picked.len())]), t.text_secondary);
    });
    let Some(actions) = picked.iter().map(|c| frame_action(doc, *c).map(|(_, a)| a)).collect::<Option<Vec<_>>>() else {
        row(ui, 32.0, |ui| {
            widgets::label(ui, tr("Only connections to frames can share a destination"), t.text_secondary);
        });
        return;
    };
    let cur = actions.first().and_then(|a| a.dest()).filter(|c| actions.iter().all(|a| a.dest() == Some(*c)));
    // Sections take a Navigate to only.
    let options = if actions.iter().all(|a| matches!(a, Action::Navigate { .. })) { nav_targets(doc, page) } else { frames_for(doc, page) };
    let text = cur.map(|d| name_of(doc, d)).unwrap_or_else(|| tr("Mixed").into());
    if let Some(d) = dest_menu(ui, doc, &options, cur, &text, tr("Destination")) {
        retarget(app, ui.ctx(), doc, picked, d);
    }
}

/// A square icon button painted at `rect`.
fn icon_button(ui: &mut Ui, id: Id, rect: Rect, icon: Icon, tip: &str) -> egui::Response {
    let t = Tokens::get(ui.ctx());
    let resp = ui.interact(rect, id, Sense::click()).tip(tip);
    if resp.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::same(5), t.hover);
    }
    icons::paint(ui.painter(), crate::widgets::icon_glyph_rect(rect), icon, t.icon);
    resp
}

/// One flow row: play, editable name, move, preview, remove.
fn flow_row(app: &mut FigApp, ui: &mut Ui, doc: &Document, page: NodeId, f: &proto::Flow) {
    let w = ui.available_width();
    let (r, _) = ui.allocate_exact_size(vec2(w, 32.0), Sense::hover());
    let button = |dx: f32| Rect::from_center_size(pos2(dx, r.center().y), vec2(24.0, 24.0));
    let play = button(r.min.x + PAD + 8.0);
    if icon_button(ui, Id::unique(("flow_play", f.start)), play, Icon::Play, tr("Present this flow")).clicked() {
        app.run("proto.present", json!({"start": f.start}));
    }
    let name_rect = Rect::from_min_max(pos2(play.max.x + 6.0, r.center().y - 9.0), pos2(r.max.x - 88.0, r.center().y + 9.0));
    if let Some(n) = widgets::text_field_inline(ui, Id::unique(("flow_name", f.start)), &f.name, name_rect, regular(11.0)) {
        app.run("proto.flow.rename", json!({"start": f.start, "name": n}));
    }
    let label = trf("Move {flow} to frame", &[("flow", &f.name)]);
    let resp = icon_button(ui, Id::unique(("flow_move", f.start)), button(r.max.x - 68.0), Icon::Move, &label);
    let menu = menu_popup(&resp).show(|ui| {
        let occupied = flows_of(doc, page);
        let mut destinations = visible_flow_frames(app, doc, page).filter(|id| !occupied.iter().any(|flow| flow.start == *id)).peekable();
        if destinations.peek().is_none() {
            ui.label(tr("No available frames"));
        }
        let to = destinations.find(|id| doc.node(*id).is_some_and(|n| menu_item(ui, &n.name, "")));
        if let Some(to) = to {
            move_start(app, f.start, to);
            app.ui.nav.go(crate::a11y::Region::Canvas);
            ui.close();
        }
    });
    crate::a11y::menu_button(&resp, &label, menu.is_some());
    if icon_button(ui, Id::unique(("flow_preview", f.start)), button(r.max.x - 44.0), Icon::Preview, tr("Preview this flow")).clicked() {
        app.run("proto.preview", json!({"start": f.start}));
    }
    if icon_button(ui, Id::unique(("flow_rm", f.start)), button(r.max.x - 20.0), Icon::Minus, tr("Remove starting point")).clicked() {
        app.run("proto.flow.remove", json!({"start": f.start}));
    }
}

fn flows_overview(app: &mut FigApp, ui: &mut Ui, doc: &Document, page: NodeId) {
    let t = Tokens::get(ui.ctx());
    let flows = flows_of(doc, page);
    if widgets::section_header(ui, tr("Flow starting points"), &[(Icon::Plus, tr("Add starting point"))], flows.is_empty()).is_some() {
        let free = doc.top_frames(page).into_iter().find(|f| !flows.iter().any(|x| x.start == *f));
        match free {
            Some(f) => {
                app.run("proto.flow.add", json!({"start": f}));
            }
            None => app.toast(tr("Every top-level frame already starts a flow")),
        }
    }
    if flows.is_empty() {
        widgets::note(ui, tr("Select a frame and add a starting point to present it as a flow."), t.text_secondary);
    }
    for f in flows {
        flow_row(app, ui, doc, page, f);
        // Its description under it (a formatted one on one line, without its marks; in full on hover).
        let d = crate::present::flow_description_plain(f, " ");
        let d = d.as_str();
        if !d.is_empty() {
            let w = ui.available_width();
            let (r, resp) = ui.allocate_exact_size(vec2(w, 18.0), Sense::hover());
            // Lined up with the flow's name (after the play button).
            let indent = PAD + 26.0;
            let shown = widgets::elide(ui, d, w - indent - PAD);
            ui.painter().text(pos2(r.min.x + indent, r.min.y + 1.0), Align2::LEFT_TOP, &shown, regular(10.5), t.text_secondary);
            if shown != d {
                resp.on_hover_text(d);
            }
        }
    }
}

/// Draw prototype settings: device and rotation, device colour, custom size, responsive
/// toggle and page background, running `proto.settings`.
fn settings(app: &mut FigApp, ui: &mut Ui, doc: &Document, page: NodeId) {
    if widgets::section_header(ui, tr("Prototype settings"), &[(Icon::Preview, tr("Open prototype preview"))], false).is_some() {
        app.run("proto.preview", json!({}));
    }
    let settings = match doc.node(page).map(|n| &n.kind) {
        Some(NodeKind::Page { prototype, .. }) => prototype.clone(),
        _ => proto::PrototypeSettings::default(),
    };
    let bg = settings.background;
    let model = settings.model();
    // Phones and tablets turn: a toggle beside the device picker.
    let rotates = model.is_some_and(|d| d.rotates);
    let landscape = settings.landscape();
    widgets::sublabels(ui, tr("Device"), None);
    row(ui, 32.0, |ui| {
        let w = ui.available_width() - if rotates { 32.0 } else { 0.0 };
        // Device names stay as they are; "None" and the custom size are ours.
        let custom = proto::PrototypeSettings::CUSTOM_DEVICE;
        let shown = if settings.device == "None" || settings.device == custom { tr(&settings.device) } else { settings.device.as_str() };
        let resp = widgets::dropdown(ui, shown, w, None);
        menu_popup(&resp).show(|ui| {
            let mut pick = None;
            if crate::right::menu_check(ui, settings.device == "None", tr("None"), "") {
                pick = Some("None");
            }
            ui.separator();
            for d in proto::PrototypeSettings::DEVICES.iter().map(|d| d.name) {
                if crate::right::menu_check(ui, d == settings.device, d, "") {
                    pick = Some(d);
                }
            }
            ui.separator();
            if crate::right::menu_check(ui, settings.device == custom, tr(custom), "") {
                pick = Some(custom);
            }
            if let Some(d) = pick {
                app.run("proto.settings", json!({"device": d}));
                ui.close();
            }
        });
        let tip = if landscape { tr("Rotate to portrait") } else { tr("Rotate to landscape") };
        if rotates && icons::button(ui, Icon::Rotate, 24.0, landscape, tip).clicked() {
            app.run("proto.settings", json!({"rotation": if landscape { "portrait" } else { "landscape" }}));
        }
    });
    if let Some(m) = model.filter(|m| !m.colors.is_empty()) {
        device_colors(app, ui, m.colors, settings.device_color());
    }
    if settings.device == proto::PrototypeSettings::CUSTOM_DEVICE {
        custom_size(app, ui, model);
    }
    row(ui, 32.0, |ui| {
        let clicked = widgets::checkbox(ui, settings.responsive, tr("Responsive"));
        ui.interact(ui.min_rect(), Id::unique("proto_responsive_tip"), Sense::hover()).on_hover_text(tr(RESPONSIVE_TIP));
        if clicked {
            app.run("proto.settings", json!({"responsive": !settings.responsive}));
        }
    });
    widgets::sublabels(ui, tr("Background"), None);
    // The new colour and, from a scrub, whether the scrub is over (live edits stay one undo step).
    let mut new_color: Option<(figcraft_color::Color, Option<bool>)> = None;
    let ctx = ui.ctx().clone();
    let (drawn_id, frame) = (background_drawn_id(&ctx), ctx.cumulative_frame_nr());
    ctx.data_mut(|d| d.insert_temp(drawn_id, frame));
    // Keep typed drafts in their window and discard them when it shows another file or page.
    let viewport = ctx.viewport_id();
    let hex_id = Id::unique("proto_bg").with(viewport);
    let opacity_id = Id::unique("proto_bg_a").with(viewport);
    let here = app.session.ds().ok().map(|d| (d.uid, page));
    if ctx.data(|d| d.get_temp(hex_id.with("owner"))) != Some(here) {
        widgets::drop_field_edit(&ctx, hex_id);
        widgets::drop_field_edit(&ctx, opacity_id);
        ctx.data_mut(|d| d.insert_temp(hex_id.with("owner"), here));
    }
    row(ui, 32.0, |ui| {
        let p = Paint::solid(bg);
        let (sw, opacity) = widgets::paint_field(ui, Id::unique("proto_bg_swatch"), opacity_id, &p, ui.available_width(), |child, text_r| {
            let r = text_r.shrink2(vec2(0.0, 4.0));
            // Not tied to the selection: the draft is bound to its file and page above.
            if let Some(h) = widgets::text_field_inline_in(child, hex_id, &bg.to_hex(), r, regular(11.0), tr("Background color (hex)"), false)
                && let Some(c) = widgets::typed_color(&h, bg)
            {
                new_color = Some((c, None));
            }
        });
        app.picker_control(crate::colorpicker::PickerTarget::PrototypeBackground, &sw);
        if let Some(edit) = opacity {
            new_color = Some(widgets::color_opacity_edit(bg, edit));
        }
    });
    if let Some((c, scrub)) = new_color {
        let p = json!({"background": c.to_css_hex()});
        match scrub {
            None => {
                app.run("proto.settings", p);
            }
            Some(done) => {
                // A scrub belongs to the document and page it began on. One that was ended for it
                // (its tab, page or row went away) or began elsewhere changes nothing here until
                // let go.
                let owner_id = background_scrub_doc_id(viewport);
                let owner = ctx.data(|d| d.get_temp::<(u64, NodeId)>(owner_id));
                let here = app.session.ds().map(|d| (d.uid, d.page)).ok();
                let open = app.session.ds().is_ok_and(|d| d.interaction.as_ref().is_some_and(|it| it.label == BACKGROUND_SCRUB));
                let ours = owner.is_none() || (owner == here && open);
                if ours && let Some(here) = here {
                    ctx.data_mut(|d| d.insert_temp(owner_id, here));
                    let _ = app.session.begin_interaction(BACKGROUND_SCRUB);
                    let _ = app.session.execute("proto.settings", &p);
                    if done {
                        let _ = app.session.commit_interaction();
                    }
                }
            }
        }
    }
}

/// The undo step a scrub of the prototype background's opacity is held open as.
const BACKGROUND_SCRUB: &str = "Prototype background";

/// Where the Background row notes the last frame this window drew it.
fn background_drawn_id(ctx: &egui::Context) -> Id {
    Id::unique("proto_bg_drawn").with(ctx.viewport_id())
}

/// Where this window notes the document and page its background scrub began on, until the
/// pointer is let go.
fn background_scrub_doc_id(viewport: egui::ViewportId) -> Id {
    Id::unique("proto_bg_scrub_doc").with(viewport)
}

/// Once a frame, after the panels: a background opacity scrub whose row is gone (another tab or
/// page, a selection, the panel hidden) can't be let go there, so it ends as one undo step now,
/// in the document and on the page it began on. Otherwise the edits after it would join its
/// undo step.
pub(crate) fn end_background_scrub(app: &mut FigApp, ctx: &egui::Context) {
    let (owner_id, drawn_id, frame) = (background_scrub_doc_id(ctx.viewport_id()), background_drawn_id(ctx), ctx.cumulative_frame_nr());
    let Some((uid, page)) = ctx.data(|d| d.get_temp::<(u64, NodeId)>(owner_id)) else { return };
    if background_scrub_open(app, uid) {
        let drawn = ctx.data(|d| d.get_temp::<u64>(drawn_id)) == Some(frame);
        let shown = app.session.ds().is_ok_and(|d| d.uid == uid && d.page == page);
        if shown && drawn && app.ui.right_tab == crate::RightTab::Prototype {
            return;
        }
        let _ = app.session.commit_interaction_on(uid, page);
    }
    // The rest of a drag that was ended for it changes nothing; the next one starts afresh.
    if !ctx.input(|i| i.pointer.primary_down()) {
        ctx.data_mut(|d| d.remove::<(u64, NodeId)>(owner_id));
    }
}

/// Whether document `uid` holds a background opacity scrub open.
fn background_scrub_open(app: &FigApp, uid: u64) -> bool {
    gesture_open(app, uid, BACKGROUND_SCRUB)
}

/// Whether document `uid` holds a gesture called `label` open.
fn gesture_open(app: &FigApp, uid: u64, label: &str) -> bool {
    app.session.docs.iter().any(|d| d.uid == uid && d.interaction.as_ref().is_some_and(|it| it.label == label))
}

/// Run `f` (a request from outside the window: automation, an agent) apart from a prototype
/// background gesture still held (an opacity scrub or a picker drag): the gesture is an undo step
/// of its own on the page it was made on before `f` runs, and when `f` changed its document (an
/// edit, an undo) the rest of the drag changes nothing until it is let go. A read leaves the
/// gesture going.
pub(crate) fn apart_from_background_gesture<R>(app: &mut FigApp, ctx: &egui::Context, f: impl FnOnce(&mut FigApp) -> R) -> R {
    use crate::colorpicker::PickerTarget;
    let owner_id = background_scrub_doc_id(crate::windows::viewport(app.windows.current));
    let scrub = ctx.data(|d| d.get_temp::<(u64, NodeId)>(owner_id)).filter(|(uid, _)| background_scrub_open(app, *uid));
    let picker = match &app.ui.picker_context {
        Some((PickerTarget::PrototypeBackground, uid, page, _))
            if app.ui.picker == Some(PickerTarget::PrototypeBackground) && gesture_open(app, *uid, "Color") =>
        {
            Some((*uid, *page))
        }
        _ => None,
    };
    let Some((uid, page)) = scrub.or(picker) else { return with_waiting_gesture(app, f) };
    #[cfg(not(target_arch = "wasm32"))]
    let from = app.session.undo_depth().0;
    let Some(aside) = app.session.set_held_gesture_aside(uid, page) else { return f(app) };
    // The gesture's step is the person's, not that of an agent's turn running now: committed
    // here in a file of its own, sent with the request's first edit in a live session.
    #[cfg(not(target_arch = "wasm32"))]
    let (to, in_front, live, agent_steps) =
        (app.session.undo_depth().0, app.session.ds().is_ok_and(|d| d.uid == uid), app.session.live_doc(uid), app.chat.agent_steps());
    #[cfg(not(target_arch = "wasm32"))]
    if in_front {
        app.chat.person_steps_below(uid, from, to);
    }
    let r = f(app);
    let goes_on = app.session.resume_held_gesture(aside);
    #[cfg(not(target_arch = "wasm32"))]
    if in_front && goes_on {
        app.chat.person_steps_below(uid, to, from);
    } else if in_front && live && app.session.live_aside_stepped(uid) {
        app.chat.person_step_inside(uid, from, agent_steps);
    }
    // A scrub whose gesture is over ignores the rest of its drag already (`settings`).
    if !goes_on && picker.is_some() {
        app.ui.picker_cut = true;
    }
    r
}

/// Run `f` while a background gesture set aside in the live file in front may still wait to sync
/// (a version preview kept it): when `f` sends it, its step is the person's, not an agent's.
fn with_waiting_gesture<R>(app: &mut FigApp, f: impl FnOnce(&mut FigApp) -> R) -> R {
    #[cfg(not(target_arch = "wasm32"))]
    let waiting = app
        .session
        .ds()
        .ok()
        .map(|d| d.uid)
        .filter(|uid| app.session.live_aside_waiting(*uid))
        .map(|uid| (uid, app.session.undo_depth().0, app.chat.agent_steps()));
    let r = f(app);
    #[cfg(not(target_arch = "wasm32"))]
    if let Some((uid, from, agent_steps)) = waiting
        && !app.session.live_aside_waiting(uid)
        && app.session.live_aside_stepped(uid)
    {
        app.chat.person_step_inside(uid, from, agent_steps);
    }
    r
}

/// What "Responsive" does, on hover.
const RESPONSIVE_TIP: &str =
    tr_noop("Resize frames to the device's screen (or the window without a device): their constraints and auto layout respond");

/// A device colour as a swatch paint.
fn color_paint(c: proto::DeviceColor) -> Paint {
    let [r, g, b] = c.rgb;
    Paint::solid(figcraft_color::Color::from_rgb8_const(r, g, b))
}

/// The colours the device comes in: its swatch and a picker (each colour with its swatch).
fn device_colors(app: &mut FigApp, ui: &mut Ui, colors: &[proto::DeviceColor], current: Option<proto::DeviceColor>) {
    widgets::sublabels(ui, tr("Color"), None);
    row(ui, 32.0, |ui| {
        if let Some(c) = current {
            widgets::swatch(ui, &color_paint(c), 16.0);
        }
        let w = ui.available_width();
        let resp = widgets::dropdown(ui, current.map_or("", |c| c.name), w, None);
        menu_popup(&resp).show(|ui| {
            for c in colors {
                let on = current.is_some_and(|x| x.name == c.name);
                let label = format!("{}{}", if on { "✓ " } else { "    " }, c.name);
                let paint = color_paint(*c);
                let picked = crate::right::menu_item_with(ui, &label, "", 22.0, |p, r, _| {
                    widgets::paint_swatch(p, Rect::from_center_size(pos2(r.max.x - 16.0, r.center().y), vec2(12.0, 12.0)), &paint);
                });
                if picked {
                    app.run("proto.settings", json!({"color": c.name}));
                    ui.close();
                }
            }
        });
    });
}

/// The custom size's screen: width and height fields and a button that swaps them.
fn custom_size(app: &mut FigApp, ui: &mut Ui, model: Option<proto::Device>) {
    let Some(d) = model else { return };
    let col = widgets::col_width(ui.available_width());
    widgets::sublabels(ui, tr("Size"), None);
    row(ui, 32.0, |ui| {
        for (key, lead, v) in [("width", "W", d.width), ("height", "H", d.height)] {
            if let Some(FieldEdit::Set(x) | FieldEdit::Scrub(x, true)) =
                widgets::number_field(ui, Id::unique(("proto_custom", key)), Lead::Text(lead), Some(v), "", col, 1.0)
                && let Some(x) = proto::PrototypeSettings::custom_side(x)
                && x != v
            {
                app.run("proto.settings", json!({ key: x }));
            }
        }
        if icons::button(ui, Icon::Rotate, 24.0, false, tr("Swap width and height")).clicked() && d.width != d.height {
            app.run("proto.settings", json!({"width": d.height, "height": d.width}));
        }
    });
}

/// Show, create or preview the flow starting at `frame` and edit its description.
fn flow_section(app: &mut FigApp, ui: &mut Ui, doc: &Document, page: NodeId, frame: NodeId) {
    let flows = flows_of(doc, page);
    let mine = flows.iter().find(|f| f.start == frame).cloned();
    // A flow's row has its own preview button.
    let buttons: &[(Icon, &str)] =
        if mine.is_none() { &[(Icon::Preview, tr("Preview this frame")), (Icon::Plus, tr("Add starting point"))] } else { &[] };
    match widgets::section_header(ui, tr("Flow starting point"), buttons, mine.is_none()) {
        Some(0) => {
            app.run("proto.preview", json!({"start": frame}));
        }
        Some(_) => {
            app.run("proto.flow.add", json!({"start": frame}));
        }
        None => {}
    }
    if let Some(f) = mine {
        flow_row(app, ui, doc, page, &f);
        // Several lines, for step-by-step instructions. Editing keeps the description's mode: a
        // plain one (from an older file) stays as written until the author turns formatting on.
        if let Some(d) = widgets::multiline_field(ui, Id::unique(("flow_desc", frame)), &f.description, tr("Add a description"), 2) {
            app.run("proto.flow.rename", json!({"start": frame, "description": d}));
        }
        row(ui, 32.0, |ui| {
            if widgets::checkbox(ui, f.formatted, tr("Format description")) {
                app.run("proto.flow.rename", json!({"start": frame, "formatted": !f.formatted}));
            }
        });
        if f.formatted {
            widgets::note(ui, tr("Use **bold**, *italics*, 1. numbered lists and [links](https://…)"), Tokens::get(ui.ctx()).text_secondary);
        }
    }
}

/// List a node's interactions, add a default click navigation (or Back), open the editor
/// popover and remove interactions.
fn interactions(app: &mut FigApp, ui: &mut Ui, doc: &Document, page: NodeId, node: &Node) {
    let t = Tokens::get(ui.ctx());
    let id = node.id;
    let list = node.interactions.clone();
    if widgets::section_header(ui, tr("Interactions"), &[(Icon::Plus, tr("Add interaction"))], list.is_empty()).is_some() {
        // Click → navigate to the next frame (or Back when there's nowhere to go).
        let action = action_of("Navigate to", doc, page, id, None).unwrap_or(Action::Back);
        if let Some(r) = app.run("proto.interaction.add", json!({"ids": targets_for(app, id), "trigger": {"type": "onClick"}, "action": action})) {
            let k = r.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
            open_editor(ui.ctx(), Some((id, k)));
        }
    }
    let open = editor(ui.ctx());
    let mut anchor: Option<Rect> = None;
    for (i, it) in list.iter().enumerate() {
        let w = ui.available_width();
        let (r, _) = ui.allocate_exact_size(vec2(w, 44.0), Sense::hover());
        let body = Rect::from_min_max(pos2(r.min.x + PAD - 6.0, r.min.y + 2.0), pos2(r.max.x - 40.0, r.max.y - 2.0));
        let resp = ui.interact(body, ui.scope_id().with(("proto_it", id, i)), Sense::click());
        let active = open == Some((id, i));
        if active {
            ui.painter().rect_filled(body, CornerRadius::same(5), t.selected_row);
            anchor = Some(r);
        } else if resp.hovered() {
            ui.painter().rect_filled(body, CornerRadius::same(5), t.hover);
        }
        // A small connection glyph, in a shade that reads on the row behind it.
        let g = pos2(body.min.x + 14.0, body.center().y);
        let ground = if active {
            t.selected_row
        } else if resp.hovered() {
            t.hover
        } else {
            t.panel
        };
        let glyph = crate::theme::accent_over(&t, ground);
        ui.painter().circle_stroke(g, 5.0, Stroke::new(1.2, glyph));
        ui.painter().circle_filled(g, 2.0, glyph);
        let tx = body.min.x + 28.0;
        let clip = ui.painter().with_clip_rect(body);
        clip.text(pos2(tx, body.center().y - 7.0), Align2::LEFT_CENTER, trigger_summary(&it.trigger), semibold(11.0), t.text);
        let summary = it.actions.iter().map(|a| action_summary(doc, a)).collect::<Vec<_>>().join(", ");
        clip.text(pos2(tx, body.center().y + 8.0), Align2::LEFT_CENTER, summary, regular(11.0), t.text_secondary);
        if resp.clicked() {
            open_editor(ui.ctx(), if active { None } else { Some((id, i)) });
        }
        let rm = Rect::from_center_size(pos2(r.max.x - 20.0, r.center().y), vec2(24.0, 24.0));
        if icon_button(ui, ui.scope_id().with(("proto_rm", id, i)), rm, Icon::Minus, tr("Remove interaction")).clicked() {
            open_editor(ui.ctx(), None);
            app.run("proto.interaction.remove", json!({"ids": targets_for(app, id), "index": i}));
            return;
        }
    }
    if let Some((n, k)) = open
        && n == id
        && let Some(it) = list.get(k)
    {
        let panel = ui.clip_rect().x_range();
        let y = anchor.map(|a| a.min.y).unwrap_or(ui.clip_rect().min.y + 80.0);
        editor_popover(app, ui.ctx(), InteractionPopover { doc, page, node: id, index: k, interaction: it, panel, y });
    } else if open.is_some_and(|(n, _)| n == id) {
        open_editor(ui.ctx(), None);
    }
}

/// The interaction editor, floating beside the panel (`panel`, its x range) on the canvas side,
/// its top at `y`.
struct InteractionPopover<'a> {
    doc: &'a Document,
    page: NodeId,
    node: NodeId,
    index: usize,
    interaction: &'a Interaction,
    panel: egui::Rangef,
    y: f32,
}

fn editor_popover(app: &mut FigApp, ctx: &egui::Context, popover: InteractionPopover<'_>) {
    let InteractionPopover { doc, page, node, index: k, interaction: it, panel, y } = popover;
    let t = Tokens::get(ctx);
    let width = 280.0;
    let screen = ctx.content_rect();
    let x = crate::popover::beside_panel(panel, width, 8.0, app.ui.mirrored);
    let pos = pos2(x, y.min(screen.max.y - 420.0).max(screen.min.y + 48.0));
    let mut close = false;
    let area = egui::Area::new(Id::unique("proto_editor_area")).fixed_pos(pos).order(egui::Order::Foreground).show(ctx, |ui| {
        egui::Frame::new()
            .fill(t.panel)
            .stroke(Stroke::new(1.0, t.border))
            .corner_radius(CornerRadius::same(8))
            .shadow(egui::epaint::Shadow { offset: [0, 4], blur: 16, spread: 0, color: t.shadow })
            .show(ui, |ui| {
                ui.set_width(width);
                ui.spacing_mut().item_spacing = vec2(8.0, 0.0);
                // Header.
                let (hr, _) = ui.allocate_exact_size(vec2(width, 40.0), Sense::hover());
                ui.painter().text(pos2(hr.min.x + PAD, hr.center().y), Align2::LEFT_CENTER, tr("Interaction"), semibold(11.0), t.text);
                let x = Rect::from_center_size(pos2(hr.max.x - 20.0, hr.center().y), vec2(24.0, 24.0));
                let xr = ui.interact(x, ui.scope_id().with("proto_editor_close"), Sense::click()).tip(tr("Close"));
                if xr.hovered() {
                    ui.painter().rect_filled(x, CornerRadius::same(5), t.hover);
                }
                icons::paint(ui.painter(), crate::widgets::icon_glyph_rect(x), Icon::Close, t.icon);
                if xr.clicked() {
                    close = true;
                }
                widgets::separator(ui);
                // Long action lists (conditionals) scroll inside the window. (An area's UI is as tall as
                // it was last frame: the minimum lets the list grow when an action opens.)
                let max_h = (screen.max.y - pos.y - 64.0).max(160.0);
                egui::ScrollArea::vertical().auto_shrink([false, true]).max_height(max_h).min_scrolled_height(max_h).show(ui, |ui| {
                    trigger_rows(app, ui, doc, node, k, it);
                    widgets::separator(ui);
                    widgets::sublabels(ui, if it.actions.len() > 1 { tr("Actions") } else { tr("Action") }, None);
                    let cx = Cx { doc, page, node, k };
                    crate::proto_editor::action_list(app, ui, &cx, &it.actions, &[]);
                    if figcraft_doc::proto::walk(&it.actions).any(animates) {
                        widgets::separator(ui);
                        animation_rows(app, ui, node, k, it);
                    }
                    ui.add_space(8.0);
                });
            });
    });
    if close {
        open_editor(ctx, None);
    } else {
        app.ui.proto_editor_rect = Some(area.response.rect);
    }
}

/// Whether the action plays an animation (the interaction's transition applies to it).
fn animates(a: &Action) -> bool {
    !matches!(
        a,
        Action::OpenUrl { .. } | Action::SetVariable { .. } | Action::SetVariableMode { .. } | Action::CloseOverlay | Action::Conditional { .. }
    )
}

/// Stable egui id for the prototype key-capture flag.
fn capture_id() -> Id {
    Id::unique("proto_key_capture")
}

fn capturing(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(capture_id())).unwrap_or(false)
}

/// Draw an interaction's trigger controls: trigger picker, mouse/delay fields, key capture
/// and controller-button selection, patching the interaction.
fn trigger_rows(app: &mut FigApp, ui: &mut Ui, doc: &Document, node: NodeId, k: usize, it: &Interaction) {
    let t = Tokens::get(ui.ctx());
    widgets::sublabels(ui, tr("Trigger"), None);
    row(ui, 32.0, |ui| {
        let resp = widgets::dropdown(ui, tr(trigger_kind(&it.trigger)), ui.available_width(), None);
        menu_popup(&resp).show(|ui| {
            // Video triggers only where there's a video.
            let video = figcraft_engine::cmd::proto_video::has_video(doc, node);
            for (i, l) in TRIGGERS.iter().enumerate().filter(|(i, _)| video || *i < 10) {
                if i == 4 || i == 5 || i == 9 || i == 10 {
                    ui.separator();
                }
                if menu_item(ui, tr(l), "") {
                    let next = trigger_of(l, &it.trigger);
                    patch(app, node, k, json!({"trigger": next}));
                    if matches!(next, Trigger::KeyPress { ref key } if key.is_empty()) {
                        ui.ctx().data_mut(|d| d.insert_temp(capture_id(), true));
                    }
                    ui.close();
                }
            }
        });
    });
    match &it.trigger {
        Trigger::MouseEnter | Trigger::MouseLeave | Trigger::MouseDown | Trigger::MouseUp => {
            row(ui, 32.0, |ui| {
                widgets::label(ui, tr("Delay"), t.text_secondary);
                delay_field(app, ui, (node, k, it), Id::unique(("proto_mouse_delay", node, k)), 96.0);
            });
        }
        Trigger::AfterDelay { ms } => {
            row(ui, 32.0, |ui| {
                widgets::label(ui, tr("Delay"), t.text_secondary);
                if let Some(FieldEdit::Set(v) | FieldEdit::Scrub(v, true)) =
                    widgets::number_field(ui, Id::unique(("proto_delay", node, k)), Lead::None, Some(f64::from(*ms)), "ms", 96.0, 10.0)
                    && v.is_finite()
                {
                    patch(app, node, k, json!({"trigger": {"type": "afterDelay", "ms": v.clamp(0.0, 600_000.0).round() as u32}}));
                }
            });
        }
        Trigger::VideoTime { secs } => {
            row(ui, 32.0, |ui| {
                widgets::label(ui, tr("Time"), t.text_secondary);
                if let Some(FieldEdit::Set(v) | FieldEdit::Scrub(v, true)) =
                    widgets::number_field(ui, Id::unique(("proto_video_time", node, k)), Lead::None, Some(*secs), "s", 96.0, 0.5)
                    && v.is_finite()
                {
                    patch(app, node, k, json!({"trigger": {"type": "videoTime", "secs": v.clamp(0.0, proto::MAX_VIDEO_SECS)}}));
                }
            });
        }
        Trigger::KeyPress { key } | Trigger::KeyRelease { key } => {
            let release = matches!(it.trigger, Trigger::KeyRelease { .. });
            let ty = if release { "keyRelease" } else { "keyPress" };
            row(ui, 32.0, |ui| {
                let cap = capturing(ui.ctx());
                let label = if cap {
                    tr("Press a key…").to_string()
                } else if key.is_empty() {
                    tr("Click to record a key").to_string()
                } else {
                    key.clone()
                };
                // The key field, and a menu of controller buttons beside it.
                let w = (ui.available_width() - PAD_MENU_W - ui.spacing().item_spacing.x).max(40.0);
                let (r, resp) = ui.allocate_exact_size(vec2(w, FIELD_H), Sense::click());
                let id = capture_id().with("field");
                ui.painter().rect_filled(r, CornerRadius::same(5), t.field);
                if cap {
                    ui.painter().rect_stroke(r, CornerRadius::same(5), Stroke::new(1.0, t.focus), StrokeKind::Inside);
                    ui.memory_mut(|m| m.request_focus(id));
                    let _ = ui.interact(r, id, Sense::focusable_noninteractive());
                    let pressed = ui.input(|i| {
                        i.events.iter().find_map(|e| match e {
                            egui::Event::Key { key, pressed: true, modifiers, .. } => Some((*key, *modifiers)),
                            _ => None,
                        })
                    });
                    if let Some((kk, m)) = pressed {
                        ui.ctx().data_mut(|d| d.remove::<bool>(capture_id()));
                        ui.memory_mut(|m| m.surrender_focus(id));
                        if kk != egui::Key::Escape || key.is_empty() {
                            // Held modifiers make it a combination (`Shift+K`).
                            let combo = KeyMods { ctrl: m.ctrl, alt: m.alt, shift: m.shift, cmd: m.mac_cmd }.combo(kk.name());
                            patch(app, node, k, json!({"trigger": {"type": ty, "key": combo}}));
                        }
                    }
                } else if resp.hovered() {
                    ui.painter().rect_stroke(r, CornerRadius::same(5), Stroke::new(1.0, t.field_hover_border), StrokeKind::Inside);
                }
                ui.painter().text(
                    pos2(r.min.x + 8.0, r.center().y),
                    Align2::LEFT_CENTER,
                    label,
                    regular(11.0),
                    if cap || key.is_empty() { t.text_secondary } else { t.text },
                );
                if resp.clicked() && !cap {
                    ui.ctx().data_mut(|d| d.insert_temp(capture_id(), true));
                }
                let pads = widgets::dropdown(ui, tr("Controller"), PAD_MENU_W, None);
                menu_popup(&pads).show(|ui| {
                    egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                        for (b, (playstation, switch)) in GAMEPAD_BUTTONS.into_iter().zip(GAMEPAD_NAMES) {
                            let mark = if key.eq_ignore_ascii_case(b) { format!("✓ {b}") } else { b.to_string() };
                            // The same button as other controllers call it (not a shortcut: `+` is a name).
                            let names = |p: &egui::Painter, row: Rect, _: Color32| {
                                let at = pos2(row.max.x - PAD_NAMES_INSET, row.center().y);
                                p.text(at, Align2::RIGHT_CENTER, format!("{playstation} · {switch}"), regular(11.0), t.text_secondary);
                            };
                            if crate::right::menu_item_with(ui, &mark, "", PAD_NAMES_W, names) {
                                ui.ctx().data_mut(|d| d.remove::<bool>(capture_id()));
                                patch(app, node, k, json!({"trigger": {"type": ty, "key": b}}));
                                ui.close();
                            }
                        }
                    });
                });
            });
            // When it fires (as the key goes down or comes up), and how long it is held first.
            row(ui, 32.0, |ui| {
                let resp = widgets::dropdown(ui, tr(if release { "On release" } else { "On press" }), KEY_PHASE_W, None);
                menu_popup(&resp).show(|ui| {
                    for (l, next) in [(tr_noop("On press"), "keyPress"), (tr_noop("On release"), "keyRelease")] {
                        let mark = if next == ty { format!("✓ {}", tr(l)) } else { tr(l).to_string() };
                        if menu_item(ui, &mark, "") {
                            patch(app, node, k, json!({"trigger": {"type": next, "key": key}}));
                            ui.close();
                        }
                    }
                });
                widgets::label(ui, tr("Hold"), t.text_secondary);
                delay_field(app, ui, (node, k, it), Id::unique(("proto_key_hold", node, k)), 72.0);
            });
        }
        _ => {}
    }
}

/// The delay of a mouse trigger or the hold time of a key trigger (`delayMs`), `width` wide; a
/// number variable can set it.
fn delay_field(app: &mut FigApp, ui: &mut Ui, (node, k, it): (NodeId, usize, &Interaction), id: Id, width: f32) {
    timing(app, ui, (node, k, it), "delay", width, |app, ui| {
        if let Some(FieldEdit::Set(v) | FieldEdit::Scrub(v, true)) =
            widgets::number_field(ui, id, Lead::None, Some(f64::from(it.delay_ms)), "ms", width, 10.0)
            && v.is_finite()
        {
            patch(app, node, k, json!({"delayMs": v.clamp(0.0, 600_000.0).round()}));
        }
    });
}

/// The width of the On press / On release menu under a key trigger's key.
const KEY_PHASE_W: f32 = 104.0;
/// The width of the controller button menu beside a key trigger's key.
const PAD_MENU_W: f32 = 92.0;
/// The room in a row of that menu for what other controllers call the button, and its inset.
const PAD_NAMES_W: f32 = 76.0;
const PAD_NAMES_INSET: f32 = 12.0;

/// A destination picker for the action at `slot`: `make` builds the action for the destination.
struct DestinationPicker<'a, Make> {
    doc: &'a Document,
    options: &'a [NodeId],
    current: Option<NodeId>,
    label: &'a str,
    make: Make,
    slot: &'a Slot,
}

fn dest_dropdown<Make>(app: &mut FigApp, ui: &mut Ui, picker: DestinationPicker<'_, Make>)
where
    Make: Fn(NodeId) -> Action,
{
    let DestinationPicker { doc, options, current: cur, label, make, slot } = picker;
    let text = cur.map(|d| name_of(doc, d)).unwrap_or_else(|| tr("None").into());
    if let Some(d) = dest_menu(ui, doc, options, cur, &text, label) {
        set_action(app, slot, make(d));
    }
}

/// A menu of destinations under `label`, showing `text`: the one picked from `options`.
fn dest_menu(ui: &mut Ui, doc: &Document, options: &[NodeId], cur: Option<NodeId>, text: &str, label: &str) -> Option<NodeId> {
    let mut picked = None;
    widgets::sublabels(ui, label, None);
    row(ui, 32.0, |ui| {
        let resp = widgets::dropdown(ui, text, ui.available_width(), Some(Icon::Frame));
        menu_popup(&resp).show(|ui| {
            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                for d in options {
                    let n = name_of(doc, *d);
                    let mark = if Some(*d) == cur { format!("✓ {n}") } else { n };
                    if menu_item(ui, &mark, "") {
                        picked = Some(*d);
                        ui.close();
                    }
                }
            });
        });
    });
    picked
}

/// The settings of the action at `slot` (set variable and conditional actions have their own
/// editors in `proto_editor`).
pub(crate) fn action_fields(app: &mut FigApp, ui: &mut Ui, doc: &Document, page: NodeId, slot: &Slot, action: &Action) {
    let node = slot.node;
    let frames = frames_for(doc, page);
    match action {
        Action::Navigate { dest, preserve_scroll } => {
            let (dest, preserve_scroll) = (*dest, *preserve_scroll);
            let mk = |d| Action::Navigate { dest: d, preserve_scroll };
            dest_dropdown(
                app,
                ui,
                DestinationPicker { doc, options: &nav_targets(doc, page), current: Some(dest), label: tr("Destination"), make: mk, slot },
            );
            row(ui, 28.0, |ui| {
                if widgets::checkbox(ui, preserve_scroll, tr("Preserve scroll position")) {
                    set_action(app, slot, Action::Navigate { dest, preserve_scroll: !preserve_scroll });
                }
            });
        }
        Action::SwapOverlay { dest } => dest_dropdown(
            app,
            ui,
            DestinationPicker { doc, options: &frames, current: Some(*dest), label: tr("Overlay"), make: |d| Action::SwapOverlay { dest: d }, slot },
        ),
        Action::ChangeTo { dest } => {
            let vs = variants_for(doc, node);
            dest_dropdown(
                app,
                ui,
                DestinationPicker { doc, options: &vs, current: Some(*dest), label: tr("Variant"), make: |d| Action::ChangeTo { dest: d }, slot },
            );
        }
        Action::ScrollTo { dest, offset } => {
            let (dest, offset) = (*dest, *offset);
            let layers: Vec<NodeId> = doc.top_level_frame(node).map(|f| doc.subtree(f).into_iter().skip(1).take(400).collect()).unwrap_or_default();
            dest_dropdown(
                app,
                ui,
                DestinationPicker {
                    doc,
                    options: &layers,
                    current: Some(dest),
                    label: tr("Scroll to layer"),
                    make: move |d| Action::ScrollTo { dest: d, offset },
                    slot,
                },
            );
            // Where the layer ends up from the top-left of what scrolls (room for a fixed header).
            widgets::sublabels(ui, tr("Offset"), None);
            row(ui, 32.0, |ui| {
                let w = ((ui.available_width() - 6.0) / 2.0).max(36.0);
                for (i, (name, key)) in [("X", "proto_scroll_x"), ("Y", "proto_scroll_y")].into_iter().enumerate() {
                    let Some(FieldEdit::Set(v) | FieldEdit::Scrub(v, true)) =
                        widgets::number_field(ui, slot.id(key), Lead::Text(name), offset.get(i).copied(), "", w, 1.0)
                    else {
                        continue;
                    };
                    if v.is_finite() {
                        let mut o = offset;
                        if let Some(slot_v) = o.get_mut(i) {
                            *slot_v = v.clamp(-100_000.0, 100_000.0).round();
                        }
                        set_action(app, slot, Action::ScrollTo { dest, offset: o });
                    }
                }
            });
        }
        Action::OpenUrl { url, new_tab } => {
            widgets::sublabels(ui, tr("Link"), None);
            row(ui, 32.0, |ui| {
                if let Some(u) = widgets::text_field(ui, slot.id("proto_url"), url, ui.available_width(), "https://")
                    && &u != url
                {
                    set_action(app, slot, Action::OpenUrl { url: u.trim().to_string(), new_tab: *new_tab });
                }
            });
            // Unticked, a web viewer's own tab goes to the link and leaves the prototype.
            row(ui, 28.0, |ui| {
                if widgets::checkbox(ui, *new_tab, tr("Open in new tab")) {
                    set_action(app, slot, Action::OpenUrl { url: url.clone(), new_tab: !*new_tab });
                }
            });
        }
        Action::OpenOverlay { dest, position, close_on_outside, background, offset, anchor } => {
            let (dest, position, close_on_outside, background, offset, anchor) = (*dest, *position, *close_on_outside, *background, *offset, *anchor);
            let mk = move |d: NodeId| Action::OpenOverlay { dest: d, position, close_on_outside, background, offset, anchor };
            dest_dropdown(app, ui, DestinationPicker { doc, options: &frames, current: Some(dest), label: tr("Overlay"), make: mk, slot });
            widgets::sublabels(ui, tr("Overlay position"), None);
            row(ui, 32.0, |ui| {
                let resp = widgets::dropdown(ui, tr(position.label()), ui.available_width(), None);
                menu_popup(&resp).show(|ui| {
                    for p in OverlayPosition::ALL {
                        if menu_item(ui, tr(p.label()), "") {
                            set_action(app, slot, Action::OpenOverlay { dest, position: p, close_on_outside, background, offset, anchor });
                            ui.close();
                        }
                    }
                });
            });
            if position != OverlayPosition::Manual {
                widgets::sublabels(ui, tr("Relative to"), None);
                row(ui, 32.0, |ui| {
                    let on_trigger = !anchor.is_screen();
                    let opts = [tr("Whole screen"), tr("Trigger layer")];
                    if let Some(i) = widgets::segmented_text(ui, &opts, usize::from(on_trigger)) {
                        let anchor = if i == 0 { OverlayAnchor::Screen } else { OverlayAnchor::TriggerOutside };
                        set_action(app, slot, Action::OpenOverlay { dest, position, close_on_outside, background, offset, anchor });
                    }
                });
                if !anchor.is_screen() {
                    row(ui, 32.0, |ui| {
                        let opts = [tr("Inside"), tr("Outside")];
                        let at = usize::from(anchor == OverlayAnchor::TriggerOutside);
                        if let Some(i) = widgets::segmented_text(ui, &opts, at) {
                            let anchor = if i == 0 { OverlayAnchor::TriggerInside } else { OverlayAnchor::TriggerOutside };
                            set_action(app, slot, Action::OpenOverlay { dest, position, close_on_outside, background, offset, anchor });
                        }
                    });
                }
            }
            if position == OverlayPosition::Manual {
                // From the top-left of the layer that opens it; empty: right below that layer.
                row(ui, 32.0, |ui| {
                    let w = ((ui.available_width() - 6.0) / 2.0).max(36.0);
                    for (i, (name, key)) in [("X", "proto_ov_x"), ("Y", "proto_ov_y")].into_iter().enumerate() {
                        let shown = offset.and_then(|o| o.get(i).copied());
                        // "Auto" is no offset (right below the layer), not 0: the word isn't taken
                        // as a value here.
                        let Some(e) = widgets::number_field_bindable(
                            ui,
                            slot.id(key),
                            Lead::Text(name),
                            shown,
                            "",
                            w,
                            1.0,
                            None,
                            widgets::Empty::Text(tr("Auto")),
                        )
                        .0
                        else {
                            continue;
                        };
                        let Some(FieldEdit::Set(v) | FieldEdit::Scrub(v, true)) = e.settled() else { continue };
                        if v.is_finite() {
                            let mut o = offset.unwrap_or([0.0, 0.0]);
                            if let Some(slot_v) = o.get_mut(i) {
                                *slot_v = v.clamp(-100_000.0, 100_000.0).round();
                            }
                            set_action(app, slot, Action::OpenOverlay { dest, position, close_on_outside, background, offset: Some(o), anchor });
                        }
                    }
                });
            }
            row(ui, 28.0, |ui| {
                if widgets::checkbox(ui, close_on_outside, tr("Close when clicking outside")) {
                    set_action(app, slot, Action::OpenOverlay { dest, position, close_on_outside: !close_on_outside, background, offset, anchor });
                }
            });
            row(ui, 28.0, |ui| {
                if widgets::checkbox(ui, background.is_some(), tr("Add background behind overlay")) {
                    let bg = if background.is_some() { None } else { Some(figcraft_color::Color::new(0.0, 0.0, 0.0, 0.25)) };
                    set_action(app, slot, Action::OpenOverlay { dest, position, close_on_outside, background: bg, offset, anchor });
                }
            });
            if let Some(bg) = background {
                row(ui, 32.0, |ui| {
                    let sw = widgets::swatch(ui, &Paint::solid(bg), 16.0);
                    let document = app.session.ds().map_or(0, |d| d.uid);
                    if let Some(owner) = crate::colorpicker::OverlayOwner::for_slot(app, slot) {
                        let target = crate::colorpicker::PickerTarget::OverlayBackground { slot: slot.clone(), document, owner };
                        app.picker_control(target, &sw);
                    }
                    if let Some(h) = widgets::text_field(ui, slot.id("proto_ovbg"), &bg.to_hex(), 96.0, "")
                        && let Some(c) = figcraft_color::Color::from_hex_or_name(&h)
                    {
                        set_action(app, slot, Action::OpenOverlay { dest, position, close_on_outside, background: Some(c), offset, anchor });
                    }
                    let alpha = (bg.a * 100.0).round();
                    // The file's own field: a drag held across a tab switch doesn't reach another
                    // file's field for the same layer and action.
                    let field = slot.id("proto_ovbg_a").with(document);
                    let edit = widgets::number_field(ui, field, Lead::None, Some(f64::from(alpha)), "%", 64.0, 1.0);
                    let (v, scrub) = match edit {
                        Some(FieldEdit::Set(v)) => (v, None),
                        Some(FieldEdit::Scrub(v, done)) => (v, Some(done)),
                        None => {
                            // The pointer may rest without an edit while the drag goes on.
                            if let Some(held) = held_scrub(ui.ctx(), document, slot) {
                                note_scrub(ui.ctx(), document, slot, held.last);
                            }
                            return;
                        }
                    };
                    if let Some(done) = scrub {
                        if let Some(held) = held_scrub(ui.ctx(), document, slot) {
                            let owner = crate::colorpicker::OverlayOwner::for_slot(app, slot);
                            match held.last {
                                Some((was, after)) if Some(&was) == owner.as_ref() => {
                                    // Edits made elsewhere since its last write (a rename of
                                    // another layer) are a step of their own, and the drag goes on.
                                    split_changed_scrub(&mut app.session, after, None);
                                }
                                // Another action took the slot during the drag (a reorder or a
                                // replacement made elsewhere): the drag ends there, as its own undo
                                // step before that edit, and the rest of it leaves the newcomer alone.
                                last => {
                                    if let Some((_, after)) = last {
                                        split_scrub(&mut app.session, after, None);
                                    }
                                    if done {
                                        ui.ctx().data_mut(|d| d.remove::<OvbgScrub>(ovbg_scrub_id()));
                                    } else {
                                        note_scrub(ui.ctx(), document, slot, None);
                                    }
                                    return;
                                }
                            }
                        }
                        // A scrub shows on the overlay's backdrop as it moves and undoes as one step.
                        let _ = app.session.begin_interaction(OVBG_SCRUB);
                    }
                    if v.is_finite() {
                        let a = v.clamp(0.0, 100.0) as f32 / 100.0;
                        set_action(
                            app,
                            slot,
                            Action::OpenOverlay { dest, position, close_on_outside, background: Some(bg.with_alpha(a)), offset, anchor },
                        );
                    }
                    match scrub {
                        Some(false) => note_scrub(ui.ctx(), document, slot, scrub_write(app, slot)),
                        Some(true) => {
                            ui.ctx().data_mut(|d| d.remove::<OvbgScrub>(ovbg_scrub_id()));
                            let _ = app.session.commit_interaction();
                        }
                        None => {}
                    }
                });
            }
        }
        Action::SetVariableMode { collection, mode } => {
            let colls = &doc.variables.collections;
            let current = doc.variables.collection_by_id(collection);
            widgets::sublabels(ui, tr("Collection"), None);
            row(ui, 32.0, |ui| {
                let resp = widgets::dropdown(ui, current.map_or(tr("Choose collection"), |c| c.name.as_str()), ui.available_width(), None);
                menu_popup(&resp).show(|ui| {
                    for c in colls {
                        if menu_item(ui, &c.name, "")
                            && let Some(m) = c.modes.first()
                        {
                            set_action(app, slot, Action::SetVariableMode { collection: c.id.clone(), mode: m.id.clone() });
                            ui.close();
                        }
                    }
                });
            });
            widgets::sublabels(ui, tr("Mode"), None);
            row(ui, 32.0, |ui| {
                let modes = current.map(|c| c.modes.as_slice()).unwrap_or_default();
                let name = modes.iter().find(|m| &m.id == mode).map_or(tr("Choose mode"), |m| m.name.as_str());
                let resp = widgets::dropdown(ui, name, ui.available_width(), None);
                menu_popup(&resp).show(|ui| {
                    for m in modes {
                        if menu_item(ui, &m.name, "") {
                            set_action(app, slot, Action::SetVariableMode { collection: collection.clone(), mode: m.id.clone() });
                            ui.close();
                        }
                    }
                });
            });
        }
        Action::Video { dest, op, secs } => crate::proto_media::video_fields(app, ui, doc, slot, (*dest, *op, *secs)),
        // Edited by `proto_editor`; Back and Close overlay have no settings.
        Action::SetVariable { .. } | Action::Conditional { .. } | Action::Back | Action::CloseOverlay => {}
    }
}

/// Draw an interaction's animation controls: transition, direction, easing, duration and
/// custom easing fields, plus an animated curve preview.
fn animation_rows(app: &mut FigApp, ui: &mut Ui, node: NodeId, k: usize, it: &Interaction) {
    let t = Tokens::get(ui.ctx());
    widgets::sublabels(ui, tr("Animation"), None);
    row(ui, 32.0, |ui| {
        let resp = widgets::dropdown(ui, tr(it.transition.label()), ui.available_width(), None);
        menu_popup(&resp).show(|ui| {
            for (i, l) in TRANSITIONS.iter().enumerate() {
                if i == 3 {
                    ui.separator();
                }
                if menu_item(ui, tr(l), "") {
                    patch(app, node, k, json!({"transition": transition_of(l, it.transition)}));
                    ui.close();
                }
            }
        });
    });
    if let Some(d) = it.transition.direction() {
        row(ui, 32.0, |ui| {
            let dirs = [Direction::Left, Direction::Right, Direction::Top, Direction::Bottom];
            let items =
                [(Icon::ChevronLeft, tr("Left")), (Icon::ChevronRight, tr("Right")), (Icon::ChevronUp, tr("Up")), (Icon::Chevron, tr("Down"))];
            let active = dirs.iter().position(|x| *x == d);
            if let Some(i) = widgets::segmented(ui, &items, active, 32.0)
                && let Some(nd) = dirs.get(i)
            {
                patch(app, node, k, json!({"transition": it.transition.with_direction(*nd)}));
            }
        });
    }
    if !matches!(it.transition, Transition::Instant) {
        row(ui, 32.0, |ui| {
            let ease_w = ui.available_width() - 80.0;
            timing(app, ui, (node, k, it), "easing", ease_w, |app, ui| {
                if let Some(e) = easing_dropdown(ui, it.easing, ease_w, true) {
                    patch(app, node, k, json!({"easing": e}));
                }
            });
            if it.easing.is_spring() {
                // A spring plays until it settles: its duration follows from its settings.
                let ms = format!("{:.0} ms", it.easing.seconds(it.duration_ms) * 1000.0);
                ui.label(egui::RichText::new(ms).font(regular(11.0)).color(t.text_secondary))
                    .tip(tr("A spring plays until it settles: its mass, stiffness and damping set how long"));
            } else {
                timing(app, ui, (node, k, it), "duration", 72.0, |app, ui| {
                    let id = Id::unique(("proto_dur", node, k));
                    match widgets::number_field(ui, id, Lead::None, Some(f64::from(it.duration_ms)), "ms", 72.0, 10.0) {
                        Some(FieldEdit::Set(v)) if v.is_finite() => patch(app, node, k, json!({"durationMs": v.clamp(1.0, 10_000.0).round()})),
                        Some(FieldEdit::Scrub(v, done)) => {
                            let _ = app.session.begin_interaction("Edit");
                            let _ = app.session.execute(
                                "proto.interaction.set",
                                &json!({"ids": targets_for(app, node), "index": k, "durationMs": v.clamp(1.0, 10_000.0).round()}),
                            );
                            if done {
                                let _ = app.session.commit_interaction();
                            }
                        }
                        _ => {}
                    }
                });
            }
        });
        // A bound easing is edited in its variable.
        if !it.bound.contains_key("easing") {
            custom_easing_fields(app, ui, node, k, it.easing);
        }
        // Curve preview, with a dot running along it: it plays when the preview shows, when the
        // easing or duration changes and while the pointer is over it; otherwise the dot rests at
        // the end (an idle window draws no frames).
        let w = ui.available_width();
        let (r, resp) = ui.allocate_exact_size(vec2(w, 72.0), Sense::hover());
        let box_r = Rect::from_min_max(pos2(r.min.x + PAD, r.min.y + 4.0), pos2(r.max.x - PAD, r.max.y - 4.0));
        ui.painter().rect_filled(box_r, CornerRadius::same(5), t.field);
        let period = it.easing.seconds(it.duration_ms).max(0.05) + CURVE_HOLD;
        let elapsed = curve_play(ui, Id::unique(("proto_curve", node, k)), Id::unique((format!("{:?}", it.easing), it.duration_ms)), resp.hovered());
        let phase = if resp.hovered() || elapsed < period * CURVE_PLAYS {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
            ((elapsed % period) / (period - CURVE_HOLD)).min(1.0)
        } else {
            1.0
        };
        curve(ui.painter(), box_r.shrink2(vec2(10.0, 12.0)), it.easing, crate::theme::accent_over(&t, t.field), Some(phase));
    }
}

/// Timing `field` (duration, delay or easing) of interaction `k` on `node`, which a variable can
/// set: its control, or the bound variable's chip, `width` wide.
fn timing(
    app: &mut FigApp,
    ui: &mut Ui,
    (node, k, it): (NodeId, usize, &Interaction),
    field: &str,
    width: f32,
    control: impl FnOnce(&mut FigApp, &mut Ui),
) {
    let ids = targets_for(app, node);
    crate::variable_ui::interaction_bindable(app, ui, (&ids, k), field, it.bound.get(field).map(String::as_str), width, control);
}

/// The easing menu: a dropdown `width` wide showing `cur`, listing each preset (and with `custom`,
/// the custom curves, for a place that shows their settings) drawn beside its name. The easing
/// picked, if any (a custom kind picked again keeps its values).
pub(crate) fn easing_dropdown(ui: &mut Ui, cur: Easing, width: f32, custom: bool) -> Option<Easing> {
    let t = Tokens::get(ui.ctx());
    let resp = widgets::dropdown(ui, tr(cur.label()), width, None);
    let mut out = None;
    menu_popup(&resp).width(220.0).show(|ui| {
        let customs = [Easing::CUSTOM_BEZIER, Easing::CUSTOM_SPRING];
        for (i, e) in Easing::ALL.iter().chain(customs.iter().filter(|_| custom)).enumerate() {
            if i == 7 || i == Easing::ALL.len() {
                ui.separator();
            }
            let w = ui.available_width().max(200.0);
            let (r, rr) = ui.allocate_exact_size(vec2(w, 26.0), Sense::click());
            if rr.hovered() {
                ui.painter().rect_filled(r, CornerRadius::same(5), t.menu_hover);
            }
            let col = if rr.hovered() { Color32::WHITE } else { t.text };
            curve(ui.painter(), Rect::from_min_size(pos2(r.min.x + 6.0, r.min.y + 4.0), vec2(28.0, 18.0)), *e, col, None);
            ui.painter().text(pos2(r.min.x + 42.0, r.center().y), Align2::LEFT_CENTER, tr(e.label()), regular(11.5), col);
            if rr.clicked() {
                let same_kind = std::mem::discriminant(e) == std::mem::discriminant(&cur);
                out = Some(if same_kind { cur } else { *e });
                ui.close();
            }
        }
    });
    out
}

/// Fields for a custom bezier (x1, y1, x2, y2) or spring (mass, stiffness, damping).
fn custom_easing_fields(app: &mut FigApp, ui: &mut Ui, node: NodeId, k: usize, e: Easing) {
    let (names, vals, steps): ([&str; 4], [f64; 4], [f64; 4]) = match e {
        Easing::CustomBezier { x1, y1, x2, y2 } => (["X1", "Y1", "X2", "Y2"], [x1, y1, x2, y2], [0.01; 4]),
        Easing::CustomSpring { mass, stiffness, damping } => {
            (["Mass", "Stiffness", "Damping", ""], [mass, stiffness, damping, 0.0], [0.1, 1.0, 0.5, 0.0])
        }
        _ => return,
    };
    let count = if matches!(e, Easing::CustomBezier { .. }) { 4 } else { 3 };
    let make = |vals: [f64; 4]| match e {
        Easing::CustomBezier { .. } => Easing::CustomBezier {
            x1: vals[0].clamp(0.0, 1.0),
            y1: vals[1].clamp(-5.0, 5.0),
            x2: vals[2].clamp(0.0, 1.0),
            y2: vals[3].clamp(-5.0, 5.0),
        },
        _ => Easing::CustomSpring { mass: vals[0].clamp(0.01, 100.0), stiffness: vals[1].clamp(1.0, 10_000.0), damping: vals[2].clamp(0.0, 1000.0) },
    };
    row(ui, 32.0, |ui| {
        let w = ((ui.available_width() - 6.0 * (count as f32 - 1.0)) / count as f32).max(36.0);
        for i in 0..count {
            let (Some(name), Some(v), Some(step)) = (names.get(i), vals.get(i), steps.get(i)) else { continue };
            let lead = if count == 4 { Lead::Text(name) } else { Lead::None };
            let edit =
                widgets::number_field(ui, Id::unique(("proto_ease", node, k, i)), lead, Some((v * 100.0).round() / 100.0), "", w, *step).map(|e| {
                    match e {
                        FieldEdit::Set(x) => (x, true, false),
                        FieldEdit::Scrub(x, done) => (x, done, true),
                    }
                });
            if let Some((x, done, scrub)) = edit
                && x.is_finite()
            {
                let mut nv = vals;
                if let Some(slot) = nv.get_mut(i) {
                    *slot = x;
                }
                let eased = make(nv);
                if scrub {
                    let _ = app.session.begin_interaction("Edit");
                    let _ = app.session.execute("proto.interaction.set", &json!({"ids": targets_for(app, node), "index": k, "easing": eased}));
                    if done {
                        let _ = app.session.commit_interaction();
                    }
                } else {
                    patch(app, node, k, json!({"easing": eased}));
                }
            }
        }
    });
    if count == 3 {
        widgets::sublabels(ui, tr("Mass · Stiffness · Damping"), None);
    }
}

/// Draw an easing curve in `r` (x = time, y = progress, up). `dot` marks a point in time.
/// The curve preview's dot rests at the end this long each time round (seconds).
const CURVE_HOLD: f64 = 0.6;
/// How many times the curve preview plays when it shows or changes.
const CURVE_PLAYS: f64 = 2.0;

/// Seconds since the curve preview `id` started playing: it starts over when it shows (it wasn't
/// drawn the pass before), when what it shows (`key`) changes and when the pointer comes over it.
fn curve_play(ui: &Ui, id: Id, key: Id, hovered: bool) -> f64 {
    let now = ui.input(|i| i.time);
    let pass = ui.ctx().cumulative_pass_nr();
    let since = match ui.data(|d| d.get_temp::<(Id, f64, bool, u64)>(id)) {
        Some((k, since, was_hovered, drawn)) if k == key && (was_hovered || !hovered) && drawn + 1 >= pass => since,
        _ => now,
    };
    ui.data_mut(|d| d.insert_temp(id, (key, since, hovered, pass)));
    now - since
}

pub fn curve(p: &egui::Painter, r: Rect, e: Easing, col: Color32, dot: Option<f64>) {
    let n = 48;
    let at = |x: f64| {
        let y = e.eval(x);
        pos2(r.min.x + r.width() * x as f32, r.max.y - r.height() * y as f32)
    };
    let pts: Vec<Pos2> = (0..=n).map(|i| at(f64::from(i) / f64::from(n))).collect();
    p.with_clip_rect(r.expand(r.height() * 0.6)).add(Shape::line(pts, Stroke::new(1.5, col)));
    if let Some(x) = dot {
        p.circle_filled(at(x.clamp(0.0, 1.0)), 3.0, col);
    }
}

fn scroll_section(app: &mut FigApp, ui: &mut Ui, doc: &Document, sel: &[NodeId], node: &Node) {
    let t = Tokens::get(ui.ctx());
    let in_frame = node.parent.and_then(|p| doc.node(p)).is_some_and(|p| p.kind.is_frame_like());
    let is_frame = node.kind.is_frame_like();
    if !in_frame && !is_frame {
        return;
    }
    widgets::section_header(ui, tr("Scroll behavior"), &[], false);
    if in_frame {
        row(ui, 32.0, |ui| {
            widgets::label(ui, tr("Position"), t.text_secondary);
            let cur = match node.scroll_position {
                ScrollPosition::Scrolls => tr("Scroll with parent"),
                ScrollPosition::Fixed => tr("Fixed"),
                ScrollPosition::Sticky => tr("Sticky"),
            };
            let resp = widgets::dropdown(ui, cur, ui.available_width(), None);
            menu_popup(&resp).show(|ui| {
                for (l, v) in [(tr("Scroll with parent"), "scrolls"), (tr("Fixed"), "fixed"), (tr("Sticky"), "sticky")] {
                    if menu_item(ui, l, "") {
                        app.set_props(sel, json!({"scrollPosition": v}));
                        ui.close();
                    }
                }
            });
        });
    }
    if is_frame {
        row(ui, 32.0, |ui| {
            widgets::label(ui, tr("Overflow"), t.text_secondary);
            let cur = match node.overflow {
                Overflow::None => tr("No scrolling"),
                Overflow::Horizontal => tr("Horizontal"),
                Overflow::Vertical => tr("Vertical"),
                Overflow::Both => tr("Both directions"),
            };
            let resp = widgets::dropdown(ui, cur, ui.available_width(), None);
            menu_popup(&resp).show(|ui| {
                for (l, v) in
                    [(tr("No scrolling"), "none"), (tr("Horizontal"), "horizontal"), (tr("Vertical"), "vertical"), (tr("Both directions"), "both")]
                {
                    if menu_item(ui, l, "") {
                        app.set_props(sel, json!({"overflow": v}));
                        ui.close();
                    }
                }
            });
        });
    }
}

#[cfg(test)]
mod icon_size_tests {
    use super::*;
    use crate::header_icon_size_tests::{painted_rects, paints_icon_at_button_size};

    /// The panel's 24 pt icon buttons (flow play, preview, remove) paint their glyphs at 16 pt (#2238).
    #[test]
    fn prototype_icon_buttons_paint_16pt() {
        for icon in [Icon::Play, Icon::Preview, Icon::Minus] {
            let painted = painted_rects(None, |ui| {
                let rect = Rect::from_min_size(pos2(20.0, 20.0), vec2(24.0, 24.0));
                icon_button(ui, Id::unique("proto_icon_size"), rect, icon, "x");
            });
            assert!(paints_icon_at_button_size(&painted, icon), "{icon:?} is not 16 pt");
        }
    }
}
