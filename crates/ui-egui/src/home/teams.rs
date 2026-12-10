//! Home ▸ Teams: the teams on servers this computer is a member of ([`figcraft_engine::members`]).
//! The sidebar lists each team by its name, with its projects under it, then "No project" when some
//! of its files are in none, "New project…" for those who may edit, and "Join a team…". A team's
//! page shows its projects as rows of file cards (name, when it changed, who is in it now; an empty
//! project says so), files in no project last, searched by name; a project's page shows its files,
//! with Rename… and, for admins, Remove project…. A card opens its file with the member's own key;
//! its menu also copies its link, moves it to another project and renames it. New design file and
//! New board make a new file in the team at once, in the project whose page shows (on the team's
//! page: in no project), and open it: no dialog first. A server older than projects lists its files
//! without: a file's project is then the part of its name before " · ", and there are no project
//! actions. Renaming a team file you have open renames it on its server too ([`renamed`]).
//!
//! A file private to you shows a lock; its menu shares it with the team again, and Make private
//! makes another file yours alone. The Private option beside the new-file buttons makes new files
//! private to you at once. Archive in a file's menu takes it out of the project rows: the team's
//! Archive (in the sidebar after its projects, with a count) lists the archived files project by
//! project, each with Restore.
//!
//! Its Members page ([`members`]) shows who is in the team and their roles; admins invite people in
//! one click and change roles inline. The Join a team dialog takes an invitation link and a name
//! (none for a link that adds this device to an existing member); the browser opens it filled in
//! from a page address with `#team=`.
//!
//! Everything here acts through the `team.*` commands, sent without the window waiting for the
//! server ([`FigApp::run_background`]), and reads what they left in the engine
//! ([`Session::team_now`](figcraft_engine::Session::team_now)). A team's files are asked once a run
//! when the home screen shows, and again when its page shows after something else was. No key is
//! shown or inspected.

use std::collections::{BTreeMap, VecDeque};

use egui::{Align2, CornerRadius, Id, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use figcraft_engine::figcraft_collab::message::Access;
use figcraft_engine::members::{JoinedTeam, MemberRole, TeamNow, project_of};
use figcraft_engine::online::{same_server, server_host};
use figcraft_engine::team::{TeamFile, parse_invitation, team_link, web_link};
use serde_json::{Value, json};

use crate::FigApp;
use crate::a11y;
use crate::home::{Section, focus_ring};
use crate::i18n::{tr, trf, trn};
use crate::icons::{self, Icon};
use crate::theme::{Tokens, regular, semibold};
use crate::widgets;

mod members;

const FILES: &str = "team.files";
const MEMBERS: &str = "team.members";
const INVITES: &str = "team.invites";

/// Space between cards, the narrowest a card gets, the most in a row, and the room under a card's
/// picture for its name and detail.
const GAP: f32 = 16.0;
const CARD_MIN: f32 = 180.0;
const MAX_COLS: usize = 5;
const CARD_TEXT: f32 = 42.0;
/// The widest an archived file's row gets.
const ARCHIVE_ROW: f32 = 760.0;

/// Which page of a team shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page {
    #[default]
    Files,
    Members,
}

/// Which of a team's files its page shows.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum Narrow {
    /// All of them, project by project.
    #[default]
    All,
    /// One project's: its id (on a server older than projects, its name).
    Project(String),
    /// Those in no project.
    Loose,
    /// Its archived files, project by project.
    Archive,
}

/// The Join a team dialog.
#[derive(Clone, Debug, Default)]
pub struct JoinForm {
    pub link: String,
    pub name: String,
    focus: bool,
    /// Join was pressed and the answer hasn't been read yet.
    asked: bool,
    /// Why the last try failed (the server's words: a name someone else goes by, invitations
    /// paused, a used-up code…); the name field takes the keyboard when the name was the reason.
    error: Option<String>,
    focus_name: bool,
}

/// The New project dialog of a team (its server).
#[derive(Clone, Debug, Default)]
struct NewProject {
    team: String,
    name: String,
    focus: bool,
    /// Create was pressed and the answer hasn't been read yet; why it failed (a name the team has
    /// already…), to try another.
    asked: bool,
    error: Option<String>,
}

/// What a rename dialog renames: a project or a file of a team (its server and id).
#[derive(Clone, Debug, PartialEq, Eq)]
enum Renaming {
    Project { team: String, id: String },
    File { team: String, file: String },
}

/// UI state of the teams in the home screen.
#[derive(Default)]
pub struct TeamsUi {
    /// The team whose page shows (its server), the page, and the files it is narrowed to.
    pub team: Option<String>,
    pub page: Page,
    pub view: Narrow,
    /// The page's search text.
    query: String,
    /// The frame the page last drew in: it asks again when it shows after a gap.
    drawn: Option<u64>,
    /// Teams whose files were asked this run, and those to ask next.
    asked: Vec<String>,
    want: VecDeque<String>,
    /// The Join a team dialog (open when `Some`).
    pub join: Option<JoinForm>,
    new_project: Option<NewProject>,
    /// New files made from a team's pages are private to you (the Private option beside the
    /// new-file buttons; off until turned on).
    new_private: bool,
    /// Rename… was chosen for a project or a file, with the name being typed.
    renaming: Option<(Renaming, String)>,
    /// Remove project… was chosen (team, id, name): the question shows.
    remove_project: Option<(String, String, String)>,
    focus_rename: bool,
    /// The Members page.
    members: members::MembersUi,
}

/// The team whose page shows, if this computer is still a member.
fn current(app: &FigApp) -> Option<JoinedTeam> {
    let server = app.ui.teams.team.as_deref()?;
    app.session.teams().iter().find(|t| same_server(&t.server, server)).cloned()
}

/// Show `server`'s team page (narrowed to `view`), or its members.
pub fn go(app: &mut FigApp, server: &str, view: Narrow, page: Page) {
    let teams = &mut app.ui.teams;
    let changed = teams.page != page || !teams.team.as_deref().is_some_and(|s| same_server(s, server));
    teams.team = Some(server.to_string());
    teams.view = view;
    teams.page = page;
    if changed {
        // Asked when it shows.
        teams.drawn = None;
        teams.query.clear();
        teams.members.clear_search();
    }
    app.ui.home_view.section = Section::Team;
    app.ui.home_view.file_query.clear();
}

/// Open the Join a team dialog with `link` in it (an invitation link the app or the page was
/// opened with, or nothing): joining stays the person's own choice.
pub fn open_join(app: &mut FigApp, link: &str) {
    let name = figcraft_engine::live::display_name(&app.session.prefs);
    app.ui.home = true;
    app.ui.teams.join = Some(JoinForm { link: link.trim().to_string(), name, focus: true, ..JoinForm::default() });
}

/// Each frame on the home screen: ask each team for its files once a run, one at a time (a team
/// page that shows again asks first).
pub fn tick(app: &mut FigApp, ctx: &egui::Context) {
    let servers: Vec<String> = app.session.teams().iter().map(|t| t.server.clone()).collect();
    // A team left (here, or by a command): its page goes.
    if app.ui.teams.team.as_deref().is_some_and(|s| !servers.iter().any(|t| same_server(t, s))) {
        app.ui.teams.team = None;
        if app.ui.home_view.section == Section::Team {
            app.ui.home_view.section = Section::Recents;
        }
    }
    if !app.ui.home {
        return;
    }
    let teams = &mut app.ui.teams;
    for s in &servers {
        if !teams.asked.iter().chain(&teams.want).any(|a| same_server(a, s)) {
            teams.want.push_back(s.clone());
        }
    }
    if app.session.waiting_for(FILES) {
        return;
    }
    while let Some(server) = app.ui.teams.want.pop_front() {
        if !servers.iter().any(|s| same_server(s, &server)) {
            continue;
        }
        if !app.ui.teams.asked.iter().any(|a| same_server(a, &server)) {
            app.ui.teams.asked.push(server.clone());
        }
        app.run_background(ctx, FILES, json!({"team": server}), Box::new(|_, ctx, _| ctx.request_repaint()));
        return;
    }
}

/// The member may put files in `team` and change them (they edit, or are one of its admins).
fn may_edit(team: &JoinedTeam) -> bool {
    team.admin || team.access == Access::Edit
}

/// The team's server keeps projects (one older than them groups files by name).
fn kept(now: &TeamNow) -> bool {
    now.projects.is_some()
}

/// A file's name on its card: on a server older than projects, the part after " · ".
fn title<'a>(now: &TeamNow, f: &'a TeamFile) -> &'a str {
    if kept(now) { f.name.trim() } else { project_of(&f.name).1 }
}

/// A project of a team's page, or its files in no project.
#[derive(Clone, Debug)]
struct Group {
    /// The page that shows it.
    view: Narrow,
    name: String,
    /// Most recently changed first.
    files: Vec<TeamFile>,
}

/// The team's files by project: each of its projects by name (an empty one too), then the files in
/// no project when there are some. On a server older than projects: the parts of names before
/// " · ", most recently changed first. Archived files are left out ([`archive_groups`]).
fn groups(now: &TeamNow) -> Vec<Group> {
    let files: Vec<&TeamFile> = now.current().collect();
    let mut out: Vec<Group> = match &now.projects {
        Some(projects) => projects
            .iter()
            .map(|p| Group {
                view: Narrow::Project(p.id.clone()),
                name: p.name.clone(),
                files: files.iter().filter(|f| now.placed.get(&f.file) == Some(&p.id)).map(|f| (*f).clone()).collect(),
            })
            .collect(),
        None => {
            let mut by: BTreeMap<String, Vec<TeamFile>> = BTreeMap::new();
            for f in files {
                if let (Some(p), _) = project_of(&f.name) {
                    by.entry(p.to_string()).or_default().push(f.clone());
                }
            }
            let mut list: Vec<Group> = by.into_iter().map(|(name, files)| Group { view: Narrow::Project(name.clone()), name, files }).collect();
            let newest = |g: &Group| g.files.iter().map(|f| f.updated).max().unwrap_or(0);
            list.sort_by_key(|g| std::cmp::Reverse(newest(g)));
            list
        }
    };
    let loose: Vec<TeamFile> = now.loose().cloned().collect();
    if !loose.is_empty() {
        out.push(Group { view: Narrow::Loose, name: tr("No project").to_string(), files: loose });
    }
    for g in &mut out {
        g.files.sort_by_key(|f| std::cmp::Reverse(f.updated));
    }
    out
}

/// The team's archived files by project: each project that has some, by name, then those in no
/// project; most recently changed first.
fn archive_groups(now: &TeamNow) -> Vec<Group> {
    let archived: Vec<&TeamFile> = now.archive().collect();
    let of = |project: Option<&str>| -> Vec<TeamFile> {
        let mut files: Vec<TeamFile> =
            archived.iter().filter(|f| now.file_project(&f.file).map(|p| p.id.as_str()) == project).map(|f| (*f).clone()).collect();
        files.sort_by_key(|f| std::cmp::Reverse(f.updated));
        files
    };
    let mut out: Vec<Group> = now
        .projects
        .iter()
        .flatten()
        .map(|p| Group { view: Narrow::Project(p.id.clone()), name: p.name.clone(), files: of(Some(&p.id)) })
        .filter(|g| !g.files.is_empty())
        .collect();
    let loose = of(None);
    if !loose.is_empty() {
        out.push(Group { view: Narrow::Loose, name: tr("No project").to_string(), files: loose });
    }
    out
}

/// `file` is private to you: its lock badge shows (a server lists no one else's private files,
/// not even to an admin).
fn mine(team: &JoinedTeam, now: &TeamNow, file: &str) -> bool {
    now.private_to(file) == Some(team.member.as_str())
}

// ---- the sidebar ------------------------------------------------------------------------------

/// The teams in the home sidebar, from `y` down (not past `bottom`): each team and its projects,
/// then Join a team…. Returns the next free `y`.
pub fn sidebar(app: &mut FigApp, ui: &mut Ui, t: &Tokens, left: Rect, mut y: f32, bottom: f32) -> f32 {
    let rtl = crate::i18n::right_to_left();
    ui.painter().line_segment([pos2(left.min.x + 12.0, y + 4.0), pos2(left.max.x - 12.0, y + 4.0)], Stroke::new(1.0, t.border));
    y += 14.0;
    let (x, align) = if rtl { (left.max.x - 18.0, Align2::RIGHT_CENTER) } else { (left.min.x + 18.0, Align2::LEFT_CENTER) };
    ui.painter().text(pos2(x, y + 6.0), align, tr("Teams"), semibold(11.0), t.text_secondary);
    y += 18.0;
    let here = app.ui.home_view.file_query.trim().is_empty() && app.ui.home_view.section == Section::Team;
    let width = left.width() - 16.0;
    let row = |y: f32, h: f32, indent: f32| {
        let r = Rect::from_min_size(pos2(left.min.x + 8.0, y), vec2(width, h));
        if rtl { r.with_max_x(r.max.x - indent) } else { r.with_min_x(r.min.x + indent) }
    };
    let teams: Vec<JoinedTeam> = app.session.teams().to_vec();
    for team in &teams {
        if y + 32.0 > bottom - 34.0 {
            break;
        }
        let shown = here && app.ui.teams.team.as_deref().is_some_and(|s| same_server(s, &team.server));
        let current = shown && app.ui.teams.view == Narrow::All && app.ui.teams.page == Page::Files;
        let id = Id::unique(("home_team", &team.server));
        if side_row(ui, t, row(y, 32.0, 0.0), id, Some(Icon::Library), &team.team, "", current, true) {
            go(app, &team.server, Narrow::All, Page::Files);
        }
        y += 34.0;
        let now = app.session.team_now(&team.server).cloned().unwrap_or_default();
        for g in groups(&now) {
            if y + 28.0 > bottom - 34.0 {
                break;
            }
            let current = shown && app.ui.teams.page == Page::Files && app.ui.teams.view == g.view;
            let id = Id::unique(("home_team_project", &team.server, &g.view));
            if side_row(ui, t, row(y, 28.0, 26.0), id, None, &g.name, &g.files.len().to_string(), current, false) {
                go(app, &team.server, g.view.clone(), Page::Files);
            }
            y += 28.0;
        }
        // Its archived files, after the projects (while it has some, or its page shows).
        let archived = now.archive().count();
        let current = shown && app.ui.teams.page == Page::Files && app.ui.teams.view == Narrow::Archive;
        if (archived > 0 || current) && y + 28.0 <= bottom - 34.0 {
            let id = Id::unique(("home_team_archive", &team.server));
            if side_row(ui, t, row(y, 28.0, 26.0), id, Some(Icon::Archive), tr("Archive"), &archived.to_string(), current, false) {
                go(app, &team.server, Narrow::Archive, Page::Files);
            }
            y += 28.0;
        }
        if kept(&now) && may_edit(team) && y + 28.0 <= bottom - 34.0 {
            let id = Id::unique(("home_team_new_project", &team.server));
            if side_row(ui, t, row(y, 28.0, 26.0), id, Some(Icon::Plus), tr("New project…"), "", false, false) {
                open_new_project(app, &team.server);
            }
            y += 28.0;
        }
    }
    if y + 32.0 <= bottom {
        if side_row(ui, t, row(y, 32.0, 0.0), Id::unique("home_team_join"), Some(Icon::Plus), tr("Join a team…"), "", false, false) {
            open_join(app, "");
        }
        y += 34.0;
    }
    y
}

/// A sidebar row: its icon (or none, indented), label and count; true when chosen.
#[allow(clippy::too_many_arguments)]
fn side_row(ui: &mut Ui, t: &Tokens, r: Rect, id: Id, icon: Option<Icon>, label: &str, trail: &str, current: bool, strong: bool) -> bool {
    let resp = ui.interact(r, id, Sense::click());
    a11y::tab(&resp, label, current);
    if current || resp.hovered() {
        ui.painter().rect_filled(r, CornerRadius::same(5), if current { t.selected_row } else { t.hover });
    }
    focus_ring(ui, t, r, &resp, 5);
    let rtl = crate::i18n::right_to_left();
    let font = if strong || current { semibold(12.0) } else { regular(12.0) };
    let lead = if icon.is_some() { 36.0 } else { 10.0 };
    let room = (r.width() - lead - 32.0).max(20.0);
    let text = widgets::elide_font(ui, label, room, font.clone());
    if rtl {
        if let Some(icon) = icon {
            icons::paint(ui.painter(), Rect::from_min_size(pos2(r.max.x - 26.0, r.center().y - 8.0), vec2(16.0, 16.0)), icon, t.icon);
        }
        ui.painter().text(pos2(r.max.x - lead, r.center().y), Align2::RIGHT_CENTER, text, font, t.text);
        ui.painter().text(pos2(r.min.x + 10.0, r.center().y), Align2::LEFT_CENTER, trail, regular(11.0), t.text_secondary);
    } else {
        if let Some(icon) = icon {
            icons::paint(ui.painter(), Rect::from_min_size(pos2(r.min.x + 10.0, r.center().y - 8.0), vec2(16.0, 16.0)), icon, t.icon);
        }
        ui.painter().text(pos2(r.min.x + lead, r.center().y), Align2::LEFT_CENTER, text, font, t.text);
        ui.painter().text(pos2(r.max.x - 10.0, r.center().y), Align2::RIGHT_CENTER, trail, regular(11.0), t.text_secondary);
    }
    resp.clicked()
}

// ---- a team's page ----------------------------------------------------------------------------

/// What the member may do, as a team's page says it.
fn rights(team: &JoinedTeam) -> &'static str {
    match team.access {
        _ if team.admin => tr("you are an admin"),
        Access::Edit => tr("you may edit"),
        Access::Comment => tr("you may comment"),
        Access::View => tr("you may view"),
    }
}

/// A team's page in `area`: its files or its members.
pub fn section(app: &mut FigApp, ui: &mut Ui, area: Rect, t: &Tokens) {
    let ctx = ui.ctx().clone();
    let Some(team) = current(app) else {
        ui.painter().text(area.min, Align2::LEFT_TOP, tr("Choose a team on the left, or join one."), regular(12.0), t.text_secondary);
        return;
    };
    // Shown again after something else was: ask again.
    let frame = ctx.cumulative_frame_nr();
    if app.ui.teams.drawn.replace(frame).is_none_or(|d| d.saturating_add(1) < frame) {
        refresh(app, &ctx, &team);
    }
    ui.scope_builder(egui::UiBuilder::new().max_rect(area).layout(egui::Layout::top_down(egui::Align::Min)), |ui| {
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        ui.spacing_mut().item_spacing.y = 6.0;
        a11y::container(ui, egui::accesskit::Role::Region, &team.team);
        match app.ui.teams.page {
            Page::Files => files_page(app, ui, t, &team),
            Page::Members => members::page(app, ui, t, &team),
        }
    });
}

/// Ask what the page shows: the team's files, or its members (and, for an admin, its open
/// invitations).
fn refresh(app: &mut FigApp, ctx: &egui::Context, team: &JoinedTeam) {
    match app.ui.teams.page {
        Page::Files => {
            app.ui.teams.want.retain(|s| !same_server(s, &team.server));
            app.ui.teams.want.push_front(team.server.clone());
        }
        Page::Members => {
            app.run_background(ctx, MEMBERS, json!({"team": team.server}), Box::new(|_, ctx, _| ctx.request_repaint()));
            if team.admin {
                app.run_background(ctx, INVITES, json!({"team": team.server}), Box::new(|_, ctx, _| ctx.request_repaint()));
            }
        }
    }
}

fn heading(ui: &mut Ui, t: &Tokens, text: &str) {
    ui.label(egui::RichText::new(text).font(semibold(20.0)).color(t.text));
}

/// A text button that reads as a link.
fn link_button(ui: &mut Ui, t: &Tokens, label: &str) -> bool {
    let resp = ui.add(egui::Label::new(egui::RichText::new(label).font(regular(12.0)).color(t.accent_text)).sense(Sense::click()));
    a11y::link(&resp, label);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp.clicked()
}

/// Why the team couldn't say more: it took you out (with a way to forget it here), or it couldn't
/// be reached (with Try again).
fn problems(app: &mut FigApp, ui: &mut Ui, t: &Tokens, team: &JoinedTeam) {
    let Some(now) = app.session.team_now(&team.server).cloned() else { return };
    if now.removed {
        widgets::label(ui, &trf("Your key no longer opens {team}: you were taken out of the team.", &[("team", &team.team)]), t.danger);
        if widgets::button(ui, tr("Forget this team"), false, true).clicked() {
            leave(app, ui.ctx(), &team.server, &team.team, true);
        }
    } else if let Some(why) = &now.problem {
        ui.horizontal_wrapped(|ui| {
            widgets::label(ui, &trf("Couldn't reach {server}: {why}", &[("server", &server_host(&team.server)), ("why", why)]), t.danger);
            if widgets::button(ui, tr("Try again"), false, true).clicked() {
                app.ui.teams.drawn = None;
            }
        });
    }
}

/// The team's files: its projects as rows of cards, or one project's (or those in no project), or
/// its archived files.
fn files_page(app: &mut FigApp, ui: &mut Ui, t: &Tokens, team: &JoinedTeam) {
    let now = app.session.team_now(&team.server).cloned().unwrap_or_default();
    if app.ui.teams.view == Narrow::Archive {
        archive_page(app, ui, t, team, &now);
        return;
    }
    let all = groups(&now);
    let view = app.ui.teams.view.clone();
    let group = match &view {
        Narrow::All | Narrow::Archive => None,
        Narrow::Loose => Some(all.iter().find(|g| g.view == Narrow::Loose).cloned().unwrap_or_else(|| Group {
            view: Narrow::Loose,
            name: tr("No project").to_string(),
            files: Vec::new(),
        })),
        Narrow::Project(_) => match all.iter().find(|g| g.view == view) {
            Some(g) => Some(g.clone()),
            // A project that went (removed, here or by someone else): the team's page.
            None if now.files.is_some() => {
                app.ui.teams.view = Narrow::All;
                None
            }
            None => Some(Group { view: view.clone(), name: String::new(), files: Vec::new() }),
        },
    };
    if group.is_some() && link_button(ui, t, tr("← All projects")) {
        app.ui.teams.view = Narrow::All;
    }
    let count = group.as_ref().map_or_else(|| now.current().count(), |g| g.files.len());
    let can_edit = may_edit(team);
    // A project of a server that keeps them: new files go in it, and it can be renamed and removed.
    let project = match &view {
        Narrow::Project(id) if kept(&now) => now.project(id).cloned(),
        _ => None,
    };
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            heading(ui, t, group.as_ref().map_or(team.team.as_str(), |g| g.name.as_str()));
            let sub = format!("{} · {} · {}", server_host(&team.server), trn("{n} files", count, &[]), rights(team));
            widgets::label(ui, &sub, t.text_secondary);
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if widgets::button(ui, tr("Members"), false, true).clicked() {
                app.ui.teams.page = Page::Members;
                app.ui.teams.drawn = None;
            }
            let resp = widgets::text_input(ui, Id::unique("team_search"), &mut app.ui.teams.query, 200.0, tr("Search files"));
            a11y::text(&resp, tr("Search files"), &app.ui.teams.query);
        });
    });
    if let Some(p) = &project {
        ui.horizontal(|ui| {
            if can_edit && widgets::button(ui, tr("Rename…"), false, true).on_hover_text(trf("Rename {project}", &[("project", &p.name)])).clicked()
            {
                app.ui.teams.renaming = Some((Renaming::Project { team: team.server.clone(), id: p.id.clone() }, p.name.clone()));
                app.ui.teams.focus_rename = true;
            }
            if team.admin && widgets::button(ui, tr("Remove project…"), false, true).clicked() {
                app.ui.teams.remove_project = Some((team.server.clone(), p.id.clone(), p.name.clone()));
            }
        });
    }
    if can_edit {
        // The home screen's cards, here making the file in the team: at once, in the project whose
        // page this is (else in none), and opened; with Private on, private to you as soon as it
        // is on the server.
        let into = project.as_ref().map(|p| p.id.clone());
        let private = app.ui.teams.new_private && kept(&now);
        let (mut design, mut board) = (false, false);
        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            design = super::action_card(ui, t, Icon::PenNib, tr("New design file"), tr("Start from a blank canvas"));
            board = super::action_card(ui, t, Icon::Board, tr("New board"), tr("Sticky notes, shapes and connectors"));
            // A server older than projects keeps no private files either.
            if kept(&now) && private_toggle(ui, t, app.ui.teams.new_private).clicked() {
                app.ui.teams.new_private = !app.ui.teams.new_private;
            }
        });
        if design || board {
            new_file(app, &team.server, board, into, private);
        }
        ui.add_space(4.0);
    }
    problems(app, ui, t, team);
    if let Some(session) = app.ui.live.home_join {
        crate::live::join_status(app, ui, t, session);
    }
    if now.files.is_none() {
        widgets::label(ui, &trf("Asking {server}…", &[("server", &server_host(&team.server))]), t.text_secondary);
        return;
    }
    let query = app.ui.teams.query.trim().to_lowercase();
    let matches = |f: &TeamFile| query.is_empty() || f.name.to_lowercase().contains(&query);
    ui.add_space(6.0);
    egui::ScrollArea::vertical().id_salt("team_files").auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let shown: Vec<Group> = match &group {
            Some(g) => vec![Group { files: g.files.iter().filter(|f| matches(f)).cloned().collect(), ..g.clone() }],
            // Searching: only the projects with files that match.
            None => all
                .iter()
                .map(|g| Group { files: g.files.iter().filter(|f| matches(f)).cloned().collect(), ..g.clone() })
                .filter(|g| query.is_empty() || !g.files.is_empty())
                .collect(),
        };
        if !query.is_empty() && shown.iter().all(|g| g.files.is_empty()) {
            ui.add_space(12.0);
            widgets::label(ui, &trf("Nothing matches “{query}”.", &[("query", &app.ui.teams.query.trim())]), t.text_secondary);
            return;
        }
        match shown.first().filter(|_| group.is_some()) {
            Some(g) if g.files.is_empty() => {
                ui.add_space(12.0);
                let empty = if can_edit && project.is_some() {
                    tr("No files in this project yet: New design file or New board makes one here.")
                } else {
                    tr("No files here yet.")
                };
                widgets::label(ui, empty, t.text_secondary);
            }
            Some(g) => {
                let list: Vec<&TeamFile> = g.files.iter().collect();
                ui.add_space(14.0);
                grid(app, ui, t, team, &now, &list, None);
            }
            None if shown.is_empty() => {
                ui.add_space(12.0);
                widgets::label(ui, tr("No files here yet."), t.text_secondary);
            }
            None => {
                for g in &shown {
                    project_row(app, ui, t, team, &now, g);
                }
            }
        }
        ui.add_space(32.0);
    });
}

/// Make a new design file (or a `board`) in the team on `server`, in `project` (`None`: in none),
/// `private` to you or the team's, and open it at once: the home screen gives way to it.
fn new_file(app: &mut FigApp, server: &str, board: bool, project: Option<String>, private: bool) {
    if app.run("team.new", json!({"team": server, "board": board, "project": project, "private": private})).is_some() {
        app.ui.home = false;
    }
}

/// The Private option beside the new-file buttons: a checkbox with a lock, as wide as its label.
fn private_toggle(ui: &mut Ui, t: &Tokens, on: bool) -> egui::Response {
    let label = tr("Private");
    let galley = ui.painter().layout_no_wrap(label.to_string(), regular(11.0), t.text);
    let (rect, resp) = ui.allocate_exact_size(vec2(14.0 + 6.0 + 12.0 + 4.0 + galley.size().x + 6.0, widgets::FIELD_H), Sense::click());
    a11y::checkbox(&resp, label, on);
    let resp = resp.on_hover_text(tr("New files made here are private to you: only you see them until you share them with the team."));
    let rtl = crate::i18n::right_to_left();
    let at = |x: f32, w: f32| widgets::flip_rect(rtl, rect, Rect::from_min_size(pos2(rect.min.x + x, rect.center().y - w / 2.0), vec2(w, w)));
    let b = at(0.0, 14.0);
    if on {
        ui.painter().rect_filled(b, CornerRadius::same(3), t.accent);
        icons::paint(ui.painter(), b.shrink(1.5), Icon::Check, t.accent_on);
    } else {
        ui.painter().rect_stroke(b, CornerRadius::same(3), Stroke::new(1.0, t.border_strong), StrokeKind::Inside);
    }
    icons::paint(ui.painter(), at(20.0, 12.0), Icon::Lock, t.icon);
    let (x, align) = if rtl { (rect.max.x - 36.0, Align2::RIGHT_CENTER) } else { (rect.min.x + 36.0, Align2::LEFT_CENTER) };
    ui.painter().text(pos2(x, rect.center().y), align, label, regular(11.0), t.text);
    focus_ring(ui, t, rect, &resp, 4);
    resp
}

/// The team's Archive: its archived files, project by project (by name, then those in no project),
/// each with Restore. They are kept and still open, but stay out of the project rows.
fn archive_page(app: &mut FigApp, ui: &mut Ui, t: &Tokens, team: &JoinedTeam, now: &TeamNow) {
    if link_button(ui, t, tr("← All projects")) {
        app.ui.teams.view = Narrow::All;
    }
    let count = now.archive().count();
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            heading(ui, t, tr("Archive"));
            widgets::label(ui, &format!("{} · {}", server_host(&team.server), trn("{n} files", count, &[])), t.text_secondary);
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let resp = widgets::text_input(ui, Id::unique("team_search"), &mut app.ui.teams.query, 200.0, tr("Search files"));
            a11y::text(&resp, tr("Search files"), &app.ui.teams.query);
        });
    });
    widgets::label(ui, tr("Archived files are kept and still open, but stay out of the project rows."), t.text_secondary);
    problems(app, ui, t, team);
    if let Some(session) = app.ui.live.home_join {
        crate::live::join_status(app, ui, t, session);
    }
    if now.files.is_none() {
        widgets::label(ui, &trf("Asking {server}…", &[("server", &server_host(&team.server))]), t.text_secondary);
        return;
    }
    let query = app.ui.teams.query.trim().to_lowercase();
    let shown: Vec<Group> = archive_groups(now)
        .into_iter()
        .map(|g| Group { files: g.files.into_iter().filter(|f| query.is_empty() || f.name.to_lowercase().contains(&query)).collect(), ..g })
        .filter(|g| !g.files.is_empty())
        .collect();
    ui.add_space(6.0);
    egui::ScrollArea::vertical().id_salt("team_archive").auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        if shown.is_empty() {
            ui.add_space(12.0);
            let empty = if query.is_empty() {
                tr("Nothing is archived. Archive in a file's menu takes it out of the project rows and keeps it here.").to_string()
            } else {
                trf("Nothing matches “{query}”.", &[("query", &app.ui.teams.query.trim())])
            };
            widgets::label(ui, &empty, t.text_secondary);
            return;
        }
        for g in &shown {
            ui.add_space(20.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                ui.label(egui::RichText::new(&g.name).font(semibold(15.0)).color(t.text));
                widgets::label(ui, &trn("{n} files", g.files.len(), &[]), t.text_secondary);
            });
            ui.add_space(6.0);
            for f in &g.files {
                archived_row(app, ui, t, team, now, f);
            }
        }
        ui.add_space(32.0);
    });
}

/// An archived file's row: its mark, title and when it changed (with a lock when it is private to
/// you), and Restore for those who may. A click opens it; its menu is a card's.
fn archived_row(app: &mut FigApp, ui: &mut Ui, t: &Tokens, team: &JoinedTeam, now: &TeamNow, f: &TeamFile) {
    let server = team.server.as_str();
    // Restore stays near the name on a wide page.
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width().min(ARCHIVE_ROW), 48.0), Sense::hover());
    let row = r.shrink2(vec2(0.0, 2.0));
    let resp = ui.interact(row, Id::unique(("team_archived", server, &f.file)), Sense::click());
    let title = title(now, f).to_string();
    let detail = crate::online::activity(f.updated, f.people.into());
    a11y::button(&resp, &format!("{title}, {detail}"));
    if resp.hovered() {
        ui.painter().rect_filled(row, CornerRadius::same(6), t.hover);
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    focus_ring(ui, t, row, &resp, 6);
    let rtl = crate::i18n::right_to_left();
    let at = |x: f32, w: f32, h: f32| widgets::flip_rect(rtl, row, Rect::from_min_size(pos2(row.min.x + x, row.center().y - h / 2.0), vec2(w, h)));
    icons::paint(ui.painter(), at(12.0, 18.0, 18.0), Icon::Frame, t.icon_secondary);
    // Restore, at the far end, for whoever may archive it.
    let can_restore = may_edit(team);
    let restore_w = if can_restore { ui.painter().layout_no_wrap(tr("Restore").to_string(), regular(11.0), t.text).size().x + 24.0 } else { 0.0 };
    let mut lead = 42.0;
    let resp = if mine(team, now, &f.file) {
        // On the title's line.
        let lock = widgets::flip_rect(rtl, row, Rect::from_min_size(pos2(row.min.x + lead, row.center().y - 15.0), vec2(14.0, 14.0)));
        icons::paint(ui.painter(), lock, Icon::Lock, t.icon);
        lead += 20.0;
        a11y::describe(&resp, tr("Only you see this file"));
        let over = ui.ctx().pointer_hover_pos().is_some_and(|p| lock.expand(4.0).contains(p));
        if over { resp.on_hover_text(tr("Only you see this file")) } else { resp }
    } else {
        resp
    };
    let room = (row.width() - lead - restore_w - 24.0).max(40.0);
    let (x, align) = if rtl { (row.max.x - lead, Align2::RIGHT_CENTER) } else { (row.min.x + lead, Align2::LEFT_CENTER) };
    ui.painter().text(pos2(x, row.center().y - 8.0), align, widgets::elide_font(ui, &title, room, semibold(12.0)), semibold(12.0), t.text);
    let (x, align) = if rtl { (row.max.x - 42.0, Align2::RIGHT_CENTER) } else { (row.min.x + 42.0, Align2::LEFT_CENTER) };
    ui.painter().text(pos2(x, row.center().y + 9.0), align, widgets::elide_font(ui, &detail, room, regular(11.0)), regular(11.0), t.text_secondary);
    let mut action = resp.clicked().then_some(CardAction::Open);
    if can_restore {
        let place = at(row.width() - 8.0 - restore_w, restore_w, widgets::FIELD_H);
        let b = ui.scope_builder(egui::UiBuilder::new().max_rect(place), |ui| widgets::button(ui, tr("Restore"), false, true)).inner;
        a11y::named_button(&b, &trf("Restore {file}", &[("file", &title)]));
        if b.clicked() {
            action = Some(CardAction::Archive(false));
        }
    }
    file_menu(ui, &resp, team, now, f, &mut action);
    act(app, ui.ctx(), team, f, &title, action);
}

/// One project: its name (to its own page) and file count, then a row of its newest files (or that
/// it has none yet).
fn project_row(app: &mut FigApp, ui: &mut Ui, t: &Tokens, team: &JoinedTeam, now: &TeamNow, g: &Group) {
    ui.add_space(22.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        let resp = ui.add(egui::Label::new(egui::RichText::new(format!("{}  ›", g.name)).font(semibold(15.0)).color(t.text)).sense(Sense::click()));
        a11y::link(&resp, &g.name);
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if resp.clicked() {
            app.ui.teams.view = g.view.clone();
        }
        widgets::label(ui, &trn("{n} files", g.files.len(), &[]), t.text_secondary);
        let people: u64 = g.files.iter().map(|f| u64::from(f.people)).sum();
        if people > 0 {
            ui.label(egui::RichText::new(trf("{count} in it now", &[("count", &people)])).font(semibold(11.0)).color(t.accent_text));
        }
    });
    ui.add_space(10.0);
    if g.files.is_empty() {
        widgets::label(ui, tr("No files yet"), t.text_secondary);
        return;
    }
    let list: Vec<&TeamFile> = g.files.iter().collect();
    grid(app, ui, t, team, now, &list, Some(1));
}

/// Cards for `files`, as many a row as fit (at most `rows` rows; a project's row says how many
/// more there are).
fn grid(app: &mut FigApp, ui: &mut Ui, t: &Tokens, team: &JoinedTeam, now: &TeamNow, files: &[&TeamFile], rows: Option<usize>) {
    let w = ui.available_width();
    let cols = (((w + GAP) / (CARD_MIN + GAP)).floor() as usize).clamp(1, MAX_COLS);
    let card_w = (w - GAP * (cols as f32 - 1.0)) / cols as f32;
    let thumb_h = (card_w * 10.0 / 16.0).round();
    let card_h = thumb_h + CARD_TEXT;
    let shown = rows.map_or(files.len(), |r| files.len().min(r * cols));
    let lines = shown.div_ceil(cols).max(1);
    let height = lines as f32 * card_h + (lines - 1) as f32 * GAP;
    let (rect, _) = ui.allocate_exact_size(vec2(w, height), Sense::hover());
    let rtl = crate::i18n::right_to_left();
    for (i, f) in files.iter().take(shown).enumerate() {
        let (row, col) = (i / cols, i % cols);
        let col = if rtl { cols - 1 - col } else { col };
        let r = Rect::from_min_size(pos2(rect.min.x + col as f32 * (card_w + GAP), rect.min.y + row as f32 * (card_h + GAP)), vec2(card_w, card_h));
        card(app, ui, t, r, thumb_h, team, now, f);
    }
    if shown < files.len() {
        ui.add_space(4.0);
        widgets::label(ui, &trf("More in this project: {count}", &[("count", &(files.len() - shown))]), t.text_secondary);
    }
}

/// What a file card's menu asked for.
enum CardAction {
    Open,
    CopyLink,
    /// Move it to this project (`None`: to none).
    Move(Option<(String, String)>),
    Rename,
    /// Make it private to you (`true`) or share it with the team again.
    Private(bool),
    /// Archive it (`true`) or restore it.
    Archive(bool),
}

/// A file: a picture place, its title and when it changed (and who is in it), with a lock on one
/// private to you. A click opens it; its context menu (a secondary click, or Shift+F10) opens it,
/// copies its link and, for those who may edit, moves it to another project (on a server that
/// keeps them), renames it, makes it private or shares it again, and archives it.
#[allow(clippy::too_many_arguments)]
fn card(app: &mut FigApp, ui: &mut Ui, t: &Tokens, r: Rect, thumb_h: f32, team: &JoinedTeam, now: &TeamNow, f: &TeamFile) {
    let server = team.server.as_str();
    let resp = ui.interact(r, Id::unique(("team_card", server, &f.file)), Sense::click());
    let title = title(now, f).to_string();
    let detail = crate::online::activity(f.updated, f.people.into());
    a11y::button(&resp, &format!("{title}, {detail}"));
    let thumb = Rect::from_min_size(r.min, vec2(r.width(), thumb_h));
    ui.painter().rect_filled(thumb, CornerRadius::same(8), t.field);
    icons::paint(ui.painter(), Rect::from_center_size(thumb.center(), vec2(22.0, 22.0)), Icon::Frame, t.icon_secondary);
    ui.painter().rect_stroke(thumb, CornerRadius::same(8), Stroke::new(1.0, if resp.hovered() { t.accent } else { t.border }), StrokeKind::Inside);
    focus_ring(ui, t, thumb, &resp, 8);
    let rtl = crate::i18n::right_to_left();
    let resp = if mine(team, now, &f.file) {
        let badge = widgets::flip_rect(rtl, thumb, Rect::from_min_size(pos2(thumb.max.x - 30.0, thumb.min.y + 8.0), vec2(22.0, 22.0)));
        lock_badge(ui, t, badge);
        a11y::describe(&resp, tr("Only you see this file"));
        let over = ui.ctx().pointer_hover_pos().is_some_and(|p| badge.contains(p));
        if over { resp.on_hover_text(tr("Only you see this file")) } else { resp }
    } else {
        resp
    };
    let (x, align) = if rtl { (r.max.x - 2.0, Align2::RIGHT_CENTER) } else { (r.min.x + 2.0, Align2::LEFT_CENTER) };
    let w = r.width() - 4.0;
    ui.painter().text(pos2(x, thumb.max.y + 15.0), align, widgets::elide_font(ui, &title, w, semibold(12.0)), semibold(12.0), t.text);
    ui.painter().text(pos2(x, thumb.max.y + 32.0), align, widgets::elide_font(ui, &detail, w, regular(11.0)), regular(11.0), t.text_secondary);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let mut action = resp.clicked().then_some(CardAction::Open);
    file_menu(ui, &resp, team, now, f, &mut action);
    act(app, ui.ctx(), team, f, &title, action);
}

/// The lock on a file private to you, in `r`.
fn lock_badge(ui: &Ui, t: &Tokens, r: Rect) {
    ui.painter().rect_filled(r, CornerRadius::same(5), t.panel);
    ui.painter().rect_stroke(r, CornerRadius::same(5), Stroke::new(1.0, t.border), StrokeKind::Inside);
    icons::paint(ui.painter(), Rect::from_center_size(r.center(), vec2(14.0, 14.0)), Icon::Lock, t.icon);
}

/// A file's context menu on `resp` (a secondary click, or Shift+F10 with the keyboard on it): Open
/// and Copy link; for those who may edit, Move to (on a server that keeps projects) and Rename…;
/// Make private or Share with the team, and Archive or Restore, as the file and the member allow.
fn file_menu(ui: &mut Ui, resp: &egui::Response, team: &JoinedTeam, now: &TeamNow, f: &TeamFile, action: &mut Option<CardAction>) {
    let can_edit = may_edit(team);
    let here = now.placed.get(&f.file).cloned();
    let yours = mine(team, now, &f.file);
    let archived = now.is_archived(&f.file);
    // Its menu opens from the keyboard too: Shift+F10 on the card that has it.
    let keyed = resp.has_focus() && ui.input_mut(|i| i.consume_key(egui::Modifiers::SHIFT, egui::Key::F10));
    let item = |ui: &mut Ui, label: &str, chosen: CardAction, action: &mut Option<CardAction>| {
        if crate::right::menu_item(ui, label, "") {
            *action = Some(chosen);
            ui.close();
        }
    };
    crate::right::context_popup_or_keys(resp, keyed).width(220.0).show(|ui| {
        item(ui, tr("Open"), CardAction::Open, action);
        item(ui, tr("Copy link"), CardAction::CopyLink, action);
        if let Some(projects) = now.projects.as_ref().filter(|_| can_edit) {
            ui.menu_button(tr("Move to"), |ui| {
                for p in projects {
                    if crate::right::menu_check(ui, here.as_deref() == Some(p.id.as_str()), &p.name, "") {
                        *action = Some(CardAction::Move(Some((p.id.clone(), p.name.clone()))));
                        ui.close();
                    }
                }
                widgets::separator(ui);
                if crate::right::menu_check(ui, here.is_none(), tr("No project"), "") {
                    *action = Some(CardAction::Move(None));
                    ui.close();
                }
            });
        }
        if can_edit {
            item(ui, tr("Rename…"), CardAction::Rename, action);
        }
        // Private and archived files need a server that keeps projects.
        if !kept(now) {
            return;
        }
        // Your own private file goes back to the team at any access; making one private needs
        // edit access, as archiving does.
        if yours || can_edit {
            widgets::separator(ui);
        }
        if yours {
            item(ui, tr("Share with the team"), CardAction::Private(false), action);
        } else if can_edit {
            item(ui, tr("Make private"), CardAction::Private(true), action);
        }
        let archive = can_edit;
        if archive {
            item(ui, if archived { tr("Restore") } else { tr("Archive") }, CardAction::Archive(!archived), action);
        }
    });
}

/// Do what a file's card or row (or its menu) asked for.
fn act(app: &mut FigApp, ctx: &egui::Context, team: &JoinedTeam, f: &TeamFile, title: &str, action: Option<CardAction>) {
    let server = team.server.as_str();
    let here = app.session.team_now(server).and_then(|n| n.placed.get(&f.file).cloned());
    match action {
        Some(CardAction::Open) => open(app, server, &f.file),
        Some(CardAction::CopyLink) => copy_file_link(app, server, &team.web, &f.file),
        // Where it is already: nothing to ask.
        Some(CardAction::Move(to)) if to.as_ref().map(|(id, _)| id) == here.as_ref() => {}
        Some(CardAction::Move(to)) => {
            let (project, name) = to.map_or((None, tr("No project").to_string()), |(id, name)| (Some(id), name));
            let said = trf("Moved {file} to {project}", &[("file", &title), ("project", &name)]);
            app.run_background(ctx, "team.moveFile", json!({"team": server, "file": f.file, "project": project}), toast_when_done(said));
        }
        Some(CardAction::Rename) => {
            app.ui.teams.renaming = Some((Renaming::File { team: server.to_string(), file: f.file.clone() }, f.name.clone()));
            app.ui.teams.focus_rename = true;
        }
        Some(CardAction::Private(private)) => {
            let said =
                if private { trf("Only you see {file} now", &[("file", &title)]) } else { trf("Shared {file} with the team", &[("file", &title)]) };
            let params = json!({"team": server, "file": f.file, "private": private});
            app.run_background(ctx, "team.setPrivate", params, toast_when_done(said));
        }
        Some(CardAction::Archive(archived)) => {
            let said = if archived {
                trf("Archived {file}: it is in the team's Archive now", &[("file", &title)])
            } else {
                trf("Restored {file}", &[("file", &title)])
            };
            let params = json!({"team": server, "file": f.file, "archived": archived});
            app.run_background(ctx, "team.setArchived", params, toast_when_done(said));
        }
        None => {}
    }
}

/// What a command run in the background does when it is done: say `said`.
fn toast_when_done(said: String) -> crate::Done {
    Box::new(move |app, ctx, _| {
        app.toast(said);
        ctx.request_repaint();
    })
}

/// Open `file` of the team on `server` with the member's key; its tab shows once it arrives.
fn open(app: &mut FigApp, server: &str, file: &str) {
    let Some(r) = app.run("team.open", json!({"team": server, "file": file})) else { return };
    if r["alreadyOpen"] == true && !r["document"].is_null() {
        app.ui.home = false;
    } else {
        app.ui.live.home_join = r["session"].as_u64();
    }
}

/// Copy the link to `file` everyone in the team opens with their own access: the browser's when
/// the team has a browser build. No key is in it.
fn copy_file_link(app: &mut FigApp, server: &str, web: &str, file: &str) {
    if web.is_empty() {
        app.clipboard_set_text(&team_link(server, file));
        app.toast(tr("Link copied: it opens the file in FigCraft for everyone in the team"));
    } else {
        app.clipboard_set_text(&web_link(web, server, file));
        app.toast(tr("Link copied: it opens the file in the browser for everyone in the team"));
    }
}

/// The Share popover of a file of a team you are a member of: its link (never your key).
pub(crate) fn share_rows(app: &mut FigApp, ui: &mut Ui, t: &Tokens) -> bool {
    let Some(m) = app.session.live().member.clone().filter(|m| !m.file.is_empty()) else { return false };
    let web = app.session.teams().iter().find(|t| same_server(&t.server, &m.server)).map(|t| t.web.clone()).unwrap_or_default();
    let me = app.session.teams().iter().find(|t| same_server(&t.server, &m.server)).map(|t| t.member.clone());
    let private = app.session.team_now(&m.server).and_then(|n| n.private_to(&m.file)).is_some_and(|p| Some(p) == me.as_deref());
    let about = if private {
        tr("A private file of your team: only you open the link until you share the file with the team.")
    } else {
        tr("A file of your team: everyone in it opens the link with their own access.")
    };
    widgets::label(ui, about, t.text_secondary);
    if widgets::button(ui, tr("Copy link"), true, true).clicked() {
        copy_file_link(app, &m.server, &web, &m.file);
    }
    true
}

/// The open file was renamed to `name` (its name in the left panel's header): a file of a team you
/// may change is renamed on its server too, so the team's page shows the new name. Whoever can't
/// change it, and a file not on the server yet (it can't be renamed while it goes up), send
/// nothing.
pub(crate) fn renamed(app: &mut FigApp, ctx: &egui::Context, name: &str) {
    let Some(m) = app.session.live().member.clone().filter(|m| !m.file.is_empty()) else { return };
    if !app.session.teams().iter().any(|t| same_server(&t.server, &m.server) && may_edit(t)) {
        return;
    }
    let params = json!({"team": m.server, "file": m.file, "name": name});
    app.run_background(ctx, "team.renameFile", params, Box::new(|_, ctx, _| ctx.request_repaint()));
}

// ---- leaving --------------------------------------------------------------------------------

/// Leave the team on `server` (`forget`: drop it here whatever its server says).
fn leave(app: &mut FigApp, ctx: &egui::Context, server: &str, name: &str, forget: bool) {
    let said = trf("You left {team}", &[("team", &name)]);
    let done: crate::Done = Box::new(move |app, _, _| {
        app.toast(said);
        app.ui.home_view.section = Section::Recents;
    });
    app.run_background(ctx, "team.leave", json!({"team": server, "forget": forget}), done);
}

// ---- dialogs ----------------------------------------------------------------------------------

/// Escape closes the teams' dialogs.
fn dialog_keys(app: &mut FigApp, ctx: &egui::Context) {
    let s = &mut app.ui.teams;
    let open = s.join.is_some() || s.new_project.is_some() || s.renaming.is_some() || s.remove_project.is_some() || s.members.dialog_open();
    if open && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        for cmd in ["team.join", "team.createProject", "team.linkDevice"] {
            app.cancel_background(cmd);
        }
        let s = &mut app.ui.teams;
        (s.join, s.new_project, s.renaming, s.remove_project) = (None, None, None, None);
        s.members.close_dialogs();
    }
}

/// Join a team, New project, the question before removing a project, the rename dialogs, and the
/// Members page's.
pub fn dialogs(app: &mut FigApp, ctx: &egui::Context) {
    dialog_keys(app, ctx);
    join_dialog(app, ctx);
    new_project_dialog(app, ctx);
    confirm_dialogs(app, ctx);
    renaming_dialog(app, ctx);
    members::dialogs(app, ctx);
}

/// Join a team: the invitation link and your name in the team. A link that adds this device to an
/// existing member asks no name: it says so instead.
fn join_dialog(app: &mut FigApp, ctx: &egui::Context) {
    let Some(mut form) = app.ui.teams.join.take() else { return };
    let t = Tokens::get(ctx);
    let busy = app.session.waiting_for("team.join");
    // A try that failed: its reason stays in the dialog (the toast said it too), so another name
    // or link can be tried.
    if form.asked && !busy {
        form.asked = false;
        form.error = app.ui.last_error.clone();
        form.focus_name = form.error.as_deref().is_some_and(|e| e.contains("goes by"));
    }
    let device = parse_invitation(form.link.trim()).ok().filter(|i| i.device);
    // The team this device is in on that server already, if it is: the link's member takes its place.
    let had = device.as_ref().and_then(|i| app.session.teams().iter().find(|t| same_server(&t.server, &i.server)).cloned());
    let (mut open, mut go, mut cancel) = (true, false, false);
    crate::dialogs::window(tr("Join a team"), ctx).id(Id::unique("team_join_dialog")).open(&mut open).show(ctx, |ui| {
        ui.set_width(380.0);
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        ui.spacing_mut().item_spacing.y = 8.0;
        widgets::label(ui, tr("Paste the invitation link you were given."), t.text);
        let resp = widgets::text_input(ui, Id::unique("team_join_link"), &mut form.link, 380.0, "figcraft://team?…");
        a11y::text(&resp, tr("Invitation link"), &form.link);
        if std::mem::take(&mut form.focus) {
            resp.request_focus();
        }
        let mut named = None;
        match (&device, &had) {
            (Some(_), Some(had)) => {
                let about = trf("This link adds this device to {team} as an existing member: you keep your name and role.", &[("team", &had.team)]);
                widgets::label(ui, &about, t.text);
                widgets::label(
                    ui,
                    &trf("This device is in {team} as {name} now: the link's member takes that place.", &[("team", &had.team), ("name", &had.name)]),
                    t.text_secondary,
                );
            }
            (Some(i), None) => {
                let about = trf(
                    "This link adds this device to the team on {server} as an existing member: you keep your name and role.",
                    &[("server", &server_host(&i.server))],
                );
                widgets::label(ui, &about, t.text);
            }
            (None, _) => {
                widgets::label(ui, tr("Your name in the team"), t.text_secondary);
                let r = widgets::text_input(ui, Id::unique("team_join_name"), &mut form.name, 380.0, tr("Your name"));
                a11y::text(&r, tr("Your name in the team"), &form.name);
                if std::mem::take(&mut form.focus_name) {
                    r.request_focus();
                }
                named = Some(r);
            }
        }
        if let Some(why) = &form.error {
            widgets::label(ui, why, t.danger);
        }
        let left = resp.lost_focus() || named.as_ref().is_some_and(egui::Response::lost_focus);
        let enter = left && ui.input(|i| i.key_pressed(egui::Key::Enter));
        widgets::label(ui, tr("This app keeps a key of its own for the team: there is no password to remember."), t.text_secondary);
        let ready = !form.link.trim().is_empty() && (device.is_some() || !form.name.trim().is_empty()) && !busy;
        let label = match (device.is_some(), busy) {
            (true, true) => tr("Adding…"),
            (true, false) => tr("Add this device"),
            (false, true) => tr("Joining…"),
            (false, false) => tr("Join"),
        };
        ui.horizontal(|ui| {
            go = widgets::button(ui, label, true, ready).clicked() || (enter && ready);
            cancel = widgets::button(ui, tr("Cancel"), false, true).clicked();
        });
    });
    if go {
        let done: crate::Done = Box::new(|app, _, v| {
            app.ui.teams.join = None;
            let team = v["name"].as_str().unwrap_or_default();
            app.toast(if v["device"] == true {
                trf("This device is in {team} now, as {name}", &[("team", &team), ("name", &v["me"].as_str().unwrap_or_default())])
            } else {
                trf("You joined {team}", &[("team", &team)])
            });
            if let Some(server) = v["team"].as_str() {
                go_to(app, server);
            }
        });
        let params = if device.is_some() { json!({"link": form.link.trim()}) } else { json!({"link": form.link.trim(), "name": form.name.trim()}) };
        (form.asked, form.error) = (true, None);
        app.ui.last_error = None;
        app.ui.teams.join = Some(form);
        app.run_background(ctx, "team.join", params, done);
        return;
    }
    if cancel || !open {
        app.cancel_background("team.join");
    } else {
        app.ui.teams.join = Some(form);
    }
}

/// Show the files of the team on `server`.
fn go_to(app: &mut FigApp, server: &str) {
    go(app, server, Narrow::All, Page::Files);
}

/// Open the New project dialog of the team on `server`.
fn open_new_project(app: &mut FigApp, server: &str) {
    app.ui.teams.new_project = Some(NewProject { team: server.to_string(), focus: true, ..NewProject::default() });
}

/// New project: its name (it must have one), then its page, empty.
fn new_project_dialog(app: &mut FigApp, ctx: &egui::Context) {
    const CMD: &str = "team.createProject";
    let Some(mut form) = app.ui.teams.new_project.take() else { return };
    let t = Tokens::get(ctx);
    let busy = app.session.waiting_for(CMD);
    // A try that failed (a name the team has already…): its reason stays, for another name.
    if form.asked && !busy {
        form.asked = false;
        form.error = app.ui.last_error.clone();
        form.focus = true;
    }
    let (mut open, mut go, mut cancel) = (true, false, false);
    crate::dialogs::window(tr("New project"), ctx).id(Id::unique("team_new_project")).open(&mut open).show(ctx, |ui| {
        ui.set_width(380.0);
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        ui.spacing_mut().item_spacing.y = 8.0;
        widgets::label(ui, tr("Project name"), t.text_secondary);
        let resp = widgets::text_input(ui, Id::unique("team_new_project_name"), &mut form.name, 380.0, tr("Project name"));
        a11y::text(&resp, tr("Project name"), &form.name);
        if std::mem::take(&mut form.focus) {
            resp.request_focus();
        }
        if let Some(why) = &form.error {
            widgets::label(ui, why, t.danger);
        }
        let ready = !form.name.trim().is_empty() && !busy;
        let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        go = enter && ready;
        // Enter without a name keeps the keyboard in the field.
        form.focus |= enter && !ready;
        widgets::label(ui, tr("Everyone in the team sees it. New files made on its page go in it."), t.text_secondary);
        ui.horizontal(|ui| {
            go |= widgets::button(ui, if busy { tr("Creating…") } else { tr("Create") }, true, ready).clicked();
            cancel = widgets::button(ui, tr("Cancel"), false, true).clicked();
        });
    });
    if go {
        let server = form.team.clone();
        let done: crate::Done = Box::new(move |app, _, v| {
            app.ui.teams.new_project = None;
            app.toast(trf("Made the project {project}", &[("project", &v["name"].as_str().unwrap_or_default())]));
            if let Some(id) = v["id"].as_str() {
                self::go(app, &server, Narrow::Project(id.to_string()), Page::Files);
            }
        });
        let params = json!({"team": form.team, "name": form.name.trim()});
        (form.asked, form.error) = (true, None);
        app.ui.last_error = None;
        app.ui.teams.new_project = Some(form);
        app.run_background(ctx, CMD, params, done);
        return;
    }
    if cancel || !open {
        app.cancel_background(CMD);
    } else {
        app.ui.teams.new_project = Some(form);
    }
}

/// The question before removing a project.
fn confirm_dialogs(app: &mut FigApp, ctx: &egui::Context) {
    let t = Tokens::get(ctx);
    if let Some((server, id, name)) = app.ui.teams.remove_project.take() {
        let (mut open, mut go, mut cancel) = (true, false, false);
        crate::dialogs::window(tr("Remove project"), ctx).id(Id::unique("team_remove_project")).open(&mut open).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
            widgets::label(ui, &trf("Remove the project {project}?", &[("project", &name)]), t.text);
            widgets::label(ui, tr("Its files stay in the team, in no project. This can't be undone."), t.danger);
            ui.horizontal(|ui| {
                go = widgets::button(ui, tr("Remove"), true, true).clicked();
                cancel = widgets::button(ui, tr("Cancel"), false, true).clicked();
            });
        });
        if go {
            let said = trf("Removed the project {project}: its files are in no project now", &[("project", &name)]);
            let done: crate::Done = Box::new(move |app, ctx, _| {
                app.toast(said);
                app.ui.teams.view = Narrow::All;
                ctx.request_repaint();
            });
            app.run_background(ctx, "team.removeProject", json!({"team": server, "id": id}), done);
        } else if open && !cancel {
            app.ui.teams.remove_project = Some((server, id, name));
        }
    }
}

/// Rename a project or a file of a team.
fn renaming_dialog(app: &mut FigApp, ctx: &egui::Context) {
    let Some((what, mut name)) = app.ui.teams.renaming.take() else { return };
    let t = Tokens::get(ctx);
    let focus = std::mem::take(&mut app.ui.teams.focus_rename);
    let (title, hint, about) = match &what {
        Renaming::Project { .. } => (tr("Rename project"), tr("Project name"), tr("The name everyone in the team sees.")),
        Renaming::File { .. } => (tr("Rename file"), tr("File name"), tr("Its name on the team's page, for everyone in the team.")),
    };
    let (mut open, mut go, mut cancel) = (true, false, false);
    crate::dialogs::window(title, ctx).id(Id::unique("team_renaming")).open(&mut open).show(ctx, |ui| {
        ui.set_width(380.0);
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        widgets::label(ui, about, t.text_secondary);
        let resp = widgets::text_input(ui, Id::unique("team_renaming_name"), &mut name, 380.0, hint);
        a11y::text(&resp, hint, &name);
        if focus {
            resp.request_focus();
        }
        go = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        ui.horizontal(|ui| {
            go |= widgets::button(ui, tr("Rename"), true, !name.trim().is_empty()).clicked();
            cancel = widgets::button(ui, tr("Cancel"), false, true).clicked();
        });
    });
    if go && !name.trim().is_empty() {
        let (cmd, params) = match &what {
            Renaming::Project { team, id } => ("team.renameProject", json!({"team": team, "id": id, "name": name.trim()})),
            Renaming::File { team, file } => ("team.renameFile", json!({"team": team, "file": file, "name": name.trim()})),
        };
        app.run_background(ctx, cmd, params, Box::new(|_, ctx, _| ctx.request_repaint()));
    } else if open && !cancel {
        app.ui.teams.renaming = Some((what, name));
    }
}

/// The teams' state for `ui.inspect`: no key, no invitation code.
pub fn inspect(app: &FigApp) -> Value {
    let teams: Vec<Value> = app
        .session
        .teams()
        .iter()
        .map(|t| {
            let now = app.session.team_now(&t.server);
            let files = now.and_then(|n| n.files.as_ref());
            let project = |f: &TeamFile| now.and_then(|n| n.file_project(&f.file)).map(|p| p.name.clone());
            let private = |f: &TeamFile| now.and_then(|n| n.private_to(&f.file));
            let archived = |f: &TeamFile| now.is_some_and(|n| n.is_archived(&f.file));
            let groups = now.filter(|n| n.files.is_some()).map(groups);
            json!({
                "team": t.server,
                "name": t.team,
                "me": t.name,
                "access": t.access.id(),
                "admin": t.admin,
                "files": files.map(|f| f.iter().map(|f| json!({"file": f.file, "name": f.name, "project": project(f), "privateTo": private(f), "archived": archived(f)})).collect::<Vec<_>>()),
                "archived": now.map(|n| n.archive().count()),
                "keepsProjects": now.is_some_and(kept),
                "projects": groups.map(|g| g.into_iter().filter(|g| g.view != Narrow::Loose).map(|g| g.name).collect::<Vec<_>>()),
                "members": now.and_then(|n| n.members.as_ref()).map(|m| m.iter().map(|m| json!({"id": m.id, "name": m.name, "role": MemberRole::of(m.access, m.admin).id(), "online": m.online})).collect::<Vec<_>>()),
                "invites": now.and_then(|n| n.invites.as_ref()).map(Vec::len),
                "removed": now.is_some_and(|n| n.removed),
                "problem": now.and_then(|n| n.problem.as_deref()),
            })
        })
        .collect();
    let s = &app.ui.teams;
    let (project, loose) = match &s.view {
        Narrow::All | Narrow::Archive => (None, false),
        Narrow::Project(p) => (Some(p.as_str()), false),
        Narrow::Loose => (None, true),
    };
    json!({
        "open": app.ui.home_view.section == Section::Team,
        "team": s.team,
        "page": match s.page { Page::Files => "files", Page::Members => "members" },
        "project": project,
        "noProject": loose,
        "archive": s.view == Narrow::Archive,
        "newPrivate": s.new_private,
        "teams": teams,
        "joinDialog": s.join.is_some(),
        "joinAddsDevice": s.join.as_ref().is_some_and(|j| parse_invitation(j.link.trim()).is_ok_and(|i| i.device)),
        "newProject": s.new_project.as_ref().map(|n| json!({"name": n.name, "error": n.error})),
        "renaming": s.renaming.as_ref().map(|(what, name)| match what {
            Renaming::Project { id, .. } => json!({"project": id, "name": name}),
            Renaming::File { file, .. } => json!({"file": file, "name": name}),
        }),
        "confirmRemoveProject": s.remove_project.as_ref().map(|r| &r.2),
        "membersPage": s.members.inspect(),
    })
}
