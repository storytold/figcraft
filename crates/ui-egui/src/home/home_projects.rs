//! The home screen's project library ([`figcraft_engine::projects`]): All projects, All folders,
//! Favorites and each folder's own page (its files as cards or a table), the sidebar's Favorites,
//! the dialogs that name, rename and delete folders, the library in the home search, and dragging
//! files onto folders. Folders sit side by side, one level deep. Everything acts through the
//! `projects.*` commands: a file on disk is never moved, renamed or deleted from here.

use crate::controls::EditorUi as _;
use std::collections::{HashMap, HashSet};
use std::path::Path;

use egui::{Align2, Color32, CornerRadius, Id, Rect, Response, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use figcraft_engine::file_access::{Access, allowed};
use figcraft_engine::projects::{Favorite, Folder, ProjectFile, Projects};
use serde_json::{Value, json};

use crate::FigApp;
use crate::a11y;
use crate::home::{Section, focus_ring};
use crate::home_recents::{Action, Menu, Shown, Sort, SortKey, View, card_heights, grid_columns};
use crate::i18n::{tr, tr_noop, trf, trn};
use crate::icons::{self, Icon};
use crate::theme::{Tokens, regular, semibold};
use crate::widgets;

/// The preferences' key for the library pages' grid or list (one for all of them).
const VIEW: &str = "projects";
/// The design files Locate and Add file pick.
const PROJECT_EXTENSIONS: &[&str] = &["figcraft", "fig", "sketch"];
/// How long a failed save waits before it is tried again (seconds).
const RETRY_SECS: f64 = 10.0;
/// How many of a folder's files its card shows the pictures of.
const PREVIEWS: usize = 3;

/// The library has files to organise only where there are paths (not in the browser).
pub fn available() -> bool {
    cfg!(not(target_arch = "wasm32"))
}

/// What a library page shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum KindFilter {
    #[default]
    All,
    Folders,
    Design,
    Board,
}

impl KindFilter {
    pub const ALL: [KindFilter; 4] = [KindFilter::All, KindFilter::Folders, KindFilter::Design, KindFilter::Board];

    pub fn id(self) -> &'static str {
        match self {
            KindFilter::All => "all",
            KindFilter::Folders => "folders",
            KindFilter::Design => "design",
            KindFilter::Board => "board",
        }
    }

    pub fn parse(id: &str) -> Option<KindFilter> {
        KindFilter::ALL.into_iter().find(|k| k.id() == id)
    }

    fn label(self) -> &'static str {
        match self {
            KindFilter::All => tr_noop("All types"),
            KindFilter::Folders => tr_noop("Folders"),
            KindFilter::Design => tr_noop("Design files"),
            KindFilter::Board => tr_noop("Boards"),
        }
    }

    fn folders(self) -> bool {
        matches!(self, KindFilter::All | KindFilter::Folders)
    }

    fn files(self) -> bool {
        self != KindFilter::Folders
    }
}

/// A dialog of the library open on the home screen.
#[derive(Clone, Debug, PartialEq)]
pub enum Dialog {
    /// A new folder; `files` go in it once it's made.
    NewFolder {
        name: String,
        files: Vec<String>,
    },
    Rename {
        id: String,
        name: String,
    },
    Delete {
        id: String,
    },
    /// Remove files from the library (they stay on disk).
    Forget {
        paths: Vec<String>,
    },
}

/// The library's own state on the home screen.
#[derive(Default)]
pub struct ProjectsUi {
    /// What is known about the files the library pages show (their pictures, their dates).
    pub files: crate::home_recents::Recents,
    /// The folders whose cards were in view when the grid was last drawn: only their files'
    /// pictures are read.
    preview_folders: HashSet<String>,
    pub kind: KindFilter,
    /// The filter typed on a library page (the page's own items only).
    pub filter: String,
    pub dialog: Option<Dialog>,
    /// The dialog's field takes the keyboard when it opens.
    focus_dialog: bool,
    /// The sidebar's Favorites folded away.
    pub favorites_closed: bool,
    /// When saving the library last failed (input time), so it isn't tried every frame.
    failed: Option<f64>,
    /// Another app window saved the library since this one read it: which one to keep is asked,
    /// and nothing is saved meanwhile.
    pub changed: bool,
    /// Closing the last window couldn't keep the library's changes: why, while that is asked.
    pub quit_unsaved: Option<String>,
    /// The person chose to quit without them.
    pub quit_anyway: bool,
}

/// Why the library wasn't kept ([`crate::Services::save_projects`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProjectsNotSaved {
    /// It couldn't be written, or mustn't be: why.
    Failed(String),
    /// Another app window saved it since this one last read or kept it: nothing was written.
    Changed,
}

impl ProjectsNotSaved {
    /// What to tell the person.
    pub fn why(&self) -> String {
        match self {
            ProjectsNotSaved::Failed(why) => why.clone(),
            ProjectsNotSaved::Changed => tr("another FigCraft window changed them after this one read them").to_string(),
        }
    }
}

/// What reading the library at startup found (the desktop app tells the user).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProjectsNotice {
    /// References that pointed nowhere were repaired; the file as it was is kept at `kept`.
    Repaired { fixes: usize, kept: Option<String> },
    /// The library came back from its last good copy (the damaged file is kept at `kept`).
    Restored { kept: Option<String> },
    /// The library was damaged and had no good copy: it starts empty (the file is kept at `kept`).
    Damaged { kept: Option<String> },
    /// The library's file couldn't be read: it is left alone and nothing is saved over it.
    Unreadable { error: String },
    /// References were repaired but the file as it was couldn't be copied aside, so the repaired
    /// library is never saved over it.
    Unprotected { fixes: usize, error: String },
}

impl FigApp {
    /// Tell the user what reading the library found, if anything.
    pub fn note_projects(&mut self, notice: Option<&ProjectsNotice>) {
        let Some(notice) = notice else { return };
        let kept = |k: &Option<String>| k.clone().unwrap_or_default();
        self.toast_tr(|| match notice {
            ProjectsNotice::Repaired { fixes, kept: k } => {
                trn("Your folders had {n} broken references: they were repaired (the original file is kept at {path})", *fixes, &[("path", &kept(k))])
            }
            ProjectsNotice::Restored { kept: k } => {
                trf("Your folders and favorites were restored from their last good copy (the damaged file is kept at {path})", &[("path", &kept(k))])
            }
            ProjectsNotice::Damaged { kept: k } => trf(
                "Your folders and favorites couldn't be read and start empty; no file was deleted (the damaged file is kept at {path})",
                &[("path", &kept(k))],
            ),
            ProjectsNotice::Unreadable { error } => {
                trf("Your folders and favorites couldn't be read, so changes to them won't be saved: {error}", &[("error", error)])
            }
            ProjectsNotice::Unprotected { fixes, error } => trn(
                "Your folders had {n} broken references: they were repaired, but the original file couldn't be kept aside, so changes won't be saved: {error}",
                *fixes,
                &[("error", error)],
            ),
        });
    }

    /// Keep the library when it changed. A failure is said once and tried again a little later;
    /// a library another window saved meanwhile is asked about ([`changed_question`]).
    pub(crate) fn save_projects(&mut self) {
        let state = &self.ui.home_view.projects;
        if !self.session.projects.unsaved || state.changed {
            return;
        }
        let now = self.ui_context.as_ref().map_or(0.0, |c| c.input(|i| i.time));
        if state.failed.is_some_and(|at| now - at < RETRY_SECS && now >= at) {
            return;
        }
        match self.services.save_projects(&self.session.projects, false) {
            Ok(()) => {
                self.session.projects.unsaved = false;
                if self.ui.home_view.projects.failed.take().is_some() {
                    self.toast_tr(|| tr("Your folders and favorites are saved again"));
                }
            }
            Err(ProjectsNotSaved::Changed) => self.ui.home_view.projects.changed = true,
            Err(e) => {
                log::warn!("projects: couldn't save: {e:?}");
                let first = self.ui.home_view.projects.failed.replace(now).is_none();
                if first {
                    self.toast_tr(|| trf("Couldn't save your folders and favorites: {error}", &[("error", &e.why())]));
                }
            }
        }
    }

    /// Another window saved the library: keep this window's over it (`keep_mine`), or take that
    /// one, giving up this window's changes.
    pub(crate) fn settle_changed(&mut self, keep_mine: bool) {
        self.ui.home_view.projects.changed = false;
        if keep_mine {
            match self.services.save_projects(&self.session.projects, true) {
                Ok(()) => self.session.projects.unsaved = false,
                Err(e) => self.toast_tr(|| trf("Couldn't save your folders and favorites: {error}", &[("error", &e.why())])),
            }
            return;
        }
        match self.services.reload_projects() {
            Ok(mut theirs) => {
                theirs.kept = self.session.projects.kept;
                theirs.unsaved = false;
                self.session.projects = theirs;
                self.ui.home_view.projects.failed = None;
            }
            Err(e) => self.toast_tr(|| trf("Couldn't read the folders and favorites another window saved: {error}", &[("error", &e)])),
        }
    }

    /// Before the last window closes: whether the library's changes are kept (saved now when they
    /// weren't yet). When they can't be, the person is asked first ([`quit_question`]).
    pub(crate) fn projects_kept_for_quit(&mut self) -> bool {
        if self.ui.home_view.projects.quit_anyway || !self.session.projects.unsaved {
            return true;
        }
        match self.services.save_projects(&self.session.projects, false) {
            Ok(()) => {
                self.session.projects.unsaved = false;
                true
            }
            Err(e) => {
                self.ui.home_view.projects.changed |= e == ProjectsNotSaved::Changed;
                self.ui.home_view.projects.quit_unsaved = Some(e.why());
                false
            }
        }
    }
}

/// A file dragged from a card or row.
#[derive(Clone, Debug)]
struct DraggedFile(String);

/// A file's card or row can be dragged onto a folder: a label follows the pointer.
pub(crate) fn drag_file(ui: &Ui, resp: &Response, path: &str) {
    if !available() {
        return;
    }
    resp.dnd_set_drag_payload(DraggedFile(path.to_string()));
    if resp.dragged()
        && let Some(at) = ui.ctx().pointer_latest_pos()
    {
        let t = Tokens::get(ui.ctx());
        let name = Path::new(path).file_stem().map_or_else(|| path.to_string(), |n| n.to_string_lossy().into_owned());
        let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, Id::unique("home_drag_file")));
        let galley = painter.layout_no_wrap(name, semibold(12.0), t.text);
        let r = Rect::from_min_size(at + vec2(14.0, 10.0), galley.size() + vec2(36.0, 14.0));
        painter.rect_filled(r, CornerRadius::same(6), t.panel);
        painter.rect_stroke(r, CornerRadius::same(6), Stroke::new(1.0, t.border_strong), StrokeKind::Inside);
        icons::paint(&painter, Rect::from_min_size(r.min + vec2(8.0, (r.height() - 14.0) / 2.0), vec2(14.0, 14.0)), Icon::Page, t.icon);
        painter.galley(r.min + vec2(28.0, 7.0), galley, t.text);
    }
}

/// `resp` takes files dropped on it: lit while one is held over it, in the accent's shade that
/// shows on each of its `grounds` (the fills painted under the border); the file dropped.
fn dropped_on(ui: &Ui, t: &Tokens, resp: &Response, rect: Rect, grounds: &[Color32], radius: u8) -> Option<String> {
    if resp.dnd_hover_payload::<DraggedFile>().is_some() {
        let cue = crate::theme::accent_over_all(t, grounds);
        ui.painter().rect_stroke(rect, CornerRadius::same(radius), Stroke::new(2.0, cue), StrokeKind::Inside);
    }
    resp.dnd_release_payload::<DraggedFile>().map(|f| f.0.clone())
}

/// The star that marks a favourite, centred on `at`.
pub(crate) fn favorite_badge(p: &egui::Painter, t: &Tokens, at: egui::Pos2) {
    icons::paint(p, Rect::from_center_size(at, vec2(14.0, 14.0)), Icon::StarFilled, t.warning);
}

/// What a file's context menu remembers of its Move to folder submenu; forgotten each time the
/// menu opens, so it reopens with the submenu closed.
pub(crate) fn file_menu_root() -> egui::Id {
    egui::Id::unique("home_file_menu")
}

/// The library part of a file's context menu: favourites, Move to folder, Remove from folder,
/// Locate file (when it is missing).
pub(crate) fn file_menu(ui: &mut Ui, p: &Projects, path: &str, missing: bool) -> Option<Action> {
    let mut action = None;
    let favorite = p.is_favorite(&Favorite::File(path.to_string()));
    if crate::right::menu_item(ui, if favorite { tr("Remove from favorites") } else { tr("Add to favorites") }, "") {
        action = Some(Action::Favorite(path.to_string(), !favorite));
    }
    let current = p.file(path).and_then(|f| f.folder.clone());
    let moved = crate::menus::popup_submenu(ui, file_menu_root(), &format!("home_move_file:{path}"), tr("Move to folder"), |ui| {
        let mut picked = None;
        egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
            for f in p.sorted_folders() {
                if crate::right::menu_check(ui, current.as_deref() == Some(f.id.as_str()), &f.name, "") {
                    picked = Some(Action::MoveTo(vec![path.to_string()], Some(f.id.clone())));
                }
            }
        });
        if !p.folders.is_empty() {
            ui.rule();
        }
        if crate::right::menu_item(ui, tr("New folder…"), "") {
            picked = Some(Action::NewFolderFor(vec![path.to_string()]));
        }
        picked
    });
    action = action.or(moved);
    if current.is_some() && crate::right::menu_item(ui, tr("Remove from folder"), "") {
        action = Some(Action::MoveTo(vec![path.to_string()], None));
    }
    if missing && p.file(path).is_some() && crate::right::menu_item(ui, tr("Locate file…"), "") {
        action = Some(Action::Locate(path.to_string()));
    }
    action
}

/// What was asked of a folder.
enum FolderAction {
    Open(String),
    Rename(String),
    Favorite(String, bool),
    /// Its colour (`None`: none).
    Color(String, Option<&'static str>),
    Delete(String),
    /// A file dropped on it.
    Drop(String, String),
}

/// The folder colours ([`figcraft_engine::projects::FOLDER_COLORS`], in its order): each one's id,
/// name and tone in the theme. None follows the app accent (Preferences), so a saved colour keeps
/// its look whichever accent is picked.
pub(crate) fn palette(t: &Tokens) -> [(&'static str, &'static str, Color32); 5] {
    [
        ("red", tr_noop("Red"), t.danger),
        ("yellow", tr_noop("Yellow"), t.warning),
        ("green", tr_noop("Green"), t.success),
        ("teal", tr_noop("Teal"), crate::theme::BRAND),
        ("purple", tr_noop("Purple"), t.component),
    ]
}

/// A folder's colour, when it has one: its name (untranslated) and its tone.
fn color_of(t: &Tokens, f: &Folder) -> Option<(&'static str, Color32)> {
    let id = f.color.as_deref()?;
    palette(t).into_iter().find(|(c, _, _)| *c == id).map(|(_, name, ink)| (name, ink))
}

/// The ink of a folder's icon: its colour, or `plain` without one. A light tone (yellow on a light
/// theme) is darkened toward `plain` until the glyph keeps 3:1 against the surfaces it is drawn
/// on; the tile tint and the menu swatch keep the tone itself.
fn folder_ink(t: &Tokens, f: &Folder, plain: Color32) -> Color32 {
    color_of(t, f).map_or(plain, |(_, ink)| legible(ink, plain, &[t.bg, t.panel, t.field, t.hover]))
}

/// A coloured folder card's picture area: the field under its tone, faint, as drawn; and the
/// ink of the large folder glyph on it, which keeps 3:1 against that.
pub(crate) fn tile_colors(t: &Tokens, tone: Color32) -> (Color32, Color32) {
    let tint = tone.gamma_multiply(TILE_TINT);
    // `tint` (premultiplied) over the opaque field.
    let over = |s: u8, d: u8| s.saturating_add(((u16::from(d) * u16::from(255 - tint.a())) / 255) as u8);
    let tile = Color32::from_rgb(over(tint.r(), t.field.r()), over(tint.g(), t.field.g()), over(tint.b(), t.field.b()));
    (tile, legible(tone, t.icon, &[tile]))
}

/// How strongly a folder's colour tints its card's picture area.
const TILE_TINT: f32 = 0.18;

/// `ink`, mixed toward `toward` only as far as it takes to reach 3:1 against every one of `on`.
pub(crate) fn legible(ink: Color32, toward: Color32, on: &[Color32]) -> Color32 {
    let c = |x: Color32| figcraft_color::Color::new(f32::from(x.r()) / 255.0, f32::from(x.g()) / 255.0, f32::from(x.b()) / 255.0, 1.0);
    let (from, to) = (c(ink), c(toward));
    let worst = |m: figcraft_color::Color| on.iter().map(|b| m.contrast(c(*b))).fold(f32::INFINITY, f32::min);
    if worst(from) >= 3.0 {
        return ink;
    }
    for step in 1..=10 {
        // Measured as drawn, after rounding to 8 bits.
        let m = crate::theme::c32(from.lerp(to, step as f32 / 10.0));
        if worst(c(m)) >= 3.0 {
            return m;
        }
    }
    toward
}

/// What a screen reader says for a folder: its name, its colour (so colour is never the only cue)
/// and what it holds (`detail`, [`folder_detail`]).
fn spoken(t: &Tokens, f: &Folder, detail: &str) -> String {
    match color_of(t, f) {
        Some((name, _)) => format!("{}, {}, {detail}", f.name, tr(name)),
        None => format!("{}, {detail}", f.name),
    }
}

/// A row of the Color submenu: checked when it is the folder's, with a swatch of `ink`.
fn color_item(ui: &mut Ui, on: bool, label: &str, ink: Option<Color32>) -> bool {
    let resp = crate::right::menu_row(ui, &format!("{}{label}", if on { "✓ " } else { "    " }), "", 14.0, |p, r, _| {
        if let Some(ink) = ink {
            p.circle_filled(pos2(r.max.x - 14.0, r.center().y), 5.0, ink);
        }
    });
    a11y::menu_item(&resp, label, "", Some(on));
    resp.clicked()
}

/// A folder's menu: Open (in a context menu), Rename, Favorites, Color, Delete.
fn folder_menu(ui: &mut Ui, p: &Projects, id: &str, with_open: bool) -> Option<FolderAction> {
    let mut action = None;
    let mut item = |ui: &mut Ui, label: &str, a: FolderAction| {
        if crate::right::menu_item(ui, label, "") {
            action = Some(a);
            ui.close();
        }
    };
    if with_open {
        item(ui, tr("Open"), FolderAction::Open(id.to_string()));
        ui.rule();
    }
    item(ui, tr("Rename…"), FolderAction::Rename(id.to_string()));
    let favorite = p.is_favorite(&Favorite::Folder(id.to_string()));
    item(ui, if favorite { tr("Remove from favorites") } else { tr("Add to favorites") }, FolderAction::Favorite(id.to_string(), !favorite));
    let current = p.folder(id).and_then(|f| f.color.as_deref());
    let t = Tokens::get(ui.ctx());
    crate::right::submenu(ui, tr("Color"), |ui| {
        if color_item(ui, current.is_none(), tr("None"), None) {
            action = Some(FolderAction::Color(id.to_string(), None));
            ui.close();
        }
        for (c, name, ink) in palette(&t) {
            if color_item(ui, current == Some(c), tr(name), Some(ink)) {
                action = Some(FolderAction::Color(id.to_string(), Some(c)));
                ui.close();
            }
        }
    });
    ui.rule();
    if crate::right::menu_item(ui, tr("Delete folder…"), "") {
        action = Some(FolderAction::Delete(id.to_string()));
        ui.close();
    }
    action
}

/// Show folder `id`'s page.
pub(crate) fn open_folder(app: &mut FigApp, id: &str) {
    app.ui.home_view.section = Section::Folder;
    app.ui.home_view.folder = Some(id.to_string());
    app.ui.home_view.file_query.clear();
    app.ui.home_view.projects.filter.clear();
}

fn folder_action(app: &mut FigApp, action: FolderAction) {
    match action {
        FolderAction::Open(id) => open_folder(app, &id),
        FolderAction::Rename(id) => {
            let name = app.session.projects.folder(&id).map(|f| f.name.clone()).unwrap_or_default();
            open_dialog(app, Dialog::Rename { id, name });
        }
        FolderAction::Favorite(id, on) => {
            app.run("projects.favorite", json!({"folder": id, "on": on}));
        }
        FolderAction::Color(id, color) => {
            app.run("projects.colorFolder", json!({"id": id, "color": color}));
        }
        FolderAction::Delete(id) => open_dialog(app, Dialog::Delete { id }),
        FolderAction::Drop(path, id) => {
            let name = app.session.projects.folder(&id).map(|f| f.name.clone()).unwrap_or_default();
            if app.run("projects.moveFiles", json!({"paths": [path], "folder": id})).is_some_and(|r| r["moved"].as_u64() > Some(0)) {
                app.toast_tr(|| trf("Moved to {folder}", &[("folder", &name)]));
            }
        }
    }
}

fn open_dialog(app: &mut FigApp, dialog: Dialog) {
    app.ui.home_view.projects.dialog = Some(dialog);
    app.ui.home_view.projects.focus_dialog = true;
}

/// Ask for a new folder's name (`files` go in it).
pub(crate) fn new_folder_dialog(app: &mut FigApp, files: Vec<String>) {
    open_dialog(app, Dialog::NewFolder { name: String::new(), files });
}

/// Ask before removing `paths` from the library.
pub(crate) fn confirm_forget(app: &mut FigApp, paths: Vec<String>) {
    open_dialog(app, Dialog::Forget { paths });
}

/// Pick where the file known as `path` is now.
pub(crate) fn locate(app: &mut FigApp, path: String) {
    app.pick_open(tr("Locate file"), PROJECT_EXTENSIONS, move |app, to| {
        let to = to.to_string_lossy().into_owned();
        match app.session.execute("projects.relink", &json!({"from": path, "to": to})) {
            Ok(_) => app.toast_tr(|| tr("File located: it keeps its folder and favorite")),
            Err(e) => app.toast(e.to_string()),
        }
    });
}

/// The file name without its folder or extension.
fn stem(path: &str) -> String {
    let p = Path::new(path);
    p.file_stem().or_else(|| p.file_name()).map_or_else(|| path.to_string(), |f| f.to_string_lossy().into_owned())
}

// ---------------------------------------------------------------------------------------------
// The sidebar's Favorites.

/// A row of the sidebar's Favorites.
enum Row<'a> {
    Folder(&'a Folder),
    File(&'a str),
}

/// The sidebar's Favorites heading (folds them away) and its rows in `area` (scrolling when they
/// don't fit).
pub(crate) fn sidebar(app: &mut FigApp, ui: &mut Ui, t: &Tokens, area: Rect) {
    if !available() || area.height() < 40.0 {
        return;
    }
    let head = Rect::from_min_size(area.min, vec2(area.width(), 28.0));
    let resp = ui.interact(head, ui.scope_id().with("home_favorites_head"), Sense::click());
    let closed = app.ui.home_view.projects.favorites_closed;
    a11y::button(&resp, tr("Favorites"));
    if resp.hovered() {
        ui.painter().rect_filled(head, CornerRadius::same(5), t.hover);
    }
    focus_ring(ui, t, head, &resp, 5);
    // Mirrored in a right-to-left window: chevrons, icons and names start from the right.
    let rtl = widgets::rtl(ui);
    let start = widgets::start_align(rtl);
    let chevron = widgets::disclosure_icon(!closed, rtl);
    let chevron_at = pos2(widgets::flip_x(rtl, head, head.min.x + 14.0), head.center().y);
    icons::paint(ui.painter(), Rect::from_center_size(chevron_at, vec2(10.0, 10.0)), chevron, t.icon_secondary);
    ui.painter().text(pos2(widgets::flip_x(rtl, head, head.min.x + 26.0), head.center().y), start, tr("Favorites"), semibold(11.0), t.text_secondary);
    if resp.clicked() {
        app.ui.home_view.projects.favorites_closed = !closed;
    }
    if closed {
        return;
    }
    let list = Rect::from_min_max(pos2(area.min.x, head.max.y + 2.0), area.max);
    let mut action = None;
    let mut open_file = None;
    let lib = &app.session.projects;
    if lib.favorites.is_empty() {
        let galley =
            ui.painter().layout(tr("Add folders and files here from their menus").to_string(), regular(11.0), t.text_tertiary, list.width() - 28.0);
        let x = if rtl { list.max.x - 14.0 - galley.size().x } else { list.min.x + 14.0 };
        ui.painter().galley(pos2(x, list.min.y + 6.0), galley, t.text_tertiary);
        return;
    }
    let rows: Vec<Row> = lib
        .favorites
        .iter()
        .filter_map(|fav| match fav {
            Favorite::Folder(id) => lib.folder(id).map(Row::Folder),
            Favorite::File(path) => allowed(path, Access::Read).then_some(Row::File(path.as_str())),
        })
        .collect();
    let current = (app.ui.home_view.section == Section::Folder && app.ui.home_view.file_query.trim().is_empty())
        .then(|| app.ui.home_view.folder.clone())
        .flatten();
    ui.scope_builder(egui::UiBuilder::new().max_rect(list), |ui| {
        egui::ScrollArea::vertical().id_salt("home_favorites").auto_shrink([false, false]).show(ui, |ui| {
            for (i, row) in rows.iter().enumerate() {
                let (r, _) = ui.allocate_exact_size(vec2(list.width(), 30.0), Sense::hover());
                let (key, name) = match row {
                    Row::Folder(folder) => (format!("folder:{}:{i}", folder.id), folder.name.clone()),
                    Row::File(path) => (format!("file:{path}"), stem(path)),
                };
                let resp = ui.interact(r, Id::unique(("home_favorite", key)), Sense::click());
                let on = matches!(row, Row::Folder(folder) if current.as_deref() == Some(folder.id.as_str()));
                let said = match row {
                    Row::Folder(folder) => color_of(t, folder).map_or_else(|| name.clone(), |(c, _)| format!("{name}, {}", tr(c))),
                    Row::File(_) => name.clone(),
                };
                a11y::tab(&resp, &said, on);
                if on || resp.hovered() {
                    ui.painter().rect_filled(r, CornerRadius::same(5), if on { t.selected_row } else { t.hover });
                }
                focus_ring(ui, t, r, &resp, 5);
                let x = r.min.x + 12.0;
                let (icon, ink) = match row {
                    Row::Folder(folder) => (Icon::Folder, folder_ink(t, folder, t.icon)),
                    Row::File(_) => (Icon::Page, t.icon),
                };
                let fx = |x: f32| widgets::flip_x(rtl, r, x);
                icons::paint(ui.painter(), Rect::from_center_size(pos2(fx(x + 20.0), r.center().y), vec2(16.0, 16.0)), icon, ink);
                let text = widgets::elide_font(ui, &name, r.max.x - x - 40.0, regular(12.0));
                ui.painter().text(pos2(fx(x + 34.0), r.center().y), start, text, regular(12.0), t.text);
                match row {
                    Row::Folder(folder) => {
                        if let Some(path) = dropped_on(ui, t, &resp, r, &[t.panel, t.hover, t.selected_row], 5) {
                            action = Some(FolderAction::Drop(path, folder.id.clone()));
                        }
                        if resp.clicked() {
                            action = Some(FolderAction::Open(folder.id.clone()));
                        }
                        if crate::right::row_menu(&resp, r, |ui| {
                            if let Some(a) = folder_menu(ui, lib, &folder.id, true) {
                                action = Some(a);
                            }
                        }) {
                            resp.request_focus();
                        }
                    }
                    Row::File(path) => {
                        let resp = resp.on_hover_text(*path);
                        if resp.clicked() {
                            open_file = Some(Action::Open(path.to_string()));
                        }
                        crate::right::context_popup(&resp).show(|ui| {
                            if crate::right::menu_item(ui, tr("Open"), "") {
                                open_file = Some(Action::Open(path.to_string()));
                                ui.close();
                            }
                            if crate::right::menu_item(ui, tr("Remove from favorites"), "") {
                                open_file = Some(Action::Favorite(path.to_string(), false));
                                ui.close();
                            }
                        });
                    }
                }
            }
        });
    });
    if let Some(a) = action {
        folder_action(app, a);
    }
    if let Some(a) = open_file {
        crate::home_recents::apply(app, a, VIEW);
    }
}

// ---------------------------------------------------------------------------------------------
// The pages.

/// The library page the home screen shows.
#[derive(Clone, Debug, PartialEq)]
enum Page {
    All,
    Folders,
    Favorites,
    Folder(String),
}

impl Page {
    fn of(app: &FigApp) -> Page {
        match app.ui.home_view.section {
            Section::Folders => Page::Folders,
            Section::Favorites => Page::Favorites,
            Section::Folder => match app.ui.home_view.folder.as_deref().filter(|id| app.session.projects.folder(id).is_some()) {
                Some(id) => Page::Folder(id.to_string()),
                None => Page::Folders,
            },
            _ => Page::All,
        }
    }
}

/// What a page lists: its folders and the paths of its files, before the filters. A page that
/// shows no files (Type ▸ Folders) lists none, so none are read.
fn contents(p: &Projects, page: &Page, kind: KindFilter) -> (Vec<String>, Vec<String>) {
    fn paths<'a>(kind: KindFilter, all: impl Iterator<Item = &'a str>) -> Vec<String> {
        if kind.files() { all.filter(|path| allowed(path, Access::Read)).map(str::to_string).collect() } else { Vec::new() }
    }
    let every_folder = || p.sorted_folders().iter().map(|f| f.id.clone()).collect();
    match page {
        Page::All => {
            // Folders show here only when asked for (Type ▸ Folders).
            let folders = if kind == KindFilter::Folders { every_folder() } else { Vec::new() };
            (folders, paths(kind, p.files.iter().map(|f| f.path.as_str())))
        }
        Page::Folders => (every_folder(), Vec::new()),
        Page::Favorites => {
            let folders = p.favorites.iter().filter_map(|f| if let Favorite::Folder(id) = f { Some(id.clone()) } else { None }).collect();
            let files = paths(kind, p.favorites.iter().filter_map(|f| if let Favorite::File(path) = f { Some(path.as_str()) } else { None }));
            (folders, files)
        }
        Page::Folder(id) => (Vec::new(), paths(kind, p.files_in(Some(id)).map(|f| f.path.as_str()))),
    }
}

/// `folders` in `sort` order: by name, or by when they were made.
fn sort_folders(p: &Projects, mut folders: Vec<String>, sort: Sort) -> Vec<String> {
    let by_id: HashMap<&str, &Folder> = p.folders.iter().map(|f| (f.id.as_str(), f)).collect();
    let name = |id: &String| by_id.get(id.as_str()).map(|f| f.name.to_lowercase()).unwrap_or_default();
    let created = |id: &String| by_id.get(id.as_str()).map_or(0, |f| f.created);
    folders.sort_by(|a, b| {
        let o = match sort.key {
            SortKey::Name => name(a).cmp(&name(b)),
            _ => created(a).cmp(&created(b)).then_with(|| name(a).cmp(&name(b))),
        };
        if sort.descending { o.reverse() } else { o }
    });
    folders
}

/// Whether a file of kind `kind` (`None`: not known yet, read as a design file) shows under `filter`.
fn kind_matches(filter: KindFilter, kind: figcraft_doc::FileKind) -> bool {
    match filter {
        KindFilter::All => true,
        KindFilter::Folders => false,
        KindFilter::Design => kind == figcraft_doc::FileKind::Design,
        KindFilter::Board => kind == figcraft_doc::FileKind::Board,
    }
}

/// The library pages: a heading (a breadcrumb for a folder), their toolbar, their folders and their
/// files, and what to do when there is nothing to show.
pub(crate) fn section(app: &mut FigApp, ui: &mut Ui, t: &Tokens) {
    let page = Page::of(app);
    if app.ui.home_view.section == Section::Folder && !matches!(page, Page::Folder(_)) {
        // The folder was deleted: back to the folders.
        app.ui.home_view.section = Section::Folders;
        app.ui.home_view.folder = None;
    }
    let mut folder_act = header(app, ui, t, &page);
    let time = ui.input(|i| i.time);
    let now = figcraft_engine::cmd::comment::now_secs();
    let reduce_motion = app.reduce_motion();
    let (view, sort) = (View::of_section(&app.session.prefs, VIEW), Sort::of(&app.session.prefs));
    let kind = app.ui.home_view.projects.kind;
    let query = app.ui.home_view.projects.filter.trim().to_lowercase();
    let lib = &app.session.projects;
    let (folders, paths) = contents(lib, &page, kind);
    let folder_hit = |id: &String| query.is_empty() || lib.folder(id).is_some_and(|f| f.name.to_lowercase().contains(&query));
    let folders: Vec<String> = if kind.folders() { sort_folders(lib, folders.into_iter().filter(folder_hit).collect(), sort) } else { Vec::new() };
    // Only the cards that were in view read their files' pictures.
    let previews = if view == View::Grid {
        let seen = &app.ui.home_view.projects.preview_folders;
        let shown: Vec<String> = folders.iter().filter(|id| seen.contains(*id)).cloned().collect();
        preview_paths(lib, &shown)
    } else {
        HashMap::new()
    };
    let state = &mut app.ui.home_view.projects.files;
    // The pictures of the folders in view are read before anything already waiting.
    let first: Vec<String> = previews.values().flatten().map(|p| p.to_string()).collect();
    state.refresh_first(ui.ctx(), &first, &paths, time);
    // What each file is, found out whatever the Type filter: a board not known yet would never
    // be drawn under Boards, so never read as one.
    // Indexed once a frame: up to 50,000 files, looked up for each one shown.
    let by_path: HashMap<&str, &ProjectFile> = lib.files.iter().map(|f| (f.path.as_str(), f)).collect();
    let mut learned: Vec<(String, figcraft_doc::FileKind)> = Vec::new();
    for path in &paths {
        let known = by_path.get(path.as_str()).and_then(|x| x.kind);
        match state.known_kind(path) {
            // The library remembers it, so the next start knows without reading the file.
            Some(k) if known != Some(k) => learned.push((path.clone(), k)),
            Some(_) => {}
            None if known.is_none() => state.discover_kind(path),
            None => {}
        }
    }
    let mut files: Vec<Shown> = crate::home_recents::sorted(state.shown(&paths), sort);
    for f in &mut files {
        if let Some(k) = by_path.get(f.path.as_str()).and_then(|x| x.kind).or_else(|| state.known_kind(&f.path)) {
            f.kind = k;
        }
    }
    files.retain(|f| {
        kind.files()
            && kind_matches(kind, f.kind)
            && (query.is_empty()
                || f.name.to_lowercase().contains(&query)
                || by_path
                    .get(f.path.as_str())
                    .and_then(|x| x.folder.as_deref())
                    .is_some_and(|id| lib.folder_name(id).to_lowercase().contains(&query)))
    });
    let with_created = files.iter().any(|f| f.stat.is_some_and(|s| s.created.is_some()));
    let count = match (folders.len(), files.len()) {
        (0, n) => trn("{n} files", n, &[]),
        (n, 0) => trn("{n} folders", n, &[]),
        (d, f) => format!("{} · {}", trn("{n} folders", d, &[]), trn("{n} files", f, &[])),
    };
    let (mut action, free) = crate::home_recents::toolbar(ui, t, &count, view, sort, with_created);
    filters(&mut app.ui.home_view.projects, ui, t, free);
    ui.add_space(16.0);
    let state = &mut app.ui.home_view.projects.files;
    let lib = &app.session.projects;
    if !folders.is_empty() {
        if let Some(a) = match view {
            View::Grid => {
                let seen = &mut app.ui.home_view.projects.preview_folders;
                folder_grid(ui, t, lib, &folders, Previews { paths: &previews, state: &mut *state, seen, time, reduce_motion })
            }
            View::List => folder_list(ui, t, lib, &folders, now),
        } {
            folder_act = Some(a);
        }
        if !files.is_empty() {
            ui.add_space(12.0);
        }
    }
    if !files.is_empty() {
        let menu = Menu { projects: lib, library: true };
        let chosen = match view {
            View::Grid => crate::home_recents::grid(ui, t, state, &files, now, time, reduce_motion, &menu),
            View::List => crate::home_recents::list(ui, t, state, &files, now, sort, with_created, &menu),
        };
        action = action.or(chosen);
    }
    if folders.is_empty() && files.is_empty() {
        empty(app, ui, t, &page);
    }
    for (path, kind) in learned {
        app.session.projects.touch(&path, Some(kind), now);
    }
    if let Some(a) = action {
        crate::home_recents::apply(app, a, VIEW);
    }
    if let Some(a) = folder_act {
        folder_action(app, a);
    }
}

/// The page's title (with a way back to All folders and the folder's menu for a folder) and its
/// buttons: New folder and Add file.
fn header(app: &mut FigApp, ui: &mut Ui, t: &Tokens, page: &Page) -> Option<FolderAction> {
    let mut action = None;
    let lib = &app.session.projects;
    let rtl = widgets::rtl(ui);
    if let Page::Folder(_) = page {
        widgets::start_row(ui, 0.0, |ui| {
            ui.spacing_mut().item_spacing = vec2(4.0, 0.0);
            if link(ui, t, tr("All folders"), "home_crumb_root") {
                app.ui.home_view.section = Section::Folders;
            }
            ui.caption(egui::RichText::new(if rtl { "‹" } else { "›" }).font(regular(12.0)).color(t.text_tertiary));
        });
        ui.add_space(6.0);
    }
    let title = match page {
        Page::All => tr("All projects").to_string(),
        Page::Folders => tr("All folders").to_string(),
        Page::Favorites => tr("Favorites").to_string(),
        Page::Folder(id) => lib.folder(id).map(|f| f.name.clone()).unwrap_or_default(),
    };
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
    // Laid out from the left, then mirrored across the row in a right-to-left window.
    let flip = |r: Rect| widgets::flip_rect(rtl, row, r);
    let title_at = pos2(widgets::flip_x(rtl, row, row.min.x), row.center().y);
    let end = row.min.x + ui.painter().text(title_at, widgets::start_align(rtl), &title, semibold(18.0), t.text).width();
    if let Page::Folder(id) = page {
        // The folder's own menu, under the chevron beside its name.
        let menu = flip(Rect::from_center_size(pos2(end + 16.0, row.center().y), vec2(24.0, 24.0)));
        let resp = ui.interact(menu, Id::unique(("home_folder_menu", id)), Sense::click());
        a11y::menu_button(&resp, &trf("Actions for {name}", &[("name", &title)]), a11y::menu_open(&resp));
        if resp.hovered() {
            ui.painter().rect_filled(menu, CornerRadius::same(5), t.hover);
        }
        focus_ring(ui, t, menu, &resp, 5);
        icons::paint(ui.painter(), menu.shrink(6.0), Icon::Chevron, t.icon);
        if lib.is_favorite(&Favorite::Folder(id.clone())) {
            favorite_badge(ui.painter(), t, pos2(widgets::flip_x(rtl, row, end + 40.0), row.center().y));
        }
        crate::right::menu_popup(&resp).show(|ui| {
            if let Some(a) = folder_menu(ui, lib, id, false) {
                action = Some(a);
            }
        });
    }
    // At the end: Add file, and New folder where folders are listed.
    let folder = if let Page::Folder(id) = page { Some(id.clone()) } else { None };
    let mut buttons = Rect::from_min_max(pos2(row.max.x - 340.0, row.min.y), row.max);
    buttons.min.x = buttons.min.x.max(end + 48.0);
    let (mut new, mut add_file) = (false, false);
    let from_end = if rtl { egui::Layout::left_to_right(egui::Align::Center) } else { egui::Layout::right_to_left(egui::Align::Center) };
    ui.scope_builder(egui::UiBuilder::new().max_rect(flip(buttons)).layout(from_end), |ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 0.0);
        if matches!(page, Page::All | Page::Folders) {
            new = widgets::button(ui, tr("New folder"), true, true).clicked();
        }
        add_file = widgets::button(ui, tr("Add file…"), false, true).clicked();
    });
    if new {
        new_folder_dialog(app, Vec::new());
    }
    if add_file {
        add_file_dialog(app, folder);
    }
    action
}

/// A line of text that acts like a link; true when chosen.
fn link(ui: &mut Ui, t: &Tokens, text: &str, key: &str) -> bool {
    let galley = ui.painter().layout_no_wrap(text.to_string(), regular(12.0), t.text_secondary);
    let (r, _) = ui.allocate_exact_size(galley.size() + vec2(4.0, 6.0), Sense::hover());
    let resp = ui.interact(r, Id::unique(("home_link", key)), Sense::click());
    a11y::button(&resp, text);
    let ink = if resp.hovered() { t.text } else { t.text_secondary };
    ui.painter().text(r.left_center() + vec2(2.0, 0.0), Align2::LEFT_CENTER, text, regular(12.0), ink);
    if resp.hovered() {
        ui.painter().line_segment([pos2(r.min.x + 2.0, r.max.y - 2.0), pos2(r.max.x - 2.0, r.max.y - 2.0)], Stroke::new(1.0, ink));
    }
    focus_ring(ui, t, r, &resp, 3);
    resp.clicked()
}

/// Pick a design file and put it in `folder` (`None`: in no folder).
fn add_file_dialog(app: &mut FigApp, folder: Option<String>) {
    app.pick_open(tr("Add file"), PROJECT_EXTENSIONS, move |app, path| {
        if let Err(e) = app.session.execute("projects.moveFiles", &json!({"paths": [path.to_string_lossy()], "folder": folder})) {
            app.toast(e.to_string());
        }
    });
}

/// The search field and the Type menu, at the right end of `free` (the toolbar's room).
fn filters(state: &mut ProjectsUi, ui: &mut Ui, t: &Tokens, free: Rect) {
    let label = tr(state.kind.label());
    let w = (ui.painter().layout_no_wrap(label.to_string(), regular(11.0), t.text).size().x + 40.0).max(100.0);
    // Placed against the sort menu, at `free`'s end edge: its left one when mirrored.
    let rtl = widgets::rtl(ui);
    let flip = |r: Rect| widgets::flip_rect(rtl, free, r);
    let menu = Rect::from_min_size(pos2(free.max.x - w, free.min.y), vec2(w, widgets::FIELD_H));
    ui.scope_builder(egui::UiBuilder::new().max_rect(flip(menu)), |ui| {
        let resp = widgets::dropdown(ui, label, w, None);
        crate::right::menu_popup(&resp).show(|ui| {
            for k in KindFilter::ALL {
                if crate::right::menu_check(ui, state.kind == k, tr(k.label()), "") {
                    state.kind = k;
                    ui.close();
                }
            }
        });
    });
    let field_w = 180.0_f32.min(menu.min.x - free.min.x - 140.0);
    if field_w >= 80.0 {
        let field = Rect::from_min_size(pos2(menu.min.x - 8.0 - field_w, free.min.y), vec2(field_w, widgets::FIELD_H));
        ui.scope_builder(egui::UiBuilder::new().max_rect(flip(field)), |ui| {
            let resp = widgets::text_input(ui, Id::unique("home_projects_filter"), &mut state.filter, field_w, tr("Filter this page"));
            a11y::text(&resp, tr("Filter this page"), &state.filter);
            if (resp.has_focus() || resp.lost_focus()) && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                state.filter.clear();
            }
        });
    }
}

/// "3 files" under a folder's name.
fn folder_detail(p: &Projects, id: &str) -> String {
    trn("{n} files", p.count_in(id), &[])
}

/// The first few files of each of `folders` that may be read, whose pictures its card shows. One
/// pass over the library's files, whatever the number of folders.
fn preview_paths<'a>(p: &'a Projects, folders: &[String]) -> HashMap<&'a str, Vec<&'a str>> {
    let mut out: HashMap<&str, Vec<&str>> = HashMap::new();
    if folders.is_empty() {
        return out;
    }
    let shown: HashSet<&str> = folders.iter().map(String::as_str).collect();
    for f in &p.files {
        let Some(id) = f.folder.as_deref().filter(|id| shown.contains(id)) else { continue };
        let list = out.entry(id).or_default();
        if list.len() < PREVIEWS && allowed(&f.path, Access::Read) {
            list.push(f.path.as_str());
        }
    }
    out.retain(|_, l| !l.is_empty());
    out
}

/// A folder's card or row: a click opens it, a right-click or Shift+F10 / the Menu key offers its
/// menu, files drop on it.
fn folder_interact(ui: &mut Ui, t: &Tokens, p: &Projects, id: &str, resp: &Response, rect: Rect, radius: u8) -> Option<FolderAction> {
    let mut action = None;
    // Cards and rows are lit on hover over the panel; a card's border also crosses its picture.
    if let Some(path) = dropped_on(ui, t, resp, rect, &[t.panel, t.hover, t.field], radius) {
        action = Some(FolderAction::Drop(path, id.to_string()));
    }
    if resp.clicked() {
        action = Some(FolderAction::Open(id.to_string()));
    }
    if crate::right::row_menu(resp, rect, |ui| {
        if let Some(a) = folder_menu(ui, p, id, true) {
            action = Some(a);
        }
    }) {
        resp.request_focus();
    }
    action
}

/// Whether a folder card or row can be skipped as off screen. One that Tab just reached is
/// scrolled into view, and a focused one is never skipped, so its keyboard menu still opens.
fn off_screen(ui: &Ui, resp: &Response, rect: Rect) -> bool {
    if resp.gained_focus() {
        resp.scroll_to_me(None);
    }
    !resp.has_focus() && !ui.is_rect_visible(rect)
}

/// What the folder cards' pictures are read from: the first files of each folder
/// ([`preview_paths`]) and the file pictures Home keeps.
struct Previews<'a> {
    paths: &'a HashMap<&'a str, Vec<&'a str>>,
    state: &'a mut crate::home_recents::Recents,
    /// The folders in view last frame ([`ProjectsUi`]), replaced by those in view now.
    seen: &'a mut HashSet<String>,
    time: f64,
    reduce_motion: bool,
}

/// The pictures of a folder's first files ([`preview_paths`]) side by side in `area`, each fading in
/// as it arrives; a file with no picture shows a page glyph. Whether one is still fading in.
fn paint_previews(ui: &Ui, t: &Tokens, area: Rect, paths: &[&str], pics: &mut Previews<'_>) -> bool {
    let (time, reduce_motion, state) = (pics.time, pics.reduce_motion, &mut *pics.state);
    const PAD: f32 = 8.0;
    let n = paths.len().max(1) as f32;
    let w = ((area.width() - PAD * (n + 1.0)) / n).max(1.0);
    let visible = ui.is_rect_visible(area);
    let rtl = widgets::rtl(ui);
    let mut fading = false;
    for (i, path) in paths.iter().enumerate() {
        // The first file at the card's start edge: its right in a right-to-left window.
        let r = Rect::from_min_size(pos2(area.min.x + PAD + i as f32 * (w + PAD), area.min.y + PAD), vec2(w, area.height() - 2.0 * PAD));
        let r = widgets::flip_rect(rtl, area, r);
        let p = ui.painter();
        p.rect_filled(r, CornerRadius::same(4), t.canvas);
        match state.picture(path, visible, time) {
            Some((page, texture, a)) if page.is_some() || texture.is_some() => {
                let alpha = if reduce_motion { 1.0 } else { a };
                fading |= alpha < 1.0;
                crate::home_recents::paint_picture(p, r, CornerRadius::same(4), page, texture.as_ref(), alpha);
            }
            // Being read: the empty tile, the picture fades in.
            None if !state.missing(path) => {}
            _ => icons::paint(p, Rect::from_center_size(r.center(), vec2(20.0, 20.0)), Icon::Page, t.icon_secondary),
        }
        p.rect_stroke(r, CornerRadius::same(4), Stroke::new(1.0, t.border), StrokeKind::Inside);
    }
    fading
}

fn folder_grid(ui: &mut Ui, t: &Tokens, p: &Projects, folders: &[String], mut pics: Previews<'_>) -> Option<FolderAction> {
    let (columns, card_w) = grid_columns(ui.available_width());
    let (picture_h, card_h) = card_heights(card_w);
    // Folders take a shorter card: their picture is a mark, not a page.
    let (picture_h, card_h) = ((picture_h * 0.55).round(), card_h - picture_h + (picture_h * 0.55).round());
    let mut action = None;
    let mut fading = false;
    let mut in_view = HashSet::new();
    let rtl = widgets::rtl(ui);
    let start = widgets::start_align(rtl);
    for row in folders.chunks(columns) {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), card_h), Sense::hover());
        for (i, id) in row.iter().enumerate() {
            let Some(f) = p.folder(id) else { continue };
            let rect = widgets::flip_rect(
                rtl,
                r,
                Rect::from_min_size(pos2(r.min.x + i as f32 * (card_w + crate::home_recents::GAP), r.min.y), vec2(card_w, card_h)),
            );
            let resp = ui.interact(rect, Id::unique(("home_folder_card", id)), Sense::click());
            let detail = folder_detail(p, id);
            a11y::named_button(&resp, &spoken(t, f, &detail));
            if off_screen(ui, &resp, rect) {
                continue;
            }
            in_view.insert(id.clone());
            let color = color_of(t, f).map(|(_, ink)| ink);
            let painter = ui.painter();
            painter.rect_filled(rect, CornerRadius::same(8), if resp.hovered() { t.hover } else { t.panel });
            let area = Rect::from_min_size(rect.min, vec2(rect.width(), picture_h)).shrink(1.0);
            let top = CornerRadius { nw: 7, ne: 7, sw: 0, se: 0 };
            let (tile, glyph) = color.map_or((t.field, t.icon_secondary), |tone| tile_colors(t, tone));
            painter.rect_filled(area, top, tile);
            let shown = pics.paths;
            match shown.get(id.as_str()) {
                Some(paths) => fading |= paint_previews(ui, t, area, paths, &mut pics),
                // Just come into view: its pictures are asked for next frame.
                None if !pics.seen.contains(id) => {}
                None => icons::paint(ui.painter(), Rect::from_center_size(area.center(), vec2(40.0, 40.0)), Icon::Folder, glyph),
            }
            let painter = ui.painter();
            // From the card's start edge: its right in a right-to-left window.
            let fx = |x: f32| widgets::flip_x(rtl, rect, x);
            if p.is_favorite(&Favorite::Folder(id.clone())) {
                favorite_badge(painter, t, pos2(fx(area.max.x - 18.0), area.min.y + 18.0));
            }
            painter.line_segment([pos2(rect.min.x, area.max.y + 0.5), pos2(rect.max.x, area.max.y + 0.5)], Stroke::new(1.0, t.border));
            let y = area.max.y + 1.0 + (card_h - picture_h) / 2.0;
            icons::paint(painter, Rect::from_center_size(pos2(fx(rect.min.x + 24.0), y), vec2(16.0, 16.0)), Icon::Folder, folder_ink(t, f, t.icon));
            let w = rect.width() - 56.0;
            painter.text(pos2(fx(rect.min.x + 44.0), y - 8.0), start, widgets::elide_font(ui, &f.name, w, semibold(12.5)), semibold(12.5), t.text);
            painter.text(
                pos2(fx(rect.min.x + 44.0), y + 9.0),
                start,
                widgets::elide_font(ui, &detail, w, regular(11.5)),
                regular(11.5),
                t.text_secondary,
            );
            let edge = color.unwrap_or(if resp.hovered() { t.border_strong } else { t.border });
            painter.rect_stroke(rect, CornerRadius::same(8), Stroke::new(1.0, edge), StrokeKind::Inside);
            focus_ring(ui, t, rect, &resp, 8);
            if let Some(a) = folder_interact(ui, t, p, id, &resp, rect, 8) {
                action = Some(a);
            }
        }
        ui.add_space(crate::home_recents::GAP);
    }
    // Cards come into view: their pictures are asked for on the next frame.
    if *pics.seen != in_view {
        *pics.seen = in_view;
        fading = true;
    }
    if fading {
        ui.ctx().request_repaint();
    }
    action
}

fn folder_list(ui: &mut Ui, t: &Tokens, p: &Projects, folders: &[String], now: u64) -> Option<FolderAction> {
    let width = ui.available_width();
    let mut action = None;
    let rtl = widgets::rtl(ui);
    let start = widgets::start_align(rtl);
    for id in folders {
        let Some(f) = p.folder(id) else { continue };
        let (r, _) = ui.allocate_exact_size(vec2(width, 44.0), Sense::hover());
        let resp = ui.interact(r, Id::unique(("home_folder_row", id)), Sense::click());
        let detail = folder_detail(p, id);
        a11y::named_button(&resp, &spoken(t, f, &detail));
        if off_screen(ui, &resp, r) {
            continue;
        }
        if resp.hovered() {
            ui.painter().rect_filled(r, CornerRadius::same(5), t.hover);
        }
        focus_ring(ui, t, r, &resp, 5);
        // From the row's start edge: its right in a right-to-left window.
        let fx = |x: f32| widgets::flip_x(rtl, r, x);
        let ink = folder_ink(t, f, t.icon);
        icons::paint(ui.painter(), Rect::from_center_size(pos2(fx(r.min.x + 20.0), r.center().y), vec2(16.0, 16.0)), Icon::Folder, ink);
        let name = widgets::elide_font(ui, &f.name, width * 0.45, regular(12.0));
        let painted = ui.painter().text(pos2(fx(r.min.x + 40.0), r.center().y), start, name, regular(12.0), t.text);
        if p.is_favorite(&Favorite::Folder(id.clone())) {
            let x = if rtl { painted.min.x - 12.0 } else { painted.max.x + 12.0 };
            favorite_badge(ui.painter(), t, pos2(x, r.center().y));
        }
        ui.painter().text(pos2(fx(r.min.x + width * 0.55), r.center().y), start, &detail, regular(11.5), t.text_secondary);
        if f.created > 0 {
            let made = trf("Created {when}", &[("when", &crate::home_recents::ago(now, f.created))]);
            // At the row's end edge: its left in a right-to-left window.
            ui.painter().text(pos2(fx(r.max.x - 12.0), r.center().y), widgets::start_align(!rtl), made, regular(11.5), t.text_secondary);
        }
        ui.painter().line_segment([pos2(r.min.x, r.max.y - 0.5), pos2(r.max.x, r.max.y - 0.5)], Stroke::new(1.0, t.border.gamma_multiply(0.6)));
        if let Some(a) = folder_interact(ui, t, p, id, &resp, r, 5) {
            action = Some(a);
        }
    }
    action
}

/// What a page with nothing to show says, and what it offers.
fn empty(app: &mut FigApp, ui: &mut Ui, t: &Tokens, page: &Page) {
    let filtered = !app.ui.home_view.projects.filter.trim().is_empty() || app.ui.home_view.projects.kind != KindFilter::All;
    ui.add_space(24.0);
    let (title, line) = if filtered {
        (tr("Nothing here matches"), tr("Try another filter, or show all types."))
    } else {
        match page {
            Page::All => (tr("No projects yet"), tr("Files you open or save show up here, and stay here when they leave Recents.")),
            Page::Folders => (tr("No folders yet"), tr("Make a folder for each client, then drag files onto it.")),
            Page::Favorites => (tr("No favorites yet"), tr("Add folders and files here from their menus.")),
            Page::Folder(_) => (tr("This folder is empty"), tr("Drag files here, or choose Move to folder in a file's menu.")),
        }
    };
    ui.caption(egui::RichText::new(title).font(semibold(13.0)).color(t.text));
    ui.add_space(6.0);
    widgets::label(ui, line, t.text_secondary);
    ui.add_space(14.0);
    // New folder is in the page's heading.
    if filtered && widgets::button(ui, tr("Clear filters"), false, true).clicked() {
        app.ui.home_view.projects.filter.clear();
        app.ui.home_view.projects.kind = KindFilter::All;
    }
}

// ---------------------------------------------------------------------------------------------
// The home search.

/// The folders whose name has `query` and the library's files (not open, not among the recent
/// files) whose name or folder has it, a row each. How many are listed.
pub(crate) fn search(app: &mut FigApp, ui: &mut Ui, t: &Tokens, query: &str) -> usize {
    if !available() {
        return 0;
    }
    let lib = &app.session.projects;
    let folders: Vec<&Folder> = lib.sorted_folders().into_iter().filter(|f| f.name.to_lowercase().contains(query)).collect();
    let recents: HashSet<&String> = crate::home_recents::listed(&app.session.prefs.recent_files).collect();
    let files: Vec<(&str, String)> = lib
        .files
        .iter()
        .filter(|f| !recents.contains(&f.path) && !app.session.docs.iter().any(|d| d.path.as_deref() == Some(f.path.as_str())))
        .filter(|f| allowed(&f.path, Access::Read))
        .map(|f| (f.path.as_str(), f.folder.as_deref().map_or("", |id| lib.folder_name(id)).to_string()))
        .filter(|(path, folder)| stem(path).to_lowercase().contains(query) || folder.to_lowercase().contains(query))
        .collect();
    let mut open = None;
    let mut show = None;
    if !folders.is_empty() {
        crate::home::subheading(ui, t, tr("Folders"));
        for f in &folders {
            let detail = folder_detail(lib, &f.id);
            let row = crate::home::FileRow {
                mark: Some((Icon::Folder, folder_ink(t, f, t.icon))),
                name: &f.name,
                ink: t.text,
                detail: &detail,
                detail_size: 11.0,
                detail_ink: t.text_secondary,
            };
            if crate::home::listed_as(ui, t, Id::unique(("search_folder", &f.id)), 36.0, &row, &spoken(t, f, &detail)) {
                show = Some(f.id.clone());
            }
        }
    }
    if !files.is_empty() {
        crate::home::subheading(ui, t, tr("Projects"));
        for (path, folder) in &files {
            let name = stem(path);
            let detail = if folder.is_empty() { path.to_string() } else { folder.clone() };
            let row = crate::home::FileRow {
                mark: Some((Icon::Page, t.icon)),
                name: &name,
                ink: t.text,
                detail: &detail,
                detail_size: 11.0,
                detail_ink: t.text_secondary,
            };
            if crate::home::listed(ui, t, Id::unique(("search_project", path)), 36.0, &row) {
                open = Some(path.to_string());
            }
        }
    }
    let count = folders.len() + files.len();
    if let Some(id) = show {
        open_folder(app, &id);
    }
    if let Some(path) = open {
        crate::home_recents::apply(app, Action::Open(path), VIEW);
    }
    count
}

// ---------------------------------------------------------------------------------------------
// Dialogs.

/// The library's dialogs: New folder, Rename folder, Delete folder, Remove from projects, and the
/// questions about a library another window changed and about quitting without the changes.
pub fn dialogs(app: &mut FigApp, ctx: &egui::Context) {
    changed_question(app, ctx);
    quit_question(app, ctx);
    let Some(mut dialog) = app.ui.home_view.projects.dialog.take() else { return };
    let t = Tokens::get(ctx);
    let focus = std::mem::take(&mut app.ui.home_view.projects.focus_dialog);
    let (mut open, mut cancel, mut go) = (true, false, false);
    let lib = &app.session.projects;
    let title = match &dialog {
        Dialog::NewFolder { .. } => tr("New folder"),
        Dialog::Rename { .. } => tr("Rename folder"),
        Dialog::Delete { .. } => tr("Delete folder"),
        Dialog::Forget { .. } => tr("Remove from projects"),
    };
    let mut problem: Option<String> = None;
    crate::dialogs::window(title, ctx).id(Id::unique("home_projects_dialog")).open(&mut open).show(ctx, |ui| {
        ui.set_width(400.0);
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        match &mut dialog {
            Dialog::NewFolder { name, files } => {
                if !files.is_empty() {
                    widgets::label(ui, &trn("{n} files go in it", files.len(), &[]), t.text_secondary);
                }
                go = name_field(ui, name, focus);
                if lib.name_taken(name, None) {
                    widgets::label(ui, tr("Another folder has this name: the new one gets a number."), t.text_secondary);
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    go |= widgets::button(ui, tr("Create"), true, true).clicked();
                    cancel = widgets::button(ui, tr("Cancel"), false, true).clicked();
                });
            }
            Dialog::Rename { id, name } => {
                go = name_field(ui, name, focus);
                if figcraft_engine::projects::clean_name(name).is_empty() {
                    problem = Some(tr("A folder needs a name.").into());
                } else if lib.name_taken(name, Some(id)) {
                    problem = Some(tr("Another folder has this name.").into());
                }
                if let Some(why) = &problem {
                    widgets::label(ui, why, t.danger);
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    go |= widgets::button(ui, tr("Rename"), true, problem.is_none()).clicked();
                    cancel = widgets::button(ui, tr("Cancel"), false, true).clicked();
                });
                go &= problem.is_none();
            }
            Dialog::Delete { id } => {
                let name = lib.folder(id).map(|f| f.name.clone()).unwrap_or_default();
                widgets::label(ui, &trf("Delete the folder {name}?", &[("name", &name)]), t.text);
                widgets::label(ui, &trn("Its {n} files stay in All projects, in no folder.", lib.count_in(id), &[]), t.text_secondary);
                widgets::label(ui, tr("No file is deleted from your disk."), t.text_secondary);
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    go = widgets::button(ui, tr("Delete folder"), true, true).clicked();
                    cancel = widgets::button(ui, tr("Cancel"), false, true).clicked();
                });
            }
            Dialog::Forget { paths } => {
                let line = match paths.as_slice() {
                    [one] => trf("Remove {name} from your projects?", &[("name", &stem(one))]),
                    many => trn("Remove {n} files from your projects?", many.len(), &[]),
                };
                widgets::label(ui, &line, t.text);
                widgets::label(
                    ui,
                    tr("Its folder and favorite are forgotten; the file stays on your disk, and opening it again brings it back."),
                    t.text_secondary,
                );
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    go = widgets::button(ui, tr("Remove"), true, true).clicked();
                    cancel = widgets::button(ui, tr("Cancel"), false, true).clicked();
                });
            }
        }
    });
    if go {
        finish(app, dialog);
    } else if open && !cancel {
        app.ui.home_view.projects.dialog = Some(dialog);
    }
}

/// Another window saved the library since this one read it: keep this window's folders and
/// favorites (written over the other's), or use the other's (this window's changes are given up).
fn changed_question(app: &mut FigApp, ctx: &egui::Context) {
    if !app.ui.home_view.projects.changed {
        return;
    }
    let t = Tokens::get(ctx);
    let mut keep_mine = None;
    crate::dialogs::window(tr("Folders changed in another window"), ctx).id(Id::unique("home_projects_changed")).show(ctx, |ui| {
        ui.set_width(400.0);
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        widgets::label(ui, tr("Another FigCraft window saved your folders and favorites after this window read them."), t.text);
        widgets::label(
            ui,
            tr("Keep this window's, replacing the other window's changes, or use the other window's, giving up this window's."),
            t.text_secondary,
        );
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if widgets::button(ui, tr("Keep this window's"), true, true).clicked() {
                keep_mine = Some(true);
            }
            if widgets::button(ui, tr("Use the other window's"), false, true).clicked() {
                keep_mine = Some(false);
            }
        });
    });
    if let Some(mine) = keep_mine {
        app.settle_changed(mine);
    }
}

/// The last window is closing and the library's changes couldn't be kept: stay, or quit without
/// them.
fn quit_question(app: &mut FigApp, ctx: &egui::Context) {
    let Some(why) = app.ui.home_view.projects.quit_unsaved.clone() else { return };
    let t = Tokens::get(ctx);
    let (mut open, mut stay, mut quit) = (true, false, false);
    crate::dialogs::window(tr("Folders not saved"), ctx).id(Id::unique("home_projects_quit")).order(egui::Order::Foreground).open(&mut open).show(
        ctx,
        |ui| {
            ui.set_width(400.0);
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
            widgets::label(ui, &trf("Your folders and favorites couldn't be saved: {error}", &[("error", &why)]), t.text);
            widgets::label(ui, tr("Quitting now loses the changes made to them since they were last saved."), t.text_secondary);
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                stay = widgets::button(ui, tr("Cancel"), true, true).clicked();
                quit = widgets::button(ui, tr("Quit anyway"), false, true).clicked();
            });
        },
    );
    if quit {
        app.ui.home_view.projects.quit_unsaved = None;
        crate::windows::quit_now(app, ctx);
    } else if stay || !open {
        app.ui.home_view.projects.quit_unsaved = None;
    }
}

/// The name field of New folder and Rename; true when Enter was pressed in it.
fn name_field(ui: &mut Ui, name: &mut String, focus: bool) -> bool {
    let resp = widgets::text_input(ui, Id::unique("home_projects_name"), name, 400.0, tr("Folder name"));
    a11y::text(&resp, tr("Folder name"), name);
    if focus {
        resp.request_focus();
    }
    resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))
}

/// Do what the dialog was confirmed for.
fn finish(app: &mut FigApp, dialog: Dialog) {
    match dialog {
        Dialog::NewFolder { name, files } => match app.session.execute("projects.createFolder", &json!({"name": name})) {
            Ok(r) => {
                let id = r["id"].as_str().unwrap_or_default().to_string();
                if !files.is_empty() {
                    app.run("projects.moveFiles", json!({"paths": files, "folder": id}));
                } else {
                    open_folder(app, &id);
                }
            }
            Err(e) => app.toast(e.to_string()),
        },
        Dialog::Rename { id, name } => {
            if let Err(e) = app.session.execute("projects.renameFolder", &json!({"id": id, "name": name})) {
                app.toast(e.to_string());
            }
        }
        Dialog::Delete { id } => match app.session.execute("projects.deleteFolder", &json!({"id": id})) {
            Ok(r) => {
                let files = usize::try_from(r["files"].as_u64().unwrap_or(0)).unwrap_or(0);
                app.toast_tr(|| trn("Folder deleted; its {n} files are kept", files, &[]));
                if app.ui.home_view.folder.as_ref().is_some_and(|f| app.session.projects.folder(f).is_none()) {
                    app.ui.home_view.section = Section::Folders;
                    app.ui.home_view.folder = None;
                }
            }
            Err(e) => app.toast(e.to_string()),
        },
        Dialog::Forget { paths } => {
            app.run("projects.removeFiles", json!({"paths": paths}));
        }
    }
}

/// For `ui.inspect`: the page shown, its filters, its folders and files in order, the sidebar's
/// favourites and the dialog open.
pub fn inspect(app: &FigApp) -> Value {
    let lib = &app.session.projects;
    let page = Page::of(app);
    let (folders, files) = contents(lib, &page, app.ui.home_view.projects.kind);
    // Confined to automation roots, no file outside them is named, here as on the pages.
    let readable = |paths: &[String]| paths.iter().filter(|p| allowed(p, Access::Read)).cloned().collect::<Vec<_>>();
    let dialog = app.ui.home_view.projects.dialog.as_ref().map(|d| match d {
        Dialog::NewFolder { name, files } => json!({"kind": "newFolder", "name": name, "files": readable(files)}),
        Dialog::Rename { id, name } => json!({"kind": "rename", "id": id, "name": name}),
        Dialog::Delete { id } => json!({"kind": "delete", "id": id}),
        Dialog::Forget { paths } => json!({"kind": "forget", "paths": readable(paths)}),
    });
    json!({
        "folder": if let Page::Folder(id) = &page { Some(id.clone()) } else { None },
        "kind": app.ui.home_view.projects.kind.id(),
        "filter": app.ui.home_view.projects.filter,
        "view": View::of_section(&app.session.prefs, VIEW).id(),
        "folders": folders.iter().filter_map(|id| lib.folder(id)).map(|f| &f.name).collect::<Vec<_>>(),
        "files": files.iter().map(|p| stem(p)).collect::<Vec<_>>(),
        "favorites": lib.favorites.iter().filter_map(|f| match f {
            Favorite::Folder(id) => lib.folder(id).map(|f| f.name.clone()),
            Favorite::File(path) => allowed(path, Access::Read).then(|| stem(path)),
        }).collect::<Vec<_>>(),
        "favoritesOpen": !app.ui.home_view.projects.favorites_closed,
        "dialog": dialog,
        "unsaved": lib.unsaved,
        "changedElsewhere": app.ui.home_view.projects.changed,
        "quitUnsaved": app.ui.home_view.projects.quit_unsaved,
    })
}
