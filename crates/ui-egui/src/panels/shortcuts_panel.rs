//! Help ▸ Keyboard shortcuts: a compact panel that opens along the bottom of the window and can be
//! dragged anywhere inside it (by its grip or background), with a tab per group of the
//! keymap (Essential, Tools, View…), each command's keys as keycaps for this platform, and a search
//! across every group (and every command without a key, so one can be given). Clicking a row (or
//! Enter on it) records its new key: the next key pressed with the row focused becomes the
//! command's (`pref.shortcut`, kept in the preferences); Escape stops, and a key another command
//! has asks first.

use egui::{Align2, Context, CornerRadius, Event, Id, Key, Modifiers, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use figcraft_engine::keymap::{self, GESTURES, Group, KEYS, Platform};
use serde_json::json;

use crate::FigApp;
use crate::i18n::{self, tr, tr_noop, trf};
use crate::theme::{Tokens, regular};

/// Most keys a row shows (a command's first bindings; the rest stay in the menus' alternates).
const MAX_KEYS: usize = 2;
const ROW_H: f32 = 22.0;
/// Columns of shortcuts on a wide window; fewer when a column would be narrower than `MIN_COLUMN`.
const COLUMNS: usize = 3;
const MIN_COLUMN: f32 = 220.0;
/// Between two columns.
const COLUMN_GAP: f32 = 24.0;
/// Rows a column shows before the panel scrolls.
const MAX_ROWS: usize = 6;
/// The panel's widest content, on a large window.
const MAX_WIDTH: f32 = 980.0;
/// The panel's inner margin.
const MARGIN: f32 = 12.0;
/// The space kept between the panel and each side of the window.
const EDGE: f32 = 8.0;

/// The panel's content width in a window `screen` points wide: never wider than `MAX_WIDTH`, and
/// with its margins it fits inside the window, `EDGE` from either side.
fn panel_width(screen: f32) -> f32 {
    (screen - 2.0 * (MARGIN + EDGE)).clamp(1.0, MAX_WIDTH)
}

/// How many columns of shortcuts a panel `width` wide shows.
fn columns(width: f32) -> usize {
    (((width + COLUMN_GAP) / (MIN_COLUMN + COLUMN_GAP)) as usize).clamp(1, COLUMNS)
}

/// The panel's window, for egui's memory of where it was moved to.
pub(crate) fn area_id() -> Id {
    Id::unique("shortcuts_panel")
}

/// The grip at the start of the tab row: shows that a drag there (or on any empty part of the
/// panel) moves the panel.
fn grip(ui: &mut Ui, t: &Tokens) {
    let (r, resp) = ui.allocate_exact_size(vec2(12.0, 24.0), Sense::hover());
    crate::icons::paint(ui.painter(), Rect::from_center_size(r.center(), vec2(12.0, 12.0)), crate::icons::Icon::DragHandle, t.icon_secondary);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(if ui.input(|i| i.pointer.primary_down()) { egui::CursorIcon::Grabbing } else { egui::CursorIcon::Grab });
    }
    resp.on_hover_text(tr("Drag to move"));
}

/// A command whose keys are being changed in the panel.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rebind {
    pub id: &'static str,
    /// The next key pressed on its row becomes its key.
    pub recording: bool,
    /// Why the last key pressed wasn't taken (an English catalog key).
    pub note: Option<&'static str>,
    /// A key pressed that other commands have, and them: replace it there, or not.
    pub taken: Option<(String, Vec<&'static str>)>,
    /// Its row takes the keyboard when it is next drawn (chosen from outside the panel).
    pub focus: bool,
}

/// One row: the action and its keys as written on this platform.
struct Row {
    /// The command (none for the pointer gestures, which can't be changed).
    id: Option<&'static str>,
    label: std::borrow::Cow<'static, str>,
    keys: Vec<String>,
    /// The user chose its keys.
    custom: bool,
}

/// Rows per column (of `columns`) of the fullest tab, so switching tabs doesn't resize the panel.
fn tallest_column(columns: usize) -> usize {
    let count = |g: Group| KEYS.iter().filter(|b| b.group == g).count() + GESTURES.iter().filter(|x| x.0 == g).count();
    Group::ALL.iter().map(|g| count(*g).div_ceil(columns.max(1))).max().unwrap_or(1)
}

/// `keys` as this platform writes them; alternatives that read the same (⌘+ and ⇧⌘+) show once.
fn shown(keys: &[&str], platform: Platform) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(MAX_KEYS);
    for k in keys {
        let text = keymap::display(k, platform);
        if out.len() < MAX_KEYS && !out.contains(&text) {
            out.push(text);
        }
    }
    out
}

/// The commands with no key, for a search: the menus' items and the engine's commands that run
/// without parameters (as the Actions palette offers them).
fn unbound(platform: Platform) -> impl Iterator<Item = (&'static str, &'static str)> {
    let menu = figcraft_engine::catalog::items().map(|m| (m.id, m.label));
    let engine = figcraft_engine::all_commands().iter().filter(|c| !figcraft_engine::cmd::needs_params(c.id)).map(|c| (c.id, c.label));
    menu.chain(engine).filter(move |(id, _)| keymap::bindings(id, platform).next().is_none() && crate::menus::available(id))
}

fn rows(group: Option<Group>, query: &str, platform: Platform) -> Vec<Row> {
    let q = query.trim().to_lowercase();
    // Labels match in the UI language and in English. `None`: a command with no key, listed only
    // by a search.
    let wanted = |g: Option<Group>, label: &str, english: &str| {
        group.is_none_or(|x| Some(x) == g) && (q.is_empty() || label.to_lowercase().contains(&q) || english.to_lowercase().contains(&q))
    };
    let own = keymap::custom();
    // The defaults in their order, a changed command's own keys in place of them, then the
    // commands that had no key and were given one.
    let added = own.iter().copied().filter(|c| !KEYS.iter().any(|b| b.id == c.id));
    let bound = KEYS.iter().map(|b| (b, own.iter().copied().find(|c| c.id == b.id))).chain(added.map(|c| (c, Some(c))));
    let mut out: Vec<Row> = bound
        .map(|(b, mine)| (b, mine, i18n::command(b.id, b.title())))
        .filter(|(b, _, label)| wanted(Some(b.group), label, b.title()))
        .map(|(b, mine, label)| Row { id: Some(b.id), label, keys: shown(mine.unwrap_or(b).keys(platform), platform), custom: mine.is_some() })
        .collect();
    if group.is_none() && !q.is_empty() {
        let mut seen: std::collections::HashSet<&str> = own.iter().map(|b| b.id).chain(KEYS.iter().map(|b| b.id)).collect();
        for (id, english) in unbound(platform) {
            let label = i18n::command(id, english);
            if seen.insert(id) && wanted(None, &label, english) {
                out.push(Row { id: Some(id), label, keys: Vec::new(), custom: false });
            }
        }
    }
    out.extend(GESTURES.iter().filter(|(g, label, ..)| wanted(Some(*g), tr(label), label)).map(|(_, label, mac, other)| Row {
        id: None,
        label: tr(label).into(),
        keys: vec![tr(if platform == Platform::Mac { mac } else { other }).to_string()],
        custom: false,
    }));
    out
}

/// Paint `text` as a keycap ending at `right`; returns its left edge. `edge`: its outline.
fn keycap(ui: &Ui, t: &Tokens, text: &str, right: f32, cy: f32, edge: egui::Color32) -> f32 {
    let galley = ui.painter().layout_no_wrap(text.to_string(), regular(11.0), t.text);
    let w = galley.size().x + 10.0;
    let r = Rect::from_min_size(pos2(right - w, cy - 9.0), vec2(w, 18.0));
    ui.painter().rect_filled(r, CornerRadius::same(4), t.field);
    ui.painter().rect_stroke(r, CornerRadius::same(4), Stroke::new(1.0, edge), StrokeKind::Inside);
    ui.painter().galley(pos2(r.min.x + 5.0, cy - galley.size().y / 2.0), galley, t.text);
    r.min.x
}

/// The focusable row of command `id`: the recorder takes keys only while it has the keyboard.
fn row_id(id: &str) -> Id {
    Id::unique(("shortcut-row", id))
}

/// Paints `row`; a command's row is a button that starts recording its new key. Whether it was
/// clicked (or Enter pressed on it).
fn row(ui: &mut Ui, t: &Tokens, row: &Row, width: f32, rebind: Option<&Rebind>) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(width, ROW_H), Sense::hover());
    let resp = match row.id {
        Some(id) => ui.interact(r, row_id(id), Sense::click()),
        None => resp,
    };
    let selected = row.id.is_some() && rebind.is_some_and(|x| Some(x.id) == row.id);
    let recording = selected && rebind.is_some_and(|x| x.recording);
    if resp.hovered() || selected {
        ui.painter().rect_filled(r, CornerRadius::same(4), t.hover);
    }
    crate::a11y::ring_around(ui, r, &resp);
    let cy = r.center().y;
    let mut right = r.max.x - 6.0;
    if recording {
        right = keycap(ui, t, tr("Press keys…"), right, cy, t.indicator());
    } else if row.keys.is_empty() && row.id.is_some() && (resp.hovered() || resp.has_focus()) {
        let none = ui.painter().layout_no_wrap(tr("No shortcut").into(), regular(11.0), t.text_secondary);
        right -= none.size().x;
        ui.painter().galley(pos2(right, cy - none.size().y / 2.0), none, t.text_secondary);
    }
    let edge = if row.custom { t.indicator() } else { t.border };
    for (i, k) in row.keys.iter().enumerate().rev().filter(|_| !recording) {
        right = keycap(ui, t, k, right, cy, edge);
        if i > 0 {
            let or = ui.painter().layout_no_wrap(tr("or").into(), regular(10.0), t.text_tertiary);
            right -= 4.0 + or.size().x;
            ui.painter().galley(pos2(right, cy - or.size().y / 2.0), or, t.text_tertiary);
            right -= 4.0;
        }
    }
    // Not by colour alone: a dot before the keys the user chose.
    if row.custom && !recording {
        right -= 8.0;
        ui.painter().circle_filled(pos2(right, cy), 2.5, t.indicator());
        right -= 2.0;
    }
    let label_w = (right - r.min.x - 14.0).max(20.0);
    // Measured in the font it's painted in: a long translation ends with "…" before the keycaps and
    // shows in full on hover.
    let label = crate::widgets::elide_font(ui, &row.label, label_w, regular(12.0));
    ui.painter().text(pos2(r.min.x + 6.0, cy), Align2::LEFT_CENTER, &label, regular(12.0), t.text);
    if row.id.is_none() {
        if label != row.label {
            resp.on_hover_text(&*row.label);
        }
        return false;
    }
    let keys = if row.keys.is_empty() { tr("No shortcut").to_string() } else { row.keys.join(", ") };
    let changed = if row.custom { tr(", changed") } else { "" };
    crate::a11y::named_button(&resp, &format!("{}, {keys}{changed}", row.label));
    crate::a11y::describe(&resp, tr("Press Enter, then the new shortcut"));
    let resp = resp.on_hover_text(if label == row.label { tr("Click, then press the new shortcut") } else { &*row.label });
    if resp.clicked() || (selected && rebind.is_some_and(|x| x.focus)) {
        resp.request_focus();
        resp.scroll_to_me(None);
    }
    if recording {
        // The arrows and Escape are keys to record (or to stop with), not moves between controls;
        // Tab still moves on.
        let keys = egui::EventFilter { horizontal_arrows: true, vertical_arrows: true, escape: true, tab: false };
        ui.memory_mut(|m| m.set_focus_lock_filter(resp.id, keys));
    }
    // From the pass that starts recording too: the runtime reads the next frame's keys by this pass's declarations.
    if recording || resp.clicked() {
        crate::framework::host_recorder(ui.ctx(), resp.id);
    }
    resp.clicked()
}

/// Give the command being changed `key` (`replace`: take it from the commands that have it).
fn assign(app: &mut FigApp, key: &str, replace: bool) {
    let Some(rebind) = app.ui.shortcut_rebind.as_mut() else { return };
    let id = rebind.id;
    *rebind = Rebind { id, ..Rebind::default() };
    if app.run("pref.shortcut", json!({"id": id, "keys": [key], "replace": replace})).is_some() {
        app.toast(tr("Shortcut changed"));
    }
}

/// The key `key` with modifiers `m` in the keymap's notation (Cmd: ⌘ on macOS, Ctrl elsewhere).
fn chord(key: Key, m: Modifiers, platform: Platform) -> String {
    let held = crate::shortcuts::mods(m);
    let (cmd, ctrl) = if platform == Platform::Mac { (held.cmd, held.ctrl) } else { (held.cmd || held.ctrl, false) };
    let mut out = String::new();
    for (on, name) in [(ctrl, "Ctrl+"), (held.alt, "Alt+"), (held.shift, "Shift+"), (cmd, "Cmd+")] {
        if on {
            out.push_str(name);
        }
    }
    out.push_str(key.name());
    out
}

/// Why a recorded key isn't taken (an English catalog key), or `None` when it is (given to the
/// command, or asked about when other commands have it).
fn record(app: &mut FigApp, id: &'static str, key: Key, m: Modifiers) -> Option<&'static str> {
    let platform = crate::shortcuts::platform();
    let Some(key) = keymap::canonical(&chord(key, m, platform)) else { return Some(tr_noop("That key can't be a shortcut.")) };
    if keymap::reserved(&key) {
        return Some(tr_noop("Without Cmd, Ctrl or Alt that key stays with the canvas."));
    }
    let owners = keymap::holders(id, &key, platform);
    if owners.is_empty() {
        assign(app, &key, false);
    } else {
        app.ui.shortcut_rebind = Some(Rebind { id, taken: Some((key, owners)), ..Rebind::default() });
    }
    None
}

/// Before the dialogs and the shortcuts read the frame's keys. While a row records, the first key
/// pressed is its new key and nothing else acts on it; Escape stops recording, Tab moves on (and
/// stops it), as does the row losing the keyboard. With a command chosen and not recording,
/// Escape lets it go before it closes the panel.
pub fn keys(app: &mut FigApp, ctx: &Context) {
    let Some(rebind) = app.ui.shortcut_rebind.as_mut() else { return };
    if !rebind.recording {
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            app.ui.shortcut_rebind = None;
        }
        return;
    }
    let id = rebind.id;
    // Not drawn yet: its row takes the keyboard this frame.
    if rebind.focus && app.ui.shortcuts_panel {
        return;
    }
    if !app.ui.shortcuts_panel || !ctx.memory(|m| m.has_focus(row_id(id))) {
        rebind.recording = false;
        return;
    }
    let pressed = ctx.input(|i| {
        i.events.iter().find_map(|e| match e {
            Event::Key { key, pressed: true, modifiers, .. } => Some((*key, *modifiers)),
            _ => None,
        })
    });
    let Some((key, m)) = pressed else { return };
    if matches!(key, Key::Tab | Key::Escape) {
        rebind.recording = false;
    }
    if key == Key::Tab {
        return;
    }
    ctx.input_mut(|i| i.events.retain(|e| !matches!(e, Event::Key { .. } | Event::Text(_))));
    if key == Key::Escape {
        return;
    }
    let note = record(app, id, key, m);
    if let Some(r) = app.ui.shortcut_rebind.as_mut().filter(|_| note.is_some()) {
        r.note = note;
    }
}

/// A command's label in the UI language.
fn label_of(id: &'static str) -> std::borrow::Cow<'static, str> {
    let english = keymap::active()
        .find(|b| b.id == id)
        .map(|b| b.title())
        .or_else(|| figcraft_engine::catalog::items().find(|m| m.id == id).map(|m| m.label))
        .or_else(|| figcraft_engine::find_command(id).map(|c| c.label));
    i18n::command(id, english.unwrap_or(id))
}

/// Open the panel on command `id`, searched for by its label, with its row recording the next key
/// pressed, as a click on the row does (the Actions palette's "Assign shortcut…"). False, and
/// nothing opens, for an id no command has.
pub fn record_new_key(app: &mut FigApp, id: &str) -> bool {
    let known = keymap::active()
        .map(|b| b.id)
        .find(|x| *x == id)
        .or_else(|| figcraft_engine::catalog::items().map(|m| m.id).find(|x| *x == id))
        .or_else(|| figcraft_engine::find_command(id).map(|c| c.id));
    let Some(id) = known else { return false };
    app.ui.shortcuts_panel = true;
    app.ui.shortcuts_query = label_of(id).into_owned();
    // The recorder takes keys only while the row has the keyboard: it takes it when drawn.
    app.ui.shortcut_rebind = Some(Rebind { id, recording: true, focus: true, ..Rebind::default() });
    true
}

/// The line above the list: how to change a shortcut; while a command is chosen, what to press or
/// whose key it is, and the buttons to reset, remove or replace.
fn rebind_bar(app: &mut FigApp, ui: &mut Ui, t: &Tokens, platform: Platform) {
    let rebind = app.ui.shortcut_rebind.clone();
    ui.horizontal(|ui| {
        ui.set_min_height(crate::widgets::FIELD_H);
        let Some(rebind) = rebind else {
            crate::widgets::label(ui, tr("Click a command to change its shortcut."), t.text_secondary);
            return;
        };
        let command = label_of(rebind.id);
        if let Some((key, owners)) = &rebind.taken {
            // "Actions…" ends the sentence without its ellipsis.
            let owners: Vec<String> = owners.iter().map(|o| label_of(o).trim_end_matches('…').to_string()).collect();
            let text = trf("{key} is the shortcut of {commands}.", &[("key", &keymap::display(key, platform)), ("commands", &owners.join(", "))]);
            crate::widgets::label(ui, &text, t.text);
            if crate::widgets::button(ui, tr("Replace"), true, true).clicked() {
                assign(app, key, true);
            }
            if crate::widgets::button(ui, tr("Cancel"), false, true).clicked() {
                app.ui.shortcut_rebind = None;
            }
            return;
        }
        let text =
            if rebind.recording { trf("Press the new shortcut for {command}. Esc stops.", &[("command", &command)]) } else { command.into_owned() };
        crate::widgets::label(ui, &text, t.text);
        if let Some(note) = rebind.note {
            crate::widgets::label(ui, tr(note), t.text_secondary);
        }
        if crate::widgets::button(ui, tr("Reset to default"), false, keymap::is_custom(rebind.id)).clicked() {
            app.run("pref.shortcut", json!({"id": rebind.id, "reset": true}));
            app.ui.shortcut_rebind = None;
        }
        if crate::widgets::button(ui, tr("Remove shortcut"), false, keymap::bindings(rebind.id, platform).next().is_some()).clicked() {
            app.run("pref.shortcut", json!({"id": rebind.id, "keys": []}));
            app.ui.shortcut_rebind = None;
        }
    });
    ui.add_space(6.0);
}

/// The name a shortcuts file is offered under. Its `.shortcuts.json` suffix tells a page hosting
/// the browser build that the download is not a document (`figcraft-web`'s `hostmode`).
const FILE_NAME: &str = "figcraft.shortcuts.json";

/// Save the user's own keys to a file they pick (`pref.shortcutsExport`), or as a download where
/// the platform saves that way.
pub(crate) fn save(app: &mut FigApp) {
    if app.services.downloads() {
        let Some(r) = app.run("pref.shortcutsExport", json!({})) else { return };
        if app.services.download(FILE_NAME, r["text"].as_str().unwrap_or_default().as_bytes()) {
            app.toast(trf("Exported {file}", &[("file", &FILE_NAME)]));
        } else {
            app.toast(trf("Couldn't download {name}", &[("name", &FILE_NAME)]));
        }
        return;
    }
    app.pick_save(tr("Save shortcuts"), FILE_NAME, &["json"], |app, p| {
        if app.run("pref.shortcutsExport", json!({"path": p.to_string_lossy()})).is_some() {
            let file = p.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
            app.toast(trf("Exported {file}", &[("file", &file)]));
        }
    });
}

/// What `pref.shortcutsImport` takes for a picked file: its path, or its contents where the
/// platform hands over contents. `Err`: why the file isn't read (too large for a shortcuts file,
/// checked before its contents are decoded, or not text).
pub(crate) fn import_params(file: &serde_json::Value) -> Result<serde_json::Value, String> {
    use base64::Engine as _;
    if let Some(path) = file["path"].as_str() {
        return Ok(json!({"path": path}));
    }
    let name = file["name"].as_str().unwrap_or(FILE_NAME);
    let data = file["data"].as_str().unwrap_or_default();
    // Base64 takes 4 characters for every 3 bytes.
    if data.len() as u64 / 4 * 3 > keymap::MAX_SHORTCUTS_FILE {
        return Err(trf("{name} is too large to be a shortcuts file.", &[("name", &name)]));
    }
    let text = base64::engine::general_purpose::STANDARD.decode(data).ok().and_then(|b| String::from_utf8(b).ok());
    text.map(|t| json!({"shortcuts": t})).ok_or_else(|| crate::services::unreadable(name))
}

/// Load the keys of a shortcuts file the user picks in place of their own (`pref.shortcutsImport`).
pub(crate) fn load(app: &mut FigApp) {
    app.pick_file(tr("Load shortcuts"), &["json"], false, |app, file| match import_params(&file) {
        Ok(params) => loaded(app, params),
        Err(why) => app.show_error(why),
    });
}

/// Load the shortcuts file `params` names, and say how it went.
fn loaded(app: &mut FigApp, params: serde_json::Value) {
    let Some(r) = app.run("pref.shortcutsImport", params) else { return };
    app.ui.shortcut_rebind = None;
    report_load(app, &r);
}

/// Say a load is done (`r`: `pref.shortcutsImport`'s answer). Each entry left out goes to the
/// notifications, saying which and why, and the message at the bottom counts them.
pub(crate) fn report_load(app: &mut FigApp, r: &serde_json::Value) {
    let warnings: Vec<&str> = r["warnings"].as_array().map(|w| w.iter().filter_map(|w| w.as_str()).collect()).unwrap_or_default();
    let now = figcraft_engine::cmd::comment::now_secs();
    for w in &warnings {
        app.ui.notices.push(&trf("Left out of the shortcuts loaded: {warning}", &[("warning", w)]), now);
    }
    app.toast(if warnings.is_empty() {
        tr("Shortcuts loaded").to_string()
    } else {
        i18n::trn("Shortcuts loaded; {n} entries were left out (listed in the notifications)", warnings.len(), &[])
    });
}

pub fn show(app: &mut FigApp, ctx: &Context) {
    if !app.ui.shortcuts_panel {
        app.ui.shortcut_rebind = None;
        return;
    }
    let t = Tokens::get(ctx);
    let platform = crate::shortcuts::platform();
    let screen = ctx.content_rect();
    let width = panel_width(screen.width());
    let columns = columns(width);
    let mut open = true;
    // No title bar: the tabs are the top row, with Close at its end, so the panel spends its height
    // on the shortcuts. It opens at the bottom centre; a drag on its grip or background moves it,
    // and it stays inside the window.
    let window = crate::dialogs::floating(tr("Keyboard shortcuts"), ctx)
        .id(area_id())
        .frame(egui::Frame::window(&ctx.global_style()).fill(t.panel).inner_margin(egui::Margin::same(MARGIN as i8)))
        .pivot(Align2::CENTER_BOTTOM)
        .default_pos(pos2(screen.center().x, screen.max.y - 16.0))
        .constrain(true)
        .title_bar(false);
    window.show(ctx, |ui| {
        ui.set_width(width);
        // The controls take their room at the right first; the grip and the tabs share what is left,
        // the tabs scrolling sideways when they don't fit (a narrow window, a long translation).
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if crate::widgets::icon_button(ui, crate::icons::Icon::Close, tr("Close")) {
                    open = false;
                }
                let search_w = (width * 0.25).clamp(80.0, 150.0);
                let r = ui.add(egui::TextEdit::singleline(&mut app.ui.shortcuts_query).hint_text(tr("Search shortcuts")).desired_width(search_w));
                crate::widgets::select_all_on_focus(ui, &r, &app.ui.shortcuts_query);
                if crate::widgets::button(ui, tr("Reset all"), false, !app.session.prefs.shortcuts.is_empty()).clicked()
                    && app.run("pref.shortcutsReset", json!({})).is_some()
                {
                    app.ui.shortcut_rebind = None;
                    app.toast(tr("Shortcuts reset to their defaults"));
                }
                if crate::widgets::button(ui, tr("Load…"), false, true).on_hover_text(tr("Load shortcuts from a file")).clicked() {
                    load(app);
                }
                if crate::widgets::button(ui, tr("Save…"), false, true).on_hover_text(tr("Save your shortcuts to a file")).clicked() {
                    save(app);
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    grip(ui, &t);
                    egui::ScrollArea::horizontal().id_salt("shortcut_tabs").show(ui, |ui| {
                        crate::dialogs::tab_strip(ui, &t, &Group::ALL, |g| tr(g.label()), &mut app.ui.shortcuts_tab);
                    });
                });
            });
        });
        ui.add_space(6.0);
        rebind_bar(app, ui, &t, platform);
        let searching = !app.ui.shortcuts_query.trim().is_empty();
        let list = rows((!searching).then_some(app.ui.shortcuts_tab), &app.ui.shortcuts_query, platform);
        let body_h = (ROW_H + 2.0) * tallest_column(columns).min(MAX_ROWS) as f32;
        if list.is_empty() {
            if let Some(r) = app.ui.shortcut_rebind.as_mut() {
                r.focus = false;
            }
            ui.allocate_ui(vec2(width, body_h), |ui| {
                ui.set_min_height(body_h);
                ui.label(egui::RichText::new(tr("No shortcuts match")).color(t.text_secondary).font(regular(12.0)));
            });
            return;
        }
        let gap = COLUMN_GAP;
        let col_w = (width - gap * (columns as f32 - 1.0)) / columns as f32;
        let per = list.len().div_ceil(columns);
        let rebind = app.ui.shortcut_rebind.clone();
        let mut clicked = None;
        egui::ScrollArea::vertical().min_scrolled_height(body_h).max_height(body_h).show(ui, |ui| {
            ui.set_min_height(body_h);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing = vec2(gap, 0.0);
                for chunk in list.chunks(per.max(1)) {
                    ui.vertical(|ui| {
                        ui.set_width(col_w);
                        ui.spacing_mut().item_spacing.y = 2.0;
                        for r in chunk {
                            if row(ui, &t, r, col_w, rebind.as_ref()) {
                                clicked = r.id;
                            }
                        }
                    });
                }
            });
        });
        if let Some(id) = clicked {
            app.ui.shortcut_rebind = Some(Rebind { id, recording: true, ..Rebind::default() });
        } else if let Some(r) = app.ui.shortcut_rebind.as_mut() {
            r.focus = false;
        }
    });
    if !open {
        app.ui.shortcuts_panel = false;
        app.ui.shortcut_rebind = None;
    }
}

#[cfg(test)]
mod tests {
    use super::{Rebind, Row, row};
    use crate::theme::Tokens;
    use egui::{Color32, Shape};

    /// The keycap edges and the dots painted for `r` in theme `t`, with `rebind` changing a key.
    fn indicators(t: Tokens, r: &Row, rebind: Option<&Rebind>) -> (Vec<Color32>, Vec<Color32>) {
        let ctx = crate::framework::headless_context();
        crate::theme::apply_with(&ctx, t, true);
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            row(ui, &t, r, 320.0, rebind);
        });
        out.textures_delta.clear();
        let (mut edges, mut dots) = (Vec::new(), Vec::new());
        for s in crate::live_tests::flat(&out.shapes) {
            match s {
                Shape::Rect(x) if x.fill == Color32::TRANSPARENT && x.stroke.width > 0.0 => edges.push(x.stroke.color),
                Shape::Circle(x) => dots.push(x.fill),
                _ => {}
            }
        }
        (edges, dots)
    }

    /// With enhanced contrast in either theme, the key being recorded and a key the user chose are
    /// outlined 3:1 apart from the keycap and the row under it, and the dot marking a changed row
    /// stands 3:1 apart from the row whether it is hovered or not.
    #[test]
    fn shortcut_indicators_stand_out_with_enhanced_contrast() {
        let c = |x: Color32| figcraft_color::Color::new(f32::from(x.r()) / 255.0, f32::from(x.g()) / 255.0, f32::from(x.b()) / 255.0, 1.0);
        let apart = |what: &str, a: Color32, b: Color32, dark: bool| {
            let ratio = c(a).contrast(c(b));
            assert!(ratio >= 3.0, "dark {dark}: {what} {a:?} on {b:?} is {ratio:.2}:1");
        };
        let id = "file.versionHistory";
        let custom = Row { id: Some(id), label: "Version history".into(), keys: vec!["Ctrl+Alt+H".into()], custom: true };
        let recording = Rebind { id, recording: true, ..Rebind::default() };
        for t in [Tokens::light_contrast(), Tokens::dark_contrast()] {
            let (edges, dots) = indicators(t, &custom, Some(&recording));
            assert!(!edges.is_empty() && dots.is_empty(), "dark {}: the recording keycap", t.dark);
            for e in edges {
                apart("the recording keycap's edge", e, t.field, t.dark);
                apart("the recording keycap's edge", e, t.hover, t.dark);
            }
            let (edges, dots) = indicators(t, &custom, None);
            assert!(!edges.is_empty() && !dots.is_empty(), "dark {}: the changed keycap and its dot", t.dark);
            for e in edges {
                apart("a changed keycap's edge", e, t.field, t.dark);
                apart("a changed keycap's edge", e, t.panel, t.dark);
                apart("a changed keycap's edge", e, t.hover, t.dark);
            }
            for d in dots {
                apart("the changed row's dot", d, t.panel, t.dark);
                apart("the changed row's dot", d, t.hover, t.dark);
            }
        }
    }
}
