use super::layout::{Chrome, FULL, Place};
use super::player::player;
use super::{
    Align2, Color32, CornerRadius, Document, Easing, FigApp, HashSet, Icon, Id, NodeId, Pos2, PresentScale, Presenter, PrototypeSettings, Rect,
    Sense, Stroke, Tokens, Transition, Ui, icons, json, pos2, regular, tr, vec2, widgets,
};
use crate::controls::EditorUi as _;
use crate::{TitleBar, tabs};

/// What the player's top bar asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BarAction {
    Close,
    Restart,
    /// Present full-window (from the pane).
    Present,
    /// The full-window presenter's options menu (handled in the bar).
    Options,
    /// Turn responsive presentation on or off (saved in the file: `proto.settings`).
    Responsive(bool),
    /// Show or hide the comments on the presented frame.
    Comments,
    /// Show or hide the Inspect panel.
    Inspect,
    /// Hide UI: hide or show the bars (the Options menu, Cmd/Ctrl+\).
    HideUi,
    /// Move the preview pane into a window of its own, or back over the canvas; move the
    /// presentation in a tab into a window of its own.
    PopOut,
    /// Turn the pane's following on or off: the editor selects and shows each screen it reaches.
    Follow,
}

/// A presentation in an OS window of its own beside the editor (desktop): the full presenter,
/// following the edits to the file it plays. Closing the window ends it.
pub struct PresentWindow {
    pub pres: Presenter,
    /// The open file it plays (closing that file ends it).
    pub doc_uid: u64,
    /// Its comment mode's open thread and draft, apart from the editor's.
    pub comments: crate::comments::CommentUi,
    /// The toast it raised and until when it shows, in this window, which may cover the editor.
    pub toast: Option<(String, f64)>,
}

/// Where a full presenter plays, and what it may do there.
#[derive(Clone, Copy)]
struct Host {
    /// It plays the file in front, so it may change it (device, responsive) and show its comments.
    live: bool,
    /// The window only presents ([`crate::view_only`]).
    view_only: bool,
    /// In an OS window of its own ([`PresentWindow`]).
    window: bool,
    /// The presentation can move into a window of its own.
    pop: bool,
    /// The open file a window of its own plays: its device and responsive choices change that
    /// file, whichever one the editor shows.
    owner: Option<u64>,
}

/// What the full presenter's frame ended with.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ended {
    Close,
    PopOut,
}

pub struct PresentTab {
    pub id: u64,
    /// Empty while the tab is on screen: then the player is in `app.ui.present`.
    pub pres: Option<Presenter>,
    pub doc_uid: u64,
    pub path: Option<String>,
    pub page: NodeId,
    pub file: String,
    pub page_name: String,
}

/// The full-window presenter (while `app.ui.present` is set). Escape or Close ends it, unless the
/// window only presents ([`crate::view_only`]).
pub fn show(app: &mut FigApp, ui: &mut Ui) {
    let now = ui.ctx().input(|i| i.time);
    let view_only = app.ui.view_only.is_some();
    let Some(mut pres) = app.ui.present.take() else { return };
    // A tab can play a file that is closed or not in front. Then it must not read or change
    // the file in front.
    let live = crate::tabs::present_owner_active(app);
    if live && let Ok(ds) = app.session.ds() {
        pres.sync(&ds.doc, now);
    }
    // Only a presentation of an open file can move into a window of its own, which follows it.
    let tab_file = app.ui.present_active.and_then(|id| app.ui.presents.iter().find(|t| t.id == id)).map(|t| t.doc_uid);
    let file_open = tab_file.map_or(app.session.ds().is_ok(), |uid| app.session.docs.iter().any(|d| d.uid == uid));
    let pop = !view_only && file_open && pops_out(ui.ctx());
    let ended = full(app, ui, &mut pres, Host { live, view_only, window: false, pop, owner: None });
    app.ui.present = Some(pres);
    if view_only {
        return;
    }
    match ended {
        Some(Ended::Close) => match app.ui.present_active {
            Some(id) => {
                crate::tabs::close_present(app, id);
            }
            None => app.ui.present = None,
        },
        // The presentation goes on in a window of its own, and its tab closes back to the editor.
        Some(Ended::PopOut) => {
            let closed = match app.ui.present_active {
                Some(id) => crate::tabs::close_present(app, id),
                None => app.ui.present.take(),
            };
            if let (Some(pres), Some(doc_uid)) = (closed, tab_file.or_else(|| app.session.ds().ok().map(|d| d.uid))) {
                app.ui.present_window = Some(PresentWindow { pres, doc_uid, comments: Default::default(), toast: None });
            }
        }
        None => {}
    }
}

/// Presents from `start` in a window of its own beside the editor (`proto.present {window: true}`).
/// A presentation already in one starts again there, from `start`, with the file in front.
pub fn open_window(app: &mut FigApp, start: NodeId) {
    let Ok(ds) = app.session.ds() else { return };
    let mut pres = Presenter::new(start);
    pres.view = app.ui.present_view;
    app.ui.present_window = Some(PresentWindow { pres, doc_uid: ds.uid, comments: Default::default(), toast: None });
}

/// The presentation's own OS window.
fn present_viewport() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("present_window")
}

/// Show the presentation in a window of its own while `app.ui.present_window` is set (call once per
/// frame, whatever the main window shows). It follows the edits to its file, as a presentation tab
/// does, and plays on while the editor is used; closing the window, Close, Escape or Cmd/Ctrl+W
/// end it, and so does closing its file. Where the app can't open another window (the browser) it
/// moves into a presentation tab instead, and says so.
pub fn show_window(app: &mut FigApp, ctx: &egui::Context) {
    // A window that only presents has no editor to present beside ([`crate::view_only`]).
    if app.ui.view_only.is_some() {
        app.ui.present_window = None;
        return;
    }
    let Some(mut w) = app.ui.present_window.take() else { return };
    let Some((doc, page)) = app.session.docs.iter().find(|d| d.uid == w.doc_uid).map(|d| (d.doc.clone(), d.page)) else { return };
    let live = app.session.ds().is_ok_and(|ds| ds.uid == w.doc_uid);
    if !pops_out(ctx) {
        // The tab plays the file in front: only this one's, then, and on from where it got to.
        if live {
            crate::tabs::open_present(app, w.pres.current);
            if app.ui.present.is_some() {
                app.ui.present = Some(w.pres);
            }
            app.toast(tr("The prototype is presented in a tab: this app can't open another window here"));
        } else {
            app.toast(tr("The presentation ended: this app can't open another window here"));
        }
        return;
    }
    let now = ctx.input(|i| i.time);
    w.pres.sync(&doc, now);
    let page_name = doc.page_of(w.pres.current).and_then(|p| doc.node(p)).or_else(|| doc.node(page)).map(|n| n.name.clone()).unwrap_or_default();
    let title = if page_name.is_empty() { doc.name.clone() } else { format!("{} - {}", doc.name, page_name) };
    let builder = egui::ViewportBuilder::default().with_title(title).with_inner_size(vec2(1024.0, 768.0)).with_min_inner_size(vec2(360.0, 360.0));
    // The title bar the app's other windows have ([`crate::windows`]): without the system's, the
    // presenter's bar moves the window and its edges resize it.
    let own_bar = app.ui.title_bar != crate::TitleBar::Native;
    let builder = match app.ui.title_bar {
        crate::TitleBar::Custom => builder.with_decorations(false),
        crate::TitleBar::Inset => builder.with_fullsize_content_view(true).with_titlebar_shown(false).with_title_shown(false),
        crate::TitleBar::Native => builder,
    };
    let mut ended = None;
    ctx.show_viewport_immediate(present_viewport(), builder, |ui, _| {
        // The window's Escape, which the runtime keeps from egui, ends the presentation as it
        // does in a tab.
        crate::framework::return_window_escape(ui.ctx());
        if own_bar {
            crate::tabs::resize_edges(ui.ctx());
            if !w.pres.view.hide_ui {
                drag_by_bar(ui, FULL.bar_h);
            }
        }
        // Its comment mode keeps its own thread and draft, so the editor's stay as they are.
        std::mem::swap(&mut app.ui.comments, &mut w.comments);
        // What it says (a refused device change, a copied link) shows here, not in the editor's
        // window it may cover; the notifications keep it as they keep every toast.
        let editor_toast = app.ui.toast.take();
        ended = full(app, ui, &mut w.pres, Host { live, view_only: false, window: true, pop: false, owner: Some(w.doc_uid) });
        if let Some((msg, _)) = std::mem::replace(&mut app.ui.toast, editor_toast) {
            w.toast = Some((msg, now + crate::clock::TOAST_SECS));
        }
        std::mem::swap(&mut app.ui.comments, &mut w.comments);
        w.toast = w.toast.take().filter(|(_, until)| *until > now);
        if let Some((msg, _)) = &w.toast {
            FigApp::draw_toast(ui.ctx(), msg.clone());
        }
        if ui.input(|i| i.viewport().close_requested()) {
            ended = Some(Ended::Close);
        }
    });
    if let Some((_, until)) = &w.toast {
        crate::clock::repaint_in(ctx, until - now);
    }
    if ended != Some(Ended::Close) {
        app.ui.present_window = Some(w);
    }
}

/// Run `f` on the presenter's file: a window's own file (`owner`) comes forward for it only, and
/// the editor keeps the one it shows. None when that file can't come forward.
fn with_owner<R>(app: &mut FigApp, owner: Option<u64>, f: impl FnOnce(&mut FigApp) -> R) -> Option<R> {
    let Some(uid) = owner else { return Some(f(app)) };
    let forward = app.session.bring_forward(&json!(uid)).ok()?;
    let r = f(app);
    app.session.put_back(forward);
    Some(r)
}

/// A window without the system's title bar moves by the free space of the presenter's top bar
/// (`bar_h` high; its buttons, drawn later, keep their clicks), and a double click maximizes it.
fn drag_by_bar(ui: &mut Ui, bar_h: f32) {
    if crate::tabs::full_screen(ui.ctx()) {
        return;
    }
    let r = ui.max_rect();
    let bar = Rect::from_min_size(r.min, vec2(r.width(), bar_h));
    let drag = ui.interact(bar, ui.scope_id().with("present_window_drag"), Sense::click_and_drag());
    if drag.drag_started() {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
    }
    if drag.double_clicked() {
        let max = ui.input(|i| i.viewport().maximized.unwrap_or(false));
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Maximized(!max));
    }
}

/// One frame of the full presenter `pres` in `ui`: in a presentation tab, a window that only
/// presents, or a window of its own ([`Host`]). What it ended with is for the caller to do.
fn full(app: &mut FigApp, ui: &mut Ui, pres: &mut Presenter, host: Host) -> Option<Ended> {
    let ctx = ui.ctx().clone();
    let now = ctx.input(|i| i.time);
    let Host { live, view_only, window, pop, owner } = host;
    // Escape with a menu open (Options, the flows, the devices) closes the menu, not the
    // presentation.
    let menu_open = egui::Popup::is_any_open(&ctx);
    poll_pads(app, pres, &ctx);
    let mut action = None;
    // Typing a reply to a comment keeps the keys from the prototype, and so does the link notice
    // while it shows; Shift+C shows the comments.
    let typing = super::player::typing_elsewhere(&ctx) || pres.link_notice.is_some();
    if !typing && ctx.input_mut(|i| i.consume_key(egui::Modifiers::SHIFT, egui::Key::C)) {
        action = Some(BarAction::Comments);
    }
    // Cmd/Ctrl+W closes the tab in front, a presentation tab as well as a file tab; read before
    // anything draws, and left to a comment being typed.
    let close_key = !typing && ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::W));
    // Cmd/Ctrl+\ hides and shows the bars, as it hides and shows the editor's UI.
    if !typing && ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Backslash)) {
        action = Some(BarAction::HideUi);
    }
    // Cmd/Ctrl+L copies a link to the prototype from the frame on screen.
    if !typing && ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::L)) {
        app.clipboard_set_text(&figcraft_engine::cmd::proto::present_link(pres.current));
        app.toast(tr("Link copied"));
    }
    // The comment mode shows the comments sidebar: the threads on the flow's screens. Picking one
    // on another screen goes there first. The prototype keeps out of its room. A tab lists the
    // comments of the file in front; a window those of its own file.
    let commenting = live || owner.is_some();
    let total = ctx.content_rect().width();
    let sides = side_layout(total, commenting && pres.view.comments, pres.view.inspect);
    // Too narrow for both: Inspect gives way to the comments.
    if pres.view.inspect && sides.inspect == 0.0 {
        pres.view.inspect = false;
    }
    let mut picked = None;
    if !sides.overlay {
        if sides.comments > 0.0 {
            picked = side_panel(ui, "present_comments", sides.comments, None, |ui| comments_side(app, ui, pres, owner));
        }
        if sides.inspect > 0.0 {
            side_panel(ui, "present_inspect", sides.inspect, None, |ui| inspect_panel(app, ui, pres));
        }
    }
    let float_w = if sides.overlay { sides.comments.max(sides.inspect) } else { 0.0 };
    let chrome = Chrome { keys: !typing, view_only, pop: pop.then_some(false), covered_right: float_w, ..FULL };
    // The player's room, beside the side panels: comment popovers stay inside it.
    let mut area = ctx.content_rect();
    egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| {
        area = ui.max_rect();
        action = player(pres, ui, area, now, chrome).or(action);
    });
    // A small window: the panel floats at the right under the full-width bar, the prototype fitted
    // beside it.
    if sides.overlay {
        let top = if pres.view.hide_ui { 0.0 } else { chrome.bar_h };
        let rect = Rect::from_min_max(pos2(area.max.x - float_w, area.min.y + top), area.max);
        if sides.comments > 0.0 {
            picked = side_panel(ui, "present_comments", float_w, Some(rect), |ui| comments_side(app, ui, pres, owner));
        } else {
            side_panel(ui, "present_inspect", float_w, Some(rect), |ui| inspect_panel(app, ui, pres));
        }
    }
    let moved = picked.is_some_and(|p| show_picked(app, pres, p, now));
    let picked_device = if pres.view.hide_ui { None } else { navigation_bar(pres, &ctx, now, !view_only) };
    // Keys the prototype left alone: C shows the comments, F fills the screen.
    if !typing {
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::C)) {
            action = Some(BarAction::Comments);
        }
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::F)) {
            let full = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!full));
        }
    }
    // A window that only presents changes nothing in the file: no comments, no responsive choice.
    if view_only && matches!(action, Some(BarAction::Comments | BarAction::Responsive(_))) {
        action = None;
    }
    match action {
        Some(BarAction::Comments) => pres.view.comments = !pres.view.comments,
        Some(BarAction::Inspect) => {
            pres.view.inspect = !pres.view.inspect;
            // Where the window holds only one panel, Inspect takes the comments' place.
            if pres.view.inspect && side_layout(total, true, true).inspect == 0.0 {
                pres.view.comments = false;
            }
        }
        Some(BarAction::HideUi) => {
            pres.view.hide_ui = !pres.view.hide_ui;
            // As the reference tool does, say how the bars come back.
            if pres.view.hide_ui {
                let shortcut = crate::toolbar::pretty_shortcut("Cmd+\\");
                app.toast(crate::i18n::trf("The bars are hidden. {shortcut} shows them again", &[("shortcut", &shortcut)]));
            }
        }
        _ => {}
    }
    // Escape with no draft or thread open turns the comment mode off and keeps the presentation.
    let cu = &app.ui.comments;
    if commenting
        && pres.view.comments
        && pres.link_notice.is_none()
        && cu.open.is_none()
        && cu.draft.is_none()
        && !cu.mention.active()
        && !menu_open
        && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
    {
        pres.view.comments = false;
    }
    if commenting
        && pres.view.comments
        && let Some((frame, place, clip)) = pres.shown
    {
        if !moved {
            with_owner(app, owner, |app| crate::comments::presenter(app, &ctx, frame, place, clip, area));
        }
    } else if app.ui.comments.open.is_some() || app.ui.comments.draft.is_some() {
        app.ui.comments.close();
    }
    finish(app, &ctx, pres);
    link_notice(app, pres, &ctx, Id::unique("present_link_notice").with(window));
    app.ui.present_view = pres.view;
    // A tab changes the file only while it plays the one in front; a window always changes its own.
    if live || owner.is_some() {
        if let Some(BarAction::Responsive(on)) = action {
            settings_for(app, owner, pres, json!({"responsive": on}));
        }
        if let Some(device) = picked_device {
            choose_device_in(app, owner, pres, &device);
        }
    }
    if action == Some(BarAction::PopOut) {
        return Some(Ended::PopOut);
    }
    let close = action == Some(BarAction::Close) || close_key || (!menu_open && ctx.input(|i| i.key_pressed(egui::Key::Escape)));
    close.then_some(Ended::Close)
}

/// Device choices in the presenter use the screen's real dimensions and reflow a copy of the
/// design through constraints and auto layout. "No device" returns to the original frame size.
#[cfg(test)]
pub(super) fn choose_device(app: &mut FigApp, p: &mut Presenter, device: &str) {
    choose_device_in(app, None, p, device);
}

/// [`choose_device`] for the presentation of open file `owner` (a window of its own), else of the
/// file in front.
fn choose_device_in(app: &mut FigApp, owner: Option<u64>, p: &mut Presenter, device: &str) {
    let responsive = device != "None";
    if settings_for(app, owner, p, json!({"device": device, "responsive": responsive})) {
        p.reset_for_device();
    }
}

/// Runs `proto.settings` with `params` for presentation `p`: on the file in front, or (`owner`) on
/// open file `owner` and the page `p` plays, without the editor's tab or page changing on screen.
/// Whether it was saved; a refusal shows as a toast.
fn settings_for(app: &mut FigApp, owner: Option<u64>, p: &Presenter, mut params: serde_json::Value) -> bool {
    // Tabs and windows both edit the page that owns the flow, independently of the editor.
    let Some(page) = p.settings_page else { return false };
    params["page"] = json!(page);
    let Some(uid) = owner else { return app.run("proto.settings", params).is_some() };
    let Ok(forward) = app.session.bring_forward(&json!(uid)) else { return false };
    let result = app.session.execute("proto.settings", &params);
    app.session.put_back(forward);
    match result {
        Ok(_) => true,
        Err(e) => {
            app.toast_engine(&e);
            false
        }
    }
}

/// Controls that stay in reach while viewing a prototype, including screen stepping, device (with
/// `devices`: the file may change) and scale. The selected device is returned to the caller so it
/// can go through the normal document command (and undo/save) rather than changing only the
/// player's copy.
fn navigation_bar(p: &mut Presenter, ctx: &egui::Context, now: f64, devices: bool) -> Option<String> {
    let t = Tokens::get(ctx);
    let doc = p.doc.as_ref()?;
    let frames = doc.top_frames(doc.page_of(p.current).unwrap_or(p.current));
    let index = frames.iter().position(|id| *id == p.current);
    let settings = p.settings(doc);
    let mut navigate = None;
    let mut device_choice = None;
    egui::Area::new(Id::unique("present_navigation")).anchor(Align2::CENTER_BOTTOM, vec2(0.0, -18.0)).order(egui::Order::Foreground).show(
        ctx,
        |ui| {
            egui::Frame::NONE
                .fill(t.panel)
                .stroke(Stroke::new(1.0, t.border))
                .corner_radius(CornerRadius::same(9))
                .inner_margin(egui::Margin::symmetric(8, 5))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let prev = index.and_then(|i| i.checked_sub(1)).and_then(|i| frames.get(i)).copied();
                        let next = index.and_then(|i| frames.get(i + 1)).copied();
                        let previous = ui
                            .add_enabled(prev.is_some(), crate::controls::Action::new("").min_size(vec2(26.0, 24.0)))
                            .on_hover_text(tr("Previous frame"));
                        icons::paint(
                            ui.painter(),
                            Rect::from_center_size(previous.rect.center(), vec2(21.0, 21.0)),
                            Icon::ChevronLeft,
                            if prev.is_some() { t.icon } else { t.icon_secondary },
                        );
                        if previous.clicked() {
                            navigate = prev;
                        }
                        ui.caption(egui::RichText::new(format!("{} / {}", index.map_or(0, |i| i + 1), frames.len())).color(t.text));
                        let following = ui
                            .add_enabled(next.is_some(), crate::controls::Action::new("").min_size(vec2(26.0, 24.0)))
                            .on_hover_text(tr("Next frame"));
                        icons::paint(
                            ui.painter(),
                            Rect::from_center_size(following.rect.center(), vec2(21.0, 21.0)),
                            Icon::ChevronRight,
                            if next.is_some() { t.icon } else { t.icon_secondary },
                        );
                        if following.clicked() {
                            navigate = next;
                        }
                        ui.rule();
                        if devices {
                            device_choice = device_menu(ui, &settings, t.icon_secondary);
                        }
                        let scale_menu = ui.menu_button(format!("{}    ", tr(p.view.scale.label(settings.device().is_some()))), |ui| {
                            navigation_menu(ui, |ui| {
                                for scale in PresentScale::options(settings.device().is_some()) {
                                    if ui.selectable_label(p.view.scale == *scale, tr(scale.label(settings.device().is_some()))).clicked() {
                                        p.set_scale(*scale);
                                        ui.close();
                                    }
                                }
                            });
                        });
                        paint_menu_chevron(ui.painter(), scale_menu.response.rect, t.icon_secondary);
                    });
                });
        },
    );
    if let Some(id) = navigate {
        p.go(id, Transition::Instant, 0.0, Easing::Linear, now, true, false);
    }
    device_choice
}

/// The device menu of the navigation bar: the device picked, if one was.
fn device_menu(ui: &mut Ui, settings: &PrototypeSettings, chevron: Color32) -> Option<String> {
    let mut choice = None;
    let model = if settings.device.is_empty() || settings.device == "None" { tr("No device") } else { &settings.device };
    let menu = ui.menu_button(format!("{model}    "), |ui| {
        navigation_menu(ui, |ui| {
            egui::ScrollArea::vertical().max_height(410.0).show(ui, |ui| {
                if ui.selectable_label(settings.device.is_empty() || settings.device == "None", tr("No device")).clicked() {
                    choice = Some("None".to_owned());
                    ui.close();
                }
                ui.rule();
                for device in PrototypeSettings::DEVICES {
                    let label = format!("{}  {}×{}", device.name, device.width as u32, device.height as u32);
                    if ui.selectable_label(settings.device == device.name, label).clicked() {
                        choice = Some(device.name.to_owned());
                        ui.close();
                    }
                }
                ui.rule();
                if ui.selectable_label(settings.device == PrototypeSettings::CUSTOM_DEVICE, tr("Custom size")).clicked() {
                    choice = Some(PrototypeSettings::CUSTOM_DEVICE.to_owned());
                    ui.close();
                }
            });
        });
    });
    paint_menu_chevron(ui.painter(), menu.response.rect, chevron);
    choice
}

pub(super) fn paint_menu_chevron(painter: &egui::Painter, button: Rect, color: Color32) {
    let icon = Rect::from_center_size(pos2(button.right() - 11.0, button.center().y), vec2(17.0, 17.0));
    icons::paint(painter, icon, Icon::Chevron, color);
}

fn navigation_menu(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    // The immediate viewport handles clicks on these rows in the presentation window itself.
    ui.set_min_width(212.0);
    add(ui);
}

/// How often the player polls the controllers while its prototype has gamepad triggers (seconds).
const PAD_POLL_SECS: f64 = 1.0 / 30.0;

/// Before a player's frame: the controller buttons pressed since the last one, polled only while
/// the prototype has gamepad triggers and the window has the focus (systems and browsers report
/// controllers to the focused window only; focus coming back draws a frame, which polls again).
fn poll_pads(app: &mut FigApp, p: &mut Presenter, ctx: &egui::Context) {
    if !p.uses_pads || !ctx.input(|i| i.focused) {
        return;
    }
    let held = app.services.gamepad_held();
    let (down, up) = (held & !p.pads_held, p.pads_held & !held);
    p.pads_held = held;
    // Each release, then each press, once, in layout order.
    let buttons = |bits: u32| (0..u32::BITS as usize).filter(move |i| bits & (1 << i) != 0).filter_map(figcraft_doc::proto::gamepad_button);
    p.pads.extend(buttons(up).map(|b| (b.to_string(), false)).chain(buttons(down).map(|b| (b.to_string(), true))));
    crate::repaint_in(ctx, PAD_POLL_SECS);
}

/// After a player's frame: the links it opens, the widget clicks it took and the widget timers due
/// on its copy. Every link waits in
/// [`link_notice`] — to a website or to the mail app (#1096). Skipping the notice opens at once
/// only a link the viewer's own click, press, drag or key fired, one per frame, and never while a
/// notice shows: a delay or the pointer passing over a layer never opens anything unasked. A
/// further link that fires while the notice shows is dropped, whatever fired it.
fn finish(app: &mut FigApp, ctx: &egui::Context, p: &mut Presenter) {
    let skipped = app.session.prefs.link_notice_skipped;
    let mut opened = false;
    for (u, asked, new_tab) in p.urls.drain(..) {
        if skipped && asked && !opened && p.link_notice.is_none() {
            open_link(app, &u, new_tab);
            opened = true;
        } else if p.link_notice.is_none() {
            p.link_notice = Some((u, (asked && !skipped).then_some(false), new_tab));
            // A press under way ends here: its release would otherwise reach the prototype
            // behind the notice, which takes no input while it shows.
            p.press = None;
        }
    }
    let run = p.click_widgets(&app.session);
    if let Some(e) = run.error {
        app.toast(e);
    }
    // The frame was drawn before the callbacks: what they changed shows in the next one, at once,
    // and the next widget timer on the player's copy wakes it.
    if run.changed {
        ctx.request_repaint();
    }
    if let Some(wait) = run.next {
        ctx.request_repaint_after(wait);
    }
}

/// Open `url` as its Open link action says: in a new tab, or in place of the prototype where the
/// platform can send the viewer elsewhere (the web build's own tab).
fn open_link(app: &mut FigApp, url: &str, new_tab: bool) {
    if new_tab {
        app.services.open_url(url);
    } else {
        app.services.open_url_here(url);
    }
}

/// Whether `url` is an `http` or `https` link (of the openable URLs, the others are `mailto:`;
/// [`figcraft_engine::doc_urls`]).
fn goes_to_a_website(url: &str) -> bool {
    url.trim().split_once(':').is_some_and(|(scheme, _)| scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
}

/// The notice before a link leaves the prototype — for a website, or for the mail app: the link,
/// "Don't show this again" for a link the viewer fired (saved with the preferences when Open link
/// is pressed), Open link and Cancel. Escape or the close button cancels.
fn link_notice(app: &mut FigApp, p: &mut Presenter, ctx: &egui::Context, id: Id) {
    let Some((url, skip, _)) = p.link_notice.as_mut() else { return };
    let t = Tokens::get(ctx);
    let (mut open, mut go, mut cancel) = (true, false, false);
    crate::dialogs::window(tr("Leaving the prototype"), ctx).id(id).open(&mut open).show(ctx, |ui| {
        ui.set_width(340.0);
        let what = if goes_to_a_website(url) {
            tr("This link opens a website outside the prototype:")
        } else {
            tr("This link opens your mail app to write a message:")
        };
        widgets::label(ui, what, t.text);
        ui.add(crate::controls::Caption::new(egui::RichText::new(url.as_str()).font(regular(11.0)).color(t.text_secondary)).wrap());
        ui.add_space(8.0);
        if let Some(skip) = skip.as_mut()
            && widgets::checkbox(ui, *skip, tr("Don't show this again"))
        {
            *skip = !*skip;
        }
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            go = widgets::button(ui, tr("Open link"), true, true).clicked();
            cancel = widgets::button(ui, tr("Cancel"), false, true).clicked();
        });
    });
    cancel |= !open || ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
    if go {
        let Some((url, skip, new_tab)) = p.link_notice.take() else { return };
        if skip == Some(true) {
            app.run("proto.linkNotice", json!({"show": false}));
        }
        open_link(app, &url, new_tab);
    } else if cancel {
        p.link_notice = None;
    }
}

/// The width of the presenter's Inspect panel.
const INSPECT_W: f32 = 280.0;
/// The width of the presenter's comments sidebar.
pub(crate) const COMMENTS_W: f32 = 280.0;
/// The room docked side panels leave the prototype.
const MIN_PLAYER_W: f32 = 320.0;
/// The narrowest a docked side panel gets.
const MIN_SIDE_W: f32 = 160.0;
/// The share of a small window a floating panel takes: the prototype is fitted in the rest.
const OVERLAY_SHARE: f32 = 0.5;

/// How the comments sidebar and the Inspect panel sit in a window `total` wide (a width of 0: not
/// shown).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Sides {
    pub comments: f32,
    pub inspect: f32,
    /// The one panel shown floats under the bar, which keeps the window's width; the prototype is
    /// fitted beside it.
    pub overlay: bool,
}

/// Docked beside the prototype while it keeps [`MIN_PLAYER_W`] (the panels shrunk alike, down to
/// [`MIN_SIDE_W`]); in a smaller window one panel, the comments when both are on, floats under the
/// bar and takes at most [`OVERLAY_SHARE`] of the width.
pub(crate) fn side_layout(total: f32, comments: bool, inspect: bool) -> Sides {
    let wanted = [(comments, COMMENTS_W), (inspect, INSPECT_W)].map(|(on, w)| if on { w } else { 0.0 });
    let sum = wanted[0] + wanted[1];
    let shown = wanted.iter().filter(|w| **w > 0.0).count() as f32;
    if total - shown * MIN_SIDE_W >= MIN_PLAYER_W {
        let k = if sum > 0.0 { ((total - MIN_PLAYER_W) / sum).min(1.0) } else { 1.0 };
        let fit = |w: f32| if w > 0.0 { (w * k).max(MIN_SIDE_W) } else { 0.0 };
        return Sides { comments: fit(wanted[0]), inspect: fit(wanted[1]), overlay: false };
    }
    let float = |w: f32| (total * OVERLAY_SHARE).min(w);
    if comments {
        Sides { comments: float(COMMENTS_W), inspect: 0.0, overlay: true }
    } else {
        Sides { comments: 0.0, inspect: float(INSPECT_W), overlay: true }
    }
}

/// A side panel `width` wide: docked at the window's right, or floating at `over` above the
/// prototype (under the comment popovers).
fn side_panel<R>(ui: &mut Ui, id: &'static str, width: f32, over: Option<Rect>, add: impl FnOnce(&mut Ui) -> R) -> R {
    let t = Tokens::get(ui.ctx());
    let frame = egui::Frame::NONE.fill(t.panel).stroke(Stroke::new(1.0, t.border));
    match over {
        None => egui::Panel::right(id).resizable(false).exact_size(width).frame(frame).show(ui, add).inner,
        Some(r) => {
            egui::Area::new(Id::unique(id))
                .order(egui::Order::Middle)
                .fixed_pos(r.min)
                .show(ui.ctx(), |ui| {
                    frame
                        .show(ui, |ui| {
                            ui.set_min_size(r.size());
                            ui.set_max_size(r.size());
                            add(ui)
                        })
                        .inner
                })
                .inner
        }
    }
}

/// Opens the thread picked in the sidebar, on its screen. Whether that moved to another screen:
/// the screen drawn this pass is then behind, and its pins wait a pass.
fn show_picked(app: &mut FigApp, pres: &mut Presenter, (id, frame): (u64, NodeId), now: f64) -> bool {
    let moved = frame != pres.current;
    if moved {
        pres.go(frame, Transition::Instant, 0.0, Easing::Linear, now, true, false);
    }
    app.ui.comments.show(id);
    moved
}

/// The comments sidebar's list (of the window's own file for a window); the thread picked and
/// its screen.
fn comments_side(app: &mut FigApp, ui: &mut Ui, pres: &Presenter, owner: Option<u64>) -> Option<(u64, NodeId)> {
    let frames = pres.flow_frames();
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 0.0);
            with_owner(app, owner, |app| crate::comments::presenter_panel(app, ui, &frames)).flatten()
        })
        .inner
}

/// The presenter's Inspect panel: the inspected layer's properties, as in the Inspect tab.
fn inspect_panel(app: &mut FigApp, ui: &mut Ui, pres: &Presenter) {
    let t = Tokens::get(ui.ctx());
    let found = pres.inspected.zip(pres.doc.as_ref()).and_then(|(id, doc)| doc.node(id).map(|n| (id, doc, n.name.clone())));
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.add_space(widgets::SECTION_PAD);
        let Some((id, doc, name)) = found else {
            widgets::section_header(ui, tr("Inspect"), &[], false);
            widgets::note(ui, tr("Hover a layer to see its properties"), t.text_secondary);
            return;
        };
        widgets::section_header(ui, &name, &[], false);
        for section in figcraft_engine::devinspect::properties(doc, id) {
            crate::right::inspect_section(app, ui, &section);
        }
    });
}

/// The top-most visible layer of `root` (it included) under the screen point `q`.
pub(super) fn layer_at(doc: &Document, root: NodeId, place: &Place, q: Pos2) -> Option<NodeId> {
    let mut hidden: HashSet<NodeId> = HashSet::new();
    let mut hit = None;
    for id in doc.subtree(root) {
        let Some(n) = doc.node(id) else { continue };
        if !n.visible || n.parent.is_some_and(|p| hidden.contains(&p)) {
            hidden.insert(id);
            continue;
        }
        if doc.world_bounds(id).is_some_and(|b| place.rect(b).contains(q)) {
            hit = Some(id);
        }
    }
    hit
}

/// The prototype preview pane: the player in a floating, resizable window over the canvas, or in
/// an OS window of its own (for another screen). It follows edits live, and selecting another
/// top-level frame in the editor shows that frame.
pub struct Pane {
    pub player: Presenter,
    /// The open file it previews (another tab closes it).
    doc_uid: u64,
    /// The top-level frame last selected in the editor.
    selected: Option<NodeId>,
    /// Shown in its own OS window (where the build has more than one, see [`pops_out`]).
    pub window: bool,
    /// A toast shown in its own OS window (where a key there was pressed), and the time it goes.
    pub toast: Option<(String, f64)>,
    /// The editor selects and shows each screen the prototype reaches (the bar's Follow button,
    /// [`Pane::set_follow`]).
    pub follow: bool,
    /// The current screen still needs revealing, either after enabling Follow or after a held navigation.
    reveal_pending: bool,
    /// The screen just shown in the editor and the canvas it was last fitted in: fitted again
    /// while the canvas changes around the new selection (the Design panel opening for it).
    fitting: Option<(NodeId, Rect)>,
}

/// The top-level frame of the editor's first selected layer.
fn selected_frame(ds: &figcraft_engine::DocState) -> Option<NodeId> {
    ds.selection.first().and_then(|i| ds.doc.top_level_frame(*i))
}

impl Pane {
    /// The open file it previews.
    pub(crate) fn doc_uid(&self) -> u64 {
        self.doc_uid
    }

    pub fn new(start: NodeId, session: &figcraft_engine::Session) -> Self {
        let (doc_uid, selected) = session.ds().map(|ds| (ds.uid, selected_frame(ds))).unwrap_or((0, None));
        Pane { player: Presenter::new(start), doc_uid, selected, window: false, toast: None, follow: false, reveal_pending: false, fitting: None }
    }

    /// Turns following on or off (the bar's Follow button, `proto.preview {follow}`, `ui.set
    /// {previewFollow}`); turned on, the screen on now is shown in the editor (still, when it was
    /// on already with that waiting).
    pub fn set_follow(&mut self, on: bool) {
        self.reveal_pending = on && (self.reveal_pending || !self.follow);
        self.follow = on;
    }

    /// The pane's state for `ui.inspect`: its player's, and whether it follows.
    pub fn inspect(&self) -> serde_json::Value {
        let mut state = self.player.inspect();
        state["follow"] = json!(self.follow);
        state
    }

    /// Selects the screen the prototype shows in the editor (turning to its page), as the editor's
    /// own selection would, and has [`Pane::fit`] bring it into view; its playback history stays.
    /// Dev Mode's Focus view on another frame of its page moves to it, or ends where it can't show it.
    fn reveal(&mut self, app: &mut FigApp) {
        let frame = self.player.current;
        let Ok(ds) = app.session.ds() else { return };
        if ds.doc.top_level_frame(frame) != Some(frame) {
            return;
        }
        let refocus = ds
            .focused()
            .filter(|f| *f != frame && ds.doc.page_of(*f) == ds.doc.page_of(frame))
            .map(|_| figcraft_engine::devinspect::has_status(&ds.doc, frame));
        let elsewhere = ds.doc.page_of(frame).filter(|p| *p != ds.page);
        // Tried once per screen: a refusal isn't repeated every frame.
        self.selected = Some(frame);
        // As the page list turns pages: the page left keeps its view for when it is back.
        if let Some(page) = elsewhere
            && app.run("page.select", json!({"id": page})).is_none()
        {
            return;
        }
        if refocus == Some(true) {
            if app.run("dev.focus", json!({"id": frame})).is_none() {
                return;
            }
        } else {
            if refocus == Some(false) {
                app.run("dev.unfocus", json!({}));
            }
            if app.run("select.set", json!({"ids": [frame]})).is_none() {
                return;
            }
        }
        self.fitting = Some((frame, Rect::NOTHING));
    }

    /// Zooms the canvas to the screen just revealed: beside the pane where it floats over the
    /// canvas (`covered`, on screen), below the bar in Focus view. Called every frame after the
    /// panels and the canvas are laid out, it fits again while the canvas changes size, and stops
    /// once it holds still, the prototype moves on, following is turned off, or the editor leaves
    /// the screen (another selection or page keeps its own view).
    fn fit(&mut self, app: &mut FigApp, covered: Option<Rect>) {
        let Some((frame, last)) = self.fitting else { return };
        let canvas = app.canvas.rect;
        let Ok(ds) = app.session.ds() else {
            self.fitting = None;
            return;
        };
        let shown = ds.selection == [frame] && ds.doc.page_of(frame) == Some(ds.page);
        if canvas == last || !self.follow || self.player.current != frame || !shown {
            self.fitting = None;
            return;
        }
        self.fitting = Some((frame, canvas));
        let focused = ds.focused() == Some(frame);
        let fit = ds.doc.world_bounds(frame).and_then(|b| {
            let top = if focused { FOCUS_BAR_H } else { 0.0 };
            let free = beside_pane(canvas, covered?, top, ds.view.bottom_inset as f32, b)?;
            Some(fit_in(&ds.view, b, free))
        });
        match fit {
            Some((zoom, cx, cy)) => app.run("view.set", json!({"zoom": zoom, "cx": cx, "cy": cy})),
            // Focus view places the frame below its bar.
            None if focused => app.run("dev.focus", json!({"id": frame})),
            None => app.run("view.zoomSelection", json!({})),
        };
    }
}

/// The height Focus view's bar takes at the top of the canvas (`dev.focus` fits below it).
const FOCUS_BAR_H: f32 = 56.0;

/// Whether `a` and `b` share some area (touching edges don't).
pub(super) fn overlaps(a: Rect, b: Rect) -> bool {
    let o = a.intersect(b);
    o.width() > 0.0 && o.height() > 0.0
}

/// The strip of `canvas` left, right, above or below the floating `pane` that shows page rectangle
/// `b` largest, in canvas points, clear of `top` and `bottom` points at the canvas's top and bottom
/// (Focus view's bar, the bottom toolbar). `None` when the pane covers none of that area or all of it.
pub(super) fn beside_pane(canvas: Rect, pane: Rect, top: f32, bottom: f32, b: figcraft_geom::Rect) -> Option<Rect> {
    let area = usable_canvas(canvas, top, bottom);
    if !overlaps(area, pane) {
        return None;
    }
    let strips = [
        Rect::from_min_max(area.min, pos2(pane.min.x, area.max.y)),
        Rect::from_min_max(pos2(pane.max.x, area.min.y), area.max),
        Rect::from_min_max(area.min, pos2(area.max.x, pane.min.y)),
        Rect::from_min_max(pos2(area.min.x, pane.max.y), area.max),
    ];
    strips
        .into_iter()
        .filter(|r| r.width() > 0.0 && r.height() > 0.0)
        // A strip the frame fits at a supported zoom first (its margins give way to that), then
        // the one that shows it largest.
        .max_by(|x, y| fits(*x, b).cmp(&fits(*y, b)).then(fit_zoom(*x, b).total_cmp(&fit_zoom(*y, b))))
        .map(|r| r.translate(-canvas.min.to_vec2()))
}

fn usable_canvas(canvas: Rect, top: f32, bottom: f32) -> Rect {
    Rect::from_min_max(pos2(canvas.min.x, canvas.min.y + top.max(0.0)), pos2(canvas.max.x, canvas.max.y - bottom.max(0.0)))
}

/// Whether page rectangle `b` fits whole in `free` at the smallest zoom, without margins.
fn fits(free: Rect, b: figcraft_geom::Rect) -> bool {
    let bare = (f64::from(free.width()) / b.width().max(1e-6)).min(f64::from(free.height()) / b.height().max(1e-6));
    bare >= figcraft_engine::ViewState::MIN_ZOOM
}

/// The zoom that fits page rectangle `b` into `free` with the margin Zoom to selection keeps (a
/// quarter of a side where that is less than 40 points), before the zoom limits.
fn fit_zoom(free: Rect, b: figcraft_geom::Rect) -> f64 {
    let (w, h) = (f64::from(free.width()), f64::from(free.height()));
    let (mx, my) = ((w / 4.0).clamp(0.0, 40.0), (h / 4.0).clamp(0.0, 40.0));
    ((w - mx * 2.0) / b.width().max(1e-6)).min((h - my * 2.0) / b.height().max(1e-6))
}

/// The zoom and view centre (`view.set`) that fit page rectangle `b` into `free` (canvas points).
pub(super) fn fit_in(view: &figcraft_engine::ViewState, b: figcraft_geom::Rect, free: Rect) -> (f64, f64, f64) {
    use figcraft_engine::ViewState;
    let zoom = fit_zoom(free, b).clamp(ViewState::MIN_ZOOM, ViewState::MAX_ZOOM);
    let (c, at) = (b.center(), free.center());
    (zoom, c.x - (f64::from(at.x) - view.vw / 2.0) / zoom, c.y - (f64::from(at.y) - view.vh / 2.0) / zoom)
}

/// Whether the preview can move into its own OS window: not in a one-window build (the browser).
/// Its window publishes its own screen-reader tree, as every window does.
pub fn pops_out(ctx: &egui::Context) -> bool {
    !ctx.embed_viewports()
}

/// The preview's own OS window.
fn pane_viewport() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("proto_preview_window")
}

/// Height of the title bar the preview's window draws where the app draws its own.
const PANE_TITLE_H: f32 = 32.0;

/// Whether the preview's window draws its own title bar: where the app draws its own, since the
/// system's caption is taken off every window of the app there.
pub(crate) fn own_title_bar(title_bar: TitleBar) -> bool {
    title_bar == TitleBar::Custom
}

/// The preview's OS window: `size` to start with, movable, resizable, and with the window buttons
/// (minimize, maximize). With `own_title_bar` the system draws no frame and the window draws its
/// title bar itself ([`pane_title_bar`]), as the app's other windows do there.
pub(crate) fn pane_window(size: egui::Vec2, own_title_bar: bool) -> egui::ViewportBuilder {
    let extra = if own_title_bar { PANE_TITLE_H } else { 0.0 };
    egui::ViewportBuilder::default()
        .with_title(tr("Prototype preview"))
        .with_inner_size(size + vec2(0.0, extra))
        .with_min_inner_size(vec2(220.0, 260.0 + extra))
        .with_resizable(true)
        .with_minimize_button(true)
        .with_maximize_button(true)
        .with_decorations(!own_title_bar)
}

/// The window buttons of the preview's own title bar: the desktop's, in its order and look, but
/// always with Minimize and Maximize. A desktop layout without them (GNOME's `appmenu:close`)
/// would leave the frameless window with no way to minimize or maximize it; then the three go
/// at the end that has Close (the right end when there is none).
pub(crate) fn pane_captions(captions: &craft_window::policy::Captions) -> craft_window::policy::Captions {
    use craft_ui::shell::{Caption, CaptionPlan};
    let bar = Rect::from_min_size(Pos2::ZERO, vec2(1000.0, PANE_TITLE_H));
    let slots = CaptionPlan::new(captions, false).place(bar, bar.min.x, bar.max.x);
    let has = |c: Caption| slots.iter().any(|s| s.caption == c);
    if has(Caption::Minimize) && has(Caption::Maximize) {
        return captions.clone();
    }
    let close_left = slots.iter().any(|s| s.caption == Caption::Close && s.rect.center().x < bar.center().x);
    let layout = if close_left { "close,minimize,maximize:" } else { ":minimize,maximize,close" };
    craft_window::policy::Captions { family: captions.family, layout: craft_window::Layout::parse(layout) }
}

/// The preview window's own title bar along `bar`: its name, empty space that drags the window
/// (double-click maximizes; the system snaps it to the screen's edges), and the window buttons.
/// True when its Close was clicked.
pub(crate) fn pane_title_bar(ui: &mut Ui, captions: &craft_window::policy::Captions, bar: Rect) -> bool {
    let t = Tokens::get(ui.ctx());
    ui.painter().rect_filled(bar, CornerRadius::ZERO, t.tab_bar);
    ui.painter().line_segment([bar.left_bottom(), bar.right_bottom()], Stroke::new(1.0, t.border));
    let (left, right, close) = tabs::caption_buttons(captions, ui, bar);
    let x = bar.min.x + left + 10.0;
    let title = ui.painter().with_clip_rect(Rect::from_min_max(pos2(x, bar.min.y), pos2(bar.max.x - right, bar.max.y)));
    title.text(pos2(x, bar.center().y), Align2::LEFT_CENTER, tr("Prototype preview"), regular(12.0), t.text_secondary);
    tabs::drag_free_space(ui, bar, bar.min.x + left, bar.max.x - right);
    close
}

/// The preview pane's window id (its position and size persist under it).
pub fn pane_id() -> Id {
    Id::unique("proto_preview_pane")
}

/// Cmd/Ctrl+L in the preview pane copies a link to the prototype from the frame it shows, as in
/// the presenter: in its own OS window, or over the canvas while the pointer is over it and no
/// text field has the keyboard (`chrome.keys`). Read before the prototype takes the keys, and
/// gives the frame on screen as the key is pressed (the prototype can move on in the same frame).
fn pane_link_key(ui: &Ui, p: &Presenter, rect: Rect, chrome: Chrome, windowed: bool) -> Option<NodeId> {
    let pressed = chrome.keys
        && p.link_notice.is_none()
        && (windowed || ui.rect_contains_pointer(rect))
        && p.doc.as_ref().is_some_and(|d| d.contains(p.current))
        && ui.ctx().input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::L));
    pressed.then_some(p.current)
}

/// Show the preview pane while `app.ui.preview` is set (call once per frame, before shortcuts:
/// keys a hovered pane's prototype uses don't reach the editor).
pub fn show_pane(app: &mut FigApp, ctx: &egui::Context) {
    let Some(mut pane) = app.ui.preview.take() else { return };
    let Ok(ds) = app.session.ds() else { return };
    if ds.uid != pane.doc_uid {
        return;
    }
    let now = ctx.input(|i| i.time);
    let (doc, selected) = (ds.doc.clone(), selected_frame(ds));
    pane.player.sync(&doc, now);
    // Deselecting and coming back to the same frame keeps the preview where it got to.
    // A dragged layer can change containing frames before release. Let a pending reveal win
    // over that change so restarting at the drop target cannot discard playback history.
    if !pane.reveal_pending && selected.is_some() && selected != pane.selected {
        pane.selected = selected;
        if let Some(f) = selected.filter(|f| *f != pane.player.current) {
            pane.player.restart(f, now);
        }
    }
    let t = Tokens::get(ctx);
    let canvas = app.canvas.rect;
    let style = ctx.global_style();
    let typing = ds.text_edit.is_some() || super::player::typing_elsewhere(ctx);
    // Text being entered, not a focused button such as the pane's own Follow.
    let entering_text = ds.text_edit.is_some() || ctx.text_edit_focused();
    let can_pop = pops_out(ctx);
    let windowed = pane.window && can_pop;
    let top = if ds.focused().is_some() { FOCUS_BAR_H } else { 0.0 };
    let bottom = ds.view.bottom_inset as f32;
    let chrome = Chrome {
        pane: true,
        bar_h: 36.0,
        pad: 12.0,
        round: if windowed { 0 } else { style.visuals.window_corner_radius.nw },
        keys: windowed || !typing,
        view_only: false,
        pop: can_pop.then_some(windowed),
        covered_right: 0.0,
        follow: pane.follow,
    };
    poll_pads(app, &mut pane.player, ctx);
    let mut action = None;
    let mut copy_link = None;
    // The window's own toast goes at its time (and with the window).
    pane.toast = pane.toast.take().filter(|(_, until)| windowed && *until > now);
    if windowed {
        let size = ctx.memory(|m| m.area_rect(pane_id())).map_or(vec2(360.0, 640.0), |r| r.size());
        let captions = own_title_bar(app.ui.title_bar).then(|| pane_captions(&app.ui.captions));
        let builder = pane_window(size, captions.is_some());
        ctx.show_viewport_immediate(pane_viewport(), builder, |ui, _| {
            let (mut rect, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
            if let Some(captions) = &captions {
                tabs::resize_edges(ui.ctx());
                let bar = Rect::from_min_size(rect.min, vec2(rect.width(), PANE_TITLE_H));
                if pane_title_bar(ui, captions, bar) {
                    action = Some(BarAction::PopOut);
                }
                rect.min.y = bar.max.y;
            }
            copy_link = pane_link_key(ui, &pane.player, rect, chrome, true);
            action = player(&mut pane.player, ui, rect, now, chrome).or(action);
            // Closing the window puts the preview back over the canvas.
            if ui.input(|i| i.viewport().close_requested()) {
                action = Some(BarAction::PopOut);
            }
            // Said in this window, which may be on another screen than the editor.
            if copy_link.is_some() {
                pane.toast = Some((tr("Link copied").to_string(), now + crate::clock::TOAST_SECS));
            }
            if let Some((msg, _)) = &pane.toast {
                FigApp::draw_toast(ui.ctx(), msg.clone());
            }
        });
        if let Some((_, until)) = &pane.toast {
            crate::clock::repaint_in(ctx, until - now);
        }
    } else {
        let mut bounds = ctx.content_rect();
        let min_size = vec2(220.0, 260.0);
        let usable = usable_canvas(canvas, top, bottom);
        let previous = ctx.memory(|m| m.area_rect(pane_id()));
        // Keep the pane where it is if any exposed strip fits the frame at minimum zoom.
        if pane.follow
            && let Some((frame, _)) = pane.fitting
            && let Some(b) = doc.world_bounds(frame)
            && let Some(covered) = previous
            && usable.is_positive()
            && overlaps(usable, covered)
            && (covered.contains_rect(usable) || fits(usable, b) && !beside_pane(canvas, covered, top, bottom, b).is_some_and(|r| fits(r, b)))
        {
            let width = (b.width() * figcraft_engine::ViewState::MIN_ZOOM).ceil() as f32;
            let height = (b.height() * figcraft_engine::ViewState::MIN_ZOOM).ceil() as f32;
            if usable.left() + width <= bounds.right() - min_size.x {
                bounds.min.x = (usable.left() + width).max(usable.center().x).min(bounds.right() - min_size.x);
            } else if usable.right() - width >= bounds.left() + min_size.x {
                bounds.max.x = usable.right() - width;
            } else if usable.top() + height <= bounds.bottom() - min_size.y {
                bounds.min.y = usable.top() + height;
            } else if usable.bottom() - height >= bounds.top() + min_size.y {
                bounds.max.y = usable.bottom() - height;
            } else {
                bounds.min.x = usable.center().x;
            }
        }
        egui::Window::new(tr("Prototype preview"))
            .id(pane_id())
            .title_bar(false)
            .collapsible(false)
            .resizable(true)
            .default_size(vec2(320.0, 600.0))
            .min_size(min_size)
            .default_pos(pos2(canvas.max.x - 336.0, canvas.min.y + 16.0))
            .constrain_to(bounds)
            .frame(egui::Frame::window(&style).fill(t.panel).inner_margin(egui::Margin::same(0)))
            .show(ctx, |ui| {
                let (rect, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
                copy_link = pane_link_key(ui, &pane.player, rect, chrome, false);
                action = player(&mut pane.player, ui, rect, now, chrome);
            });
        if bounds != ctx.content_rect()
            && previous != ctx.memory(|m| m.area_rect(pane_id()))
            && let Some((_, last)) = &mut pane.fitting
        {
            *last = Rect::NOTHING;
        }
    }
    if let Some(shown) = copy_link {
        app.clipboard_set_text(&figcraft_engine::cmd::proto::present_link(shown));
        if windowed {
            // Shown in the preview's window; the notices keep it, as they keep every toast.
            app.ui.notices.push(tr("Link copied"), figcraft_engine::cmd::comment::now_secs());
        } else {
            app.toast(tr("Link copied"));
        }
    }
    finish(app, ctx, &mut pane.player);
    link_notice(app, &mut pane.player, ctx, pane_id().with("link_notice"));
    // Turning following on shows the screen on now; then each screen the prototype moves to that
    // the editor hasn't got. Not while text is entered or a canvas gesture (a layer drag) is under
    // way: a timed navigation doesn't take the selection or move the view from under them; the
    // screen reached is shown once they end.
    if action == Some(BarAction::Follow) {
        pane.set_follow(!pane.follow);
    }
    let held = entering_text || app.session.tool.busy();
    pane.reveal_pending |= pane.follow && Some(pane.player.current) != pane.selected;
    if pane.reveal_pending && !held {
        pane.reveal_pending = false;
        pane.reveal(app);
    }
    if !app.session.tool.busy() {
        let covered = if windowed { None } else { ctx.memory(|m| m.area_rect(pane_id())) };
        pane.fit(app, covered);
    }
    // The editor drew before this changed its selection or view: once more, and until the fit
    // holds still (a timed navigation brings no input to wake it).
    if pane.fitting.is_some() {
        ctx.request_repaint();
    }
    match action {
        Some(BarAction::Close) => {}
        Some(BarAction::Present) => {
            let start = pane.player.current;
            app.ui.preview = Some(pane);
            app.run("proto.present", json!({"start": start}));
        }
        Some(BarAction::PopOut) => {
            pane.window = !windowed;
            app.ui.preview = Some(pane);
        }
        _ => app.ui.preview = Some(pane),
    }
}
