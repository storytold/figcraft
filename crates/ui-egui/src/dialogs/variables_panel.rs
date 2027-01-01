//! The Variables editor: collections on the left (this file's, then each enabled library's,
//! read-only under the library's name); the selected collection's variables on the right as a
//! table with one value column per mode. Double-click a name to rename it, right-click for more; a
//! value's variable button turns it into an alias of another variable (a library one too), and a
//! colour's calculation button into a colour calculation (Alpha or Mix), edited in its own window.
//! A collection (this file's or a library's) can be extended: a collection of this file with its
//! modes and variables, whose overridden values are marked (with a reset). Import and export read
//! and write the variables JSON (or CSS); a mode header's menu imports a file into that one mode.
//! Everything goes through `variable.*` / `library.*` commands, so it's undoable and the same over
//! MCP.

use crate::controls::EditorUi as _;
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Weak};

use egui::{Align2, Context, CornerRadius, Id, Rect, Sense, Stroke, StrokeKind, Ui, UiBuilder, pos2, vec2};
use figcraft_doc::{
    Collection, ColorOperand, Document, NumberCalcOp, NumberOperand, PublishedLibrary, Variable, VariableType, VariableValue, Variables, scopes_for,
};
use figcraft_engine::cmd::variables::{alias_target, natural_cmp, tidy_name};
use figcraft_engine::library;
use serde_json::{Value, json};

use crate::FigApp;
use crate::a11y::Tip;
use crate::colorpicker::PickerTarget;
use crate::i18n::{tr, tr_noop, trf, trn};
use crate::icons::{self, Icon};
use crate::right::menu_item;
use crate::theme::{Tokens, regular, semibold};
use crate::widgets::{self, FieldEdit, Lead};

const SIDEBAR_W: f32 = 200.0;
const NAME_W: f32 = 240.0;
const MODE_W: f32 = 200.0;
const ROW_H: f32 = 36.0;
const TYPES: [VariableType; 5] = [VariableType::Color, VariableType::Number, VariableType::String, VariableType::Boolean, VariableType::Easing];

/// What's being renamed inline.
#[derive(Clone, Debug, PartialEq, Hash)]
enum Rename {
    Collection(String),
    /// (collection, mode)
    Mode(String, String),
    Variable(String),
    /// (collection, group path)
    Group(String, String),
}

/// How the table orders its rows within each group, a view of them (the stored order the pickers
/// and exports follow stays): by name, or by their values in a mode (its id), A to Z or Z to A.
#[derive(Clone, Debug, PartialEq)]
struct Sort {
    mode: Option<String>,
    descending: bool,
}

impl Sort {
    /// A click on the header of `mode` (None: Name): the other way round when it is the order
    /// already, else A to Z.
    fn clicked(sort: Option<&Sort>, mode: Option<&str>) -> Sort {
        Sort { mode: mode.map(str::to_string), descending: sort.is_some_and(|s| s.mode.as_deref() == mode && !s.descending) }
    }
}

/// The open editor's state (`UiState::variables`; None = closed).
#[derive(Clone, Default)]
pub struct Editor {
    /// The library whose collection is shown (id or name); None for this file's.
    library: Option<String>,
    /// The selected collection's id.
    collection: Option<String>,
    query: String,
    rename: Option<Rename>,
    /// The rename just started: its field takes the focus in the frame it's first drawn.
    rename_start: bool,
    /// The variable whose details (name, description, scopes) are open.
    details: Option<String>,
    /// The group the table shows ("space" or "color/brand"); None = every variable.
    group: Option<String>,
    /// The selected variables' ids (this file's), kept to the rows the table shows.
    pub(crate) selected: Vec<String>,
    /// The row a Shift+click extends from.
    pub(crate) anchor: Option<String>,
    /// The variable ids the table shows now, in row order (the range a Shift+click covers).
    pub(crate) order: Vec<String>,
    /// The table's order; None = the stored order (Move up and Move down work then).
    sort: Option<Sort>,
    /// The order before the last click on a mode's header: a double-click there renames the mode
    /// and leaves the order as it was.
    sort_before: Option<Sort>,
    /// The values a sort by a mode orders rows by, read once per document change.
    sort_keys: Option<SortKeys>,
    /// The variables a drag in the table carries (ids); empty = no drag. A drop puts them side by
    /// side in their stored order.
    drag: Vec<String>,
    /// The document (`DocState::uid`) the drag, from the table or of a group or a collection,
    /// started in: ids and names are per document.
    drag_doc: u64,
    /// The group a drag (with the primary button) in the sidebar carries: its collection (id) and
    /// its path ("color/brand"), which names a group only in that collection.
    group_drag: Option<(String, String)>,
    /// The collection (id) a drag (with the primary button) in the sidebar's list of this file's
    /// collections carries.
    collection_drag: Option<String>,
    /// The variables the compact "Edit variables" editor is open on (empty = closed).
    bulk_edit: Vec<String>,
    /// That editor's tab: 0 Details, 1 Scope.
    bulk_tab: usize,
    /// The colour calculation whose editor is open.
    pub(crate) calc: Option<CalcEdit>,
    /// The selected row is scrolled to when next drawn (a document's link opened it).
    reveal: bool,
    /// The row ([`collection_id`], [`group_id`], [`variable_id`]) that takes the keyboard when it is
    /// next drawn, as the rename field does (see [`start_rename`]).
    focus: Option<Id>,
    /// The row whose menu, opened from the keyboard, started the rename: it takes the keyboard back
    /// when the rename ends.
    rename_from: Option<Id>,
}

impl Editor {
    /// The menu the keyboard opened on the row `id` closed: the row takes the keyboard back, after
    /// the rename if the menu started one.
    fn give_back(&mut self, id: Id) {
        if self.rename.is_some() {
            self.rename_from = Some(id);
        } else {
            self.focus = Some(id);
        }
    }
}

/// A colour calculation being edited: a variable's value in one mode, and where its editor opens.
/// Ids are per document: the editor belongs to the one it opened in (`DocState::uid`).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CalcEdit {
    doc: u64,
    variable: String,
    mode: String,
    at: egui::Pos2,
    /// A field of the editor is being scrubbed: its gesture is an interaction open in `doc`.
    scrubbing: bool,
}

/// The undo label of the calculation editor's scrubs (what [`finish_calc`] commits).
const CALC_SCRUB: &str = "Edit calculation";

impl CalcEdit {
    /// The editor of `variable`'s value in `mode` in the active document, opening at `at`.
    fn open(app: &FigApp, variable: &str, mode: &str, at: egui::Pos2) -> Option<CalcEdit> {
        let doc = app.session.ds().ok()?.uid;
        Some(CalcEdit { doc, variable: variable.to_string(), mode: mode.to_string(), at, scrubbing: false })
    }
}

/// Open the calculation editor on `variable`'s value in `mode` (the one open before is closed).
fn open_calc(app: &mut FigApp, st: &mut Editor, variable: &str, mode: &str, at: egui::Pos2) {
    finish_calc(app, st);
    st.calc = CalcEdit::open(app, variable, mode, at);
}

/// Close the calculation editor. A scrub it left unfinished (the editor closed mid-gesture, say as
/// another document took the window) is committed in the document it began in, as one undo step,
/// so later edits there aren't folded into it.
fn finish_calc(app: &mut FigApp, st: &mut Editor) {
    let Some(edit) = st.calc.take().filter(|e| e.scrubbing) else { return };
    let Some(index) = app.session.docs.iter().position(|d| d.uid == edit.doc) else { return };
    if app.session.docs[index].interaction.as_ref().is_none_or(|i| i.label != CALC_SCRUB) {
        return;
    }
    let active = app.session.active;
    app.session.active = index;
    let _ = app.session.commit_interaction();
    app.session.active = active;
}

/// A click on row `id`: plain selects only it, Shift extends from the anchor to it through the
/// rows shown (added to the selection with Cmd/Ctrl), Cmd/Ctrl (or Shift without an anchor) toggles it.
pub(crate) fn select_clicked(st: &mut Editor, id: &str, m: egui::Modifiers) {
    let pos = |x: &str| st.order.iter().position(|o| o == x);
    let anchor = st.anchor.as_deref().filter(|a| st.selected.iter().any(|s| s == a)).and_then(pos);
    if m.shift
        && let (Some(ai), Some(bi)) = (anchor, pos(id))
    {
        let (lo, hi) = (ai.min(bi), ai.max(bi));
        let mut s: Vec<String> = if m.command { st.selected.clone() } else { vec![] };
        for x in st.order.get(lo..=hi).unwrap_or_default() {
            if !s.contains(x) {
                s.push(x.clone());
            }
        }
        st.selected = s;
    } else if m.shift || m.command {
        match st.selected.iter().position(|x| x == id) {
            Some(i) => {
                st.selected.remove(i);
            }
            None => st.selected.push(id.to_string()),
        }
        st.anchor = Some(id.to_string());
    } else {
        st.selected = vec![id.to_string()];
        st.anchor = Some(id.to_string());
    }
}

/// The variables a row's menu acts on: the whole selection when the row is part of a selection of
/// several (in table order, leaving out inherited ones, which are changed in their own collection),
/// else None.
fn bulk_ids<'a>(view: &View<'a>, st: &Editor, v: &Variable) -> Option<Vec<&'a Variable>> {
    if !view.editable() || st.selected.len() < 2 || !st.selected.contains(&v.id) {
        return None;
    }
    let list: Vec<&Variable> =
        st.order.iter().filter(|id| st.selected.contains(id)).filter_map(|id| view.vars.get_by_id(id)).filter(|x| x.extends.is_none()).collect();
    (list.len() > 1).then_some(list)
}

/// Run one `variable.*` command per variable as a single undo step.
fn bulk_run(app: &mut FigApp, label: &str, vars: &[&Variable], step: impl Fn(&Variable) -> Option<(&'static str, Value)>) {
    let steps: Vec<Value> = vars.iter().filter_map(|v| step(v)).map(|(command, params)| json!({"command": command, "params": params})).collect();
    if !steps.is_empty() {
        app.run("command.batch", json!({"label": label, "commands": steps}));
    }
}

/// The Move to new group menu item, for the variables `vars` (in table order): the table then shows
/// the group they are in, with them selected. One undo step (see [`new_group`]).
fn new_group_item(app: &mut FigApp, ui: &mut Ui, view: &View, coll: &Collection, vars: &[&Variable], st: &mut Editor) {
    let Some((group, steps)) = new_group(view.vars, coll, vars) else { return };
    if menu_item(ui, tr("Move to new group"), "") {
        if app.run("command.batch", json!({"label": "Move variables", "commands": steps})).is_some() {
            st.group = Some(group);
            // The new names may not match the search, which would hide the rows and deselect them.
            st.query.clear();
            st.selected = vars.iter().map(|v| v.id.clone()).collect();
            st.anchor = st.selected.first().cloned();
        }
        ui.close();
    }
}

/// The selected rows in table order, including inherited variables.
fn copy_selection(st: &Editor) -> Vec<String> {
    let selected: std::collections::HashSet<_> = st.selected.iter().collect();
    st.order.iter().filter(|id| selected.contains(id)).cloned().collect()
}

fn copy_item(app: &mut FigApp, ui: &mut Ui, ids: impl FnOnce() -> Vec<String>) {
    if menu_item(ui, tr("Copy"), &crate::toolbar::pretty_shortcut("Cmd+C")) {
        copy_variables(app, &ids());
        ui.close();
    }
}

/// The context menu of a row that is part of a selection of several: delete, move to a group (a
/// new one or one of the collection's) and scope act on all of them.
fn bulk_menu(app: &mut FigApp, ui: &mut Ui, view: &View, coll: &Collection, vars: &[&Variable], st: &mut Editor) {
    let n = vars.len();
    if menu_item(ui, tr("Edit variables"), "") {
        st.bulk_edit = vars.iter().map(|v| v.id.clone()).collect();
        st.bulk_tab = 0;
        ui.close();
    }
    copy_item(app, ui, || copy_selection(st));
    if menu_item(ui, &trn("Delete {n} variables", n, &[]), "") {
        bulk_run(app, "Delete variables", vars, |v| Some(("variable.delete", json!({"variable": v.id}))));
        ui.close();
    }
    // Many groups make the menu taller than the window: the rows after Delete scroll.
    let max_h = ui.ctx().content_rect().height() * 0.6;
    let coll_groups = groups(view.in_collection(&coll.id).map(|x| x.name.as_str()));
    egui::ScrollArea::vertical().id_salt("variables_bulk_menu_scroll").max_height(max_h).show(ui, |ui| {
        new_group_item(app, ui, view, coll, vars, st);
        let moves = std::iter::once(None).chain(coll_groups.iter().map(|g| Some(g.as_str())));
        for g in moves {
            let label = g.map_or_else(|| tr("Move out of any group").to_string(), |g| trf("Move to group {group}", &[("group", &g)]));
            if menu_item(ui, &label, "") {
                bulk_run(app, "Move variables", vars, |v| {
                    let short = v.name.rsplit('/').next().unwrap_or(&v.name);
                    let name = g.map_or_else(|| short.to_string(), |g| format!("{g}/{short}"));
                    (name != v.name).then(|| ("variable.update", json!({"variable": v.id, "name": name})))
                });
                ui.close();
            }
        }
        let mut scopes: Vec<(&'static str, &'static str)> = Vec::new();
        for v in vars {
            for s in scopes_for(v.kind) {
                if !scopes.contains(s) {
                    scopes.push(*s);
                }
            }
        }
        let set = |app: &mut FigApp, label: &str, value: Option<&'static str>, ui: &mut Ui| {
            if menu_item(ui, label, "") {
                bulk_run(app, "Change scope", vars, |v| match value {
                    None => Some(("variable.update", json!({"variable": v.id, "scopes": Value::Null}))),
                    Some("") => Some(("variable.update", json!({"variable": v.id, "scopes": []}))),
                    Some(s) => {
                        scopes_for(v.kind).iter().any(|(id, _)| *id == s).then(|| ("variable.update", json!({"variable": v.id, "scopes": [s]})))
                    }
                });
                ui.close();
            }
        };
        set(app, tr("Scope: all supported properties"), None, ui);
        set(app, tr("Scope: hidden from pickers"), Some(""), ui);
        for (id, label) in scopes {
            set(app, &trf("Scope: only {scope}", &[("scope", &tr(label))]), Some(id), ui);
        }
    });
}

impl Editor {
    /// An editor showing `collection` (id or name; the first one when None or unknown).
    pub fn on(collection: Option<String>) -> Self {
        Editor { collection, ..Default::default() }
    }

    /// An editor showing this file's variable `id` of `collection`, selected and scrolled to.
    pub fn at_variable(collection: String, id: String) -> Self {
        Editor { collection: Some(collection), anchor: Some(id.clone()), selected: vec![id], reveal: true, ..Default::default() }
    }

    /// An editor showing a collection of enabled library `library` (id or name).
    pub fn in_library(library: String, collection: Option<String>) -> Self {
        Editor { library: Some(library), collection, ..Default::default() }
    }
}

/// What the editor lists for one source: this file's variables (editable, never library copies)
/// or an enabled library's published ones (read-only).
struct View<'a> {
    /// The document `vars` belong to (this file's, or the library's).
    doc: &'a Arc<Document>,
    vars: &'a Variables,
    /// The library's (id, name); None for this file.
    library: Option<(&'a str, &'a str)>,
    collections: Vec<&'a Collection>,
    variables: Vec<&'a Variable>,
}

impl<'a> View<'a> {
    fn local(doc: &'a Arc<Document>) -> Self {
        View {
            doc,
            vars: &doc.variables,
            library: None,
            collections: library::local_collections(doc).collect(),
            variables: doc.variables.variables.iter().filter(|v| !library::is_remote_variable(doc, &v.id)).collect(),
        }
    }

    fn of(lib: &'a PublishedLibrary) -> Self {
        View {
            doc: &lib.doc,
            vars: &lib.doc.variables,
            library: Some((&lib.manifest.id, &lib.manifest.name)),
            collections: library::published_collections(lib).collect(),
            variables: library::published_variables(lib).collect(),
        }
    }

    fn id(&self) -> Option<&'a str> {
        self.library.map(|l| l.0)
    }

    fn editable(&self) -> bool {
        self.library.is_none()
    }

    /// Whether the editor's `library` (id or name) names this view.
    fn is(&self, library: Option<&str>) -> bool {
        match (self.library, library) {
            (None, None) => true,
            (Some((id, name)), Some(l)) => l == id || l == name,
            _ => false,
        }
    }

    /// Collection `c` (id or name).
    fn collection(&self, c: &str) -> Option<&'a Collection> {
        self.collections.iter().copied().find(|x| x.id == c).or_else(|| self.collections.iter().copied().find(|x| x.name == c))
    }

    fn in_collection(&self, c: &str) -> impl Iterator<Item = &'a Variable> {
        self.variables.iter().copied().filter(move |v| v.collection == c)
    }
}

/// The smallest the window can be dragged to: wide enough that the table's header row holds the
/// search field and a library collection's "Extend collection" button side by side.
const MIN_SIZE: egui::Vec2 = vec2(600.0, 240.0);

/// The smallest and largest the window can be: at most the screen less a margin, and at least
/// [`MIN_SIZE`] unless the screen is smaller than that (then the screen less the margin).
fn limits(screen: Rect) -> (egui::Vec2, egui::Vec2) {
    let max = (screen.size() - vec2(16.0, 16.0)).max(vec2(1.0, 1.0));
    (MIN_SIZE.min(max), max)
}

/// Escape ends a drag in the editor, and goes no further. Called before any dialog or shortcut
/// takes keys: a dialog under the editor would close on it instead, with the drag still on.
pub fn keys(app: &mut FigApp, ctx: &Context) {
    if let Some(st) = app.ui.variables.as_mut()
        && (!st.drag.is_empty() || st.group_drag.is_some() || st.collection_drag.is_some())
        && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
    {
        st.drag.clear();
        st.group_drag = None;
        st.collection_drag = None;
    }
    clipboard_keys(app, ctx);
}

/// The editor window's id.
fn window_id() -> Id {
    Id::unique("variables_window")
}

/// Whether Cmd/Ctrl+C and Cmd/Ctrl+V go to the editor: one of its rows has the keyboard, or
/// nothing but the canvas has and the pointer is over it. A text field keeps its own copy and paste.
fn has_clipboard_keys(ctx: &Context) -> bool {
    let ours = |l: egui::LayerId| l.id == window_id();
    match ctx.memory(|m| m.focused()).filter(|_| crate::a11y::field_focused(ctx)) {
        Some(f) => egui::text_edit::TextEditState::load(ctx, f).is_none() && ctx.read_response(f).is_some_and(|r| ours(r.layer_id)),
        None => ctx.pointer_hover_pos().and_then(|p| ctx.layer_id_at(p)).is_some_and(ours),
    }
}

/// Copy this file's variables `ids` to the clipboard as text `variable.paste` reads, in this file
/// or another.
fn copy_variables(app: &mut FigApp, ids: &[String]) {
    if let Some(text) = app.run("variable.copy", json!({"variables": ids})).and_then(|r| r["text"].as_str().map(str::to_string)) {
        app.clipboard_set_text(&text);
    }
}

/// Cmd/Ctrl+C copies the selected variables, Cmd/Ctrl+V pastes copied ones (from this file or
/// another) into the focused collection row or the collection shown.
fn clipboard_keys(app: &mut FigApp, ctx: &Context) {
    let Some(st) = app.ui.variables.as_ref() else { return };
    if ctx.current_pass_index() > 0 || st.rename.is_some() || egui::Popup::is_any_open(ctx) || !has_clipboard_keys(ctx) {
        return;
    }
    if crate::a11y::field_focused(ctx)
        && let Some((id, key, modifiers)) = crate::a11y::binding_pressed(ctx, &["edit.undo", "edit.redo"])
    {
        ctx.input_mut(|i| i.consume_key(modifiers, key));
        crate::shortcuts::run_binding(app, id);
        return;
    }
    let chord = |e: &egui::Event, k: egui::Key| matches!(e, egui::Event::Key { key, pressed: true, modifiers, .. } if *key == k && modifiers.command);
    let copy = ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Copy)));
    if copy && !st.selected.is_empty() {
        let ids = copy_selection(st);
        if !ids.is_empty() {
            ctx.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Copy) && !chord(e, egui::Key::C)));
            copy_variables(app, &ids);
        }
    }
    let pasted = ctx.input(|i| {
        i.events.iter().find_map(|e| match e {
            egui::Event::Paste(t) if figcraft_engine::cmd::variables::is_copied_variables(t) => Some(t.clone()),
            _ => None,
        })
    });
    let Some(text) = pasted else { return };
    let Some(coll) = paste_destination(app, ctx) else { return };
    ctx.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Paste(_)) && !chord(e, egui::Key::V)));
    paste_variables(app, &coll, &text);
}

/// A focused sidebar collection takes precedence over the displayed table.
fn paste_destination(app: &FigApp, ctx: &Context) -> Option<String> {
    if let Some(focus) = ctx.memory(|m| m.focused()) {
        let doc = app.session.doc().ok()?;
        if let Some(c) = library::local_collections(doc).find(|c| collection_id(None, c) == focus) {
            return Some(c.id.clone());
        }
        for (_, lib) in library::read_libraries(&app.session.libraries, doc) {
            if library::published_collections(lib).any(|c| collection_id(Some(&lib.manifest.id), c) == focus) {
                return None;
            }
        }
    }
    let st = app.ui.variables.as_ref()?;
    st.collection.clone().filter(|_| st.library.is_none())
}

fn paste_variables(app: &mut FigApp, coll: &str, text: &str) {
    let ids = app
        .run("variable.paste", json!({"collection": coll, "variables": text}))
        .and_then(|r| r["ids"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect::<Vec<_>>()));
    if let (Some(ids), Some(st)) = (ids, app.ui.variables.as_mut()) {
        // The pasted names may be outside the group shown or the search, which would hide them.
        st.library = None;
        st.collection = Some(coll.to_owned());
        st.group = None;
        st.query.clear();
        st.anchor = ids.first().cloned();
        st.selected = ids;
    }
}

/// Menu paste has no platform paste event. Pin the clipboard read to the file and row it was requested in.
fn paste_from_menu(app: &mut FigApp, collection: String) {
    use crate::services::Picked;
    if app.control_synthetic {
        return;
    }
    app.start_pick(
        |services| {
            let read = services.clipboard_read_text();
            Box::pin(async move {
                Some(match read.await {
                    Ok(text) => Picked::Contents(String::new(), text.unwrap_or_default().into_bytes()),
                    Err(()) => Picked::Unreadable(tr("Couldn't read the clipboard.").to_string()),
                })
            })
        },
        true,
        move |app, picked| match picked {
            Picked::Contents(_, bytes) => {
                if let Ok(text) = std::str::from_utf8(&bytes) {
                    paste_variables(app, &collection, text);
                }
            }
            Picked::Unreadable(why) => app.toast(why),
            _ => {}
        },
    );
}

/// Open the editor as `next` (None closes it), in place of the one open: a scrub its calculation
/// editor left unfinished is committed first, in its own document.
pub(crate) fn replace(app: &mut FigApp, next: Option<Editor>) {
    if let Some(mut st) = app.ui.variables.take() {
        finish_calc(app, &mut st);
    }
    app.ui.variables = next;
}

/// Show the editor while it's open (call once per frame).
pub fn show(app: &mut FigApp, ctx: &Context) {
    let Some(mut st) = app.ui.variables.take() else { return };
    let Ok((uid, doc)) = app.session.ds().map(|d| (d.uid, d.doc.clone())) else {
        finish_calc(app, &mut st);
        return;
    };
    // A drag belongs to the document it started in (ids are per document): another document
    // taking the window ends it, before anything shown can return early.
    if uid != st.drag_doc {
        st.drag.clear();
        st.group_drag = None;
        st.collection_drag = None;
    }
    let libs = crate::variable_ui::libraries(app, &doc);
    let views: Vec<View> = std::iter::once(View::local(&doc)).chain(libs.iter().map(|l| View::of(l))).collect();
    // The selected collection (its source's first when none is), else this file's first.
    let found = views.iter().find(|v| v.is(st.library.as_deref())).and_then(|v| {
        let c = match st.collection.as_deref() {
            Some(c) => v.collection(c),
            None => v.collections.first().copied(),
        };
        Some((v, c?))
    });
    let Some((view, coll)) = found.map(|(v, c)| (v, Some(c))).or_else(|| views.first().map(|v| (v, v.collections.first().copied()))) else {
        app.ui.variables = Some(st);
        return;
    };
    st.library = view.id().map(str::to_string);
    st.collection = coll.map(|c| c.id.clone());
    // A group drag ends when its collection is no longer shown (deleted, say): its path would
    // name another collection's group.
    if st.group_drag.as_ref().is_some_and(|(c, _)| st.collection.as_ref() != Some(c)) {
        st.group_drag = None;
    }
    let due = st.focus;
    let t = Tokens::get(ctx);
    let screen = ctx.content_rect();
    let (min, max) = limits(screen);
    let size = vec2(880.0_f32.min(screen.width() - 80.0), 480.0_f32.min(screen.height() - 120.0)).clamp(min, max);
    let mut open = true;
    egui::Window::new(tr("Local variables"))
        .id(window_id())
        .title_bar(false)
        .collapsible(false)
        .resizable(true)
        .default_size(size)
        .min_size(min)
        .max_size(max)
        // Pinned at its top-left corner, so dragging one edge leaves the opposite one in place;
        // it opens centred.
        .pivot(Align2::LEFT_TOP)
        .default_pos((screen.center() - size / 2.0).max(screen.min))
        .frame(egui::Frame::window(&ctx.global_style()).fill(t.panel).inner_margin(egui::Margin::same(0)))
        .show(ctx, |ui| {
            // The window's current size (its default until the user drags an edge or corner).
            let size = ui.available_size().max(min);
            ui.set_min_size(size);
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            header(app, ui, &mut open);
            // The body below the 44-point header: what is left of the window (the table scrolls).
            let h = (size.y - 44.0).max(0.0);
            let top_down = egui::Layout::top_down(egui::Align::Min);
            ui.horizontal_top(|ui| {
                ui.allocate_ui_with_layout(vec2(SIDEBAR_W, h), top_down, |ui| sidebar(app, ui, &views, &doc.variables, &mut st));
                let (line, _) = ui.allocate_exact_size(vec2(1.0, h), Sense::hover());
                ui.painter().rect_filled(line, CornerRadius::ZERO, t.border);
                ui.allocate_ui_with_layout(vec2(size.x - SIDEBAR_W - 1.0, h), top_down, |ui| table(app, ui, view, &mut st));
            });
        });
    details(app, ctx, &doc.variables, &mut st);
    bulk_details(app, ctx, &doc.variables, &mut st);
    calc_editor(app, ctx, &mut st);
    // The row due the keyboard is gone (deleted from its menu): the collection shown takes it.
    if due.is_some() && st.focus == due {
        st.focus = coll.map(|c| collection_id(view.id(), c)).filter(|id| due != Some(*id));
    }
    if st.focus.is_some() {
        ctx.request_repaint();
    }
    if !open {
        finish_calc(app, &mut st);
    }
    app.ui.variables = open.then_some(st);
}

/// Draw the variables header: the title at the left, and the import/export/Close controls at the
/// right.
fn header(app: &mut FigApp, ui: &mut Ui, open: &mut bool) {
    let t = Tokens::get(ui.ctx());
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::hover());
    // Import and export, left of Close.
    let bar = Rect::from_min_max(pos2(r.max.x - 280.0, r.min.y + 10.0), pos2(r.max.x - 40.0, r.max.y - 10.0));
    let mut bar = ui.new_child(UiBuilder::new().max_rect(bar).layout(egui::Layout::right_to_left(egui::Align::Center)));
    // The window uses zero item spacing. Keep Import and Export together with a smaller gap (#2246).
    bar.spacing_mut().item_spacing.x = 8.0;
    let export = widgets::button(&mut bar, tr("Export…"), false, true);
    crate::right::menu_popup(&export).show(|ui| {
        for (label, format) in [
            (tr("Variables JSON…"), "json"),
            (tr("Design tokens (DTCG)…"), "dtcg"),
            (tr("CSS custom properties…"), "css"),
            (tr("Dart constants for Flutter…"), "dart"),
            (tr("Uno Platform theme resources…"), "uno"),
        ] {
            if menu_item(ui, label, "") {
                export_dialog(app, format);
                ui.close();
            }
        }
    });
    if widgets::button(&mut bar, tr("Import…"), false, true).on_hover_text(tr("Add or update collections from a variables JSON")).clicked() {
        import_dialog(app, None);
    }
    ui.painter().text(pos2(r.min.x + 16.0, r.center().y), Align2::LEFT_CENTER, tr("Local variables"), semibold(13.0), t.text);
    if widgets::icon_button_at(
        ui,
        Id::unique("vars_close"),
        Rect::from_center_size(pos2(r.max.x - 22.0, r.center().y), vec2(24.0, 24.0)),
        Icon::Close,
        tr("Close"),
    ) {
        *open = false;
    }
    ui.painter().line_segment([r.left_bottom(), r.right_bottom()], Stroke::new(1.0, t.border));
}

/// Export this file's collections through a save dialog, or as a download where the platform has
/// no save dialogs (the browser).
pub(crate) fn export_dialog(app: &mut FigApp, format: &str) {
    // Design tokens files are named `.tokens.json`, as the DTCG format suggests.
    let (kind, ext) = match format {
        "dtcg" => ("tokens", "json"),
        "uno" => ("variables", "cs"),
        _ => ("variables", format),
    };
    let name = app.session.doc().map(|d| format!("{}.{kind}.{ext}", d.name)).unwrap_or_else(|_| format!("{kind}.{ext}"));
    if app.services.downloads() {
        let Some(r) = app.run("variable.export", json!({"format": format})) else { return };
        let text = r["text"].as_str().unwrap_or_default();
        if app.services.download(&name, text.as_bytes()) {
            exported(app, &name, &r);
        } else {
            app.toast(tr("Couldn't download the variables"));
        }
        return;
    }
    let format = format.to_owned();
    let ext = ext.to_owned();
    app.pick_save(tr("Export variables"), &name, &[&ext], move |app, p| {
        if let Some(r) = app.run("variable.export", json!({"format": format, "path": p.to_string_lossy()})) {
            let file = p.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
            exported(app, &file, &r);
        }
    });
}

/// Say the export is done and, when the engine left something out, how much and the first thing.
fn exported(app: &mut FigApp, file: &str, r: &Value) {
    let warnings = r["warnings"].as_array().map(Vec::as_slice).unwrap_or_default();
    app.toast(match warnings.first() {
        None => trf("Exported {file}", &[("file", &file)]),
        Some(first) => trn(
            "Exported {file} with {n} warnings, first: {warning}",
            warnings.len(),
            &[("file", &file), ("warning", &first.as_str().unwrap_or_default())],
        ),
    });
}

/// The largest variables file read from picked contents: as large as `variable.import` reads one
/// by path.
const MAX_VARIABLES_FILE: u64 = 256 << 20;

/// What `variable.import` takes for a picked file: its path, or, where the platform hands over a
/// file's contents (the browser), its JSON text. `Err`: why the file isn't read (too large,
/// checked before its contents are decoded; not text; or not a JSON object, which the command
/// would take for a path).
pub(crate) fn import_params(file: &Value) -> Result<Value, String> {
    use base64::Engine as _;
    if let Some(path) = file["path"].as_str() {
        return Ok(json!({"variables": path}));
    }
    let name = file["name"].as_str().unwrap_or("variables.json");
    let data = file["data"].as_str().unwrap_or_default();
    // Base64 takes 4 characters for every 3 bytes.
    if data.len() as u64 / 4 * 3 > MAX_VARIABLES_FILE {
        return Err(trf("{name} is too large to be a variables file (over 256 MB).", &[("name", &name)]));
    }
    let text = base64::engine::general_purpose::STANDARD.decode(data).ok().and_then(|b| String::from_utf8(b).ok());
    let text = text.ok_or_else(|| crate::services::unreadable(name))?;
    let text = text.trim_start_matches('\u{feff}').trim_start();
    if !text.starts_with('{') {
        return Err(trf("{name} is not a variables JSON or design tokens file.", &[("name", &name)]));
    }
    Ok(json!({"variables": text}))
}

/// Import a variables JSON or design tokens file picked in an open dialog: by its path, or by its
/// contents where the platform picks contents (the browser). `into` (collection, mode): every value
/// goes into that one mode.
pub(crate) fn import_dialog(app: &mut FigApp, into: Option<(String, String)>) {
    app.pick_file(tr("Import variables"), &["json"], true, move |app, file| {
        let mut params = match import_params(&file) {
            Ok(params) => params,
            Err(why) => return app.show_error(why),
        };
        if let Some((collection, mode)) = into {
            params["collection"] = json!(collection);
            params["mode"] = json!(mode);
        }
        let Some(r) = app.run("variable.import", params) else { return };
        let (added, updated) = (r["variables"].as_u64().unwrap_or(0), r["updated"].as_u64().unwrap_or(0));
        let skipped = r["warnings"].as_array().map_or(0, Vec::len);
        let mut msg = trn("Imported {n} new variables, updated {updated}", added as usize, &[("updated", &updated)]);
        if skipped > 0 {
            msg = format!("{msg} {}", trn("({n} warnings: some entries were skipped)", skipped, &[]));
        }
        app.toast(msg);
    });
}

/// Extend collection `c` (of library `lib`, else of this file) and show the new collection.
fn extend(app: &mut FigApp, lib: Option<&str>, c: &str, st: &mut Editor) {
    let run = match lib {
        Some(lib) => app.run("library.extendCollection", json!({"library": lib, "collection": c})),
        None => app.run("variable.extendCollection", json!({"collection": c})),
    };
    if let Some(id) = run.and_then(|r| r["id"].as_str().map(str::to_string)) {
        st.library = None;
        st.collection = Some(id);
        st.group = None;
        st.query.clear();
    }
}

/// Stable egui id for the rename field of a `Rename` target.
fn rename_id(target: &Rename) -> Id {
    Id::unique(("var_rename", target))
}

/// Start renaming `target`. The field isn't drawn yet (a new collection, mode or variable shows next
/// frame), and focusing it now would put a node that isn't there in the screen reader tree, which
/// AccessKit aborts on (#224): the field takes the focus when drawn.
fn start_rename(st: &mut Editor, target: Rename) {
    st.rename = Some(target);
    st.rename_start = true;
    st.rename_from = None;
}

/// The inline editor of a rename in progress: the new name once committed. The rename ends when
/// the editor closes; ended from the keyboard, it gives the keyboard back to the row it came from.
fn rename_field(ui: &mut Ui, st: &mut Editor, target: &Rename, value: &str, rect: Rect, font: egui::FontId) -> Option<String> {
    let start = std::mem::take(&mut st.rename_start);
    let (out, open) = widgets::rename_field(ui, rename_id(target), value, rect, font, start);
    if !open {
        st.rename = None;
        st.focus = st.rename_from.take().filter(|_| ui.input(|i| i.key_pressed(egui::Key::Enter) || i.key_pressed(egui::Key::Escape)));
    }
    out
}

/// The egui id of collection `c`'s row in the sidebar. The rows' ids are their own rather than
/// their place's, so a row that moves keeps the keyboard.
fn collection_id(library: Option<&str>, c: &Collection) -> Id {
    Id::unique(("vars_collection", library, &c.id))
}

/// The egui id of the row of `coll`'s group `g` ("" = All variables) in the sidebar.
fn group_id(view: &View, coll: &Collection, g: &str) -> Id {
    Id::unique(("vars_group", view.id(), &coll.id, g))
}

/// The egui id of variable `v`'s row in the table.
fn variable_id(view: &View, v: &Variable) -> Id {
    Id::unique(("vars_variable", view.id(), &v.id))
}

/// What the keyboard and a screen reader get of the row `resp` (its visible part `r`), drawn last:
/// the name it shows, with its whole path when it shows only the last part, its state, and a ring
/// while it has the focus. It is scrolled to when it takes the focus, which it does now if it is
/// due it ([`Editor::focus`]).
fn focus_row(ui: &Ui, resp: &egui::Response, r: Rect, (name, path): (&str, &str), selected: bool, st: &mut Editor) {
    crate::a11y::list_item(resp, name, selected);
    if path != name {
        crate::a11y::describe(resp, path);
    }
    restore_row_focus(ui, resp, r, st);
    if resp.has_focus() {
        crate::a11y::own_focus(resp);
        ui.painter().rect_stroke(r, CornerRadius::same(5), Stroke::new(2.0, Tokens::get(ui.ctx()).focus), StrokeKind::Inside);
    }
}

fn restore_row_focus(ui: &Ui, resp: &egui::Response, r: Rect, st: &mut Editor) {
    let due = st.focus == Some(resp.id);
    if due {
        st.focus = None;
        resp.request_focus();
    }
    if due || resp.gained_focus() {
        scroll_to_row(ui, r);
    }
}

/// Scroll the list to its row `r` and the rows beside it, so `r` is clear of the fade at the edges.
fn scroll_to_row(ui: &Ui, r: Rect) {
    ui.scroll_to_rect(r.expand2(vec2(0.0, r.height())), None);
}

/// Alt+Down (`Some(true)`) or Alt+Up (`Some(false)`) pressed this frame, taken from the input.
pub(crate) fn take_step(ui: &Ui) -> Option<bool> {
    let pressed = |key| ui.input_mut(|i| i.consume_key(egui::Modifiers::ALT, key));
    if pressed(egui::Key::ArrowDown) { Some(true) } else { pressed(egui::Key::ArrowUp).then_some(false) }
}

/// Move up and Move down menu items running `cmd`, each where `step` (down?) has params for it.
fn move_items(app: &mut FigApp, ui: &mut Ui, cmd: &str, step: impl Fn(bool) -> Option<Value>) {
    for (label, key, down) in [(tr_noop("Move up"), "Alt+ArrowUp", false), (tr_noop("Move down"), "Alt+ArrowDown", true)] {
        if let Some(p) = step(down)
            && menu_item(ui, tr(label), &crate::toolbar::pretty_shortcut(key))
        {
            app.run(cmd, p);
            ui.close();
        }
    }
}

/// The first of `base`, `base 2`, `base 3`… that `taken` doesn't hold.
pub(crate) fn unique(base: &str, taken: impl Fn(&str) -> bool) -> String {
    (1..10_000).map(|k| if k == 1 { base.to_string() } else { format!("{base} {k}") }).find(|n| !taken(n)).unwrap_or_else(|| base.to_string())
}

/// Draw the collections sidebar with library headings, collection rows and a create-collection
/// button.
fn sidebar(app: &mut FigApp, ui: &mut Ui, views: &[View], local: &Variables, st: &mut Editor) {
    let (hr, _) = ui.allocate_exact_size(vec2(SIDEBAR_W, 40.0), Sense::hover());
    // The header sorts this file's collections (only them, not their variables), A to Z then Z to A.
    // Its arrow reads the collections listed here, not the hidden copies of library collections.
    let own = &views[0].collections;
    let sorted_by = |descending: bool| {
        own.is_sorted_by(|a, b| {
            let o = natural_cmp(&a.name, &b.name);
            (if descending { o.reverse() } else { o }).is_le()
        })
    };
    let sorted = match (sorted_by(false), sorted_by(true)) {
        (true, false) => Some(false),
        (false, true) => Some(true),
        _ => None,
    };
    let cell = Rect::from_min_max(pos2(hr.min.x + 8.0, hr.min.y + 6.0), pos2(hr.max.x - 36.0, hr.max.y - 6.0));
    if widgets::sort_header(ui, cell, Id::unique("vars_sort_collections"), tr("Collections"), 8.0, sorted).clicked() && own.len() > 1 {
        app.run("variable.sortCollections", json!({"descending": sorted == Some(false)}));
    }
    if widgets::icon_button_at(
        ui,
        Id::unique("vars_add_coll"),
        Rect::from_center_size(pos2(hr.max.x - 20.0, hr.center().y), vec2(24.0, 24.0)),
        Icon::Plus,
        tr("Create collection"),
    ) {
        create_collection(app, local, st);
    }
    // A collection drag whose release the list never saw ends. (`keys` ends one on Escape, `show`
    // one whose document left the window.)
    if st.collection_drag.is_some() && ui.input(|i| !(i.pointer.primary_down() || i.pointer.primary_released())) {
        st.collection_drag = None;
    }
    egui::ScrollArea::vertical().id_salt("vars_collections").auto_shrink([false, false]).show(ui, |ui| {
        // A collection dragged near the list's top or bottom edge scrolls it, as in the layers panel.
        crate::panels::layers::drag_autoscroll(ui, st.collection_drag.is_some());
        for view in views {
            if let Some((_, name)) = view.library
                && !view.collections.is_empty()
            {
                library_title(ui, name);
            }
            // Where each collection's rows (its own and, while open, its groups') start.
            let mut tops = Vec::with_capacity(view.collections.len());
            for c in &view.collections {
                tops.push((*c, ui.cursor().top()));
                collection_row(app, ui, view, c, st);
            }
            if view.editable() && st.collection_drag.is_some() {
                drag_collection(app, ui, &tops, ui.cursor().top(), st);
            }
        }
    });
}

/// While one of this file's collections is dragged: a line shows the gap between collections
/// (their rows start at `tops`; the last ends at `end`) nearest the pointer, and a release moves it
/// there in one undo step (`variable.moveCollection`). A gap next to the collection changes
/// nothing, so it shows no line.
fn drag_collection(app: &mut FigApp, ui: &mut Ui, tops: &[(&Collection, f32)], end: f32, st: &mut Editor) {
    let Some(dragged) = st.collection_drag.clone() else { return };
    let (pos, released) = ui.input(|i| (i.pointer.latest_pos(), i.pointer.primary_released()));
    let clip = ui.clip_rect();
    let x = ui.cursor().left();
    let gap_y = |k: usize| tops.get(k).map_or(end, |(_, y)| *y);
    let from = tops.iter().position(|(c, _)| c.id == dragged);
    // Within the list, give or take half a row.
    let first = tops.first().map_or(end, |(_, y)| *y);
    // Only where the list shows: not through a window opened over it during the drag.
    let gap = pos
        .filter(|p| clip.contains(*p) && ui.ctx().layer_id_at(*p) == Some(ui.layer_id()) && (first - 15.0..=end + 15.0).contains(&p.y))
        .and_then(|p| (0..=tops.len()).min_by(|&a, &b| (gap_y(a) - p.y).abs().total_cmp(&(gap_y(b) - p.y).abs())))
        .filter(|&k| from.is_some_and(|f| k != f && k != f + 1));
    if let Some(k) = gap {
        let y = gap_y(k).clamp(clip.min.y + 1.0, (clip.max.y - 1.0).max(clip.min.y + 1.0));
        widgets::insertion_line(ui.painter(), (x + 8.0).max(clip.min.x), (x + SIDEBAR_W - 8.0).min(clip.max.x), y);
    }
    if let (Some(p), Some((c, _))) = (pos, from.and_then(|f| tops.get(f))) {
        let galley = ui.painter().layout_no_wrap(c.name.clone(), regular(11.0), Tokens::get(ui.ctx()).text);
        widgets::drag_ghost(ui.ctx(), p, galley);
    }
    if released {
        st.collection_drag = None;
        if let Some(k) = gap {
            let before = tops.get(k).map(|(c, _)| c.id.as_str());
            app.run("variable.moveCollection", json!({"collection": dragged, "before": before}));
        }
    }
}

/// A library's heading in the sidebar: its collections follow, read-only.
fn library_title(ui: &mut Ui, name: &str) {
    let t = Tokens::get(ui.ctx());
    ui.add_space(8.0);
    let (r, resp) = ui.allocate_exact_size(vec2(SIDEBAR_W, 26.0), Sense::hover());
    icons::paint(ui.painter(), Rect::from_center_size(pos2(r.min.x + 22.0, r.center().y), vec2(12.0, 12.0)), Icon::Library, t.icon_secondary);
    let name_r = Rect::from_min_max(pos2(r.min.x + 34.0, r.min.y), pos2(r.max.x - 8.0, r.max.y));
    ui.painter().with_clip_rect(name_r).text(name_r.left_center(), Align2::LEFT_CENTER, name, semibold(11.0), t.text_secondary);
    resp.on_hover_text(tr("Library: its variables are read-only here; edit them in the library file and publish it"));
}

/// The `variable.moveCollection` params that move collection `c` one place up (or `down`) in the
/// list; None at its end.
fn step_collection(view: &View, c: &Collection, down: bool) -> Option<Value> {
    let i = view.collections.iter().position(|x| x.id == c.id)?;
    let before = if down {
        view.collections.get(i + 1)?;
        view.collections.get(i + 2)
    } else {
        Some(view.collections.get(i.checked_sub(1)?)?)
    };
    Some(json!({"collection": c.id, "before": before.map(|x| &x.id)}))
}

/// One collection in the sidebar (with its groups while selected).
fn collection_row(app: &mut FigApp, ui: &mut Ui, view: &View, c: &Collection, st: &mut Editor) {
    let t = Tokens::get(ui.ctx());
    // This file's collections drag to a new place in the list.
    let sense = if view.editable() { Sense::click_and_drag() } else { Sense::click() };
    let (r, _) = ui.allocate_exact_size(vec2(SIDEBAR_W, 30.0), Sense::hover());
    let resp = ui.interact(r, collection_id(view.id(), c), sense);
    if resp.drag_started_by(egui::PointerButton::Primary)
        && let Ok(ds) = app.session.ds()
    {
        st.drag_doc = ds.uid;
        st.collection_drag = Some(c.id.clone());
    }
    let r = r.shrink2(vec2(8.0, 1.0));
    let selected = view.is(st.library.as_deref()) && st.collection.as_deref() == Some(c.id.as_str());
    if selected {
        ui.painter().rect_filled(r, CornerRadius::same(5), t.selected_row);
    } else if resp.hovered() {
        ui.painter().rect_filled(r, CornerRadius::same(5), t.hover);
    }
    let target = Rename::Collection(c.id.clone());
    let count = view.in_collection(&c.id).count();
    ui.painter().text(pos2(r.max.x - 8.0, r.center().y), Align2::RIGHT_CENTER, count.to_string(), regular(11.0), t.text_tertiary);
    let indent = if view.editable() { 8.0 } else { 26.0 };
    let name_r = Rect::from_min_max(pos2(r.min.x + indent, r.min.y + 4.0), pos2(r.max.x - 32.0, r.max.y - 4.0));
    if view.editable() && st.rename.as_ref() == Some(&target) {
        if let Some(name) = rename_field(ui, st, &target, &c.name, name_r, regular(11.0)) {
            app.run("variable.renameCollection", json!({"collection": c.id, "name": name}));
        }
    } else {
        let font = if selected { semibold(11.0) } else { regular(11.0) };
        ui.painter().with_clip_rect(name_r).text(name_r.left_center(), Align2::LEFT_CENTER, &c.name, font, t.text);
    }
    if resp.clicked() {
        if !selected {
            st.group = None;
            st.query.clear();
        }
        st.library = view.id().map(str::to_string);
        st.collection = Some(c.id.clone());
    }
    if view.editable() && resp.double_clicked() {
        start_rename(st, target.clone());
    }
    focus_row(ui, &resp, r, (&c.name, &c.name), selected, st);
    // Alt+Up / Alt+Down move the focused collection one place, as they move a variable.
    if view.editable()
        && resp.has_focus()
        && let Some(down) = take_step(ui)
        && let Some(p) = step_collection(view, c, down)
    {
        app.run("variable.moveCollection", p);
        st.focus = Some(resp.id);
    }
    // A library's collections only extend; this file's also rename, move and delete.
    let closed = crate::right::row_menu(&resp, r, |ui| {
        if view.editable() && menu_item(ui, tr("Rename"), "") {
            start_rename(st, target.clone());
            ui.close();
        }
        if menu_item(ui, tr("Extend collection"), "") {
            extend(app, view.id(), &c.id, st);
            ui.close();
        }
        if view.editable() {
            if menu_item(ui, tr("Paste"), &crate::toolbar::pretty_shortcut("Cmd+V")) {
                paste_from_menu(app, c.id.clone());
                ui.close();
            }
            move_items(app, ui, "variable.moveCollection", |down| step_collection(view, c, down));
            sort_items(app, ui, "variable.sortCollections", json!({}));
        }
        if view.editable() && menu_item(ui, tr("Delete collection"), "") {
            app.run("variable.deleteCollection", json!({"collection": c.id}));
            ui.close();
        }
    });
    if closed {
        st.give_back(resp.id);
    }
    if selected {
        group_rows(app, ui, view, c, st);
    }
}

/// Every group path in `names` with its ancestors ("a/b/c" → "a", "a/b"), sorted.
fn groups<'a>(names: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for name in names {
        let mut path = group_of(name);
        while !path.is_empty() {
            if !out.iter().any(|g| g == path) {
                out.push(path.to_string());
            }
            path = group_of(path);
        }
    }
    out.sort();
    out
}

/// "All variables" and the collection's groups (indented by depth): picking one filters the
/// table; this file's groups can be renamed (every variable in them follows) or deleted.
fn group_rows(app: &mut FigApp, ui: &mut Ui, view: &View, coll: &Collection, st: &mut Editor) {
    let t = Tokens::get(ui.ctx());
    let members: Vec<&Variable> = view.in_collection(&coll.id).collect();
    let names: Vec<&str> = members.iter().map(|v| v.name.as_str()).collect();
    let list = groups(names.iter().copied());
    // The group shown is gone (an undo took it back, say): the table shows every variable again.
    if st.group.as_ref().is_some_and(|g| !list.contains(g)) {
        st.group = None;
    }
    // A group drag ends once its group is gone (its variables deleted during the drag, say), so a
    // group made later under that name never moves in its place.
    if st.group_drag.as_ref().is_some_and(|(_, g)| !list.contains(g)) {
        st.group_drag = None;
    }
    if list.is_empty() {
        return;
    }
    // A drag whose release nothing saw ends before a row here takes it. (`keys` ends one on
    // Escape; `show` one whose document left the window, or a group's whose collection did.)
    if (st.group_drag.is_some() || !st.drag.is_empty()) && ui.input(|i| !(i.pointer.primary_down() || i.pointer.primary_released())) {
        st.group_drag = None;
        st.drag.clear();
    }
    let (pos, released) = ui.input(|i| (i.pointer.latest_pos(), i.pointer.primary_released()));
    let clip = ui.clip_rect();
    // Only where the sidebar shows: not through a window opened over it during the drag.
    let (ctx, layer) = (ui.ctx().clone(), ui.layer_id());
    let shown = |p: egui::Pos2| clip.contains(p) && ctx.layer_id_at(p) == Some(layer);
    let rows = std::iter::once(None).chain(list.iter().map(Some));
    for g in rows {
        // A group drags (onto another, to nest in it); every row takes drops.
        let sense = if view.editable() && g.is_some() { Sense::click_and_drag() } else { Sense::click() };
        let (slot, _) = ui.allocate_exact_size(vec2(SIDEBAR_W, 26.0), Sense::hover());
        let resp = ui.interact(slot, group_id(view, coll, g.map_or("", String::as_str)), sense);
        let r = slot.shrink2(vec2(8.0, 0.0));
        let on = st.group.as_ref() == g;
        if on {
            ui.painter().rect_filled(r, CornerRadius::same(5), t.hover);
        } else if resp.hovered() {
            ui.painter().rect_stroke(r, CornerRadius::same(5), Stroke::new(1.0, t.border), StrokeKind::Inside);
        }
        if view.editable() && pos.is_some_and(|p| shown(p) && slot.contains(p)) {
            let onto = g.map_or("", String::as_str);
            drop_on_group(app, ui, view, coll, &members, (onto, r, if on { t.hover } else { t.panel }), st);
        }
        let depth = g.map_or(0, |g| g.matches('/').count());
        let x = r.min.x + 20.0 + depth as f32 * 12.0;
        let label = g.map_or(tr("All variables"), |g| g.rsplit('/').next().unwrap_or(g));
        let count = names.iter().filter(|n| g.is_none_or(|g| n.starts_with(&format!("{g}/")))).count();
        ui.painter().text(pos2(r.max.x - 8.0, r.center().y), Align2::RIGHT_CENTER, count.to_string(), regular(10.0), t.text_tertiary);
        let name_r = Rect::from_min_max(pos2(x, r.min.y + 3.0), pos2(r.max.x - 28.0, r.max.y - 3.0));
        let Some(g) = g else {
            ui.painter().text(name_r.left_center(), Align2::LEFT_CENTER, label, regular(11.0), t.text_secondary);
            focus_row(ui, &resp, r, (label, label), on, st);
            if resp.clicked() {
                st.group = None;
            }
            continue;
        };
        let target = Rename::Group(coll.id.clone(), g.clone());
        if view.editable() && st.rename.as_ref() == Some(&target) {
            if let Some(new) = rename_field(ui, st, &target, label, name_r, regular(11.0))
                && let Some(renamed) = rename_group(app, &members, g, &new, st)
            {
                st.focus = st.focus.map(|_| group_id(view, coll, &renamed));
            }
        } else {
            ui.painter().with_clip_rect(name_r).text(name_r.left_center(), Align2::LEFT_CENTER, label, regular(11.0), t.text);
        }
        focus_row(ui, &resp, r, (label, g), on, st);
        if resp.clicked() {
            st.group = Some(g.clone());
        }
        if !view.editable() {
            continue;
        }
        if resp.drag_started_by(egui::PointerButton::Primary)
            && let Ok(ds) = app.session.ds()
        {
            st.drag_doc = ds.uid;
            st.group_drag = Some((coll.id.clone(), g.clone()));
        }
        if resp.double_clicked() {
            start_rename(st, target.clone());
        }
        let mut path = g.clone();
        let closed = crate::right::row_menu(&resp, r, |ui| {
            if menu_item(ui, tr("Rename group"), "") {
                start_rename(st, target.clone());
                ui.close();
            }
            if menu_item(ui, tr("Duplicate group"), "") {
                duplicate_group(app, &members, &list, g);
                ui.close();
            }
            // Where a drop would take it: All variables (the top level) and the other groups.
            let onto = || std::iter::once("").chain(list.iter().map(String::as_str));
            if onto().any(|onto| group_drop(&members, g, onto).is_some()) {
                crate::right::submenu(ui, tr("Move to"), |ui| {
                    for onto in onto() {
                        let Some(plan) = group_drop(&members, g, onto) else { continue };
                        let resp = crate::right::menu_row(ui, if onto.is_empty() { tr("All variables") } else { onto }, "", 0.0, |_, _, _| {});
                        if resp.gained_focus() {
                            scroll_to_row(ui, resp.rect);
                        }
                        if resp.clicked() {
                            path = move_group(app, g, plan, st).unwrap_or_else(|| g.clone());
                            ui.close();
                        }
                    }
                });
            }
            sort_items(app, ui, "variable.sort", json!({"collection": coll.id, "group": g}));
            if menu_item(ui, tr("Delete group"), "") {
                let steps: Vec<serde_json::Value> = members
                    .iter()
                    .filter(|v| v.name.starts_with(&format!("{g}/")))
                    .map(|v| json!({"command": "variable.delete", "params": {"variable": v.id}}))
                    .collect();
                app.run("command.batch", json!({"label": "Delete group", "commands": steps}));
                if st.group.as_ref().is_some_and(|s| s == g || s.starts_with(&format!("{g}/"))) {
                    st.group = None;
                }
                ui.close();
            }
        });
        if closed {
            st.give_back(group_id(view, coll, &path));
        }
    }
    // The dragged group's name follows the pointer.
    if let (Some((_, dg)), Some(p)) = (st.group_drag.as_ref(), pos) {
        let galley = ui.painter().layout_no_wrap(dg.rsplit('/').next().unwrap_or(dg).to_string(), regular(11.0), t.text);
        widgets::drag_ghost(ui.ctx(), p, galley);
    }
    if released {
        st.group_drag = None;
    }
}

/// The pointer is over the sidebar row of group `onto` ("" = All variables, the top level) at
/// `r`, painted `ground`: while something it can take is dragged there, the row is outlined, and a
/// release drops it. Variables from the table go into the group, first (see [`drop_plan`]); a group
/// nests in it (see [`group_drop`]), and the table keeps showing the group it showed. Each drop is
/// one undo step.
fn drop_on_group(
    app: &mut FigApp,
    ui: &mut Ui,
    view: &View,
    coll: &Collection,
    members: &[&Variable],
    (onto, r, ground): (&str, Rect, egui::Color32),
    st: &mut Editor,
) {
    let released = ui.input(|i| i.pointer.primary_released());
    let outline = |ui: &Ui| {
        let t = Tokens::get(ui.ctx());
        ui.painter().rect_stroke(r, CornerRadius::same(5), Stroke::new(1.0, crate::theme::accent_over(&t, ground)), StrokeKind::Inside);
    };
    if !st.drag.is_empty() {
        let first = members.iter().copied().find(|v| group_of(&v.name) == onto);
        let Some(steps) = drop_plan(view.vars, coll, &st.drag, onto, first.map(|v| (v, false))) else { return };
        outline(ui);
        if released {
            st.drag.clear();
            app.run("command.batch", json!({"label": "Move variables", "commands": steps}));
        }
    } else if let Some((_, dg)) = st.group_drag.clone()
        && let Some(plan) = group_drop(members, &dg, onto)
    {
        outline(ui);
        if released {
            st.group_drag = None;
            move_group(app, &dg, plan, st);
        }
    }
}

/// Move group `g` as [`group_drop`] planned, in one undo step: the table keeps showing the group it
/// showed. The group's new path, as its variables' names have it; None when it didn't move.
fn move_group(app: &mut FigApp, g: &str, (to, moves): (String, Vec<(String, String)>), st: &mut Editor) -> Option<String> {
    let steps: Vec<Value> = moves.iter().map(|(id, name)| json!({"command": "variable.update", "params": {"variable": id, "name": name}})).collect();
    app.run("command.batch", json!({"label": "Move group", "commands": steps}))?;
    if let Some(s) = st.group.as_deref().filter(|s| *s == g || s.starts_with(&format!("{g}/"))) {
        st.group = Some(tidy_name(&format!("{to}{}", &s[g.len()..])));
    }
    Some(tidy_name(&to))
}

/// What renaming group `g` (of the variables `members`) to `new` does: the group's new path and
/// each moved variable's (id, new name). `new` replaces the group's last part; a `/` in it nests
/// the group, as in Figma ("Palette/Orange" puts it in a group Palette, made if there is none).
/// Each part is trimmed and empty parts are dropped. The renames come deepest name first, so a
/// variable moving into the group's own new path ("Orange" to "Orange/Warm") never takes a name
/// another moved variable still holds. None when nothing changes.
fn group_renames(members: &[&Variable], g: &str, new: &str) -> Option<(String, Vec<(String, String)>)> {
    let new = new.split('/').map(str::trim).filter(|p| !p.is_empty()).collect::<Vec<_>>().join("/");
    if new.is_empty() {
        return None;
    }
    let renamed = match g.rsplit_once('/') {
        Some((parent, _)) => format!("{parent}/{new}"),
        None => new,
    };
    if renamed == g {
        return None;
    }
    let prefix = format!("{g}/");
    let mut moved: Vec<(&Variable, &str)> = members.iter().filter_map(|v| Some((*v, v.name.strip_prefix(&prefix)?))).collect();
    // A longer name can only be one a shorter one moves to: rename those out of the way first.
    moved.sort_by_key(|(_, rest)| std::cmp::Reverse(rest.len()));
    Some((renamed.clone(), moved.into_iter().map(|(v, rest)| (v.id.clone(), format!("{renamed}/{rest}"))).collect()))
}

/// What dropping group `g` (of the variables `members`) on group `onto` in the sidebar does (""
/// = All variables, the top level): the group's new path, which keeps its last part (the next free
/// number when `onto` already holds that name), and each variable's (id, new name), deepest name
/// first. Names are as `variable.update` keeps them, each part trimmed. None when it is already
/// there, when `onto` is `g` or inside it, when an inherited variable (named in the collection it
/// extends) would move, or when a new name would be too long, out of its subgroup, or the same as
/// another's.
fn group_drop(members: &[&Variable], g: &str, onto: &str) -> Option<(String, Vec<(String, String)>)> {
    if onto == g || onto.starts_with(&format!("{g}/")) || group_of(g) == onto {
        return None;
    }
    // As the names are kept: ` b ` and `b` are then one place, whose groups the name must not join.
    let path = |n: &str| tidy_name(&format!("{onto}/{n}"));
    let leaf = tidy_name(g.rsplit('/').next().unwrap_or(g));
    if leaf.is_empty() || path(&leaf) == g {
        return None;
    }
    let leaf = unique(&leaf, |n| {
        [format!("{onto}/{n}"), path(n)].iter().any(|full| {
            let inside = format!("{full}/");
            members.iter().any(|v| v.name == *full || v.name.starts_with(&inside))
        })
    });
    let to = path(&leaf);
    let prefix = format!("{g}/");
    let mut moved: Vec<(&Variable, &str)> = members.iter().filter_map(|v| Some((*v, v.name.strip_prefix(&prefix)?))).collect();
    if moved.is_empty() || moved.iter().any(|(v, _)| v.extends.is_some()) {
        return None;
    }
    moved.sort_by_key(|(_, rest)| std::cmp::Reverse(rest.len()));
    let mut moves: Vec<(String, String)> = Vec::new();
    for (v, rest) in moved {
        let name = tidy_name(&format!("{to}/{rest}"));
        // Each variable stays in its subgroup, as `variable.update` keeps the name (each part
        // trimmed): `A/g/sub/` moved onto `B` would be `B/g/sub`, in `B/g` and out of `sub`.
        if group_of(&name) != tidy_name(&format!("{to}/{}", group_of(rest))) || too_long(&name) {
            return None;
        }
        moves.push((v.id.clone(), name));
    }
    let distinct = moves.iter().map(|(_, name)| name).collect::<std::collections::HashSet<_>>().len() == moves.len();
    distinct.then_some((to, moves))
}

/// Whether `name` is longer than a variable's name can be: `variable.update` would cut it, so a
/// drop refuses it instead.
fn too_long(name: &str) -> bool {
    name.chars().count() > figcraft_engine::cmd::variables::NAME_MAX
}

/// Rename group `g` of a collection (its variables `members`) to `new` (see [`group_renames`]):
/// every variable under it moves along, in one undo step. Its new path; None when nothing changed.
fn rename_group(app: &mut FigApp, members: &[&Variable], g: &str, new: &str, st: &mut Editor) -> Option<String> {
    let (renamed, moves) = group_renames(members, g, new)?;
    let steps: Vec<serde_json::Value> =
        moves.iter().map(|(id, name)| json!({"command": "variable.update", "params": {"variable": id, "name": name}})).collect();
    let prefix = format!("{g}/");
    app.run("command.batch", json!({"label": "Rename group", "commands": steps}))?;
    if st.group.as_deref().is_some_and(|s| s == g || s.starts_with(&prefix)) {
        st.group = st.group.as_ref().map(|s| format!("{renamed}{}", &s[g.len()..]));
    }
    Some(renamed)
}

/// Copy group `g` (its variables `members`, every mode, scope and setting) as the group named
/// after it plus " 2" (the next free number among the collection's groups `list`), in one undo
/// step. Each copy is `variable.duplicate` then a rename; an alias keeps pointing at its target.
fn duplicate_group(app: &mut FigApp, members: &[&Variable], list: &[String], g: &str) {
    let (parent, leaf) = g.rsplit_once('/').map_or(("", g), |(p, l)| (p, l));
    let leaf = unique(leaf, |n| {
        let full = if parent.is_empty() { n.to_string() } else { format!("{parent}/{n}") };
        full == g || list.contains(&full) || members.iter().any(|v| v.name.starts_with(&format!("{full}/")))
    });
    let copy = if parent.is_empty() { leaf } else { format!("{parent}/{leaf}") };
    let prefix = format!("{g}/");
    let mut steps: Vec<serde_json::Value> = Vec::new();
    for (k, v) in members.iter().filter(|v| v.name.starts_with(&prefix)).enumerate() {
        let tag = format!("copy{k}");
        steps.push(json!({"command": "variable.duplicate", "params": {"variable": v.id}, "as": tag}));
        steps.push(
            json!({"command": "variable.update", "params": {"variable": {"$ref": tag}, "name": format!("{copy}/{}", &v.name[prefix.len()..])}}),
        );
    }
    app.run("command.batch", json!({"label": "Duplicate group", "commands": steps}));
}

/// Sort by name, A to Z and Z to A, menu items running `cmd` (`variable.sort` on the variables
/// `scope` names, or `variable.sortCollections`).
fn sort_items(app: &mut FigApp, ui: &mut Ui, cmd: &str, scope: Value) {
    for (label, descending) in [(tr_noop("Sort A to Z"), false), (tr_noop("Sort Z to A"), true)] {
        if menu_item(ui, tr(label), "") {
            let mut p = scope.clone();
            p["descending"] = json!(descending);
            app.run(cmd, p);
            ui.close();
        }
    }
}

/// The `variable.move` params that move `v` one row up (or `down`) past its neighbour among the
/// table's rows of its group; None at the group's end, or while the table is sorted (its rows
/// aren't the stored order then).
fn step_move(view: &View, coll: &Collection, st: &Editor, v: &Variable, down: bool) -> Option<Value> {
    if st.sort.is_some() {
        return None;
    }
    let g = group_of(&v.name);
    let rows: Vec<&String> = st.order.iter().filter(|id| view.vars.get_by_id(id).is_some_and(|x| group_of(&x.name) == g)).collect();
    let i = rows.iter().position(|id| **id == v.id)?;
    if !down {
        return Some(json!({"variables": [v.id], "before": rows.get(i.checked_sub(1)?)?}));
    }
    let next = rows.get(i + 1)?;
    // Right after the next row: before what follows it in the collection, else last.
    let all: Vec<&Variable> = view.in_collection(&coll.id).collect();
    let after = all.iter().position(|x| x.id == **next).and_then(|k| all.get(k + 1)).map(|x| &x.id);
    Some(json!({"variables": [v.id], "before": after}))
}

/// The sort dropdown beside the search field: the stored order, by name or by a mode's values,
/// then which way round.
fn sort_menu(ui: &mut Ui, coll: &Collection, st: &mut Editor) {
    let by = |sort: Option<&Sort>| match sort {
        None => tr("Custom order"),
        Some(Sort { mode: None, .. }) => tr("Name"),
        Some(Sort { mode: Some(m), .. }) => coll.modes.iter().find(|x| &x.id == m).map_or("", |x| x.name.as_str()),
    };
    let label = by(st.sort.as_ref()).to_string();
    let resp = widgets::dropdown(ui, &label, ui.available_width(), None).on_hover_text(tr("Sort variables"));
    crate::right::menu_popup(&resp).show(|ui| {
        let keys = [None, Some(None)].into_iter().chain(coll.modes.iter().map(|m| Some(Some(m.id.as_str()))));
        for key in keys {
            let sort = key.map(|mode| Sort { mode: mode.map(str::to_string), descending: false });
            let on = st.sort.as_ref().map(|s| s.mode.as_deref()) == key;
            if crate::right::menu_check(ui, on, by(sort.as_ref()), "") {
                // Keep the direction when only the column changes.
                st.sort = sort.map(|s| Sort { descending: st.sort.as_ref().is_some_and(|o| o.descending), ..s });
                ui.close();
            }
        }
        let Some(sort) = st.sort.clone() else { return };
        ui.rule();
        let (up, down) = if sort.mode.is_none() { (tr("A to Z"), tr("Z to A")) } else { (tr("Ascending"), tr("Descending")) };
        for (descending, label) in [(false, up), (true, down)] {
            if crate::right::menu_check(ui, sort.descending == descending, label, "") {
                st.sort = Some(Sort { descending, ..sort.clone() });
                ui.close();
            }
        }
    });
}

/// The values a sort by `mode` of `coll` orders rows by (variable id → its value there, resolved),
/// kept while the document they were read from is unchanged.
#[derive(Clone)]
struct SortKeys {
    /// Weak, so it doesn't keep the document alive; an edit moves the document (copy on write), so
    /// a changed one never has this address.
    doc: Weak<Document>,
    coll: String,
    mode: String,
    keys: HashMap<String, Option<VariableValue>>,
}

/// The keys of a sort by `mode` of `coll` in `doc` (`vars`, its variables or a library's): those
/// in `cache` when they were read from this document, else read now and kept there. Resolving
/// looks each reference up by id, so doing it for every row on every frame would grow quadratic.
fn sort_keys<'c>(
    cache: &'c mut Option<SortKeys>,
    doc: &Arc<Document>,
    vars: &Variables,
    coll: &Collection,
    mode: &str,
) -> &'c HashMap<String, Option<VariableValue>> {
    let kept = cache.take().filter(|k| std::ptr::eq(k.doc.as_ptr(), Arc::as_ptr(doc)) && k.coll == coll.id && k.mode == mode);
    let keys = kept.unwrap_or_else(|| {
        let modes = BTreeMap::from([(coll.id.clone(), mode.to_string())]);
        let keys = vars.variables.iter().filter(|v| v.collection == coll.id).map(|v| (v.id.clone(), vars.resolve(&v.id, &modes))).collect();
        SortKeys { doc: Arc::downgrade(doc), coll: coll.id.clone(), mode: mode.to_string(), keys }
    });
    &cache.insert(keys).keys
}

/// Order the table's rows `list` by `sort`, within their groups; the stored order within each
/// group when None. `keys` are the values a sort by a mode orders by ([`sort_keys`]).
fn sort_rows(list: &mut [&Variable], sort: Option<&Sort>, keys: &HashMap<String, Option<VariableValue>>) {
    let flip = |o: Ordering| if sort.is_some_and(|s| s.descending) { o.reverse() } else { o };
    match sort.map(|s| s.mode.is_some()) {
        None => list.sort_by(|a, b| group_of(&a.name).cmp(group_of(&b.name))),
        Some(false) => list.sort_by(|a, b| {
            let leaf = |v: &Variable| v.name.rsplit('/').next().unwrap_or_default().to_string();
            flip(natural_cmp(group_of(&a.name), group_of(&b.name)).then_with(|| natural_cmp(&leaf(a), &leaf(b))))
        }),
        Some(true) => {
            let key = |v: &Variable| keys.get(&v.id).and_then(Option::as_ref);
            list.sort_by(|a, b| group_of(&a.name).cmp(group_of(&b.name)).then_with(|| flip(value_cmp(key(a), key(b)))));
        }
    }
}

/// How two values (resolved, in one mode) order: by type as the create menu lists them, then
/// numbers by value, text by name order (50 before 100), false before true and colours by hex code;
/// a value that doesn't resolve comes after the rest (before them Z to A).
fn value_cmp(a: Option<&VariableValue>, b: Option<&VariableValue>) -> Ordering {
    let rank = |v: Option<&VariableValue>| match v {
        Some(VariableValue::Color(_)) => 0,
        Some(VariableValue::Number(_)) => 1,
        Some(VariableValue::String(_)) => 2,
        Some(VariableValue::Boolean(_)) => 3,
        _ => 4,
    };
    match (a, b) {
        (Some(VariableValue::Number(x)), Some(VariableValue::Number(y))) => x.total_cmp(y),
        (Some(VariableValue::String(x)), Some(VariableValue::String(y))) => natural_cmp(x, y),
        (Some(VariableValue::Boolean(x)), Some(VariableValue::Boolean(y))) => x.cmp(y),
        (Some(VariableValue::Color(x)), Some(VariableValue::Color(y))) => x.to_hex().cmp(&y.to_hex()),
        _ => rank(a).cmp(&rank(b)),
    }
}

fn create_collection(app: &mut FigApp, vars: &Variables, st: &mut Editor) {
    let name = unique("Collection", |n| vars.collections.iter().any(|c| c.name == n));
    if let Some(id) =
        app.run("variable.createCollection", json!({"name": name, "modes": ["Mode 1"]})).and_then(|r| r["id"].as_str().map(str::to_string))
    {
        st.library = None;
        st.collection = Some(id.clone());
        st.group = None;
        start_rename(st, Rename::Collection(id));
    }
}

/// The group part of a variable name ("space/md" → "space"; "" when ungrouped).
fn group_of(name: &str) -> &str {
    name.rsplit_once('/').map(|(g, _)| g).unwrap_or("")
}

/// Draw the variables table for the selected collection: search, library/extended notes,
/// grouped rows, mode columns and the create-variable row when editable.
fn table(app: &mut FigApp, ui: &mut Ui, view: &View, st: &mut Editor) {
    let t = Tokens::get(ui.ctx());
    // A sidebar click this frame picked another source: shown next frame.
    if !view.is(st.library.as_deref()) {
        ui.ctx().request_repaint();
        return;
    }
    let Some(coll) = st.collection.as_deref().and_then(|c| view.collection(c)) else {
        ui.add_space(24.0);
        ui.horizontal(|ui| {
            ui.add_space(24.0);
            ui.vertical(|ui| {
                widgets::label(
                    ui,
                    tr("Variables store reusable values (colours, numbers, strings, booleans) with modes such as Light and Dark."),
                    t.text_secondary,
                );
                ui.add_space(12.0);
                if widgets::button(ui, tr("Create collection"), true, true).clicked() {
                    create_collection(app, view.vars, st);
                }
            });
        });
        return;
    };
    // Search.
    let (sr, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
    let create_w =
        if view.editable() { ui.painter().layout_no_wrap(tr("+ Create variable").to_string(), regular(11.0), t.text).size().x + 24.0 } else { 0.0 };
    let (field_w, top_create) = header_widths(sr.width(), create_w);
    let field = Rect::from_min_size(pos2(sr.min.x + 16.0, sr.center().y - 12.0), vec2(field_w, 24.0));
    widgets::search_box(ui, field, Id::unique("variables_search"), &mut st.query, tr("Search"));
    let menu = Rect::from_min_size(pos2(field.max.x + 8.0, field.min.y), vec2(120.0, field.height()));
    sort_menu(&mut ui.new_child(UiBuilder::new().max_rect(menu)), coll, st);
    let note = Rect::from_min_max(pos2(menu.max.x + 16.0, sr.min.y + 8.0), pos2(sr.max.x - 16.0, sr.max.y - 8.0));
    let mut bar = ui.new_child(UiBuilder::new().max_rect(note).layout(egui::Layout::right_to_left(egui::Align::Center)));
    if view.editable() && top_create {
        create_button(app, &mut bar, view, coll, st);
        bar.add_space(8.0);
    }
    let text = match (view.library, coll.extends.as_deref().and_then(|p| view.vars.collection_by_id(p))) {
        (Some((lib, name)), _) => {
            let tip = tr("A collection of this file with these modes and variables: override their values per mode and add variables of its own");
            if widgets::button(&mut bar, tr("Extend collection"), false, true).on_hover_text(tip).clicked() {
                extend(app, Some(lib), &coll.id, st);
            }
            bar.add_space(8.0);
            Some(trf("From the library \"{name}\": read-only", &[("name", &name)]))
        }
        (None, Some(parent)) => Some(trf("Extends \"{name}\": overridden values are marked", &[("name", &parent.name)])),
        _ => None,
    };
    if let Some(text) = text {
        bar.add(crate::controls::Caption::new(egui::RichText::new(text).font(regular(11.0)).color(t.text_secondary)).truncate());
    }
    let q = st.query.trim().to_lowercase();
    let in_group = |v: &Variable| st.group.as_ref().is_none_or(|g| v.name.starts_with(&format!("{g}/")));
    let mut list: Vec<&Variable> =
        view.in_collection(&coll.id).filter(|v| in_group(v) && (q.is_empty() || v.name.to_lowercase().contains(&q))).collect();
    // A sort by a mode another collection has (picked there) falls back to the stored order.
    st.sort = st.sort.take().filter(|s| s.mode.as_ref().is_none_or(|m| coll.modes.iter().any(|x| &x.id == m)));
    match st.sort.as_ref().and_then(|s| s.mode.clone()) {
        Some(mode) => sort_rows(&mut list, st.sort.as_ref(), sort_keys(&mut st.sort_keys, view.doc, view.vars, coll, &mode)),
        None => sort_rows(&mut list, st.sort.as_ref(), &HashMap::new()),
    }
    st.order = list.iter().map(|v| v.id.clone()).collect();
    let order = st.order.clone();
    st.selected.retain(|id| order.contains(id));
    // Searching or sorting ends a drag, and so does a drag whose release the table never saw.
    // (`keys` ends one on Escape, `show` one whose document left the window.)
    if !st.drag.is_empty() && (!can_drag(view, st) || ui.input(|i| !(i.pointer.primary_down() || i.pointer.primary_released()))) {
        st.drag.clear();
    }
    // Escape clears the selection (unless a field has the keyboard, or a row's menu is open).
    if !st.selected.is_empty()
        && st.rename.is_none()
        && !crate::a11y::field_focused(ui.ctx())
        && !egui::Popup::is_any_open(ui.ctx())
        && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
    {
        st.selected.clear();
    }
    // Alt+Up / Alt+Down move the one selected variable past its neighbour in its group (with a row
    // focused, that row's: see `var_row`).
    if let [id] = st.selected.as_slice()
        && view.editable()
        && st.rename.is_none()
        && !crate::a11y::field_focused(ui.ctx())
        && let Some(v) = view.vars.get_by_id(id)
        && let Some(down) = take_step(ui)
        && let Some(p) = step_move(view, coll, st, v, down)
    {
        app.run("variable.move", p);
    }
    let width = (NAME_W + coll.modes.len() as f32 * MODE_W + 40.0).max(ui.available_width());
    egui::ScrollArea::both().id_salt("vars_table").auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        header_row(app, ui, view, coll, st, width);
        let mut group: Option<&str> = None;
        let mut rows: Vec<(&Variable, Rect)> = Vec::with_capacity(list.len());
        for v in &list {
            let g = group_of(&v.name);
            if group != Some(g) {
                group = Some(g);
                if !g.is_empty() {
                    let (r, _) = ui.allocate_exact_size(vec2(width, 28.0), Sense::hover());
                    ui.painter().text(pos2(r.min.x + 16.0, r.center().y + 2.0), Align2::LEFT_CENTER, g, semibold(11.0), t.text_secondary);
                }
            }
            rows.push((v, var_row(app, ui, view, coll, v, st, width)));
        }
        if list.is_empty() && !q.is_empty() {
            let (r, _) = ui.allocate_exact_size(vec2(width, ROW_H), Sense::hover());
            ui.painter().text(pos2(r.min.x + 16.0, r.center().y), Align2::LEFT_CENTER, tr("No matching variables"), regular(11.0), t.text_secondary);
        }
        if view.editable() {
            create_row(app, ui, view, coll, st);
            // A click on the empty space below the rows clears the selection.
            let (_, empty) = ui.allocate_exact_size(vec2(width, ui.available_height().max(24.0)), Sense::click());
            if empty.clicked() {
                st.selected.clear();
            }
        }
        if !st.drag.is_empty() {
            drag_rows(app, ui, view, coll, &rows, st);
        }
    });
}

/// Whether the table's rows can be dragged: this file's variables in their stored order (not
/// searched or sorted, when the rows shown aren't that order).
fn can_drag(view: &View, st: &Editor) -> bool {
    view.editable() && st.query.trim().is_empty() && st.sort.is_none()
}

/// While rows are dragged: a line where they'd land and what the pointer carries; a release there
/// moves them, as one undo step. Over a row's upper half they go before it, over its lower half
/// after it, either way into its group.
fn drag_rows(app: &mut FigApp, ui: &mut Ui, view: &View, coll: &Collection, rows: &[(&Variable, Rect)], st: &mut Editor) {
    let (pos, released) = ui.input(|i| (i.pointer.latest_pos(), i.pointer.primary_released()));
    let clip = ui.clip_rect();
    // Only where the table shows: not through a window opened over it during the drag.
    let over = pos.filter(|p| clip.contains(*p) && ui.ctx().layer_id_at(*p) == Some(ui.layer_id())).and_then(|p| {
        let (v, r) = rows.iter().find(|(_, r)| r.x_range().contains(p.x) && (r.min.y..r.max.y).contains(&p.y))?;
        Some((*v, *r, p.y >= r.center().y))
    });
    let plan = over.and_then(|(v, _, after)| drop_plan(view.vars, coll, &st.drag, group_of(&v.name), Some((v, after))));
    if let (Some((_, r, after)), Some(_)) = (over, &plan) {
        let y = if after { r.max.y } else { r.min.y };
        // The first and last rows' lines stay inside the table's view.
        let y = y.clamp(clip.min.y + 1.0, (clip.max.y - 1.0).max(clip.min.y + 1.0));
        widgets::insertion_line(ui.painter(), r.min.x.max(clip.min.x), r.max.x.min(clip.max.x), y);
    }
    if let Some(p) = pos {
        let label = match st.drag.as_slice() {
            [id] => view.vars.get_by_id(id).map(|v| v.name.rsplit('/').next().unwrap_or(&v.name).to_string()).unwrap_or_default(),
            ids => trn("{n} variables", ids.len(), &[]),
        };
        let galley = ui.painter().layout_no_wrap(label, regular(11.0), Tokens::get(ui.ctx()).text);
        widgets::drag_ghost(ui.ctx(), p, galley);
    }
    if released {
        st.drag.clear();
        if let Some(steps) = plan {
            app.run("command.batch", json!({"label": "Move variables", "commands": steps}));
        }
    }
}

/// The commands that put the variables `ids` of `coll` in group `g` ("" = the top level), before
/// variable `at` (or `after` it) when one is given, else where they are: a rename for each one that
/// comes from another group, keeping the last part of its name (a name taken there gets the next
/// free number), then the move, which keeps their stored order. None when nothing the table shows
/// would change, when an inherited variable (named in the collection it extends) would change
/// group, or when a new name, as `variable.update` keeps it (each part trimmed), would be too long
/// or not in the group.
fn drop_plan(vars: &Variables, coll: &Collection, ids: &[String], g: &str, at: Option<(&Variable, bool)>) -> Option<Vec<Value>> {
    let stored: Vec<&Variable> = vars.variables.iter().filter(|v| v.collection == coll.id).collect();
    let moved = |v: &Variable| ids.contains(&v.id);
    let carried: Vec<&str> = stored.iter().filter(|v| moved(v)).map(|v| v.id.as_str()).collect();
    if carried.is_empty() {
        return None;
    }
    // Before the first variable that stays, from the row's place (or the one after it) on.
    let from = match at {
        Some((at, after)) => Some(stored.iter().position(|v| v.id == at.id)? + usize::from(after)),
        None => None,
    };
    let before = from.and_then(|k| stored.get(k..).unwrap_or_default().iter().find(|v| !moved(v)).map(|v| v.id.as_str()));
    let mut taken: Vec<String> = stored.iter().filter(|v| !moved(v) || group_of(&v.name) == g).map(|v| v.name.clone()).collect();
    let mut steps = Vec::new();
    for v in stored.iter().filter(|v| moved(v) && group_of(&v.name) != g) {
        if v.extends.is_some() {
            return None;
        }
        let leaf = v.name.rsplit('/').next().unwrap_or(&v.name);
        // Checked as the engine will keep it, so a free number is found for a name taken there.
        let base = tidy_name(&if g.is_empty() { leaf.to_string() } else { format!("{g}/{leaf}") });
        if base.is_empty() || group_of(&base) != g {
            return None;
        }
        let name = unique(&base, |n| taken.iter().any(|t| t == n));
        if too_long(&name) {
            return None;
        }
        steps.push(json!({"command": "variable.update", "params": {"variable": v.id, "name": name}}));
        taken.push(name);
    }
    let now: Vec<&str> = stored.iter().map(|v| v.id.as_str()).collect();
    let mut then: Vec<&str> = stored.iter().filter(|v| !moved(v)).map(|v| v.id.as_str()).collect();
    let k = before.and_then(|b| then.iter().position(|x| *x == b)).unwrap_or(then.len());
    then.splice(k..k, carried.iter().copied());
    // The table lists each group's variables in stored order. A drop that renames nothing and
    // keeps the group's order changes nothing shown: it would only reorder the stored list, unseen,
    // and add an undo step.
    // (A set, as this runs on every frame of a drag over the table.)
    let shown: std::collections::HashSet<&str> = stored.iter().filter(|v| moved(v) || group_of(&v.name) == g).map(|v| v.id.as_str()).collect();
    let in_group = |order: &[&str]| -> Vec<String> { order.iter().filter(|id| shown.contains(*id)).map(|id| id.to_string()).collect() };
    if from.is_some() && then != now && (!steps.is_empty() || in_group(&then) != in_group(&now)) {
        steps.push(json!({"command": "variable.move", "params": {"variables": carried, "before": before}}));
    }
    (!steps.is_empty()).then_some(steps)
}

/// A new group for the variables `picked` (in table order) of `coll`, made in the group of the first
/// one: its path, the first free of "New group", "New group 2"…, and the commands that put them in
/// it (see [`drop_plan`]), where the stored list has them. None when one can't go there.
fn new_group(vars: &Variables, coll: &Collection, picked: &[&Variable]) -> Option<(String, Vec<Value>)> {
    let parent = tidy_name(group_of(&picked.first()?.name));
    let path = |n: &str| if parent.is_empty() { n.to_string() } else { format!("{parent}/{n}") };
    let names: Vec<String> = vars.variables.iter().filter(|v| v.collection == coll.id).map(|v| tidy_name(&v.name)).collect();
    // The English name is document content, as a new variable's is.
    let group = path(&unique("New group", |n| {
        let full = path(n);
        names.iter().any(|x| x.strip_prefix(&full).is_some_and(|rest| rest.is_empty() || rest.starts_with('/')))
    }));
    let ids: Vec<String> = picked.iter().map(|v| v.id.clone()).collect();
    let steps = drop_plan(vars, coll, &ids, &group, None)?;
    Some((group, steps))
}

/// Draw a collection's mode header row with an import-into-mode action when the collection is of
/// this file, rename, duplicate, reorder and delete actions and an add-mode button when it is
/// editable and not extended.
fn header_row(app: &mut FigApp, ui: &mut Ui, view: &View, coll: &Collection, st: &mut Editor, width: f32) {
    let t = Tokens::get(ui.ctx());
    // An extended collection has the modes of the one it extends.
    let editable = view.editable() && coll.extends.is_none();
    let (r, _) = ui.allocate_exact_size(vec2(width, 32.0), Sense::hover());
    // A header click sorts by its column (again: the other way round).
    let sorted = |st: &Editor, mode: Option<&str>| st.sort.as_ref().filter(|s| s.mode.as_deref() == mode).map(|s| s.descending);
    let name_cell = Rect::from_min_max(pos2(r.min.x + 8.0, r.min.y + 4.0), pos2(r.min.x + NAME_W - 8.0, r.max.y - 4.0));
    if widgets::sort_header(ui, name_cell, Id::unique("vars_sort_name"), tr("Name"), 8.0, sorted(st, None)).clicked() {
        st.sort = Some(Sort::clicked(st.sort.as_ref(), None));
    }
    for (i, m) in coll.modes.iter().enumerate() {
        let x = r.min.x + NAME_W + i as f32 * MODE_W;
        let cell = Rect::from_min_max(pos2(x + 4.0, r.min.y + 4.0), pos2(x + MODE_W - 8.0, r.max.y - 4.0));
        let target = Rename::Mode(coll.id.clone(), m.id.clone());
        if editable && st.rename.as_ref() == Some(&target) {
            if let Some(name) = rename_field(ui, st, &target, &m.name, cell.shrink2(vec2(4.0, 2.0)), regular(11.0)) {
                app.run("variable.renameMode", json!({"collection": coll.id, "mode": m.id, "name": name}));
            }
            continue;
        }
        let resp = widgets::sort_header(ui, cell, Id::unique(("vars_mode", &m.id)), &m.name, 4.0, sorted(st, Some(&m.id)));
        if editable && resp.double_clicked() {
            st.sort = st.sort_before.take();
            start_rename(st, target.clone());
        } else if resp.clicked() {
            st.sort_before = st.sort.clone();
            st.sort = Some(Sort::clicked(st.sort.as_ref(), Some(&m.id)));
        }
        if !view.editable() {
            continue;
        }
        restore_row_focus(ui, &resp, cell, st);
        let closed = crate::right::row_menu(&resp, cell, |ui| {
            // Extended collections too: values that differ from the inherited ones become overrides.
            if menu_item(ui, tr("Import into this mode…"), "") {
                import_dialog(app, Some((coll.id.clone(), m.id.clone())));
                ui.close();
            }
            if !editable {
                return;
            }
            if menu_item(ui, tr("Rename mode"), "") {
                start_rename(st, target.clone());
                ui.close();
            }
            if menu_item(ui, tr("Duplicate mode"), "") {
                let name = unique(&format!("{} copy", m.name), |n| coll.modes.iter().any(|x| x.name == n));
                let made = app.run("variable.addMode", json!({"collection": coll.id, "name": name, "from": m.id}));
                if let Some(id) = made.and_then(|r| r["id"].as_str().map(str::to_string)) {
                    start_rename(st, Rename::Mode(coll.id.clone(), id));
                }
                ui.close();
            }
            // The default mode is the first column: moving a column changes it.
            let last = coll.modes.len() - 1;
            for (show, label, to) in [
                (i > 0, tr_noop("Set as default"), 0),
                (i > 0, tr_noop("Move column left"), i.saturating_sub(1)),
                (i < last, tr_noop("Move column right"), i + 1),
            ] {
                if show && menu_item(ui, tr(label), "") {
                    app.run("variable.moveMode", json!({"collection": coll.id, "mode": m.id, "to": to}));
                    ui.close();
                }
            }
            if coll.modes.len() > 1 && menu_item(ui, tr("Delete mode"), "") {
                app.run("variable.removeMode", json!({"collection": coll.id, "mode": m.id}));
                ui.close();
            }
        });
        if closed {
            st.give_back(resp.id);
        }
    }
    let x = r.min.x + NAME_W + coll.modes.len() as f32 * MODE_W;
    if editable
        && widgets::icon_button_at(
            ui,
            Id::unique("vars_add_mode"),
            Rect::from_center_size(pos2(x + 14.0, r.center().y), vec2(24.0, 24.0)),
            Icon::Plus,
            tr("Add mode"),
        )
    {
        let name = unique("Mode", |n| coll.modes.iter().any(|m| m.name == n));
        if let Some(id) = app.run("variable.addMode", json!({"collection": coll.id, "name": name})).and_then(|r| r["id"].as_str().map(str::to_string))
        {
            start_rename(st, Rename::Mode(coll.id.clone(), id));
        }
    }
    ui.painter().line_segment([r.left_bottom(), r.right_bottom()], Stroke::new(1.0, t.border));
}

/// One variable's row; its area, which a drag of the rows drops on.
fn var_row(app: &mut FigApp, ui: &mut Ui, view: &View, coll: &Collection, v: &Variable, st: &mut Editor, width: f32) -> Rect {
    let t = Tokens::get(ui.ctx());
    let editable = view.editable();
    // A row drags from anywhere the value cells leave free.
    let sense = if can_drag(view, st) { Sense::click_and_drag() } else { Sense::click() };
    let (r, _) = ui.allocate_exact_size(vec2(width, ROW_H), Sense::hover());
    let resp = ui.interact(r, variable_id(view, v), sense);
    let selected = editable && st.selected.contains(&v.id);
    if selected && std::mem::take(&mut st.reveal) {
        ui.scroll_to_rect(r, Some(egui::Align::Center));
    }
    // The row's painted background, which its markers are drawn on.
    let ground = if selected {
        t.selected_row
    } else if resp.hovered() || (editable && st.details.as_deref() == Some(v.id.as_str())) {
        t.hover
    } else {
        t.panel
    };
    if ground != t.panel {
        ui.painter().rect_filled(r, CornerRadius::ZERO, ground);
    }
    kind_glyph(ui, view.vars, v, coll, Rect::from_center_size(pos2(r.min.x + 24.0, r.center().y), vec2(14.0, 14.0)));
    let name_r = Rect::from_min_max(pos2(r.min.x + 40.0, r.min.y + 8.0), pos2(r.min.x + NAME_W - 8.0, r.max.y - 8.0));
    let target = Rename::Variable(v.id.clone());
    // An inherited variable is named (and deleted) in the collection it extends.
    let inherited = v.extends.is_some();
    if editable && st.rename.as_ref() == Some(&target) {
        // The row shows the name's last part: the field edits that and keeps the group. A name of
        // slashes and spaces alone is ignored, as the group would swallow it and drop the variable.
        let (group, short) = v.name.rsplit_once('/').unwrap_or(("", &v.name));
        // A new variable sorts among the rows (ungrouped ones first), maybe far from the button used.
        // The name field, not the whole row: a row of many modes is wider than the table, and a
        // rect spanning both edges isn't scrolled to sideways.
        if st.rename_start {
            ui.scroll_to_rect(name_r, None);
        }
        if let Some(typed) = rename_field(ui, st, &target, short, name_r, regular(11.0)).filter(|n| n.split('/').any(|p| !p.trim().is_empty())) {
            let name = if group.is_empty() { typed } else { format!("{group}/{typed}") };
            app.run("variable.update", json!({"variable": v.id, "name": name}));
        }
    } else {
        // Grouped names show their last part under the group's header.
        let short = v.name.rsplit('/').next().unwrap_or(&v.name);
        ui.painter().with_clip_rect(name_r).text(name_r.left_center(), Align2::LEFT_CENTER, short, regular(11.0), t.text);
    }
    for (i, m) in coll.modes.iter().enumerate() {
        let x = r.min.x + NAME_W + i as f32 * MODE_W;
        let cell = Rect::from_min_max(pos2(x + 4.0, r.center().y - 12.0), pos2(x + MODE_W - 8.0, r.center().y + 12.0));
        value_cell(app, ui, view, v, coll, &m.id, (cell, ground), st);
    }
    // Before the menu, as the other rows do: after a delete from it, this row is gone when the
    // focus it asks for is due.
    focus_row(ui, &resp, r, (v.name.rsplit('/').next().unwrap_or(&v.name), &v.name), selected, st);
    if editable {
        // A drag (with the primary button) carries the selection when the row is part of a
        // selection of several, else the row alone, which it selects.
        if resp.drag_started_by(egui::PointerButton::Primary)
            && let Ok(ds) = app.session.ds()
        {
            st.drag_doc = ds.uid;
            st.drag = if st.selected.len() > 1 && st.selected.contains(&v.id) {
                st.order.iter().filter(|id| st.selected.contains(id)).cloned().collect()
            } else {
                st.selected = vec![v.id.clone()];
                st.anchor = Some(v.id.clone());
                vec![v.id.clone()]
            };
        }
        if resp.clicked() {
            let m = ui.input(|i| i.modifiers);
            select_clicked(st, &v.id, m);
        }
        if !inherited && resp.double_clicked() && ui.input(|i| i.pointer.interact_pos()).is_some_and(|p| p.x < name_r.max.x) {
            start_rename(st, target.clone());
        }
        if resp.has_focus()
            && bulk_ids(view, st, v).is_none()
            && let Some(down) = take_step(ui)
            && let Some(p) = step_move(view, coll, st, v, down)
        {
            app.run("variable.move", p);
            st.focus = Some(resp.id);
        }
        let closed = crate::right::row_menu(&resp, r, |ui| {
            if let Some(vars) = bulk_ids(view, st, v) {
                bulk_menu(app, ui, view, coll, &vars, st);
                return;
            }
            if menu_item(ui, tr("Edit variable"), "") {
                st.details = Some(v.id.clone());
                ui.close();
            }
            if !inherited && menu_item(ui, tr("Rename"), "") {
                start_rename(st, target.clone());
                ui.close();
            }
            if !v.overrides.is_empty() && menu_item(ui, tr("Reset overrides"), "") {
                app.run("variable.resetOverride", json!({"variable": v.id}));
                ui.close();
            }
            copy_item(app, ui, || if st.selected.contains(&v.id) { copy_selection(st) } else { vec![v.id.clone()] });
            if menu_item(ui, tr("Duplicate"), "") {
                app.run("variable.duplicate", json!({"variable": v.id}));
                ui.close();
            }
            move_items(app, ui, "variable.move", |down| step_move(view, coll, st, v, down));
            new_group_item(app, ui, view, coll, &[v], st);
            if !inherited && menu_item(ui, tr("Delete variable"), "") {
                app.run("variable.delete", json!({"variable": v.id}));
                ui.close();
            }
        });
        if closed {
            st.give_back(resp.id);
        }
    }
    ui.painter().line_segment([r.left_bottom(), r.right_bottom()], Stroke::new(1.0, t.border));
    r
}

/// The type marker before a variable's name: its colour (default mode), or a type glyph.
fn kind_glyph(ui: &Ui, vars: &Variables, v: &Variable, coll: &Collection, rect: Rect) {
    let t = Tokens::get(ui.ctx());
    let p = ui.painter();
    match v.kind {
        VariableType::Color => {
            let modes = coll.modes.first().map(|m| [(coll.id.clone(), m.id.clone())].into_iter().collect()).unwrap_or_default();
            if let Some(VariableValue::Color(c)) = vars.resolve(&v.id, &modes) {
                widgets::paint_swatch(p, rect, &figcraft_color::Paint::solid(c));
            }
        }
        VariableType::Number => {
            p.text(rect.center(), Align2::CENTER_CENTER, "#", semibold(12.0), t.icon_secondary);
        }
        VariableType::String => icons::paint(p, rect, Icon::Text, t.icon_secondary),
        VariableType::Boolean => {
            let track = Rect::from_center_size(rect.center(), vec2(14.0, 8.0));
            p.rect_stroke(track, CornerRadius::same(4), Stroke::new(1.2, t.icon_secondary), StrokeKind::Inside);
            p.circle_filled(pos2(track.max.x - 4.0, track.center().y), 2.0, t.icon_secondary);
        }
        VariableType::Easing => {
            let curve = Rect::from_center_size(rect.center(), vec2(12.0, 10.0));
            crate::panels::proto_panel::curve(p, curve, figcraft_doc::proto::Easing::EaseInOut, t.icon_secondary, None);
        }
    }
}

/// The button that replaces the reference or calculation in `mode` with the value it shows now.
/// Always registered for keyboard navigation while editable; paints when `show` is true (row
/// hovered or sibling field focused) or while the button itself is hovered or focused.
fn detach(
    app: &mut FigApp,
    ui: &mut Ui,
    view: &View,
    (v, coll, mode): (&Variable, &Collection, &str),
    (key, at): (Id, Rect),
    label: &str,
    show: bool,
) {
    let t = Tokens::get(ui.ctx());
    let resp = ui.interact(at, key, Sense::click()).tip(label);
    if show || resp.hovered() || resp.has_focus() {
        if resp.hovered() {
            ui.painter().rect_filled(at, CornerRadius::same(5), t.hover);
        }
        if resp.has_focus() {
            crate::a11y::own_focus(&resp);
            ui.painter().rect_stroke(at, CornerRadius::same(5), Stroke::new(2.0, t.focus), StrokeKind::Inside);
        }
        icons::paint(ui.painter(), widgets::icon_glyph_rect(at), Icon::Detach, t.icon);
    }
    if resp.clicked() {
        let modes = [(coll.id.clone(), mode.to_string())].into_iter().collect();
        if let Some(resolved) = view.vars.resolve(&v.id, &modes) {
            set(app, v, mode, crate::panels::proto_panel::value_json(&resolved));
        }
    }
}

fn set(app: &mut FigApp, v: &Variable, mode: &str, value: Value) {
    app.run("variable.set", json!({"variable": v.id, "mode": mode, "value": value}));
}

/// One value cell: an editor for the value, or the aliased variable's chip; the variable button
/// on the right makes it an alias, and a colour's calculation button a calculation (edited in
/// [`calc_editor`]). A library's values only show. `ground`: the row's painted background.
fn value_cell(
    app: &mut FigApp,
    ui: &mut Ui,
    view: &View,
    v: &Variable,
    coll: &Collection,
    mode: &str,
    (rect, ground): (Rect, egui::Color32),
    st: &mut Editor,
) {
    let t = Tokens::get(ui.ctx());
    let Some(val) = v.values.get(mode) else { return };
    let editable = view.editable();
    let id = Id::unique(("var_cell", &v.id, mode));
    // The value editor leaves room for the alias button (and in extended collections an
    // override's reset button, so the column stays even).
    let overridden = v.overrides.contains(mode);
    let body = Rect::from_min_max(rect.min, pos2(rect.max.x - if coll.extends.is_some() { 50.0 } else { 26.0 }, rect.max.y));
    let alias_btn = Rect::from_center_size(pos2(rect.max.x - 11.0, rect.center().y), vec2(22.0, 22.0));
    let hovered = editable && ui.rect_contains_pointer(rect.expand2(vec2(4.0, 6.0)));
    if overridden {
        let mark = Rect::from_min_size(pos2(rect.min.x - 4.0, rect.min.y + 3.0), vec2(2.0, rect.height() - 6.0));
        ui.painter().rect_filled(mark, CornerRadius::same(1), crate::theme::accent_over(&t, ground));
        ui.interact(mark.expand2(vec2(2.0, 0.0)), id.with("mark"), Sense::hover())
            .tip(tr("Overridden here (the collection it extends has another value)"));
        if hovered
            && widgets::icon_button_at(ui, id.with("reset"), alias_btn.translate(vec2(-24.0, 0.0)), Icon::Reset, tr("Reset to the inherited value"))
        {
            app.run("variable.resetOverride", json!({"variable": v.id, "mode": mode}));
        }
    }
    if let VariableValue::Alias(target) = val {
        let full = view.vars.get_by_id(target).map(|x| x.name.as_str()).unwrap_or(tr("Missing variable"));
        let resp = ui.interact(body, id.with("alias"), if editable { Sense::click() } else { Sense::hover() });
        let resp = if editable { resp.on_hover_text(tr("Change alias")) } else { resp };
        ui.painter().rect_filled(body, CornerRadius::same(5), t.field);
        let chip = body.shrink2(vec2(3.0, 3.0));
        ui.painter().rect_filled(chip, CornerRadius::same(4), t.hover);
        let border = if editable && resp.hovered() { t.border_strong } else { t.border };
        ui.painter().rect_stroke(chip, CornerRadius::same(4), Stroke::new(1.0, border), StrokeKind::Inside);
        icons::paint(
            ui.painter(),
            Rect::from_center_size(pos2(chip.min.x + 11.0, chip.center().y), vec2(12.0, 12.0)),
            Icon::Variable,
            t.icon_secondary,
        );
        let text_r = Rect::from_min_max(pos2(chip.min.x + 21.0, chip.min.y), pos2(chip.max.x - 4.0, chip.max.y));
        ui.painter().with_clip_rect(text_r).text(text_r.left_center(), Align2::LEFT_CENTER, full, regular(11.0), t.text);
        if resp.clicked() {
            crate::variable_ui::open_alias(ui, &v.id, mode, v.kind, body.left_bottom());
        }
        if editable {
            detach(app, ui, view, (v, coll, mode), (id.with("detach"), alias_btn), tr("Detach alias"), hovered || resp.has_focus());
        }
        return;
    }
    // A calculation shows what it resolves to and names its operands. A click opens its editor
    // (which can also swap it for an alias); it can be detached to its colour.
    if matches!(val, VariableValue::ColorAlpha { .. } | VariableValue::ColorMix { .. }) {
        // Operands are named as the editor names them (a name shared across collections with its
        // collection's); only the operands' names are counted, the cell being drawn every frame.
        let reads: Vec<&str> = val.references().iter().filter_map(|id| view.vars.get_by_id(id)).map(|x| x.name.as_str()).collect();
        let mut named: HashMap<&str, usize> = HashMap::new();
        for x in view.vars.variables.iter().filter(|x| x.kind == VariableType::Color && reads.contains(&x.name.as_str())) {
            *named.entry(x.name.as_str()).or_default() += 1;
        }
        let name = |id: &str| operand_name(view.vars, &named, id);
        let formula = val.display_with(&name);
        let resp = ui.interact(body, id.with("calc"), if editable { Sense::click() } else { Sense::hover() });
        let resp = resp.tip(format!("{formula}\n{}", tr("Calculated from other variables; it follows them")));
        let shown = match view.vars.flattened(v, mode, val) {
            Some(VariableValue::Color(c)) => Some(c),
            _ => None,
        };
        // The formula is the point of the cell: it keeps the width an alpha readout would take.
        read_only_cell(ui, body, shown, formula, false);
        if resp.clicked() {
            open_calc(app, st, &v.id, mode, body.left_bottom());
        }
        if editable {
            detach(app, ui, view, (v, coll, mode), (id.with("detach"), alias_btn), tr("Detach calculation"), hovered || resp.has_focus());
        }
        return;
    }
    // A number calculation shows its formula and resolved number inline; clicking or typing edits
    // the formula directly (or replaces it with a plain number), and hover offers detach.
    if matches!(val, VariableValue::NumberCalc { .. }) {
        number_calc_cell(app, ui, view, (v, coll, mode), (id, val), (body, alias_btn, hovered));
        return;
    }
    if !editable {
        read_only_value(ui, val, body);
        return;
    }
    match val {
        VariableValue::Color(c) => {
            ui.painter().rect_filled(body, CornerRadius::same(5), t.field);
            let sw = Rect::from_center_size(pos2(body.min.x + 13.0, body.center().y), vec2(14.0, 14.0));
            widgets::paint_swatch(ui.painter(), sw, &figcraft_color::Paint::solid(*c));
            let response = ui.interact(sw.expand(3.0), id.with("swatch"), Sense::click()).tip(tr("Edit colour"));
            app.picker_control(PickerTarget::Variable { id: v.id.clone(), mode: mode.to_string() }, &response);
            let hex_r = Rect::from_min_max(pos2(sw.max.x + 8.0, body.min.y + 4.0), pos2(body.max.x - 44.0, body.max.y - 4.0));
            if let Some(h) = widgets::text_field_inline(ui, id.with("hex"), &c.to_hex(), hex_r, regular(11.0))
                && let Some(nc) = typed_colour(&h, c)
            {
                set(app, v, mode, json!(nc.to_css_hex()));
            }
            // On hover, or while it has the keyboard (Tab reaches it after the hex field), the
            // alpha readout makes room for the button that turns the colour into a calculation: a
            // mix of the colour with itself, which shows the same until edited.
            let calc_btn = Rect::from_center_size(pos2(body.max.x - 13.0, body.center().y), vec2(22.0, 22.0));
            let resp = ui.interact(calc_btn, id.with("mkcalc"), Sense::click()).tip(tr("Create calculation"));
            if hovered || resp.has_focus() {
                if resp.hovered() {
                    ui.painter().rect_filled(calc_btn, CornerRadius::same(5), t.hover);
                }
                icons::paint(ui.painter(), widgets::icon_glyph_rect(calc_btn), Icon::Blend, t.icon);
            } else {
                alpha_text(ui, c, body);
            }
            if resp.clicked() {
                let same = json!({"literal": c});
                let made = app.run("variable.set", json!({"variable": v.id, "mode": mode, "value": {"mix": {"from": same, "to": same, "t": 0.5}}}));
                if made.is_some() {
                    open_calc(app, st, &v.id, mode, body.left_bottom());
                }
            }
        }
        VariableValue::Number(x) => {
            let mut child = ui.new_child(UiBuilder::new().max_rect(body));
            match widgets::number_field_or_formula(&mut child, id.with("num"), Lead::None, Some(*x), body.width(), 1.0) {
                Some(widgets::NumberOrFormula::Edit(FieldEdit::Set(n))) => set(app, v, mode, json!(n)),
                Some(widgets::NumberOrFormula::Edit(FieldEdit::Scrub(n, done))) => {
                    crate::typography::live(app, "Edit variable", "variable.set", json!({"variable": v.id, "mode": mode, "value": n}), done)
                }
                Some(widgets::NumberOrFormula::Formula(text)) => apply_number_formula(app, view.vars, v, mode, &text),
                None => {}
            }
        }
        VariableValue::String(s) => {
            let mut child = ui.new_child(UiBuilder::new().max_rect(body));
            if let Some(n) = widgets::text_field(&mut child, id.with("str"), s, body.width(), "") {
                set(app, v, mode, json!(n));
            }
        }
        VariableValue::Boolean(b) => {
            let mut child = ui.new_child(UiBuilder::new().max_rect(body.shrink2(vec2(6.0, 0.0))));
            if widgets::checkbox(&mut child, *b, if *b { tr("True") } else { tr("False") }) {
                set(app, v, mode, json!(!b));
            }
        }
        VariableValue::Easing(e) => {
            let mut child = ui.new_child(UiBuilder::new().max_rect(body));
            // The cell has no room for a custom curve's settings: presets only (a custom value set
            // by command shows by name).
            if let Some(n) = crate::panels::proto_panel::easing_dropdown(&mut child, *e, body.width(), false) {
                set(app, v, mode, json!(n));
            }
        }
        VariableValue::Alias(_) | VariableValue::ColorAlpha { .. } | VariableValue::ColorMix { .. } | VariableValue::NumberCalc { .. } => {}
    }
    if hovered && widgets::icon_button_at(ui, id.with("mkalias"), alias_btn, Icon::Variable, tr("Create alias")) {
        crate::variable_ui::open_alias(ui, &v.id, mode, v.kind, body.left_bottom());
    }
}

/// Render one `VariableValue::NumberCalc` cell: inline editable formula with resolved readout
/// (`= 12`) and hover detach button, or a read-only display in library views.
fn number_calc_cell(
    app: &mut FigApp,
    ui: &mut Ui,
    view: &View,
    (v, coll, mode): (&Variable, &Collection, &str),
    (id, val): (Id, &VariableValue),
    (body, alias_btn, hovered): (Rect, Rect, bool),
) {
    let reads: Vec<&str> = val.references().iter().filter_map(|id| view.vars.get_by_id(id)).map(|x| x.name.as_str()).collect();
    let mut named: HashMap<&str, usize> = HashMap::new();
    for x in view.vars.variables.iter().filter(|x| x.kind == VariableType::Number && reads.contains(&x.name.as_str())) {
        *named.entry(x.name.as_str()).or_default() += 1;
    }
    let name = |id: &str| operand_name(view.vars, &named, id);
    let formula = val.display_with(&name);
    let shown = match view.vars.flattened(v, mode, val) {
        Some(VariableValue::Number(x)) => Some(figcraft_doc::text::trim_num(x)),
        _ => None,
    };
    let tip = match &shown {
        Some(s) => format!("{formula} = {s}\n{}", tr("Calculated from other variables; it follows them")),
        None => format!("{formula}\n{}", tr("Calculation doesn't resolve")),
    };
    if !view.editable() {
        ui.interact(body, id.with("numcalc"), Sense::hover()).on_hover_text(tip);
        let text = match &shown {
            Some(s) => format!("{formula} = {s}"),
            None => formula,
        };
        read_only_cell(ui, body, None, text, false);
        return;
    }
    let mode_name = coll.modes.iter().find(|m| m.id == mode).map_or("", |m| m.name.as_str());
    let cell_label = if mode_name.is_empty() { v.name.clone() } else { format!("{} · {mode_name}", v.name) };
    let badge = match &shown {
        Some(s) => format!("= {s}"),
        None => "—".to_string(),
    };
    let edit_formula = editable_number_formula(val, view.vars, &v.collection);
    let mut child = ui.new_child(UiBuilder::new().max_rect(body));
    if let Some(typed) =
        widgets::formula_field(&mut child, id.with("numcalc"), (&formula, &edit_formula), Some(&badge), body.width(), &cell_label, &tip)
    {
        let trimmed = typed.trim();
        if trimmed != edit_formula.trim() {
            if trimmed.contains('{') || trimmed.contains('}') {
                apply_number_formula(app, view.vars, v, mode, trimmed);
            } else if let Some(widgets::Typed::Value(n)) = widgets::parse(trimmed, false) {
                set(app, v, mode, json!(n));
            } else {
                app.show_error(tr("Enter a number or a calculation like {radius/control} + 4").to_string());
            }
        }
    }
    let field_focused = ui.memory(|m| {
        let numcalc = id.with("numcalc");
        m.has_focus(numcalc.with("click")) || m.has_focus(numcalc.with("te"))
    });
    detach(app, ui, view, (v, coll, mode), (id.with("detach"), alias_btn), tr("Detach calculation"), hovered || field_focused);
}

/// Lossless, round-trippable formula string used to seed editing of a `NumberCalc` cell: literal
/// operands keep full `f64` precision and variable operands pick a token verified to resolve back
/// to the exact variable id (escaping `\` and `}` and falling back to `\id:<id>` when needed).
fn editable_number_formula(val: &VariableValue, vars: &Variables, current_collection: &str) -> String {
    let operand = |op: &NumberOperand| match op {
        NumberOperand::Variable { variable } => editable_formula_ref(vars, current_collection, variable),
        NumberOperand::Literal { literal } => {
            let x = if *literal == 0.0 { 0.0 } else { *literal };
            x.to_string()
        }
    };
    match val {
        VariableValue::NumberCalc { op, left, right } => format!("{} {} {}", operand(left), op.symbol(), operand(right)),
        _ => val.display(),
    }
}

enum BracedRef {
    Id(String),
    Name(String),
}

fn escape_formula_ref(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        if matches!(ch, '\\' | '}') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

fn scan_braced_ref(after_open: &str) -> Result<(BracedRef, &str), String> {
    let (is_id, body) = match after_open.strip_prefix("\\id:") {
        Some(rest) => (true, rest),
        None => (false, after_open),
    };
    let mut out = String::new();
    let mut chars = body.char_indices();
    while let Some((idx, ch)) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some((_, next @ ('\\' | '}'))) => out.push(next),
                Some((_, next)) => {
                    out.push('\\');
                    out.push(next);
                }
                None => return Err(tr("Close the variable name with }").to_string()),
            }
        } else if ch == '}' {
            let rest = &body[idx + 1..];
            let parsed = if is_id { BracedRef::Id(out) } else { BracedRef::Name(out) };
            return Ok((parsed, rest));
        } else {
            out.push(ch);
        }
    }
    Err(tr("Close the variable name with }").to_string())
}

fn editable_formula_ref(vars: &Variables, current_collection: &str, id: &str) -> String {
    let resolves_to_id = |token: &str| {
        let braced = format!("{token}}}");
        matches!(
            scan_braced_ref(&braced).and_then(|(r, rest)| {
                if rest.is_empty() { resolve_formula_var(vars, current_collection, r) } else { Err(String::new()) }
            }),
            Ok(got) if got == id
        )
    };
    if let Some(v) = vars.get_by_id(id) {
        let plain = escape_formula_ref(&v.name);
        if resolves_to_id(&plain) {
            return format!("{{{plain}}}");
        }
        if let Some(coll) = vars.collection_by_id(&v.collection) {
            let with_coll = escape_formula_ref(&format!("{} ({})", v.name, coll.name));
            if resolves_to_id(&with_coll) {
                return format!("{{{with_coll}}}");
            }
            let slash = escape_formula_ref(&format!("{}/{}", coll.name, v.name));
            if resolves_to_id(&slash) {
                return format!("{{{slash}}}");
            }
        }
    }
    format!("{{\\id:{}}}", escape_formula_ref(id))
}

/// Parse a formula typed into a number variable's value field (e.g. `{radius/control} + 4`,
/// `{space/base} * 2`, `100 - {offset}`) and apply it via `variable.set`.
fn apply_number_formula(app: &mut FigApp, vars: &Variables, v: &Variable, mode: &str, text: &str) {
    match parse_number_formula(text, vars, &v.collection) {
        Ok(value) => set(app, v, mode, value),
        Err(msg) => app.show_error(msg),
    }
}

/// Parse `<operand> <op> <operand>` where each operand is `{variable}` or a finite number literal
/// and `<op>` is one of `+`, `-`, `−`, `*`, `×`, `/`, `÷`. Variable names match ids, plain names
/// (preferring number variables and the current collection), disambiguated `name (Collection)`,
/// `Collection/name`, or explicit `{\id:<id>}`.
fn parse_number_formula(text: &str, vars: &Variables, current_collection: &str) -> Result<Value, String> {
    let (left, rest) = parse_formula_operand(text, vars, current_collection)?;
    let (op, rest) = parse_formula_op(rest).ok_or_else(|| tr("Enter a calculation like {radius/control} + 4 (operators: +, -, *, /)").to_string())?;
    let (right, rest) = parse_formula_operand(rest, vars, current_collection)?;
    if !rest.trim().is_empty() {
        return Err(tr("A calculation takes two operands and one operator (+, -, *, /)").to_string());
    }
    Ok(json!({"calc": {"op": op.id(), "args": [left, right]}}))
}

fn parse_formula_op(s: &str) -> Option<(NumberCalcOp, &str)> {
    let s = s.trim_start();
    let ch = s.chars().next()?;
    let op = match ch {
        '+' => NumberCalcOp::Add,
        '-' | '−' => NumberCalcOp::Sub,
        '*' | '×' => NumberCalcOp::Mul,
        '/' | '÷' => NumberCalcOp::Div,
        _ => return None,
    };
    Some((op, &s[ch.len_utf8()..]))
}

fn parse_exponent(s: &str) -> Option<(String, usize)> {
    let after_e = s.strip_prefix(['e', 'E'])?;
    let mut exp_len = 0;
    let mut buf = String::from('e');
    if let Some(sign) = after_e.chars().next()
        && matches!(sign, '+' | '-' | '−')
    {
        buf.push(if sign == '+' { '+' } else { '-' });
        exp_len += sign.len_utf8();
    }
    let digits_start = exp_len;
    for (off, ch) in after_e[digits_start..].char_indices() {
        if !ch.is_ascii_digit() {
            break;
        }
        buf.push(ch);
        exp_len = digits_start + off + ch.len_utf8();
    }
    (exp_len > digits_start).then_some((buf, 1 + exp_len))
}

fn parse_formula_operand<'a>(s: &'a str, vars: &Variables, current_collection: &str) -> Result<(Value, &'a str), String> {
    let s = s.trim_start();
    if let Some(after_open) = s.strip_prefix('{') {
        let (braced, rest) = scan_braced_ref(after_open)?;
        let target = resolve_formula_var(vars, current_collection, braced)?;
        return Ok((json!({"variable": target}), rest));
    }
    let mut i = 0;
    if let Some(first) = s.chars().next()
        && matches!(first, '+' | '-' | '−')
    {
        i += first.len_utf8();
    }
    let start = i;
    let mut digits = String::new();
    let mut saw_digit = false;
    let mut saw_dot = false;
    for (off, ch) in s[start..].char_indices() {
        if ch.is_ascii_digit() {
            saw_digit = true;
            digits.push(ch);
            i = start + off + ch.len_utf8();
        } else if matches!(ch, '.' | ',') && !saw_dot {
            saw_dot = true;
            digits.push('.');
            i = start + off + ch.len_utf8();
        } else {
            break;
        }
    }
    if !saw_digit {
        return Err(tr("Enter a number or {variable} on each side of the operator").to_string());
    }
    if let Some((exp, consumed)) = parse_exponent(&s[i..]) {
        digits.push_str(&exp);
        i += consumed;
    }
    let neg = s.starts_with('-') || s.starts_with('−');
    let mut num: f64 = digits.parse().map_err(|_| tr("Enter a valid number").to_string())?;
    if neg {
        num = -num;
    }
    if !num.is_finite() {
        return Err(tr("Enter a finite number").to_string());
    }
    if num == 0.0 {
        num = 0.0;
    }
    // Optional `px` unit right after a literal (e.g. `{radius/control} + 4px`).
    let mut rest = &s[i..];
    let trimmed = rest.trim_start();
    if let Some(after_px) = trimmed.strip_prefix("px").or_else(|| trimmed.strip_prefix("PX"))
        && !after_px.starts_with(|c: char| c.is_ascii_alphabetic())
    {
        rest = after_px;
    }
    Ok((json!({"literal": num}), rest))
}

fn prefer_number(matches: Vec<&Variable>) -> Vec<&Variable> {
    let nums: Vec<&Variable> = matches.iter().copied().filter(|x| x.kind == VariableType::Number).collect();
    if !nums.is_empty() { nums } else { matches }
}

/// Resolve a variable reference written inside `{…}` in a number formula: explicit `\id:<id>`,
/// exact id, exact plain name (preferring number variables and the current collection),
/// disambiguated `name (Collection)`, or `Collection/name`. An unmatched name is returned verbatim
/// so `variable.set` reports its standard missing-variable error.
fn resolve_formula_var(vars: &Variables, current_collection: &str, braced: BracedRef) -> Result<String, String> {
    match braced {
        BracedRef::Id(id) => {
            if id.trim().is_empty() {
                return Err(tr("Enter a variable name inside {…}").to_string());
            }
            Ok(id)
        }
        BracedRef::Name(raw) => resolve_formula_name(vars, current_collection, &raw),
    }
}

fn resolve_formula_name(vars: &Variables, current_collection: &str, raw: &str) -> Result<String, String> {
    let name = raw.trim();
    if name.is_empty() {
        return Err(tr("Enter a variable name inside {…}").to_string());
    }
    if vars.get_by_id(name).is_some() {
        return Ok(name.to_string());
    }
    let exact = if raw != name && vars.variables.iter().any(|x| x.name == raw) { raw } else { name };
    let preferred = prefer_number(vars.variables.iter().filter(|x| x.name == exact).collect());
    if preferred.len() == 1 {
        return Ok(preferred[0].id.clone());
    }
    if preferred.len() > 1 {
        let in_current: Vec<&Variable> = preferred.iter().copied().filter(|x| x.collection == current_collection).collect();
        if in_current.len() == 1 {
            return Ok(in_current[0].id.clone());
        }
        return Err(trf("More than one variable is named \"{name}\": add its collection in brackets", &[("name", &name)]));
    }
    if let Some((base, rest)) = name.rsplit_once(" (")
        && let Some(coll_name) = rest.strip_suffix(')')
    {
        let by_coll = prefer_number(
            vars.variables.iter().filter(|x| x.name == base && vars.collection_by_id(&x.collection).is_some_and(|c| c.name == coll_name)).collect(),
        );
        if by_coll.len() == 1 {
            return Ok(by_coll[0].id.clone());
        }
        if by_coll.len() > 1 {
            return Err(trf("More than one variable matches \"{name}\"", &[("name", &name)]));
        }
    }
    let qualified = prefer_number(
        vars.variables.iter().filter(|x| vars.collection_by_id(&x.collection).is_some_and(|c| format!("{}/{}", c.name, x.name) == name)).collect(),
    );
    if qualified.len() == 1 {
        return Ok(qualified[0].id.clone());
    }
    if qualified.len() > 1 {
        return Err(trf("More than one variable matches \"{name}\"", &[("name", &name)]));
    }
    Ok(name.to_string())
}

/// The colour typed in a hex field that showed `was`: six digits (or a colour name) keep its
/// alpha, eight digits set it. None when it isn't a colour.
fn typed_colour(typed: &str, was: &figcraft_color::Color) -> Option<figcraft_color::Color> {
    let nc = figcraft_color::Color::from_hex_or_name(typed)?;
    let digits = typed.trim().trim_start_matches('#');
    Some(if digits.len() == 8 && digits.chars().all(|ch| ch.is_ascii_hexdigit()) { nc } else { nc.with_alpha(was.a) })
}

/// A colour's alpha as a percentage at the right end of `body`.
fn alpha_text(ui: &Ui, c: &figcraft_color::Color, body: Rect) {
    let t = Tokens::get(ui.ctx());
    let pct = format!("{}%", (c.a * 100.0).round());
    ui.painter().text(pos2(body.max.x - 8.0, body.center().y), Align2::RIGHT_CENTER, pct, regular(11.0), t.text_secondary);
}

/// A value that only shows (a library's): its swatch and hex for colours, else its text.
fn read_only_value(ui: &Ui, val: &VariableValue, body: Rect) {
    let swatch = match val {
        VariableValue::Color(c) => Some(*c),
        _ => None,
    };
    let text = match val {
        VariableValue::Boolean(b) => (if *b { tr("True") } else { tr("False") }).to_string(),
        VariableValue::Easing(e) => tr(e.label()).to_string(),
        other => other.display(),
    };
    read_only_cell(ui, body, swatch, text, true);
}

/// A cell that only shows: the colour's swatch (and its alpha at the right end when `alpha`), then
/// `text`.
fn read_only_cell(ui: &Ui, body: Rect, swatch: Option<figcraft_color::Color>, text: String, alpha: bool) {
    let t = Tokens::get(ui.ctx());
    ui.painter().rect_filled(body, CornerRadius::same(5), t.field);
    let mut x = body.min.x + 8.0;
    if let Some(c) = swatch {
        let sw = Rect::from_center_size(pos2(body.min.x + 13.0, body.center().y), vec2(14.0, 14.0));
        widgets::paint_swatch(ui.painter(), sw, &figcraft_color::Paint::solid(c));
        x = sw.max.x + 8.0;
        if alpha {
            alpha_text(ui, &c, body);
        }
    }
    let right = if alpha && swatch.is_some() { 44.0 } else { 4.0 };
    let text_r = Rect::from_min_max(pos2(x, body.min.y), pos2(body.max.x - right, body.max.y));
    ui.painter().with_clip_rect(text_r).text(text_r.left_center(), Align2::LEFT_CENTER, text, regular(11.0), t.text);
}

fn create_row(app: &mut FigApp, ui: &mut Ui, view: &View, coll: &Collection, st: &mut Editor) {
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.add_space(12.0);
        create_button(app, ui, view, coll, st);
    });
    ui.add_space(12.0);
}

/// The search field's width in the table's header row, `row` wide, and whether + Create variable
/// (`create` wide) fits to the right of the sort. The field narrows to make room; when even its
/// narrowest leaves too little (a small screen, a long translation) the button shows only below
/// the rows, instead of over the sort.
fn header_widths(row: f32, create: f32) -> (f32, bool) {
    // The paddings at both ends, the gaps beside the sort and the sort itself.
    let fixed = 16.0 + 8.0 + 120.0 + 16.0 + 16.0;
    let field = (row - fixed - create).clamp(80.0, 220.0);
    (field, row - fixed - field >= create)
}

/// The "+ Create variable" button and its menu of types. It shows both above the table and below
/// its rows, so a long list needs no scroll to reach it.
fn create_button(app: &mut FigApp, ui: &mut Ui, view: &View, coll: &Collection, st: &mut Editor) {
    let resp = widgets::button(ui, tr("+ Create variable"), false, true);
    crate::right::menu_popup(&resp).show(|ui| {
        for kind in TYPES {
            let label = match kind {
                // The English label also names the new variable (document content).
                VariableType::Color => tr_noop("Color"),
                VariableType::Number => tr_noop("Number"),
                VariableType::String => tr_noop("String"),
                VariableType::Boolean => tr_noop("Boolean"),
                VariableType::Easing => tr_noop("Easing"),
            };
            if menu_item(ui, tr(label), "") {
                // Made in the group shown, so the table showing it lists it.
                let base = st.group.as_ref().map_or_else(|| label.to_string(), |g| format!("{g}/{label}"));
                let name = unique(&base, |n| view.in_collection(&coll.id).any(|v| v.name == n));
                let params = json!({"collection": coll.id, "name": name, "type": kind.id()});
                if let Some(id) = app.run("variable.create", params).and_then(|r| r["id"].as_str().map(str::to_string)) {
                    st.query.clear();
                    start_rename(st, Rename::Variable(id));
                }
                ui.close();
            }
        }
    });
}

/// The details of one of this file's variables: name, description, where pickers offer it and
/// whether publishing the file as a library leaves it out.
fn details(app: &mut FigApp, ctx: &Context, vars: &Variables, st: &mut Editor) {
    let Some(v) = st.details.as_ref().filter(|_| st.library.is_none()).and_then(|id| vars.get_by_id(id)).cloned() else {
        st.details = None;
        return;
    };
    let t = Tokens::get(ctx);
    let mut open = true;
    egui::Window::new(tr("Edit variable"))
        .id(Id::unique("variable_details"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        // A long description or many scopes can outgrow a short window.
        .vscroll(true)
        .default_width(280.0)
        .frame(egui::Frame::window(&ctx.global_style()).fill(t.panel).inner_margin(egui::Margin::same(16)))
        .show(ctx, |ui| {
            ui.set_width(260.0);
            let inherited = v.extends.is_some();
            widgets::label(ui, tr("Name"), t.text_secondary);
            if let Some(n) = widgets::text_field(ui, Id::unique(("var_detail_name", &v.id)), &v.name, 260.0, "") {
                app.run("variable.update", json!({"variable": v.id, "name": n}));
            }
            ui.add_space(6.0);
            widgets::label(ui, tr("Description"), t.text_secondary);
            if inherited {
                ui.caption(if v.description.is_empty() { tr("No description") } else { &v.description });
                widgets::label(ui, tr("Edit the description and scope in the parent collection."), t.text_secondary);
            } else if let Some(d) = widgets::text_field(ui, Id::unique(("var_detail_desc", &v.id)), &v.description, 260.0, tr("What it's for")) {
                app.run("variable.update", json!({"variable": v.id, "description": d}));
            }
            ui.add_space(6.0);
            if widgets::checkbox(ui, v.hidden_from_publishing, tr("Hide from publishing")) {
                app.run("variable.update", json!({"variable": v.id, "hiddenFromPublishing": !v.hidden_from_publishing}));
            }
            // The names code uses for it per platform (generated CSS uses the Web one).
            ui.add_space(10.0);
            widgets::label(ui, tr("Code syntax"), t.text_secondary);
            for (key, label) in [("WEB", tr_noop("Web")), ("iOS", tr_noop("iOS")), ("ANDROID", tr_noop("Android"))] {
                ui.horizontal(|ui| {
                    let (lr, _) = ui.allocate_exact_size(vec2(60.0, 24.0), Sense::hover());
                    ui.painter().text(lr.left_center(), Align2::LEFT_CENTER, tr(label), regular(11.0), t.text);
                    let cur = v.code_syntax.get(key).map_or("", String::as_str);
                    if let Some(n) = widgets::text_field_named(ui, Id::unique(("var_detail_code", key, &v.id)), cur, 192.0, tr(label)) {
                        app.run("variable.update", json!({"variable": v.id, "codeSyntax": {key: n}}));
                    }
                });
            }
            let scopes = scopes_for(v.kind);
            if scopes.is_empty() {
                return;
            }
            ui.add_space(10.0);
            widgets::label(ui, tr("Scoping: where pickers offer it"), t.text_secondary);
            if inherited {
                ui.disable();
            }
            // "All" off hides it everywhere; on, from everywhere it fits.
            if widgets::checkbox(ui, v.scopes.is_none(), tr("All supported properties")) {
                app.run("variable.update", json!({"variable": v.id, "scopes": if v.scopes.is_none() { json!([]) } else { Value::Null }}));
            }
            let on: Vec<&str> = scopes.iter().map(|(id, _)| *id).filter(|id| v.in_scope(id)).collect();
            for (sid, label) in scopes {
                let checked = on.contains(sid);
                ui.horizontal(|ui| {
                    ui.add_space(16.0);
                    if widgets::checkbox(ui, checked, tr(label)) {
                        let mut list = on.clone();
                        if checked {
                            list.retain(|x| x != sid);
                        } else {
                            list.push(sid);
                        }
                        app.run("variable.update", json!({"variable": v.id, "scopes": list}));
                    }
                });
            }
        });
    if !open {
        st.details = None;
    }
}

/// Whether `f` holds for every variable (Some(true)), for none (Some(false)) or only some (None).
/// With no variables nothing is on: Some(false), never a checked box for an empty list.
fn tri<T>(vars: &[&T], f: impl Fn(&T) -> bool) -> Option<bool> {
    if vars.is_empty() {
        return Some(false);
    }
    let on = vars.iter().filter(|v| f(v)).count();
    if on == vars.len() {
        Some(true)
    } else if on == 0 {
        Some(false)
    } else {
        None
    }
}

/// The compact editor of several selected variables: Details (only Hide from publishing) and Scope
/// (the scopes every selected variable's type has), each box mixed where the selection differs; a
/// click sets or clears it on all of them in one undo step.
fn bulk_details(app: &mut FigApp, ctx: &Context, vars: &Variables, st: &mut Editor) {
    if st.bulk_edit.is_empty() {
        return;
    }
    let list: Vec<&Variable> = st.bulk_edit.iter().filter_map(|id| vars.get_by_id(id)).filter(|v| v.extends.is_none()).collect();
    // The menu offers Edit variables only for two or more editable, non-inherited variables of a
    // file collection (`bulk_ids`), so this closes only when they have since gone (deleted,
    // undone) or a library was opened: there is nothing left to edit.
    if list.is_empty() || st.library.is_some() {
        st.bulk_edit.clear();
        return;
    }
    let t = Tokens::get(ctx);
    let mut open = true;
    egui::Window::new(tr("Edit variables"))
        .id(Id::unique("variables_bulk_details"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_width(280.0)
        .frame(egui::Frame::window(&ctx.global_style()).fill(t.panel).inner_margin(egui::Margin::same(16)))
        .show(ctx, |ui| {
            ui.set_width(260.0);
            if let Some(i) = widgets::segmented_text(ui, &[tr("Details"), tr("Scope")], st.bulk_tab) {
                st.bulk_tab = i;
            }
            ui.add_space(8.0);
            if st.bulk_tab == 0 {
                let hidden = tri(&list, |v| v.hidden_from_publishing);
                if widgets::checkbox_tri(ui, hidden, tr("Hide from publishing")) {
                    let to = hidden != Some(true);
                    bulk_run(app, "Edit variables", &list, |v| Some(("variable.update", json!({"variable": v.id, "hiddenFromPublishing": to}))));
                }
                return;
            }
            // The scopes every selected variable's type has.
            let first = list.first().map_or(&[][..], |v| scopes_for(v.kind));
            let common: Vec<(&'static str, &'static str)> =
                first.iter().filter(|(id, _)| list.iter().all(|v| scopes_for(v.kind).iter().any(|(k, _)| k == id))).copied().collect();
            if common.is_empty() {
                widgets::label(ui, tr("No scope is shared by all the selected variables"), t.text_secondary);
                return;
            }
            let all = tri(&list, |v| v.scopes.is_none());
            if widgets::checkbox_tri(ui, all, tr("All supported properties")) {
                let to_all = all != Some(true);
                bulk_run(app, "Edit variables", &list, |v| {
                    Some(("variable.update", json!({"variable": v.id, "scopes": if to_all { Value::Null } else { json!([]) }})))
                });
            }
            for (sid, label) in common {
                let state = tri(&list, |v| v.in_scope(sid));
                let clicked = ui
                    .horizontal(|ui| {
                        ui.add_space(16.0);
                        widgets::checkbox_tri(ui, state, tr(label))
                    })
                    .inner;
                if clicked {
                    let to = state != Some(true);
                    bulk_run(app, "Edit variables", &list, |v| {
                        let next: Vec<&str> =
                            scopes_for(v.kind).iter().map(|(id, _)| *id).filter(|id| if *id == sid { to } else { v.in_scope(id) }).collect();
                        Some(("variable.update", json!({"variable": v.id, "scopes": next})))
                    });
                }
            }
        });
    if !open {
        st.bulk_edit.clear();
    }
}

/// The editor of a colour calculation (a variable's value in one mode), with the colour it shows:
/// Alpha (a colour variable at an opacity) or Mix (two operands, each a colour variable or a
/// colour, blended at an amount). Each change is one `variable.set`, one undo step (a scrub's
/// whole gesture one too); one that would loop is refused with the engine's message. It closes
/// when the value is no longer a calculation (detached, aliased, undone), its variable or mode
/// has gone, or another document takes the window (ids are per document).
fn calc_editor(app: &mut FigApp, ctx: &Context, st: &mut Editor) {
    let Some(edit) = st.calc.clone() else { return };
    // The document as it is now: the table may have just made the calculation this frame.
    let Some(doc) = app.session.ds().ok().filter(|d| d.uid == edit.doc).map(|d| d.doc.clone()) else {
        finish_calc(app, st);
        return;
    };
    let doc = &doc;
    let vars = &doc.variables;
    let found = vars.get_by_id(&edit.variable).filter(|_| st.library.is_none()).and_then(|v| Some((v, v.values.get(&edit.mode)?)));
    let Some((v, val)) = found.filter(|(_, val)| matches!(val, VariableValue::ColorAlpha { .. } | VariableValue::ColorMix { .. })) else {
        finish_calc(app, st);
        return;
    };
    // What it can read: this file's colour variables (a library's are read through the copies
    // its pickers make), not itself.
    // How many colour variables have each name: a shared one is followed by its collection's.
    let mut named: HashMap<&str, usize> = HashMap::new();
    for x in vars.variables.iter().filter(|x| x.kind == VariableType::Color) {
        *named.entry(x.name.as_str()).or_default() += 1;
    }
    let name = |id: &str| operand_name(vars, &named, id);
    let sources: Vec<(String, String)> = vars
        .variables
        .iter()
        .filter(|x| x.kind == VariableType::Color && x.id != v.id && !library::is_remote_variable(doc, &x.id))
        .map(|x| (x.id.clone(), name(&x.id)))
        .collect();
    let mode_name = vars.collection_by_id(&v.collection).and_then(|c| c.modes.iter().find(|m| m.id == edit.mode)).map_or("", |m| m.name.as_str());
    let modes: BTreeMap<String, String> = [(v.collection.clone(), edit.mode.clone())].into_iter().collect();
    // A variable operand turned into a colour starts as the colour it shows in this mode.
    let colour_of = |id: &str| match vars.resolve(id, &modes) {
        Some(VariableValue::Color(c)) => c,
        _ => figcraft_color::Color::new(1.0, 1.0, 1.0, 1.0),
    };
    let shown = match vars.flattened(v, &edit.mode, val) {
        Some(VariableValue::Color(c)) => Some(c),
        _ => None,
    };
    let t = Tokens::get(ctx);
    let mut open = true;
    // The value to set, and while a field is scrubbed whether the gesture ended.
    let mut change: Option<(Value, Option<bool>)> = None;
    let mut no_source = false;
    let key = Id::unique(("variable_calc", &edit.variable, &edit.mode));
    egui::Window::new(tr("Edit calculation"))
        // One per cell, so each opens by its own cell.
        .id(key)
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_pos(edit.at)
        .default_width(280.0)
        .frame(egui::Frame::window(&ctx.global_style()).fill(t.panel).inner_margin(egui::Margin::same(16)))
        .show(ctx, |ui| {
            ui.set_width(260.0);
            ui.horizontal(|ui| {
                let (sw, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
                if let Some(c) = shown {
                    widgets::paint_swatch(ui.painter(), sw, &figcraft_color::Paint::solid(c));
                }
                ui.add_space(8.0);
                let title = format!("{} · {mode_name}", v.name);
                ui.add(crate::controls::Caption::new(egui::RichText::new(title).font(regular(11.0)).color(t.text)).truncate());
            });
            ui.add_space(8.0);
            let alpha = matches!(val, VariableValue::ColorAlpha { .. });
            if let Some(k) = widgets::segmented_text(ui, &[tr("Alpha"), tr("Mix")], usize::from(!alpha))
                && (k == 0) != alpha
            {
                // A mix of colours alone becomes an alpha of the first variable it may read
                // (one reading this variable would loop).
                let fallback = sources.iter().map(|(id, _)| id.as_str()).find(|id| alias_target(vars, v, id).is_ok());
                match switched_calc(val, fallback) {
                    Some(value) => change = Some((value, None)),
                    None => no_source = true,
                }
            }
            ui.add_space(8.0);
            match val {
                VariableValue::ColorAlpha { variable, opacity } => {
                    calc_row(ui, tr("Variable"), |ui| {
                        if let Some(Some(id)) = source_menu(ui, tr("Variable"), &name(variable), 200.0, false, &sources) {
                            change = Some((json!({"alpha": {"variable": id, "opacity": opacity}}), None));
                        }
                    });
                    calc_row(ui, tr("Opacity"), |ui| {
                        if let Some((x, scrub)) = unit_field(ui, key.with("opacity"), tr("Opacity"), *opacity) {
                            change = Some((json!({"alpha": {"variable": variable, "opacity": x}}), scrub));
                        }
                    });
                }
                VariableValue::ColorMix { from, to, t: amount } => {
                    let mix = |from: Value, to: Value, t: f64| json!({"mix": {"from": from, "to": to, "t": t}});
                    let (from_j, to_j) = (operand_json(from), operand_json(to));
                    calc_row(ui, tr("From"), |ui| {
                        if let Some(op) = operand_editor(ui, key.with("from"), [tr("From"), tr("From colour")], from, &sources, &name, &colour_of) {
                            change = Some((mix(op, to_j.clone(), f64::from(*amount)), None));
                        }
                    });
                    calc_row(ui, tr("To"), |ui| {
                        if let Some(op) = operand_editor(ui, key.with("to"), [tr("To"), tr("To colour")], to, &sources, &name, &colour_of) {
                            change = Some((mix(from_j.clone(), op, f64::from(*amount)), None));
                        }
                    });
                    calc_row(ui, tr("Amount"), |ui| {
                        if let Some((x, scrub)) = unit_field(ui, key.with("t"), tr("Amount"), *amount) {
                            change = Some((mix(from_j.clone(), to_j.clone(), x), scrub));
                        }
                    });
                }
                _ => {}
            }
            ui.add_space(8.0);
            let resp = widgets::button(ui, tr("Use an alias instead"), false, true);
            if resp.clicked() {
                crate::variable_ui::open_alias(ui, &v.id, &edit.mode, v.kind, resp.rect.left_bottom());
            }
        });
    if no_source {
        app.show_error(tr("Alpha reads another colour variable, and there is none").to_string());
    }
    match change {
        Some((value, None)) => set(app, v, &edit.mode, value),
        Some((value, Some(done))) => {
            let params = json!({"variable": v.id, "mode": edit.mode, "value": value});
            crate::typography::live(app, CALC_SCRUB, "variable.set", params, done);
            if let Some(c) = st.calc.as_mut() {
                c.scrubbing = !done;
            }
        }
        None => {}
    }
    if !open {
        finish_calc(app, st);
    }
}

/// `val` (a colour calculation) as the other kind, keeping what it reads: an alpha's variable
/// becomes a mix's first operand (mixed with white), a mix's first variable operand (else
/// `fallback`) an alpha's variable at 50%. None when the alpha would have no variable to read.
fn switched_calc(val: &VariableValue, fallback: Option<&str>) -> Option<Value> {
    match val {
        VariableValue::ColorAlpha { variable, .. } => {
            let white = figcraft_color::Color::new(1.0, 1.0, 1.0, 1.0);
            Some(json!({"mix": {"from": {"variable": variable}, "to": {"literal": white}, "t": 0.5}}))
        }
        VariableValue::ColorMix { from, to, .. } => {
            let variable = from.variable().or(to.variable()).map(String::as_str).or(fallback)?;
            Some(json!({"alpha": {"variable": variable, "opacity": 0.5}}))
        }
        _ => None,
    }
}

/// A mix operand as `variable.set` takes it. The colour is written whole, not as hex, so setting
/// the other parts of the mix leaves it exactly as it was.
fn operand_json(op: &ColorOperand) -> Value {
    match op {
        ColorOperand::Variable { variable } => json!({"variable": variable}),
        ColorOperand::Literal { literal } => json!({"literal": literal}),
    }
}

/// A row of the calculation editor: `label`, then the 200-point wide control `add` lays out.
fn calc_row(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui)) {
    let t = Tokens::get(ui.ctx());
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let (lr, _) = ui.allocate_exact_size(vec2(56.0, 28.0), Sense::hover());
        let shown = widgets::elide(ui, label, lr.width());
        ui.painter().text(lr.left_center(), Align2::LEFT_CENTER, shown, regular(11.0), t.text_secondary);
        add(ui);
    });
}

/// How the calculation editor names colour variable `id`: its name, followed by its collection's
/// when another colour variable has the same name (in another collection; `named` counts the
/// colour variables of each name), so the two can be told apart.
fn operand_name(vars: &Variables, named: &HashMap<&str, usize>, id: &str) -> String {
    let Some(x) = vars.get_by_id(id) else { return tr("Missing variable").to_string() };
    let twin = named.get(x.name.as_str()).is_some_and(|n| *n > 1);
    match vars.collection_by_id(&x.collection).filter(|_| twin) {
        Some(c) => format!("{} ({})", x.name, c.name),
        None => x.name.clone(),
    }
}

/// A dropdown named `row` (its row's label) `width` wide showing `label`, whose menu lists Colour
/// (when `colour`) and the variables `sources` (id, name as [`operand_name`] gives it). What was
/// picked: None for Colour, else the variable's id.
fn source_menu(ui: &mut Ui, row: &str, label: &str, width: f32, colour: bool, sources: &[(String, String)]) -> Option<Option<String>> {
    let resp = widgets::dropdown(ui, label, width, None);
    crate::a11y::combo(&resp, row, label, crate::a11y::menu_open(&resp));
    let mut out = None;
    crate::right::menu_popup(&resp).show(|ui| {
        if colour && menu_item(ui, tr("Colour"), "") {
            out = Some(None);
            ui.close();
        }
        for (id, name) in sources {
            if menu_item(ui, name, "") {
                out = Some(Some(id.clone()));
                ui.close();
            }
        }
    });
    out
}

/// A mix operand's editor: which variable it reads, or Colour with the colour's swatch and hex.
/// `[row, hex_name]` name its dropdown and its hex field for screen readers. The operand it
/// becomes, as `variable.set` takes it, when it was changed.
fn operand_editor(
    ui: &mut Ui,
    id: Id,
    [row, hex_name]: [&str; 2],
    op: &ColorOperand,
    sources: &[(String, String)],
    name: &dyn Fn(&str) -> String,
    colour_of: &dyn Fn(&str) -> figcraft_color::Color,
) -> Option<Value> {
    match op {
        ColorOperand::Variable { variable } => match source_menu(ui, row, &name(variable), 200.0, true, sources)? {
            Some(other) => Some(json!({"variable": other})),
            None => Some(json!({"literal": colour_of(variable)})),
        },
        ColorOperand::Literal { literal } => {
            let mut out = source_menu(ui, row, tr("Colour"), 96.0, true, sources).flatten().map(|other| json!({"variable": other}));
            let (sw, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
            widgets::paint_swatch(ui.painter(), sw, &figcraft_color::Paint::solid(*literal));
            // The field commits on Enter or focus loss even when nothing was typed: the hex it
            // showed is the colour rounded to 8 bits, which must not replace the exact colour.
            let hex = literal.to_hex();
            if let Some(h) = widgets::text_field_named(ui, id.with("hex"), &hex, 76.0, hex_name)
                && !h.trim().trim_start_matches('#').eq_ignore_ascii_case(&hex)
                && let Some(nc) = typed_colour(&h, literal)
            {
                out = Some(json!({"literal": nc}));
            }
            out
        }
    }
}

/// A percentage field (named `name`, 200 points wide) for a 0-to-1 parameter: what was typed or
/// scrubbed, kept from 0 to 1, and while scrubbed whether the gesture ended.
fn unit_field(ui: &mut Ui, id: Id, name: &str, x: f32) -> Option<(f64, Option<bool>)> {
    let shown = (f64::from(x) * 1e4).round() / 100.0;
    let (n, scrub) = match widgets::number_field(ui, id, Lead::Named(name), Some(shown), "%", 200.0, 1.0)? {
        FieldEdit::Set(n) => (n, None),
        FieldEdit::Scrub(n, done) => (n, Some(done)),
    };
    n.is_finite().then(|| ((n / 100.0).clamp(0.0, 1.0), scrub))
}

#[cfg(test)]
mod tests {
    use super::{Sort, SortKeys, drop_plan, group_drop, group_renames, groups, header_widths, new_group, sort_keys, sort_rows, tri};
    use figcraft_engine::Session;
    use serde_json::json;

    /// A file with collection "Theme" of `(name, value)` numbers.
    fn theme(rows: &[(&str, f64)]) -> Session {
        let mut s = Session::new();
        s.execute("variable.createCollection", &json!({"name": "Theme"})).unwrap();
        for (n, v) in rows {
            s.execute("variable.create", &json!({"collection": "Theme", "name": n, "type": "number", "value": v})).unwrap();
        }
        s
    }

    /// The names of `s`'s "Theme" rows ordered by `sort` (any mode named: the first), its value
    /// keys read through `cache`.
    fn rows_of(s: &Session, sort: Option<Sort>, cache: &mut Option<SortKeys>) -> Vec<String> {
        let doc = s.ds().unwrap().doc.clone();
        let vars = &doc.variables;
        let coll = &vars.collections[0];
        let sort = sort.map(|s| Sort { mode: s.mode.map(|_| coll.modes[0].id.clone()), ..s });
        let mut list: Vec<_> = vars.variables.iter().collect();
        let empty = Default::default();
        let keys = match sort.as_ref().and_then(|s| s.mode.as_deref()) {
            Some(mode) => sort_keys(cache, &doc, vars, coll, mode),
            None => &empty,
        };
        sort_rows(&mut list, sort.as_ref(), keys);
        list.iter().map(|v| v.name.clone()).collect()
    }

    fn sorted(rows: &[(&str, f64)], sort: Option<Sort>) -> Vec<String> {
        rows_of(&theme(rows), sort, &mut None)
    }

    #[test]
    fn a_value_sort_reads_the_values_again_after_an_edit() {
        let mut s = theme(&[("a", 1.0), ("b", 2.0)]);
        let by_value = || Some(Sort { mode: Some(String::new()), descending: false });
        let mut cache = None;
        assert_eq!(rows_of(&s, by_value(), &mut cache), ["a", "b"]);
        s.execute("variable.set", &json!({"variable": "a", "value": 3})).unwrap();
        assert_eq!(rows_of(&s, by_value(), &mut cache), ["b", "a"]);
    }

    #[test]
    fn the_table_sorts_rows_within_their_groups_by_name_or_value() {
        let rows = [("space/100", 1.0), ("b", 30.0), ("space/50", 20.0), ("a", 4.0), ("space/9", 3.0)];
        // Stored order within each group, the ungrouped first.
        assert_eq!(sorted(&rows, None), ["b", "a", "space/100", "space/50", "space/9"]);
        let by_name = |descending| Some(Sort { mode: None, descending });
        assert_eq!(sorted(&rows, by_name(false)), ["a", "b", "space/9", "space/50", "space/100"]);
        assert_eq!(sorted(&rows, by_name(true)), ["space/100", "space/50", "space/9", "b", "a"]);
        // By value: groups stay in place, numbers compare as numbers.
        let by_value = |descending| Some(Sort { mode: Some(String::new()), descending });
        assert_eq!(sorted(&rows, by_value(false)), ["a", "b", "space/100", "space/9", "space/50"]);
        assert_eq!(sorted(&rows, by_value(true)), ["b", "a", "space/50", "space/9", "space/100"]);
    }

    #[test]
    fn tri_is_checked_empty_or_mixed() {
        let (a, b) = (true, false);
        assert_eq!(tri(&[&a, &a], |v| *v), Some(true));
        assert_eq!(tri(&[&b, &b], |v| *v), Some(false));
        assert_eq!(tri(&[&a, &b], |v| *v), None);
    }

    /// The top + Create variable never overlaps the sort or runs past the row: the search field
    /// narrows first, and a button that still doesn't fit (a small screen, a long translation) is left out.
    #[test]
    fn the_top_create_button_fits_beside_the_sort_or_is_left_out() {
        let mut shown = Vec::new();
        for row in (100..1200).step_by(10).map(|r| r as f32) {
            for create in [100.0, 180.0, 320.0] {
                let (field, fits) = header_widths(row, create);
                let right_of_sort = 16.0 + field + 8.0 + 120.0 + 16.0;
                if fits {
                    assert!(right_of_sort + create + 16.0 <= row + 0.01, "row {row}, button {create}");
                }
                shown.push(((row, create), fits, field));
            }
        }
        // A wide row keeps the full search field and shows even a long label; a narrow one shows no top button.
        assert!(shown.iter().any(|&((_, c), fits, field)| c == 320.0 && fits && field == 220.0));
        assert!(shown.iter().any(|&((r, _), fits, _)| r < 300.0 && !fits));
        // The 600-point window's table (399 points) shows the English-sized button, with a narrower field.
        let (field, fits) = header_widths(399.0, 110.0);
        assert!(fits && field < 220.0, "{field} {fits}");
    }

    #[test]
    fn tri_of_no_variables_is_not_checked() {
        let none: [&bool; 0] = [];
        assert_eq!(tri(&none, |v| *v), Some(false));
    }

    #[test]
    fn groups_include_parents_once_and_sorted() {
        let names = ["space/sm", "space/md", "color/brand/blue", "color/text", "plain", "color/brand/red"];
        assert_eq!(groups(names.into_iter()), ["color", "color/brand", "space"]);
        assert!(groups(["a", "b"].into_iter()).is_empty());
    }

    /// The renames of group `g` among `names` (numbers in one collection) typed as `new`, by name.
    fn renames(names: &[&str], g: &str, new: &str) -> Option<(String, Vec<(String, String)>)> {
        let mut s = figcraft_engine::Session::new();
        s.execute("variable.createCollection", &serde_json::json!({"name": "Theme"})).unwrap();
        for n in names {
            s.execute("variable.create", &serde_json::json!({"collection": "Theme", "name": n, "type": "number", "value": 1})).unwrap();
        }
        let vars = &s.doc().unwrap().variables.variables;
        let members: Vec<_> = vars.iter().collect();
        let (renamed, moves) = group_renames(&members, g, new)?;
        let by_name = |id: &str| vars.iter().find(|v| v.id == id).unwrap().name.clone();
        Some((renamed, moves.into_iter().map(|(id, n)| (by_name(&id), n)).collect()))
    }

    #[test]
    fn a_slash_in_a_group_rename_nests_the_group_keeping_its_parent() {
        let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(
            renames(&["Orange/100", "Orange/200", "Blue/100"], "Orange", "Palette/Orange"),
            Some(("Palette/Orange".into(), vec![pair("Orange/100", "Palette/Orange/100"), pair("Orange/200", "Palette/Orange/200")]))
        );
        assert_eq!(
            renames(&["a/b/x"], "a/b", " / Warm //  c / "),
            Some(("a/Warm/c".into(), vec![pair("a/b/x", "a/Warm/c/x")])),
            "parts are trimmed, empty parts dropped, and the parent stays"
        );
    }

    #[test]
    fn a_group_rename_to_nothing_or_to_itself_does_nothing() {
        for new in ["", "  ", "/", " / // ", "Orange", " Orange ", "/Orange/"] {
            assert_eq!(renames(&["Orange/100"], "Orange", new), None, "{new:?}");
        }
        assert_eq!(renames(&["a/b/x"], "a/b", "b/"), None);
    }

    fn dropped(names: &[&str], g: &str, onto: &str) -> Option<(String, Vec<(String, String)>)> {
        let mut s = figcraft_engine::Session::new();
        s.execute("variable.createCollection", &serde_json::json!({"name": "Theme"})).unwrap();
        for n in names {
            s.execute("variable.create", &serde_json::json!({"collection": "Theme", "name": n, "type": "number", "value": 1})).unwrap();
        }
        let vars = &s.doc().unwrap().variables.variables;
        let members: Vec<_> = vars.iter().collect();
        let (to, moves) = group_drop(&members, g, onto)?;
        let by_name = |id: &str| vars.iter().find(|v| v.id == id).unwrap().name.clone();
        Some((to, moves.into_iter().map(|(id, n)| (by_name(&id), n)).collect()))
    }

    #[test]
    fn a_group_dropped_where_its_name_is_taken_takes_the_next_number_and_never_merges() {
        let (to, moves) = dropped(&["brand/primary", "color/brand/primary"], "color/brand", "").unwrap();
        assert_eq!(to, "brand 2");
        assert_eq!(moves, [("color/brand/primary".to_string(), "brand 2/primary".to_string())]);
        assert_eq!(dropped(&["color/brand/primary"], "color/brand", "color"), None, "already there");
        // Names are kept trimmed, so a group dropped on ` B ` lands in `B`.
        let (to, _) = dropped(&["A/g/x", " B /y", "B/g/z"], "A/g", " B ").unwrap();
        assert_eq!(to, "B/g 2");
        assert_eq!(dropped(&["B/g/z", " B /y"], "B/g", " B "), None, "it would keep its name");
    }

    #[test]
    fn a_drop_that_would_make_a_name_too_long_to_keep_does_nothing() {
        // A group whose path leaves room for a short name under it, not a longer one.
        let deep = "b".repeat(figcraft_engine::cmd::variables::NAME_MAX - 3);
        let (kept, cut) = (format!("{deep}/z"), "a/xyz");
        assert_eq!(dropped(&[&kept, cut], "a", &deep), None, "a group would be cut");
        let mut s = figcraft_engine::Session::new();
        s.execute("variable.createCollection", &serde_json::json!({"name": "Theme"})).unwrap();
        for n in [kept.as_str(), cut, "a/q"] {
            s.execute("variable.create", &serde_json::json!({"collection": "Theme", "name": n, "type": "number", "value": 1})).unwrap();
        }
        let vars = &s.doc().unwrap().variables;
        let id = |n: &str| vars.variables.iter().find(|v| v.name == n).unwrap().id.clone();
        let coll = &vars.collections[0];
        assert_eq!(super::drop_plan(vars, coll, &[id(cut)], &deep, None), None, "a variable would be cut");
        assert!(super::drop_plan(vars, coll, &[id("a/q")], &deep, None).is_some(), "a short name fits");
    }

    #[test]
    fn a_group_drop_plans_the_names_the_engine_keeps() {
        // `variable.create` keeps a name as typed; `variable.update` trims each part.
        let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(
            dropped(&["A/ brand /x", "B/brand/y"], "A/ brand ", "B"),
            Some(("B/brand 2".into(), vec![pair("A/ brand /x", "B/brand 2/x")])),
            "trimmed, `brand` is taken in B"
        );
        assert_eq!(dropped(&["A/g/x", "A/g/ x"], "A/g", "B"), None, "two names would become one");
        assert_eq!(dropped(&["A/g/x", "A/g/"], "A/g", "B"), None, "a name would land beside the group");
    }

    #[test]
    fn a_group_drop_keeps_each_variable_in_its_subgroup() {
        // Trimmed, a name ending in `/` would move up out of its subgroup.
        assert_eq!(dropped(&["A/g/x", "A/g/sub/"], "A/g", "B"), None, "`B/g/sub` would be in `B/g`, not in `sub`");
        assert_eq!(dropped(&["A/g/x", "A/g/"], "A", "B"), None, "`B/A/g` would be in `B/A`, not in `g`");
        let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(
            dropped(&["A/g/ s /x"], "A/g", "B"),
            Some(("B/g".into(), vec![pair("A/g/ s /x", "B/g/s/x")])),
            "a trimmed subgroup is still the subgroup"
        );
    }

    #[test]
    fn a_group_moved_into_its_own_subgroup_renames_the_deeper_names_first() {
        let (_, moves) = renames(&["Orange/100", "Orange/Warm/100"], "Orange", "Orange/Warm").unwrap();
        let order: Vec<&str> = moves.iter().map(|(old, _)| old.as_str()).collect();
        assert_eq!(order, ["Orange/Warm/100", "Orange/100"]);
    }

    /// The new names `drop_plan` gives the variables named `moved` of `s`'s "Theme" dropped in
    /// group `g`; None when it refuses the drop.
    fn planned(s: &Session, moved: &[&str], g: &str) -> Option<Vec<String>> {
        let vars = &s.doc().unwrap().variables;
        let ids: Vec<String> = moved.iter().map(|n| vars.variables.iter().find(|v| v.name == *n).unwrap().id.clone()).collect();
        let steps = drop_plan(vars, &vars.collections[0], &ids, g, None)?;
        Some(steps.iter().filter_map(|c| c["params"]["name"].as_str().map(str::to_string)).collect())
    }

    #[test]
    fn a_drop_plans_the_names_the_engine_keeps() {
        // `variable.create` keeps a name as typed; `variable.update` trims each part.
        let s = theme(&[("space/x", 1.0), ("a/ x ", 1.0), ("b/y/", 1.0)]);
        assert_eq!(planned(&s, &["a/ x "], "space"), Some(vec!["space/x 2".to_string()]), "trimmed, `x` is taken there");
        // A name with nothing after its last slash would land beside the group, not in it.
        assert_eq!(planned(&s, &["b/y/"], "space"), None);
    }

    /// The new names the variables named `picked` (in table order) of `names` get in a new group.
    fn newly_grouped(names: &[&str], picked: &[&str]) -> Option<Vec<String>> {
        let s = theme(&names.iter().map(|n| (*n, 0.0)).collect::<Vec<_>>());
        let vars = &s.ds().unwrap().doc.variables;
        let picked: Vec<_> = picked.iter().map(|n| vars.variables.iter().find(|v| v.name == *n).unwrap()).collect();
        let (_, steps) = new_group(vars, &vars.collections[0], &picked)?;
        Some(steps.iter().map(|s| s["params"]["name"].as_str().unwrap().to_string()).collect())
    }

    #[test]
    fn a_new_group_goes_into_the_first_ones_group_under_a_free_name_and_takes_them_all() {
        let got = |names: &[&str], picked: &[&str]| newly_grouped(names, picked).unwrap();
        assert_eq!(got(&["color/red", "space/4"], &["color/red", "space/4"]), ["color/New group/red", "color/New group/4"]);
        assert_eq!(got(&["color/red", "a"], &["a", "color/red"]), ["New group/red", "New group/a"], "the top level is first in the table");
        assert_eq!(got(&["color/brand/a"], &["color/brand/a"]), ["color/brand/New group/a"]);
        assert_eq!(got(&["a", "New group/b", "New group 2"], &["a"]), ["New group 3/a"], "a group and a variable hold the first two names");
        assert_eq!(got(&["color/a", "New group/b"], &["color/a"]), ["color/New group/a"], "free in this parent");
        assert_eq!(got(&["color/4", "space/4"], &["color/4", "space/4"]), ["color/New group/4", "color/New group/4 2"], "none is left out");
        // Names are kept trimmed, so a group made in ` b ` is in `b`.
        assert_eq!(got(&[" b /y", "b/New group/z"], &[" b /y"]), ["b/New group 2/y"]);
        assert_eq!(newly_grouped(&[&format!("{}/a", "g".repeat(495))], &[&format!("{}/a", "g".repeat(495))]), None, "the name would be cut");
    }

    #[test]
    fn a_drop_refuses_a_name_too_long_to_keep() {
        // A group whose path leaves room for a short name under it, not a longer one.
        let deep = "b".repeat(figcraft_engine::cmd::variables::NAME_MAX - 3);
        let kept = format!("{deep}/z");
        let s = theme(&[(&kept, 1.0), ("a/xyz", 1.0), ("a/q", 1.0)]);
        assert_eq!(planned(&s, &["a/xyz"], &deep), None, "the name would be cut");
        assert_eq!(planned(&s, &["a/q"], &deep), Some(vec![format!("{deep}/q")]), "a short name fits");
    }

    #[test]
    fn a_drop_that_keeps_the_order_the_table_shows_does_nothing() {
        // `color` shows red, then blue; `space/small` is stored between them.
        let s = theme(&[("color/red", 1.0), ("space/small", 1.0), ("color/blue", 1.0)]);
        let vars = &s.doc().unwrap().variables;
        let find = |n: &str| vars.variables.iter().find(|v| v.name == n).unwrap();
        let blue = vec![find("color/blue").id.clone()];
        let coll = &vars.collections[0];
        assert_eq!(drop_plan(vars, coll, &blue, "color", Some((find("color/red"), true))), None, "blue is already just below red");
        assert!(drop_plan(vars, coll, &blue, "color", Some((find("color/red"), false))).is_some(), "above red it moves");
    }

    #[test]
    fn number_formula_parser_handles_operators_literals_and_disambiguation() {
        let mut s = theme(&[("radius/control", 8.0), ("space/pad", 2.0), ("space/base", 4.0)]);
        s.execute("variable.createCollection", &json!({"name": "Brand"})).unwrap();
        s.execute("variable.create", &json!({"collection": "Brand", "name": "radius/control", "type": "number", "value": 16})).unwrap();
        let vars = &s.doc().unwrap().variables;
        let theme_id = &vars.collections[0].id;
        let brand_id = &vars.collections[1].id;
        let id_in = |coll: &str, name: &str| vars.variables.iter().find(|v| v.collection == coll && v.name == name).unwrap().id.clone();
        let t_ctrl = id_in(theme_id, "radius/control");
        let b_ctrl = id_in(brand_id, "radius/control");
        let pad = id_in(theme_id, "space/pad");
        let base = id_in(theme_id, "space/base");

        // Standard add with slash in variable name; prefers current collection on duplicate name.
        assert_eq!(
            super::parse_number_formula("{radius/control} + 4", vars, theme_id).unwrap(),
            json!({"calc": {"op": "add", "args": [{"variable": t_ctrl}, {"literal": 4.0}]}})
        );
        // Disambiguated `name (Collection)` picks the other collection's variable.
        assert_eq!(
            super::parse_number_formula("{radius/control (Brand)} - {space/pad}", vars, theme_id).unwrap(),
            json!({"calc": {"op": "sub", "args": [{"variable": b_ctrl}, {"variable": pad}]}})
        );
        // Multi-digit decimal, decimal comma, `px`, Unicode operators, negative literal, literal on left.
        assert_eq!(
            super::parse_number_formula("{space/base} × 2.5px", vars, theme_id).unwrap(),
            json!({"calc": {"op": "mul", "args": [{"variable": base}, {"literal": 2.5}]}})
        );
        assert_eq!(
            super::parse_number_formula("-12,5 + {space/base}", vars, theme_id).unwrap(),
            json!({"calc": {"op": "add", "args": [{"literal": -12.5}, {"variable": base}]}})
        );
        assert_eq!(
            super::parse_number_formula("{space/base}÷-2", vars, theme_id).unwrap(),
            json!({"calc": {"op": "div", "args": [{"variable": base}, {"literal": -2.0}]}})
        );
        // Malformed inputs fail cleanly.
        for bad in ["{radius/control}", "{radius/control} +", "{radius/control + 4", "{radius/control} + 4 + 2", "{} + 4"] {
            assert!(super::parse_number_formula(bad, vars, theme_id).is_err(), "expected error for {bad:?}");
        }
    }
}
