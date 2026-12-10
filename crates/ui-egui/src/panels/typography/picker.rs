use super::{Align2, CornerRadius, Icon, Id, Rect, Sense, Tokens, Ui, icons, pos2, regular, semibold, tr, vec2, widgets};

// ---- Font picker ----

const RECENT_KEY: &str = "figcraft_recent_fonts";

const ROW: f32 = 26.0;

/// The font list's tallest (it scrolls past that).
const LIST_HEIGHT: f32 = 380.0;

/// Return the persisted list of recently used font families.
fn recent_families(ctx: &egui::Context) -> Vec<String> {
    ctx.data_mut(|d| d.get_persisted::<Vec<String>>(Id::unique(RECENT_KEY))).unwrap_or_default()
}

/// Remember a font family at the front of the recent list, removing an earlier
/// case-insensitive match and keeping at most eight entries.
pub(super) fn remember_family(ctx: &egui::Context, family: &str) {
    ctx.data_mut(|d| {
        let v = d.get_persisted_mut_or_default::<Vec<String>>(Id::unique(RECENT_KEY));
        v.retain(|f| !f.eq_ignore_ascii_case(family));
        v.insert(0, family.to_string());
        v.truncate(8);
    });
}

enum PickRow {
    Header(&'static str),
    Family(String),
}

/// What the family list did this frame.
#[derive(Default)]
pub(crate) struct FontPick {
    /// The family clicked, or the one Enter picked.
    pub picked: Option<String>,
    /// The family Up and Down are on (Enter picks it); None on one that isn't installed.
    pub highlighted: Option<String>,
    /// The family the pointer is over (the caller previews it on the canvas).
    pub hovered: Option<String>,
}

/// The most the font menu is tall (its search field and the "Apply variable" row above the list
/// included); the list scrolls past that.
const MENU_HEIGHT: f32 = LIST_HEIGHT + 40.0;

/// What the menu's header worked out for its list.
#[derive(Default)]
struct Header {
    rows: Vec<PickRow>,
    /// The row Up and Down are on.
    hi: Option<usize>,
    /// The rows Up and Down moved this frame (the list scrolls to the row they are on).
    step: i64,
    /// Enter picked this family.
    entered: Option<String>,
    /// The rows from here on are families the font store has that aren't installed.
    store_from: usize,
}

/// The font store's families with `q` in their name that aren't installed, worked out again only
/// when the search or the number of installed families changes.
fn downloadable(ui: &Ui, q: &str, installed: usize) -> Vec<String> {
    let id = Id::unique("font_store_matches");
    let key = (q.to_string(), installed);
    if let Some((k, found)) = ui.data(|d| d.get_temp::<((String, usize), Vec<String>)>(id))
        && k == key
    {
        return found;
    }
    let found = figcraft_engine::fonts::downloadable(q);
    ui.data_mut(|d| d.insert_temp(id, (key, found.clone())));
    found
}

/// The searchable family menu under `anchor`: click a family, or step through it with Up and Down
/// and press Enter. Hovering a family previews it on the canvas (closing without picking restores
/// the original). Searching also lists the free families the font store has that aren't installed
/// (the caller downloads one picked from there). `before_search` draws the rows above the search field and returns true when one
/// of them handled the menu (it closed it). None while the menu is closed.
///
/// The search field and those rows stay in place; only the list scrolls. Headers ("Recent",
/// "All fonts") are as tall as family rows, so the list is uniform and virtualised.
pub(crate) fn font_picker(
    ui: &Ui,
    anchor: &egui::Response,
    current: Option<&str>,
    width: f32,
    before_search: impl FnOnce(&mut Ui) -> bool,
) -> Option<FontPick> {
    picker(ui, anchor, current, width, before_search, true)
}

/// [`font_picker`] of the installed families only: searching doesn't list the font store's, so
/// whatever is picked is installed.
pub(crate) fn installed_font_picker(ui: &Ui, anchor: &egui::Response, current: Option<&str>, width: f32) -> Option<FontPick> {
    picker(ui, anchor, current, width, |_| false, false)
}

/// [`font_picker`], with the font store's families in search results when `store` is set.
fn picker(
    ui: &Ui,
    anchor: &egui::Response,
    current: Option<&str>,
    width: f32,
    before_search: impl FnOnce(&mut Ui) -> bool,
    store: bool,
) -> Option<FontPick> {
    let t = Tokens::get(ui.ctx());
    let just_opened = anchor.clicked();
    let hi_id = Id::unique("font_highlight");
    let q_id = Id::unique("font_query");
    let search_id = Id::unique("font_search");
    crate::combo_menu::Menu::new(ui, anchor)
        .height(MENU_HEIGHT)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .style(crate::right::menu_style)
        .show_rows_with_header(
            |ui| {
                // The menu is at least `width` wide, even under a narrower field.
                ui.set_min_width(width);
                if before_search(ui) {
                    return Header::default();
                }
                let mut q: String = ui.data(|d| d.get_temp(q_id)).unwrap_or_default();
                if just_opened {
                    q.clear();
                    ui.data_mut(|d| d.remove::<(String, usize)>(hi_id));
                }
                // Taken before the search field sees them (it would move its cursor).
                let step = ui.input_mut(|i| {
                    i.count_and_consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown) as i64
                        - i.count_and_consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp) as i64
                });
                let (field, _) = ui.allocate_exact_size(vec2(ui.available_width(), widgets::FIELD_H), egui::Sense::hover());
                let search = widgets::search_box(ui, field, search_id, &mut q, tr("Search fonts"));
                if just_opened {
                    search.request_focus();
                }
                ui.data_mut(|d| d.insert_temp(q_id, q.clone()));
                let ql = q.trim().to_lowercase();
                let all = figcraft_text::family_names();
                let matches: Vec<String> = all.iter().filter(|f| ql.is_empty() || f.to_lowercase().contains(&ql)).cloned().collect();
                let store = if ql.is_empty() || !store { Vec::new() } else { downloadable(ui, &ql, all.len()) };
                let mut rows: Vec<PickRow> = Vec::new();
                if ql.is_empty() {
                    let recent: Vec<String> =
                        recent_families(ui.ctx()).into_iter().filter(|f| all.iter().any(|a| a.eq_ignore_ascii_case(f))).collect();
                    if !recent.is_empty() {
                        rows.push(PickRow::Header(tr("Recent")));
                        rows.extend(recent.into_iter().map(PickRow::Family));
                        rows.push(PickRow::Header(tr("All fonts")));
                    }
                }
                if matches.is_empty() && store.is_empty() {
                    widgets::label(ui, tr("No fonts match"), t.text_tertiary);
                    return Header::default();
                }
                rows.extend(matches.into_iter().map(PickRow::Family));
                let store_from = rows.len();
                if !store.is_empty() {
                    rows.push(PickRow::Header(tr("Available to download")));
                    rows.extend(store.into_iter().map(PickRow::Family));
                }
                let family = |i: usize| match rows.get(i) {
                    Some(PickRow::Family(f)) => Some(f.clone()),
                    _ => None,
                };
                // A new search starts again; the first step starts from the current family.
                let mut hi = ui.data(|d| d.get_temp::<(String, usize)>(hi_id)).filter(|(hq, _)| *hq == q).map(|(_, i)| i);
                if step != 0 {
                    let next = |i: usize| if step > 0 { i.checked_add(1) } else { i.checked_sub(1) };
                    let mut from = hi
                        .or_else(|| rows.iter().rposition(|r| matches!(r, PickRow::Family(f) if current.is_some_and(|c| c.eq_ignore_ascii_case(f)))));
                    for _ in 0..step.unsigned_abs() {
                        let mut at = match from {
                            Some(i) => next(i),
                            None if step > 0 => Some(0),
                            None => rows.len().checked_sub(1),
                        };
                        // Past the headers; at either end it stays where it was.
                        while let Some(i) = at.filter(|i| *i < rows.len() && family(*i).is_none()) {
                            at = next(i);
                        }
                        if let Some(i) = at.filter(|i| family(*i).is_some()) {
                            from = Some(i);
                            hi = Some(i);
                        }
                    }
                }
                match hi {
                    Some(i) => ui.data_mut(|d| {
                        d.insert_temp(hi_id, (q.clone(), i));
                    }),
                    None => ui.data_mut(|d| d.remove::<(String, usize)>(hi_id)),
                }
                let mut entered = None;
                if search.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    let first = rows.iter().find_map(|r| match r {
                        PickRow::Family(f) => Some(f.clone()),
                        PickRow::Header(_) => None,
                    });
                    entered = hi.and_then(family).or(first);
                    ui.close();
                }
                Header { rows, hi, step, entered, store_from }
            },
            ROW,
            |h| h.rows.len(),
            |ui, range, h| {
                if let Some(f) = h.entered {
                    return FontPick { picked: Some(f), highlighted: None, hovered: None };
                }
                if let (Some(i), true) = (h.hi, h.step != 0) {
                    // Scrolled just enough to show the row Up or Down moved to; it may be out of
                    // the range laid out, so its rect comes from the list's top.
                    let stride = ROW + ui.spacing().item_spacing.y;
                    let top = ui.max_rect().top() - range.start as f32 * stride + i as f32 * stride;
                    ui.scroll_to_rect(Rect::from_min_size(pos2(ui.max_rect().left(), top), vec2(ui.max_rect().width(), ROW)), None);
                }
                let mut budget = 4;
                let mut picked = None;
                let mut hovered_family = None;
                let hi = h.hi;
                for (i, r) in h.rows.iter().enumerate().skip(range.start).take(range.len()) {
                    let w = ui.available_width();
                    let (rect, resp) =
                        ui.allocate_exact_size(vec2(w, ROW), if matches!(r, PickRow::Family(_)) { Sense::click() } else { Sense::hover() });
                    match r {
                        PickRow::Header(label) => {
                            ui.painter().text(pos2(rect.min.x + 8.0, rect.center().y), Align2::LEFT_CENTER, *label, semibold(10.5), t.text_secondary);
                        }
                        PickRow::Family(f) => {
                            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, f.as_str()));
                            let hovered = resp.hovered() || hi == Some(i);
                            if hovered {
                                ui.painter().rect_filled(rect, CornerRadius::same(5), t.accent);
                            }
                            let col = if hovered { t.accent_on } else { t.text };
                            if current.is_some_and(|c| c.eq_ignore_ascii_case(f)) {
                                icons::paint(
                                    ui.painter(),
                                    Rect::from_center_size(pos2(rect.min.x + 10.0, rect.center().y), vec2(12.0, 12.0)),
                                    Icon::Check,
                                    col,
                                );
                            }
                            let text_min = pos2(rect.min.x + 22.0, rect.min.y);
                            let in_store = i >= h.store_from;
                            if in_store {
                                // Not installed: no preview, and where it downloads from.
                                let source = figcraft_engine::fonts::source(f).unwrap_or_default();
                                let dim = if hovered { t.accent_on } else { t.text_tertiary };
                                ui.painter().text(pos2(rect.max.x - 8.0, rect.center().y), Align2::RIGHT_CENTER, source, regular(10.5), dim);
                            }
                            let preview = if in_store { None } else { crate::font_preview::family(ui.ctx(), f, 13.0, &mut budget) };
                            match preview {
                                Some(tex) => {
                                    crate::font_preview::paint(
                                        ui.painter(),
                                        &tex,
                                        pos2(text_min.x, rect.center().y),
                                        rect.max.x - text_min.x - 6.0,
                                        ROW,
                                        col,
                                    );
                                }
                                None => {
                                    ui.painter().text(pos2(text_min.x, rect.center().y), Align2::LEFT_CENTER, f, regular(12.0), col);
                                }
                            }
                            if resp.clicked() {
                                picked = Some(f.clone());
                                ui.close();
                            }
                            if resp.hovered() && !in_store {
                                hovered_family = Some(f.clone());
                            }
                        }
                    }
                }
                // A family that isn't installed has nothing to preview.
                let highlighted = hi.filter(|i| *i < h.store_from).and_then(|i| match h.rows.get(i) {
                    Some(PickRow::Family(f)) => Some(f.clone()),
                    _ => None,
                });
                FontPick { highlighted, picked, hovered: hovered_family }
            },
        )
}
