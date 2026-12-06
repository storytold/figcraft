//! A plugin's small tile in the Actions palette and the Plugins window: its manifest's `icon`, else
//! its name's first letter on its `color` (or the theme's hover grey).

use egui::{Align2, Color32, CornerRadius, Id, Rect, Ui};
use figcraft_engine::Session;
use figcraft_engine::plugins::{self, Manifest, PluginIcon};

use crate::theme::{Tokens, regular};

/// A tile's side and corner radius, in points.
pub(crate) const TILE: f32 = 18.0;
const RADIUS: u8 = 5;

/// Icons drawn since plugins were last installed or replaced ([`plugins::Runtime::installs`]), by
/// plugin, icon file and pixel scale (`None`: it couldn't be).
#[derive(Clone, Default)]
struct IconCache {
    installs: u64,
    icons: Vec<(Id, Option<egui::TextureHandle>)>,
}

/// Draw plugin `m`'s tile in `rect`.
pub(crate) fn plugin_tile(ui: &Ui, t: &Tokens, s: &Session, m: &Manifest, rect: Rect) {
    let tex = icon(ui.ctx(), s, m);
    let color = m.color.as_deref().and_then(|c| Color32::from_hex(c).ok());
    let painter = ui.painter();
    if color.is_some() || tex.is_none() {
        painter.rect_filled(rect, CornerRadius::same(RADIUS), color.unwrap_or(t.hover));
    }
    match tex {
        Some(tex) => {
            let size = tex.size_vec2();
            let fit = rect.size() / size.max_elem().max(1.0) * size;
            egui::Image::new(&tex).corner_radius(RADIUS).paint_at(ui, Rect::from_center_size(rect.center(), fit));
        }
        None => {
            let ink = color.map_or(t.text, ink);
            let letter = m.name.chars().next().unwrap_or(' ').to_string();
            painter.text(rect.center(), Align2::CENTER_CENTER, letter, regular(11.0), ink);
        }
    }
}

/// Plugin `m`'s icon as a texture at the tile's size in physical pixels, drawn once and kept.
fn icon(ctx: &egui::Context, s: &Session, m: &Manifest) -> Option<egui::TextureHandle> {
    let name = m.icon.as_deref()?;
    let px = TILE * ctx.pixels_per_point();
    let (cache, key) = (Id::unique("plugin_tile_icons"), Id::unique((&m.id, name, px.to_bits())));
    let installs = s.plugins.installs;
    // Looked up in place: `get_temp` would clone every cached texture handle each frame.
    let hit = ctx.data_mut(|d| {
        let c = d.get_temp_mut_or_default::<IconCache>(cache);
        if c.installs != installs {
            *c = IconCache { installs, icons: Vec::new() };
        }
        c.icons.iter().find(|(k, _)| *k == key).map(|(_, t)| t.clone())
    });
    if let Some(tex) = hit {
        return tex;
    }
    let tex = draw_icon(s, m, px).map(|image| ctx.load_texture(format!("plugin-icon-{}", m.id), image, egui::TextureOptions::LINEAR));
    ctx.data_mut(|d| d.get_temp_mut_or_default::<IconCache>(cache).icons.push((key, tex.clone())));
    tex
}

/// The letter's colour on tile colour `bg`: black or white, whichever contrasts more, which is
/// always at least 4.5:1.
fn ink(bg: Color32) -> Color32 {
    if figcraft_color::Color::from_rgba8(bg.r(), bg.g(), bg.b(), 255).is_dark() { Color32::WHITE } else { Color32::BLACK }
}

/// Plugin `m`'s icon drawn `px` pixels on its longer side.
fn draw_icon(s: &Session, m: &Manifest, px: f32) -> Option<egui::ColorImage> {
    match plugins::icon(s, &m.id)? {
        PluginIcon::Vector(doc, id) => {
            let n = doc.node(id)?;
            let side = n.width.max(n.height);
            if side <= 0.0 {
                return None;
            }
            let pix = figcraft_render::render_node(&doc, id, f64::from(px) / side)?;
            Some(crate::render_worker::screen_image(&pix, doc.color_profile))
        }
        PluginIcon::Picture(bytes) => {
            let pic = figcraft_format::thumbnail::decode_thumbnail(&bytes, px.ceil() as u32)?;
            Some(egui::ColorImage::from_rgba_unmultiplied([pic.width as usize, pic.height as usize], &pic.rgba))
        }
    }
}

#[cfg(test)]
#[path = "plugin_tile_tests.rs"]
mod tests;
