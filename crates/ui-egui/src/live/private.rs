//! Private sessions in the window: choosing one in the Share popover, the invite to give the next
//! person, who waits to be let in (in the popover and in a banner on the canvas, so a closed popover
//! hides nobody), and, for whoever joins, the code to read to the host. Everything acts through
//! `collab.invite`, `collab.outside`, `collab.admit` and `collab.decline`.
//!
//! Invariant: Let in is never drawn without what it grants. Both places that answer someone draw
//! [`answer_buttons`], which puts the access label of their invite beside the decision.

use crate::controls::EditorUi as _;
use egui::{Rect, Ui};
use figcraft_engine::live::{Access, Knock, Outside, SessionId, Status};
use serde_json::json;

use super::{LiveUi, STOP, link_rows, people_count};
use crate::FigApp;
use crate::i18n::{tr, tr_noop, trf};
use crate::theme::{Tokens, regular, semibold};
use crate::widgets;

/// What a private session is, before it starts.
pub const NOTE: &str = tr_noop(
    "You invite people one by one and let each of them in. Everything goes straight between your computers, encrypted; nothing goes through a server.",
);

/// What an invite is.
const INVITE_NOTE: &str = tr_noop("For one person, once: it carries a secret, so send it to them alone. They need FigCraft 0.19.0 or later.");

/// What opening the session to other networks does.
const OUTSIDE_NOTE: &str = tr_noop(
    "Opens a port on your router while you share. People still need an invite, and you still let each of them in. Turning it off turns away whoever came that way and still waits. People you let in stay.",
);

/// What to do before letting someone in.
const CHECK_NOTE: &str = tr_noop("Anyone can type any name. Call them and compare the code first.");

/// The ways to share, to pick from: online (when a server is set), on the local network, privately.
pub fn mode_choice(ui: &mut Ui, live: &mut LiveUi, online: bool) {
    let mut labels = vec![tr("Local network"), tr("Private")];
    if online {
        labels.insert(0, tr("Online"));
    }
    let first = usize::from(online);
    let at = if live.private {
        first + 1
    } else if live.local {
        first
    } else {
        0
    };
    if let Some(i) = widgets::segmented_text(ui, &labels, at) {
        live.private = i == first + 1;
        live.local = i == first;
    }
}

/// Hosting a private session: who waits, the invite for the next person, who is here, and stop.
pub fn share_ui(app: &mut FigApp, ui: &mut Ui, t: &Tokens) {
    let Some(private) = app.session.live().private.clone() else { return };
    if !private.waiting.is_empty() {
        ui.caption(egui::RichText::new(tr("Waiting to be let in")).font(semibold(11.0)).color(t.text));
        widgets::label(ui, tr(CHECK_NOTE), t.text_secondary);
    }
    for k in &private.waiting {
        widgets::label(ui, &format!("{} · {}", k.name, k.address), t.text);
        widgets::label(ui, &code_text(k), t.text_secondary);
        ui.horizontal(|ui| answer_buttons(app, ui, t, k));
    }
    match private.invites.last() {
        Some(i) => {
            let what = trf("Invite link ({access})", &[("access", &access_label(i.access))]);
            link_rows(app, ui, &[(&what, &i.way.link, tr("Invite link copied"))]);
            if let Some(near) = &i.near {
                link_rows(app, ui, &[(tr("The same invite, for your own network"), &near.link, tr("Invite link copied"))]);
            }
            widgets::label(ui, tr(INVITE_NOTE), t.text_secondary);
        }
        None => widgets::label(ui, tr("The invite was used. Make one for the next person."), t.text_secondary),
    }
    ui.horizontal(|ui| {
        if widgets::button(ui, tr("Invite to edit"), private.invites.is_empty(), true).clicked() {
            app.run("collab.invite", json!({"access": "edit"}));
        }
        if widgets::button(ui, tr("Invite to comment"), false, true).clicked() {
            app.run("collab.invite", json!({"access": "comment"}));
        }
        if widgets::button(ui, tr("Invite to view"), false, true).clicked() {
            app.run("collab.invite", json!({"access": "view"}));
        }
    });
    outside_ui(app, ui, t, &private.outside);
    let names: Vec<String> = app.session.live().peers.values().map(|p| p.name.clone()).collect();
    if !names.is_empty() {
        let here = trf("Here: {names}", &[("names", &names.join(", "))]);
        ui.caption(egui::RichText::new(widgets::elide(ui, &here, ui.available_width())).font(regular(11.0)).color(t.text_secondary))
            .on_hover_text(here);
    }
    if widgets::button(ui, tr("Stop sharing"), false, true).on_hover_text(tr("Ends the session; everyone keeps their copy")).clicked() {
        app.run(STOP, json!({}));
    }
}

/// Letting people on other networks join, through the home router: off until the person hosting
/// turns it on, with what that does (a session on this computer only has no network to open).
fn outside_ui(app: &mut FigApp, ui: &mut Ui, t: &Tokens, outside: &Outside) {
    if !app.session.live().info.as_ref().is_some_and(|i| i.network) {
        return;
    }
    let on = matches!(outside, Outside::Asking | Outside::Open(_));
    if widgets::checkbox(ui, on, tr("Let people on other networks join")) {
        app.run("collab.outside", json!({"on": !on}));
    }
    let text = match outside {
        Outside::Off => tr(OUTSIDE_NOTE).to_string(),
        Outside::Asking => tr("Asking your router…").to_string(),
        Outside::Open(address) => trf("Open at {address}. Copy the invite link again: it names this address now.", &[("address", address)]),
        Outside::Failed(why) => trf("Your router didn't open it: {reason}", &[("reason", why)]),
        Outside::Kept(k) => trf(
            "Your router ({router}) kept port {port} open: {reason}. Remove the FigCraft entry for port {port} in its settings.",
            &[("router", &k.router), ("port", &k.port), ("reason", &k.why)],
        ),
    };
    widgets::label(ui, &text, t.text_secondary);
}

/// The popover's status line.
pub fn status_line(others: usize) -> String {
    trf("Private session · {people}", &[("people", &people_count(others))])
}

fn access_label(a: Access) -> &'static str {
    match a {
        Access::Edit => tr("Can edit"),
        Access::Comment => tr("Can comment"),
        Access::View => tr("Can view"),
    }
}

/// The code to compare with whoever waits as `k`.
fn code_text(k: &Knock) -> String {
    match &k.code {
        Some(code) if k.shows_code => trf("Their code must be {code}", &[("code", code)]),
        _ => tr("Their FigCraft is too old to show a code: make sure it is them another way.").to_string(),
    }
}

/// The decision on whoever waits as `k`, with what Let in grants them beside it: the access of
/// their invite, in the words the invite link shows. The popover and the canvas banner both draw
/// this, so the host reads the same label wherever they answer.
///
/// The buttons are named after the session and the request, not after where they sit: when the
/// person in front stops waiting between a press and its release, or the host switches to another
/// file with its own session (each numbers its requests from one), other buttons take their place,
/// and a click must not carry over to someone the host hasn't looked at.
fn answer_buttons(app: &mut FigApp, ui: &mut Ui, t: &Tokens, k: &Knock) {
    widgets::label(ui, access_label(k.access), t.text);
    let session = app.session.live().id;
    ui.push_id(("knock", session, k.id), |ui| {
        if widgets::button(ui, tr("Let in"), true, true).clicked() {
            app.run("collab.admit", json!({"request": k.id}));
        }
        if widgets::button(ui, tr("Turn away"), false, true).on_hover_text(tr("They are refused, and their invite stops working")).clicked() {
            app.run("collab.decline", json!({"request": k.id}));
        }
    });
}

/// Someone waits to be let into the private session of the file in front: a banner on the canvas
/// to answer them. Whether it showed.
pub fn knock_banner(app: &mut FigApp, ctx: &egui::Context, canvas: Rect) -> bool {
    let Some(k) = app.session.live().private.as_ref().and_then(|p| p.waiting.first()).cloned() else { return false };
    let t = Tokens::get(ctx);
    widgets::canvas_banner(ctx, egui::Id::unique("live_knock"), canvas, |ui| {
        ui.vertical(|ui| {
            ui.caption(egui::RichText::new(trf("{name} asks to join", &[("name", &k.name)])).font(semibold(11.0)).color(t.text));
            ui.caption(egui::RichText::new(code_text(&k)).font(regular(11.0)).color(t.text_secondary));
        });
        answer_buttons(app, ui, &t, &k);
    });
    true
}

/// While join `session` waits for its host: the code to read to them.
pub fn code_line(app: &FigApp, ui: &mut Ui, t: &Tokens, session: SessionId) {
    let live = app.session.live.get(session).filter(|l| l.status == Status::Connecting);
    if let Some(code) = live.and_then(|l| l.code.as_ref()) {
        widgets::label(ui, &trf("If the host has to let you in, read them this code: {code}", &[("code", code)]), t.text);
    }
}
