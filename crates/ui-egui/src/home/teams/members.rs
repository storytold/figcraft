//! A team's Members page: who is in the team and what each of them may do, readable at a glance.
//!
//! - **Header:** the team to go back to, and how many members, admins and open invitations it has.
//! - **Invite people** (admins): a role and Copy invite link. One click makes the invitation and
//!   copies its link: the browser's when the team has a browser build, since it opens anywhere and
//!   the app's Join dialog takes it too. The link then shows to copy again (or the app's instead).
//!   Under it its limits, one person for 7 days unless Change… says otherwise.
//! - **People:** a row per member, you first, then the admins, then everyone else by name: an avatar,
//!   the name, online now or when they joined, and their role. Admins change a role right there;
//!   Remove from team… is under the roles. Removing someone and lowering your own role ask first,
//!   and the team's last admin stays one. Your own row's menu links another device to you (an
//!   admin's links one for anyone) and renames. More than eight people: a search.
//! - **Open invitations** (admins, when there are any), device links among them, each revocable.
//! - **Leave team…**, asked first.
//!
//! Like the rest of a team's pages, everything acts through the `team.*` commands in the background.

use egui::{Align, Align2, CornerRadius, Id, Layout, Rect, RichText, Sense, Stroke, StrokeKind, Ui, UiBuilder, pos2, vec2};
use figcraft_engine::figcraft_collab::message::{InviteInfo, MemberInfo};
use figcraft_engine::members::{JoinedTeam, MemberRole};
use figcraft_engine::online::same_server;
use serde_json::{Value, json};

use super::{INVITES, Page, heading, leave, link_button, problems};
use crate::FigApp;
use crate::a11y;
use crate::home::focus_ring;
use crate::home::home_recents::{date, short_date};
use crate::i18n::{tr, tr_noop, trf, trn};
use crate::icons::{self, Icon};
use crate::theme::{Tokens, regular, semibold};
use crate::widgets::{self, FIELD_H};

const INVITE: &str = "team.invite";
const SET_ROLE: &str = "team.setRole";
const LINK_DEVICE: &str = "team.linkDevice";

/// Who may join with an invitation (how many; 0: anyone with the link): the choice, and how the
/// line under the button says it.
const USES: [(u32, &str, &str); 3] = [
    (1, tr_noop("One person"), tr_noop("For one person")),
    (10, tr_noop("Up to 10 people"), tr_noop("For up to 10 people")),
    (0, tr_noop("Anyone with the link"), tr_noop("For anyone with the link")),
];
/// How long an invitation works (days; 0: until it is revoked), likewise.
const DAYS: [(u64, &str, &str); 4] = [
    (1, tr_noop("1 day"), tr_noop("works for 1 day")),
    (7, tr_noop("7 days"), tr_noop("works for 7 days")),
    (30, tr_noop("30 days"), tr_noop("works for 30 days")),
    (0, tr_noop("Until revoked"), tr_noop("works until revoked")),
];
/// A team with more members than this offers a search.
const SEARCH_FROM: usize = 8;
/// The page's widest column: rows wider than this read badly.
const MAX_W: f32 = 720.0;
/// A member's row and an invitation's.
const ROW_H: f32 = 52.0;
const INVITE_ROW_H: f32 = 48.0;
/// The role dropdown, the "…" button beside it, and where a row's text starts.
const ROLE_W: f32 = 128.0;
const MORE: f32 = 26.0;
const TEXT_X: f32 = 48.0;
/// How the server names a device link ("Another device for Ada"), to say it in the UI's language.
const DEVICE_LABEL: &str = "Another device for ";

/// A role as the page says it.
fn role_label(r: MemberRole) -> &'static str {
    match r {
        MemberRole::Admin => tr("Admin"),
        MemberRole::Edit => tr("Can edit"),
        MemberRole::Comment => tr("Can comment"),
        MemberRole::View => tr("Can view"),
    }
}

/// The invitation settings: the role of the people who join and the indices into [`USES`] and
/// [`DAYS`]; `open` while Change… shows the choices.
#[derive(Clone, Debug, PartialEq)]
struct InviteForm {
    role: MemberRole,
    uses: usize,
    days: usize,
    open: bool,
}

impl Default for InviteForm {
    fn default() -> Self {
        InviteForm { role: MemberRole::Edit, uses: 0, days: 1, open: false }
    }
}

/// A link made and copied: the team's server, the app's link and the browser's (when the team has
/// a browser build), and whether the app's is the one shown (and copied last).
#[derive(Clone, Debug)]
struct Made {
    team: String,
    /// The invitation's id (revoking it takes the link away).
    id: String,
    app: String,
    web: Option<String>,
    app_shown: bool,
}

impl Made {
    fn shown(&self) -> &str {
        match &self.web {
            Some(web) if !self.app_shown => web,
            _ => &self.app,
        }
    }
}

/// The dialog with a link for another device of yours (only the server's operator makes one for
/// someone else).
#[derive(Clone, Debug)]
struct DeviceLink {
    team: String,
    /// Asked and the answer not read yet; the link made (and when it stops working), or why not.
    asked: bool,
    made: Option<(Made, Option<u64>)>,
    error: Option<String>,
    copied: bool,
}

/// You chose a lower role for yourself: asked first (team, team name, your id, the role).
#[derive(Clone, Debug)]
struct OwnRole {
    team: String,
    team_name: String,
    id: String,
    role: MemberRole,
}

/// The Members page's state.
#[derive(Default)]
pub(super) struct MembersUi {
    query: String,
    invite: InviteForm,
    made: Option<Made>,
    device: Option<DeviceLink>,
    own_role: Option<OwnRole>,
    /// Remove from team… was chosen (team, id, name), Rename… (team, id, the name being typed) and
    /// Leave team… (team, its name): the question shows.
    remove: Option<(String, String, String)>,
    rename: Option<(String, String, String)>,
    focus_rename: bool,
    leave: Option<(String, String)>,
}

impl MembersUi {
    pub(super) fn clear_search(&mut self) {
        self.query.clear();
    }

    pub(super) fn dialog_open(&self) -> bool {
        self.device.is_some() || self.own_role.is_some() || self.remove.is_some() || self.rename.is_some() || self.leave.is_some()
    }

    pub(super) fn close_dialogs(&mut self) {
        (self.device, self.own_role, self.remove, self.rename, self.leave) = (None, None, None, None, None);
    }

    /// Its state for `ui.inspect`: no link, no key.
    pub(super) fn inspect(&self) -> Value {
        json!({
            "inviteRole": self.invite.role.id(),
            "inviteChoices": self.invite.open,
            "invitationMade": self.made.is_some(),
            "deviceLink": self.device.as_ref().map(|d| json!({"made": d.made.is_some(), "error": d.error})),
            "confirmRole": self.own_role.as_ref().map(|r| r.role.id()),
            "confirmLeave": self.leave.as_ref().map(|l| &l.1),
            "confirmRemove": self.remove.as_ref().map(|r| &r.2),
            "renameMember": self.rename.as_ref().map(|r| &r.1),
        })
    }
}

/// "Members: 5 · Admins: 2 · Open invitations: 1" (open invitations only when they are known
/// and there are some).
fn summary(members: &[MemberInfo], invites: Option<usize>) -> String {
    let admins = members.iter().filter(|m| m.admin).count();
    let mut parts = vec![trf("Members: {count}", &[("count", &members.len())]), trf("Admins: {count}", &[("count", &admins)])];
    if let Some(n) = invites.filter(|n| *n > 0) {
        parts.push(trf("Open invitations: {count}", &[("count", &n)]));
    }
    parts.join(" · ")
}

/// You first, then the admins, then everyone else, each by name.
fn ordered(list: &[MemberInfo], me: &str) -> Vec<MemberInfo> {
    let mut out = list.to_vec();
    out.sort_by_cached_key(|m| (m.id != me, !m.admin, m.name.to_lowercase(), m.id.clone()));
    out
}

/// A section's title, with a hairline under it.
fn section_title(ui: &mut Ui, t: &Tokens, title: &str) {
    ui.label(RichText::new(title).font(semibold(14.0)).color(t.text));
    hairline(ui, t);
}

fn hairline(ui: &mut Ui, t: &Tokens) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().line_segment([r.left_center(), r.right_center()], Stroke::new(1.0, t.border));
}

/// Small link text in a line of other text: Change…, Copy app link instead.
fn small_link(ui: &mut Ui, t: &Tokens, label: &str) -> egui::Response {
    let resp = ui.add(egui::Label::new(RichText::new(label).font(regular(11.0)).color(t.accent_text)).sense(Sense::click()));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

/// "✓ Copied", announced as a status.
fn copied_mark(ui: &mut Ui, t: &Tokens) {
    let resp = ui.label(RichText::new(format!("✓ {}", tr("Copied"))).font(semibold(11.0)).color(t.accent_text));
    a11y::status(&resp, tr("Copied"), tr("The link is on the clipboard"));
}

/// A link to read, select and copy, in a field `width` wide.
fn link_field(ui: &mut Ui, t: &Tokens, id: Id, link: &str, width: f32, name: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, FIELD_H), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(5), t.field);
    let mut child = ui.new_child(UiBuilder::new().max_rect(rect.shrink2(vec2(8.0, 0.0))));
    let mut text = link;
    let resp = child.add(
        egui::TextEdit::singleline(&mut text)
            .id(id)
            .frame(egui::Frame::NONE)
            .font(regular(11.0))
            .align(Align2::LEFT_CENTER)
            .text_color(t.text_secondary)
            .desired_width(rect.width() - 16.0)
            .min_size(vec2(0.0, rect.height())),
    );
    a11y::read_only_text(&resp, name, link);
    if resp.has_focus() {
        ui.painter().rect_stroke(rect, CornerRadius::same(5), Stroke::new(1.0, crate::theme::ACCENT), StrokeKind::Inside);
    }
}

/// A team's Members page.
pub(super) fn page(app: &mut FigApp, ui: &mut Ui, t: &Tokens, team: &JoinedTeam) {
    if link_button(ui, t, &trf("← {team}", &[("team", &team.team)])) {
        app.ui.teams.page = Page::Files;
        app.ui.teams.drawn = None;
    }
    let now = app.session.team_now(&team.server).cloned().unwrap_or_default();
    heading(ui, t, tr("Members"));
    match &now.members {
        Some(list) => {
            let invites = if team.admin { now.invites.as_ref().map(Vec::len) } else { None };
            widgets::label(ui, &summary(list, invites), t.text_secondary);
        }
        None => widgets::label(ui, tr("Asking the server…"), t.text_secondary),
    }
    problems(app, ui, t, team);
    ui.add_space(12.0);
    egui::ScrollArea::vertical().id_salt("team_members").auto_shrink([false, false]).show(ui, |ui| {
        let w = ui.available_width().min(MAX_W);
        ui.set_max_width(w);
        ui.spacing_mut().item_spacing.y = 6.0;
        if team.admin {
            invite_card(app, ui, t, team);
            ui.add_space(22.0);
        }
        if let Some(list) = &now.members {
            people(app, ui, t, team, list);
        }
        let invites = now.invites.clone().unwrap_or_default();
        if team.admin && !invites.is_empty() {
            ui.add_space(22.0);
            section_title(ui, t, &trf("Open invitations ({count})", &[("count", &invites.len())]));
            for (n, i) in invites.iter().enumerate() {
                invite_row(app, ui, t, team, i, n + 1 < invites.len());
            }
        }
        ui.add_space(30.0);
        hairline(ui, t);
        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            if widgets::button(ui, tr("Leave team…"), false, true).clicked() {
                app.ui.teams.members.leave = Some((team.server.clone(), team.team.clone()));
            }
            widgets::label(ui, tr("Your key stops working here; to come back you need a new invitation."), t.text_secondary);
        });
        ui.add_space(24.0);
    });
}

// ---- inviting ---------------------------------------------------------------------------------

/// Invite people: a role and one button that makes the link and copies it; the link made; its
/// limits, and Change… for them.
fn invite_card(app: &mut FigApp, ui: &mut Ui, t: &Tokens, team: &JoinedTeam) {
    let form = app.ui.teams.members.invite.clone();
    let mut next = form.clone();
    let made = app.ui.teams.members.made.clone().filter(|m| same_server(&m.team, &team.server));
    let busy = app.session.waiting_for(INVITE);
    egui::Frame::NONE.stroke(Stroke::new(1.0, t.border)).corner_radius(CornerRadius::same(8)).inner_margin(egui::Margin::same(16)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        ui.label(RichText::new(tr("Invite people")).font(semibold(14.0)).color(t.text));
        widgets::label(ui, tr("People join with this link: no account or password. Their app keeps a key of its own."), t.text_secondary);
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            let role = widgets::dropdown(ui, role_label(form.role), ROLE_W, None);
            a11y::describe(&role, tr("Role of the people who join with the link"));
            crate::right::menu_popup(&role).show(|ui| {
                for r in MemberRole::ALL {
                    if crate::right::menu_check(ui, form.role == r, role_label(r), "") {
                        next.role = r;
                        ui.close();
                    }
                }
            });
            let label = match (busy, &made) {
                (true, _) => tr("Making the link…"),
                (false, Some(_)) => tr("Copy a new link"),
                (false, None) => tr("Copy invite link"),
            };
            if widgets::button(ui, label, true, !busy).clicked() {
                make_invite(app, ui.ctx(), team, &form);
            }
        });
        if let Some(m) = &made {
            made_row(app, ui, t, m);
        }
        let (uses, days) = (USES.get(form.uses).unwrap_or(&USES[0]), DAYS.get(form.days).unwrap_or(&DAYS[1]));
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            widgets::label(ui, &format!("{} · {} · ", tr(uses.2), tr(days.2)), t.text_secondary);
            let label = if form.open { tr("Hide choices") } else { tr("Change…") };
            let resp = small_link(ui, t, label);
            a11y::disclosure(&resp, label, form.open);
            if resp.clicked() {
                next.open = !form.open;
            }
        });
        if form.open {
            choices(ui, t, &form, &mut next);
        }
    });
    if next != form {
        // Another role or other limits: the link shown was for the old ones.
        if (next.role, next.uses, next.days) != (form.role, form.uses, form.days) {
            app.ui.teams.members.made = None;
        }
        app.ui.teams.members.invite = next;
    }
}

/// Who may join and for how long.
fn choices(ui: &mut Ui, t: &Tokens, form: &InviteForm, next: &mut InviteForm) {
    let row = |ui: &mut Ui, label: &str, items: &[&str], at: usize| -> Option<usize> {
        ui.horizontal(|ui| {
            ui.allocate_ui_with_layout(vec2(96.0, FIELD_H), Layout::left_to_right(Align::Center), |ui| {
                ui.set_min_width(96.0);
                widgets::label(ui, label, t.text_secondary);
            });
            ui.allocate_ui(vec2(400.0_f32.min(ui.available_width()), FIELD_H), |ui| widgets::segmented_text(ui, items, at)).inner
        })
        .inner
    };
    let uses: Vec<&str> = USES.iter().map(|u| tr(u.1)).collect();
    if let Some(i) = row(ui, tr("Who may join"), &uses, form.uses) {
        next.uses = i;
    }
    let days: Vec<&str> = DAYS.iter().map(|d| tr(d.1)).collect();
    if let Some(i) = row(ui, tr("Works for"), &days, form.days) {
        next.days = i;
    }
}

/// Make an invitation with `form`'s role and limits, and copy its link at once.
fn make_invite(app: &mut FigApp, ctx: &egui::Context, team: &JoinedTeam, form: &InviteForm) {
    let (access, admin) = form.role.access();
    let params = json!({
        "team": team.server,
        "access": access.id(),
        "admin": admin,
        "maxUses": USES.get(form.uses).map_or(1, |u| u.0),
        "days": DAYS.get(form.days).map_or(7, |d| d.0),
    });
    let (server, name) = (team.server.clone(), team.team.clone());
    let asked = (form.role, form.uses, form.days);
    let done: crate::Done = Box::new(move |app, ctx, v| {
        let Some(link) = v["link"].as_str().filter(|l| !l.is_empty()) else { return };
        let now = &app.ui.teams.members.invite;
        if !app.ui.teams.team.as_deref().is_some_and(|s| same_server(s, &server)) {
            // Another team's page shows now: its link isn't copied in place of what you expect.
            app.toast(trf("The invitation for {team} was made after you left its page: it is under its Open invitations", &[("team", &name)]));
        } else if (now.role, now.uses, now.days) == asked {
            let id = v["id"].as_str().unwrap_or_default().to_string();
            let made = Made { team: server.clone(), id, app: link.to_string(), web: v["web"].as_str().map(str::to_string), app_shown: false };
            app.clipboard_set_text(made.shown());
            app.ui.teams.members.made = Some(made);
            app.toast(tr("Invitation link copied: send it to the people you invite"));
        } else {
            // The form changed while it was made: the link isn't what the form says now.
            app.toast(tr("The invitation was made with the settings from before your change: it is under Open invitations"));
        }
        app.run_background(ctx, INVITES, json!({"team": server}), Box::new(|_, ctx, _| ctx.request_repaint()));
    });
    app.run_background(ctx, INVITE, params, done);
}

/// The link made last: to read, copy again, or copy in the app's form instead.
fn made_row(app: &mut FigApp, ui: &mut Ui, t: &Tokens, m: &Made) {
    let mut copy = None;
    ui.horizontal(|ui| {
        let w = (ui.available_width() - 170.0).max(160.0);
        link_field(ui, t, Id::unique("team_invite_link"), m.shown(), w, tr("Invitation link"));
        copied_mark(ui, t);
        if widgets::button(ui, tr("Copy again"), false, true).clicked() {
            copy = Some(m.app_shown);
        }
    });
    if m.web.is_some() {
        let other = if m.app_shown { tr("Copy browser link instead") } else { tr("Copy app link instead") };
        if small_link(ui, t, other).on_hover_text(tr("The app's link opens in FigCraft on a computer; the browser's works anywhere")).clicked() {
            copy = Some(!m.app_shown);
        }
    }
    if let Some(app_shown) = copy {
        let m = Made { app_shown, ..m.clone() };
        app.clipboard_set_text(m.shown());
        app.ui.teams.members.made = Some(m);
        app.toast(tr("Invitation link copied"));
    }
}

/// An open invitation: whom it is for and its role, how often it was used and until when; Revoke.
fn invite_row(app: &mut FigApp, ui: &mut Ui, t: &Tokens, team: &JoinedTeam, i: &InviteInfo, rule: bool) {
    let (title, detail) = invite_lines(i);
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), INVITE_ROW_H), Sense::hover());
    a11y::label(&resp, &format!("{title}, {detail}"));
    let rtl = widgets::rtl(ui);
    let at = |x: f32| widgets::flip_x(rtl, r, x);
    let align = widgets::start_align(rtl);
    let cy = r.center().y;
    let p = ui.painter();
    p.circle_filled(pos2(at(r.min.x + 18.0), cy), 16.0, t.field);
    icons::paint(p, Rect::from_center_size(pos2(at(r.min.x + 18.0), cy), vec2(14.0, 14.0)), Icon::Link, t.icon_secondary);
    let button = widgets::flip_rect(rtl, r, Rect::from_min_max(pos2(r.max.x - 120.0, cy - FIELD_H / 2.0), pos2(r.max.x - 4.0, cy + FIELD_H / 2.0)));
    let room = (r.width() - TEXT_X - 132.0).max(40.0);
    p.text(pos2(at(r.min.x + TEXT_X), cy - 8.0), align, widgets::elide_font(ui, &title, room, regular(12.0)), regular(12.0), t.text);
    p.text(pos2(at(r.min.x + TEXT_X), cy + 9.0), align, widgets::elide_font(ui, &detail, room, regular(11.0)), regular(11.0), t.text_secondary);
    let layout = if rtl { Layout::left_to_right(Align::Center) } else { Layout::right_to_left(Align::Center) };
    let mut child = ui.new_child(UiBuilder::new().max_rect(button).layout(layout).id_salt(("team_invite_revoke", &i.id)));
    let busy = app.session.waiting_for("team.revokeInvite");
    if widgets::button(&mut child, tr("Revoke"), false, !busy).on_hover_text(trf("Revoke {name}", &[("name", &title)])).clicked() {
        let id = i.id.clone();
        let done: crate::Done = Box::new(move |app, ctx, _| {
            // The link shown above was this invitation's: it no longer works.
            if app.ui.teams.members.made.as_ref().is_some_and(|m| m.id == id) {
                app.ui.teams.members.made = None;
            }
            app.toast(tr("Invitation revoked: nobody joins with it any more"));
            ctx.request_repaint();
        });
        app.run_background(ui.ctx(), "team.revokeInvite", json!({"team": team.server, "id": i.id}), done);
    }
    if rule {
        ui.painter().line_segment([pos2(at(r.min.x + TEXT_X), r.max.y), pos2(at(r.max.x), r.max.y)], Stroke::new(1.0, t.border));
    }
}

/// An invitation's two lines: whom it is for (its label, a device's owner, or how many may join)
/// and its role; how often it was used and until when.
fn invite_lines(i: &InviteInfo) -> (String, String) {
    let role = role_label(MemberRole::of(i.access, i.admin));
    let who = match i.max_uses {
        1 => tr("One person").to_string(),
        0 => tr("Anyone with the link").to_string(),
        n => trf("Up to {count} people", &[("count", &n)]),
    };
    let used = match i.max_uses {
        0 => trn("{n} people joined", usize::try_from(i.uses).unwrap_or(usize::MAX), &[]),
        max => trf("{uses} of {max} used", &[("uses", &i.uses), ("max", &max)]),
    };
    let ends = i.expires.map_or_else(|| tr("until revoked").to_string(), |at| trf("expires {date}", &[("date", &short_date(at))]));
    match i.label.strip_prefix(DEVICE_LABEL) {
        Some(name) => (trf("Another device for {name}", &[("name", &name)]), format!("{used} · {ends}")),
        None if i.label.is_empty() => (format!("{role} · {who}"), format!("{used} · {ends}")),
        None => (i.label.clone(), format!("{role} · {who} · {used} · {ends}")),
    }
}

// ---- people -----------------------------------------------------------------------------------

/// What a member's row asked for.
enum Choice {
    Role(MemberRole),
    Remove,
    Device,
    Rename,
}

/// Everyone in the team: a search when there are many, then a row each.
fn people(app: &mut FigApp, ui: &mut Ui, t: &Tokens, team: &JoinedTeam, list: &[MemberInfo]) {
    let list = ordered(list, &team.member);
    let searching = list.len() > SEARCH_FROM;
    ui.horizontal(|ui| {
        ui.label(RichText::new(tr("People")).font(semibold(14.0)).color(t.text));
        if searching {
            let layout = if widgets::rtl(ui) { Layout::left_to_right(Align::Center) } else { Layout::right_to_left(Align::Center) };
            ui.with_layout(layout, |ui| {
                let q = &mut app.ui.teams.members.query;
                let resp = widgets::text_input(ui, Id::unique("team_member_search"), q, 200.0, tr("Search people"));
                a11y::text(&resp, tr("Search people"), q);
            });
        }
    });
    hairline(ui, t);
    let query = if searching { app.ui.teams.members.query.trim().to_lowercase() } else { String::new() };
    let shown: Vec<&MemberInfo> = list.iter().filter(|m| query.is_empty() || m.name.to_lowercase().contains(&query)).collect();
    if shown.is_empty() {
        ui.add_space(8.0);
        widgets::label(ui, &trf("Nobody here goes by “{query}”.", &[("query", &app.ui.teams.members.query.trim())]), t.text_secondary);
        return;
    }
    let admins = list.iter().filter(|m| m.admin).count();
    let last = shown.len().saturating_sub(1);
    for (n, m) in shown.into_iter().enumerate() {
        member_row(app, ui, t, team, m, admins, n < last);
    }
}

/// A member: avatar, name, online or since when, and the role (a dropdown for admins); the "…"
/// menu for your own row (and, for admins, everyone's).
fn member_row(app: &mut FigApp, ui: &mut Ui, t: &Tokens, team: &JoinedTeam, m: &MemberInfo, admins: usize, rule: bool) {
    let me = m.id == team.member;
    let role = MemberRole::of(m.access, m.admin);
    let name = if me { trf("{name} (you)", &[("name", &m.name)]) } else { m.name.clone() };
    let status = if m.online { tr("Online now").to_string() } else { trf("Joined {date}", &[("date", &date(m.joined))]) };
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::hover());
    a11y::label(&resp, &format!("{name}, {}, {status}", role_label(role)));
    let rtl = widgets::rtl(ui);
    let at = |x: f32| widgets::flip_x(rtl, r, x);
    let align = widgets::start_align(rtl);
    let cy = r.center().y;
    crate::live::avatar(ui.painter(), pos2(at(r.min.x + 18.0), cy), 16.0, &m.name, crate::canvas::comments::author_color(&m.name));
    let more = widgets::flip_rect(rtl, r, Rect::from_center_size(pos2(r.max.x - MORE / 2.0 - 2.0, cy), vec2(MORE, MORE)));
    let role_rect = widgets::flip_rect(rtl, r, Rect::from_min_size(pos2(r.max.x - MORE - 10.0 - ROLE_W, cy - FIELD_H / 2.0), vec2(ROLE_W, FIELD_H)));
    let room = (r.width() - TEXT_X - ROLE_W - MORE - 28.0).max(40.0);
    let p = ui.painter();
    p.text(pos2(at(r.min.x + TEXT_X), cy - 8.0), align, widgets::elide_font(ui, &name, room, semibold(12.5)), semibold(12.5), t.text);
    let mut x = r.min.x + TEXT_X;
    if m.online {
        // Green, and said in words beside it.
        p.circle_filled(pos2(at(x + 3.5), cy + 9.0), 3.5, t.accent_text);
        x += 12.0;
    }
    p.text(pos2(at(x), cy + 9.0), align, widgets::elide_font(ui, &status, room, regular(11.0)), regular(11.0), t.text_secondary);
    let mut choice = None;
    if team.admin {
        let last = m.admin && admins <= 1;
        let mut child = ui.new_child(UiBuilder::new().max_rect(role_rect).id_salt(("team_member_role", &m.id)));
        if last {
            locked_role(&mut child, t, role_rect, role_label(role));
        } else {
            let resp = widgets::dropdown(&mut child, role_label(role), ROLE_W, None);
            a11y::describe(&resp, &trf("Role of {name}", &[("name", &m.name)]));
            crate::right::menu_popup(&resp).width(ROLE_W + 40.0).show(|ui| {
                for r in MemberRole::ALL {
                    if crate::right::menu_check(ui, role == r, role_label(r), "") {
                        choice = Some(Choice::Role(r));
                        ui.close();
                    }
                }
                if !me {
                    widgets::separator(ui);
                    if crate::right::menu_item_danger(ui, tr("Remove from team…")) {
                        choice = Some(Choice::Remove);
                        ui.close();
                    }
                }
            });
        }
    } else {
        let end = if rtl { role_rect.min.x + 4.0 } else { role_rect.max.x - 4.0 };
        let end_align = if rtl { Align2::LEFT_CENTER } else { Align2::RIGHT_CENTER };
        ui.painter().text(pos2(end, cy), end_align, role_label(role), regular(11.5), t.text_secondary);
    }
    if me || team.admin {
        let label = trf("More for {name}", &[("name", &m.name)]);
        let mresp = ui.interact(more, Id::unique(("team_member_more", &team.server, &m.id)), Sense::click()).on_hover_text(&label);
        a11y::menu_button(&mresp, &label, a11y::menu_open(&mresp));
        if mresp.hovered() {
            ui.painter().rect_filled(more, CornerRadius::same(5), t.pressed);
        }
        focus_ring(ui, t, more, &mresp, 5);
        icons::paint(ui.painter(), widgets::icon_glyph_rect(more), Icon::Dots, if mresp.hovered() { t.icon } else { t.icon_secondary });
        crate::right::menu_popup(&mresp).width(220.0).show(|ui| {
            // Your own devices only: a link for someone else signs whoever opens it in as them.
            if me && crate::right::menu_item(ui, tr("Use on another device…"), "") {
                choice = Some(Choice::Device);
                ui.close();
            }
            if crate::right::menu_item(ui, tr("Rename…"), "") {
                choice = Some(Choice::Rename);
                ui.close();
            }
        });
    }
    if rule {
        ui.painter().line_segment([pos2(at(r.min.x + TEXT_X), r.max.y), pos2(at(r.max.x), r.max.y)], Stroke::new(1.0, t.border));
    }
    let s = &mut app.ui.teams.members;
    match choice {
        Some(Choice::Role(r)) if r == role => {}
        // Lowering your own role: you couldn't take it back.
        Some(Choice::Role(r)) if me && r < role => {
            s.own_role = Some(OwnRole { team: team.server.clone(), team_name: team.team.clone(), id: m.id.clone(), role: r });
        }
        Some(Choice::Role(r)) => set_role(app, ui.ctx(), &team.server, &m.id, (!me).then_some(m.name.as_str()), r),
        Some(Choice::Remove) => s.remove = Some((team.server.clone(), m.id.clone(), m.name.clone())),
        Some(Choice::Rename) => {
            s.rename = Some((team.server.clone(), m.id.clone(), m.name.clone()));
            s.focus_rename = true;
        }
        Some(Choice::Device) => link_device(app, ui.ctx(), &team.server),
        None => {}
    }
}

/// The last admin's role: shown, locked, and why on hover.
fn locked_role(ui: &mut Ui, t: &Tokens, rect: Rect, label: &str) {
    let resp = ui.interact(rect, ui.scope_id().with("locked"), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(5), t.field);
    ui.painter().text(pos2(rect.min.x + 8.0, rect.center().y), Align2::LEFT_CENTER, label, regular(11.0), t.text_secondary);
    icons::paint(ui.painter(), Rect::from_center_size(pos2(rect.max.x - 12.0, rect.center().y), vec2(12.0, 12.0)), Icon::Lock, t.icon_secondary);
    let why = tr("The team needs at least one admin");
    a11y::combo(&resp, "", label, false);
    a11y::disabled(&resp);
    a11y::describe(&resp, why);
    resp.on_hover_text(why);
}

/// Give member `id` of the team on `server` `role` (`name`: whose row; `None`: yours).
fn set_role(app: &mut FigApp, ctx: &egui::Context, server: &str, id: &str, name: Option<&str>, role: MemberRole) {
    let said = match name {
        None => trf("Your role is {role} now", &[("role", &role_label(role))]),
        Some(n) => match role {
            MemberRole::Admin => trf("{name} is an admin now", &[("name", &n)]),
            MemberRole::Edit => trf("{name} can edit now", &[("name", &n)]),
            MemberRole::Comment => trf("{name} can comment now", &[("name", &n)]),
            MemberRole::View => trf("{name} can view now", &[("name", &n)]),
        },
    };
    let done: crate::Done = Box::new(move |app, ctx, _| {
        app.toast(said);
        ctx.request_repaint();
    });
    app.run_background(ctx, SET_ROLE, json!({"team": server, "id": id, "role": role.id()}), done);
}

/// Ask for a link that signs another device in as you in the team on `server`, and show it in a
/// dialog.
fn link_device(app: &mut FigApp, ctx: &egui::Context, server: &str) {
    app.ui.last_error = None;
    app.ui.teams.members.device = Some(DeviceLink { team: server.to_string(), asked: true, made: None, error: None, copied: false });
    let params = json!({"team": server});
    let server = server.to_string();
    let done: crate::Done = Box::new(move |app, _, v| {
        let Some(d) = app.ui.teams.members.device.as_mut().filter(|d| same_server(&d.team, &server)) else { return };
        let Some(link) = v["link"].as_str().filter(|l| !l.is_empty()) else { return };
        let id = v["id"].as_str().unwrap_or_default().to_string();
        let made = Made { team: server.clone(), id, app: link.to_string(), web: v["web"].as_str().map(str::to_string), app_shown: false };
        (d.made, d.asked) = (Some((made, v["expires"].as_u64())), false);
    });
    app.run_background(ctx, LINK_DEVICE, params, done);
}

// ---- dialogs ----------------------------------------------------------------------------------

/// The device link, and the questions before lowering your own role, removing someone and leaving;
/// renaming a member.
pub(super) fn dialogs(app: &mut FigApp, ctx: &egui::Context) {
    device_dialog(app, ctx);
    own_role_dialog(app, ctx);
    remove_dialog(app, ctx);
    leave_dialog(app, ctx);
    rename_dialog(app, ctx);
}

fn device_dialog(app: &mut FigApp, ctx: &egui::Context) {
    let Some(mut d) = app.ui.teams.members.device.take() else { return };
    let t = Tokens::get(ctx);
    // Asked, and no link came: why stays in the dialog.
    if d.asked && !app.session.waiting_for(LINK_DEVICE) {
        d.asked = false;
        d.error = d.error.take().or_else(|| app.ui.last_error.clone()).or_else(|| Some(tr("The server didn't make a link.").to_string()));
    }
    let (mut open, mut done, mut copy) = (true, false, None);
    crate::dialogs::window(tr("Use on another device"), ctx).id(Id::unique("team_device_link")).open(&mut open).show(ctx, |ui| {
        ui.set_width(400.0);
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        ui.spacing_mut().item_spacing.y = 10.0;
        match (&d.made, &d.error) {
            (Some((made, expires)), _) => {
                // The server says until when (7 days unless asked otherwise).
                let by = expires.map_or_else(|| tr("within 7 days").to_string(), |at| trf("by {date}", &[("date", &short_date(at))]));
                let about = trf(
                    "Open this link on your other computer or in your browser {by}. It works once and signs that device in as you.",
                    &[("by", &by)],
                );
                widgets::label(ui, &about, t.text);
                link_field(ui, &t, Id::unique("team_device_link_field"), made.shown(), 400.0, tr("Device link"));
                ui.horizontal(|ui| {
                    if widgets::button(ui, tr("Copy link"), true, true).clicked() {
                        copy = Some(made.app_shown);
                    }
                    if d.copied {
                        copied_mark(ui, &t);
                    }
                });
                if made.web.is_some() {
                    let other = if made.app_shown { tr("Copy browser link instead") } else { tr("Copy app link instead") };
                    if small_link(ui, &t, other).clicked() {
                        copy = Some(!made.app_shown);
                    }
                }
                widgets::label(ui, tr("Keep it to yourself: whoever opens it first is signed in as you."), t.text_secondary);
            }
            (None, Some(why)) => widgets::label(ui, &trf("No link was made: {why}", &[("why", why)]), t.danger),
            (None, None) => widgets::label(ui, tr("Making the link…"), t.text_secondary),
        }
        done = widgets::button(ui, tr("Done"), d.made.is_none(), true).clicked();
    });
    if let (Some(app_shown), Some((made, _))) = (copy, d.made.as_mut()) {
        made.app_shown = app_shown;
        app.clipboard_set_text(made.shown());
        d.copied = true;
        app.toast(tr("Device link copied"));
    }
    if done || !open {
        app.cancel_background(LINK_DEVICE);
        // The link may have been used meanwhile: the page asks again.
        app.ui.teams.drawn = None;
    } else {
        app.ui.teams.members.device = Some(d);
    }
}

/// Ask a yes or no `question` (`then`: what it means, in the danger colour); true for `yes`.
/// `None` while it shows; `Some(false)` when closed without.
fn ask(ctx: &egui::Context, id: &str, title: &str, question: &str, then: &str, yes: &str) -> Option<bool> {
    let t = Tokens::get(ctx);
    let (mut open, mut go, mut cancel) = (true, false, false);
    crate::dialogs::window(title, ctx).id(Id::unique(id)).open(&mut open).show(ctx, |ui| {
        ui.set_width(380.0);
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        widgets::label(ui, question, t.text);
        widgets::label(ui, then, t.danger);
        ui.horizontal(|ui| {
            go = widgets::button(ui, yes, true, true).clicked();
            cancel = widgets::button(ui, tr("Cancel"), false, true).clicked();
        });
    });
    if go {
        Some(true)
    } else if cancel || !open {
        Some(false)
    } else {
        None
    }
}

fn own_role_dialog(app: &mut FigApp, ctx: &egui::Context) {
    let Some(r) = app.ui.teams.members.own_role.take() else { return };
    let question = trf("Change your role in {team} to {role}?", &[("team", &r.team_name), ("role", &role_label(r.role))]);
    match ask(
        ctx,
        "team_own_role",
        tr("Change your role"),
        &question,
        tr("You won't be able to change it back: only another admin can."),
        tr("Change my role"),
    ) {
        Some(true) => set_role(app, ctx, &r.team, &r.id, None, r.role),
        Some(false) => {}
        None => app.ui.teams.members.own_role = Some(r),
    }
}

fn remove_dialog(app: &mut FigApp, ctx: &egui::Context) {
    let Some((server, id, name)) = app.ui.teams.members.remove.take() else { return };
    let question = trf("Remove {name} from the team?", &[("name", &name)]);
    let then = tr(
        "Their key stops working on every device and their open files close (they keep their copies). They can only come back with a new invitation.",
    );
    match ask(ctx, "team_remove", tr("Remove from team"), &question, then, tr("Remove")) {
        Some(true) => {
            let said = trf("{name} was removed from the team", &[("name", &name)]);
            app.run_background(ctx, "team.removeMember", json!({"team": server, "id": id}), Box::new(move |app, _, _| app.toast(said)));
        }
        Some(false) => {}
        None => app.ui.teams.members.remove = Some((server, id, name)),
    }
}

fn leave_dialog(app: &mut FigApp, ctx: &egui::Context) {
    let Some((server, name)) = app.ui.teams.members.leave.take() else { return };
    let question = trf("Leave {team}?", &[("team", &name)]);
    let then = tr("Your key stops opening the team's files, and this computer forgets it. Joining again needs a new invitation.");
    match ask(ctx, "team_leave", tr("Leave team"), &question, then, tr("Leave")) {
        Some(true) => leave(app, ctx, &server, &name, false),
        Some(false) => {}
        None => app.ui.teams.members.leave = Some((server, name)),
    }
}

fn rename_dialog(app: &mut FigApp, ctx: &egui::Context) {
    let Some((server, id, mut name)) = app.ui.teams.members.rename.take() else { return };
    let t = Tokens::get(ctx);
    let focus = std::mem::take(&mut app.ui.teams.members.focus_rename);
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
        app.ui.teams.members.rename = Some((server, id, name));
    }
}
