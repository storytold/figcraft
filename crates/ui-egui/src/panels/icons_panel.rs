//! The Icons tab (#1300). The downloaded icon libraries' icons show as tiles, searched by name
//! and shown in one variant. A click places the icon in the middle of the view, at the size and in
//! the colour set above the tiles (`icons.insert`). A library that isn't downloaded yet offers
//! Download. That click is the user's own action, so it also allows downloading icon libraries;
//! agents can't turn that on. Desktop only.
//!
//! Find by drawing (#3161) opens an area to sketch an icon's shape in with the pointer; while it
//! holds a drawing, the tiles are the icons most like it first (`icons::sketch`, as
//! `icons.sketch`), still narrowed by the search words.
//!
//! Only the rows in view are laid out, and their thumbnails render a few per frame and are cached.

use std::collections::HashMap;
use std::sync::Arc;

use egui::{Align2, Color32, CornerRadius, Id, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};
use figcraft_color::{Color, Paint};
use figcraft_engine::fonts::Download;
use figcraft_engine::icons::sketch::SketchError;
use figcraft_engine::icons::{self, LIBRARIES, Library};
use serde_json::json;

use crate::FigApp;
use crate::a11y;
use crate::i18n::{tr, trf, trn};
use crate::theme::{Tokens, regular};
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
/// The drawing area's height (points).
const SKETCH_H: f32 = 140.0;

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
    /// Find by drawing is open.
    sketching: bool,
    /// The drawing: strokes of points in the drawing area (points from its top-left).
    strokes: Vec<Vec<(f64, f64)>>,
    /// A stroke is being drawn.
    drawing: bool,
}

impl Default for Choice {
    fn default() -> Self {
        Self {
            library: "",
            variant: String::new(),
            query: String::new(),
            size: 24.0,
            color: Color::BLACK,
            color_text: Color::BLACK.to_hex(),
            sketching: false,
            strokes: Vec::new(),
            drawing: false,
        }
    }
}

/// Rendered tiles by `library/variant/name` and the colour they're drawn in (None: nothing drawn).
#[derive(Clone, Default)]
struct Thumbs(HashMap<(String, Color32), Option<egui::TextureHandle>>);

/// The icons ranked for a drawing (or why it has none), and what they were ranked for.
#[derive(Clone)]
struct SketchHits {
    key: SketchKey,
    hits: Ranking,
}

/// Icon names, most like the drawing first, or what to tell the user instead.
type Ranking = Result<Arc<[String]>, String>;

/// What a ranking depends on: library, variant, search words and the drawing's points themselves
/// (a new drawing with as many points per stroke is still another drawing).
type SketchKey = (&'static str, String, String, Vec<Vec<(f64, f64)>>);

fn sketch_key(lib: &'static str, c: &Choice) -> SketchKey {
    (lib, c.variant.clone(), c.query.clone(), c.strokes.clone())
}

/// Keep the manager reachable even when every library has been hidden.
fn manage(app: &mut FigApp, ui: &mut Ui) -> bool {
    let id = ui.scope_id().with("manage_icons");
    let open = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or_default();
    let title = tr("Manage icon libraries");
    ui.horizontal(|ui| {
        ui.add_space(PAD);
        let button = widgets::button(ui, title, open, true);
        a11y::toggle(&button, title, open);
        if button.clicked() {
            ui.data_mut(|d| d.insert_temp(id, !open));
        }
    });
    if !open {
        return false;
    }
    egui::ScrollArea::vertical().id_salt(id).show(ui, |ui| {
        widgets::note(
            ui,
            tr("Clear a name to restore it. Hidden libraries stay on disk and remain available to scripts."),
            Tokens::get(ui.ctx()).text_secondary,
        );
        for lib in &LIBRARIES {
            widgets::separator(ui);
            let label = trf("Display name for {name}", &[("name", &lib.name)]);
            ui.push_id(lib.id, |ui| widgets::sublabels(ui, &label, None));
            ui.horizontal(|ui| {
                ui.add_space(PAD);
                let width = (ui.available_width() - PAD).max(1.0);
                if let Some(name) = widgets::text_field_named(ui, id.with(lib.id), lib.display_name(&app.session.prefs), width, &label) {
                    app.run("icons.configure", json!({"library":lib.id,"displayName":name}));
                }
            });
            ui.horizontal(|ui| {
                ui.add_space(PAD);
                let visible = !lib.hidden(&app.session.prefs);
                if widgets::checkbox(ui, visible, &trf("Show {name}", &[("name", &lib.name)])) {
                    app.run("icons.configure", json!({"library":lib.id,"hidden":visible}));
                }
            });
        }
    });
    true
}

pub fn show(app: &mut FigApp, ui: &mut Ui) {
    if manage(app, ui) {
        return;
    }
    let t = Tokens::get(ui.ctx());
    let installed: Vec<&'static Library> = LIBRARIES.iter().filter(|l| !l.hidden(&app.session.prefs) && icons::installed(l)).collect();
    offer_downloads(app, ui, &installed);
    let choice_id = Id::unique("icons_choice");
    let mut c: Choice = ui.data(|d| d.get_temp(choice_id)).unwrap_or_default();
    let Some(lib) = installed.iter().find(|l| l.id == c.library).or(installed.first()).copied() else {
        let hint = if LIBRARIES.iter().all(|l| l.hidden(&app.session.prefs)) {
            tr("Show a library in Manage icon libraries to use it here.")
        } else {
            tr("Download an icon library to search its icons and place them in your design.")
        };
        widgets::note(ui, hint, t.text_secondary);
        return;
    };
    c.library = lib.id;
    if !lib.variants.contains(&c.variant.as_str()) {
        c.variant = lib.variants[0].to_string();
    }
    controls(ui, &installed, lib, &mut c, &app.session.prefs);
    sketch_pad(ui, &mut c);
    let names = icons::names(lib, &c.variant);
    let (hits, fresh) = sketch_hits(ui, lib, &c);
    let found: Vec<&str> = match &hits {
        Some(Ok(hits)) => {
            widgets::note(ui, tr("Most like your drawing first."), t.text_secondary);
            hits.iter().map(String::as_str).collect()
        }
        Some(Err(why)) => {
            widgets::note(ui, why, t.text_secondary);
            icons::search(&names, &c.query)
        }
        None => icons::search(&names, &c.query),
    };
    // A new ranking starts at its best matches, wherever the list was scrolled to.
    if let Some(name) = tiles(ui, lib, &c, &found, fresh) {
        app.run("icons.insert", json!({"library": lib.id, "variant": c.variant, "name": name, "size": c.size, "color": c.color.to_css_hex()}));
    }
    ui.data_mut(|d| d.insert_temp(choice_id, c));
}

/// A row with Download (or its progress) for each library not downloaded yet.
fn offer_downloads(app: &mut FigApp, ui: &mut Ui, installed: &[&Library]) {
    let t = Tokens::get(ui.ctx());
    let missing: Vec<&'static Library> =
        LIBRARIES.iter().filter(|l| !l.hidden(&app.session.prefs) && !installed.iter().any(|i| i.id == l.id)).collect();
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
fn controls(ui: &mut Ui, installed: &[&'static Library], lib: &Library, c: &mut Choice, prefs: &figcraft_engine::Prefs) {
    let w = ui.available_width();
    // The variant names are short; the library's name takes the rest.
    let variant_w = 84.0;
    let library_w = (w - PAD * 2.0 - 8.0 - variant_w).max(40.0);
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.add_space(PAD);
        let r = widgets::dropdown(ui, lib.display_name(prefs), library_w, None);
        crate::right::menu_popup(&r).show(|ui| {
            for l in installed {
                if crate::right::menu_item(ui, l.display_name(prefs), "") {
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

/// Find by drawing, and while it's open the area to draw in and Clear drawing.
fn sketch_pad(ui: &mut Ui, c: &mut Choice) {
    let t = Tokens::get(ui.ctx());
    ui.horizontal(|ui| {
        ui.add_space(PAD);
        let label = tr("Find by drawing");
        let r = widgets::button(ui, label, c.sketching, true);
        a11y::toggle(&r, label, c.sketching);
        if r.clicked() {
            c.sketching = !c.sketching;
            c.drawing = false;
        }
        if c.sketching && !c.strokes.is_empty() && widgets::button(ui, tr("Clear drawing"), false, true).clicked() {
            c.strokes.clear();
            c.drawing = false;
        }
    });
    if !c.sketching {
        return;
    }
    let w = ui.available_width();
    let (row, _) = ui.allocate_exact_size(vec2(w, SKETCH_H + 8.0), Sense::hover());
    let pad = Rect::from_min_max(pos2(row.min.x + PAD, row.min.y + 4.0), pos2(row.max.x - PAD, row.max.y - 4.0));
    let resp = ui.interact(pad, Id::unique("icons_sketch_pad"), Sense::click_and_drag());
    let described = if c.strokes.is_empty() {
        tr("Empty. Drag in it to draw an icon's shape; the icons most like it come first.").to_string()
    } else {
        trn("{n} strokes drawn", c.strokes.len(), &[])
    };
    a11y::drawing(&resp, tr("Drawing area"), &described);
    let local = |p: Pos2| (f64::from(p.x - pad.min.x), f64::from(p.y - pad.min.y));
    if resp.drag_started() {
        let from = ui.input(|i| i.pointer.press_origin()).or(resp.interact_pointer_pos());
        if let Some(p) = from {
            c.drawing = add_point(&mut c.strokes, local(pad.clamp(p)), true);
        }
    }
    // The frame the button comes up on can also carry the last move: its point ends the stroke.
    let stopped = resp.drag_stopped();
    if (resp.dragged() || stopped)
        && c.drawing
        && let Some(p) = resp.interact_pointer_pos().or_else(|| ui.input(|i| i.pointer.latest_pos()))
    {
        c.drawing = extend_stroke(&mut c.strokes, local(pad.clamp(p)));
    }
    if stopped {
        c.drawing = false;
    }
    if resp.clicked()
        && let Some(p) = resp.interact_pointer_pos()
    {
        add_point(&mut c.strokes, local(p), true);
    }
    let painter = ui.painter_at(pad.expand(1.0));
    painter.rect_filled(pad, CornerRadius::same(6), t.field);
    painter.rect_stroke(pad, CornerRadius::same(6), Stroke::new(1.0, t.border_strong), StrokeKind::Inside);
    let at = |&(x, y): &(f64, f64)| pos2(pad.min.x + x as f32, pad.min.y + y as f32);
    for stroke in &c.strokes {
        match stroke.as_slice() {
            [only] => {
                painter.circle_filled(at(only), 1.5, t.text);
            }
            _ => {
                painter.line(stroke.iter().map(at).collect(), Stroke::new(2.0, t.text));
            }
        }
    }
    if c.strokes.is_empty() {
        painter.text(pad.center(), Align2::CENTER_CENTER, tr("Draw an icon here"), regular(11.0), t.text_secondary);
    }
    a11y::ring_around(ui, pad, &resp);
}

/// Add `p` to the drawing, as a new stroke or to the last one, while it has fewer than
/// [`icons::sketch::MAX_POINTS`] points; false (nothing added) once it's full.
fn add_point(strokes: &mut Vec<Vec<(f64, f64)>>, p: (f64, f64), new_stroke: bool) -> bool {
    if strokes.iter().map(Vec::len).sum::<usize>() >= icons::sketch::MAX_POINTS {
        return false;
    }
    match strokes.last_mut() {
        Some(last) if !new_stroke => last.push(p),
        _ => strokes.push(vec![p]),
    }
    true
}

/// Carry the stroke being drawn on to `p`, unless `p` is too near its last point to add anything
/// (under a point and a half); false once the drawing is full.
fn extend_stroke(strokes: &mut Vec<Vec<(f64, f64)>>, p: (f64, f64)) -> bool {
    if strokes.last().and_then(|s| s.last()).is_some_and(|q| (p.0 - q.0).hypot(p.1 - q.1) < 1.5) {
        return true;
    }
    add_point(strokes, p, false)
}

/// What's wrong with the drawing, in the user's language.
fn sketch_problem(e: SketchError) -> &'static str {
    match e {
        SketchError::Empty => tr("Draw an icon's shape to find icons like it."),
        SketchError::Dot => tr("That's a single dot. Draw the icon's shape to find icons like it."),
        SketchError::TooManyPoints(_) => tr("The drawing has too many points. Clear it and draw again."),
        SketchError::NotANumber => tr("The drawing can't be read. Clear it and draw again."),
    }
}

/// The icons ranked for the drawing, worked out again when the drawing, library, variant or search
/// words change, not while a stroke is being drawn, and not before the library's shapes are built
/// (that happens on a thread of its own; till then this says so). None without a drawing; true when
/// the ranking was just worked out.
fn sketch_hits(ui: &Ui, lib: &'static Library, c: &Choice) -> (Option<Ranking>, bool) {
    if !c.sketching || c.strokes.is_empty() {
        return (None, false);
    }
    let id = Id::unique("icons_sketch_hits");
    let kept: Option<SketchHits> = ui.data(|d| d.get_temp(id));
    let key = sketch_key(lib.id, c);
    match kept {
        Some(k) if c.drawing || k.key == key => return (Some(k.hits), false),
        _ if c.drawing => return (None, false),
        _ => {}
    }
    let hits = match icons::sketch::sketch_shape(&c.strokes) {
        Err(e) => Err(sketch_problem(e).to_string()),
        Ok(shape) => {
            let Some(shapes) = icons::sketch::shapes_ready(lib, &c.variant) else {
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
                return (Some(Err(tr("Getting the icons ready to compare with your drawing…").to_string())), false);
            };
            if shapes.is_empty() {
                Err(tr("None of these icons could be compared with a drawing. Search them by name instead.").to_string())
            } else {
                Ok(icons::sketch::rank(&shape, &shapes, &c.query).into_iter().map(|(n, _)| n.to_string()).collect::<Arc<[String]>>())
            }
        }
    };
    ui.data_mut(|d| d.insert_temp(id, SketchHits { key, hits: hits.clone() }));
    (Some(hits), true)
}

/// The icons `found` as tiles, scrolled back to the first when `to_top`; returns the one clicked.
fn tiles(ui: &mut Ui, lib: &'static Library, c: &Choice, found: &[&str], to_top: bool) -> Option<String> {
    let t = Tokens::get(ui.ctx());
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
    let mut area = egui::ScrollArea::vertical().id_salt("icons_tiles").auto_shrink(false);
    if to_top {
        area = area.vertical_scroll_offset(0.0);
    }
    area.show_rows(ui, tile_w + GAP, rows, |ui, range| {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manage_libraries_edits_the_picker_and_can_restore_the_last_hidden_pack() {
        use crate::component_swap_default_tests::{centre, click, tree};
        use crate::layers_drag_tests::Ui;
        use egui::accesskit::{Role, Toggled};

        let mut u = Ui::new(figcraft_engine::Session::new());
        u.app.ui.left_tab = crate::LeftTab::Icons;
        u.ctx.enable_accesskit();
        let press = |u: &mut Ui, key, modifiers| {
            let event = |pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
            u.frame(vec![event(true), event(false)]);
            u.frame(vec![]);
        };
        let find = |u: &mut Ui, role, label: &str| tree(u).into_iter().find(|n| n.role() == role && n.label() == Some(label)).unwrap();
        u.frame(vec![]);
        press(&mut u, egui::Key::F6, egui::Modifiers::SHIFT);
        for _ in 0..50 {
            if a11y::focused_name(&u.ctx) == "Manage icon libraries" {
                break;
            }
            press(&mut u, egui::Key::Tab, egui::Modifiers::NONE);
        }
        assert_eq!(a11y::focused_name(&u.ctx), "Manage icon libraries");
        press(&mut u, egui::Key::Enter, egui::Modifiers::NONE);
        let field = find(&mut u, Role::TextInput, "Display name for Phosphor Icons");
        click(&mut u, centre(&field));
        u.frame(vec![egui::Event::Text("Toolbar".into())]);
        press(&mut u, egui::Key::Enter, egui::Modifiers::NONE);
        assert_eq!(LIBRARIES[0].display_name(&u.app.session.prefs), "Toolbar");
        for lib in &LIBRARIES {
            let show = find(&mut u, Role::CheckBox, &format!("Show {}", lib.name));
            click(&mut u, centre(&show));
        }
        let toggle = |u: &mut Ui| {
            let button = find(u, Role::Button, "Manage icon libraries");
            click(u, centre(&button));
            u.frame(vec![]);
        };
        toggle(&mut u);
        assert!(!tree(&mut u).iter().any(|n| n.label() == Some("Download")));
        toggle(&mut u);
        let show = find(&mut u, Role::CheckBox, "Show Phosphor Icons");
        assert_eq!(show.toggled(), Some(Toggled::False));
        click(&mut u, centre(&show));
        assert_eq!(find(&mut u, Role::CheckBox, "Show Phosphor Icons").toggled(), Some(Toggled::True));
    }

    /// A drawing cleared and drawn again as another shape with as many points per stroke is ranked
    /// afresh, not shown the old drawing's matches.
    #[test]
    fn another_drawing_with_as_many_points_is_ranked_again() {
        let mut c = Choice { sketching: true, strokes: vec![vec![(0.0, 0.0), (40.0, 0.0), (40.0, 40.0)]], ..Choice::default() };
        let square = sketch_key("phosphor", &c);
        assert!(square == sketch_key("phosphor", &c), "the same drawing keeps its ranking");
        c.strokes.clear();
        c.strokes.push(vec![(0.0, 40.0), (20.0, 0.0), (40.0, 40.0)]);
        assert!(square != sketch_key("phosphor", &c), "a new drawing isn't the old one");
    }

    /// A stroke whose last move comes in the same frame as the release still ends where the
    /// pointer came up.
    #[test]
    fn a_stroke_ends_at_the_point_it_was_released() {
        use egui::{Event, PointerButton, RawInput};
        let ctx = egui::Context::default();
        let mut c = Choice { sketching: true, ..Choice::default() };
        let (a, b, end) = (pos2(80.0, 80.0), pos2(120.0, 90.0), pos2(170.0, 130.0));
        let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
        // The first frame lays the area out: a press is hit-tested against the frame before it.
        let frames = [
            vec![],
            vec![Event::PointerMoved(a), button(a, true)],
            vec![Event::PointerMoved(b)],
            vec![Event::PointerMoved(end), button(end, false)],
            vec![],
        ];
        for events in frames {
            let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 600.0))), events, ..RawInput::default() };
            let mut out = ctx.run_ui(input, |ui| sketch_pad(ui, &mut c));
            out.textures_delta.clear();
        }
        assert!(!c.drawing, "the stroke ended");
        let stroke = c.strokes.last().expect("a stroke was drawn");
        let (first, last) = (stroke[0], stroke[stroke.len() - 1]);
        assert_eq!((last.0 - first.0, last.1 - first.1), (f64::from(end.x - a.x), f64::from(end.y - a.y)), "{stroke:?}");
    }

    /// A drawing one point short of the limit takes one more point, whether it starts a stroke or
    /// goes on one, and then no more: the engine never gets a drawing over the limit.
    #[test]
    fn the_drawing_stops_at_its_point_limit() {
        let max = icons::sketch::MAX_POINTS;
        let mut strokes = vec![(0..max - 1).map(|i| (i as f64, 0.0)).collect::<Vec<_>>()];
        assert!(add_point(&mut strokes, (0.0, 5.0), true), "the last point fits");
        assert!(!add_point(&mut strokes, (1.0, 5.0), false), "a stroke can't go past the limit");
        assert!(!add_point(&mut strokes, (2.0, 5.0), true), "nor can a new one start");
        assert_eq!(strokes.iter().map(Vec::len).sum::<usize>(), max);
        assert!(icons::sketch::sketch_shape(&strokes).is_ok(), "a full drawing is still searched");
    }
}
