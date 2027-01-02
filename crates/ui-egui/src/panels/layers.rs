//! The left panel: file header, File/Assets tabs, pages and the layers tree.

use crate::controls::EditorUi as _;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use egui::{Align2, Color32, CornerRadius, Id, Rect, Sense, Stroke, Ui, Vec2, pos2, vec2};
use figcraft_doc::{Document, NodeId, NodeKind};
use serde_json::json;

use crate::a11y::{self, Region, RowInfo, Tip};
use crate::i18n::{tr, trf, trn};
use crate::icons::{self, Icon};
use crate::theme::{Tokens, compact_label_font, regular, semibold};
use crate::{FigApp, LeftTab};

pub const ROW: f32 = 32.0;
/// Width of the icon rail left of the side panel; the Home tab above it is as wide.
pub const RAIL_WIDTH: f32 = 56.0;
/// Size of the rail's tab icons: 20 pt, which `icons::paint` draws at 20 pt at 100 % and 200 %
/// display scale.
const RAIL_ICON: f32 = 20.0;

/// A boolean operation's icon.
pub fn op_icon(op: figcraft_doc::BoolOp) -> Icon {
    match op {
        figcraft_doc::BoolOp::Union => Icon::Union,
        figcraft_doc::BoolOp::Subtract => Icon::Subtract,
        figcraft_doc::BoolOp::Intersect => Icon::Intersect,
        figcraft_doc::BoolOp::Exclude => Icon::Exclude,
    }
}

pub fn node_icon(doc: &Document, id: NodeId) -> Icon {
    let Some(n) = doc.node(id) else { return Icon::Rectangle };
    // An operand combining by an operation other than its group's shows that operation.
    if let Some(op) = figcraft_engine::booleans::distinct_op(doc, id) {
        return op_icon(op);
    }
    // A shape filled with a video shows the video mark.
    let shape =
        matches!(n.kind, NodeKind::Rectangle | NodeKind::Ellipse { .. } | NodeKind::Polygon { .. } | NodeKind::Star { .. } | NodeKind::Vector { .. });
    if shape
        && n.fills.iter().any(
            |f| matches!(&f.kind, figcraft_color::PaintKind::Image(img) if figcraft_render::images::is_video(&img.image, doc.images.get(&img.image))),
        )
    {
        return Icon::Video;
    }
    match &n.kind {
        NodeKind::Page { .. } => Icon::Page,
        NodeKind::Frame if figcraft_engine::components::is_slot(doc, id) => Icon::Slot,
        NodeKind::Frame if n.markdown.is_some() => Icon::Page,
        NodeKind::Frame => {
            if let Some(l) = &n.layout {
                match l.mode {
                    figcraft_doc::LayoutMode::Vertical => Icon::LayoutV,
                    figcraft_doc::LayoutMode::Grid => Icon::LayoutGrid,
                    _ => Icon::LayoutH,
                }
            } else {
                Icon::Frame
            }
        }
        NodeKind::Group => Icon::Group,
        NodeKind::Section { .. } => Icon::Section,
        NodeKind::Rectangle => {
            if n.fills.iter().any(|f| matches!(f.kind, figcraft_color::PaintKind::Image(_))) {
                Icon::Image
            } else {
                Icon::Rectangle
            }
        }
        NodeKind::Ellipse { .. } => Icon::Ellipse,
        NodeKind::Polygon { .. } => Icon::Polygon,
        NodeKind::Star { .. } => Icon::Star,
        NodeKind::Line => {
            if n.stroke.cap_end.is_arrow() {
                Icon::Arrow
            } else {
                Icon::Line
            }
        }
        NodeKind::Vector { .. } => Icon::Vector,
        NodeKind::Text(_) => Icon::Text,
        NodeKind::BooleanOp { op } => op_icon(*op),
        NodeKind::Component { .. } => Icon::Component,
        NodeKind::ComponentSet { .. } => Icon::ComponentSet,
        NodeKind::Instance { .. } => Icon::Instance,
        NodeKind::Slice => Icon::Slice,
    }
}

/// The slim icon rail at the far left: main menu, File, Assets, Variables, and Preferences at the
/// bottom. Returns whether one of its controls has the keyboard.
pub fn rail(app: &mut FigApp, ui: &mut Ui) -> bool {
    let t = Tokens::get(ui.ctx());
    let r = ui.max_rect();
    let mut y = r.min.y + 8.0;
    // Main menu.
    let lr = Rect::from_center_size(pos2(r.center().x, y + 16.0), vec2(36.0, 32.0));
    let lresp = ui.interact(lr, ui.scope_id().with("rail_menu"), Sense::click()).tip(tr("Main menu"));
    if lresp.hovered() || app.ui.main_menu {
        ui.painter().rect_filled(lr, CornerRadius::same(6), t.hover);
    }
    icons::paint(ui.painter(), Rect::from_center_size(lr.center(), Vec2::splat(RAIL_ICON)), Icon::Menu, t.icon);
    let mut focused = lresp.has_focus();
    if lresp.clicked() {
        app.ui.main_menu = !app.ui.main_menu;
    }
    if app.ui.main_menu {
        a11y::popup(&mut app.ui.nav, lresp.id, crate::menus::main_menu_id());
    }
    y += 44.0;
    ui.painter().line_segment([pos2(r.min.x + 18.0, y), pos2(r.max.x - 18.0, y)], Stroke::new(1.0, t.border));
    y += 12.0;
    let mut items = vec![
        (Icon::Page, tr("File"), Some(LeftTab::File)),
        (Icon::Assets, tr("Assets"), Some(LeftTab::Assets)),
        (Icon::Variable, tr("Variables"), None),
    ];
    // The Agent sits with the file tabs on the desktop: it takes the whole panel while it is open.
    #[cfg(not(target_arch = "wasm32"))]
    items.insert(2, (Icon::Agent, tr("Agent"), Some(LeftTab::Agent)));
    // Icon libraries are downloaded, so the browser build has none.
    #[cfg(not(target_arch = "wasm32"))]
    items.insert(2, (Icon::IconLibrary, tr("Icons"), Some(LeftTab::Icons)));
    // More shapes, on boards: their shape sets.
    if app.session.doc().is_ok_and(figcraft_engine::board::is_board) {
        items.push((Icon::Polygon, tr("Shapes"), Some(LeftTab::Shapes)));
    }
    if crate::dialogs::plugins_ui::any_docked(app) {
        items.push((Icon::Actions, tr("Plugins"), Some(LeftTab::Plugins)));
    }
    for (icon, label, tab) in items {
        let ir = Rect::from_center_size(pos2(r.center().x, y + 18.0), vec2(40.0, 36.0));
        let hit = Rect::from_min_max(pos2(r.min.x, y), pos2(r.max.x, y + 56.0));
        let resp = ui.interact(hit, ui.scope_id().with(("rail", label)), Sense::click()).tip(label);
        focused |= resp.has_focus();
        let active = tab.is_some_and(|tb| tb == app.ui.left_tab && !app.ui.left_collapsed && !app.ui.versions.open);
        if tab.is_some() {
            a11y::tab(&resp, label, active);
        }
        if active {
            ui.painter().rect_filled(ir, CornerRadius::same(6), t.selected_row);
        } else if resp.hovered() {
            ui.painter().rect_filled(ir, CornerRadius::same(6), t.hover);
        }
        icons::paint(ui.painter(), Rect::from_center_size(ir.center(), Vec2::splat(RAIL_ICON)), icon, if active { t.accent_text } else { t.icon });
        let shown = crate::widgets::elide_font(ui, label, (r.width() - 6.0).max(0.0), regular(10.0));
        ui.painter().text(pos2(r.center().x, y + 46.0), Align2::CENTER_CENTER, shown, regular(10.0), t.text);
        if resp.clicked() {
            match tab {
                Some(tb) => {
                    // Leaving the version history shows the tab rather than collapsing it.
                    if active {
                        app.ui.close_left_panel();
                    } else {
                        app.ui.left_tab = tb;
                        app.ui.open_left_panel();
                    }
                    app.ui.versions = Default::default();
                    // Remember whether the window should open on the Agent tab next time.
                    #[cfg(not(target_arch = "wasm32"))]
                    app.chat.remember_tab(tb == LeftTab::Agent && !app.ui.left_collapsed);
                }
                None => {
                    app.ui.variables.get_or_insert_with(Default::default);
                }
            }
        }
        y += 68.0;
    }
    // Preferences, as at the bottom of the Home sidebar, above the toolbar where it reaches across
    // the rail (`above_toolbar`). A window too short for it leaves it out.
    let pr = Rect::from_center_size(pos2(r.center().x, r.max.y - 26.0), vec2(40.0, 36.0));
    if pr.min.y >= y {
        let resp = ui.interact(pr, ui.scope_id().with("rail_preferences"), Sense::click()).tip(tr("Preferences"));
        a11y::toggle(&resp, tr("Preferences"), app.ui.preferences);
        focused |= resp.has_focus();
        if app.ui.preferences || resp.hovered() {
            ui.painter().rect_filled(pr, CornerRadius::same(6), if app.ui.preferences { t.selected_row } else { t.hover });
        }
        icons::paint(ui.painter(), Rect::from_center_size(pr.center(), Vec2::splat(RAIL_ICON)), Icon::Adjust, t.icon);
        if resp.clicked() {
            app.ui.preferences = !app.ui.preferences;
        }
    }
    focused
}

/// Draw the left panel: versions when open, otherwise the file/Assets header with in-place
/// file rename, branch/version menu and collapse control, followed by Pages and Layers or Assets.
pub fn left_panel(app: &mut FigApp, ui: &mut Ui) {
    if app.ui.versions.open {
        crate::versions::panel(app, ui);
        return;
    }
    // The Agent tab is the conversation alone: no file header, Pages or Layers.
    #[cfg(not(target_arch = "wasm32"))]
    if app.ui.left_tab == LeftTab::Agent {
        crate::chat::panel(app, ui);
        return;
    }
    let t = Tokens::get(ui.ctx());
    let full = ui.max_rect();
    let prev_spacing_y = ui.spacing().item_spacing.y;
    ui.spacing_mut().item_spacing.y = 0.0;
    // Header: file name (or "Assets") + branch menu + collapse.
    let (head, _) = ui.allocate_exact_size(vec2(full.width(), 64.0), Sense::hover());
    // Laid out left to right, mirrored inside the header in a right-to-left window.
    let rtl = crate::widgets::rtl(ui);
    let align = if rtl { Align2::RIGHT_CENTER } else { Align2::LEFT_CENTER };
    let fx = |x: f32| crate::widgets::flip_x(rtl, head, x);
    if let Some(title) = match app.ui.left_tab {
        LeftTab::Assets => Some(tr("Assets")),
        LeftTab::Plugins => Some(tr("Plugins")),
        // Reached only in the browser build, where the tab has no conversation.
        LeftTab::Agent => Some(tr("Agent")),
        LeftTab::Icons => Some(tr("Icons")),
        LeftTab::Shapes => Some(tr("More shapes")),
        LeftTab::File => None,
    } {
        ui.painter().text(pos2(fx(head.min.x + 16.0), head.min.y + 24.0), align, title, semibold(13.0), t.text);
    } else {
        let main_idx = figcraft_engine::branches::file_tab(&app.session);
        let on_branch = app.session.ds().ok().is_some_and(|d| d.branch_of.is_some());
        let nr = Rect::from_min_max(pos2(head.min.x + 14.0, head.min.y + 14.0), pos2(head.max.x - 48.0, head.min.y + 34.0));
        let nr = crate::widgets::flip_rect(rtl, head, nr);
        let start = std::mem::take(&mut app.ui.rename_file);
        if on_branch {
            let main_name = app.session.docs.get(main_idx).map(|d| d.doc.name.clone()).unwrap_or_default();
            let text_w = (nr.width() - 4.0).max(0.0);
            let shown = crate::widgets::elide_font(ui, &main_name, text_w, semibold(13.0));
            let tx = if rtl { nr.max.x - 2.0 } else { nr.min.x + 2.0 };
            ui.painter().text(pos2(tx, nr.center().y), align, &shown, semibold(13.0), t.text);
            let resp = ui.interact(nr, ui.scope_id().with("branch_main_name"), Sense::hover());
            a11y::label(&resp, &main_name);
            if shown != main_name {
                resp.on_hover_text(&main_name);
            }
        } else {
            let name = app.session.doc().map(|d| d.name.clone()).unwrap_or_default();
            // Dev Mode only inspects: the header shows the file name as a label, and a click
            // refuses the rename with the same message as File ▸ Rename, instead of opening an
            // editor whose commit would be refused (gaps #16).
            let editable = !(app.ui.right_tab == crate::RightTab::Inspect && !figcraft_engine::devinspect::dev_mode_allows("file.rename"))
                && !crate::menus::hosted_refuses(app, "file.rename");
            if editable {
                if let (Some(new), _) = crate::widgets::rename_field(ui, Id::unique("filename"), &name, nr, semibold(13.0), start)
                    && !crate::menus::dev_mode_refuses(app, "file.rename")
                {
                    app.run("file.rename", json!({"name": new}));
                }
            } else {
                let shown = crate::widgets::elide_font(ui, &name, (nr.width() - 4.0).max(0.0), semibold(13.0));
                let tx = if rtl { nr.max.x - 2.0 } else { nr.min.x + 2.0 };
                ui.painter().text(pos2(tx, nr.center().y), align, &shown, semibold(13.0), t.text);
                let mut resp = ui.interact(nr, ui.scope_id().with("filename_readonly"), Sense::click());
                a11y::label(&resp, &name);
                if shown != name {
                    resp = resp.on_hover_text(&name);
                }
                if resp.clicked() && !crate::menus::dev_mode_refuses(app, "file.rename") {
                    crate::menus::invoke(app, "file.rename");
                }
            }
        }
        branch_header(app, ui, head, rtl);
    }
    let hr = Rect::from_center_size(pos2(fx(head.max.x - 24.0), head.min.y + 24.0), vec2(24.0, 24.0));
    // Minimize, by the file name: "click Minimize next to the file name to collapse the
    // navigation bar, left sidebar, and right sidebar" (Explore the navigation bar and left sidebar).
    let hresp = ui.interact(hr, ui.scope_id().with("hideui"), Sense::click()).tip(tr("Minimize"));
    if hresp.hovered() {
        ui.painter().rect_filled(hr, CornerRadius::same(5), t.hover);
    }
    icons::paint(ui.painter(), crate::widgets::icon_glyph_rect(hr), Icon::Panels, t.icon);
    if hresp.clicked() {
        app.run("view.minimize", json!({}));
    }
    ui.painter().line_segment([head.left_bottom(), head.right_bottom()], Stroke::new(1.0, t.border));
    match app.ui.left_tab {
        // The browser build has no agent: its tab shows the file.
        LeftTab::File | LeftTab::Agent => {
            ui.add_space(crate::widgets::SECTION_PAD);
            pages(app, ui, prev_spacing_y);
            layers(app, ui, prev_spacing_y);
        }
        other => {
            ui.spacing_mut().item_spacing.y = prev_spacing_y;
            match other {
                #[cfg(not(target_arch = "wasm32"))]
                LeftTab::Icons => crate::icons_panel::show(app, ui),
                // Never chosen in the browser build, which has no icon libraries.
                #[cfg(target_arch = "wasm32")]
                LeftTab::Icons => {}
                LeftTab::Assets => crate::assets_panel::show(app, ui),
                LeftTab::Plugins => crate::dialogs::plugins_ui::docked(app, ui),
                LeftTab::Shapes => crate::shapes_panel::show(app, ui),
                LeftTab::File | LeftTab::Agent => {}
            }
        }
    }
}

/// Branch and version control trigger below the file name: shows Main or the active branch,
/// with a menu to switch or create branches, review and merge, save a version, or open history.
fn branch_header(app: &mut FigApp, ui: &mut Ui, head: Rect, rtl: bool) {
    use figcraft_engine::branches::BranchState;

    enum MenuAction {
        SwitchMain(u64),
        OpenBranch(String),
        Review,
        Archive,
        CreateBranch(u64, bool),
        SaveVersion,
        ShowHistory,
    }

    let t = Tokens::get(ui.ctx());
    let main_idx = figcraft_engine::branches::file_tab(&app.session);
    let current_branch_id: Option<String> = app.session.ds().ok().and_then(|d| d.branch_of.as_ref().map(|(_, id)| id.clone()));
    let (main_uid, main_name, branches): (u64, String, Vec<(String, String, BranchState)>) = app
        .session
        .docs
        .get(main_idx)
        .map(|m| (m.uid, m.doc.name.clone(), m.branches.iter().map(|b| (b.id.clone(), b.name.clone(), b.state)).collect()))
        .unwrap_or_default();
    let main_in_window = app.shows(main_uid);
    let active_count = branches.iter().filter(|(_, _, s)| *s == BranchState::Active).count();
    let current_branch = current_branch_id.as_deref().and_then(|id| branches.iter().find(|(bid, _, _)| bid == id));

    let state_label = |state: BranchState| match state {
        BranchState::Active => tr("Active"),
        BranchState::Merged => tr("Merged"),
        BranchState::Archived => tr("Archived"),
    };

    let (label, on_active_branch, font, text_col, icon_col) = match current_branch {
        Some((_, bname, BranchState::Active)) => (bname.clone(), true, semibold(11.0), t.accent_text, t.accent_text),
        Some((_, bname, st)) => (format!("{bname} · {}", state_label(*st)), false, regular(11.0), t.text_secondary, t.icon_secondary),
        None if active_count > 0 => {
            (trf("Main · {n}", &[("n", &active_count.to_string())]), false, regular(11.0), t.text_secondary, t.icon_secondary)
        }
        None => (tr("Main").to_string(), false, regular(11.0), t.text_secondary, t.icon_secondary),
    };

    const ICON_W: f32 = 12.0;
    const CHEV_W: f32 = 10.0;
    const PAD_X: f32 = 6.0;
    const GAP: f32 = 4.0;
    let max_pill_w = (head.width() - 24.0).max(40.0);
    let max_label_w = (max_pill_w - PAD_X * 2.0 - ICON_W - CHEV_W - GAP * 2.0).max(16.0);
    let shown = crate::widgets::elide_font(ui, &label, max_label_w, font.clone());
    let galley = ui.painter().layout_no_wrap(shown, font, Color32::PLACEHOLDER);
    let pill_w = (PAD_X * 2.0 + ICON_W + GAP + galley.size().x + GAP + CHEV_W).min(max_pill_w);
    let pill_ltr = Rect::from_min_size(pos2(head.min.x + 10.0, head.min.y + 35.0), vec2(pill_w, 24.0));
    let pill = crate::widgets::flip_rect(rtl, head, pill_ltr);

    let tip = match current_branch {
        Some(_) => trf("Branch of {file}", &[("file", &main_name)]),
        None => tr("Branches and version history").to_string(),
    };
    let resp = ui.interact(pill, Id::unique("branch_menu_button"), Sense::click()).tip(&tip);
    let open = a11y::menu_open(&resp);
    let a11y_label = trf("{label}, branches and version history", &[("label", &label)]);
    a11y::menu_button(&resp, &a11y_label, open);
    a11y::ring_around(ui, pill, &resp);

    if open {
        ui.painter().rect_filled(pill, CornerRadius::same(5), t.selected_row);
    } else if resp.hovered() {
        ui.painter().rect_filled(pill, CornerRadius::same(5), t.hover);
    }

    let (text_col, icon_col, chev_col) = if open { (t.accent_text, t.accent_text, t.accent_text) } else { (text_col, icon_col, t.icon_secondary) };
    let cy = pill.center().y;
    if rtl {
        let icon_x = pill.max.x - PAD_X - ICON_W / 2.0;
        let text_x = pill.max.x - PAD_X - ICON_W - GAP - galley.size().x;
        let chev_x = pill.min.x + PAD_X + CHEV_W / 2.0;
        icons::paint(ui.painter(), Rect::from_center_size(pos2(icon_x, cy), Vec2::splat(ICON_W)), Icon::Branch, icon_col);
        ui.painter().galley(pos2(text_x, cy - galley.size().y / 2.0), galley, text_col);
        icons::paint(ui.painter(), Rect::from_center_size(pos2(chev_x, cy), Vec2::splat(CHEV_W)), Icon::Chevron, chev_col);
    } else {
        let icon_x = pill.min.x + PAD_X + ICON_W / 2.0;
        let text_x = pill.min.x + PAD_X + ICON_W + GAP;
        let chev_x = pill.max.x - PAD_X - CHEV_W / 2.0;
        icons::paint(ui.painter(), Rect::from_center_size(pos2(icon_x, cy), Vec2::splat(ICON_W)), Icon::Branch, icon_col);
        ui.painter().galley(pos2(text_x, cy - galley.size().y / 2.0), galley, text_col);
        icons::paint(ui.painter(), Rect::from_center_size(pos2(chev_x, cy), Vec2::splat(CHEV_W)), Icon::Chevron, chev_col);
    }

    let mut chosen = None;
    let save_key = crate::shortcuts::shortcut("file.saveVersion").unwrap_or("");
    crate::right::menu_popup(&resp).width(220.0).show(|ui| {
        if crate::right::menu_check(ui, current_branch_id.is_none(), tr("Main"), "") {
            if current_branch_id.is_some() {
                chosen = Some(MenuAction::SwitchMain(main_uid));
            }
            ui.close();
        }
        for (id, bname, st) in &branches {
            let is_cur = current_branch_id.as_deref() == Some(id.as_str());
            if *st != BranchState::Active && !is_cur {
                continue;
            }
            let row_label = if *st == BranchState::Active { bname.clone() } else { format!("{bname} · {}", state_label(*st)) };
            if crate::right::menu_check(ui, is_cur, &row_label, "") {
                if !is_cur {
                    chosen = Some(MenuAction::OpenBranch(id.clone()));
                }
                ui.close();
            }
        }
        ui.rule();
        if on_active_branch {
            if crate::right::menu_item_beside_checks(ui, tr("Review and merge"), "") {
                chosen = Some(MenuAction::Review);
                ui.close();
            }
            if crate::right::menu_item_beside_checks(ui, tr("Archive branch"), "") {
                chosen = Some(MenuAction::Archive);
                ui.close();
            }
            ui.rule();
        }
        if main_in_window && crate::right::menu_item_beside_checks(ui, tr("Create branch…"), "") {
            chosen = Some(MenuAction::CreateBranch(main_uid, current_branch_id.is_some()));
            ui.close();
        }
        if crate::right::menu_item_beside_checks(ui, tr("Save to version history…"), save_key) {
            chosen = Some(MenuAction::SaveVersion);
            ui.close();
        }
        if crate::right::menu_item_beside_checks(ui, tr("Show version history"), "") {
            chosen = Some(MenuAction::ShowHistory);
            ui.close();
        }
    });

    match chosen {
        Some(MenuAction::SwitchMain(uid)) => crate::windows::focus_doc(app, ui.ctx(), uid),
        Some(MenuAction::OpenBranch(id)) => {
            let open_uid = figcraft_engine::branches::tab_of(&app.session, main_uid, &id).and_then(|i| app.session.docs.get(i)).map(|d| d.uid);
            if let Some(uid) = open_uid
                && !app.shows(uid)
            {
                crate::windows::focus_doc(app, ui.ctx(), uid);
            } else {
                app.run("branch.open", json!({"id": id}));
            }
        }
        Some(MenuAction::Review) => crate::branch_ui::open(app, None),
        Some(MenuAction::Archive) => {
            if app.run("branch.archive", json!({})).is_some() {
                app.toast(tr("Branch archived"));
            }
        }
        Some(MenuAction::CreateBranch(uid, from_branch)) => {
            if from_branch {
                crate::windows::focus_doc(app, ui.ctx(), uid);
            }
            crate::versions::start_branch(app);
        }
        Some(MenuAction::SaveVersion) => crate::versions::start_save(app),
        Some(MenuAction::ShowHistory) => {
            app.run("file.versionHistory", json!({}));
        }
        None => {}
    }
}

/// Draw the page list with open/search/add controls, filtering, selection, rename,
/// reorder/drag and layer drop-to-page; Dev Mode allows opening pages but blocks mutations.
fn pages(app: &mut FigApp, ui: &mut Ui, row_spacing_y: f32) {
    let t = Tokens::get(ui.ctx());
    // Dev Mode only inspects: rows open pages, but don't add, rename, reorder, duplicate or delete.
    let dev = app.ui.right_tab == crate::RightTab::Inspect;
    if dev {
        app.ui.rename_page = None;
    }
    let w = ui.available_width();
    let (hr, _) = ui.allocate_exact_size(vec2(w, crate::widgets::SECTION_HEADER_H), Sense::hover());
    crate::widgets::mark_section_header(ui, hr.max.y);
    let rtl = crate::widgets::rtl(ui);
    let fx = |x: f32| crate::widgets::flip_x(rtl, hr, x);
    let toggle = crate::widgets::flip_rect(rtl, hr, Rect::from_min_size(hr.min, vec2(w - 40.0, crate::widgets::SECTION_HEADER_H)));
    let tresp = ui.interact(toggle, ui.scope_id().with("pages_toggle"), Sense::click());
    a11y::toggle(&tresp, tr("Pages"), app.ui.pages_open);
    let start = if rtl { Align2::RIGHT_CENTER } else { Align2::LEFT_CENTER };
    ui.painter().text(pos2(fx(hr.min.x + 16.0), hr.center().y - 0.5), start, tr("Pages"), semibold(11.0), t.text);
    if tresp.clicked() {
        app.ui.pages_open = !app.ui.pages_open;
    }
    let sr = Rect::from_center_size(pos2(fx(hr.max.x - 50.0), hr.center().y), vec2(24.0, 24.0));
    let sresp = ui.interact(sr, ui.scope_id().with("lsearch"), Sense::click()).tip(tr("Search pages"));
    if sresp.hovered() || app.ui.page_search {
        ui.painter().rect_filled(sr, CornerRadius::same(5), t.hover);
    }
    icons::paint(ui.painter(), crate::widgets::icon_glyph_rect(sr), Icon::Search, t.icon);
    let search_id = Id::unique("page_search_field");
    if sresp.clicked() {
        app.ui.page_search = !app.ui.page_search;
        app.ui.page_filter.clear();
        if app.ui.page_search {
            app.ui.pages_open = true;
        }
    }
    let ar = Rect::from_center_size(pos2(fx(hr.max.x - 22.0), hr.center().y), vec2(24.0, 24.0));
    let aresp = ui.interact(ar, ui.scope_id().with("addpage"), Sense::click()).tip(tr("Add new page"));
    if aresp.hovered() {
        ui.painter().rect_filled(ar, CornerRadius::same(5), t.hover);
    }
    icons::paint(ui.painter(), crate::widgets::icon_glyph_rect(ar), Icon::Plus, t.icon);
    if aresp.clicked() {
        app.ui.pages_focus = app.session.ds().ok().map(|d| d.uid);
        if !crate::menus::dev_mode_refuses(app, "page.add") {
            app.run("page.add", json!({}));
        }
    }
    if !app.ui.pages_open {
        crate::widgets::section_separator(ui);
        return;
    }
    ui.add_space(4.0);
    if app.ui.page_search {
        search_field(ui, w, search_id, tr("Search pages"), &mut app.ui.page_filter, &mut app.ui.page_search, sresp.clicked());
    }
    let Ok(ds) = app.session.ds() else { return };
    let pages: Vec<(NodeId, String, bool)> =
        ds.doc.pages.iter().filter_map(|p| ds.doc.node(*p).map(|n| (*p, n.name.clone(), ds.doc.is_divider(*p)))).collect();
    let filter = app.ui.page_filter.trim().to_lowercase();
    let filtering = !filter.is_empty();
    let cur = ds.page;
    let uid = ds.uid;
    let sel = ds.selection.clone();
    let mut select = None;
    let mut rename_done: Option<(NodeId, String)> = None;
    // Layers dragged from the list onto another page move there.
    let dragging: Option<NodeId> = ui.data(|d| d.get_temp(layer_drag_id()));
    let pointer = ui.input(|i| i.pointer.hover_pos());
    let mut move_to: Option<(NodeId, String)> = None;
    // Pages are dragged up and down the list to reorder them.
    let mut reorder = crate::list_drag::ListDrag::in_order(ui, "pages");
    let page_key = (uid, cur);
    let scroll_to_cur = app.ui.pages_seen_page != Some(page_key);
    let mut current_row_rendered = false;
    // A long list scrolls in its own area, so the layers keep their room below it.
    let max_h = pages_list_height(app.ui.pages_height, ui.available_height());
    let mut moved = egui::ScrollArea::vertical().id_salt("pages_list").max_height(max_h).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = row_spacing_y;
        for (k, (id, name, divider)) in pages.iter().cloned().enumerate() {
            if filtering && (divider || !name.to_lowercase().contains(&filter)) {
                continue;
            }
            let sense = if filtering { Sense::click() } else { Sense::click_and_drag() };
            let (r, resp) = ui.allocate_exact_size(vec2(w, 32.0), sense);
            if dev && resp.drag_started() {
                crate::menus::dev_mode_refuses(app, "page.move");
            }
            if id == cur {
                current_row_rendered = true;
                if scroll_to_cur {
                    ui.scroll_to_rect(r, None);
                }
            }
            if !filtering && !dev {
                reorder.row_by(&resp, k, r, || if divider { tr("Divider").to_string() } else { name.clone() });
            }
            a11y::list_item(&resp, if divider { tr("Divider") } else { &name }, id == cur);
            let r = r.shrink2(vec2(8.0, 0.0));
            a11y::ring_around(ui, r, &resp);
            let renaming = app.ui.rename_page.as_ref().is_some_and(|(i, _)| *i == id);
            if divider && !renaming {
                // A divider is a line between pages: it opens nothing and takes no layers.
                ui.painter().line_segment([pos2(r.min.x + 10.0, r.center().y), pos2(r.max.x - 10.0, r.center().y)], Stroke::new(1.0, t.border));
            } else if resp.hovered() || id == cur {
                ui.painter().rect_filled(r, CornerRadius::same(5), t.hover);
            }
            if dragging.is_some()
                && id != cur
                && !divider
                // The gap between rows counts too.
                && pointer.is_some_and(|p| resp.interact_rect.expand2(vec2(0.0, 3.0)).contains(p))
            {
                ui.painter().rect_stroke(
                    r,
                    CornerRadius::same(5),
                    Stroke::new(2.0, crate::theme::accent_over(&t, t.panel)),
                    egui::StrokeKind::Inside,
                );
                if ui.input(|i| i.pointer.any_released()) {
                    move_to = Some((id, name.clone()));
                }
            }
            if renaming {
                let tr = Rect::from_min_max(pos2(r.min.x + 8.0, r.min.y + 4.0), pos2(r.max.x - 4.0, r.max.y - 4.0));
                let tr = crate::widgets::flip_rect(rtl, r, tr);
                let start = ui.data_mut(|d| d.remove_temp::<bool>(page_rename_start_id())).unwrap_or(false);
                let font = if id == cur { semibold(11.0) } else { regular(11.0) };
                let (out, open) = crate::widgets::rename_field(ui, Id::unique(("pagename", id)), &name, tr, font, start);
                if let Some(new) = out {
                    rename_done = Some((id, new));
                } else if !open {
                    // Cancelled, or committed unchanged: the row goes back to its name, or the idle
                    // field would catch the next click and a click wouldn't open this page.
                    app.ui.rename_page = None;
                }
            } else if !divider {
                let font = if id == cur { semibold(11.0) } else { regular(11.0) };
                let at = pos2(crate::widgets::flip_x(rtl, r, r.min.x + 10.0), r.center().y);
                crate::bidi::paint_name_from(ui.painter(), at, rtl, &name, font, t.text, r.width() - 14.0);
            }
            if resp.clicked() && !divider {
                select = Some(id);
                app.ui.pages_focus = Some(uid);
                app.ui.layers_focus = false;
            }
            if resp.double_clicked() && !crate::menus::dev_mode_refuses(app, "page.rename") {
                app.ui.rename_page = Some((id, name.clone()));
                // The field takes the focus next frame, once it's drawn: focusing it now would put a
                // node that isn't there yet in the screen reader tree, which AccessKit aborts on.
                ui.data_mut(|d| d.insert_temp(page_rename_start_id(), true));
            }
            crate::right::context_popup(&resp).show(|ui| {
                if crate::right::menu_item(ui, tr("Rename page"), "") {
                    if !crate::menus::dev_mode_refuses(app, "page.rename") {
                        app.ui.rename_page = Some((id, name.clone()));
                        ui.data_mut(|d| d.insert_temp(page_rename_start_id(), true));
                    }
                    ui.close();
                }
                if crate::right::menu_item(ui, tr("Duplicate page"), "") {
                    if !crate::menus::dev_mode_refuses(app, "page.duplicate") {
                        app.run("page.duplicate", json!({"id": id}));
                    }
                    ui.close();
                }
                // Copy link to page (#2379); a divider can't be linked.
                if !divider && crate::right::menu_item(ui, tr("Copy link to page"), "") {
                    crate::menus::copy_link(app, id);
                    ui.close();
                }
                // The page the file opens on, for everyone (#1817); a divider can't be one.
                if !divider && crate::right::menu_item(ui, tr("Set as opening page"), "") {
                    if !crate::menus::dev_mode_refuses(app, "page.setOpening") {
                        app.run("page.setOpening", json!({"id": id}));
                    }
                    ui.close();
                }
                // Its components are offered as stickers on boards that use this file as a
                // library.
                let stickers = app.session.doc().is_ok_and(|d| d.libraries.stickers.pages.contains(&id));
                if !divider && crate::right::menu_check(ui, stickers, tr("Offer as board stickers"), "") {
                    if !crate::menus::dev_mode_refuses(app, "library.setStickers") {
                        app.run("library.setStickers", json!({"pages": [id], "stickers": !stickers}));
                    }
                    ui.close();
                }
                if crate::right::menu_item(ui, tr("Delete page"), "") {
                    if !crate::menus::dev_mode_refuses(app, "page.delete") {
                        delete_page(app, id);
                    }
                    ui.close();
                }
            });
        }
        reorder.finish(ui)
    });
    if current_row_rendered {
        app.ui.pages_seen_page = Some(page_key);
    }
    // A drop outside the list's visible area (and the row gap at its edges) isn't on a page row,
    // even one scrolled out of view.
    if !ui.input(|i| i.pointer.latest_pos()).is_some_and(|p| moved.inner_rect.expand2(vec2(0.0, 3.0)).contains(p)) {
        moved.inner = None;
        move_to = None;
    }
    if let Some((from, to)) = moved.inner
        && let Some((id, ..)) = pages.get(from)
        && !crate::menus::dev_mode_refuses(app, "page.move")
    {
        app.run("page.move", json!({"id": id, "index": to}));
    }
    if let Some((id, new)) = rename_done {
        app.ui.rename_page = None;
        app.run("page.rename", json!({"id": id, "name": new}));
    }
    if let Some((page, name)) = move_to
        && !crate::menus::dev_mode_refuses(app, "object.moveToPage")
    {
        let ids = dragged_layers(dragging, &sel);
        if app.run("object.moveToPage", json!({"ids": ids, "page": page})).is_some() {
            app.toast(trf("Moved to {name}", &[("name", &name)]));
        }
    }
    if let Some(p) = select
        && p != cur
    {
        app.run("page.select", json!({"id": p}));
    }
    // `inner_rect` is the room the list was given; a short list shrinks to its rows.
    pages_edge(app, ui, moved.inner_rect.height().min(moved.content_size.y));
}

/// The Pages list has the keyboard: a page row (or the add-page button) of the open file was
/// clicked last, and the list is still on screen.
pub(crate) fn pages_have_keyboard(app: &FigApp) -> bool {
    let Ok(ds) = app.session.ds() else { return false };
    app.ui.pages_focus == Some(ds.uid) && app.ui.pages_open && !app.ui.left_collapsed && !ds.view.ui_hidden && app.ui.left_tab == LeftTab::File
}

/// Delete `page` (no confirmation: Undo brings it back) and say so.
pub(crate) fn delete_page(app: &mut FigApp, page: NodeId) {
    if app.run("page.delete", json!({"id": page})).is_some() {
        app.toast(tr("Page deleted"));
    }
}

/// Vertical chrome between the Pages list and the Layers list: the padded `pages_edge` divider band
/// (`SECTION_PAD_BOTTOM + 4 + 1 + SECTION_PAD`), the `Layers` header (`SECTION_HEADER_H`), and the
/// `4 pt` gap before the first layer row.
pub(crate) const PAGES_TO_LAYERS_CHROME: f32 =
    crate::widgets::SECTION_PAD_BOTTOM + 4.0 + 1.0 + crate::widgets::SECTION_PAD + crate::widgets::SECTION_HEADER_H + 4.0;

/// The pages list's height in a panel with `avail` below the Pages header: the height asked for
/// (by default 40% of it), at least three rows, and leaving the layers their header and three rows.
pub(crate) fn pages_list_height(asked: Option<f32>, avail: f32) -> f32 {
    let least = 3.0 * ROW;
    let most = (avail - PAGES_TO_LAYERS_CHROME - 3.0 * ROW).max(least);
    asked.filter(|h| h.is_finite()).unwrap_or(avail * 0.4).clamp(least, most)
}

/// The line between the pages and the layers: dragging it sizes the pages list (`shown`: its
/// height now), a double-click puts back the default. The main window keeps it in the preferences.
fn pages_edge(app: &mut FigApp, ui: &mut Ui, shown: f32) {
    let t = Tokens::get(ui.ctx());
    let w = ui.available_width();
    // Page rows fill their full 32pt height with no vertical inset, so match the 16pt optical bottom
    // margin directly (right-panel 36pt rows have 4pt inset + 12pt SECTION_PAD_BOTTOM = 16pt).
    let above = crate::widgets::SECTION_PAD_BOTTOM + 4.0;
    let below = crate::widgets::SECTION_PAD;
    let (band, _) = ui.allocate_exact_size(vec2(w, above + 1.0 + below), Sense::hover());
    let line = Rect::from_min_size(pos2(band.min.x, band.min.y + above), vec2(w, 1.0));
    let grab = ui.style().interaction.resize_grab_radius_side;
    let id = Id::unique("pages_edge");
    // Not focusable, like the side panels' edges: Tab/F6 must not stop on an unnamed drag handle.
    let resp = ui.interact(line.expand2(vec2(0.0, grab)), id, Sense::CLICK | Sense::DRAG);
    let active = resp.hovered() || resp.dragged();
    if active {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
    }
    let (width, colour) = if active { (2.0, crate::theme::accent_over(&t, t.panel)) } else { (1.0, t.border) };
    ui.painter().line_segment([line.left_center(), line.right_center()], Stroke::new(width, colour));
    let asked = if resp.double_clicked() {
        Some(None)
    } else if resp.dragged() {
        // The edge stays under the pointer where it was grabbed.
        if resp.drag_started() {
            ui.data_mut(|d| d.insert_temp(id, shown));
        }
        let from: f32 = ui.data(|d| d.get_temp(id)).unwrap_or(shown);
        let moved = ui.input(|i| Some(i.pointer.latest_pos()?.y - i.pointer.press_origin()?.y)).unwrap_or(0.0);
        Some(Some(from + moved))
    } else {
        None
    };
    if let Some(h) = asked
        && h != app.ui.pages_height
    {
        app.ui.pages_height = h;
        if app.windows.current == 0 {
            app.session.prefs.pages_height = h;
            app.panels_unsaved = true;
        }
    }
}

/// A page rename just asked for by a double click: its field takes the focus when drawn (temp data).
fn page_rename_start_id() -> Id {
    Id::unique("page_rename_start")
}

/// The layer row being dragged in the panel (temp data).
fn layer_drag_id() -> Id {
    Id::unique("layer_drag")
}

/// A press on a row's eye or padlock dragged across other rows: every row passed gets the state the
/// first one switched to, in one step on release (temp data).
#[derive(Clone)]
struct Sweep {
    lock: bool,
    /// Hidden for the eye, locked for the padlock.
    on: bool,
    ids: Vec<NodeId>,
}

/// Stable egui id for the eye/padlock sweep state.
fn sweep_id() -> Id {
    Id::unique("layer_toggle_sweep")
}

/// What a drag of row `dragging` moves: the selection when the row is in it, else the row.
fn dragged_layers(dragging: Option<NodeId>, sel: &[NodeId]) -> Vec<NodeId> {
    match dragging {
        Some(dg) if sel.contains(&dg) => sel.to_vec(),
        Some(dg) => vec![dg],
        None => Vec::new(),
    }
}

#[derive(Clone)]
pub(crate) struct Row {
    pub(crate) id: NodeId,
    depth: usize,
    has_kids: bool,
    /// Not shown on the canvas because of an ancestor (hidden, or a section hiding its contents).
    dimmed: bool,
    /// Locked because an ancestor is.
    locked_above: bool,
}

/// The layer rows of the last frame and what they were built from, so a frame where neither the
/// document, the page, the expanded set nor the filter changed doesn't walk the tree again.
#[derive(Clone, Default)]
struct RowCache {
    doc: Option<Arc<Document>>,
    page: Option<NodeId>,
    expanded: u64,
    filter: String,
    rows: Arc<Vec<Row>>,
    /// The width the widest row needs to show its whole name ([`widest_row`]).
    width: f32,
}

fn hash_expanded(expanded: &BTreeSet<NodeId>) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    expanded.hash(&mut h);
    h.finish()
}

/// The rows to list: the expanded tree, or the layers matching `filter` (lowercase).
pub(crate) fn rows_for(ui: &Ui, doc: &Arc<Document>, page: NodeId, expanded: &BTreeSet<NodeId>, filter: &str) -> Arc<Vec<Row>> {
    let ex = if filter.is_empty() { hash_expanded(expanded) } else { 0 };
    let id = Id::unique("layer_rows");
    let fresh = ui
        .data(|d| d.get_temp::<RowCache>(id))
        .filter(|c| c.doc.as_ref().is_some_and(|d| Arc::ptr_eq(d, doc)) && c.page == Some(page) && c.expanded == ex && c.filter == filter);
    if let Some(c) = fresh {
        return c.rows;
    }
    let rows = Arc::new(listed_rows(doc, page, expanded, filter));
    // Outside the context's data lock: laying out the names takes the context too.
    let width = widest_row(ui, doc, &rows);
    ui.data_mut(|d| {
        d.insert_temp(id, RowCache { doc: Some(doc.clone()), page: Some(page), expanded: ex, filter: filter.to_string(), rows: rows.clone(), width })
    });
    rows
}

/// The width the rows [`rows_for`] last listed need to show their names in full, from the
/// panel's left edge (0 before any were listed).
pub(crate) fn list_width(ui: &Ui) -> f32 {
    ui.data(|d| d.get_temp::<RowCache>(Id::unique("layer_rows"))).map_or(0.0, |c| c.width)
}

/// A name's room on a row stops growing here: a name of thousands of characters (#1650) elides
/// past it instead of making the list that wide. 400 pt still holds a long variant name
/// (`Size=small, Type=primary, State=default, Icon=leading, Width=full`) in full.
pub(crate) const NAME_ROOM: f32 = 400.0;

/// A row's name: the layer's, or its kind's label when it has none.
fn row_name(n: &figcraft_doc::Node) -> &str {
    if n.name.is_empty() { tr(n.kind.label()) } else { &n.name }
}

/// The width the widest of `rows` needs to show its whole name, from the panel's left edge: the
/// row's margins, its indent, the disclosure triangle and icon, the name in its font (up to
/// [`NAME_ROOM`]) and the eye and padlock's room. The list is made this wide, so it scrolls
/// sideways when a name doesn't fit the panel (#1904). A name's bytes at the widest glyph bound
/// its width, and the rows are laid out in descending order of that bound until the bound falls
/// under the widest found, so no name that could be the widest is skipped: a list with one long
/// name lays out a handful, a list of names all alike lays them all out, through egui's galley
/// cache. A name is laid out as it is painted: on one line, cut at [`NAME_ROOM`].
fn widest_row(ui: &Ui, doc: &Document, rows: &[Row]) -> f32 {
    // What sits left of the name (the row's margin, the indent's start, the triangle and icon)
    // and right of it (the eye and padlock, the margin): see the row loop in `layers`.
    const AROUND: f32 = 8.0 + 4.0 + 36.0 + 56.0 + 8.0;
    // No glyph of the layer font is wider than this: a name's byte count bounds its width.
    const GLYPH: f32 = 12.0;
    let indent = |r: &Row| r.depth as f32 * 16.0;
    let mut bounds: Vec<(f32, usize)> =
        rows.iter().enumerate().filter_map(|(i, r)| doc.node(r.id).map(|n| (indent(r) + row_name(n).len() as f32 * GLYPH, i))).collect();
    bounds.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut widest = 0.0f32;
    for (bound, i) in bounds {
        if bound <= widest {
            break;
        }
        let Some((r, n)) = rows.get(i).and_then(|r| doc.node(r.id).map(|n| (r, n))) else { continue };
        let w = crate::bidi::name_galley(ui.painter(), row_name(n), compact_label_font(), Color32::WHITE, NAME_ROOM).size().x;
        widest = widest.max(indent(r) + w);
    }
    widest + AROUND
}

/// The rows to list, uncached: the expanded tree, or the layers matching `filter` (lowercase).
fn listed_rows(doc: &Document, page: NodeId, expanded: &BTreeSet<NodeId>, filter: &str) -> Vec<Row> {
    let mut rows = Vec::new();
    if filter.is_empty() {
        collect(doc, page, 0, false, false, expanded, &mut rows);
    } else {
        matching(doc, page, filter, &mut rows);
    }
    rows
}

/// Whether the children of `n` don't show on the canvas (given whether `n` itself doesn't).
fn hides_children(n: &figcraft_doc::Node, dimmed: bool) -> bool {
    dimmed || !n.visible || n.hides_contents()
}

fn auto_layout_flow(n: &figcraft_doc::Node) -> bool {
    n.layout.is_some()
}

/// Whether `id` is placed by its auto-layout parent (visible and not ignoring auto layout).
fn is_flow_child(doc: &Document, id: NodeId) -> bool {
    doc.node(id).is_some_and(|n| n.visible && !n.child_layout.absolute)
}

/// Whether `id` has an explicit grid cell anchor (`gridColumn` or `gridRow`).
fn is_grid_anchored(doc: &Document, id: NodeId) -> bool {
    doc.node(id).is_some_and(|n| n.child_layout.grid_column.is_some() || n.child_layout.grid_row.is_some())
}

/// Follow grid reading order by resolved cells, keeping non-flow children in their stored slots.
fn grid_panel_order(doc: &Document, al: &figcraft_doc::AutoLayout, children: &[NodeId]) -> Vec<NodeId> {
    let flow: Vec<NodeId> = children.iter().copied().filter(|&c| is_flow_child(doc, c)).collect();
    let (mut cells, _) = figcraft_layout::grid_place(doc, al, &flow);
    cells.sort_by_key(|c| (c.row, c.column));
    let mut ordered = cells.into_iter().map(|c| c.id);
    children.iter().map(|&id| if is_flow_child(doc, id) { ordered.next().unwrap_or(id) } else { id }).collect()
}

/// Follow auto-layout flow order (vertical, horizontal, or grid reading order by resolved cells,
/// keeping non-flow children in their slots); elsewhere start at the top of the stacking order.
fn panel_children(doc: &Document, n: &figcraft_doc::Node) -> Vec<NodeId> {
    match &n.layout {
        Some(al) if al.mode == figcraft_doc::LayoutMode::Grid => grid_panel_order(doc, al, &n.children),
        Some(_) => n.children.clone(),
        None => n.children.iter().rev().copied().collect(),
    }
}

fn collect(doc: &Document, id: NodeId, depth: usize, dimmed: bool, locked: bool, expanded: &BTreeSet<NodeId>, out: &mut Vec<Row>) {
    let Some(n) = doc.node(id) else { return };
    let dim_kids = !n.is_page() && hides_children(n, dimmed);
    let lock_kids = locked || n.locked;
    for c in panel_children(doc, n) {
        let Some(cn) = doc.node(c) else { continue };
        let has_kids = !cn.children.is_empty() || matches!(cn.kind, NodeKind::BooleanOp { .. });
        out.push(Row { id: c, depth, has_kids, dimmed: dim_kids, locked_above: lock_kids });
        if expanded.contains(&c) && depth < 64 {
            collect(doc, c, depth + 1, dim_kids, lock_kids, expanded, out);
        }
    }
}

/// Layers whose name contains `q` (lowercase), in panel order as a flat list.
fn matching(doc: &Document, id: NodeId, q: &str, out: &mut Vec<Row>) {
    let Some(n) = doc.node(id) else { return };
    for c in panel_children(doc, n) {
        let Some(cn) = doc.node(c) else { continue };
        let name = if cn.name.is_empty() { cn.kind.label() } else { cn.name.as_str() };
        if name.to_lowercase().contains(q) {
            let above: Vec<&figcraft_doc::Node> = doc.ancestors(c).iter().filter_map(|a| doc.node(*a)).filter(|a| !a.is_page()).collect();
            let dimmed = above.iter().any(|a| hides_children(a, false));
            out.push(Row { id: c, depth: 0, has_kids: false, dimmed, locked_above: above.iter().any(|a| a.locked) });
        }
        if out.len() < 5000 {
            matching(doc, c, q, out);
        }
    }
}

/// The range anchor while it is still part of the selection: selected itself, or covered by a
/// selected frame (a range across parents selects the frame and not its children).
fn live_anchor(app: &FigApp, sel: &[NodeId]) -> Option<NodeId> {
    let a = app.ui.layer_anchor?;
    let covered = || app.session.ds().is_ok_and(|ds| ds.doc.ancestors(a).iter().any(|p| sel.contains(p)));
    (sel.contains(&a) || covered()).then_some(a)
}

/// Arrow keys while the layers panel has the keyboard: Up/Down select the row above or below
/// (Shift extends the range from the anchor), Left collapses a row or goes to its parent, Right
/// expands a row or goes to its first child. Returns whether the key was used.
pub(crate) fn key_nav(app: &mut FigApp, key: egui::Key, shift: bool) -> bool {
    use egui::Key;
    if !matches!(key, Key::ArrowUp | Key::ArrowDown | Key::ArrowLeft | Key::ArrowRight) {
        return false;
    }
    let Ok(ds) = app.session.ds() else { return false };
    let (doc, page, sel) = (ds.doc.clone(), ds.page, ds.selection.clone());
    // The rows as listed: the expanded tree, or the search results.
    let filter = app.ui.layer_filter.trim().to_lowercase();
    let rows = listed_rows(&doc, page, &app.ui.expanded, &filter);
    let select = |app: &mut FigApp, ids: Vec<NodeId>, anchor: NodeId| {
        app.ui.layer_anchor = Some(anchor);
        app.run("select.set", json!({"ids": ids}));
    };
    let Some((i, row)) = sel.last().and_then(|c| rows.iter().enumerate().find(|(_, r)| r.id == *c)) else {
        // Nothing listed is selected: Down starts at the top, Up at the bottom.
        let first = if key == Key::ArrowUp { rows.last() } else { rows.first() };
        if let Some(r) = first.filter(|_| matches!(key, Key::ArrowUp | Key::ArrowDown)) {
            select(app, vec![r.id], r.id);
        }
        return true;
    };
    let (cur, depth, has_kids) = (row.id, row.depth, row.has_kids);
    match key {
        Key::ArrowUp | Key::ArrowDown => {
            let j = if key == Key::ArrowUp { i.checked_sub(1) } else { Some(i + 1).filter(|j| *j < rows.len()) };
            let Some((j, next)) = j.and_then(|j| rows.get(j).map(|r| (j, r.id))) else { return true };
            if shift {
                // The rows from the anchor to the new one, with the moving end last.
                let anchor = live_anchor(app, &sel).unwrap_or(cur);
                let a = rows.iter().position(|r| r.id == anchor).unwrap_or(i);
                let ids: Vec<NodeId> = if a <= j {
                    rows.get(a..=j).unwrap_or_default().iter().map(|r| r.id).collect()
                } else {
                    rows.get(j..=a).unwrap_or_default().iter().rev().map(|r| r.id).collect()
                };
                select(app, ids, anchor);
            } else {
                select(app, vec![next], next);
            }
        }
        Key::ArrowLeft => {
            if has_kids && filter.is_empty() && app.ui.expanded.contains(&cur) {
                app.ui.expanded.remove(&cur);
            } else if let Some(p) = doc.node(cur).and_then(|n| n.parent).filter(|p| *p != page) {
                select(app, vec![p], p);
            }
        }
        _ => {
            if has_kids && filter.is_empty() {
                if !app.ui.expanded.contains(&cur) {
                    app.ui.expanded.insert(cur);
                } else if let Some(c) = rows.get(i + 1).filter(|r| r.depth == depth + 1).map(|r| r.id) {
                    select(app, vec![c], c);
                }
            }
        }
    }
    true
}

/// A layer being renamed in the layers panel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rename {
    pub id: NodeId,
    /// The rename just started: its field takes the keyboard (and its row scrolls into view) the
    /// next time the panel draws.
    pub start: bool,
}

/// Start renaming a layer in the layers panel (Cmd/Ctrl+R): the topmost listed of `ids`, which
/// becomes the selection. Shows the panel and opens the rows above the layer.
pub(crate) fn start_rename(app: &mut FigApp, ids: &[NodeId]) {
    let Ok(ds) = app.session.ds() else { return };
    let (doc, page) = (ds.doc.clone(), ds.page);
    for a in ids.iter().flat_map(|i| doc.ancestors(*i)).filter(|a| *a != page) {
        app.ui.expanded.insert(a);
    }
    let rows = listed_rows(&doc, page, &app.ui.expanded, &app.ui.layer_filter.trim().to_lowercase());
    let Some(id) = rows.iter().map(|r| r.id).find(|r| ids.contains(r)) else { return };
    app.ui.left_tab = LeftTab::File;
    app.ui.open_left_panel();
    rename_layer(app, id);
}

/// Collapse layers: every row closes except those leading to the selection.
pub(crate) fn collapse_all(app: &mut FigApp) {
    app.ui.expanded.clear();
    let Ok(ds) = app.session.ds() else { return };
    app.ui.expanded.extend(ds.selection.iter().flat_map(|s| ds.doc.ancestors(*s)).filter(|a| *a != ds.page));
}

/// Rename `id` in its row, selected.
fn rename_layer(app: &mut FigApp, id: NodeId) {
    app.ui.rename = Some(Rename { id, start: true });
    if app.session.selection() != [id] {
        app.run("select.set", json!({"ids": [id]}));
    }
    app.ui.layer_anchor = Some(id);
    // The rename scrolls its row into view itself.
    app.ui.layers_seen_sel = app.session.selection();
}

/// Stable egui id for a layer row's rename field.
fn rename_id(id: NodeId) -> Id {
    Id::unique(("rename", id))
}

/// Left edge of a row's contents (disclosure triangle) in the row's inner rect `rr`.
fn row_x0(rr: Rect, depth: usize) -> f32 {
    rr.min.x + 4.0 + depth as f32 * 16.0
}

/// The name field of the row being renamed (row rect `r`): the new name once committed. The
/// rename ends when the field lets go of the keyboard.
fn rename_field(app: &mut FigApp, ui: &mut Ui, id: NodeId, depth: usize, name: &str, r: Rect) -> Option<String> {
    let rr = r.shrink2(vec2(8.0, 0.0));
    let rect = Rect::from_min_max(pos2(row_x0(rr, depth) + 32.0, r.min.y + 4.0), pos2(rr.max.x - 4.0, r.max.y - 4.0));
    let rect = crate::widgets::flip_rect(crate::widgets::rtl(ui), rr, rect);
    let start = app.ui.rename.is_some_and(|x| x.start);
    let (out, open) = crate::widgets::rename_field(ui, rename_id(id), name, rect, compact_label_font(), start);
    // Tab and Shift+Tab are the rename's own: they go on to the next and previous rows' names. The
    // filter holds from the pass the field takes the keyboard, which `TextEdit::lock_focus` doesn't.
    let editor = rename_id(id).with("te");
    let keeps = egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: false };
    ui.memory_mut(|m| {
        if m.has_focus(editor) {
            m.request_focus_with_filter(editor, keeps);
        }
    });
    app.ui.rename = open.then_some(Rename { id, start: false });
    out
}

/// Expand or collapse `id` and everything inside it (Alt-click on a disclosure triangle).
fn set_expanded_deep(doc: &Document, id: NodeId, open: bool, expanded: &mut BTreeSet<NodeId>) {
    let mut stack = vec![id];
    while let Some(n) = stack.pop() {
        if open {
            expanded.insert(n);
        } else {
            expanded.remove(&n);
        }
        if let Some(node) = doc.node(n) {
            stack.extend(node.children.iter().copied());
        }
    }
}

/// The search row under the Pages or Layers header: a live filter `text`, taking the keyboard when
/// `focus` (just opened). Escape in it clears it and closes the row (`open`), and goes no further
/// (the canvas keeps its selection).
fn search_field(ui: &mut Ui, w: f32, id: Id, hint: &str, text: &mut String, open: &mut bool, focus: bool) {
    let (fr, _) = ui.allocate_exact_size(vec2(w, 32.0), Sense::hover());
    let field = Rect::from_min_max(pos2(fr.min.x + 12.0, fr.min.y + 2.0), pos2(fr.max.x - 12.0, fr.max.y - 6.0));
    let r = crate::widgets::search_box(ui, field, id, text, hint);
    // After the field: the click that opened it ends elsewhere, which would take the focus back.
    if focus {
        r.request_focus();
    }
    if (r.has_focus() || r.lost_focus()) && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        *open = false;
        text.clear();
    }
}

/// Dragging near the list's top or bottom edge scrolls it, faster closer to the edge.
pub(crate) fn drag_autoscroll(ui: &mut Ui, dragging: bool) {
    if dragging && let Some(p) = ui.input(|i| i.pointer.hover_pos()) {
        const EDGE: f32 = 28.0;
        let view = ui.clip_rect();
        let dy = if p.y < view.min.y + EDGE {
            (view.min.y + EDGE - p.y).min(EDGE)
        } else if p.y > view.max.y - EDGE {
            -(p.y - (view.max.y - EDGE)).min(EDGE)
        } else {
            0.0
        };
        if dy != 0.0 && view.x_range().contains(p.x) {
            ui.scroll_with_delta(vec2(0.0, dy * 0.5));
            ui.ctx().request_repaint();
        }
    }
}

/// Whether a layer is a component, a variant set or an instance: its rows take the component tint.
fn is_component(kind: &NodeKind) -> bool {
    matches!(kind, NodeKind::Component { .. } | NodeKind::ComponentSet { .. } | NodeKind::Instance { .. })
}

/// A row's icon or name colour: the theme's component tint when shown (it reads at AA on the
/// panel and on the selected row, where the canvas purple doesn't, #1903), else `normal` or, when
/// hidden, `faded` (halving the tint's alpha would drop it to about 2.2:1, under the 3:1 floor
/// for dim text).
fn row_color(t: &Tokens, component: bool, shown: bool, normal: Color32, faded: Color32) -> Color32 {
    if !shown {
        faded
    } else if component {
        t.component
    } else {
        normal
    }
}

/// The pointer `p` over row `rects` = [row's slot, padded row]: the drop zone it shows (-1 above,
/// 0 into, 1 below), whether holding there should open the collapsed row, and whether the button
/// was released.
fn drop_zone(ui: &mut Ui, p: egui::Pos2, rects: [Rect; 2], x0: f32, id: NodeId, collapsed: bool, n: &figcraft_doc::Node) -> (i8, bool, bool) {
    let [r, rr] = rects;
    let mut open = false;
    let rel = (p.y - r.min.y) / r.height();
    let into = n.kind.is_container() && !matches!(n.kind, NodeKind::Instance { .. }) && (0.25..0.75).contains(&rel);
    let zone: i8 = if into {
        0
    } else if rel < 0.5 {
        -1
    } else {
        1
    };
    // Mid-gap, where the rows' slots meet; the first and last rows' line stays in the list's view.
    let clip = ui.clip_rect();
    let y = match zone {
        -1 => r.min.y,
        1 => r.max.y,
        _ => r.center().y,
    }
    .clamp(clip.min.y + 1.0, (clip.max.y - 1.0).max(clip.min.y + 1.0));
    if zone == 0 {
        ui.painter().rect_stroke(
            rr,
            CornerRadius::same(5),
            Stroke::new(2.0, {
                let t = Tokens::get(ui.ctx());
                crate::theme::accent_over(&t, t.panel)
            }),
            egui::StrokeKind::Inside,
        );
        // Holding over a collapsed group or frame opens it, to drop deeper inside.
        if collapsed {
            open = hold_opens(ui, id);
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
        }
    } else {
        // From the row's indent to its end: mirrored, from its end on the left to the indent.
        let (a, b) = if crate::widgets::rtl(ui) { (rr.min.x, crate::widgets::flip_x(true, rr, x0)) } else { (x0, rr.max.x) };
        crate::widgets::insertion_line(ui.painter(), a, b, y);
    }
    (zone, open, ui.input(|i| i.pointer.any_released()))
}

/// True once the pointer has stayed over row `id` for 0.6 s (the timer then restarts).
fn hold_opens(ui: &mut Ui, id: NodeId) -> bool {
    let hold_id = Id::unique("layer_drag_hold");
    let now = ui.input(|i| i.time);
    match ui.data(|d| d.get_temp::<(NodeId, f64)>(hold_id)) {
        Some((held, since)) if held == id => {
            if now - since > 0.6 {
                ui.data_mut(|d| d.remove::<(NodeId, f64)>(hold_id));
                return true;
            }
        }
        _ => {
            ui.data_mut(|d| d.insert_temp(hold_id, (id, now)));
        }
    }
    false
}

/// Applies a finished sweep across the eyes or padlocks, or keeps it going while the button is down.
fn finish_sweep(app: &mut FigApp, ui: &mut Ui, sw: Sweep) {
    let (released, down) = ui.input(|i| (i.pointer.any_released(), i.pointer.primary_down()));
    if released {
        let (cmd, key) = if sw.lock { ("object.toggleLock", "locked") } else { ("object.toggleVisible", "visible") };
        // A sweep started in the design can end after a switch to Dev Mode.
        if !crate::menus::dev_mode_refuses(app, cmd) {
            app.run(cmd, json!({"ids": sw.ids, key: if sw.lock { sw.on } else { !sw.on }}));
        }
    }
    // A sweep whose release the panel never saw (it wasn't shown) is dropped.
    if released || !down {
        ui.data_mut(|d| d.remove::<Sweep>(sweep_id()));
    } else {
        ui.data_mut(|d| d.insert_temp(sweep_id(), sw));
    }
}

/// A click on row `id`: plain selects it, Shift extends from the anchor, Cmd (or Shift without an
/// anchor) toggles it.
fn select_clicked(app: &mut FigApp, rows: &[Row], sel: &[NodeId], id: NodeId, m: egui::Modifiers) {
    app.ui.layers_focus = true;
    app.ui.pages_focus = None;
    let order: Vec<NodeId> = rows.iter().map(|r| r.id).collect();
    let pos = |x: NodeId| order.iter().position(|o| *o == x);
    let live = live_anchor(app, sel);
    let anchor = live.and_then(pos);
    if m.shift
        && let (Some(ai), Some(bi)) = (anchor, pos(id))
    {
        // Shift: the visible rows from the anchor to here (added to the selection with Cmd).
        let (lo, hi) = (ai.min(bi), ai.max(bi));
        let mut s: Vec<NodeId> = if m.command { sel.to_vec() } else { vec![] };
        for x in order.get(lo..=hi).unwrap_or_default() {
            if !s.contains(x) {
                s.push(*x);
            }
        }
        // A layer under a selected ancestor is covered by it, not a member of its own.
        if let Ok(ds) = app.session.ds() {
            let all = s.clone();
            s.retain(|x| !ds.doc.ancestors(*x).iter().any(|a| all.contains(a)));
        }
        app.run("select.set", json!({"ids": s}));
    } else if m.shift || m.command {
        let mut s = sel.to_vec();
        if let Some(pos) = s.iter().position(|x| *x == id) {
            s.remove(pos);
        } else {
            s.push(id);
        }
        app.ui.layer_anchor = Some(id);
        app.run("select.set", json!({"ids": s}));
    } else {
        app.ui.layer_anchor = Some(id);
        app.run("select.set", json!({"ids": [id]}));
    }
    // A click in the panel needs no reveal scroll.
    app.ui.layers_seen_sel = app.session.selection();
    if let Ok(ds) = app.session.ds_mut()
        && ds.text_edit.is_some()
    {
        let _ = figcraft_engine::textedit::end(&mut app.session);
    }
}

/// Drops `moving` on `target` (`zone`: 0 into it, -1 above, 1 below), unless Dev Mode refuses
/// (a drag started in the design can end after a switch to it).
fn drop_layers(app: &mut FigApp, doc: &Document, rows: &[Row], moving: &[NodeId], target: NodeId, zone: i8) {
    if crate::menus::dev_mode_refuses(app, "node.reparent") {
        return;
    }
    let parent = if zone == 0 { Some(target) } else { doc.node(target).and_then(|n| n.parent) };
    let Some(parent) = parent.and_then(|id| doc.node(id)) else { return };
    let mut pending: BTreeSet<_> = moving.iter().copied().collect();
    // Keep the displayed order of the moved rows. A selection can include a layer outside
    // the current list (for example, under a collapsed row); include it after the listed rows.
    let mut ids: Vec<_> = rows.iter().map(|row| row.id).chain(moving.iter().copied()).filter(|id| pending.remove(id)).collect();
    let moved_all: BTreeSet<_> = ids.iter().copied().collect();
    ids.retain(|id| !doc.ancestors(*id).iter().any(|a| moved_all.contains(a)));
    if ids.is_empty() {
        return;
    }
    if let Some(al) = parent.layout.as_ref().filter(|al| al.mode == figcraft_doc::LayoutMode::Grid) {
        drop_grid_layers(app, doc, parent, al, &ids, target, zone);
        return;
    }
    let forward = auto_layout_flow(parent);
    let moved_set: BTreeSet<_> = ids.iter().copied().collect();
    let index = (zone != 0).then(|| {
        let idx = doc.index_in_parent(target).unwrap_or(0);
        // Above means before the target in an auto-layout flow, after it in a stack.
        let gap = if (zone < 0) != forward { idx + 1 } else { idx };
        // `index` is the final position: the dragged layers below the gap leave it.
        let below = parent.children.iter().take(gap).filter(|c| moved_set.contains(c)).count();
        gap - below
    });
    let from_grid = |id: NodeId| {
        doc.node(id)
            .and_then(|n| n.parent)
            .and_then(|pid| doc.node(pid))
            .is_some_and(|p| p.layout.as_ref().is_some_and(|al| al.mode == figcraft_doc::LayoutMode::Grid))
    };
    let clear_ids: Vec<NodeId> = ids
        .iter()
        .copied()
        .filter(|&id| doc.node(id).and_then(|n| n.parent) != Some(parent.id) && from_grid(id) && is_grid_anchored(doc, id))
        .collect();
    if !forward {
        ids.reverse();
    }
    let reparent_params = json!({"ids": ids, "parent": parent.id, "index": index});
    if clear_ids.is_empty() {
        app.run("layers.reparent", reparent_params);
    } else {
        let steps = vec![
            json!({"command": "layers.reparent", "params": reparent_params}),
            json!({"command": "node.set", "params": {"ids": clear_ids, "props": {"gridColumn": null, "gridRow": null}}}),
        ];
        app.run("command.batch", json!({"label": "Move layer into", "commands": steps}));
    }
}

/// Drops `ids` (in displayed panel order) into or within a `LayoutMode::Grid` frame, computing the
/// insertion slot from the displayed reading order and clearing any grid anchors that would prevent
/// the resolved cells from matching that reading order, in one undoable batch.
fn drop_grid_layers(
    app: &mut FigApp,
    doc: &Document,
    parent: &figcraft_doc::Node,
    al: &figcraft_doc::AutoLayout,
    ids: &[NodeId],
    target: NodeId,
    zone: i8,
) {
    let current = panel_children(doc, parent);
    let moved_set: BTreeSet<_> = ids.iter().copied().collect();
    let remaining: Vec<NodeId> = current.iter().copied().filter(|c| !moved_set.contains(c)).collect();
    let index = (zone != 0).then(|| {
        let idx = current.iter().position(|c| *c == target).unwrap_or(0);
        let gap = if zone < 0 { idx } else { idx + 1 };
        let below = current.iter().take(gap).filter(|c| moved_set.contains(c)).count();
        gap - below
    });
    let at = index.unwrap_or(remaining.len()).min(remaining.len());
    let mut desired = remaining.clone();
    desired.splice(at..at, ids.iter().copied());
    let all_within = ids.iter().all(|id| doc.node(*id).and_then(|n| n.parent) == Some(parent.id));
    if all_within && desired == current {
        return;
    }

    let current_flow: Vec<NodeId> = current.iter().copied().filter(|&id| is_flow_child(doc, id)).collect();
    let desired_flow: Vec<NodeId> = desired.iter().copied().filter(|&id| is_flow_child(doc, id)).collect();
    let flow_changed = desired_flow != current_flow;

    let mut scratch = doc.clone();
    let mut clear_ids = BTreeSet::new();
    let mut unanchor = |scratch: &mut Document, id: NodeId| {
        if is_grid_anchored(scratch, id) {
            if let Some(n) = scratch.node_mut(id) {
                n.child_layout.grid_column = None;
                n.child_layout.grid_row = None;
            }
            clear_ids.insert(id);
        }
    };
    for &id in ids {
        let from_outside = doc.node(id).and_then(|n| n.parent) != Some(parent.id);
        if from_outside || (flow_changed && is_flow_child(doc, id)) {
            unanchor(&mut scratch, id);
        }
    }
    // Prefer keeping untouched siblings in their existing stored order so mask paint runs and
    // unaffected z-order relationships stay intact when placing `ids` already yields `desired`.
    let stored_remaining: Vec<NodeId> = parent.children.iter().copied().filter(|c| !moved_set.contains(c)).collect();
    let mut stored_candidates = Vec::new();
    let mut push_candidate = |si: usize| {
        if !stored_candidates.contains(&si) {
            stored_candidates.push(si);
        }
    };
    if let Some(next_id) = remaining.get(at)
        && let Some(pos) = stored_remaining.iter().position(|c| c == next_id)
    {
        push_candidate(pos);
    }
    if let Some(prev_id) = at.checked_sub(1).and_then(|i| remaining.get(i))
        && let Some(pos) = stored_remaining.iter().position(|c| c == prev_id)
    {
        push_candidate(pos + 1);
    }
    for si in 0..=stored_remaining.len() {
        push_candidate(si);
    }
    let matches_at = |scratch: &Document, si: usize| {
        let mut candidate = stored_remaining.clone();
        candidate.splice(si..si, ids.iter().copied());
        grid_panel_order(scratch, al, &candidate) == desired
    };
    let find_keep_index = |scratch: &Document| stored_candidates.iter().copied().find(|&si| matches_at(scratch, si));

    let mut keep_index = find_keep_index(&scratch);
    if keep_index.is_none() {
        loop {
            let (cells, _) = figcraft_layout::grid_place(&scratch, al, &desired_flow);
            let conflict = cells.windows(2).find_map(|pair| {
                let (a, b) = (pair.first()?, pair.get(1)?);
                ((a.row, a.column) > (b.row, b.column)).then_some((a.id, b.id))
            });
            let Some((a, b)) = conflict else { break };
            let Some(victim) = [a, b].into_iter().find(|&id| is_grid_anchored(&scratch, id)) else { break };
            unanchor(&mut scratch, victim);
        }
        keep_index = find_keep_index(&scratch);
    }

    let mut anchor_steps = Vec::new();
    let mut masked_remaining: Option<Vec<NodeId>> = None;
    if keep_index.is_none() && stored_remaining.iter().any(|&id| doc.node(id).is_some_and(|n| n.is_mask && n.visible)) {
        // Copying panel order into paint order can move a sibling outside its mask run.
        // Retarget conflicting sibling anchors first, then pin moved (and if needed remaining)
        // flow nodes to their resolved cells so the drop lands at the requested panel order.
        let (cells, _) = figcraft_layout::grid_place(&scratch, al, &desired_flow);
        let mut anchored = BTreeSet::new();
        let mut pin = |scratch: &mut Document, clear_ids: &mut BTreeSet<NodeId>, id: NodeId, col: usize, row: usize| {
            if anchored.insert(id)
                && let Some(n) = scratch.node_mut(id)
            {
                clear_ids.remove(&id);
                n.child_layout.grid_column = Some(col as u32);
                n.child_layout.grid_row = Some(row as u32);
                let props = json!({"gridColumn": col, "gridRow": row});
                anchor_steps.push(json!({"command": "node.set", "params": {"id": id, "props": props}}));
            }
        };
        for cell in &cells {
            if !moved_set.contains(&cell.id) && clear_ids.contains(&cell.id) {
                pin(&mut scratch, &mut clear_ids, cell.id, cell.column, cell.row);
            }
        }
        let find_slot = |scratch: &Document| matches_at(scratch, at).then_some(at).or_else(|| find_keep_index(scratch));
        let mut slot = find_slot(&scratch);
        if slot.is_none() {
            for cell in &cells {
                if moved_set.contains(&cell.id) {
                    pin(&mut scratch, &mut clear_ids, cell.id, cell.column, cell.row);
                }
            }
            slot = find_slot(&scratch);
        }
        if slot.is_none() {
            for cell in &cells {
                pin(&mut scratch, &mut clear_ids, cell.id, cell.column, cell.row);
            }
            slot = find_slot(&scratch);
        }
        if let Some(si) = slot {
            keep_index = Some(si);
        } else {
            let Some((target_remaining, si)) = reposition_masked_remaining(&scratch, al, &stored_remaining, ids, at, &desired) else {
                // Never commit a drop that would land on a different row or alter untouched mask membership.
                return;
            };
            masked_remaining = Some(target_remaining);
            keep_index = Some(si);
        }
    }
    if !clear_ids.is_empty() {
        anchor_steps.push(json!({"command": "node.set", "params": {"ids": clear_ids, "props": {"gridColumn": null, "gridRow": null}}}));
    }

    let mut steps = Vec::new();
    let (reparent_index, final_stored) = if let Some(si) = keep_index {
        let base_remaining = if let Some(target_remaining) = masked_remaining {
            if stored_remaining != target_remaining {
                let mut sim = parent.children.clone();
                for (i, &cid) in target_remaining.iter().enumerate() {
                    if sim.get(i) != Some(&cid) {
                        sim.retain(|&c| c != cid);
                        let pos = i.min(sim.len());
                        sim.insert(pos, cid);
                        steps.push(json!({"command": "node.reorder", "params": {"id": cid, "index": i}}));
                    }
                }
            }
            target_remaining
        } else {
            stored_remaining
        };
        let mut s = base_remaining;
        s.splice(si..si, ids.iter().copied());
        (Some(si), s)
    } else {
        if stored_remaining != remaining {
            let mut sim = parent.children.clone();
            for (i, &cid) in remaining.iter().enumerate() {
                if sim.get(i) != Some(&cid) {
                    sim.retain(|&c| c != cid);
                    let pos = i.min(sim.len());
                    sim.insert(pos, cid);
                    steps.push(json!({"command": "node.reorder", "params": {"id": cid, "index": i}}));
                }
            }
        }
        (index, desired)
    };

    let mut needs_reparent = true;
    if steps.is_empty()
        && all_within
        && final_stored == parent.children
        && !anchor_steps.is_empty()
        && let Some(&first) = parent.children.first()
        && parent.children.len() >= 2
        && figcraft_engine::components::owning_instance(doc, parent.id).is_some()
        && figcraft_engine::components::slot_scope(doc, parent.id).is_some_and(|slot| !figcraft_engine::components::slot_edited(doc, slot))
    {
        // Unedited instance slots adopt their default content only when `children` changes.
        // Temporarily reorder and restore one sibling within this batch so the slot owns its
        // content before `node.set` changes anchors (single undo step restores inheritance).
        steps.push(json!({"command": "node.reorder", "params": {"id": first, "index": 1}}));
        steps.push(json!({"command": "node.reorder", "params": {"id": first, "index": 0}}));
        needs_reparent = false;
    }

    if steps.is_empty() && anchor_steps.is_empty() {
        app.run("layers.reparent", json!({"ids": ids, "parent": parent.id, "index": reparent_index}));
    } else {
        if needs_reparent {
            steps.push(json!({"command": "layers.reparent", "params": {"ids": ids, "parent": parent.id, "index": reparent_index}}));
        }
        steps.extend(anchor_steps);
        app.run("command.batch", json!({"label": "Move layer into", "commands": steps}));
    }
}

/// Maps each child in `children` to the visible mask governing it (`None` for masks themselves and
/// unmasked nodes; a hidden mask resets the active mask to `None`).
fn active_masks(doc: &Document, children: &[NodeId]) -> BTreeMap<NodeId, Option<NodeId>> {
    let mut out = BTreeMap::new();
    let mut cur: Option<NodeId> = None;
    for &id in children {
        if let Some(n) = doc.node(id)
            && n.is_mask
        {
            cur = n.visible.then_some(id);
            out.insert(id, None);
        } else {
            out.insert(id, cur);
        }
    }
    out
}

/// Repositions `stored_remaining` so splicing `ids` yields `desired` in `grid_panel_order` while
/// keeping every untouched sibling under its original active mask.
fn reposition_masked_remaining(
    scratch: &Document,
    al: &figcraft_doc::AutoLayout,
    stored_remaining: &[NodeId],
    ids: &[NodeId],
    at: usize,
    desired: &[NodeId],
) -> Option<(Vec<NodeId>, usize)> {
    let orig_masks = active_masks(scratch, stored_remaining);
    let ids_has_mask = ids.iter().any(|&id| scratch.node(id).is_some_and(|n| n.is_mask));
    let try_at = |si: usize, check_post_splice: bool| -> Option<(Vec<NodeId>, usize)> {
        let end = si.checked_add(ids.len())?;
        let slice = desired.get(si..end)?;
        if !ids.iter().zip(slice).all(|(&m, &d)| if is_flow_child(scratch, m) { is_flow_child(scratch, d) } else { m == d }) {
            return None;
        }
        let mut slots = Vec::with_capacity(desired.len().saturating_sub(ids.len()));
        slots.extend_from_slice(desired.get(..si)?);
        slots.extend_from_slice(desired.get(end..)?);
        let target_remaining = tile_masked_remaining(scratch, stored_remaining, &slots, &orig_masks)?;
        let mut candidate = target_remaining.clone();
        candidate.splice(si..si, ids.iter().copied());
        if grid_panel_order(scratch, al, &candidate) != desired {
            return None;
        }
        if check_post_splice {
            let post_masks = active_masks(scratch, &candidate);
            if stored_remaining.iter().any(|u| post_masks.get(u) != orig_masks.get(u)) {
                return None;
            }
        }
        Some((target_remaining, si))
    };
    let find_match = |check_post_splice: bool| {
        try_at(at, check_post_splice).or_else(|| (0..=stored_remaining.len()).filter(|&si| si != at).find_map(|si| try_at(si, check_post_splice)))
    };
    find_match(true).or_else(|| ids_has_mask.then(|| find_match(false)).flatten())
}

struct MaskGroup {
    mask: NodeId,
    mask_is_flow: bool,
    flows: Vec<NodeId>,
    nonflows: Vec<NodeId>,
    len: usize,
}

struct MaskTileCtx<'a> {
    doc: &'a Document,
    slots: &'a [NodeId],
    orig_masks: &'a BTreeMap<NodeId, Option<NodeId>>,
    unmasked_flows: Vec<NodeId>,
    groups: Vec<MaskGroup>,
    pinned: Vec<(usize, usize, usize)>,
    floating_by_len: BTreeMap<usize, Vec<usize>>,
    floating_total: usize,
    has_hidden_mask_from: Vec<bool>,
}

#[derive(Clone, Copy)]
struct MaskCursor {
    pos: usize,
    p_idx: usize,
    u_idx: usize,
    floating_used: usize,
    masked_after_prev: bool,
}

/// Arranges `stored_remaining` into `slots` (preserving flow vs non-flow slot kinds and exact
/// non-flow identities) without altering any node's governing mask in `orig_masks`.
fn tile_masked_remaining(
    doc: &Document,
    stored_remaining: &[NodeId],
    slots: &[NodeId],
    orig_masks: &BTreeMap<NodeId, Option<NodeId>>,
) -> Option<Vec<NodeId>> {
    let mut unmasked_flows = Vec::new();
    let mut groups: Vec<MaskGroup> = Vec::new();
    let mut cur_group: Option<usize> = None;
    for &id in stored_remaining {
        let n = doc.node(id)?;
        if n.is_mask {
            if n.visible {
                cur_group = Some(groups.len());
                groups.push(MaskGroup { mask: id, mask_is_flow: is_flow_child(doc, id), flows: Vec::new(), nonflows: Vec::new(), len: 1 });
            } else {
                cur_group = None;
            }
        } else if let Some(gi) = cur_group {
            if let Some(g) = groups.get_mut(gi) {
                if is_flow_child(doc, id) {
                    g.flows.push(id);
                } else {
                    g.nonflows.push(id);
                }
                g.len += 1;
            }
        } else if is_flow_child(doc, id) {
            unmasked_flows.push(id);
        }
    }

    let mut pinned = Vec::new();
    let mut floating_by_len: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (gi, g) in groups.iter().enumerate() {
        if g.mask_is_flow && g.nonflows.is_empty() {
            floating_by_len.entry(g.len).or_default().push(gi);
            continue;
        }
        let mut req_iter = (!g.mask_is_flow).then_some(g.mask).into_iter().chain(g.nonflows.iter().copied());
        let first_id = req_iter.next()?;
        let min_pos = slots.iter().position(|&s| s == first_id)?;
        let mut max_pos = min_pos;
        for req in req_iter {
            let p = slots.iter().position(|&s| s == req)?;
            if p <= max_pos {
                return None;
            }
            max_pos = p;
        }
        pinned.push((min_pos, max_pos, gi));
    }
    pinned.sort_by_key(|&(min_pos, _, _)| min_pos);
    if pinned.windows(2).any(|w| w.first().zip(w.get(1)).is_some_and(|(a, b)| a.1 >= b.0)) {
        return None;
    }

    let mut has_hidden_mask_from = vec![false; slots.len() + 1];
    for i in (0..slots.len()).rev() {
        let is_hidden = slots.get(i).and_then(|&id| doc.node(id)).is_some_and(|n| n.is_mask && !n.visible);
        let next = has_hidden_mask_from.get(i + 1).copied().unwrap_or(false);
        if let Some(cell) = has_hidden_mask_from.get_mut(i) {
            *cell = is_hidden || next;
        }
    }

    let floating_total = floating_by_len.values().map(Vec::len).sum();
    let ctx = MaskTileCtx { doc, slots, orig_masks, unmasked_flows, groups, pinned, floating_by_len, floating_total, has_hidden_mask_from };
    let mut used = vec![false; ctx.groups.len()];
    let mut out = Vec::with_capacity(slots.len());
    let mut budget = 4096;
    let start = MaskCursor { pos: 0, p_idx: 0, u_idx: 0, floating_used: 0, masked_after_prev: false };
    solve_mask_tiling(&ctx, start, &mut used, &mut out, &mut budget).then_some(out)
}

fn try_place_group(doc: &Document, g: &MaskGroup, slots: &[NodeId], pos: usize, out: &mut Vec<NodeId>) -> bool {
    let Some(end) = pos.checked_add(g.len) else { return false };
    let Some(slice) = slots.get(pos..end) else { return false };
    let Some((&first, rest)) = slice.split_first() else { return false };
    if g.mask_is_flow {
        if !is_flow_child(doc, first) {
            return false;
        }
    } else if first != g.mask {
        return false;
    }
    let saved = out.len();
    out.push(g.mask);
    let (mut fi, mut ni) = (0, 0);
    for &slot in rest {
        if is_flow_child(doc, slot) {
            let Some(&node) = g.flows.get(fi) else {
                out.truncate(saved);
                return false;
            };
            out.push(node);
            fi += 1;
        } else {
            if g.nonflows.get(ni) != Some(&slot) {
                out.truncate(saved);
                return false;
            }
            out.push(slot);
            ni += 1;
        }
    }
    if fi != g.flows.len() || ni != g.nonflows.len() {
        out.truncate(saved);
        return false;
    }
    true
}

fn unmasked_allowed_after(ctx: &MaskTileCtx<'_>, u_idx: usize, next_pos: usize) -> bool {
    u_idx >= ctx.unmasked_flows.len() || ctx.has_hidden_mask_from.get(next_pos).copied().unwrap_or(false)
}

fn try_place_mask_groups(ctx: &MaskTileCtx<'_>, cur: MaskCursor, used: &mut [bool], out: &mut Vec<NodeId>, budget: &mut usize) -> bool {
    let mut cands: Vec<(usize, bool)> = Vec::new();
    if let Some(&(min_nf_pos, _, gi)) = ctx.pinned.get(cur.p_idx)
        && let Some(g) = ctx.groups.get(gi)
        && let Some(end) = cur.pos.checked_add(g.len)
        && cur.pos <= min_nf_pos
        && end > min_nf_pos
        && unmasked_allowed_after(ctx, cur.u_idx, end)
    {
        cands.push((gi, true));
    }
    for (&len, indices) in &ctx.floating_by_len {
        let Some(end) = cur.pos.checked_add(len) else { continue };
        let Some(slice) = ctx.slots.get(cur.pos..end) else { continue };
        if !slice.iter().all(|&s| is_flow_child(ctx.doc, s)) || !unmasked_allowed_after(ctx, cur.u_idx, end) {
            continue;
        }
        if let Some(&gi) = indices.iter().find(|&&i| used.get(i) == Some(&false)) {
            cands.push((gi, false));
        }
    }
    cands.sort_unstable_by_key(|&(gi, _)| gi);

    for (gi, is_pinned) in cands {
        let Some(g) = ctx.groups.get(gi) else { continue };
        let Some(end) = cur.pos.checked_add(g.len) else { continue };
        let saved = out.len();
        let next = if is_pinned {
            if !try_place_group(ctx.doc, g, ctx.slots, cur.pos, out) {
                continue;
            }
            MaskCursor { pos: end, p_idx: cur.p_idx + 1, masked_after_prev: true, ..cur }
        } else {
            out.push(g.mask);
            out.extend_from_slice(&g.flows);
            if let Some(u) = used.get_mut(gi) {
                *u = true;
            }
            MaskCursor { pos: end, floating_used: cur.floating_used + 1, masked_after_prev: true, ..cur }
        };
        if solve_mask_tiling(ctx, next, used, out, budget) {
            return true;
        }
        if !is_pinned && let Some(u) = used.get_mut(gi) {
            *u = false;
        }
        out.truncate(saved);
    }
    false
}

fn solve_mask_tiling(ctx: &MaskTileCtx<'_>, cur: MaskCursor, used: &mut [bool], out: &mut Vec<NodeId>, budget: &mut usize) -> bool {
    if *budget == 0 {
        return false;
    }
    *budget -= 1;
    if cur.masked_after_prev && !unmasked_allowed_after(ctx, cur.u_idx, cur.pos) {
        return false;
    }
    if cur.pos == ctx.slots.len() {
        return cur.p_idx == ctx.pinned.len() && cur.u_idx == ctx.unmasked_flows.len() && cur.floating_used == ctx.floating_total;
    }
    if let Some(&(min_nf_pos, _, _)) = ctx.pinned.get(cur.p_idx)
        && cur.pos > min_nf_pos
    {
        return false;
    }
    let Some(&slot) = ctx.slots.get(cur.pos) else { return false };
    if !is_flow_child(ctx.doc, slot) {
        let Some(n) = ctx.doc.node(slot) else { return false };
        if n.is_mask && !n.visible {
            out.push(slot);
            let next = MaskCursor { pos: cur.pos + 1, masked_after_prev: false, ..cur };
            if solve_mask_tiling(ctx, next, used, out, budget) {
                return true;
            }
            out.pop();
            return false;
        }
        if n.is_mask && n.visible {
            let Some(&(_, _, gi)) = ctx.pinned.get(cur.p_idx) else { return false };
            let Some(g) = ctx.groups.get(gi) else { return false };
            let end = cur.pos + g.len;
            if g.mask != slot || !unmasked_allowed_after(ctx, cur.u_idx, end) || !try_place_group(ctx.doc, g, ctx.slots, cur.pos, out) {
                return false;
            }
            let saved = out.len() - g.len;
            let next = MaskCursor { pos: end, p_idx: cur.p_idx + 1, masked_after_prev: true, ..cur };
            if solve_mask_tiling(ctx, next, used, out, budget) {
                return true;
            }
            out.truncate(saved);
            return false;
        }
        if !cur.masked_after_prev && ctx.orig_masks.get(&slot).copied().flatten().is_none() {
            out.push(slot);
            let next = MaskCursor { pos: cur.pos + 1, masked_after_prev: false, ..cur };
            if solve_mask_tiling(ctx, next, used, out, budget) {
                return true;
            }
            out.pop();
        }
        return false;
    }

    if !cur.masked_after_prev
        && let Some(&u) = ctx.unmasked_flows.get(cur.u_idx)
    {
        out.push(u);
        let next = MaskCursor { pos: cur.pos + 1, u_idx: cur.u_idx + 1, masked_after_prev: false, ..cur };
        if solve_mask_tiling(ctx, next, used, out, budget) {
            return true;
        }
        out.pop();
    }
    try_place_mask_groups(ctx, cur, used, out, budget)
}

/// The eye and padlock's span on a row (`rr`, the row inset 8 pt from each side) wider than the view:
/// its end stops 8 pt inside the view's edge, where it is on a row as wide as the view, but never so
/// far in that the buttons cover the row's disclosure triangle, icon or name start (`name_x`,
/// unmirrored). Returns that row span (what [`eye_lock`] places them at the end of) and the
/// buttons' 48 pt: the eye and padlock are 20 pt each, 4 pt from the end and 2 pt apart.
fn row_buttons(rr: Rect, view: Rect, name_x: f32, rtl: bool) -> (Rect, Rect) {
    if rtl {
        let name_start = rr.min.x + rr.max.x - name_x;
        let end = Rect::from_min_max(pos2(rr.min.x.max((view.min.x + 8.0).min(name_start - 48.0)), rr.min.y), rr.max);
        return (end, Rect::from_x_y_ranges(end.min.x..=(end.min.x + 48.0), rr.y_range()));
    }
    let end = Rect::from_min_max(rr.min, pos2(rr.max.x.min((view.max.x - 8.0).max(name_x + 48.0)), rr.max.y));
    (end, Rect::from_x_y_ranges((end.max.x - 48.0)..=end.max.x, rr.y_range()))
}

/// Where a row's name is drawn: the view, less the eye and padlock's `buttons` while they show, so
/// a long name is clipped before them instead of drawn under them.
fn name_clip(view: Rect, buttons: Rect, buttons_shown: bool, rtl: bool) -> Rect {
    match (buttons_shown, rtl) {
        (false, _) => view,
        (true, false) => Rect::from_x_y_ranges(view.min.x..=view.max.x.min(buttons.min.x), view.y_range()),
        (true, true) => Rect::from_x_y_ranges(view.min.x.max(buttons.max.x)..=view.max.x, view.y_range()),
    }
}

/// Whether row `r`'s layer shows as hidden and as locked: what a sweep in progress sets for the rows
/// it took in, else the layer's own state. The row joins the sweep when the pointer is on it.
fn swept_state(ui: &Ui, r: Rect, row: &Row, n: &figcraft_doc::Node, sweep: &mut Option<Sweep>) -> (bool, bool) {
    // A sweep across the eyes or padlocks takes in the rows the pointer passes.
    if let Some(sw) = sweep.as_mut()
        && !sw.ids.contains(&row.id)
        // A padlock sweep leaves the children of a locked layer alone (their padlock is inert).
        && !(sw.lock && row.locked_above)
        && ui.input(|i| i.pointer.hover_pos()).is_some_and(|p| r.y_range().contains(p.y))
    {
        sw.ids.push(row.id);
    }
    let swept = |lock: bool| sweep.as_ref().filter(|sw| sw.lock == lock && sw.ids.contains(&row.id)).map(|sw| sw.on);
    (swept(false).unwrap_or(!n.visible), swept(true).unwrap_or(n.locked))
}

/// The eye and padlock of a row, shown `hidden` and `locked` ([`swept_state`]): painted when hovered
/// (`over`, false in Dev Mode) or set, and, outside Dev Mode, clickable; a drag over them starts a
/// sweep. Returns the layers whose eye / padlock was clicked.
fn eye_lock(
    ui: &mut Ui,
    t: &Tokens,
    rects: [Rect; 2],
    row: &Row,
    n: &figcraft_doc::Node,
    (hidden, locked): (bool, bool),
    over: bool,
    dev: bool,
    sweep: &mut Option<Sweep>,
) -> (Option<NodeId>, Option<NodeId>) {
    let [r, rr] = rects;
    let (mut vis, mut lock) = (None, None);
    // Lock / eye on hover (or when set); a layer in a locked one shows a faint padlock.
    // In Dev Mode they only show what is set.
    let show_lock = over || locked || row.locked_above;
    let show_eye = over || hidden;
    // At the row's end: its left in a mirrored panel.
    let fx = |x: f32| crate::widgets::flip_x(crate::widgets::rtl(ui), rr, x);
    let er = Rect::from_center_size(pos2(fx(rr.max.x - 14.0), r.center().y), vec2(20.0, 20.0));
    let lr = Rect::from_center_size(pos2(fx(rr.max.x - 36.0), r.center().y), vec2(20.0, 20.0));
    if show_eye {
        icons::paint(ui.painter(), er.shrink(3.0), if hidden { Icon::EyeOff } else { Icon::Eye }, t.icon_secondary);
    }
    if show_eye && !dev {
        let eresp = ui.interact(er, ui.scope_id().with(("eye", row.id)), Sense::click_and_drag());
        a11y::toggle(&eresp, tr("Hidden"), hidden);
        if eresp.clicked() {
            vis = Some(row.id);
        }
        if eresp.drag_started() {
            *sweep = Some(Sweep { lock: false, on: n.visible, ids: vec![row.id] });
        }
    }
    if show_lock {
        let col = if locked || !row.locked_above { t.icon_secondary } else { t.text_tertiary };
        icons::paint(ui.painter(), lr.shrink(3.0), if locked || row.locked_above { Icon::Lock } else { Icon::Unlock }, col);
    }
    if show_lock && !dev {
        // A child of a locked layer can't be locked or unlocked on its own while the parent is
        // locked (Lock and unlock layers): its padlock is inert.
        let sense = if row.locked_above { Sense::hover() } else { Sense::click_and_drag() };
        let lresp = ui.interact(lr, ui.scope_id().with(("lock", row.id)), sense);
        a11y::toggle(&lresp, tr("Locked"), locked || row.locked_above);
        if row.locked_above {
            a11y::disabled(&lresp);
        } else {
            if lresp.clicked() {
                lock = Some(row.id);
            }
            if lresp.drag_started() {
                *sweep = Some(Sweep { lock: true, on: !n.locked, ids: vec![row.id] });
            }
        }
    }
    (vis, lock)
}

/// Expands the ancestors of a selection not seen yet (once, so manual collapsing sticks); whether it was new.
fn reveal_selection(app: &mut FigApp, doc: &Document, page: NodeId, sel: &[NodeId]) -> bool {
    let reveal = sel != app.ui.layers_seen_sel;
    if reveal {
        for s in sel {
            for a in doc.ancestors(*s) {
                if a != page {
                    app.ui.expanded.insert(a);
                }
            }
        }
        app.ui.layers_seen_sel = sel.to_vec();
    }
    reveal
}

/// The outermost selected layer owning a row's continuous hierarchy highlight.
fn selection_root(doc: &Document, sel: &BTreeSet<NodeId>, id: NodeId) -> Option<NodeId> {
    if sel.is_empty() {
        return None;
    }
    doc.ancestors(id).into_iter().rev().find(|a| sel.contains(a)).or_else(|| sel.contains(&id).then_some(id))
}

fn hierarchy_bg(roots: &[Option<NodeId>], i: usize, mut rr: Rect, gap: f32) -> Option<(Rect, CornerRadius)> {
    let root = roots.get(i).copied().flatten()?;
    let joins = |neighbor: &Option<NodeId>| *neighbor == Some(root);
    let above = i.checked_sub(1).and_then(|j| roots.get(j)).is_some_and(joins);
    let below = roots.get(i + 1).is_some_and(joins);
    if below {
        rr.max.y += gap;
    }
    let top = if above { 0 } else { 5 };
    let bottom = if below { 0 } else { 5 };
    Some((rr, CornerRadius { nw: top, ne: top, sw: bottom, se: bottom }))
}

/// A row's background: selected, inside a selected layer, or outlined when hovered.
/// `state` is [selected, in_selected, component]: a selected component's row takes the component
/// tint, not the plain selection's green; the rows inside it are tinted by the caller (#1903).
fn paint_row_bg(ui: &Ui, t: &Tokens, rr: Rect, state: [bool; 3], hovered: bool) {
    let [selected, in_selected, is_comp] = state;
    if selected {
        ui.painter().rect_filled(rr, CornerRadius::same(5), if is_comp { t.component_row } else { t.selected_row });
    } else if !in_selected && hovered {
        ui.painter().rect_stroke(
            rr,
            CornerRadius::same(5),
            Stroke::new(1.0, if is_comp { t.component } else { crate::theme::accent_over(t, t.panel) }),
            egui::StrokeKind::Inside,
        );
    }
}

/// Draw the layer tree with search, cached rows, reveal-selection expansion and scrolling,
/// rename/Tab navigation, selection and drag/drop, sweep toggles and Dev Mode restrictions.
fn layers(app: &mut FigApp, ui: &mut Ui, row_spacing_y: f32) {
    let t = Tokens::get(ui.ctx());
    // Dev Mode only inspects: rows select and expand, but don't rename, reorder, hide or lock.
    let dev = app.ui.right_tab == crate::RightTab::Inspect;
    if dev {
        app.ui.rename = None;
    }
    let w = ui.available_width();
    let (hr, _) = ui.allocate_exact_size(vec2(w, crate::widgets::SECTION_HEADER_H), Sense::hover());
    let rtl = crate::widgets::rtl(ui);
    let fx = |x: f32| crate::widgets::flip_x(rtl, hr, x);
    let start = if rtl { Align2::RIGHT_CENTER } else { Align2::LEFT_CENTER };
    ui.painter().text(pos2(fx(hr.min.x + 16.0), hr.center().y - 0.5), start, tr("Layers"), semibold(11.0), t.text);
    let sr = Rect::from_center_size(pos2(fx(hr.max.x - 22.0), hr.center().y), vec2(24.0, 24.0));
    let sresp = ui.interact(sr, ui.scope_id().with("layer_search_btn"), Sense::click()).tip(tr("Search layers"));
    if sresp.hovered() || app.ui.layer_search {
        ui.painter().rect_filled(sr, CornerRadius::same(5), t.hover);
    }
    icons::paint(ui.painter(), crate::widgets::icon_glyph_rect(sr), Icon::Search, t.icon);
    let search_id = Id::unique("layer_search_field");
    if sresp.clicked() {
        app.ui.layer_search = !app.ui.layer_search;
        app.ui.layer_filter.clear();
    }
    ui.add_space(4.0);
    if app.ui.layer_search {
        search_field(ui, w, search_id, tr("Find layers"), &mut app.ui.layer_filter, &mut app.ui.layer_search, sresp.clicked());
    }
    let Ok(ds) = app.session.ds() else { return };
    let doc = ds.doc.clone();
    let page = ds.page;
    let sel = ds.selection.clone();
    let hover = ds.hover;
    // Reveal a new selection: expand its ancestors and scroll its row into view, once, so
    // "Collapse layers" and manual collapsing stick.
    let reveal = reveal_selection(app, &doc, page, &sel);
    let filter = app.ui.layer_filter.trim().to_lowercase();
    let rows = rows_for(ui, &doc, page, &app.ui.expanded, &filter);
    // The rows are as wide as the panel, or as the widest name needs: the list then scrolls
    // sideways too, so long and deeply nested names read in full without widening the sidebar,
    // as the reference app's Layers panel does with its horizontal scrollbar (#1904).
    let row_w = w.max(list_width(ui));
    let mut scroll_to = if reveal { sel.first().and_then(|s| rows.iter().position(|r| r.id == *s)) } else { None };
    // A rename in progress ends when its layer isn't listed any more; Tab / Shift+Tab commit it and
    // go on to the next / previous row.
    let mut rename_row: Option<(usize, NodeId, usize)> = None;
    let mut rename_next: Option<NodeId> = None;
    let renaming = app.ui.rename.is_some();
    if let Some(rn) = app.ui.rename {
        match rows.iter().position(|r| r.id == rn.id) {
            None => app.ui.rename = None,
            Some(i) => {
                if rn.start {
                    scroll_to = Some(i);
                } else if let Some(back) = crate::widgets::take_tab(ui) {
                    ui.memory_mut(|m| m.surrender_focus(rename_id(rn.id).with("te")));
                    // Tab on the last row wraps to the first (measured in Figma's web app); Shift+Tab
                    // on the first row ends the rename (not measured).
                    rename_next = if back { i.checked_sub(1).and_then(|j| rows.get(j)) } else { rows.get(i + 1).or(rows.first()) }.map(|r| r.id);
                }
                rename_row = rows.get(i).map(|r| (i, r.id, r.depth));
            }
        }
    }
    let mut clicked: Option<(NodeId, egui::Modifiers)> = None;
    let mut toggle: Option<NodeId> = None;
    let mut deep: Option<(NodeId, bool)> = None;
    let mut vis: Option<NodeId> = None;
    let mut lock: Option<NodeId> = None;
    let mut rename_done: Option<(NodeId, String)> = None;
    let mut hovered_row: Option<NodeId> = None;
    let drag_id = layer_drag_id();
    // Escape cancels a drag.
    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        ui.data_mut(|d| d.remove::<NodeId>(drag_id));
    }
    let dragging: Option<NodeId> = ui.data(|d| d.get_temp(drag_id));
    let mut sweep: Option<Sweep> = ui.data(|d| d.get_temp(sweep_id()));
    let moving = dragged_layers(dragging, &sel);
    // A layer can't go into itself or its own descendants.
    let blocked = |id: NodeId| moving.contains(&id) || doc.ancestors(id).iter().any(|a| moving.contains(a));
    let mut drop: Option<(NodeId, i8)> = None;
    // The drag is over a row that takes no drop: the not-allowed cursor shows.
    let mut refused = false;
    // Only the rows in view are laid out and drawn; the rest is empty scroll space.
    // A mirrored list starts scrolled to its right end, where its rows start (#1904's wide rows);
    // its own scroll state, so switching the UI language doesn't leave it at the left end.
    egui::ScrollArea::both().id_salt(("layer_list", rtl)).auto_shrink([false, false]).stick_to_right(rtl).show_viewport(ui, |ui, viewport| {
        ui.spacing_mut().item_spacing.y = row_spacing_y;
        let pitch = ROW + ui.spacing().item_spacing.y;
        let top = ui.max_rect().top();
        let left = ui.max_rect().left();
        let total = rows.len() as f32 * pitch;
        let row_w = row_w.max(viewport.width());
        ui.set_height(total.max(viewport.height()));
        ui.set_width(row_w);
        if let Some(i) = scroll_to {
            // The row at the width in view: revealing a layer scrolls up or down, not sideways.
            ui.scroll_to_rect(Rect::from_min_size(pos2(left + viewport.min.x, top + i as f32 * pitch), vec2(viewport.width(), ROW)), None);
        }
        if rows.is_empty() {
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.add_space(16.0);
                let hint = if filter.is_empty() { tr("Add a frame (F) or a shape (R) to get started") } else { tr("No matching layers") };
                ui.add(crate::controls::Caption::new(egui::RichText::new(hint).font(regular(11.0)).color(t.text_secondary)).wrap());
            });
        }
        drag_autoscroll(ui, dragging.is_some());
        let first = ((viewport.min.y / pitch).floor().max(0.0) as usize).min(rows.len());
        let last = ((viewport.max.y / pitch).ceil().max(0.0) as usize).saturating_add(1).min(rows.len());
        // Compute each visible row's root once, plus one neighbor outside each end
        // so scrolling never rounds a seam in the middle of a selected subtree.
        let selected_ids: BTreeSet<_> = sel.iter().copied().collect();
        let roots_start = first.saturating_sub(1);
        let roots: Vec<_> = rows.iter().take(last.saturating_add(1)).skip(roots_start).map(|r| selection_root(&doc, &selected_ids, r.id)).collect();
        let band = Rect::from_x_y_ranges(left..=(left + row_w), (top + first as f32 * pitch)..=(top + last as f32 * pitch));
        let mut band_ui = ui.new_child(egui::UiBuilder::new().max_rect(band));
        // Stable widget ids for a row wherever the list is scrolled.
        band_ui.skip_ahead_auto_ids(first);
        let ui = &mut band_ui;
        for (i, row) in rows.iter().enumerate().take(last).skip(first) {
            let Some(n) = doc.node(row.id) else { continue };
            let (r, resp) = ui.allocate_exact_size(vec2(row_w, ROW), Sense::click_and_drag());
            let selected = selected_ids.contains(&row.id);
            a11y::layer_row(&mut app.ui.nav, &resp);
            if sel.last() == Some(&row.id) {
                a11y::prefer(&mut app.ui.nav, Region::Layers, resp.id);
            }
            let info = RowInfo {
                kind: tr(n.kind.label()),
                depth: row.depth,
                selected,
                expanded: row.has_kids.then(|| app.ui.expanded.contains(&row.id)),
                hidden: !n.visible,
                locked: n.locked,
            };
            a11y::tree_item(&resp, if n.name.is_empty() { tr(n.kind.label()) } else { &n.name }, &info);
            let is_comp = is_component(&n.kind);
            let rr = r.shrink2(vec2(8.0, 0.0));
            let bg = hierarchy_bg(&roots, i - roots_start, rr, pitch - ROW);
            let in_selected = !selected && bg.is_some();
            if let Some((rect, corners)) = bg {
                // Inside a selected component, variant set or instance the rows take its tint.
                let in_comp = roots.get(i - roots_start).copied().flatten().and_then(|r| doc.node(r)).is_some_and(|r| is_component(&r.kind));
                ui.painter().rect_filled(rect, corners, if in_comp { t.component_row_child } else { t.selected_row_child });
            }
            a11y::ring_around(ui, rr, &resp);
            // Over the row, its eye and padlock included (they sit on top of it).
            let over = resp.contains_pointer();
            paint_row_bg(ui, &t, rr, [selected, in_selected, is_comp], over || hover == Some(row.id));
            if over {
                hovered_row = Some(row.id);
            }
            let x0 = row_x0(rr, row.depth);
            // Expand triangle.
            let fx = |x: f32| crate::widgets::flip_x(rtl, rr, x);
            if row.has_kids {
                let tri = Rect::from_center_size(pos2(fx(x0 + 6.0), r.center().y), vec2(14.0, 14.0));
                let tresp = ui.interact(tri, ui.scope_id().with(("tri", row.id)), Sense::click());
                let open = app.ui.expanded.contains(&row.id);
                a11y::button(&tresp, if open { tr("Collapse") } else { tr("Expand") });
                icons::paint(ui.painter(), tri.shrink(1.0), crate::widgets::disclosure_icon(open, rtl), t.icon_secondary);
                if tresp.clicked() {
                    if ui.input(|i| i.modifiers.alt) {
                        deep = Some((row.id, !open));
                    } else {
                        toggle = Some(row.id);
                    }
                }
            }
            let icon = node_icon(&doc, row.id);
            let shown = n.visible && !row.dimmed;
            let icon_col = row_color(&t, is_comp || icon == Icon::Slot, shown, t.icon, t.text_tertiary);
            let icon_rect = Rect::from_center_size(pos2(fx(x0 + 22.0), r.center().y), vec2(14.0, 14.0));
            icons::paint(ui.painter(), icon_rect, icon, icon_col);
            let name_x = x0 + 36.0;
            let (buttons_end, buttons) = row_buttons(rr, ui.clip_rect(), name_x, rtl);
            let toggles = swept_state(ui, r, row, n, &mut sweep);
            if app.ui.rename.is_some_and(|rn| rn.id == row.id) {
                if let Some(new) = rename_field(app, ui, row.id, row.depth, &n.name, r) {
                    rename_done = Some((row.id, new));
                }
            } else {
                let col = row_color(&t, is_comp, shown, t.text, t.text_tertiary);
                let font = compact_label_font();
                let name = row_name(n).to_string();
                // Room before the lock and eye buttons (the row is wide enough for the whole
                // name, up to `NAME_ROOM`: a row widened by a deeper name gives no more).
                let max_w = (rr.max.x - 56.0 - name_x).clamp(20.0, NAME_ROOM);
                let buttons_shown = (over && !dev) || toggles.0 || toggles.1 || row.locked_above;
                let clip = name_clip(ui.clip_rect(), buttons, buttons_shown, rtl);
                crate::bidi::paint_name_from(&ui.painter().with_clip_rect(clip), pos2(fx(name_x), r.center().y), rtl, &name, font, col, max_w);
            }
            let (v, l) = eye_lock(ui, &t, [r, buttons_end], row, n, toggles, over && !dev, dev, &mut sweep);
            vis = v.or(vis);
            lock = l.or(lock);
            if resp.clicked() {
                clicked = Some((row.id, ui.input(|i| i.modifiers)));
            }
            if resp.double_clicked() {
                // On the icon it zooms to the layer and renames nothing (measured in Figma's web
                // app, 2026-11-12); elsewhere on the row it renames.
                if resp.interact_pointer_pos().is_some_and(|p| icon_rect.contains(p)) {
                    if sel.as_slice() != [row.id] {
                        app.run("select.set", json!({"ids": [row.id]}));
                    }
                    app.run("view.zoomSelection", json!({}));
                    // The release is also a click: it must not toggle or extend the selection.
                    clicked = None;
                    // The layer is the anchor of the next Shift-click's range.
                    app.ui.layer_anchor = Some(row.id);
                } else if !crate::menus::dev_mode_refuses(app, "object.rename") {
                    app.ui.rename = Some(Rename { id: row.id, start: true });
                }
            }
            if resp.secondary_clicked() {
                if !sel.contains(&row.id) {
                    clicked = Some((row.id, egui::Modifiers::NONE));
                }
                let pos = ui.input(|i| i.pointer.hover_pos()).unwrap_or(r.center());
                app.ui.context_menu = Some((pos, vec![row.id]));
                app.ui.context_menu_shown = false;
            }
            // Drag to reorder.
            if resp.drag_started() && !crate::menus::dev_mode_refuses(app, "node.reparent") {
                ui.data_mut(|d| d.insert_temp(drag_id, row.id));
            }
            // A row takes drops over its slot: the row and half the gap on each side, so the rows
            // meet and the gap just above a row drops above it, as in the reference app; the gaps
            // took no drop at all (#3069). In the list's view: a wide row runs on under the canvas
            // (#1904), and a drag released there lands nowhere; the first and last slots reach half
            // a gap past it.
            let half_gap = (pitch - ROW) / 2.0;
            let slot = r.expand2(vec2(0.0, half_gap));
            let clip = ui.clip_rect();
            let in_slot = |p: egui::Pos2| {
                slot.x_range().contains(p.x) && (slot.min.y..slot.max.y).contains(&p.y) && clip.expand2(vec2(0.0, half_gap)).contains(p)
            };
            let over = dragging.is_some() && ui.input(|i| i.pointer.hover_pos()).is_some_and(in_slot);
            // What is inside the dragged layers, and inside an instance, takes no drop.
            refused |= over
                && (doc.ancestors(row.id).iter().any(|a| moving.contains(a))
                    || n.parent.is_some_and(|p| figcraft_engine::components::structure_locked(&doc, p)));
            if dragging.is_some()
                && !blocked(row.id)
                && let Some(p) = ui.input(|i| i.pointer.hover_pos())
                && in_slot(p)
            {
                let collapsed = row.has_kids && !app.ui.expanded.contains(&row.id);
                let (zone, open, released) = drop_zone(ui, p, [slot, rr], x0, row.id, collapsed, n);
                if open {
                    toggle = Some(row.id);
                }
                if released {
                    drop = Some((row.id, zone));
                }
            }
        }
        // The field of a rename scrolled out of view stays (unseen), so the rename goes on.
        if let Some((i, id, depth)) = rename_row.filter(|(i, ..)| !(first..last).contains(i))
            && let Some(n) = doc.node(id)
        {
            let r = Rect::from_min_size(pos2(band.min.x, top + i as f32 * pitch), vec2(row_w, ROW));
            if let Some(new) = rename_field(app, ui, id, depth, &n.name, r) {
                rename_done = Some((id, new));
            }
        }
        // Empty space below clears selection.
        let rest = Rect::from_x_y_ranges(band.x_range(), (top + total)..=(top + total.max(viewport.max.y)));
        // A click target for the pointer only (no stop for the keyboard).
        if rest.height() > 0.0 && ui.interact(rest, Id::unique("layers_empty_space"), Sense::CLICK).clicked() {
            app.run("select.none", json!({}));
        }
    });
    // The dragged layers' name follows the pointer.
    if let (Some(dg), Some(p)) = (dragging, ui.input(|i| i.pointer.hover_pos())) {
        let label = match moving.len() {
            1 => doc.node(dg).map(|n| n.name.clone()).unwrap_or_default(),
            n => trn("{n} layers", n, &[]),
        };
        let galley = crate::bidi::name_galley(ui.painter(), &label, regular(11.0), t.text, 240.0);
        crate::widgets::drag_ghost(ui.ctx(), p, galley);
        // Over a row that takes no drop (the dragged layers themselves and what is in them).
        if refused {
            ui.ctx().set_cursor_icon(egui::CursorIcon::NotAllowed);
        }
    }
    if let Some(sw) = sweep {
        finish_sweep(app, ui, sw);
    }
    if ui.input(|i| i.pointer.any_released()) {
        ui.data_mut(|d| {
            d.remove::<NodeId>(drag_id);
            d.remove::<(NodeId, f64)>(Id::unique("layer_drag_hold"));
        });
        if let (Some(_), Some((target, zone))) = (dragging, drop) {
            drop_layers(app, &doc, &rows, &moving, target, zone);
        }
    }
    if let Ok(ds) = app.session.ds_mut() {
        let h = hovered_row;
        if h.is_some() && ds.hover != h {
            ds.hover = h;
        }
    }
    if let Some(id) = toggle
        && !app.ui.expanded.remove(&id)
    {
        app.ui.expanded.insert(id);
    }
    if let Some((id, open)) = deep {
        set_expanded_deep(&doc, id, open, &mut app.ui.expanded);
    }
    if let Some(id) = vis {
        app.run("object.toggleVisible", json!({"ids": [id]}));
    }
    if let Some(id) = lock {
        app.run("object.toggleLock", json!({"ids": [id]}));
    }
    if let Some((id, new)) = rename_done {
        app.run("object.rename", json!({"ids": [id], "name": new}));
    }
    if let Some(id) = rename_next {
        // Only the rename moves: the selection stays on the layer first renamed (measured in
        // Figma's web app, 2026-11-12).
        app.ui.rename = Some(Rename { id, start: true });
    }
    if renaming && app.ui.rename.is_none() {
        a11y::refocus_row(&mut app.ui.nav);
    }
    if let Some((id, m)) = clicked {
        select_clicked(app, &rows, &sel, id, m);
    }
    let _ = Color32::TRANSPARENT;
}
