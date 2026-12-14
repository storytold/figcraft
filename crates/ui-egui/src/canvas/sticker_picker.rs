//! The sticker part of the Stamp flyout, above its stamps and built-in stickers: a search field
//! (it filters the built-in stickers too), the stickers used last (Recents, kept with the
//! preferences) and one group for each enabled library that has stickers, each sticker drawn from
//! its component. A pick chooses the Stamp tool with that sticker (`tool.stamp`).

use std::collections::HashMap;

use egui::{CornerRadius, Id, Rect, Sense, Ui, pos2, vec2};
use figcraft_doc::NodeId;
use figcraft_engine::board::{StickerLibrary, StickerRef};
use serde_json::{Value, json};

use crate::FigApp;
use crate::a11y;
use crate::i18n::tr;
use crate::theme::{Tokens, regular, semibold};

/// A sticker cell's side, and the room between cells.
const CELL: f32 = 32.0;
const STEP: f32 = CELL + 4.0;
/// The search field's height, and a group's heading's.
const FIELD_H: f32 = 28.0;
const HEADING_H: f32 = 20.0;
/// The tallest the library groups get before they scroll.
const MAX_GROUPS_H: f32 = 216.0;
/// Thumbnails rendered in one frame at most (the rest follow in the next frames).
const RENDERS_PER_FRAME: usize = 6;

/// What the sticker part shows this frame.
pub(crate) struct Stickers {
    query: String,
    /// The stickers used last that can be placed, with their names (none while searching).
    recents: Vec<(StickerRef, String)>,
    /// The enabled libraries' stickers that match the search.
    libraries: Vec<StickerLibrary>,
    /// Every enabled library with stickers, for the Recents' thumbnails.
    all: Vec<StickerLibrary>,
}

/// Where the search text is kept while the app runs.
fn query_id() -> Id {
    Id::unique("sticker_query")
}

/// The rendered library sticker thumbnails, by library, its version and the component.
type Thumbs = HashMap<(String, u64, NodeId), Option<egui::TextureHandle>>;

fn thumbs_id() -> Id {
    Id::unique("sticker_thumbs")
}

impl Stickers {
    /// What the active file offers now, for the search typed so far.
    pub(crate) fn read(app: &mut FigApp, ctx: &egui::Context) -> Stickers {
        let query: String = ctx.data(|d| d.get_temp(query_id())).unwrap_or_default();
        let all = figcraft_engine::board::sticker_libraries(&mut app.session, "", false);
        let libraries = if query.trim().is_empty() {
            all.clone()
        } else {
            all.iter()
                .filter_map(|l| {
                    let stickers: Vec<_> = l.stickers.iter().filter(|k| figcraft_engine::board::sticker_matches(&k.name, &query)).cloned().collect();
                    (!stickers.is_empty()).then(|| StickerLibrary { stickers, ..l.clone() })
                })
                .collect()
        };
        let recents = if query.trim().is_empty() { figcraft_engine::board::recent_stickers(&mut app.session, false) } else { Vec::new() };
        Stickers { query, recents, libraries, all }
    }

    /// Whether built-in sticker `label` (its name as shown) shows for the search.
    pub(crate) fn shows(&self, label: &str) -> bool {
        figcraft_engine::board::sticker_matches(label, &self.query)
    }

    /// Whether nothing at all matches the search (`builtin`: built-in stickers that match).
    fn nothing(&self, builtin: usize) -> bool {
        !self.query.trim().is_empty() && builtin == 0 && self.libraries.is_empty()
    }

    /// The library groups' full height in `cols` columns.
    fn groups_h(&self, cols: usize) -> f32 {
        self.libraries.iter().map(|l| HEADING_H + rows(l.stickers.len(), cols) as f32 * STEP).sum()
    }

    /// The part's height in `cols` columns, `builtin` built-in stickers matching, the gap after it
    /// included.
    pub(crate) fn height(&self, cols: usize, builtin: usize) -> f32 {
        let mut h = FIELD_H + 8.0;
        if !self.recents.is_empty() {
            h += HEADING_H + STEP;
        }
        h += self.groups_h(cols).min(MAX_GROUPS_H);
        if self.nothing(builtin) {
            h += HEADING_H;
        }
        h
    }

    /// Draw the part in `r` (`cols` cells a row, `builtin` built-in stickers matching); the
    /// `tool.stamp` params of the sticker picked, if one was.
    pub(crate) fn show(&self, app: &FigApp, ui: &mut Ui, r: Rect, cols: usize, builtin: usize) -> Option<Value> {
        let t = Tokens::get(ui.ctx());
        let rtl = app.ui.mirrored;
        let mut picked = None;
        let mut query = self.query.clone();
        let field = Rect::from_min_size(r.min, vec2(r.width(), FIELD_H));
        let name = tr("Search stickers");
        let resp = crate::widgets::search_box(ui, field, Id::unique("sticker_search"), &mut query, name);
        a11y::text(&resp, name, &query);
        if query != self.query {
            ui.data_mut(|d| d.insert_temp(query_id(), query));
        }
        let mut y = field.max.y + 8.0;
        let mut thumbs: Thumbs = ui.data(|d| d.get_temp(thumbs_id())).unwrap_or_default();
        let mut budget = RENDERS_PER_FRAME;
        let now = &app.session.tool.board.sticker;
        if !self.recents.is_empty() {
            heading(ui, Rect::from_min_size(pos2(r.min.x, y), vec2(r.width(), HEADING_H)), tr("Recents"), rtl, &t);
            y += HEADING_H;
            for (i, (k, name)) in self.recents.iter().take(cols).enumerate() {
                let cell = crate::widgets::flip_rect(rtl, r, Rect::from_min_size(pos2(r.min.x + i as f32 * STEP, y), vec2(CELL, CELL)));
                let art = match k {
                    StickerRef::Builtin { sticker } => Art::Builtin(*sticker),
                    StickerRef::Library { library, component } => {
                        self.all.iter().find(|l| l.id == *library).map_or(Art::None, |l| thumb(ui.ctx(), &mut thumbs, &mut budget, l, *component))
                    }
                };
                let label = match k {
                    StickerRef::Builtin { sticker } => tr(sticker.label()).to_string(),
                    StickerRef::Library { .. } => name.clone(),
                };
                if sticker_cell(ui, cell, ("sticker_recent", i), &label, now.as_ref() == Some(k), &art, &t) {
                    picked = Some(params(k));
                }
            }
            y += STEP;
        }
        let groups_h = self.groups_h(cols);
        if groups_h > 0.0 {
            let area = Rect::from_min_size(pos2(r.min.x, y), vec2(r.width(), groups_h.min(MAX_GROUPS_H)));
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(area));
            egui::ScrollArea::vertical().id_salt("sticker_groups").max_height(area.height()).auto_shrink([false, true]).show(&mut child, |ui| {
                for l in &self.libraries {
                    let (head, _) = ui.allocate_exact_size(vec2(area.width(), HEADING_H), Sense::hover());
                    heading(ui, head, &l.name, rtl, &t);
                    for row in l.stickers.chunks(cols) {
                        let (line, _) = ui.allocate_exact_size(vec2(area.width(), STEP), Sense::hover());
                        for (i, k) in row.iter().enumerate() {
                            let cell = Rect::from_min_size(pos2(line.min.x + i as f32 * STEP, line.min.y), vec2(CELL, CELL));
                            let cell = crate::widgets::flip_rect(rtl, line, cell);
                            let key = StickerRef::Library { library: l.id.clone(), component: k.component };
                            // Only the cells in view are drawn (and rendered).
                            if !ui.is_rect_visible(cell) {
                                continue;
                            }
                            let art = thumb(ui.ctx(), &mut thumbs, &mut budget, l, k.component);
                            if sticker_cell(ui, cell, ("sticker_lib", &l.id, k.component.0), &k.name, now.as_ref() == Some(&key), &art, &t) {
                                picked = Some(params(&key));
                            }
                        }
                    }
                }
            });
            y += area.height();
        }
        if self.nothing(builtin) {
            let x = crate::widgets::flip_x(rtl, r, r.min.x + 2.0);
            ui.painter().text(pos2(x, y + HEADING_H / 2.0), crate::widgets::start_align(rtl), tr("No stickers match"), regular(11.0), t.menu_dim);
        }
        if budget == 0 {
            ui.ctx().request_repaint();
        }
        ui.data_mut(|d| d.insert_temp(thumbs_id(), thumbs));
        picked
    }
}

/// Rows `n` cells take, `cols` a row.
fn rows(n: usize, cols: usize) -> usize {
    n.div_ceil(cols.max(1))
}

/// A group's name in `r`, from its start edge (its right one when `rtl`), named for screen readers
/// too.
fn heading(ui: &mut Ui, r: Rect, name: &str, rtl: bool, t: &Tokens) {
    let resp = ui.interact(r, ui.scope_id().with(("sticker_heading", name)), Sense::hover());
    a11y::label(&resp, name);
    let x = crate::widgets::flip_x(rtl, r, r.min.x + 2.0);
    ui.painter().text(pos2(x, r.center().y), crate::widgets::start_align(rtl), name, semibold(11.0), t.menu_dim);
}

/// What a sticker cell shows.
enum Art {
    Builtin(figcraft_doc::Sticker),
    Image(egui::TextureHandle),
    /// Not rendered yet, or it renders to nothing.
    None,
}

/// Library `l`'s sticker `component` as a picture: rendered once (a few a frame) and kept.
fn thumb(ctx: &egui::Context, thumbs: &mut Thumbs, budget: &mut usize, l: &StickerLibrary, component: NodeId) -> Art {
    let key = (l.id.clone(), l.library.manifest.version, component);
    if !thumbs.contains_key(&key) {
        if *budget == 0 {
            return Art::None;
        }
        *budget -= 1;
        thumbs.insert(key.clone(), crate::assets_panel::thumbnail(ctx, &l.library.doc, component, 2.0 * CELL));
    }
    thumbs.get(&key).cloned().flatten().map_or(Art::None, Art::Image)
}

/// A sticker's cell at `r` named `label`, lit when it is the one picked (`on`): whether it was
/// clicked.
fn sticker_cell(ui: &mut Ui, r: Rect, key: impl std::hash::Hash + std::fmt::Debug, label: &str, on: bool, art: &Art, t: &Tokens) -> bool {
    let resp = ui.interact(r, ui.scope_id().with(key), Sense::click()).on_hover_text(label);
    a11y::menu_item(&resp, label, "", Some(on));
    a11y::own_focus(&resp);
    if on || resp.hovered() || resp.has_focus() {
        ui.painter().rect_filled(r, CornerRadius::same(5), t.menu_hover);
    }
    let inner = r.shrink(4.0);
    match art {
        Art::Builtin(k) => crate::board_bar::paint_choice(ui.painter(), inner, &crate::board_bar::Mark::Sticker(*k), t.menu_text),
        Art::Image(tex) => {
            // Fitted in the cell, keeping its shape.
            let size = tex.size_vec2();
            let k = (inner.width() / size.x).min(inner.height() / size.y);
            let fit = Rect::from_center_size(inner.center(), size * k);
            ui.painter().image(tex.id(), fit, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), egui::Color32::WHITE);
        }
        Art::None => {
            ui.painter().rect_stroke(inner, CornerRadius::same(4), egui::Stroke::new(1.0, t.menu_dim), egui::StrokeKind::Inside);
        }
    }
    resp.clicked()
}

/// The `tool.stamp` params that pick sticker `k`.
fn params(k: &StickerRef) -> Value {
    match k {
        StickerRef::Builtin { sticker } => json!({"sticker": sticker.id()}),
        StickerRef::Library { library, component } => json!({"component": component, "library": library}),
    }
}
