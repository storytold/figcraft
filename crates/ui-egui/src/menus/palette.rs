use figcraft_doc::NodeId;

use crate::theme::compact_label_font;
use crate::widgets::plugin_tile::{TILE, plugin_tile};

use super::{
    Align2, Color32, CornerRadius, FigApp, Id, MENU, Rect, SEP, Sense, Stroke, StrokeKind, Tokens, Ui, available, i18n, invoke, json, pos2,
    pretty_shortcut, record_recent, tr, vec2,
};

/// The Actions palette's tab.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum PaletteTab {
    #[default]
    All,
    Assets,
    Plugins,
}

/// The Actions palette's content height (the frame adds its own 8 px margins).
const PALETTE_H: f32 = 450.0;

/// Open the Actions palette afresh (empty search, All tab, first row highlighted), or close it.
pub fn set_palette(ui: &mut crate::UiState, open: bool) {
    ui.palette = open.then(String::new);
    ui.palette_tab = PaletteTab::All;
    ui.palette_hi = 0;
    ui.palette_armed = open;
}

/// Open the Actions palette afresh, or close it when it's open (⌘K, the toolbar's Actions button).
pub fn toggle_palette(ui: &mut crate::UiState) {
    let open = ui.palette.is_none();
    set_palette(ui, open);
}

/// The Actions palette: search over commands, assets and plugins, with tabs, recents and grouped
/// sections, floating above the toolbar. Rows run on click; Up and Down move the highlight and
/// Enter runs the highlighted row.
pub(super) fn palette(app: &mut FigApp, ctx: &egui::Context) {
    let Some(mut q) = app.ui.palette.clone() else { return };
    let t = Tokens::get(ctx);
    // Same centre and width as the toolbar pill (it centres on the canvas, not the window),
    // floating 8 px above it. Fixed size: switching tabs never resizes the panel.
    let bar_w = crate::toolbar::bar_width(app);
    let bar = crate::toolbar::bar_rect(app, ctx);
    let area = Rect::from_min_max(pos2(bar.min.x, bar.min.y - 8.0 - (PALETTE_H + 16.0)), pos2(bar.max.x, bar.min.y - 8.0));
    let mut run: Option<String> = None;
    // The modifiers on the Enter press that confirmed `run`; a click reads the frame's.
    let mut run_mods: Option<egui::Modifiers> = None;
    let mut close = false;
    // A row's context menu: it has the keys and the presses on it.
    let menu_open = egui::Popup::is_any_open(ctx);
    let mut pick: Option<(String, ShortcutAction)> = None;
    // A press anywhere outside closes the panel. The opening press is spared once, and the
    // spare expires the first frame without a press (so the next outside press always closes).
    let pressed = ctx.input(|i| i.pointer.any_pressed());
    if pressed && !std::mem::replace(&mut app.ui.palette_armed, false) && !menu_open {
        let on_toggle = app.ui.actions_rect.is_some_and(|b| ctx.input(|i| i.pointer.hover_pos().is_some_and(|p| b.contains(p))));
        let outside = !on_toggle && ctx.input(|i| i.pointer.hover_pos().map(|p| !area.contains(p)).unwrap_or(false));
        if outside {
            close = true;
        }
    } else if !pressed {
        app.ui.palette_armed = false;
    }
    // Taken before the search field sees them (it would move its cursor). Shift+F10 opens the
    // highlighted row's context menu; Tab and Shift+Tab move to the next or previous tab.
    let (step, open_menu, tab_step) = if menu_open {
        (0, false, 0)
    } else {
        ctx.input_mut(|i| {
            let step = i.count_and_consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown) as i64
                - i.count_and_consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp) as i64;
            // Shift+Tab first: the plain pattern would also take it.
            let back = i.count_and_consume_key(egui::Modifiers::SHIFT, egui::Key::Tab) as i64;
            let tab_step = i.count_and_consume_key(egui::Modifiers::NONE, egui::Key::Tab) as i64 - back;
            (step, i.consume_key(egui::Modifiers::SHIFT, egui::Key::F10), tab_step)
        })
    };
    egui::Area::new(Id::unique("palette")).fixed_pos(area.min).order(egui::Order::Foreground).show(ctx, |ui| {
        egui::Frame::NONE
            .fill(t.panel)
            .corner_radius(CornerRadius::same(crate::theme::PANEL_RADIUS))
            .stroke(Stroke::new(1.0, t.border))
            .shadow(egui::Shadow { offset: [0, 8], blur: 32, spread: 0, color: t.shadow })
            .inner_margin(egui::Margin::same(8))
            .show(ui, |ui| {
                // Same outer width as the toolbar pill, and a fixed height: switching tabs
                // never resizes the panel.
                let inner = bar_w - 16.0;
                ui.set_width(inner);
                ui.set_height(PALETTE_H);
                // Tab switches palette tabs. Keep it out of focus traversal even on the frame we request focus.
                let filter = egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: false };
                let r = ui.add(
                    egui::TextEdit::singleline(&mut q)
                        .hint_text(tr("Search actions, layers and tools"))
                        .desired_width(inner - 16.0)
                        .font(compact_label_font())
                        .event_filter(filter)
                        .frame(egui::Frame::NONE.inner_margin(egui::Margin::same(8))),
                );
                if !menu_open {
                    ui.memory_mut(|m| m.request_focus_with_filter(r.id, filter));
                }
                crate::widgets::select_all_on_focus(ui, &r, &q);
                // A new search starts again at the first row.
                if r.changed() {
                    app.ui.palette_hi = 0;
                }
                ui.add_space(4.0);
                // Tabs: All, Assets, Plugins & widgets.
                let tabs = [(PaletteTab::All, tr("All")), (PaletteTab::Assets, tr("Assets")), (PaletteTab::Plugins, tr("Plugins & widgets"))];
                if tab_step != 0 {
                    let at = tabs.iter().position(|(tab, _)| *tab == app.ui.palette_tab).unwrap_or(0) as i64;
                    app.ui.palette_tab = tabs[(at + tab_step).rem_euclid(tabs.len() as i64) as usize].0;
                    app.ui.palette_hi = 0;
                }
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = vec2(4.0, 0.0);
                    for (tab, label) in tabs {
                        let active = app.ui.palette_tab == tab;
                        // The frame stays on for every tab (transparent when idle) so the
                        // active pill never moves its neighbours.
                        let color = if active { t.text } else { t.text_secondary };
                        let resp = ui.add(
                            egui::Button::new(egui::RichText::new(label).font(compact_label_font()).color(color))
                                .frame(true)
                                .fill(if active { t.hover } else { Color32::TRANSPARENT })
                                .corner_radius(CornerRadius::same(6)),
                        );
                        // Read out as a tab, the one shown selected (Tab moves between them).
                        crate::a11y::tab(&resp, label, active);
                        if resp.clicked() {
                            app.ui.palette_tab = tab;
                            app.ui.palette_hi = 0;
                        }
                    }
                });
                ui.add_space(4.0);
                let sections = palette_sections(app, &q, app.ui.palette_tab);
                let count = sections.iter().map(|(_, rows)| rows.len()).sum::<usize>();
                // At either end it stays where it was.
                let hi = (app.ui.palette_hi as i64 + step).clamp(0, count.saturating_sub(1) as i64) as usize;
                app.ui.palette_hi = hi;
                // The pointer moving over a row moves the highlight there.
                let pointer_moved = ui.input(|i| i.pointer.delta() != egui::Vec2::ZERO);
                egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                    let mut i = 0;
                    for (name, rows) in &sections {
                        section(ui, &t, name, |ui| {
                            for row in rows {
                                let resp = draw_row(ui, &t, &app.session, row, i == hi);
                                if resp.clicked() {
                                    run = Some(row.key.clone());
                                }
                                if pointer_moved && resp.hovered() && i != hi {
                                    app.ui.palette_hi = i;
                                    // Drawn there on the next frame, even if the pointer stops now.
                                    ui.ctx().request_repaint();
                                }
                                if step != 0 && i == hi {
                                    resp.scroll_to_me(None);
                                }
                                if let Some(id) = row.key.strip_prefix("command:")
                                    && let Some(action) = shortcut_menu(&resp, id, open_menu && i == hi)
                                {
                                    pick = Some((id.to_string(), action));
                                }
                                i += 1;
                            }
                        });
                    }
                });
                let pending = sections.iter().flat_map(|(_, rows)| rows).nth(app.ui.palette_hi);
                if let Some(id) = pending.and_then(|row| row.key.strip_prefix("command:")) {
                    super::preview_matching(app, ui.ctx(), id);
                }
                // The modifiers held on Enter's press: they may be let go before the frame ends.
                let enter = ui.input(|i| {
                    i.events.iter().find_map(|e| match e {
                        egui::Event::Key { key: egui::Key::Enter, pressed: true, modifiers, .. } => Some(*modifiers),
                        _ => None,
                    })
                });
                if run.is_none() && !menu_open && enter.is_some() {
                    run = sections.iter().flat_map(|(_, rows)| rows).nth(hi).map(|row| row.key.clone());
                    run_mods = enter;
                }
            });
    });
    // Escape with a row's menu open closes only the menu.
    if !menu_open && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        close = true;
    }
    if let Some((id, action)) = pick {
        app.ui.palette = Some(q);
        shortcut_action(app, &id, action);
        return;
    }
    if let Some(key) = run {
        app.ui.palette = None;
        // Option (macOS) or Ctrl held while confirming a component swaps the selected instance.
        let m = run_mods.unwrap_or_else(|| ctx.input(|i| i.modifiers));
        let swap = if crate::shortcuts::platform() == figcraft_engine::keymap::Platform::Mac { m.alt } else { m.ctrl };
        if !(swap && swap_selected(app, &key)) {
            run_action(app, &key);
        }
        return;
    }
    app.ui.palette = if close { None } else { Some(q) };
    let _ = StrokeKind::Inside;
}

/// The rows a palette tab shows for the query, by section: All has the layer the query names by
/// its id or link ([`layer_row`]), Recents, the commands by menu,
/// then plugins and widgets; Assets this file's components, its libraries' and its styles; Plugins
/// & widgets those.
pub(crate) fn palette_sections(app: &FigApp, q: &str, tab: PaletteTab) -> Vec<(String, Vec<ActionRow>)> {
    let mut out = match tab {
        PaletteTab::All => {
            let recents = app.session.prefs.recent_actions.iter().filter_map(|key| recent_row(app, key, q)).collect();
            // A layer's id or link leads, so Enter goes straight to it.
            let mut out = vec![(tr("Layers").to_string(), layer_row(app, q).into_iter().collect())];
            out.push((tr("Recents").to_string(), recents));
            out.extend(command_sections(q));
            out
        }
        PaletteTab::Assets => asset_sections(app, q),
        PaletteTab::Plugins => Vec::new(),
    };
    if tab != PaletteTab::Assets && super::PLUGINS_RUN {
        out.push((tr("Plugins").to_string(), plugin_rows(app, q)));
        out.push((tr("Widgets").to_string(), widget_rows(app, q)));
    }
    out.iter_mut().for_each(|(_, rows)| rows.retain(|r| !r.key.strip_prefix("command:").is_some_and(|id| super::hosted_refuses(app, id))));
    out.retain(|(_, rows)| !rows.is_empty());
    out
}

/// The id a query is as a whole: `12`, `0:12`, or the link Copy link to selection copies,
/// `figcraft://node/12`. Text that only ends in a number (`ratio 16:9`) is a search, not an id.
fn id_query(q: &str) -> Option<NodeId> {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let t = q.trim();
    let bare = t.strip_prefix(NodeId::LINK_PREFIX).unwrap_or(t);
    let whole = match bare.split_once(':') {
        Some((a, b)) => bare.len() == t.len() && digits(a) && digits(b),
        None => digits(bare),
    };
    if whole { t.parse().ok() } else { None }
}

/// The layer or page a query names by its id ([`id_query`]), when it is on one of this file's
/// pages: a row that selects it.
fn layer_row(app: &FigApp, q: &str) -> Option<ActionRow> {
    let id = id_query(q)?;
    let doc = app.session.doc().ok()?;
    let node = doc.node(id)?;
    // Library copies live outside the pages, the document's root is no layer, and a divider is
    // no page to open.
    doc.page_of(id).filter(|page| doc.pages.contains(page))?;
    if doc.is_divider(id) {
        return None;
    }
    let hint = if node.is_page() { tr("Page") } else { tr("Layer") };
    Some(ActionRow { key: format!("layer:{}", id.0), label: node.name.clone(), hint: format!("{hint} {}", id.0), tile: None })
}

/// Run a palette row: `command:<id>`, `plugin:<plugin>/<command>`, `widget:<plugin>`,
/// `component:<node>`, `library:<node>/<library>`, `style:<id>` or `layer:<node>`.
pub(crate) fn run_action(app: &mut FigApp, key: &str) {
    if let Some(node) = key.strip_prefix("layer:") {
        // A page opens; a layer's page opens (as Go to page does, so the page left keeps its
        // view), then the layer is selected and zoomed to.
        let Ok(n) = node.parse::<u64>() else { return };
        let Ok(doc) = app.session.doc() else { return };
        let Some(page) = doc.page_of(NodeId(n)) else { return };
        let is_page = page == NodeId(n);
        if app.session.page().ok() != Some(page) && app.run("page.select", json!({ "id": page.0 })).is_none() {
            return;
        }
        if !is_page && app.run("select.set", json!({ "ids": [n] })).is_some() {
            app.run("view.zoomSelection", json!({}));
        }
    } else if let Some(id) = key.strip_prefix("command:") {
        record_recent(app, key);
        invoke(app, id);
    } else if let Some(rest) = key.strip_prefix("plugin:") {
        if let Some((plugin, command)) = rest.split_once('/') {
            record_recent(app, key);
            crate::plugins_ui::start(app, plugin, command);
        }
    } else if let Some(plugin) = key.strip_prefix("widget:") {
        record_recent(app, key);
        app.run("widget.insert", json!({ "plugin": plugin }));
    } else if let Some((node, lib)) = key
        .strip_prefix("component:")
        .map(|n| (n, None))
        .or_else(|| key.strip_prefix("library:").and_then(|rest| rest.split_once('/')).map(|(n, l)| (n, Some(l))))
    {
        // One instance at the view's centre; a library's component comes linked to its library.
        if let Ok(n) = node.parse::<u64>() {
            let (cx, cy) = app.session.ds().map(|d| (d.view.cx, d.view.cy)).unwrap_or((0.0, 0.0));
            match lib {
                None => app.run("instance.place", json!({ "component": n, "x": cx, "y": cy })),
                Some(lib) => app.run("library.place", json!({ "library": lib, "component": n, "x": cx, "y": cy })),
            };
        }
    } else if let Some(style) = key.strip_prefix("style:") {
        if app.session.selection().is_empty() {
            app.toast(tr("Select layers to apply the style to"));
        } else {
            app.run("style.apply", json!({ "style": style }));
        }
    }
}

/// Swap the one selected instance to the local component a `component:<node>` row names, in place
/// (one undo step). False when the row is no local component or the selection no single instance:
/// the row then runs as usual.
fn swap_selected(app: &mut FigApp, key: &str) -> bool {
    let Some(n) = key.strip_prefix("component:").and_then(|n| n.parse::<u64>().ok()) else { return false };
    let Ok(doc) = app.session.doc() else { return false };
    let &[id] = app.session.selection().as_slice() else { return false };
    if !doc.node(id).is_some_and(|node| matches!(node.kind, figcraft_doc::NodeKind::Instance { .. })) {
        return false;
    }
    // Dev Mode refuses it with its notice; still handled, so the row doesn't insert instead.
    if !super::dev_mode_refuses(app, "instance.swap") {
        app.run("instance.swap", json!({ "ids": [id.0], "component": n }));
    }
    true
}

/// What a command row's context menu does to the command's shortcut.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ShortcutAction {
    /// Record a new key for it in the Keyboard shortcuts panel, which asks before taking a key
    /// another command has.
    Assign,
    /// Leave it without a key.
    Remove,
    /// Give it back its default keys.
    Reset,
}

/// A command row's context menu (a secondary click, or Shift+F10 on the highlighted row): assign
/// a shortcut, remove it when it has one, reset it when the user changed it; `open`: opened from
/// the keyboard this frame. The item picked.
fn shortcut_menu(resp: &egui::Response, id: &str, open: bool) -> Option<ShortcutAction> {
    let bound = figcraft_engine::keymap::bindings(id, crate::shortcuts::platform()).next().is_some();
    let custom = figcraft_engine::keymap::is_custom(id);
    let mut pick = None;
    crate::right::context_popup_or_keys(resp, open).show(|ui| {
        let items = [
            (ShortcutAction::Assign, tr("Assign shortcut…"), true),
            (ShortcutAction::Remove, tr("Remove shortcut"), bound),
            (ShortcutAction::Reset, tr("Reset shortcut"), custom),
        ];
        for (action, label, shown) in items {
            if shown && crate::right::menu_item(ui, label, "") {
                pick = Some(action);
                ui.close();
            }
        }
    });
    pick
}

/// Do `action` to command `id`'s shortcut through `pref.shortcut` (kept in the preferences).
/// Assigning closes the palette and records the new key in the Keyboard shortcuts panel; removing
/// and resetting leave the palette open, its row showing the change.
pub(crate) fn shortcut_action(app: &mut FigApp, id: &str, action: ShortcutAction) {
    match action {
        ShortcutAction::Assign => {
            if crate::shortcuts_panel::record_new_key(app, id) {
                app.ui.palette = None;
            }
        }
        ShortcutAction::Remove => {
            if app.run("pref.shortcut", json!({"id": id, "keys": []})).is_some() {
                app.toast(tr("Shortcut removed"));
            }
        }
        ShortcutAction::Reset => {
            if app.run("pref.shortcut", json!({"id": id, "reset": true})).is_some() {
                app.toast(tr("Shortcut reset to its default"));
            }
        }
    }
}

/// One pickable palette row.
pub(crate) struct ActionRow {
    pub(crate) key: String,
    pub(crate) label: String,
    hint: String,
    /// The plugin whose tile (its icon, else its first letter) leads the row.
    tile: Option<String>,
}

/// A section header with its rows.
fn section(ui: &mut Ui, t: &Tokens, name: &str, rows: impl FnOnce(&mut Ui)) {
    ui.add_space(10.0);
    ui.painter().text(pos2(ui.min_rect().min.x + 10.0, ui.cursor().min.y + 8.0), Align2::LEFT_TOP, name, compact_label_font(), t.text_secondary);
    ui.add_space(22.0);
    rows(ui);
}

/// Draw one row (a tile for plugins, else just the label) with its right-side hint,
/// `highlighted` when Enter runs it.
fn draw_row(ui: &mut Ui, t: &Tokens, s: &figcraft_engine::Session, row: &ActionRow, highlighted: bool) -> egui::Response {
    let w = ui.available_width();
    let (r, resp) = ui.allocate_exact_size(vec2(w, 34.0), Sense::click());
    // Read out as drawn: the label, then the hint (a shortcut, or which layer an id names); the
    // highlighted row, which Enter runs, is the selected option.
    let name = if row.hint.is_empty() { row.label.clone() } else { format!("{}, {}", row.label, row.hint) };
    crate::a11y::list_item(&resp, &name, highlighted);
    // The highlight pill stays inside the row: it never touches the panel's edges.
    let pill = r.shrink2(vec2(4.0, 1.0));
    if highlighted {
        ui.painter().rect_filled(pill, CornerRadius::same(6), t.hover);
    }
    let mut label_x = r.min.x + 10.0;
    if let Some(p) = row.tile.as_ref().and_then(|id| s.prefs.plugins.iter().find(|p| &p.manifest.id == id)) {
        let tile = Rect::from_center_size(pos2(r.min.x + 20.0, r.center().y), vec2(TILE, TILE));
        plugin_tile(ui, t, s, &p.manifest, tile);
        label_x = r.min.x + 38.0;
    }
    ui.painter().text(pos2(label_x, r.center().y), Align2::LEFT_CENTER, &row.label, compact_label_font(), t.text);
    ui.painter().text(pos2(r.max.x - 10.0, r.center().y), Align2::RIGHT_CENTER, &row.hint, compact_label_font(), t.text_secondary);
    resp
}

/// The text a search reads besides the label in the UI's language: the English label, the id, and
/// a name the feature had before it was renamed ([`figcraft_engine::catalog::SEARCH_ALIASES`]).
fn search_text(english: &str, id: &str) -> String {
    let mut text = format!("{english} {id}");
    for (alias_id, alias) in figcraft_engine::catalog::SEARCH_ALIASES {
        if *alias_id == id {
            text.push(' ');
            text.push_str(alias);
        }
    }
    text
}

/// Whether `label` (or `extra`) matches the query, in any case.
fn matches(q: &str, label: &str, extra: &str) -> bool {
    q.is_empty() || label.to_lowercase().contains(q) || extra.to_lowercase().contains(q)
}

/// A command's row: its label, and its shortcut as the hint.
fn command_row(id: &str, label: String) -> ActionRow {
    ActionRow { key: format!("command:{id}"), label, hint: crate::shortcuts::shortcut(id).map(pretty_shortcut).unwrap_or_default(), tile: None }
}

/// Most rows a search shows (the best matches).
const MAX_HITS: usize = 60;

/// Commands whose results the palette would discard. Their UI counterparts are
/// `designSystem.open` for `component.map`, `file.versionHistory` for `version.list` and
/// `plugins.console` for `plugin.console`.
const DATA_ONLY: &[&str] = &["component.map", "version.list", "plugin.console"];

/// Commands grouped by top-level menu, filtered by the query. Without one, the menus' items in
/// catalog order; a search covers every command (the engine's and the UI's own, "Other" for those
/// no menu lists, except those that need parameters or read like a menu item), best matches first
/// (labels starting with the query, then the shortest), each group placed by its best row. Labels
/// match in the UI language and in English. The Plugins menu's items come with the plugins
/// ([`plugin_rows`]).
pub(crate) fn command_sections(q: &str) -> Vec<(String, Vec<ActionRow>)> {
    let ql = q.trim().to_lowercase();
    let mut menu_of = std::collections::HashMap::new();
    for m in MENU.iter().filter(|m| m.label != SEP) {
        menu_of.entry(m.id).or_insert(m);
    }
    let menu_items = MENU.iter().filter(|m| m.label != SEP).map(|m| (m.id, m.label));
    // A row runs its command without parameters (as its menu item does, dialogs included): one
    // that needs them is offered only through a menu item, or when a dialog asks for them.
    let engine = figcraft_engine::all_commands()
        .iter()
        .filter(|c| !figcraft_engine::cmd::needs_params(c.id) || super::ASKED_IN_UI.contains(&c.id))
        .filter(|c| !DATA_ONLY.contains(&c.id))
        .map(|c| (c.id, c.label));
    let candidates: Box<dyn Iterator<Item = (&str, &str)>> = if ql.is_empty() { Box::new(menu_items) } else { Box::new(menu_items.chain(engine)) };
    let mut seen = std::collections::HashSet::new();
    // The labels menu items show: a command no menu lists that reads the same is left out.
    let mut menu_labels = std::collections::HashSet::new();
    // By top-level menu; `None`: no menu lists it.
    let mut hits: Vec<(Option<&str>, ActionRow)> = Vec::new();
    for (id, english) in candidates {
        if !available(id) || !seen.insert(id) {
            continue;
        }
        let menu = menu_of.get(id);
        let group = menu.map(|m| m.menu.split('/').next().unwrap_or(m.menu));
        if group == Some("Plugins") {
            continue;
        }
        let label = match menu {
            Some(m) => i18n::menu_item(id, m.label),
            None => i18n::command(id, english),
        };
        let same = same_label(&label);
        if menu.is_some() {
            menu_labels.insert(same);
        } else if menu_labels.contains(&same) {
            continue;
        }
        if matches(&ql, &label, &search_text(english, id)) {
            hits.push((group, command_row(id, label.into_owned())));
        }
    }
    if !ql.is_empty() {
        hits.sort_by_cached_key(|(_, row)| (!row.label.to_lowercase().starts_with(&ql), row.label.chars().count()));
        hits.truncate(MAX_HITS);
    }
    let mut groups: Vec<(String, Vec<ActionRow>)> = Vec::new();
    for (group, row) in hits {
        let group = group.map_or_else(|| tr("Other"), tr).to_string();
        match groups.iter_mut().find(|(g, _)| *g == group) {
            Some((_, rows)) => rows.push(row),
            None => groups.push((group, vec![row])),
        }
    }
    groups
}

/// `label` as two rows that read the same compare: any case, without a trailing ellipsis.
fn same_label(label: &str) -> String {
    label.trim().trim_end_matches(['…', '.']).trim_end().to_lowercase()
}

/// Installed plugins' commands, filtered by the query.
fn plugin_rows(app: &FigApp, q: &str) -> Vec<ActionRow> {
    let ql = q.to_lowercase();
    let mut rows = Vec::new();
    for p in &app.session.prefs.plugins {
        let m = &p.manifest;
        for c in &m.commands {
            let label = if m.commands.len() == 1 { m.name.clone() } else { format!("{} — {}", m.name, c.label) };
            if !matches(&ql, &label, &m.id) {
                continue;
            }
            rows.push(ActionRow {
                key: format!("plugin:{}/{}", m.id, c.id),
                label,
                hint: if c.params.is_empty() { tr("Plugin").to_string() } else { c.label.clone() },
                tile: Some(m.id.clone()),
            });
        }
    }
    // The Plugins menu's own items (run last, manage, import).
    for m in MENU.iter().filter(|m| m.label != SEP && m.menu.split('/').next() == Some("Plugins") && available(m.id)) {
        let label = i18n::menu_item(m.id, m.label);
        if matches(&ql, &label, &format!("{} {}", m.label, m.id)) {
            rows.push(command_row(m.id, label.into_owned()));
        }
    }
    rows
}

/// Installed widgets, filtered by the query.
fn widget_rows(app: &FigApp, q: &str) -> Vec<ActionRow> {
    let ql = q.to_lowercase();
    app.session
        .prefs
        .plugins
        .iter()
        .filter(|p| p.manifest.widget)
        .filter(|p| matches(&ql, &p.manifest.name, &p.manifest.id))
        .map(|p| ActionRow {
            key: format!("widget:{}", p.manifest.id),
            label: p.manifest.name.clone(),
            hint: tr("Widget").to_string(),
            tile: Some(p.manifest.id.clone()),
        })
        .collect()
}

/// This file's components, its libraries' components and its styles, filtered by the query.
fn asset_sections(app: &FigApp, q: &str) -> Vec<(String, Vec<ActionRow>)> {
    let ql = q.to_lowercase();
    let Ok(doc) = app.session.doc() else { return Vec::new() };
    let components: Vec<ActionRow> = figcraft_engine::library::local_components(doc)
        .iter()
        .filter_map(|id| doc.node(*id))
        .filter(|n| matches(&ql, &n.name, ""))
        .map(|n| ActionRow { key: format!("component:{}", n.id.0), label: n.name.clone(), hint: tr("Component").to_string(), tile: None })
        .collect();
    let styles: Vec<ActionRow> = figcraft_engine::library::local_styles(doc)
        .filter(|s| matches(&ql, &s.name, ""))
        .map(|s| ActionRow { key: format!("style:{}", s.id), label: s.name.clone(), hint: tr("Style").to_string(), tile: None })
        .collect();
    let mut out = Vec::new();
    if !components.is_empty() {
        out.push((tr("Components").to_string(), components));
    }
    // The published components of each library enabled for the file (a built-in one only once
    // enabled), under the library's name; one not read yet, or that now holds another library,
    // offers none.
    for l in &doc.libraries.enabled {
        let Some(Ok(lib)) = app.session.libraries.cached(&l.path) else { continue };
        if lib.manifest.id != l.id {
            continue;
        }
        let rows: Vec<ActionRow> = lib
            .manifest
            .components
            .iter()
            .filter(|a| a.published && matches(&ql, &a.name, ""))
            .map(|a| ActionRow { key: format!("library:{}/{}", a.id.0, l.id), label: a.name.clone(), hint: tr("Component").to_string(), tile: None })
            .collect();
        if !rows.is_empty() {
            out.push((lib.manifest.name.clone(), rows));
        }
    }
    if !styles.is_empty() {
        out.push((tr("Styles").to_string(), styles));
    }
    out
}

/// A recent action back as a row (gone commands, plugins or assets drop out).
pub(crate) fn recent_row(app: &FigApp, key: &str, q: &str) -> Option<ActionRow> {
    let ql = q.to_lowercase();
    if let Some(id) = key.strip_prefix("command:") {
        let spec = figcraft_engine::find_command(id);
        let menu_label = figcraft_engine::catalog::MENU.iter().find(|m| m.id == id);
        let english = menu_label.map(|m| m.label).or_else(|| spec.map(|s| s.label)).unwrap_or(id);
        let label = i18n::command(id, english);
        if DATA_ONLY.contains(&id) || !available(id) || !matches(&ql, &label, &format!("{english} {id}")) {
            return None;
        }
        return Some(command_row(id, label.into_owned()));
    }
    // No plugins in the browser version: nor do old plugin and widget entries come back as recents.
    if !super::PLUGINS_RUN && (key.starts_with("plugin:") || key.starts_with("widget:")) {
        return None;
    }
    if let Some(rest) = key.strip_prefix("plugin:") {
        let (pid, cid) = rest.split_once('/')?;
        let p = app.session.prefs.plugins.iter().find(|p| p.manifest.id == pid)?;
        let c = p.manifest.commands.iter().find(|c| c.id == cid)?;
        let label = if p.manifest.commands.len() == 1 { p.manifest.name.clone() } else { format!("{} — {}", p.manifest.name, c.label) };
        if !matches(&ql, &label, pid) {
            return None;
        }
        return Some(ActionRow { key: key.to_string(), label, hint: tr("Plugin").to_string(), tile: Some(pid.to_string()) });
    }
    if let Some(pid) = key.strip_prefix("widget:") {
        let p = app.session.prefs.plugins.iter().find(|p| p.manifest.id == pid && p.manifest.widget)?;
        if !matches(&ql, &p.manifest.name, pid) {
            return None;
        }
        return Some(ActionRow { key: key.to_string(), label: p.manifest.name.clone(), hint: tr("Widget").to_string(), tile: Some(pid.to_string()) });
    }
    None
}
