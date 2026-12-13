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

/// The most the font menu is tall (its search field, filter and the "Apply variable" row above the
/// list included); the list scrolls past that.
const MENU_HEIGHT: f32 = LIST_HEIGHT + 70.0;

/// Which families the font menu lists (its filter dropdown; kept while the app runs).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Filter {
    /// The installed families, recent first, and those the font store has when searching.
    #[default]
    All,
    /// The families the file's text is set in, installed or not, as the menu opened.
    InFile,
    Variable,
    /// Those installed on this computer or loaded from a file, not only built into the app.
    Installed,
    /// The font store's families that aren't installed.
    ToDownload,
}

impl Filter {
    /// The filters offered: no font store in the browser.
    const OFFERED: &[Filter] = if cfg!(target_arch = "wasm32") {
        &[Filter::All, Filter::InFile, Filter::Variable, Filter::Installed]
    } else {
        &[Filter::All, Filter::InFile, Filter::Variable, Filter::Installed, Filter::ToDownload]
    };

    fn label(self) -> &'static str {
        match self {
            Filter::All => tr("All fonts"),
            Filter::InFile => tr("In this file"),
            Filter::Variable => tr("Variable fonts"),
            Filter::Installed => tr("Installed fonts"),
            Filter::ToDownload => tr("Available to download"),
        }
    }
}

/// Whether the filter dropdown's menu is open (the font menu ignores clicks meanwhile, as they land
/// outside it).
const FILTER_OPEN: &str = "font_filter_open";

/// The filter dropdown above the font list; returns the filter picked, else `filter`.
fn filter_dropdown(ui: &mut Ui, filter: Filter, search: Id) -> Filter {
    let resp = widgets::dropdown(ui, filter.label(), ui.available_width(), None).on_hover_text(tr("Filter fonts"));
    // Open by its own flag: egui keeps one popup open by memory, and that one is the font menu.
    let open_id = Id::unique(FILTER_OPEN);
    let mut open = ui.data(|d| d.get_temp::<bool>(open_id)).unwrap_or(false) != resp.clicked();
    let mut picked = None;
    egui::Popup::menu(&resp).width(resp.rect.width()).style(crate::right::menu_style).open_bool(&mut open).show(|ui| {
        for f in Filter::OFFERED {
            if crate::right::menu_check(ui, *f == filter, f.label(), "") {
                picked = Some(*f);
            }
        }
    });
    if picked.is_some() {
        // Enter or Space picks without a click, which is what closes a popup by itself.
        open = false;
        // Back to the search field: Up, Down and Enter go on through the font list from there.
        ui.memory_mut(|m| m.request_focus(search));
    }
    ui.data_mut(|d| d.insert_temp(open_id, open));
    // The dropdown tells its menu open by egui's popup memory, which this one doesn't use.
    crate::a11y::combo(&resp, "", filter.label(), open);
    picked.unwrap_or(filter)
}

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
/// (the caller downloads one picked from there). A filter dropdown under the search field narrows
/// the list to the families `doc` uses, variable, installed or available to download ones.
/// `before_search` draws the rows above the search field and returns true when one
/// of them handled the menu (it closed it). None while the menu is closed.
///
/// The search field and those rows stay in place; only the list scrolls. Headers ("Recent",
/// "All fonts") are as tall as family rows, so the list is uniform and virtualised.
pub(crate) fn font_picker(
    ui: &Ui,
    anchor: &egui::Response,
    current: Option<&str>,
    width: f32,
    doc: Option<&figcraft_doc::Document>,
    before_search: impl FnOnce(&mut Ui) -> bool,
) -> Option<FontPick> {
    picker(ui, anchor, current, width, before_search, true, doc)
}

/// [`font_picker`] of the installed families only, without filters: searching doesn't list the
/// font store's, so whatever is picked is installed.
pub(crate) fn installed_font_picker(ui: &Ui, anchor: &egui::Response, current: Option<&str>, width: f32) -> Option<FontPick> {
    picker(ui, anchor, current, width, |_| false, false, None)
}

/// [`font_picker`]; with `store`, the filters (In this file lists `doc`'s families) and the font
/// store's families in search results.
fn picker(
    ui: &Ui,
    anchor: &egui::Response,
    current: Option<&str>,
    width: f32,
    before_search: impl FnOnce(&mut Ui) -> bool,
    store: bool,
    doc: Option<&figcraft_doc::Document>,
) -> Option<FontPick> {
    let t = Tokens::get(ui.ctx());
    let just_opened = anchor.clicked();
    let hi_id = Id::unique("font_highlight");
    let q_id = Id::unique("font_query");
    let search_id = Id::unique("font_search");
    let filter_id = Id::unique("font_filter");
    let filter_open = Id::unique(FILTER_OPEN);
    let in_file_id = Id::unique("font_in_file");
    if just_opened {
        ui.data_mut(|d| d.remove::<bool>(filter_open));
        // Worked out as the menu opens: hovering a family previews it in the document, which
        // would change this list under the pointer.
        if store {
            let in_file = doc.map(figcraft_engine::fonts::families).unwrap_or_default();
            ui.data_mut(|d| d.insert_temp(in_file_id, in_file));
        }
    }
    let filtering = ui.data(|d| d.get_temp::<bool>(filter_open)).unwrap_or(false);
    crate::combo_menu::Menu::new(ui, anchor)
        .height(MENU_HEIGHT)
        .close_behavior(if filtering { egui::PopupCloseBehavior::IgnoreClicks } else { egui::PopupCloseBehavior::CloseOnClickOutside })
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
                // Taken before the search field sees them (it would move its cursor), unless the
                // filter's menu is open: they move through that.
                let step = if filtering {
                    0
                } else {
                    ui.input_mut(|i| {
                        i.count_and_consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown) as i64
                            - i.count_and_consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp) as i64
                    })
                };
                let (field, _) = ui.allocate_exact_size(vec2(ui.available_width(), widgets::FIELD_H), egui::Sense::hover());
                let search = widgets::search_box(ui, field, search_id, &mut q, tr("Search fonts"));
                if just_opened {
                    search.request_focus();
                }
                ui.data_mut(|d| d.insert_temp(q_id, q.clone()));
                let mut filter = Filter::All;
                if store {
                    let was = ui.data(|d| d.get_temp::<Filter>(filter_id)).unwrap_or_default();
                    filter = filter_dropdown(ui, was, search.id);
                    if filter != was {
                        // Up and Down start again in the new list.
                        ui.data_mut(|d| {
                            d.insert_temp(filter_id, filter);
                            d.remove::<(String, usize)>(hi_id);
                        });
                    }
                    if filter == Filter::Variable && figcraft_text::has_unread_browser_fonts() {
                        // Not shown as non-variable without saying so.
                        widgets::label(ui, tr("Fonts from this computer show here once text uses them"), t.text_tertiary);
                    }
                }
                let ql = q.trim().to_lowercase();
                let all = figcraft_text::family_names();
                let listed = match filter {
                    Filter::All => None,
                    Filter::InFile => Some(
                        ui.data(|d| d.get_temp::<Vec<String>>(in_file_id))
                            .unwrap_or_else(|| doc.map(figcraft_engine::fonts::families).unwrap_or_default()),
                    ),
                    Filter::Variable => Some(figcraft_text::variable_families()),
                    Filter::Installed => Some(figcraft_text::installed_families()),
                    Filter::ToDownload => Some(Vec::new()),
                };
                let matches: Vec<String> =
                    listed.as_deref().unwrap_or(&all).iter().filter(|f| ql.is_empty() || f.to_lowercase().contains(&ql)).cloned().collect();
                let in_store = match filter {
                    Filter::All if store && !ql.is_empty() => downloadable(ui, &ql, all.len()),
                    Filter::ToDownload => downloadable(ui, &ql, all.len()),
                    _ => Vec::new(),
                };
                let mut rows: Vec<PickRow> = Vec::new();
                if ql.is_empty() && filter == Filter::All {
                    let recent: Vec<String> =
                        recent_families(ui.ctx()).into_iter().filter(|f| all.iter().any(|a| a.eq_ignore_ascii_case(f))).collect();
                    if !recent.is_empty() {
                        rows.push(PickRow::Header(tr("Recent")));
                        rows.extend(recent.into_iter().map(PickRow::Family));
                        rows.push(PickRow::Header(tr("All fonts")));
                    }
                }
                if matches.is_empty() && in_store.is_empty() {
                    widgets::label(ui, tr("No fonts match"), t.text_tertiary);
                    return Header::default();
                }
                rows.extend(matches.into_iter().map(PickRow::Family));
                let store_from = rows.len();
                if !in_store.is_empty() {
                    // The filter names them already.
                    if filter == Filter::All {
                        rows.push(PickRow::Header(tr("Available to download")));
                    }
                    rows.extend(in_store.into_iter().map(PickRow::Family));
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
                // Enter in the search field gives up its focus; Tab to the filter dropdown hands
                // it on, and an Enter there is the dropdown's.
                let enter_in_search = search.lost_focus() && ui.memory(|m| m.focused().is_none());
                if enter_in_search && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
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
                                // The bright fill alone is faint on a light popup: enhanced contrast edges it.
                                crate::widgets::paint_filled_edge(ui, rect, 5, &t);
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

#[cfg(test)]
mod tests {
    use super::*;

    const FIELD: Rect = Rect { min: pos2(10.0, 10.0), max: pos2(210.0, 34.0) };

    /// A frame with the font menu's field (and the menu, once open): the family picked, and what
    /// was drawn.
    fn frame(ctx: &egui::Context, doc: &figcraft_doc::Document, events: Vec<egui::Event>) -> (Option<String>, Vec<egui::epaint::ClippedShape>) {
        let mut picked = None;
        let mut shown = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
            let resp = ui.interact(FIELD, Id::unique("filter_field"), Sense::click());
            picked = font_picker(ui, &resp, None, 240.0, Some(doc), |_| false).and_then(|p| p.picked);
        });
        shown.textures_delta.clear();
        (picked, std::mem::take(&mut shown.shapes))
    }

    /// Moves to `at` and clicks there (a frame each).
    fn click(ctx: &egui::Context, doc: &figcraft_doc::Document, at: egui::Pos2) -> (Option<String>, Vec<egui::epaint::ClippedShape>) {
        let button =
            |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        frame(ctx, doc, vec![egui::Event::PointerMoved(at)]);
        frame(ctx, doc, vec![button(true)]);
        let released = frame(ctx, doc, vec![button(false)]);
        // A menu the click opened draws from the next frame.
        let (_, shown) = frame(ctx, doc, vec![]);
        (released.0, shown)
    }

    /// Where `text` was drawn.
    fn drawn_at(shapes: &[egui::epaint::ClippedShape], text: &str) -> Option<egui::Pos2> {
        fn walk(shape: &egui::Shape, text: &str) -> Option<egui::Pos2> {
            match shape {
                egui::Shape::Text(t) if t.galley.text().trim() == text => Some(t.pos + t.galley.rect.center().to_vec2()),
                egui::Shape::Vec(v) => v.iter().find_map(|s| walk(s, text)),
                _ => None,
            }
        }
        shapes.iter().find_map(|c| walk(&c.shape, text))
    }

    /// Opens the font menu under the filter `filter` and presses Enter: the family it picks (the
    /// list's first).
    fn first_listed(filter: Filter, doc: &figcraft_doc::Document) -> Option<String> {
        let ctx = egui::Context::default();
        ctx.data_mut(|d| d.insert_temp(Id::unique("font_filter"), filter));
        frame(&ctx, doc, vec![]);
        click(&ctx, doc, FIELD.center());
        let enter = egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        frame(&ctx, doc, vec![enter]).0
    }

    fn doc_with_text() -> figcraft_engine::Session {
        figcraft_text::scan_system_fonts();
        let mut s = figcraft_engine::Session::new();
        let made = s.execute("text.create", &serde_json::json!({"text": "Ag", "x": 0, "y": 0, "props": {"fontFamily": "FigCraft Missing Filter"}}));
        assert!(made.is_ok(), "{made:?}");
        s
    }

    #[test]
    fn filters_narrow_the_list() {
        let s = doc_with_text();
        let doc = s.doc().unwrap();
        let in_file = figcraft_engine::fonts::families(doc);
        let picked = first_listed(Filter::InFile, doc);
        assert!(picked.as_ref().is_some_and(|f| in_file.contains(f)), "{picked:?} of {in_file:?}");
        let variable = figcraft_text::variable_families();
        let picked = first_listed(Filter::Variable, doc);
        assert_eq!(picked.is_some(), !variable.is_empty());
        assert!(picked.is_none_or(|f| variable.contains(&f)));
    }

    /// Picking a filter from its dropdown keeps the font menu open, on the new list.
    #[test]
    fn the_filter_dropdown_keeps_the_menu_open() {
        let s = doc_with_text();
        let doc = s.doc().unwrap();
        let ctx = egui::Context::default();
        frame(&ctx, doc, vec![]);
        let (_, shown) = click(&ctx, doc, FIELD.center());
        let dropdown = drawn_at(&shown, tr("All fonts")).expect("the filter dropdown shows All fonts");
        let (_, shown) = click(&ctx, doc, dropdown);
        let item = drawn_at(&shown, tr("In this file")).expect("its menu lists In this file");
        let (_, shown) = click(&ctx, doc, item);
        assert_eq!(ctx.data(|d| d.get_temp::<Filter>(Id::unique("font_filter"))), Some(Filter::InFile));
        assert!(drawn_at(&shown, "FigCraft Missing Filter").is_some(), "the menu stays open, listing the file's fonts");
        assert!(drawn_at(&shown, tr("Variable fonts")).is_none(), "the filter's menu closes");
        // A click outside closes the font menu as before.
        let (_, shown) = click(&ctx, doc, pos2(600.0, 500.0));
        assert!(drawn_at(&shown, tr("In this file")).is_none());
    }

    fn key(key: egui::Key) -> egui::Event {
        egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }
    }

    /// With enhanced contrast in either theme, the family Down highlights (Enter's pick, while the
    /// search field keeps the keyboard) is edged 3:1 apart from the popup, and its name reads on
    /// the highlight.
    #[test]
    fn the_highlighted_family_stands_out_with_enhanced_contrast() {
        use egui::Color32;
        let c = |x: Color32| figcraft_color::Color::new(f32::from(x.r()) / 255.0, f32::from(x.g()) / 255.0, f32::from(x.b()) / 255.0, 1.0);
        let s = doc_with_text();
        let doc = s.doc().unwrap();
        for t in [crate::theme::Tokens::light_contrast(), crate::theme::Tokens::dark_contrast()] {
            let ctx = crate::framework::headless_context();
            crate::theme::apply_with(&ctx, t, true);
            ctx.data_mut(|d| d.insert_temp(Id::unique("font_filter"), Filter::InFile));
            frame(&ctx, doc, vec![]);
            click(&ctx, doc, FIELD.center());
            frame(&ctx, doc, vec![key(egui::Key::ArrowDown)]);
            let (_, shown) = frame(&ctx, doc, vec![]);
            let shapes = crate::live_tests::flat(&shown);
            let row = shapes
                .iter()
                .find_map(|s| match s {
                    egui::Shape::Rect(r) if r.fill == t.accent => Some(r.rect),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("dark {}: a family is highlighted", t.dark));
            let edge = shapes
                .iter()
                .find_map(|s| match s {
                    egui::Shape::Rect(r) if r.rect == row && r.fill == Color32::TRANSPARENT && r.stroke.width > 0.0 => Some(r.stroke.color),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("dark {}: the highlighted family is edged", t.dark));
            let ratio = c(edge).contrast(c(t.panel));
            assert!(ratio >= 3.0, "dark {}: the highlight's edge {edge:?} on the popup is {ratio:.2}:1", t.dark);
            let ratio = c(t.accent_on).contrast(c(t.accent));
            assert!(ratio >= 4.5, "dark {}: the family's name on the highlight is {ratio:.2}:1", t.dark);
        }
    }

    /// Hovering a family previews it in the document: In this file keeps listing what the file used
    /// as the menu opened, so the rows don't move under the pointer.
    #[test]
    fn a_preview_does_not_change_the_in_this_file_list() {
        let before = doc_with_text();
        let mut previewed = doc_with_text();
        let id = previewed.doc().unwrap().nodes().find(|n| matches!(n.kind, figcraft_doc::NodeKind::Text(_))).map(|n| n.id).unwrap();
        if let figcraft_doc::NodeKind::Text(t) = &mut previewed.doc_mut().unwrap().get_mut(id).unwrap().kind {
            t.style.font_family = "FigCraft Previewed".into();
        }
        let ctx = egui::Context::default();
        ctx.data_mut(|d| d.insert_temp(Id::unique("font_filter"), Filter::InFile));
        frame(&ctx, before.doc().unwrap(), vec![]);
        click(&ctx, before.doc().unwrap(), FIELD.center());
        let (_, shown) = frame(&ctx, previewed.doc().unwrap(), vec![]);
        assert!(drawn_at(&shown, "FigCraft Missing Filter").is_some(), "the file's font stays listed");
        assert!(drawn_at(&shown, "FigCraft Previewed").is_none(), "the previewed font doesn't join the list");
    }

    /// The filter's menu works from the keyboard: Tab to the dropdown, Enter opens it, Tab to a
    /// filter and Enter picks it; its menu closes and the font menu stays open on the new list.
    #[test]
    fn a_filter_is_picked_from_the_keyboard() {
        let s = doc_with_text();
        let doc = s.doc().unwrap();
        let ctx = egui::Context::default();
        frame(&ctx, doc, vec![]);
        click(&ctx, doc, FIELD.center());
        frame(&ctx, doc, vec![key(egui::Key::Tab)]);
        frame(&ctx, doc, vec![key(egui::Key::Enter)]);
        let (_, shown) = frame(&ctx, doc, vec![]);
        assert!(drawn_at(&shown, tr("In this file")).is_some(), "Enter opens the filter's menu");
        frame(&ctx, doc, vec![key(egui::Key::Tab)]);
        frame(&ctx, doc, vec![key(egui::Key::Tab)]);
        frame(&ctx, doc, vec![key(egui::Key::Enter)]);
        let (_, shown) = frame(&ctx, doc, vec![]);
        assert_eq!(ctx.data(|d| d.get_temp::<Filter>(Id::unique("font_filter"))), Some(Filter::InFile));
        assert_eq!(ctx.data(|d| d.get_temp::<bool>(Id::unique(FILTER_OPEN))), Some(false), "the filter's menu closes");
        assert!(drawn_at(&shown, tr("Variable fonts")).is_none());
        assert!(drawn_at(&shown, "FigCraft Missing Filter").is_some(), "the font menu stays open on the new list");
        // Focus is back in the search field: Down highlights the list's first family, and Enter
        // picks that one.
        let in_file = figcraft_engine::fonts::families(doc);
        frame(&ctx, doc, vec![key(egui::Key::ArrowDown)]);
        let (picked, _) = frame(&ctx, doc, vec![key(egui::Key::Enter)]);
        assert_eq!(picked.as_ref(), in_file.first(), "Enter picks the highlighted family");
    }
}
