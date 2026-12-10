//! Home ▸ Teams: the teams on servers this computer is a member of ([`figcraft_engine::members`]).
//! The sidebar lists each team by its name, with its projects under it (the part of a file's name
//! before " · ") and "Join a team…". A team's page shows its projects as rows of file cards (name,
//! when it changed, who is in it now), searched by name; a card opens its file with the member's
//! own key, and New file puts a new design or board in the team. Its Members page lists everyone;
//! the team's admins also invite people (access, admin, how many may join, for how long, then copy
//! the link: the browser's when the team has one), revoke open invitations, and change or remove
//! members. Everyone may leave. The Join a team dialog takes an invitation link and a name; the
//! browser opens it filled in from a page address with `#team=`.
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
use figcraft_engine::members::{JoinedTeam, project_of};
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

/// The New file dialog of a team.
#[derive(Clone, Debug, Default)]
struct NewFile {
    team: String,
    name: String,
    project: String,
    board: bool,
    focus: bool,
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
    /// The team whose page shows (its server), the page, and the project it is narrowed to.
    pub team: Option<String>,
    pub page: Page,
    pub project: Option<String>,
    /// The page's search text.
    query: String,
    /// The frame the page last drew in: it asks again when it shows after a gap.
    drawn: Option<u64>,
    /// Teams whose files were asked this run, and those to ask next.
    asked: Vec<String>,
    want: VecDeque<String>,
    /// The Join a team dialog (open when `Some`).
    pub join: Option<JoinForm>,
    new_file: Option<NewFile>,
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

/// Show `server`'s team page (narrowed to `project`), or its members.
pub fn go(app: &mut FigApp, server: &str, project: Option<String>, page: Page) {
    let teams = &mut app.ui.teams;
    let changed = teams.page != page || !teams.team.as_deref().is_some_and(|s| same_server(s, server));
    teams.team = Some(server.to_string());
    teams.project = project;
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

/// The projects of `files` with how many files each has, most recently changed first; files
/// without a project come last (`None`).
fn projects(files: &[TeamFile]) -> Vec<(Option<String>, Vec<&TeamFile>)> {
    let mut groups: BTreeMap<Option<String>, Vec<&TeamFile>> = BTreeMap::new();
    for f in files {
        groups.entry(project_of(&f.name).0.map(str::to_string)).or_default().push(f);
    }
    let mut out: Vec<(Option<String>, Vec<&TeamFile>)> = groups.into_iter().collect();
    for (_, list) in &mut out {
        list.sort_by_key(|a| std::cmp::Reverse(a.updated));
    }
    let newest = |list: &[&TeamFile]| list.first().map_or(0, |f| f.updated);
    out.sort_by(|(pa, la), (pb, lb)| pa.is_none().cmp(&pb.is_none()).then(newest(lb).cmp(&newest(la))));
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
        let current = shown && app.ui.teams.project.is_none() && app.ui.teams.page == Page::Files;
        let id = Id::unique(("home_team", &team.server));
        if side_row(ui, t, row(y, 32.0, 0.0), id, Some(Icon::Library), &team.team, "", current, true) {
            go(app, &team.server, None, Page::Files);
        }
        y += 34.0;
        let files = app.session.team_now(&team.server).and_then(|n| n.files.clone()).unwrap_or_default();
        for (project, list) in projects(&files) {
            let Some(project) = project else { continue };
            if y + 28.0 > bottom - 34.0 {
                break;
            }
            let current = shown && app.ui.teams.page == Page::Files && app.ui.teams.project.as_deref() == Some(project.as_str());
            let id = Id::unique(("home_team_project", &team.server, &project));
            if side_row(ui, t, row(y, 28.0, 26.0), id, None, &project, &list.len().to_string(), current, false) {
                go(app, &team.server, Some(project.clone()), Page::Files);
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

/// The team's files: its projects as rows of cards, or one project's.
fn files_page(app: &mut FigApp, ui: &mut Ui, t: &Tokens, team: &JoinedTeam) {
    let files = app.session.team_now(&team.server).and_then(|n| n.files.clone());
    let project = app.ui.teams.project.clone();
    if project.is_some() && link_button(ui, t, tr("← All projects")) {
        app.ui.teams.project = None;
    }
    let all = files.as_deref().unwrap_or_default();
    let in_view: Vec<&TeamFile> = all.iter().filter(|f| project.is_none() || project_of(&f.name).0 == project.as_deref()).collect();
    let can_edit = team.admin || team.access == Access::Edit;
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            heading(ui, t, project.as_deref().unwrap_or(&team.team));
            let sub = format!("{} · {} · {}", server_host(&team.server), trn("{n} files", in_view.len(), &[]), rights(team));
            widgets::label(ui, &sub, t.text_secondary);
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if widgets::button(ui, tr("Members"), false, true).clicked() {
                app.ui.teams.page = Page::Members;
                app.ui.teams.drawn = None;
            }
            if can_edit && widgets::button(ui, tr("New file…"), true, true).clicked() {
                let last = app.ui.teams.project.clone().unwrap_or_default();
                app.ui.teams.new_file = Some(NewFile { team: team.server.clone(), project: last, focus: true, ..NewFile::default() });
            }
            let resp = widgets::text_input(ui, Id::unique("team_search"), &mut app.ui.teams.query, 200.0, tr("Search files"));
            a11y::text(&resp, tr("Search files"), &app.ui.teams.query);
        });
    });
    problems(app, ui, t, team);
    if let Some(session) = app.ui.live.home_join {
        crate::live::join_status(app, ui, t, session);
    }
    let Some(_) = files else {
        widgets::label(ui, &trf("Asking {server}…", &[("server", &server_host(&team.server))]), t.text_secondary);
        return;
    };
    let query = app.ui.teams.query.trim().to_lowercase();
    let shown: Vec<TeamFile> = in_view.into_iter().filter(|f| query.is_empty() || f.name.to_lowercase().contains(&query)).cloned().collect();
    ui.add_space(6.0);
    egui::ScrollArea::vertical().id_salt("team_files").auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        if shown.is_empty() {
            ui.add_space(12.0);
            let empty = if query.is_empty() {
                tr("No files here yet.").to_string()
            } else {
                trf("Nothing matches “{query}”.", &[("query", &app.ui.teams.query.trim())])
            };
            widgets::label(ui, &empty, t.text_secondary);
            return;
        }
        match &project {
            Some(_) => {
                let mut list: Vec<&TeamFile> = shown.iter().collect();
                list.sort_by_key(|a| std::cmp::Reverse(a.updated));
                ui.add_space(14.0);
                grid(app, ui, t, &team.server, &team.web, &list, None);
            }
            None => {
                for (project, list) in projects(&shown) {
                    project_row(app, ui, t, team, project.as_deref(), &list);
                }
            }
        }
        ui.add_space(32.0);
    });
}

/// One project: its name (to its own view) and file count, then a row of its newest files.
fn project_row(app: &mut FigApp, ui: &mut Ui, t: &Tokens, team: &JoinedTeam, project: Option<&str>, files: &[&TeamFile]) {
    ui.add_space(22.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        let name = project.unwrap_or(tr("No project"));
        let resp = ui.add(egui::Label::new(egui::RichText::new(format!("{name}  ›")).font(semibold(15.0)).color(t.text)).sense(Sense::click()));
        a11y::link(&resp, name);
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if resp.clicked()
            && let Some(p) = project
        {
            app.ui.teams.project = Some(p.to_string());
        }
        widgets::label(ui, &trn("{n} files", files.len(), &[]), t.text_secondary);
        let people: u64 = files.iter().map(|f| u64::from(f.people)).sum();
        if people > 0 {
            ui.label(egui::RichText::new(trf("{count} in it now", &[("count", &people)])).font(semibold(11.0)).color(t.accent_text));
        }
    });
    ui.add_space(10.0);
    grid(app, ui, t, &team.server, &team.web, files, Some(1));
}

/// Cards for `files`, as many a row as fit (at most `rows` rows; a project's row says how many
/// more there are).
fn grid(app: &mut FigApp, ui: &mut Ui, t: &Tokens, server: &str, web: &str, files: &[&TeamFile], rows: Option<usize>) {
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
        card(app, ui, t, r, thumb_h, server, web, f);
    }
    if shown < files.len() {
        ui.add_space(4.0);
        widgets::label(ui, &trf("More in this project: {count}", &[("count", &(files.len() - shown))]), t.text_secondary);
    }
}

/// A file: a picture place, its title and when it changed (and who is in it). A click opens it;
/// its context menu opens it or copies its links.
#[allow(clippy::too_many_arguments)]
fn card(app: &mut FigApp, ui: &mut Ui, t: &Tokens, r: Rect, thumb_h: f32, server: &str, web: &str, f: &TeamFile) {
    let resp = ui.interact(r, Id::unique(("team_card", server, &f.file)), Sense::click());
    let title = project_of(&f.name).1.to_string();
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
    crate::right::context_popup(&resp).width(220.0).show(|ui| {
        if crate::right::menu_item(ui, tr("Open"), "") {
            open(app, server, &f.file);
            ui.close();
        }
        if crate::right::menu_item(ui, tr("Copy link"), "") {
            copy_file_link(app, server, web, &f.file);
            ui.close();
        }
    });
    if resp.clicked() {
        open(app, server, &f.file);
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
    let open = s.join.is_some() || s.new_file.is_some() || s.leave.is_some() || s.remove.is_some() || s.rename.is_some();
    if open && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        if s.join.is_some() {
            app.cancel_background("team.join");
        }
        let s = &mut app.ui.teams;
        (s.join, s.new_file, s.leave, s.remove, s.rename) = (None, None, None, None, None);
    }
}

/// Join a team, New file, and the questions before leaving or removing someone, and Rename.
pub fn dialogs(app: &mut FigApp, ctx: &egui::Context) {
    dialog_keys(app, ctx);
    join_dialog(app, ctx);
    new_file_dialog(app, ctx);
    confirm_dialogs(app, ctx);
    rename_dialog(app, ctx);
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
    go(app, server, None, Page::Files);
}

/// A file's full name in the team: "Project · Name", or the name alone.
fn full_name(project: &str, name: &str) -> String {
    let (p, n) = (project.trim(), name.trim());
    if p.is_empty() { n.to_string() } else { format!("{p} · {n}") }
}

fn new_file_dialog(app: &mut FigApp, ctx: &egui::Context) {
    let Some(mut nf) = app.ui.teams.new_file.take() else { return };
    let t = Tokens::get(ctx);
    let files = app.session.team_now(&nf.team).and_then(|n| n.files.clone()).unwrap_or_default();
    let names: Vec<String> = projects(&files).into_iter().filter_map(|(p, _)| p).collect();
    let (mut open, mut go, mut cancel) = (true, false, false);
    crate::dialogs::window(tr("New file in the team"), ctx).id(Id::unique("team_new_file")).open(&mut open).show(ctx, |ui| {
        ui.set_width(380.0);
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        ui.spacing_mut().item_spacing.y = 8.0;
        widgets::label(ui, tr("Name"), t.text_secondary);
        let resp = widgets::text_input(ui, Id::unique("team_new_name"), &mut nf.name, 380.0, tr("Name of the file"));
        a11y::text(&resp, tr("Name"), &nf.name);
        if std::mem::take(&mut nf.focus) {
            resp.request_focus();
        }
        go |= resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        widgets::label(ui, tr("Project"), t.text_secondary);
        let project = widgets::combo_field(ui, Id::unique("team_new_project"), &nf.project, 380.0, &names);
        if let Some(p) = project {
            nf.project = p;
        }
        widgets::label(ui, tr("Kind"), t.text_secondary);
        ui.allocate_ui(vec2(380.0, widgets::FIELD_H), |ui| {
            if let Some(i) = widgets::segmented_text(ui, &[tr("Design"), tr("Board")], usize::from(nf.board)) {
                nf.board = i == 1;
            }
        });
        let full = full_name(&nf.project, if nf.name.trim().is_empty() { tr("Name") } else { &nf.name });
        widgets::label(ui, &trf("It goes on the team's server at once as “{name}”, for everyone in the team.", &[("name", &full)]), t.text_secondary);
        ui.horizontal(|ui| {
            go |= widgets::button(ui, tr("Create"), true, !nf.name.trim().is_empty()).clicked();
            cancel = widgets::button(ui, tr("Cancel"), false, true).clicked();
        });
    });
    if go && !nf.name.trim().is_empty() {
        let name = full_name(&nf.project, &nf.name);
        if app.run("team.publish", json!({"team": nf.team, "name": name, "board": nf.board})).is_some() {
            app.ui.home = false;
        }
    } else if open && !cancel {
        app.ui.teams.new_file = Some(nf);
    }
}

/// The questions before leaving a team and before removing someone from it.
fn confirm_dialogs(app: &mut FigApp, ctx: &egui::Context) {
    let t = Tokens::get(ctx);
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

/// The teams' state for `ui.inspect`: no key, no invitation code.
pub fn inspect(app: &FigApp) -> Value {
    let teams: Vec<Value> = app
        .session
        .teams()
        .iter()
        .map(|t| {
            let now = app.session.team_now(&t.server);
            let files = now.and_then(|n| n.files.as_ref());
            json!({
                "team": t.server,
                "name": t.team,
                "me": t.name,
                "access": t.access.id(),
                "admin": t.admin,
                "files": files.map(|f| f.iter().map(|f| json!({"file": f.file, "name": f.name})).collect::<Vec<_>>()),
                "projects": files.map(|f| projects(f).into_iter().filter_map(|(p, _)| p).collect::<Vec<_>>()),
                "members": now.and_then(|n| n.members.as_ref()).map(|m| m.iter().map(|m| json!({"id": m.id, "name": m.name, "detail": member_detail(m)})).collect::<Vec<_>>()),
                "invites": now.and_then(|n| n.invites.as_ref()).map(Vec::len),
                "removed": now.is_some_and(|n| n.removed),
                "problem": now.and_then(|n| n.problem.as_deref()),
            })
        })
        .collect();
    let s = &app.ui.teams;
    json!({
        "open": app.ui.home_view.section == Section::Team,
        "team": s.team,
        "page": match s.page { Page::Files => "files", Page::Members => "members" },
        "project": s.project,
        "teams": teams,
        "joinDialog": s.join.is_some(),
        "newFile": s.new_file.is_some(),
        "invitationMade": s.made.is_some(),
        "confirmLeave": s.leave.as_ref().map(|l| &l.1),
        "confirmRemove": s.remove.as_ref().map(|r| &r.2),
    })
}
