//! Boards in the UI, continued: the toolbar's templates picker (a popover of the board templates,
//! each with a picture of itself, a table, your own templates, and a button that saves the
//! selection as one) and the table's part of the bar over the selection (add or remove a row or a
//! column).

use std::collections::HashMap;

use egui::{Align2, CornerRadius, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use figcraft_engine::board_templates::TEMPLATES;
use serde_json::json;

use crate::FigApp;
use crate::a11y;
use crate::i18n::tr;
use crate::icons::{self, Icon};
use crate::theme::{Tokens, regular};
use crate::toolbar::tool_cell;

/// The picker's key while it is open (`app.ui.tool_flyout`).
const KEY: &str = "board_templates";
const CARD: egui::Vec2 = vec2(136.0, 104.0);
const PICTURE_H: f32 = 76.0;
const COLUMNS: usize = 3;
const PAD: f32 = 10.0;
const GAP: f32 = 8.0;
const TITLE_H: f32 = 26.0;

/// The templates button at `at` (its left edge, the toolbar's middle) and, while open, its picker
/// above the toolbar (whose top is `top`). The button's right edge: the toolbar puts the next
/// button a GAP after it.
pub(crate) fn button(app: &mut FigApp, ui: &mut Ui, at: Pos2, top: f32, t: &Tokens) -> f32 {
    let r = Rect::from_min_size(pos2(at.x, at.y - 16.0), vec2(32.0, 32.0));
    let open = app.ui.tool_flyout == Some(KEY);
    let resp = tool_cell(ui, t, r, "board_templates", Icon::Templates, open, tr("Templates"));
    if open {
        a11y::popup(&mut app.ui.nav, resp.id, area_id());
    }
    if resp.clicked() {
        app.ui.tool_flyout = if open { None } else { Some(KEY) };
        if !open {
            // Your own templates may have been saved over since: their pictures are drawn again.
            ui.ctx().data_mut(|d| d.get_temp_mut_or_default::<Pictures>(area_id()).own.clear());
        }
    }
    if app.ui.tool_flyout == Some(KEY) {
        picker(app, ui, r, top - 8.0, t);
    }
    r.max.x
}

fn area_id() -> egui::Id {
    egui::Id::unique("board_templates_area")
}

/// A template's picture: the template (built-in `id`, or your own called `own`) built on a board
/// of its own and drawn small.
fn picture(ctx: &egui::Context, session: &figcraft_engine::Session, id: &str, own: bool) -> Option<egui::TextureHandle> {
    let doc = if own { figcraft_engine::board_own_templates::preview(session, id) } else { figcraft_engine::board_templates::preview(id) }.ok()?;
    let layers = doc.node(doc.first_page()?)?.children.clone();
    let b = layers.iter().filter_map(|l| figcraft_render::export_bounds(&doc, *l)).reduce(|a, b| a.union(b))?;
    if !(b.width() > 0.0 && b.height() > 0.0) {
        return None;
    }
    let fit = (f64::from(CARD.x - 16.0) / b.width()).min(f64::from(PICTURE_H - 12.0) / b.height());
    let pix = figcraft_render::render_area(&doc, &layers, b, (fit * f64::from(ctx.pixels_per_point())).min(1.0))?;
    let image = crate::render_worker::screen_image(&pix, doc.color_profile);
    Some(ctx.load_texture(format!("board-template-{}-{id}", if own { "own" } else { "built-in" }), image, egui::TextureOptions::LINEAR))
}

/// The templates' pictures, drawn the first time the picker shows each; your own ones (keyed by
/// name) are drawn again each time it opens, as one may have been saved over since.
#[derive(Clone, Default)]
struct Pictures {
    built_in: HashMap<&'static str, Option<egui::TextureHandle>>,
    own: HashMap<String, Option<egui::TextureHandle>>,
}

/// What a card in the picker places.
enum Card<'a> {
    BuiltIn(&'static figcraft_engine::board_templates::BoardTemplate),
    Table,
    /// Your template listed as `id`, and whether it can't be read (then it can only be deleted).
    Own(&'a str, bool),
}

/// What the picker was asked to do this frame.
enum Picked {
    Place(&'static str, serde_json::Value),
    Delete(String),
    Save,
}

const FOOTER_H: f32 = 36.0;

/// The picker: a card for each template and one for a table, then a card for each of your own
/// templates, and a button that saves the selection as one; its bottom at `bottom`, from the
/// button `anchor`'s right edge leftwards, or mirrored from its left edge rightwards (inside the
/// canvas).
fn picker(app: &mut FigApp, ui: &mut Ui, anchor: Rect, bottom: f32, t: &Tokens) {
    let ctx = ui.ctx().clone();
    let mut pictures: Pictures = ctx.data(|d| d.get_temp(area_id())).unwrap_or_default();
    // Each as `board.templates` lists it: one without a name under its `#n` id, so it can be deleted.
    let own: Vec<(String, bool)> = figcraft_engine::board_own_templates::list(&app.session)
        .iter()
        .map(|t| (t["id"].as_str().unwrap_or_default().to_string(), t.get("warning").is_some()))
        .collect();
    for tpl in TEMPLATES {
        pictures.built_in.entry(tpl.id).or_insert_with(|| picture(&ctx, &app.session, tpl.id, false));
    }
    for (name, unreadable) in &own {
        if !unreadable && !pictures.own.contains_key(name) {
            pictures.own.insert(name.clone(), picture(&ctx, &app.session, name, true));
        }
    }
    let built_in_rows = (TEMPLATES.len() + 1).div_ceil(COLUMNS);
    let own_rows = own.len().div_ceil(COLUMNS);
    let rows_h = |rows: usize| rows as f32 * (CARD.y + GAP);
    let own_h = if own.is_empty() { 0.0 } else { TITLE_H + rows_h(own_rows) };
    let size = vec2(COLUMNS as f32 * (CARD.x + GAP) - GAP + 2.0 * PAD, TITLE_H + rows_h(built_in_rows) + own_h + FOOTER_H + 2.0 * PAD - GAP);
    let canvas = app.canvas.rect;
    // Mirrored, from the button's left edge rightwards, over the tools that follow it.
    let start = if app.ui.mirrored { anchor.min.x } else { anchor.max.x - size.x };
    let x = start.min(canvas.max.x - size.x - 8.0).max(canvas.min.x + 8.0);
    let has_selection = !app.session.selection().is_empty();
    let mut picked = None;
    // At most the room above the toolbar (at least one row of cards): your templates scroll past it.
    let shown_h = size.y.min(bottom - canvas.min.y - 8.0).max(TITLE_H + CARD.y + 2.0 * PAD);
    egui::Area::new(area_id()).fixed_pos(pos2(x, bottom - shown_h)).order(egui::Order::Foreground).show(&ctx, |ui| {
        let frame = Rect::from_min_size(ui.cursor().min, vec2(size.x, shown_h));
        a11y::container_bounds(ui, frame);
        ui.painter().rect_filled(frame, CornerRadius::same(crate::theme::MENU_RADIUS), t.menu);
        egui::ScrollArea::vertical().id_salt("board_templates_scroll").max_height(shown_h).min_scrolled_height(shown_h).show(ui, |ui| {
            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
            let heading = |ui: &Ui, y: f32, text: &str| {
                ui.painter().text(pos2(rect.min.x + PAD + 2.0, y + 8.0), Align2::LEFT_CENTER, text, crate::theme::semibold(12.0), t.menu_text);
            };
            heading(ui, rect.min.y + PAD, tr("Templates"));
            let grid_at = |top: f32, i: usize| {
                let (col, row) = (i % COLUMNS, i / COLUMNS);
                Rect::from_min_size(pos2(rect.min.x + PAD + col as f32 * (CARD.x + GAP), top + row as f32 * (CARD.y + GAP)), CARD)
            };
            let top = rect.min.y + PAD + TITLE_H;
            let built_in = TEMPLATES.iter().map(Card::BuiltIn).chain([Card::Table]);
            for (i, card) in built_in.enumerate() {
                if let Some(pick) = card_ui(ui, t, &pictures, grid_at(top, i), i, &card) {
                    picked = Some(pick);
                }
            }
            let mut y = top + rows_h(built_in_rows);
            if !own.is_empty() {
                heading(ui, y, tr("Your templates"));
                y += TITLE_H;
                for (i, (name, unreadable)) in own.iter().enumerate() {
                    if let Some(pick) = card_ui(ui, t, &pictures, grid_at(y, i), TEMPLATES.len() + 1 + i, &Card::Own(name, *unreadable)) {
                        picked = Some(pick);
                    }
                }
                y += rows_h(own_rows);
            }
            // Save the selection as a template (it asks for a name).
            let mut footer = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(pos2(rect.min.x + PAD, y), rect.max - vec2(PAD, PAD))));
            // A menu row: the picker's own text and hover colours, dimmed while nothing is selected.
            if crate::menus::item(&mut footer, tr("Save selection as template…"), "", has_selection, false, t) {
                picked = Some(Picked::Save);
            }
        });
    });
    ctx.data_mut(|d| d.insert_temp(area_id(), pictures));
    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        app.ui.tool_flyout = None;
    }
    match picked {
        Some(Picked::Place(cmd, params)) => {
            app.run(cmd, params);
            app.ui.tool_flyout = None;
        }
        Some(Picked::Delete(name)) => {
            if app.run("board.deleteTemplate", json!({"name": name})).is_some() {
                app.toast_tr(|| crate::i18n::trf("Deleted the template “{name}”", &[("name", &name)]));
            }
        }
        Some(Picked::Save) => {
            app.ui.tool_flyout = None;
            app.ui.menu_input = Some(crate::dialogs::MenuInput::SaveTemplate { name: String::new(), confirm: false });
        }
        None => {}
    }
}

/// One card of the picker in `r` (the `i`th): its picture and name, and for your own templates a
/// Delete button in its corner. What a click on it asks for.
fn card_ui(ui: &mut Ui, t: &Tokens, pictures: &Pictures, r: Rect, i: usize, card: &Card) -> Option<Picked> {
    let ctx = ui.ctx().clone();
    let (label, tex) = match card {
        Card::BuiltIn(tpl) => (tr(tpl.name).to_string(), pictures.built_in.get(tpl.id).and_then(Option::as_ref)),
        Card::Table => (tr("Table").to_string(), None),
        Card::Own(name, _) => (name.to_string(), pictures.own.get(*name).and_then(Option::as_ref)),
    };
    let unreadable = matches!(card, Card::Own(_, true)).then(|| tr("This template can't be read: delete it"));
    let resp = ui.interact(r, ui.scope_id().with(("board_template", i)), Sense::click());
    a11y::menu_item(&resp, &label, unreadable.unwrap_or_default(), None);
    a11y::own_focus(&resp);
    let p = ui.painter();
    if resp.hovered() || resp.has_focus() {
        p.rect_filled(r, CornerRadius::same(8), t.menu_hover);
    }
    let pic = Rect::from_min_size(r.min + vec2(4.0, 4.0), vec2(CARD.x - 8.0, PICTURE_H));
    p.rect_filled(pic, CornerRadius::same(6), crate::theme::c32(figcraft_doc::BOARD_PAGE));
    p.rect_stroke(pic, CornerRadius::same(6), Stroke::new(1.0, t.border), StrokeKind::Inside);
    match (unreadable, tex) {
        // Said in its picture's place.
        (Some(why), _) => {
            let why = p.layout(why.to_string(), regular(11.0), egui::Color32::from_gray(90), pic.width() - 16.0);
            p.galley(pic.center() - why.size() / 2.0, why, egui::Color32::from_gray(90));
        }
        (None, Some(tex)) => {
            let s = tex.size_vec2() / ctx.pixels_per_point();
            let k = ((pic.width() - 12.0) / s.x).min((pic.height() - 12.0) / s.y).min(1.0);
            p.image(tex.id(), Rect::from_center_size(pic.center(), s * k), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), egui::Color32::WHITE);
        }
        // The table (and a template whose picture couldn't be drawn): its mark.
        (None, None) => icons::paint(
            p,
            Rect::from_center_size(pic.center(), vec2(32.0, 32.0)),
            if matches!(card, Card::Table) { Icon::Table } else { Icon::Templates },
            egui::Color32::from_gray(90),
        ),
    }
    let name = crate::widgets::elide(ui, &label, CARD.x - 12.0);
    ui.painter().text(pos2(r.min.x + 6.0, pic.max.y + 13.0), Align2::LEFT_CENTER, name, regular(12.0), t.menu_text);
    if let Card::Own(own, _) = card {
        let tip = crate::i18n::trf("Delete {name}", &[("name", own)]);
        let x = Rect::from_min_size(pos2(pic.max.x - 24.0, pic.min.y + 4.0), vec2(20.0, 20.0));
        let del = ui.interact(x, ui.scope_id().with(("board_template_delete", i)), Sense::click()).on_hover_text(&tip);
        a11y::button(&del, &tip);
        a11y::own_focus(&del);
        if resp.hovered() || resp.has_focus() || del.hovered() || del.has_focus() {
            let bg = if del.hovered() || del.has_focus() { t.menu_hover } else { t.menu };
            ui.painter().rect_filled(x, CornerRadius::same(5), bg);
            icons::paint(ui.painter(), x.shrink(3.0), Icon::Close, t.menu_text);
        }
        if del.clicked() {
            return Some(Picked::Delete(own.to_string()));
        }
    }
    (resp.clicked() && unreadable.is_none()).then(|| match card {
        Card::BuiltIn(tpl) => Picked::Place("board.template", json!({"name": tpl.id})),
        Card::Table => Picked::Place("board.table", json!({})),
        Card::Own(name, _) => Picked::Place("board.template", json!({"name": name})),
    })
}

/// The table's part of the bar over the selection from `x`: add a row or a column at the end,
/// remove the last row or column. Where the next part starts.
pub(crate) fn table_part(app: &mut FigApp, ui: &mut Ui, mut x: f32, cy: f32, t: &Tokens) -> f32 {
    let cells = [
        (Icon::AddRow, tr("Add row"), "addRow"),
        (Icon::RemoveRow, tr("Remove row"), "removeRow"),
        (Icon::AddColumn, tr("Add column"), "addColumn"),
        (Icon::RemoveColumn, tr("Remove column"), "removeColumn"),
    ];
    for (icon, tip, action) in cells {
        let r = Rect::from_center_size(pos2(x + 14.0, cy), vec2(28.0, 28.0));
        if tool_cell(ui, t, r, ("bb_table", action), icon, false, tip).clicked() {
            app.run("board.tableEdit", json!({"action": action}));
        }
        x += 30.0;
    }
    crate::board_bar::divider(x)
}

/// The table part's width (with the gap after it).
pub(crate) const TABLE_PART_W: f32 = 4.0 * 30.0 + 8.0;
