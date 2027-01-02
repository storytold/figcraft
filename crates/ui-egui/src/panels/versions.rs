//! The Version history panel, shown in the left sidebar in place of Pages and Layers: save a
//! version (title and description), the history newest first under the current version, and per
//! version Restore, Compare (with the current version or the one before it), Rename, Duplicate and
//! Delete. Clicking a version shows it on the canvas
//! (read-only, with a banner to restore it or go back); clicking Current version goes back. Above
//! the history, the file's branches: create one, open one, review and merge, archive.

use crate::controls::EditorUi as _;
use egui::{CornerRadius, Id, Rect, Sense, Stroke, Ui, pos2, vec2};
use figcraft_engine::branches::BranchState;
use serde_json::json;

use crate::FigApp;
use crate::a11y::Tip;
use crate::i18n::{tr, trf, trn};
use crate::icons::{self, Icon};
use crate::theme::{Tokens, regular, semibold};
use crate::widgets::{self, flip_rect, flip_x, rtl, start_align};

/// Version panel state.
#[derive(Default)]
pub struct VersionUi {
    pub open: bool,
    /// The save form (new version) or the edit form of a version.
    pub form: Option<Form>,
    /// The version waiting for delete confirmation.
    pub confirm_delete: Option<String>,
    /// Runs of autosaves shown unfolded (keyed by their newest version's id).
    pub open_groups: std::collections::BTreeSet<String>,
}

/// Title and description being written; `id` is the version being edited (`None` = a new one).
/// A new branch's form has a name only.
pub struct Form {
    pub id: Option<String>,
    pub name: String,
    pub description: String,
    pub branch: bool,
    focus: bool,
}

impl Form {
    fn new(id: Option<String>, name: &str, description: &str) -> Self {
        Self { id, name: name.to_string(), description: description.to_string(), branch: false, focus: true }
    }

    fn branch() -> Self {
        Self { branch: true, ..Self::new(None, "", "") }
    }
}

/// Open the panel (File ▸ Show version history).
pub fn open(app: &mut FigApp) {
    app.ui.versions.open = true;
    app.ui.open_left_panel();
    app.ui.left_tab = crate::LeftTab::File;
}

/// Open the panel with the save form (File ▸ Save to version history…).
pub fn start_save(app: &mut FigApp) {
    open(app);
    app.ui.versions.confirm_delete = None;
    app.ui.versions.form = Some(Form::new(None, "", ""));
}

/// Open the panel with the new branch form (File ▸ Create branch…).
pub fn start_branch(app: &mut FigApp) {
    open(app);
    app.ui.versions.confirm_delete = None;
    app.ui.versions.form = Some(Form::branch());
}

/// One branch as listed.
struct BranchRow {
    id: String,
    name: String,
    time: u64,
    state: BranchState,
}

/// One version as listed.
struct Row {
    id: String,
    name: String,
    description: String,
    time: u64,
    auto: bool,
}

enum Action {
    Close,
    Preview(String),
    ExitPreview,
    ToggleGroup(String),
    New,
    Submit,
    CancelForm,
    Restore(String),
    /// Compare a version (from) with a later one, or the current file (`None`).
    Compare(String, Option<String>),
    Edit(String),
    Duplicate(String),
    AskDelete(String),
    Delete(String),
    CancelDelete,
    NewBranch,
    BranchFrom(String),
    OpenBranch(String),
    ReviewBranch(String),
    ArchiveBranch(String),
}

const DOT_X: f32 = 20.0;
const TEXT_X: f32 = 36.0;

pub fn panel(app: &mut FigApp, ui: &mut Ui) {
    let t = Tokens::get(ui.ctx());
    let w = ui.available_width();
    let mut action = None;

    // Header: title, save, close (mirrored: the title on the right, the buttons on the left).
    let (head, _) = ui.allocate_exact_size(vec2(w, 48.0), Sense::hover());
    let rtl = rtl(ui);
    let title_at = pos2(flip_x(rtl, head, head.min.x + 16.0), head.center().y);
    ui.painter().text(title_at, start_align(rtl), tr("Version history"), semibold(13.0), t.text);
    let end = if rtl { egui::Layout::left_to_right(egui::Align::Center) } else { egui::Layout::right_to_left(egui::Align::Center) };
    let mut bar = ui.new_child(egui::UiBuilder::new().max_rect(head.shrink2(vec2(12.0, 12.0))).layout(end));
    if icons::button(&mut bar, Icon::Close, 24.0, false, tr("Close version history")).clicked() {
        action = Some(Action::Close);
    }
    let new_open = app.ui.versions.form.as_ref().is_some_and(|f| f.id.is_none() && !f.branch);
    let tip = trf("Save version  {key}", &[("key", &crate::toolbar::pretty_shortcut("Alt+Cmd+S"))]);
    if icons::button(&mut bar, Icon::Plus, 24.0, new_open, &tip).clicked() {
        action = Some(Action::New);
    }
    ui.painter().line_segment([head.left_bottom(), head.right_bottom()], Stroke::new(1.0, t.border));

    if let Some(f) = app.ui.versions.form.as_mut().filter(|f| f.id.is_none() && !f.branch) {
        ui.add_space(12.0);
        if let Some(a) = form(ui, f, tr("Save"), 16.0) {
            action = Some(a);
        }
        ui.add_space(12.0);
        widgets::separator(ui);
    }

    let rows: Vec<Row> = app
        .session
        .ds()
        .map(|ds| {
            ds.versions
                .iter()
                .rev()
                .map(|v| Row { id: v.id.clone(), name: v.name.clone(), description: v.description.clone(), time: v.time, auto: v.auto })
                .collect()
        })
        .unwrap_or_default();
    let previewing = app.session.ds().ok().and_then(|ds| ds.preview.as_ref().map(|p| p.id.clone()));
    let can_branch =
        app.session.ds().is_ok_and(|ds| ds.branch_of.is_none()) && !app.session.live().status.active() && app.session.live().client().is_none();
    // The branches of the file shown, or of the file a branch tab belongs to.
    let branches: Vec<BranchRow> = app
        .session
        .docs
        .get(figcraft_engine::branches::file_tab(&app.session))
        .map(|m| m.branches.iter().map(|b| BranchRow { id: b.id.clone(), name: b.name.clone(), time: b.time, state: b.state }).collect())
        .unwrap_or_default();
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.add_space(widgets::SECTION_PAD);
        if widgets::section_header(ui, tr("Branches"), &[(Icon::Plus, tr("Create branch"))], false).is_some() {
            action = Some(Action::NewBranch);
        }
        if let Some(f) = app.ui.versions.form.as_mut().filter(|f| f.branch) {
            if let Some(a) = form(ui, f, tr("Create"), 16.0) {
                action = Some(a);
            }
            ui.add_space(8.0);
        }
        ui.spacing_mut().item_spacing.y = 0.0;
        for b in &branches {
            if let Some(a) = branch_row(ui, b) {
                action = Some(a);
            }
        }
        if branches.is_empty() {
            widgets::note(
                ui,
                tr("No branches. A branch is a copy of the file to try changes in, then review and merge."),
                Tokens::get(ui.ctx()).text_secondary,
            );
        }
        ui.add_space(8.0);
        widgets::separator(ui);
        // Rows touch so the timeline is continuous.
        ui.add_space(4.0);
        if current_row(ui, !rows.is_empty(), previewing.is_none()) {
            action = Some(Action::ExitPreview);
        }
        let last = rows.len().saturating_sub(1);
        let mut i = 0;
        let mut group_end = 0;
        while let Some(row) = rows.get(i) {
            // Two or more autosaves in a row fold into one line (open while one of them is shown).
            if i >= group_end {
                let run = rows.iter().skip(i).take_while(|r| r.auto).count();
                if run >= 2 {
                    group_end = i + run;
                    let open = app.ui.versions.open_groups.contains(&row.id)
                        || rows.iter().skip(i).take(run).any(|r| previewing.as_deref() == Some(r.id.as_str()));
                    if autosave_group(ui, run, open, group_end > last && !open) {
                        action = Some(Action::ToggleGroup(row.id.clone()));
                    }
                    if !open {
                        i = group_end;
                        continue;
                    }
                }
            }
            let a = if app.ui.versions.confirm_delete.as_deref() == Some(row.id.as_str()) {
                inline_row(ui, i == last, |ui| confirm_row(ui, row))
            } else if let Some(f) = app.ui.versions.form.as_mut().filter(|f| f.id.as_deref() == Some(row.id.as_str())) {
                inline_row(ui, i == last, |ui| form(ui, f, tr("Save"), TEXT_X))
            } else {
                let previous = rows.get(i + 1).map(|r| r.id.as_str());
                version_row(ui, row, previous, i == last, previewing.as_deref() == Some(row.id.as_str()), can_branch)
            };
            if a.is_some() {
                action = a;
            }
            i += 1;
        }
        if rows.is_empty() {
            ui.add_space(8.0);
            start_row(ui, |ui| {
                ui.add_space(16.0);
                ui.add(
                    crate::controls::Caption::new(
                        egui::RichText::new(tr("No saved versions yet. Save a version to mark a point in your work you can come back to."))
                            .font(regular(11.0))
                            .color(t.text_secondary),
                    )
                    .wrap(),
                );
            });
        }
        ui.add_space(16.0);
    });
    if let Some(a) = action {
        act(app, a, &rows);
    }
}

fn act(app: &mut FigApp, a: Action, rows: &[Row]) {
    let st = &mut app.ui.versions;
    let name_of = |id: &str| rows.iter().find(|r| r.id == id).map(|r| r.name.clone()).unwrap_or_default();
    match a {
        Action::Close => {
            *st = VersionUi::default();
            app.run("version.exitPreview", json!({}));
        }
        Action::Preview(id) => {
            app.run("version.preview", json!({"id": id}));
        }
        Action::ExitPreview => {
            app.run("version.exitPreview", json!({}));
        }
        Action::ToggleGroup(id) => {
            if !st.open_groups.remove(&id) {
                st.open_groups.insert(id);
            }
        }
        Action::New => {
            st.confirm_delete = None;
            st.form = if st.form.as_ref().is_some_and(|f| f.id.is_none() && !f.branch) { None } else { Some(Form::new(None, "", "")) };
        }
        Action::NewBranch => {
            st.confirm_delete = None;
            st.form = if st.form.as_ref().is_some_and(|f| f.branch) { None } else { Some(Form::branch()) };
        }
        Action::BranchFrom(id) => {
            let name = trf("Branch from {name}", &[("name", &name_of(&id))]);
            if app.run("branch.create", json!({"version": id, "name": name})).is_some() {
                app.toast(trf("Opened “{name}” in a new tab", &[("name", &name)]));
            }
        }
        Action::OpenBranch(id) => {
            app.run("branch.open", json!({"id": id}));
        }
        Action::ReviewBranch(id) => crate::branch_ui::open(app, Some(&id)),
        Action::ArchiveBranch(id) => {
            if app.run("branch.archive", json!({"id": id})).is_some() {
                app.toast(tr("Branch archived"));
            }
        }
        Action::CancelForm => st.form = None,
        Action::CancelDelete => st.confirm_delete = None,
        Action::Edit(id) => {
            st.confirm_delete = None;
            st.form = rows.iter().find(|r| r.id == id).map(|r| Form::new(Some(id.clone()), &r.name, &r.description));
        }
        Action::AskDelete(id) => {
            st.form = None;
            st.confirm_delete = Some(id);
        }
        Action::Submit => {
            let Some(f) = st.form.take() else { return };
            let (cmd, params) = match &f.id {
                _ if f.branch => ("branch.create", json!({"name": f.name.trim()})),
                Some(id) => ("version.rename", json!({"id": id, "name": f.name.trim(), "description": f.description.trim()})),
                None => ("file.saveVersion", json!({"name": f.name.trim(), "description": f.description.trim()})),
            };
            if app.run(cmd, params).is_none() {
                app.ui.versions.form = Some(f);
            }
        }
        Action::Delete(id) => {
            st.confirm_delete = None;
            app.run("version.delete", json!({"id": id}));
        }
        Action::Restore(id) => {
            if app.run("version.restore", json!({"id": id})).is_some() {
                app.toast(trf("Restored “{name}”", &[("name", &name_of(&id))]));
            }
        }
        Action::Compare(from, to) => {
            app.run("version.compare", json!({"from": from, "to": to, "show": true}));
        }
        Action::Duplicate(id) => {
            if app.run("version.duplicate", json!({"id": id})).is_some() {
                app.toast(trf("Opened “{name}” in a new tab", &[("name", &name_of(&id))]));
            }
        }
    }
}

/// Title and description fields with Cancel / `submit` buttons, `indent` from the panel's start
/// edge (its left, or its right when mirrored).
fn form(ui: &mut Ui, f: &mut Form, submit: &str, indent: f32) -> Option<Action> {
    let t = Tokens::get(ui.ctx());
    let mut out = None;
    let field = |ui: &mut Ui, add: &mut dyn FnMut(&mut Ui) -> egui::Response| {
        egui::Frame::NONE.fill(t.field).corner_radius(CornerRadius::same(5)).inner_margin(egui::Margin::symmetric(8, 5)).show(ui, add).inner
    };
    // Mirrored, the indent is on the right and the 16 pt end margin on the left.
    let (left, right) = if rtl(ui) { (16.0, indent) } else { (indent, 16.0) };
    ui.horizontal(|ui| {
        ui.add_space(left);
        ui.vertical(|ui| {
            ui.set_width(ui.available_width() - right);
            let w = ui.available_width() - 16.0;
            let hint = if f.branch { tr("Branch name") } else { tr("Title") };
            let title = field(ui, &mut |ui| {
                ui.add(egui::TextEdit::singleline(&mut f.name).hint_text(hint).font(regular(11.0)).frame(egui::Frame::NONE).desired_width(w))
            });
            crate::a11y::text(&title, hint, &f.name);
            crate::widgets::select_all_on_focus(ui, &title, &f.name);
            if std::mem::take(&mut f.focus) {
                title.request_focus();
            }
            ui.add_space(8.0);
            let desc = if f.branch {
                title.clone()
            } else {
                field(ui, &mut |ui| {
                    ui.add(
                        egui::TextEdit::multiline(&mut f.description)
                            .hint_text(tr("Describe what changed"))
                            .font(regular(11.0))
                            .frame(egui::Frame::NONE)
                            .desired_rows(3)
                            .desired_width(w),
                    )
                })
            };
            let (enter, cmd_enter, esc) = ui.input(|i| {
                (i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Enter) && i.modifiers.command, i.key_pressed(egui::Key::Escape))
            });
            let editing_existing = f.id.is_some();
            let can_submit = !editing_existing || !f.name.trim().is_empty();
            if esc && (title.has_focus() || title.lost_focus() || desc.has_focus() || desc.lost_focus()) {
                out = Some(Action::CancelForm);
            } else if can_submit && ((title.lost_focus() && enter) || (desc.has_focus() && cmd_enter)) {
                out = Some(Action::Submit);
            }
            ui.add_space(8.0);
            match buttons(ui, submit, can_submit) {
                Some(true) => out = Some(Action::Submit),
                Some(false) => out = Some(Action::CancelForm),
                None => {}
            }
        });
    });
    out
}

/// The timeline's line and dot for a row (`top`/`bottom`: the line continues above/below;
/// `current`: the current version's row, with the background it is painted).
fn timeline(ui: &Ui, r: Rect, dot_y: f32, top: bool, bottom: bool, current: Option<egui::Color32>) {
    let t = Tokens::get(ui.ctx());
    let x = flip_x(rtl(ui), r, r.min.x + DOT_X);
    let p = ui.painter();
    let line = Stroke::new(1.0, t.border_strong);
    if top {
        p.line_segment([pos2(x, r.min.y), pos2(x, dot_y)], line);
    }
    if bottom {
        p.line_segment([pos2(x, dot_y), pos2(x, r.max.y)], line);
    }
    if let Some(ground) = current {
        p.circle_filled(pos2(x, dot_y), 4.0, crate::theme::accent_mark(&t, ground));
    } else {
        p.circle(pos2(x, dot_y), 3.5, t.panel, line);
    }
}

/// The current version's row (`active` when it's what the canvas shows); true when clicked.
fn current_row(ui: &mut Ui, more: bool, active: bool) -> bool {
    let t = Tokens::get(ui.ctx());
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
    let ground = if active {
        t.selected_row
    } else if resp.hovered() {
        t.hover
    } else {
        t.panel
    };
    if ground != t.panel {
        ui.painter().rect_filled(r, CornerRadius::ZERO, ground);
    }
    timeline(ui, r, r.center().y, false, more, Some(ground));
    let rtl = rtl(ui);
    ui.painter().text(pos2(flip_x(rtl, r, r.min.x + TEXT_X), r.center().y), start_align(rtl), tr("Current version"), semibold(11.0), t.text);
    !active && resp.on_hover_text(tr("Back to the current version")).clicked()
}

/// Draw one version row with timeline, name, time, up to three description lines and a
/// more/context menu; returns the chosen preview, restore, compare, edit, duplicate or delete
/// action. `previous`: the version saved before this one, if any.
fn version_row(ui: &mut Ui, row: &Row, previous: Option<&str>, last: bool, previewing: bool, can_branch: bool) -> Option<Action> {
    let t = Tokens::get(ui.ctx());
    let w = ui.available_width();
    let text_w = (w - TEXT_X - 36.0).max(40.0);
    // Up to three lines of description, then an ellipsis.
    let desc = (!row.description.is_empty()).then(|| {
        let mut job = egui::text::LayoutJob::simple(row.description.clone(), regular(11.0), t.text, text_w);
        job.wrap.max_rows = 3;
        ui.painter().layout_job(job)
    });
    let desc_h = desc.as_ref().map(|g| g.size().y + 4.0).unwrap_or(0.0);
    let (r, resp) = ui.allocate_exact_size(vec2(w, 50.0 + desc_h), Sense::click());
    let hovered = ui.rect_contains_pointer(r);
    if previewing {
        ui.painter().rect_filled(r, CornerRadius::ZERO, t.selected_row);
    } else if hovered {
        ui.painter().rect_filled(r, CornerRadius::ZERO, t.hover);
    }
    let name_y = r.min.y + 17.0;
    timeline(ui, r, name_y, true, !last, None);
    // Mirrored, the name, time and description run from the right and the menu is on the left.
    let rtl = rtl(ui);
    let clip = flip_rect(rtl, r, Rect::from_min_max(pos2(r.min.x + TEXT_X, r.min.y), pos2(r.min.x + TEXT_X + text_w, r.max.y)));
    let start = if rtl { clip.max.x } else { clip.min.x };
    let p = ui.painter().with_clip_rect(clip);
    crate::bidi::paint_name_from(&p, pos2(start, name_y), rtl, &row.name, semibold(11.0), t.text, text_w);
    p.text(pos2(start, name_y + 16.0), start_align(rtl), crate::comments::ago_long(row.time), regular(11.0), t.text_secondary);
    if let Some(g) = desc {
        let x = if rtl { start - g.size().x } else { start };
        p.galley(pos2(x, name_y + 26.0), g, t.text);
    }
    let mut out = None;
    // More menu (on hover), also on right-click.
    let br = Rect::from_center_size(pos2(flip_x(rtl, r, r.max.x - 22.0), name_y), vec2(24.0, 24.0));
    let more = ui.interact(br, Id::unique(("version_more", &row.id)), Sense::click());
    let menu_open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&more));
    if hovered || menu_open || more.has_focus() {
        if more.hovered() || menu_open {
            ui.painter().rect_filled(br, CornerRadius::same(5), t.pressed);
        }
        icons::paint(ui.painter(), crate::widgets::icon_glyph_rect(br), Icon::Dots, t.icon);
    }
    let more = more.tip(tr("More"));
    crate::a11y::menu_button(&more, &trf("More actions for {name}", &[("name", &row.name)]), menu_open);
    let mut menu = |ui: &mut Ui| {
        let mut items = vec![
            (tr("Restore this version"), Action::Restore(row.id.clone())),
            (tr("Compare with current version"), Action::Compare(row.id.clone(), None)),
        ];
        if let Some(p) = previous {
            items.push((tr("Compare with previous version"), Action::Compare(p.to_string(), Some(row.id.clone()))));
        }
        if can_branch {
            items.push((tr("Create branch from this version"), Action::BranchFrom(row.id.clone())));
        }
        items.extend([
            (tr("Rename"), Action::Edit(row.id.clone())),
            (tr("Duplicate"), Action::Duplicate(row.id.clone())),
            (tr("Delete"), Action::AskDelete(row.id.clone())),
        ]);
        for (label, a) in items {
            if crate::right::menu_item(ui, label, "") {
                out = Some(a);
                ui.close();
            }
        }
    };
    crate::right::menu_popup(&more).show(&mut menu);
    crate::right::context_popup(&resp).show(&mut menu);
    if resp.double_clicked() {
        out = Some(Action::Edit(row.id.clone()));
    } else if resp.clicked() && !previewing && out.is_none() {
        out = Some(Action::Preview(row.id.clone()));
    }
    out
}

/// A branch: its name and state; a click opens it, its More menu reviews or archives it.
fn branch_row(ui: &mut Ui, b: &BranchRow) -> Option<Action> {
    let t = Tokens::get(ui.ctx());
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::click());
    let resp = resp.tip(tr("Open branch"));
    crate::a11y::list_item(&resp, &trf("Branch {name}", &[("name", &b.name)]), false);
    let hovered = ui.rect_contains_pointer(r);
    if hovered {
        ui.painter().rect_filled(r, CornerRadius::ZERO, t.hover);
    }
    let active = b.state == BranchState::Active;
    let state = match b.state {
        BranchState::Active => tr("Active"),
        BranchState::Merged => tr("Merged"),
        BranchState::Archived => tr("Archived"),
    };
    // Mirrored, the name and state run from the right and the menu is on the left.
    let rtl = rtl(ui);
    let clip = flip_rect(rtl, r, Rect::from_min_max(pos2(r.min.x + 16.0, r.min.y), pos2(r.max.x - 40.0, r.max.y)));
    let start = if rtl { clip.max.x } else { clip.min.x };
    let p = ui.painter().with_clip_rect(clip);
    let name_colour = if active { t.text } else { t.text_secondary };
    crate::bidi::paint_name_from(&p, pos2(start, r.min.y + 15.0), rtl, &b.name, semibold(11.0), name_colour, clip.width());
    let sub = format!("{state} · {}", crate::comments::ago_long(b.time));
    p.text(pos2(start, r.min.y + 31.0), start_align(rtl), sub, regular(11.0), t.text_secondary);
    let mut out = None;
    let br = Rect::from_center_size(pos2(flip_x(rtl, r, r.max.x - 22.0), r.min.y + 15.0), vec2(24.0, 24.0));
    let more = ui.interact(br, Id::unique(("branch_more", &b.id)), Sense::click());
    let menu_open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&more));
    if hovered || menu_open {
        if more.hovered() || menu_open {
            ui.painter().rect_filled(br, CornerRadius::same(5), t.pressed);
        }
        icons::paint(ui.painter(), crate::widgets::icon_glyph_rect(br), Icon::Dots, t.icon);
    }
    let more = more.tip(tr("More"));
    let mut menu = |ui: &mut Ui| {
        let mut items = vec![(tr("Open"), Action::OpenBranch(b.id.clone())), (tr("Review and merge"), Action::ReviewBranch(b.id.clone()))];
        if active {
            items.push((tr("Archive"), Action::ArchiveBranch(b.id.clone())));
        }
        for (label, a) in items {
            if crate::right::menu_item(ui, label, "") {
                out = Some(a);
                ui.close();
            }
        }
    };
    crate::right::menu_popup(&more).show(&mut menu);
    crate::right::context_popup(&resp).show(&mut menu);
    if resp.clicked() && out.is_none() {
        out = Some(Action::OpenBranch(b.id.clone()));
    }
    out
}

/// While a version is shown: a banner over the canvas naming it, with Restore and Back.
pub fn preview_banner(app: &mut FigApp, ctx: &egui::Context, canvas: Rect) {
    let Some((id, name, time)) = app.session.ds().ok().and_then(|ds| ds.preview.as_ref().map(|p| (p.id.clone(), p.name.clone(), p.time))) else {
        return;
    };
    let t = Tokens::get(ctx);
    let action = widgets::canvas_banner(ctx, Id::unique("version_preview_banner"), canvas, |ui| {
        let mut action = None;
        icons::paint(ui.painter(), Rect::from_center_size(ui.cursor().min + vec2(7.0, 12.0), vec2(14.0, 14.0)), Icon::Clock, t.icon_secondary);
        ui.add_space(20.0);
        ui.caption(egui::RichText::new(trf("Viewing “{name}”", &[("name", &name)])).font(semibold(11.0)).color(t.text));
        ui.caption(egui::RichText::new(crate::comments::ago_long(time)).font(regular(11.0)).color(t.text_secondary));
        ui.add_space(4.0);
        if widgets::button(ui, tr("Back to current"), false, true).clicked() {
            action = Some(false);
        }
        if widgets::button(ui, tr("Restore this version"), true, true).clicked() {
            action = Some(true);
        }
        action
    });
    match action {
        Some(true) => {
            if app.run("version.restore", json!({"id": id})).is_some() {
                app.toast(trf("Restored “{name}”", &[("name", &name)]));
            }
        }
        Some(false) => {
            app.run("version.exitPreview", json!({}));
        }
        None => {}
    }
}

/// The folded line for `n` autosaves in a row; true when clicked (fold / unfold).
fn autosave_group(ui: &mut Ui, n: usize, open: bool, last: bool) -> bool {
    let t = Tokens::get(ui.ctx());
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(r, CornerRadius::ZERO, t.hover);
    }
    timeline(ui, r, r.center().y, true, !last, None);
    let rtl = rtl(ui);
    let chevron = Rect::from_center_size(pos2(flip_x(rtl, r, r.min.x + TEXT_X + 6.0), r.center().y), vec2(12.0, 12.0));
    icons::paint(ui.painter(), chevron, widgets::disclosure_icon(open, rtl), t.icon_secondary);
    let label = trn("{n} autosave versions", n, &[]);
    let x = if rtl { chevron.min.x - 6.0 } else { chevron.max.x + 6.0 };
    ui.painter().text(pos2(x, r.center().y), start_align(rtl), label, regular(11.0), t.text_secondary);
    resp.on_hover_text(if open { tr("Fold autosaves") } else { tr("Show autosaves") }).clicked()
}

/// A row holding a form (rename, delete confirmation), with the timeline running past it.
fn inline_row(ui: &mut Ui, last: bool, add: impl FnOnce(&mut Ui) -> Option<Action>) -> Option<Action> {
    let top = ui.cursor().min.y;
    ui.add_space(8.0);
    let a = add(ui);
    ui.add_space(8.0);
    let r = Rect::from_min_max(pos2(ui.min_rect().min.x, top), pos2(ui.min_rect().max.x, ui.cursor().min.y));
    timeline(ui, r, top + 20.0, true, !last, None);
    a
}

fn confirm_row(ui: &mut Ui, row: &Row) -> Option<Action> {
    let t = Tokens::get(ui.ctx());
    let mut out = None;
    let rtl = rtl(ui);
    let (left, right) = if rtl { (16, TEXT_X as i8) } else { (TEXT_X as i8, 16) };
    egui::Frame::NONE.inner_margin(egui::Margin { left, right, top: 4, bottom: 0 }).show(ui, |ui| {
        // Mirrored, the question's lines end at the right, where the row starts.
        let align = if rtl { egui::Align::Max } else { egui::Align::Min };
        ui.with_layout(egui::Layout::top_down(align), |ui| {
            ui.add(
                crate::controls::Caption::new(
                    egui::RichText::new(trf("Delete “{name}”? This can't be undone.", &[("name", &row.name)])).font(regular(11.0)).color(t.text),
                )
                .wrap(),
            )
        });
        ui.add_space(8.0);
        out = buttons(ui, tr("Delete"), true).map(|delete| if delete { Action::Delete(row.id.clone()) } else { Action::CancelDelete });
    });
    out
}

/// Cancel and `primary` buttons at the row's end (its right, or its left when mirrored):
/// `Some(true)` for the primary one, `Some(false)` for Cancel.
fn buttons(ui: &mut Ui, primary: &str, enabled: bool) -> Option<bool> {
    let size = vec2(ui.available_width(), widgets::FIELD_H);
    let end = if rtl(ui) { egui::Layout::left_to_right(egui::Align::Center) } else { egui::Layout::right_to_left(egui::Align::Center) };
    ui.allocate_ui_with_layout(size, end, |ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let ok = widgets::button(ui, primary, true, enabled).clicked();
        let cancel = widgets::button(ui, tr("Cancel"), false, true).clicked();
        if ok { Some(true) } else { cancel.then_some(false) }
    })
    .inner
}

/// A row laid out from the panel's start edge: from the left, or from the right when mirrored.
fn start_row<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    if rtl(ui) { ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), add).inner } else { ui.horizontal(add).inner }
}

#[cfg(test)]
mod icon_size_tests {
    use super::*;
    use crate::header_icon_size_tests::{painted_rects, paints_icon_at_button_size};

    /// The version and branch rows' More buttons (shown on hover) paint their dots at 16 pt (#2238).
    #[test]
    fn version_and_branch_menus_paint_16pt() {
        let over = Some(pos2(20.0, 20.0));
        let row = Row { id: "v".into(), name: "Draft".into(), description: String::new(), time: 0, auto: false };
        let version = painted_rects(over, |ui| {
            version_row(ui, &row, None, true, false, true);
        });
        assert!(paints_icon_at_button_size(&version, Icon::Dots), "version row menu is not 16 pt");
        let branch = BranchRow { id: "b".into(), name: "Try".into(), time: 0, state: BranchState::Active };
        let branches = painted_rects(over, |ui| {
            branch_row(ui, &branch);
        });
        assert!(paints_icon_at_button_size(&branches, Icon::Dots), "branch row menu is not 16 pt");
    }
}
