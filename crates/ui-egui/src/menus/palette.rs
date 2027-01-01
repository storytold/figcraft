use std::hash::{Hash, Hasher};
use std::sync::Arc;

use figcraft_doc::NodeId;

use crate::theme::compact_label_font;
use crate::widgets::plugin_tile::{TILE, plugin_tile};

use super::{
    Align2, Color32, CornerRadius, FigApp, Id, MENU, Rect, SEP, Sense, Stroke, StrokeKind, Tokens, Ui, available, i18n, invoke, json, pos2,
    pretty_shortcut, record_recent, tr, vec2,
};

/// The Actions palette's tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum PaletteTab {
    #[default]
    All,
    Assets,
    Plugins,
}

/// The Actions palette's content height (the frame adds its own 8 px margins).
const PALETTE_H: f32 = 450.0;
/// Maximum asset rows shown per section in the unified All tab.
const ALL_ASSET_LIMIT: usize = 8;
/// Maximum new component thumbnails rasterized per frame in the palette.
const PALETTE_THUMBS_PER_FRAME: usize = 2;
/// Maximum new text-style previews rasterized per frame in the palette.
const PALETTE_FONTS_PER_FRAME: usize = 4;

#[derive(Clone)]
struct OpenShortcutRow {
    tab: PaletteTab,
    sec_idx: usize,
    row_in_sec: usize,
    key: String,
    popup_id: Id,
}

#[derive(Clone)]
struct PendingShortcutMenu {
    tab: PaletteTab,
    row_idx: usize,
    key: String,
    attempts: u8,
}

#[derive(Clone, PartialEq, Eq)]
struct PaletteCacheKey {
    uid: Option<u64>,
    revision: u64,
    tab: PaletteTab,
    q: String,
    libraries: u64,
    recents: u64,
    plugins_installs: u64,
    shortcuts: u64,
    lang: &'static str,
    hosted: (bool, bool),
}

struct PaletteCache {
    key: PaletteCacheKey,
    sections: Vec<(String, Vec<ActionRow>)>,
    /// Keep hashed library `Arc`s alive while this cache entry lives so their pointer addresses
    /// cannot be reused by a later library reload.
    _libraries: Vec<Arc<figcraft_doc::PublishedLibrary>>,
}

fn palette_cache_key(app: &FigApp, q: &str, tab: PaletteTab) -> (PaletteCacheKey, Vec<Arc<figcraft_doc::PublishedLibrary>>) {
    let (uid, revision, libraries, library_arcs, doc_hosted) = match app.session.ds() {
        Ok(ds) => {
            let (lib_key, lib_arcs) = crate::assets_panel::libraries_snapshot(app, &ds.doc);
            (Some(ds.uid), ds.revision, lib_key, lib_arcs, ds.hosted)
        }
        Err(_) => (None, 0, 0, Vec::new(), false),
    };
    let mut recents_h = std::collections::hash_map::DefaultHasher::new();
    app.session.prefs.recent_actions.hash(&mut recents_h);
    let mut plugins_h = std::collections::hash_map::DefaultHasher::new();
    app.session.plugins.installs.hash(&mut plugins_h);
    for p in &app.session.prefs.plugins {
        p.manifest.id.hash(&mut plugins_h);
    }
    let mut shortcuts_h = std::collections::hash_map::DefaultHasher::new();
    for b in figcraft_engine::keymap::custom() {
        std::ptr::from_ref(b).hash(&mut shortcuts_h);
    }
    (
        PaletteCacheKey {
            uid,
            revision,
            tab,
            q: q.to_string(),
            libraries,
            recents: recents_h.finish(),
            plugins_installs: plugins_h.finish(),
            shortcuts: shortcuts_h.finish(),
            lang: i18n::current_code(),
            hosted: (doc_hosted, app.session.front_is_hosted()),
        },
        library_arcs,
    )
}

fn cached_palette_sections(ctx: &egui::Context, app: &FigApp, q: &str, tab: PaletteTab) -> Arc<PaletteCache> {
    let (key, library_arcs) = palette_cache_key(app, q, tab);
    let id = Id::unique("palette_sections_cache");
    if let Some(hit) = ctx.data(|d| d.get_temp::<Arc<PaletteCache>>(id))
        && hit.key == key
    {
        return hit;
    }
    let built = Arc::new(PaletteCache { key, sections: palette_sections(app, q, tab), _libraries: library_arcs });
    ctx.data_mut(|d| d.insert_temp(id, Arc::clone(&built)));
    built
}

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

fn row_y_bounds(sections: &[(String, Vec<ActionRow>)], target: usize) -> Option<(f32, f32)> {
    const SECTION_HEADER_H: f32 = 32.0;
    const ROW_H: f32 = 34.0;
    let mut i = 0usize;
    let mut y = 0.0f32;
    for (_, rows) in sections {
        let rows_top = y + SECTION_HEADER_H;
        if target >= i && target < i + rows.len() {
            let top = rows_top + (target - i) as f32 * ROW_H;
            return Some((top, top + ROW_H));
        }
        i += rows.len();
        y = rows_top + rows.len() as f32 * ROW_H;
    }
    None
}

/// The Actions palette: search over commands, assets and plugins, with tabs, recents and grouped
/// sections, floating above the toolbar. Rows run on click; Up and Down move the highlight and
/// Enter runs the highlighted row.
pub(super) fn palette(app: &mut FigApp, ctx: &egui::Context) {
    let open_row_key = Id::unique("palette_open_shortcut_row");
    let pending_menu_key = Id::unique("palette_pending_menu");
    let scroll_vp_key = Id::unique("palette_scroll_viewport");
    let Some(mut q) = app.ui.palette.clone() else {
        ctx.data_mut(|d| {
            d.remove::<PendingShortcutMenu>(pending_menu_key);
            d.remove::<OpenShortcutRow>(open_row_key);
            d.remove::<(PaletteTab, Rect)>(scroll_vp_key);
        });
        return;
    };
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
    if !menu_open {
        ctx.data_mut(|d| d.remove::<OpenShortcutRow>(open_row_key));
    }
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
    // highlighted row's context menu; Tab and Shift+Tab move to the next or previous tab;
    // Alt+2 (Option+2 on macOS) switches directly to the Assets tab without typing '™'.
    let (step, open_menu, tab_step, to_assets) = if menu_open {
        (0, false, 0, false)
    } else {
        ctx.input_mut(|i| {
            let to_assets = crate::assets_panel::consume_alt_2(i);
            let step = i.count_and_consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown) as i64
                - i.count_and_consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp) as i64;
            // Shift+Tab first: the plain pattern would also take it.
            let back = i.count_and_consume_key(egui::Modifiers::SHIFT, egui::Key::Tab) as i64;
            let tab_step = i.count_and_consume_key(egui::Modifiers::NONE, egui::Key::Tab) as i64 - back;
            (step, i.consume_key(egui::Modifiers::SHIFT, egui::Key::F10), tab_step, to_assets)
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
                    crate::framework::host_alt_2_field(ui.ctx(), r.id, true);
                    ui.memory_mut(|m| m.request_focus_with_filter(r.id, filter));
                }
                crate::widgets::select_all_on_focus(ui, &r, &q);
                // A new search starts again at the first row.
                if r.changed() {
                    app.ui.palette_hi = 0;
                }
                ui.add_space(4.0);
                let prev_tab = app.ui.palette_tab;
                // Tabs: All, Assets, Plugins & widgets.
                let tabs = [(PaletteTab::All, tr("All")), (PaletteTab::Assets, tr("Assets")), (PaletteTab::Plugins, tr("Plugins & widgets"))];
                if tab_step != 0 {
                    let at = tabs.iter().position(|(tab, _)| *tab == app.ui.palette_tab).unwrap_or(0) as i64;
                    app.ui.palette_tab = tabs[(at + tab_step).rem_euclid(tabs.len() as i64) as usize].0;
                    app.ui.palette_hi = 0;
                }
                if to_assets {
                    app.ui.palette_tab = PaletteTab::Assets;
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
                let cached = cached_palette_sections(ui.ctx(), app, &q, app.ui.palette_tab);
                let sections = &cached.sections;
                let count = sections.iter().map(|(_, rows)| rows.len()).sum::<usize>();
                // At either end it stays where it was.
                let hi = (app.ui.palette_hi as i64 + step).clamp(0, count.saturating_sub(1) as i64) as usize;
                app.ui.palette_hi = hi;
                let pending_menu = ui.data(|d| d.get_temp::<PendingShortcutMenu>(pending_menu_key)).filter(|p| {
                    !menu_open
                        && !r.changed()
                        && tab_step == 0
                        && !to_assets
                        && app.ui.palette_tab == prev_tab
                        && step == 0
                        && !close
                        && p.tab == app.ui.palette_tab
                        && p.row_idx == hi
                        && sections.iter().flat_map(|(_, rows)| rows).nth(hi).is_some_and(|row| row.key == p.key)
                });
                let want_menu = open_menu || pending_menu.is_some();
                let mut opened_menu_this_frame = false;
                let mut pointer_changed_hi = false;
                let mut drew_open_shortcut_row = false;
                // The pointer moving over a row moves the highlight there.
                let pointer_moved = ui.input(|i| i.pointer.delta() != egui::Vec2::ZERO);
                let mut thumb_budget = PALETTE_THUMBS_PER_FRAME;
                let mut font_budget = PALETTE_FONTS_PER_FRAME;
                let to_top = r.changed()
                    || app.ui.palette_tab != prev_tab
                    || ui.data_mut(|d| d.remove_temp::<bool>(Id::unique("palette_scroll_top"))).unwrap_or(false);
                let menu_scroll_offset = if want_menu
                    && !to_top
                    && sections.iter().flat_map(|(_, rows)| rows).nth(hi).is_some_and(|row| row.key.starts_with("command:"))
                    && let Some((row_top, row_bottom)) = row_y_bounds(sections, hi)
                    && let Some((vp_tab, vp)) = ui.data(|d| d.get_temp::<(PaletteTab, Rect)>(scroll_vp_key))
                    && vp_tab == app.ui.palette_tab
                    && vp.height() > 0.0
                {
                    if row_top < vp.min.y {
                        Some(row_top)
                    } else if row_bottom > vp.max.y {
                        Some((row_bottom - vp.height()).max(0.0))
                    } else {
                        None
                    }
                } else {
                    None
                };
                let mut scroll = egui::ScrollArea::vertical().id_salt(("palette_scroll", app.ui.palette_tab)).max_height(360.0);
                if to_top {
                    scroll = scroll.vertical_scroll_offset(0.0);
                } else if let Some(offset) = menu_scroll_offset {
                    scroll = scroll.vertical_scroll_offset(offset);
                }
                const SECTION_HEADER_H: f32 = 32.0;
                const ROW_H: f32 = 34.0;
                scroll.show_viewport(ui, |ui, viewport| {
                    ui.data_mut(|d| d.insert_temp(scroll_vp_key, (app.ui.palette_tab, viewport)));
                    ui.spacing_mut().item_spacing.y = 0.0;
                    let w = ui.available_width();
                    let content_min = ui.cursor().min;
                    let mut i = 0usize;
                    let mut y = 0.0f32;
                    for (sec_idx, (name, rows)) in sections.iter().enumerate() {
                        let section_top = y;
                        let rows_top = section_top + SECTION_HEADER_H;
                        let section_h = SECTION_HEADER_H + rows.len() as f32 * ROW_H;
                        let section_end = section_top + section_h;
                        let hi_in_section = hi >= i && hi < i + rows.len();

                        if (step != 0 || want_menu) && hi_in_section {
                            let target_y = rows_top + (hi - i) as f32 * ROW_H;
                            let target_rect = Rect::from_min_size(pos2(content_min.x, content_min.y + target_y), vec2(w, ROW_H));
                            if want_menu {
                                ui.scroll_to_rect_animation(target_rect, None, egui::style::ScrollAnimation::none());
                            } else {
                                ui.scroll_to_rect(target_rect, None);
                            }
                        }

                        if section_end <= viewport.min.y || section_top >= viewport.max.y {
                            ui.allocate_space(vec2(w, section_h));
                            i += rows.len();
                            y = section_end;
                            continue;
                        }

                        let header_rect = ui.allocate_space(vec2(w, SECTION_HEADER_H)).1;
                        if rows_top > viewport.min.y && section_top < viewport.max.y {
                            ui.painter().text(
                                pos2(header_rect.min.x + 10.0, header_rect.min.y + 18.0),
                                Align2::LEFT_TOP,
                                name,
                                compact_label_font(),
                                t.text_secondary,
                            );
                        }

                        let first_vis = (((viewport.min.y - rows_top) / ROW_H).floor().max(0.0) as usize).min(rows.len());
                        let last_vis = (((viewport.max.y - rows_top) / ROW_H).ceil().max(0.0) as usize).min(rows.len());
                        if first_vis > 0 {
                            ui.allocate_space(vec2(w, first_vis as f32 * ROW_H));
                        }
                        for (offset, row) in rows[first_vis..last_vis].iter().enumerate() {
                            let row_in_sec = first_vis + offset;
                            let row_idx = i + row_in_sec;
                            let row_id = ui.scope_id().with(("palette_row", sec_idx, row_in_sec, &row.key));
                            let resp = draw_row(ui, &t, app, row_id, row, row_idx == hi, &mut thumb_budget, &mut font_budget);
                            let pointer_on_row = !resp.clicked_by(egui::PointerButton::Primary)
                                || resp.interact_pointer_pos().is_some_and(|p| resp.rect.intersect(ui.clip_rect()).contains(p));
                            if resp.clicked() && pointer_on_row {
                                run = Some(row.key.clone());
                            }
                            if pointer_moved && resp.hovered() && row_idx != hi {
                                app.ui.palette_hi = row_idx;
                                pointer_changed_hi = true;
                                // Drawn there on the next frame, even if the pointer stops now.
                                ui.ctx().request_repaint();
                            }
                            if let Some(id) = row.key.strip_prefix("command:") {
                                let open_here = want_menu && row_idx == hi;
                                if let Some(action) = shortcut_menu(&resp, id, open_here) {
                                    pick = Some((id.to_string(), action));
                                }
                                if open_here {
                                    opened_menu_this_frame = true;
                                    ui.ctx().request_repaint();
                                }
                                let popup_id = egui::Popup::default_response_id(&resp);
                                if egui::Popup::is_id_open(ui.ctx(), popup_id) {
                                    drew_open_shortcut_row = true;
                                    ui.data_mut(|d| {
                                        d.insert_temp(
                                            open_row_key,
                                            OpenShortcutRow { tab: app.ui.palette_tab, sec_idx, row_in_sec, key: row.key.clone(), popup_id },
                                        );
                                    });
                                } else {
                                    ui.data_mut(|d| {
                                        let matches = d.get_temp::<OpenShortcutRow>(open_row_key).is_some_and(|o| {
                                            o.tab == app.ui.palette_tab && o.sec_idx == sec_idx && o.row_in_sec == row_in_sec && o.key == row.key
                                        });
                                        if matches {
                                            d.remove::<OpenShortcutRow>(open_row_key);
                                        }
                                    });
                                }
                            }
                        }
                        if last_vis < rows.len() {
                            ui.allocate_space(vec2(w, (rows.len() - last_vis) as f32 * ROW_H));
                        }

                        i += rows.len();
                        y = section_end;
                    }
                    // Keep an open command shortcut menu bound to its row even after scrolling it off-screen.
                    if menu_open
                        && !drew_open_shortcut_row
                        && let Some(open_row) = ui.data(|d| d.get_temp::<OpenShortcutRow>(open_row_key))
                    {
                        let found = (open_row.tab == app.ui.palette_tab)
                            .then(|| sections.get(open_row.sec_idx).and_then(|(_, rows)| rows.get(open_row.row_in_sec)))
                            .flatten()
                            .filter(|row| row.key == open_row.key)
                            .and_then(|row| row.key.strip_prefix("command:").map(|id| (row, id)));
                        if let Some((row, id)) = found {
                            let row_y =
                                sections[..open_row.sec_idx].iter().map(|(_, rows)| SECTION_HEADER_H + rows.len() as f32 * ROW_H).sum::<f32>()
                                    + SECTION_HEADER_H
                                    + open_row.row_in_sec as f32 * ROW_H;
                            let row_rect = Rect::from_min_size(pos2(content_min.x, content_min.y + row_y), vec2(w, ROW_H));
                            let row_id = ui.scope_id().with(("palette_row", open_row.sec_idx, open_row.row_in_sec, &row.key));
                            let resp = ui.interact(row_rect, row_id, Sense::click());
                            if let Some(action) = shortcut_menu(&resp, id, false) {
                                pick = Some((id.to_string(), action));
                            }
                            if !egui::Popup::is_id_open(ui.ctx(), open_row.popup_id) {
                                ui.data_mut(|d| d.remove::<OpenShortcutRow>(open_row_key));
                            }
                        } else {
                            egui::Popup::close_id(ui.ctx(), open_row.popup_id);
                            ui.data_mut(|d| d.remove::<OpenShortcutRow>(open_row_key));
                        }
                    }
                });
                if want_menu && !opened_menu_this_frame && !pointer_changed_hi && !close {
                    if let Some(row) = sections.iter().flat_map(|(_, rows)| rows).nth(hi)
                        && row.key.starts_with("command:")
                    {
                        let next_attempts = pending_menu.as_ref().map_or(0, |p| p.attempts) + 1;
                        if next_attempts <= 4 {
                            ui.data_mut(|d| {
                                d.insert_temp(
                                    pending_menu_key,
                                    PendingShortcutMenu { tab: app.ui.palette_tab, row_idx: hi, key: row.key.clone(), attempts: next_attempts },
                                );
                            });
                            ui.ctx().request_repaint();
                        } else {
                            ui.data_mut(|d| d.remove::<PendingShortcutMenu>(pending_menu_key));
                        }
                    } else {
                        ui.data_mut(|d| d.remove::<PendingShortcutMenu>(pending_menu_key));
                    }
                } else {
                    ui.data_mut(|d| d.remove::<PendingShortcutMenu>(pending_menu_key));
                }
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
        ctx.data_mut(|d| {
            d.insert_temp(Id::unique("palette_scroll_top"), true);
            d.remove::<PendingShortcutMenu>(pending_menu_key);
            d.remove::<OpenShortcutRow>(open_row_key);
            d.remove::<(PaletteTab, Rect)>(scroll_vp_key);
        });
        if let Some(target) = key.strip_prefix("tab:") {
            app.ui.palette = Some(q);
            app.ui.palette_tab = match target {
                "assets" => PaletteTab::Assets,
                "plugins" => PaletteTab::Plugins,
                _ => app.ui.palette_tab,
            };
            app.ui.palette_hi = 0;
            ctx.request_repaint();
            return;
        }
        app.ui.palette = None;
        // Option (macOS) or Ctrl held while confirming a component swaps the selected instance.
        let m = run_mods.unwrap_or_else(|| ctx.input(|i| i.modifiers));
        let swap = if crate::shortcuts::platform() == figcraft_engine::keymap::Platform::Mac { m.alt } else { m.ctrl };
        if !(swap && swap_selected(app, &key)) {
            run_action(app, &key);
        }
        return;
    }
    if close {
        ctx.data_mut(|d| {
            d.insert_temp(Id::unique("palette_scroll_top"), true);
            d.remove::<PendingShortcutMenu>(pending_menu_key);
            d.remove::<OpenShortcutRow>(open_row_key);
            d.remove::<(PaletteTab, Rect)>(scroll_vp_key);
        });
    }
    app.ui.palette = if close { None } else { Some(q) };
}

/// The rows a palette tab shows for the query, by section: All has the layer the query names by
/// its id or link ([`layer_row`]), Recents, the commands by menu, this file's and its enabled
/// libraries' assets, then plugins and widgets; Assets this file's components, its libraries' and
/// its styles; Plugins & widgets those.
pub(crate) fn palette_sections(app: &FigApp, q: &str, tab: PaletteTab) -> Vec<(String, Vec<ActionRow>)> {
    let mut out = match tab {
        PaletteTab::All => {
            let recents = app.session.prefs.recent_actions.iter().filter_map(|key| recent_row(app, key, q)).collect();
            // A layer's id or link leads, so Enter goes straight to it.
            let mut out = vec![(tr("Layers").to_string(), layer_row(app, q).into_iter().collect())];
            out.push((tr("Recents").to_string(), recents));
            out.extend(command_sections(q));
            out.extend(asset_sections(app, q, ALL_ASSET_LIMIT, true));
            out
        }
        PaletteTab::Assets => asset_sections(app, q, usize::MAX, false),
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
    Some(ActionRow { key: format!("layer:{}", id.0), label: node.name.clone(), hint: format!("{hint} {}", id.0), visual: RowVisual::None })
}

/// Run a palette row: `command:<id>`, `plugin:<plugin>/<command>`, `widget:<plugin>`,
/// `component:<node>`, `library:<node>/<library>`, `style:<id>`, `libstyle:<id>/<library>` or
/// `layer:<node>`. (`tab:*` pivots are handled in [`palette`] so the panel stays open.)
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
            let cmd = if lib.is_some() { "library.place" } else { "instance.place" };
            if !super::dev_mode_refuses(app, cmd) {
                let (cx, cy) = app.session.ds().map(|d| (d.view.cx, d.view.cy)).unwrap_or((0.0, 0.0));
                match lib {
                    None => app.run("instance.place", json!({ "component": n, "x": cx, "y": cy })),
                    Some(lib) => app.run("library.place", json!({ "library": lib, "component": n, "x": cx, "y": cy })),
                };
            }
        }
    } else if let Some(style) = key.strip_prefix("style:") {
        if super::dev_mode_refuses(app, "style.apply") {
            return;
        }
        if app.session.selection().is_empty() {
            app.toast(tr("Select layers to apply the style to"));
        } else {
            app.run("style.apply", json!({ "style": style }));
        }
    } else if let Some((style, lib)) = key.strip_prefix("libstyle:").and_then(|rest| rest.rsplit_once('/')) {
        if super::dev_mode_refuses(app, "library.applyStyle") {
            return;
        }
        if app.session.selection().is_empty() {
            app.toast(tr("Select layers to apply the style to"));
        } else {
            app.run("library.applyStyle", json!({ "library": lib, "style": style }));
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

/// Leading visual shown on a palette row.
pub(crate) enum RowVisual {
    None,
    SlotIcon(crate::icons::Icon),
    /// The plugin whose tile (its icon, else its first letter) leads the row.
    Plugin(String),
    Component {
        library: Option<String>,
        id: NodeId,
        set: bool,
    },
    PaintStyle(Option<Box<figcraft_color::Paint>>),
    TextStyle(Box<figcraft_doc::TextStyle>),
    StyleIcon(crate::icons::Icon),
}

/// One pickable palette row.
pub(crate) struct ActionRow {
    pub(crate) key: String,
    pub(crate) label: String,
    hint: String,
    visual: RowVisual,
}

/// Draw one row (a tile for plugins, a preview chip for components/styles, else just the label)
/// with its right-side hint, `highlighted` when Enter runs it.
fn draw_row(
    ui: &mut Ui,
    t: &Tokens,
    app: &FigApp,
    row_id: Id,
    row: &ActionRow,
    highlighted: bool,
    thumb_budget: &mut usize,
    font_budget: &mut usize,
) -> egui::Response {
    let w = ui.available_width();
    let (_, r) = ui.allocate_space(vec2(w, 34.0));
    let resp = ui.interact(r, row_id, Sense::click());
    // Read out as drawn: the label, then the hint (a shortcut, or which layer an id names); the
    // highlighted row, which Enter runs, is the selected option.
    let name = if row.hint.is_empty() { row.label.clone() } else { format!("{}, {}", row.label, row.hint) };
    crate::a11y::list_item(&resp, &name, highlighted);
    if !ui.is_rect_visible(r) {
        return resp;
    }
    // The highlight pill stays inside the row: it never touches the panel's edges.
    let pill = r.shrink2(vec2(4.0, 1.0));
    if highlighted {
        ui.painter().rect_filled(pill, CornerRadius::same(6), t.hover);
    }
    let s = &app.session;
    let slot = Rect::from_center_size(pos2(r.min.x + 28.0, r.center().y), vec2(36.0, 24.0));
    let label_x = match &row.visual {
        RowVisual::None => r.min.x + 10.0,
        RowVisual::SlotIcon(icon) => {
            crate::icons::paint(ui.painter(), Rect::from_center_size(slot.center(), vec2(14.0, 14.0)), *icon, t.icon_secondary);
            r.min.x + 54.0
        }
        RowVisual::Plugin(id) => {
            if let Some(p) = s.prefs.plugins.iter().find(|p| &p.manifest.id == id) {
                let tile = Rect::from_center_size(pos2(r.min.x + 20.0, r.center().y), vec2(TILE, TILE));
                plugin_tile(ui, t, s, &p.manifest, tile);
                r.min.x + 38.0
            } else {
                r.min.x + 10.0
            }
        }
        RowVisual::Component { library, id, set } => {
            ui.painter().rect_filled(slot, CornerRadius::same(4), t.field);
            ui.painter().rect_stroke(slot, CornerRadius::same(4), Stroke::new(1.0, t.border), StrokeKind::Inside);
            let tex = if ui.is_rect_visible(r) {
                crate::assets_panel::palette_component_thumb(ui.ctx(), app, library.as_deref(), *id, thumb_budget)
            } else {
                None
            };
            match tex {
                Some(tex) => {
                    let inner = slot.shrink(2.0);
                    let size = tex.size_vec2();
                    let scale = (inner.width() / size.x.max(1.0)).min(inner.height() / size.y.max(1.0));
                    let fit = Rect::from_center_size(inner.center(), size * scale);
                    egui::Image::new(&tex).corner_radius(3).paint_at(ui, fit);
                }
                None => {
                    let icon = if *set { crate::icons::Icon::ComponentSet } else { crate::icons::Icon::Component };
                    crate::icons::paint(ui.painter(), Rect::from_center_size(slot.center(), vec2(14.0, 14.0)), icon, crate::theme::COMPONENT);
                }
            }
            r.min.x + 54.0
        }
        RowVisual::PaintStyle(paint) => {
            let sw = Rect::from_center_size(slot.center(), vec2(18.0, 18.0));
            if let Some(p) = paint.as_deref() {
                crate::widgets::paint_swatch(ui.painter(), sw, p);
            }
            ui.painter().rect_stroke(sw, CornerRadius::same(4), Stroke::new(1.0, t.border), StrokeKind::Outside);
            r.min.x + 54.0
        }
        RowVisual::TextStyle(ts) => {
            ui.painter().rect_filled(slot, CornerRadius::same(4), t.field);
            ui.painter().rect_stroke(slot, CornerRadius::same(4), Stroke::new(1.0, t.border), StrokeKind::Inside);
            let tex = if ui.is_rect_visible(r) {
                let preview_ts = figcraft_doc::TextStyle { font_size: 12.0, line_height: figcraft_doc::LineHeight::Auto, ..(**ts).clone() };
                crate::font_preview::texture(ui.ctx(), &preview_ts, "Aa", font_budget)
            } else {
                None
            };
            match tex {
                Some(tex) => {
                    let inner = slot.shrink(2.0);
                    let ppp = ui.ctx().pixels_per_point().max(0.5);
                    let size = tex.size_vec2() / ppp;
                    let scale = (inner.width() / size.x.max(1.0)).min(inner.height() / size.y.max(1.0)).min(1.0);
                    let fit = Rect::from_center_size(inner.center(), size * scale);
                    ui.painter().image(tex.id(), fit, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), t.text);
                }
                None => {
                    crate::icons::paint(
                        ui.painter(),
                        Rect::from_center_size(slot.center(), vec2(14.0, 14.0)),
                        crate::icons::Icon::Text,
                        t.icon_secondary,
                    );
                }
            }
            r.min.x + 54.0
        }
        RowVisual::StyleIcon(icon) => {
            let box_r = Rect::from_center_size(slot.center(), vec2(24.0, 24.0));
            ui.painter().rect_filled(box_r, CornerRadius::same(4), t.field);
            ui.painter().rect_stroke(box_r, CornerRadius::same(4), Stroke::new(1.0, t.border), StrokeKind::Inside);
            crate::icons::paint(ui.painter(), Rect::from_center_size(box_r.center(), vec2(14.0, 14.0)), *icon, t.icon_secondary);
            r.min.x + 54.0
        }
    };
    let font = compact_label_font();
    let hint_w =
        if row.hint.is_empty() { 0.0 } else { ui.painter().layout_no_wrap(row.hint.clone(), font.clone(), t.text_secondary).size().x + 12.0 };
    let max_label_w = (r.max.x - 10.0 - hint_w - label_x).max(0.0);
    let label = crate::widgets::elide_font(ui, &row.label, max_label_w, font.clone());
    ui.painter().text(pos2(label_x, r.center().y), Align2::LEFT_CENTER, &label, font.clone(), t.text);
    if !row.hint.is_empty() {
        ui.painter().text(pos2(r.max.x - 10.0, r.center().y), Align2::RIGHT_CENTER, &row.hint, font, t.text_secondary);
    }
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
    ActionRow {
        key: format!("command:{id}"),
        label,
        hint: crate::shortcuts::shortcut(id).map(pretty_shortcut).unwrap_or_default(),
        visual: RowVisual::None,
    }
}

/// Most rows a search shows (the best matches).
const MAX_HITS: usize = 60;

/// Commands whose results the palette would discard. Their UI counterparts are
/// `designSystem.open` for `component.map` and `file.versionHistory` for `version.list`.
const DATA_ONLY: &[&str] = &["component.map", "version.list"];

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
                visual: RowVisual::Plugin(m.id.clone()),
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
            visual: RowVisual::Plugin(p.manifest.id.clone()),
        })
        .collect()
}

fn format_px(v: f64) -> String {
    if (v - v.round()).abs() < 1e-6 { format!("{}", v.round() as i64) } else { format!("{v:.1}") }
}

fn style_visual(kind: &figcraft_doc::StyleKind) -> RowVisual {
    use figcraft_doc::StyleKind;
    match kind {
        StyleKind::Paint { paints } => {
            RowVisual::PaintStyle(paints.iter().rev().find(|p| p.visible).or_else(|| paints.last()).cloned().map(Box::new))
        }
        StyleKind::Text { style, .. } => RowVisual::TextStyle(Box::new(style.clone())),
        StyleKind::Effect { .. } => RowVisual::StyleIcon(crate::icons::Icon::Effects),
        StyleKind::Grid { .. } => RowVisual::StyleIcon(crate::icons::Icon::Grid),
        StyleKind::Animation { .. } => RowVisual::StyleIcon(crate::icons::Icon::Play),
    }
}

fn style_hint(kind: &figcraft_doc::StyleKind) -> String {
    use figcraft_doc::StyleKind;
    match kind {
        StyleKind::Paint { .. } => tr("Color style").to_string(),
        StyleKind::Text { style, .. } => format!("{} {} · {}", style.font_family, format_px(style.font_size), tr("Text style")),
        StyleKind::Effect { .. } => tr("Effect style").to_string(),
        StyleKind::Grid { .. } => tr("Grid style").to_string(),
        StyleKind::Animation { .. } => tr("Animation style").to_string(),
    }
}

fn style_search_extra(kind: &figcraft_doc::StyleKind, desc: &str, lib_name: Option<&str>) -> String {
    use figcraft_doc::StyleKind;
    let kind_words = match kind {
        StyleKind::Paint { .. } => "color colour paint style",
        StyleKind::Text { .. } => "text typography font style",
        StyleKind::Effect { .. } => "effect style",
        StyleKind::Grid { .. } => "grid style",
        StyleKind::Animation { .. } => "animation style",
    };
    let font = match kind {
        StyleKind::Text { style, .. } => style.font_family.as_str(),
        _ => "",
    };
    format!("{} {desc} {kind_words} {font}", lib_name.unwrap_or(""))
}

fn show_all_in_assets_row(overflow: usize) -> ActionRow {
    ActionRow {
        key: "tab:assets".to_string(),
        label: tr("Show all in Assets").to_string(),
        hint: i18n::trf("+{count} more", &[("count", &overflow)]),
        visual: RowVisual::SlotIcon(crate::icons::Icon::Search),
    }
}

fn rank_and_cap_assets(rows: &mut Vec<ActionRow>, ql: &str, limit: usize, show_all_row: bool) {
    if !ql.is_empty() {
        rows.sort_by_cached_key(|row| (!row.label.to_lowercase().starts_with(ql), row.label.chars().count()));
    }
    let overflow = rows.len().saturating_sub(limit);
    rows.truncate(limit);
    if show_all_row && overflow > 0 {
        rows.push(show_all_in_assets_row(overflow));
    }
}

/// This file's components, its libraries' components and styles, and its own styles, filtered by
/// the query and capped at `limit` rows per section (optionally appending a `Show all in Assets`
/// row when more matches exist).
fn asset_sections(app: &FigApp, q: &str, limit: usize, show_all_row: bool) -> Vec<(String, Vec<ActionRow>)> {
    let ql = q.trim().to_lowercase();
    let Ok(doc) = app.session.doc() else { return Vec::new() };
    let mut components: Vec<ActionRow> = figcraft_engine::library::local_components(doc)
        .iter()
        .filter_map(|id| doc.node(*id))
        .filter(|n| matches(&ql, &n.name, &figcraft_engine::components::component_docs(doc, n.id).0))
        .map(|n| ActionRow {
            key: format!("component:{}", n.id.0),
            label: n.name.clone(),
            hint: tr("Component").to_string(),
            visual: RowVisual::Component { library: None, id: n.id, set: matches!(n.kind, figcraft_doc::NodeKind::ComponentSet { .. }) },
        })
        .collect();
    rank_and_cap_assets(&mut components, &ql, limit, show_all_row);
    let mut styles: Vec<ActionRow> = figcraft_engine::library::local_styles(doc)
        .filter(|s| matches(&ql, &s.name, &style_search_extra(&s.kind, &s.description, None)))
        .map(|s| ActionRow { key: format!("style:{}", s.id), label: s.name.clone(), hint: style_hint(&s.kind), visual: style_visual(&s.kind) })
        .collect();
    rank_and_cap_assets(&mut styles, &ql, limit, show_all_row);
    let mut out = Vec::new();
    if !components.is_empty() {
        out.push((tr("Components").to_string(), components));
    }
    // The published components and styles of each library enabled for the file (a built-in one
    // only once enabled), under the library's name; one not read yet, or that now holds another
    // library, offers none.
    for l in &doc.libraries.enabled {
        let Some(Ok(lib)) = app.session.libraries.cached(&l.path) else { continue };
        if lib.manifest.id != l.id {
            continue;
        }
        let mut comp_rows: Vec<ActionRow> = lib
            .manifest
            .components
            .iter()
            .filter(|a| {
                if !a.published {
                    return false;
                }
                let desc = figcraft_engine::components::component_docs(&lib.doc, a.id).0;
                matches(&ql, &a.name, &format!("{} {desc}", lib.manifest.name))
            })
            .map(|a| ActionRow {
                key: format!("library:{}/{}", a.id.0, l.id),
                label: a.name.clone(),
                hint: tr("Component").to_string(),
                visual: RowVisual::Component { library: Some(l.id.clone()), id: a.id, set: a.set },
            })
            .collect();
        let published_styles: std::collections::HashSet<&str> = lib.manifest.styles.iter().filter(|x| x.published).map(|x| x.id.as_str()).collect();
        let mut style_rows: Vec<ActionRow> = lib
            .doc
            .styles
            .iter()
            .filter(|s| published_styles.contains(s.id.as_str()))
            .filter(|s| matches(&ql, &s.name, &style_search_extra(&s.kind, &s.description, Some(&lib.manifest.name))))
            .map(|s| ActionRow {
                key: format!("libstyle:{}/{}", s.id, l.id),
                label: s.name.clone(),
                hint: style_hint(&s.kind),
                visual: style_visual(&s.kind),
            })
            .collect();
        let rows = if !ql.is_empty() {
            comp_rows.extend(style_rows);
            rank_and_cap_assets(&mut comp_rows, &ql, limit, show_all_row);
            comp_rows
        } else if comp_rows.len() + style_rows.len() > limit {
            let total = comp_rows.len() + style_rows.len();
            let style_take = style_rows.len().min(limit / 2);
            let comp_take = comp_rows.len().min(limit - style_take);
            let extra_styles = style_rows.len().min(limit - comp_take);
            comp_rows.truncate(comp_take);
            style_rows.truncate(extra_styles);
            comp_rows.extend(style_rows);
            let overflow = total.saturating_sub(comp_rows.len());
            if show_all_row && overflow > 0 {
                comp_rows.push(show_all_in_assets_row(overflow));
            }
            comp_rows
        } else {
            comp_rows.extend(style_rows);
            comp_rows
        };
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
        return Some(ActionRow { key: key.to_string(), label, hint: tr("Plugin").to_string(), visual: RowVisual::Plugin(pid.to_string()) });
    }
    if let Some(pid) = key.strip_prefix("widget:") {
        let p = app.session.prefs.plugins.iter().find(|p| p.manifest.id == pid && p.manifest.widget)?;
        if !matches(&ql, &p.manifest.name, pid) {
            return None;
        }
        return Some(ActionRow {
            key: key.to_string(),
            label: p.manifest.name.clone(),
            hint: tr("Widget").to_string(),
            visual: RowVisual::Plugin(pid.to_string()),
        });
    }
    None
}
