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
//! Its Members page lists everyone; the team's admins also invite people (access, admin, how many
//! may join, for how long, then copy the link: the browser's when the team has one), revoke open
//! invitations, and change or remove members. Everyone may leave. The Join a team dialog takes an
//! invitation link and a name; the browser opens it filled in from a page address with `#team=`.
//!
//! Everything here acts through the `team.*` commands, sent without the window waiting for the
//! server ([`FigApp::run_background`]), and reads what they left in the engine
//! ([`Session::team_now`](figcraft_engine::Session::team_now)). A team's files are asked once a run
//! when the home screen shows, and again when its page shows after something else was. No key is
//! shown or inspected.

use std::collections::{BTreeMap, VecDeque};

use egui::{Align2, CornerRadius, Id, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use figcraft_engine::figcraft_collab::message::{Access, InviteInfo, MemberInfo};
use figcraft_engine::live::utc_date;
use figcraft_engine::members::{JoinedTeam, TeamNow, project_of};
use figcraft_engine::online::{same_server, server_host};
use figcraft_engine::team::{TeamFile, team_link, web_link};
use serde_json::{Value, json};

use crate::FigApp;
use crate::a11y;
use crate::home::{Section, focus_ring};
use crate::i18n::{tr, tr_noop, trf, trn};
use crate::icons::{self, Icon};
use crate::theme::{Tokens, regular, semibold};
use crate::widgets;

const FILES: &str = "team.files";
const MEMBERS: &str = "team.members";
const INVITES: &str = "team.invites";

/// Space between cards, the narrowest a card gets, the most in a row, and the room under a card's
/// picture for its name and detail.
const GAP: f32 = 16.0;
const CARD_MIN: f32 = 180.0;
const MAX_COLS: usize = 5;
const CARD_TEXT: f32 = 42.0;
/// A list row's height.
const ROW: f32 = 36.0;

/// How many people an invitation lets join (0: any number), with its label.
const USES: [(u64, &str); 3] = [(1, tr_noop("One person")), (10, tr_noop("Up to 10 people")), (0, tr_noop("Any number"))];
/// How long an invitation works (days; 0: until it is revoked), with its label.
const DAYS: [(u64, &str); 4] = [(1, tr_noop("1 day")), (7, tr_noop("7 days")), (30, tr_noop("30 days")), (0, tr_noop("Never"))];
/// What a member may do, as the members page says it.
const ACCESS: [(Access, &str); 3] =
    [(Access::Edit, tr_noop("Can edit")), (Access::Comment, tr_noop("Can comment")), (Access::View, tr_noop("View only"))];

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

/// The members page's invitation settings.
#[derive(Clone, Debug)]
struct InviteForm {
    access: Access,
    admin: bool,
    /// Indices into [`USES`] and [`DAYS`].
    uses: usize,
    days: usize,
}

impl Default for InviteForm {
    fn default() -> Self {
        InviteForm { access: Access::Edit, admin: false, uses: 0, days: 1 }
    }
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
    /// Rename… was chosen for a project or a file, with the name being typed.
    renaming: Option<(Renaming, String)>,
    /// Remove project… was chosen (team, id, name): the question shows.
    remove_project: Option<(String, String, String)>,
    invite: InviteForm,
    /// The invitation made last: its team, its link and the browser's.
    made: Option<(String, String, Option<String>)>,
    /// Leave… was chosen for this team (its server and name): the question shows.
    leave: Option<(String, String)>,
    /// Remove… was chosen for this member (team, id, name): the question shows.
    remove: Option<(String, String, String)>,
    /// Rename… was chosen for this member (team, id) and the name being typed.
    rename: Option<(String, String, String)>,
    focus_rename: bool,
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
/// " · ", most recently changed first.
fn groups(now: &TeamNow) -> Vec<Group> {
    let files = now.files.as_deref().unwrap_or_default();
    let mut out: Vec<Group> = match &now.projects {
        Some(projects) => projects
            .iter()
            .map(|p| Group {
                view: Narrow::Project(p.id.clone()),
                name: p.name.clone(),
                files: files.iter().filter(|f| now.placed.get(&f.file) == Some(&p.id)).cloned().collect(),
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
            Page::Members => members_page(app, ui, t, &team),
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

/// The team's files: its projects as rows of cards, or one project's (or those in no project).
fn files_page(app: &mut FigApp, ui: &mut Ui, t: &Tokens, team: &JoinedTeam) {
    let now = app.session.team_now(&team.server).cloned().unwrap_or_default();
    let all = groups(&now);
    let view = app.ui.teams.view.clone();
    let group = match &view {
        Narrow::All => None,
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
    let count = group.as_ref().map_or_else(|| now.files.as_ref().map_or(0, Vec::len), |g| g.files.len());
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
            if can_edit {
                // Made at once, in the project whose page this is (else in none), and opened.
                let into = project.as_ref().map(|p| p.id.clone());
                if widgets::button(ui, tr("New board"), false, true).clicked() {
                    new_file(app, &team.server, true, into.clone());
                }
                if widgets::button(ui, tr("New design file"), true, true).clicked() {
                    new_file(app, &team.server, false, into);
                }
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
/// and open it at once: the home screen gives way to it.
fn new_file(app: &mut FigApp, server: &str, board: bool, project: Option<String>) {
    if app.run("team.new", json!({"team": server, "board": board, "project": project})).is_some() {
        app.ui.home = false;
    }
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
}

/// A file: a picture place, its title and when it changed (and who is in it). A click opens it;
/// its context menu (a secondary click, or Shift+F10) opens it, copies its link and, for those who
/// may edit, moves it to another project (on a server that keeps them) and renames it.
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
    let (x, align) = if rtl { (r.max.x - 2.0, Align2::RIGHT_CENTER) } else { (r.min.x + 2.0, Align2::LEFT_CENTER) };
    let w = r.width() - 4.0;
    ui.painter().text(pos2(x, thumb.max.y + 15.0), align, widgets::elide_font(ui, &title, w, semibold(12.0)), semibold(12.0), t.text);
    ui.painter().text(pos2(x, thumb.max.y + 32.0), align, widgets::elide_font(ui, &detail, w, regular(11.0)), regular(11.0), t.text_secondary);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let can_edit = may_edit(team);
    let here = now.placed.get(&f.file).cloned();
    let mut action = resp.clicked().then_some(CardAction::Open);
    // Its menu opens from the keyboard too: Shift+F10 on the card that has it.
    let keyed = resp.has_focus() && ui.input_mut(|i| i.consume_key(egui::Modifiers::SHIFT, egui::Key::F10));
    crate::right::context_popup_or_keys(&resp, keyed).width(220.0).show(|ui| {
        if crate::right::menu_item(ui, tr("Open"), "") {
            action = Some(CardAction::Open);
            ui.close();
        }
        if crate::right::menu_item(ui, tr("Copy link"), "") {
            action = Some(CardAction::CopyLink);
            ui.close();
        }
        if let Some(projects) = now.projects.as_ref().filter(|_| can_edit) {
            ui.menu_button(tr("Move to"), |ui| {
                for p in projects {
                    if crate::right::menu_check(ui, here.as_deref() == Some(p.id.as_str()), &p.name, "") {
                        action = Some(CardAction::Move(Some((p.id.clone(), p.name.clone()))));
                        ui.close();
                    }
                }
                widgets::separator(ui);
                if crate::right::menu_check(ui, here.is_none(), tr("No project"), "") {
                    action = Some(CardAction::Move(None));
                    ui.close();
                }
            });
        }
        if can_edit && crate::right::menu_item(ui, tr("Rename…"), "") {
            action = Some(CardAction::Rename);
            ui.close();
        }
    });
    match action {
        Some(CardAction::Open) => open(app, server, &f.file),
        Some(CardAction::CopyLink) => copy_file_link(app, server, &team.web, &f.file),
        // Where it is already: nothing to ask.
        Some(CardAction::Move(to)) if to.as_ref().map(|(id, _)| id) == here.as_ref() => {}
        Some(CardAction::Move(to)) => {
            let (project, name) = to.map_or((None, tr("No project").to_string()), |(id, name)| (Some(id), name));
            let said = trf("Moved {file} to {project}", &[("file", &title), ("project", &name)]);
            let done: crate::Done = Box::new(move |app, ctx, _| {
                app.toast(said);
                ctx.request_repaint();
            });
            app.run_background(ui.ctx(), "team.moveFile", json!({"team": server, "file": f.file, "project": project}), done);
        }
        Some(CardAction::Rename) => {
            app.ui.teams.renaming = Some((Renaming::File { team: server.to_string(), file: f.file.clone() }, f.name.clone()));
            app.ui.teams.focus_rename = true;
        }
        None => {}
    }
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
    widgets::label(ui, tr("A file of your team: everyone in it opens the link with their own access."), t.text_secondary);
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

// ---- the members page -------------------------------------------------------------------------

/// What a member's row says after their name.
fn member_detail(m: &MemberInfo) -> String {
    let mut parts = vec![ACCESS.iter().find(|(a, _)| *a == m.access).map_or("", |(_, l)| tr(l)).to_string()];
    if m.admin {
        parts.push(tr("Admin").to_string());
    }
    if m.online {
        parts.push(tr("Online now").to_string());
    }
    let date = utc_date(m.joined);
    parts.push(trf("Joined {date}", &[("date", &date.get(..10).unwrap_or(&date))]));
    parts.join(" · ")
}

/// What an invitation's row says.
fn invite_detail(i: &InviteInfo) -> String {
    let access = ACCESS.iter().find(|(a, _)| *a == i.access).map_or("", |(_, l)| tr(l));
    let uses = match i.max_uses {
        0 => trf("Joined with it: {count}", &[("count", &i.uses)]),
        max => trf("Used {uses} of {max}", &[("uses", &i.uses), ("max", &max)]),
    };
    let ends = match i.expires {
        Some(at) => {
            let date = utc_date(at);
            trf("Works until {date}", &[("date", &date.get(..10).unwrap_or(&date))])
        }
        None => tr("Works until revoked").to_string(),
    };
    let admin = if i.admin { format!(" · {}", tr("Admin")) } else { String::new() };
    format!("{access}{admin} · {uses} · {ends}")
}

/// The team's members; for its admins also invitations and changes to members; Leave for all.
fn members_page(app: &mut FigApp, ui: &mut Ui, t: &Tokens, team: &JoinedTeam) {
    if link_button(ui, t, &trf("← {team}", &[("team", &team.team)])) {
        app.ui.teams.page = Page::Files;
        app.ui.teams.drawn = None;
    }
    let now = app.session.team_now(&team.server).cloned().unwrap_or_default();
    let members = now.members.clone().unwrap_or_default();
    heading(ui, t, &trf("Members of {team}", &[("team", &team.team)]));
    widgets::label(ui, &format!("{} · {}", trf("Members: {count}", &[("count", &members.len())]), rights(team)), t.text_secondary);
    problems(app, ui, t, team);
    if app.session.waiting_for(MEMBERS) {
        widgets::label(ui, tr("Asking the server…"), t.text_secondary);
    }
    egui::ScrollArea::vertical().id_salt("team_members").auto_shrink([false, false]).show(ui, |ui| {
        ui.set_max_width(ui.available_width().min(720.0));
        if team.admin {
            invite_ui(app, ui, t, team);
            let invites = now.invites.clone().unwrap_or_default();
            ui.add_space(14.0);
            ui.label(egui::RichText::new(tr("Open invitations")).font(semibold(14.0)).color(t.text));
            if invites.is_empty() {
                widgets::label(ui, tr("No invitation works now."), t.text_secondary);
            }
            for i in &invites {
                invite_row(app, ui, t, team, i);
            }
        }
        ui.add_space(14.0);
        ui.label(egui::RichText::new(tr("Members")).font(semibold(14.0)).color(t.text));
        for m in &members {
            member_row(app, ui, t, team, m);
        }
        ui.add_space(18.0);
        if widgets::button(ui, tr("Leave team…"), false, true).clicked() {
            app.ui.teams.leave = Some((team.server.clone(), team.team.clone()));
        }
        widgets::label(ui, tr("Leaving takes your key out of the team: joining again needs a new invitation."), t.text_secondary);
        ui.add_space(24.0);
    });
}

/// Invite people: what they may do, whether they are admins, how many may join with the link and
/// for how long; then the link to copy.
fn invite_ui(app: &mut FigApp, ui: &mut Ui, t: &Tokens, team: &JoinedTeam) {
    ui.add_space(10.0);
    ui.label(egui::RichText::new(tr("Invite people")).font(semibold(14.0)).color(t.text));
    let form = app.ui.teams.invite.clone();
    let mut next = form.clone();
    let segmented =
        |ui: &mut Ui, labels: &[&str], at: usize| ui.allocate_ui(vec2(380.0, widgets::FIELD_H), |ui| widgets::segmented_text(ui, labels, at)).inner;
    widgets::label(ui, tr("They may"), t.text_secondary);
    let access: Vec<&str> = ACCESS.iter().map(|(_, l)| tr(l)).collect();
    if let Some(i) = segmented(ui, &access, ACCESS.iter().position(|(a, _)| *a == form.access).unwrap_or(0)) {
        next.access = ACCESS.get(i).map_or(Access::Edit, |(a, _)| *a);
    }
    if widgets::checkbox(ui, form.admin, tr("Admins: they may invite people and change members too")) {
        next.admin = !form.admin;
    }
    widgets::label(ui, tr("Who may join with the link"), t.text_secondary);
    let uses: Vec<&str> = USES.iter().map(|(_, l)| tr(l)).collect();
    if let Some(i) = segmented(ui, &uses, form.uses) {
        next.uses = i;
    }
    widgets::label(ui, tr("The link works for"), t.text_secondary);
    let days: Vec<&str> = DAYS.iter().map(|(_, l)| tr(l)).collect();
    if let Some(i) = segmented(ui, &days, form.days) {
        next.days = i;
    }
    app.ui.teams.invite = next.clone();
    let busy = app.session.waiting_for("team.invite");
    ui.add_space(4.0);
    if widgets::button(ui, if busy { tr("Making the link…") } else { tr("Make invitation link") }, true, !busy).clicked() {
        let params = json!({
            "team": team.server,
            "access": next.access.id(),
            "admin": next.admin,
            "maxUses": USES.get(next.uses).map_or(1, |u| u.0),
            "days": DAYS.get(next.days).map_or(7, |d| d.0),
        });
        let server = team.server.clone();
        let done: crate::Done = Box::new(move |app, ctx, v| {
            let link = v["link"].as_str().unwrap_or_default().to_string();
            app.ui.teams.made = Some((server.clone(), link, v["web"].as_str().map(str::to_string)));
            app.toast(tr("Invitation link made: copy it and send it to the people you invite"));
            app.run_background(ctx, INVITES, json!({"team": server}), Box::new(|_, ctx, _| ctx.request_repaint()));
        });
        app.run_background(ui.ctx(), "team.invite", params, done);
    }
    let made = app.ui.teams.made.clone().filter(|(s, _, _)| same_server(s, &team.server));
    if let Some((_, link, web)) = made {
        let shown = web.clone().unwrap_or_else(|| link.clone());
        ui.horizontal(|ui| {
            let w = (ui.available_width() - 200.0).max(120.0);
            ui.label(egui::RichText::new(widgets::elide(ui, &shown, w)).font(regular(10.5)).monospace());
            if widgets::button(ui, tr("Copy link"), true, true).clicked() {
                app.clipboard_set_text(&shown);
                app.toast(tr("Invitation link copied"));
            }
            if web.is_some() && widgets::button(ui, tr("Copy app link"), false, true).clicked() {
                app.clipboard_set_text(&link);
                app.toast(tr("Invitation link copied"));
            }
        });
        widgets::label(
            ui,
            tr("Anyone with this link can join until it is used up or stops working: send it only to the people you invite."),
            t.text_secondary,
        );
    }
}

/// An open invitation: what it gives, how often it was used, until when; Revoke.
fn invite_row(app: &mut FigApp, ui: &mut Ui, t: &Tokens, team: &JoinedTeam, i: &InviteInfo) {
    ui.horizontal(|ui| {
        let name = if i.label.is_empty() { tr("Invitation") } else { i.label.as_str() };
        ui.vertical(|ui| {
            ui.label(egui::RichText::new(name).font(regular(12.0)).color(t.text));
            widgets::label(ui, &invite_detail(i), t.text_secondary);
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let busy = app.session.waiting_for("team.revokeInvite");
            if widgets::button(ui, tr("Revoke"), false, !busy).on_hover_text(trf("Revoke {name}", &[("name", &name)])).clicked() {
                let done: crate::Done = Box::new(|app, ctx, _| {
                    app.toast(tr("Invitation revoked: nobody joins with it any more"));
                    ctx.request_repaint();
                });
                app.run_background(ui.ctx(), "team.revokeInvite", json!({"team": team.server, "id": i.id}), done);
            }
        });
    });
}

/// A member: their name and what they may do; a menu with what you may change about them.
fn member_row(app: &mut FigApp, ui: &mut Ui, t: &Tokens, team: &JoinedTeam, m: &MemberInfo) {
    let me = m.id == team.member;
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
    let name = if me { trf("{name} (you)", &[("name", &m.name)]) } else { m.name.clone() };
    let detail = member_detail(m);
    let more = Rect::from_center_size(pos2(r.max.x - 18.0, r.center().y), vec2(24.0, 24.0));
    let row = crate::home::FileRow {
        mark: Some((if m.online { Icon::LiveShared } else { Icon::LivePrivate }, if m.online { t.success } else { t.icon_secondary })),
        name: &name,
        ink: t.text,
        detail: &detail,
        detail_size: 11.0,
        detail_ink: t.text_secondary,
    };
    crate::home::file_row(ui, t, r.with_max_x(more.min.x - 4.0), &resp, &row);
    if !(team.admin || me) {
        return;
    }
    let label = trf("Actions for {name}", &[("name", &m.name)]);
    let mresp = ui.interact(more, Id::unique(("team_member_more", &team.server, &m.id)), Sense::click()).on_hover_text(&label);
    a11y::menu_button(&mresp, &label, a11y::menu_open(&mresp));
    if mresp.hovered() {
        ui.painter().rect_filled(more, CornerRadius::same(5), t.pressed);
    }
    focus_ring(ui, t, more, &mresp, 5);
    icons::paint(ui.painter(), widgets::icon_glyph_rect(more), Icon::Dots, t.icon);
    let set = |app: &mut FigApp, ctx: &egui::Context, access: Access, admin: bool| {
        let params = json!({"team": team.server, "id": m.id, "access": access.id(), "admin": admin});
        let said = trf("{name} changed: their open files close, and they join again as they may now", &[("name", &m.name)]);
        app.run_background(ctx, "team.setMember", params, Box::new(move |app, _, _| app.toast(said)));
    };
    crate::right::menu_popup(&mresp).width(240.0).show(|ui| {
        let ctx = ui.ctx().clone();
        if team.admin {
            for (access, label) in ACCESS {
                if crate::right::menu_check(ui, m.access == access, tr(label), "") && m.access != access {
                    set(app, &ctx, access, m.admin);
                    ui.close();
                }
            }
            let admin = if m.admin { tr("Remove admin rights") } else { tr("Make admin") };
            if crate::right::menu_item(ui, admin, "") {
                set(app, &ctx, m.access, !m.admin);
                ui.close();
            }
            widgets::separator(ui);
        }
        if crate::right::menu_item(ui, tr("Rename…"), "") {
            app.ui.teams.rename = Some((team.server.clone(), m.id.clone(), m.name.clone()));
            app.ui.teams.focus_rename = true;
            ui.close();
        }
        if team.admin && !me && crate::right::menu_item(ui, tr("Remove from team…"), "") {
            app.ui.teams.remove = Some((team.server.clone(), m.id.clone(), m.name.clone()));
            ui.close();
        }
    });
}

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
    let open = s.join.is_some()
        || s.new_project.is_some()
        || s.renaming.is_some()
        || s.remove_project.is_some()
        || s.leave.is_some()
        || s.remove.is_some()
        || s.rename.is_some();
    if open && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        let (join, new_project) = (s.join.is_some(), s.new_project.is_some());
        if join {
            app.cancel_background("team.join");
        }
        if new_project {
            app.cancel_background("team.createProject");
        }
        let s = &mut app.ui.teams;
        (s.join, s.new_project, s.renaming, s.remove_project, s.leave, s.remove, s.rename) = (None, None, None, None, None, None, None);
    }
}

/// Join a team, New project, the questions before removing a project, leaving or removing
/// someone, and the rename dialogs.
pub fn dialogs(app: &mut FigApp, ctx: &egui::Context) {
    dialog_keys(app, ctx);
    join_dialog(app, ctx);
    new_project_dialog(app, ctx);
    confirm_dialogs(app, ctx);
    rename_dialog(app, ctx);
    renaming_dialog(app, ctx);
}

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
        widgets::label(ui, tr("Your name in the team"), t.text_secondary);
        let named = widgets::text_input(ui, Id::unique("team_join_name"), &mut form.name, 380.0, tr("Your name"));
        a11y::text(&named, tr("Your name in the team"), &form.name);
        if std::mem::take(&mut form.focus_name) {
            named.request_focus();
        }
        if let Some(why) = &form.error {
            widgets::label(ui, why, t.danger);
        }
        let enter = (resp.lost_focus() || named.lost_focus()) && ui.input(|i| i.key_pressed(egui::Key::Enter));
        widgets::label(ui, tr("This app keeps a key of its own for the team: there is no password to remember."), t.text_secondary);
        let ready = !form.link.trim().is_empty() && !form.name.trim().is_empty() && !busy;
        ui.horizontal(|ui| {
            go = widgets::button(ui, if busy { tr("Joining…") } else { tr("Join") }, true, ready).clicked() || (enter && ready);
            cancel = widgets::button(ui, tr("Cancel"), false, true).clicked();
        });
    });
    if go {
        let done: crate::Done = Box::new(|app, _, v| {
            app.ui.teams.join = None;
            app.toast(trf("You joined {team}", &[("team", &v["name"].as_str().unwrap_or_default())]));
            if let Some(server) = v["team"].as_str() {
                go_to(app, server);
            }
        });
        let params = json!({"link": form.link.trim(), "name": form.name.trim()});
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

/// The questions before removing a project, leaving a team and removing someone from it.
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
    if let Some((server, name)) = app.ui.teams.leave.take() {
        let (mut open, mut go, mut cancel) = (true, false, false);
        crate::dialogs::window(tr("Leave team"), ctx).id(Id::unique("team_leave")).open(&mut open).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
            widgets::label(ui, &trf("Leave {team}?", &[("team", &name)]), t.text);
            widgets::label(
                ui,
                tr("Your key stops opening the team's files, and this computer forgets it. Joining again needs a new invitation."),
                t.danger,
            );
            ui.horizontal(|ui| {
                go = widgets::button(ui, tr("Leave"), true, true).clicked();
                cancel = widgets::button(ui, tr("Cancel"), false, true).clicked();
            });
        });
        if go {
            leave(app, ctx, &server, &name, false);
        } else if open && !cancel {
            app.ui.teams.leave = Some((server, name));
        }
    }
    if let Some((server, id, name)) = app.ui.teams.remove.take() {
        let (mut open, mut go, mut cancel) = (true, false, false);
        crate::dialogs::window(tr("Remove from team"), ctx).id(Id::unique("team_remove")).open(&mut open).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
            widgets::label(ui, &trf("Remove {name} from the team?", &[("name", &name)]), t.text);
            widgets::label(
                ui,
                tr("Their key stops working and their open files close (they keep their copies). They can only come back with a new invitation."),
                t.danger,
            );
            ui.horizontal(|ui| {
                go = widgets::button(ui, tr("Remove"), true, true).clicked();
                cancel = widgets::button(ui, tr("Cancel"), false, true).clicked();
            });
        });
        if go {
            let said = trf("{name} was removed from the team", &[("name", &name)]);
            app.run_background(ctx, "team.removeMember", json!({"team": server, "id": id}), Box::new(move |app, _, _| app.toast(said)));
        } else if open && !cancel {
            app.ui.teams.remove = Some((server, id, name));
        }
    }
}

fn rename_dialog(app: &mut FigApp, ctx: &egui::Context) {
    let Some((server, id, mut name)) = app.ui.teams.rename.take() else { return };
    let t = Tokens::get(ctx);
    let focus = std::mem::take(&mut app.ui.teams.focus_rename);
    let (mut open, mut go, mut cancel) = (true, false, false);
    crate::dialogs::window(tr("Rename member"), ctx).id(Id::unique("team_rename")).open(&mut open).show(ctx, |ui| {
        ui.set_width(380.0);
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        widgets::label(ui, tr("The name everyone in the team sees on their cursor and comments."), t.text_secondary);
        let resp = widgets::text_input(ui, Id::unique("team_rename_name"), &mut name, 380.0, tr("Name"));
        a11y::text(&resp, tr("Name"), &name);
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
        let params = json!({"team": server, "id": id, "name": name.trim()});
        app.run_background(ctx, "team.rename", params, Box::new(|_, ctx, _| ctx.request_repaint()));
    } else if open && !cancel {
        app.ui.teams.rename = Some((server, id, name));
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
            let groups = now.filter(|n| n.files.is_some()).map(groups);
            json!({
                "team": t.server,
                "name": t.team,
                "me": t.name,
                "access": t.access.id(),
                "admin": t.admin,
                "files": files.map(|f| f.iter().map(|f| json!({"file": f.file, "name": f.name, "project": project(f)})).collect::<Vec<_>>()),
                "keepsProjects": now.is_some_and(kept),
                "projects": groups.map(|g| g.into_iter().filter(|g| g.view != Narrow::Loose).map(|g| g.name).collect::<Vec<_>>()),
                "members": now.and_then(|n| n.members.as_ref()).map(|m| m.iter().map(|m| json!({"id": m.id, "name": m.name, "detail": member_detail(m)})).collect::<Vec<_>>()),
                "invites": now.and_then(|n| n.invites.as_ref()).map(Vec::len),
                "removed": now.is_some_and(|n| n.removed),
                "problem": now.and_then(|n| n.problem.as_deref()),
            })
        })
        .collect();
    let s = &app.ui.teams;
    let (project, loose) = match &s.view {
        Narrow::All => (None, false),
        Narrow::Project(p) => (Some(p.as_str()), false),
        Narrow::Loose => (None, true),
    };
    json!({
        "open": app.ui.home_view.section == Section::Team,
        "team": s.team,
        "page": match s.page { Page::Files => "files", Page::Members => "members" },
        "project": project,
        "noProject": loose,
        "teams": teams,
        "joinDialog": s.join.is_some(),
        "newProject": s.new_project.as_ref().map(|n| json!({"name": n.name, "error": n.error})),
        "renaming": s.renaming.as_ref().map(|(what, name)| match what {
            Renaming::Project { id, .. } => json!({"project": id, "name": name}),
            Renaming::File { file, .. } => json!({"file": file, "name": name}),
        }),
        "confirmRemoveProject": s.remove_project.as_ref().map(|r| &r.2),
        "invitationMade": s.made.is_some(),
        "confirmLeave": s.leave.as_ref().map(|l| &l.1),
        "confirmRemove": s.remove.as_ref().map(|r| &r.2),
    })
}
