//! The Icons tab (#1300). The downloaded icon libraries' icons show as tiles, searched by name
//! and shown in one variant. A click places the icon in the middle of the view, at the size and in
//! the colour set above the tiles (`icons.insert`). A library that isn't downloaded yet offers
//! Download. That click is the user's own action, so it also allows downloading icon libraries;
//! agents can't turn that on. Desktop only.
//!
//! Only the rows in view are laid out, and their thumbnails render a few per frame and are cached.

use std::collections::HashMap;

use egui::{Color32, CornerRadius, Id, Rect, Sense, Ui, Vec2, pos2, vec2};
use figcraft_color::{Color, Paint};
use figcraft_engine::fonts::Download;
use figcraft_engine::icons::{self, LIBRARIES, Library};
use serde_json::json;

use crate::FigApp;
use crate::a11y;
use crate::i18n::{tr, trf};
use crate::theme::Tokens;
use crate::widgets::{self, FieldEdit, Lead};

const PAD: f32 = 16.0;
/// The smallest tile (points); tiles grow to fill a row.
const TILE: f32 = 40.0;
const GAP: f32 = 4.0;
/// The icon drawn in a tile (points).
const GLYPH: f32 = 24.0;
const THUMBS_PER_FRAME: usize = 24;
/// Thumbnails kept; past this the cache starts again.
const MAX_THUMBS: usize = 2000;

/// What the controls above the tiles are set to.
#[derive(Clone)]
struct Choice {
    library: &'static str,
    variant: String,
    query: String,
    size: f64,
    color: Color,
    /// The colour field's text (kept while it doesn't name a colour).
    color_text: String,
}

impl Default for Choice {
    fn default() -> Self {
        Self { library: "", variant: String::new(), query: String::new(), size: 24.0, color: Color::BLACK, color_text: Color::BLACK.to_hex() }
    }
}

/// Rendered tiles by `library/variant/name` and the colour they're drawn in (None: nothing drawn).
#[derive(Clone, Default)]
struct Thumbs(HashMap<(String, Color32), Option<egui::TextureHandle>>);

pub fn show(app: &mut FigApp, ui: &mut Ui) {
    let t = Tokens::get(ui.ctx());
    let installed: Vec<&'static Library> = LIBRARIES.iter().filter(|l| icons::installed(l)).collect();
    offer_downloads(app, ui, &installed);
    let choice_id = Id::unique("icons_choice");
    let mut c: Choice = ui.data(|d| d.get_temp(choice_id)).unwrap_or_default();
    let Some(lib) = installed.iter().find(|l| l.id == c.library).or(installed.first()).copied() else {
        widgets::note(ui, tr("Download an icon library to search its icons and place them in your design."), t.text_secondary);
        return;
    };
    c.library = lib.id;
    if !lib.variants.contains(&c.variant.as_str()) {
        c.variant = lib.variants[0].to_string();
    }
    controls(ui, &installed, lib, &mut c);
    if let Some(name) = tiles(ui, lib, &c) {
        app.run("icons.insert", json!({"library": lib.id, "variant": c.variant, "name": name, "size": c.size, "color": c.color.to_css_hex()}));
    }
    ui.data_mut(|d| d.insert_temp(choice_id, c));
}

/// A row with Download (or its progress) for each library not downloaded yet.
fn offer_downloads(app: &mut FigApp, ui: &mut Ui, installed: &[&Library]) {
    let t = Tokens::get(ui.ctx());
    let missing: Vec<&'static Library> = LIBRARIES.iter().filter(|l| !installed.iter().any(|i| i.id == l.id)).collect();
    if missing.is_empty() {
        return;
    }
    egui::Frame::NONE.inner_margin(egui::Margin::symmetric(PAD as i8, 4)).show(ui, |ui| {
        for lib in missing {
            let state = icons::download_state(lib);
            let label = trf("{name} ({licence})", &[("name", &lib.name), ("licence", &lib.licence)]);
            ui.horizontal(|ui| {
                widgets::label(ui, &label, t.text);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| match &state {
                    Some(Download::Running { done, total }) => {
                        let percent = (done * 100).checked_div(*total).unwrap_or(0).to_string();
                        widgets::label(ui, &trf("Downloading… {percent}%", &[("percent", &percent)]), t.text_secondary);
                        ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
                    }
                    _ => {
                        let again = matches!(state, Some(Download::Failed(_)));
                        if widgets::button(ui, if again { tr("Try again") } else { tr("Download") }, false, true).clicked() {
                            match icons::allow_downloads() {
                                Ok(()) => {
                                    app.run("icons.download", json!({"library": lib.id}));
                                }
                                Err(e) => app.session.message = Some(e),
                            }
                        }
                    }
                });
            });
            if let Some(Download::Failed(error)) = &state {
                widgets::label(ui, error, t.danger);
            }
        }
        widgets::label(ui, tr("Each library downloads once from the npm registry and stays on this computer."), t.text_secondary);
    });
    widgets::separator(ui);
}

fn variant_label(v: &str) -> &'static str {
    match v {
        "thin" => tr("Thin"),
        "light" => tr("Light"),
        "bold" => tr("Bold"),
        "fill" => tr("Fill"),
        "duotone" => tr("Duotone"),
        _ => tr("Regular"),
    }
}

/// Library and variant, search, size and colour.
fn controls(ui: &mut Ui, installed: &[&'static Library], lib: &Library, c: &mut Choice) {
    let w = ui.available_width();
    // The variant names are short; the library's name takes the rest.
    let variant_w = 84.0;
    let library_w = (w - PAD * 2.0 - 8.0 - variant_w).max(40.0);
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.add_space(PAD);
        let r = widgets::dropdown(ui, lib.name, library_w, None);
        crate::right::menu_popup(&r).show(|ui| {
            for l in installed {
                if crate::right::menu_item(ui, l.name, "") {
                    c.library = l.id;
                    ui.close();
                }
            }
        });
        let r = widgets::dropdown(ui, variant_label(&c.variant), variant_w, None);
        crate::right::menu_popup(&r).show(|ui| {
            for v in lib.variants {
                if crate::right::menu_item(ui, variant_label(v), "") {
                    c.variant = v.to_string();
                    ui.close();
                }
            }
        });
    });
    let (row, _) = ui.allocate_exact_size(vec2(w, 36.0), Sense::hover());
    let field = Rect::from_min_max(pos2(row.min.x + 12.0, row.min.y + 6.0), pos2(row.max.x - 12.0, row.max.y - 2.0));
    let r = widgets::search_box(ui, field, Id::unique("icons_search"), &mut c.query, tr("Search icons"));
    if r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        c.query.clear();
    }
    egui::Frame::NONE.inner_margin(egui::Margin::symmetric(PAD as i8, 0)).show(ui, |ui| {
        widgets::setting_row(ui, tr("Size"), |ui| {
            if let Some(FieldEdit::Set(v) | FieldEdit::Scrub(v, _)) =
                widgets::number_field(ui, Id::unique("icons_size"), Lead::Named(tr("Size")), Some(c.size), "", widgets::SETTING_CONTROL, 1.0)
            {
                c.size = v.clamp(1.0, 4096.0);
            }
        });
        widgets::setting_row(ui, tr("Color"), |ui| {
            widgets::swatch_named(ui, &Paint::solid(c.color), 16.0, tr("Color"));
            if let Some(text) = widgets::text_field_named(ui, Id::unique("icons_color"), &c.color_text, widgets::SETTING_CONTROL - 24.0, tr("Color"))
            {
                if let Some(color) = Color::from_hex_or_name(&text) {
                    c.color = color.with_alpha(1.0);
                }
                c.color_text = c.color.to_hex();
            }
        });
    });
    ui.add_space(4.0);
}

/// The icons matching the search as tiles; returns the one clicked.
fn tiles(ui: &mut Ui, lib: &'static Library, c: &Choice) -> Option<String> {
    let t = Tokens::get(ui.ctx());
    let names = icons::names(lib, &c.variant);
    let found = icons::search(&names, &c.query);
    if found.is_empty() {
        widgets::note(ui, tr("No icons match the search."), t.text_secondary);
        return None;
    }
    let w = ui.available_width();
    let cols = (((w - PAD * 2.0 + GAP) / (TILE + GAP)).floor() as usize).max(1);
    // Tiles grow to fill the row.
    let tile_w = ((w - PAD * 2.0 - GAP * (cols - 1) as f32) / cols as f32).max(TILE);
    let rows = found.len().div_ceil(cols);
    let rtl = widgets::rtl(ui);
    let thumbs_id = Id::unique("icons_thumbs");
    // Taken out while tiles render: loading a texture locks the context.
    let mut thumbs: Thumbs = ui.data_mut(|d| d.remove_temp(thumbs_id)).unwrap_or_default();
    if thumbs.0.len() > MAX_THUMBS {
        thumbs.0.clear();
    }
    let mut budget = THUMBS_PER_FRAME;
    let mut clicked = None;
    egui::ScrollArea::vertical().id_salt("icons_tiles").auto_shrink(false).show_rows(ui, tile_w + GAP, rows, |ui, range| {
        for row in range {
            let (r, _) = ui.allocate_exact_size(vec2(w, tile_w + GAP), Sense::hover());
            for (k, &name) in found.iter().skip(row * cols).take(cols).enumerate() {
                let tile = Rect::from_min_size(pos2(r.min.x + PAD + k as f32 * (tile_w + GAP), r.min.y), vec2(tile_w, tile_w));
                let tile = widgets::flip_rect(rtl, r, tile);
                let resp = ui.interact(tile, Id::unique(("icon_tile", lib.id, &c.variant, name)), Sense::click());
                a11y::button(&resp, name);
                a11y::ring_around(ui, tile, &resp);
                if resp.hovered() || resp.has_focus() {
                    ui.painter().rect_filled(tile, CornerRadius::same(6), t.hover);
                }
                let key = (format!("{}/{}/{name}", lib.id, c.variant), t.icon);
                let tex = match thumbs.0.get(&key) {
                    Some(tex) => tex.clone(),
                    None if budget > 0 => {
                        budget -= 1;
                        let tex = thumbnail(ui.ctx(), lib, &c.variant, name, t.icon);
                        thumbs.0.insert(key, tex.clone());
                        tex
                    }
                    None => {
                        ui.ctx().request_repaint();
                        None
                    }
                };
                if let Some(tex) = tex {
                    let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                    ui.painter().image(tex.id(), Rect::from_center_size(tile.center(), Vec2::splat(GLYPH)), uv, Color32::WHITE);
                }
                if resp.on_hover_text(trf("{name}\nClick to place it in the middle of the view.", &[("name", &name)])).clicked() {
                    clicked = Some(name.to_string());
                }
            }
        }
    });
    ui.data_mut(|d| d.insert_temp(thumbs_id, thumbs));
    clicked
}

/// Icon `name` drawn in `tint` at a tile's size in physical pixels.
fn thumbnail(ctx: &egui::Context, lib: &Library, variant: &str, name: &str, tint: Color32) -> Option<egui::TextureHandle> {
    let (doc, id) = icons::preview(lib, variant, name, Color::from_rgba8(tint.r(), tint.g(), tint.b(), 255))?;
    let n = doc.node(id)?;
    let side = n.width.max(n.height);
    if side <= 0.0 {
        return None;
    }
    let pix = figcraft_render::render_node(&doc, id, f64::from(GLYPH * ctx.pixels_per_point()) / side)?;
    let img = crate::render_worker::screen_image(&pix, doc.color_profile);
    Some(ctx.load_texture(format!("icon-{}-{variant}-{name}", lib.id), img, egui::TextureOptions::LINEAR))
}
