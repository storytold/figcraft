//! A plugin's tile reads its icon once: an SVG becomes a texture at the tile's pixel size, and an
//! icon that can't be drawn is remembered as missing instead of read again every frame. The Actions
//! palette and the Plugins window paint each plugin's SVG or PNG icon, and its colour behind a letter.

use figcraft_engine::Session;
use figcraft_engine::plugins::InstalledPlugin;
use serde_json::json;

const SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="48" height="24"><rect width="48" height="24" fill="#02DA96"/></svg>"##;

/// A session with plugin `id` installed from a folder whose `assets/icon.svg` holds `svg`.
fn session(id: &str, svg: &str) -> (std::path::PathBuf, Session) {
    let dir = std::env::temp_dir().join(format!("figcraft-plugin-tile-{id}-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    std::fs::write(dir.join("assets").join("icon.svg"), svg).unwrap();
    let mut s = Session::new();
    let plugin: InstalledPlugin = serde_json::from_value(json!({
        "manifest": {"id": id, "name": "Tile", "main": "plugin.wasm", "icon": "icon.svg"},
        "path": dir.join("figcraft-plugin.json").to_string_lossy(),
    }))
    .unwrap();
    s.prefs.plugins.push(plugin);
    (dir, s)
}

#[test]
fn an_svg_icon_fits_the_tile_and_a_broken_one_is_kept_as_missing() {
    let ctx = crate::framework::headless_context();
    let (dir, s) = session("org.test.tile", SVG);
    let m = &s.prefs.plugins[0].manifest;
    let tex = super::icon(&ctx, &s, m).expect("the icon is drawn");
    let [w, h] = tex.size();
    let px = (super::TILE * ctx.pixels_per_point()).round() as usize;
    assert!(w.abs_diff(px) <= 1 && h < w, "fitted to the tile, aspect kept: {w}×{h}");
    assert_eq!(super::icon(&ctx, &s, m).map(|t| t.id()), Some(tex.id()), "drawn once and kept");

    let (broken, mut s) = session("org.test.broken", "<svg");
    let m = &s.prefs.plugins[0].manifest;
    assert!(super::icon(&ctx, &s, m).is_none());
    // Fixed on disk, the same version is still remembered as missing: nothing is read per frame.
    std::fs::write(broken.join("assets").join("icon.svg"), SVG).unwrap();
    assert!(super::icon(&ctx, &s, m).is_none());
    // Imported again (`plugin.import` counts every install), the repaired icon shows.
    s.plugins.installs += 1;
    let m = &s.prefs.plugins[0].manifest;
    assert!(super::icon(&ctx, &s, m).is_some(), "drawn again after the plugin is replaced");
    for d in [dir, broken] {
        let _ = std::fs::remove_dir_all(d);
    }
}

#[test]
fn the_letter_reads_on_every_tile_colour() {
    let contrast = |a: egui::Color32, b: egui::Color32| {
        let c = |x: egui::Color32| figcraft_color::Color::from_rgba8(x.r(), x.g(), x.b(), 255);
        c(a).contrast(c(b))
    };
    // Greys across the black/white boundary, and a green whose ink a cruder brightness gets wrong.
    let greys = (0..=255).map(|v| egui::Color32::from_rgb(v, v, v));
    for bg in greys.chain([egui::Color32::from_rgb(0x00, 0x95, 0x00), egui::Color32::from_rgb(0x02, 0xDA, 0x96)]) {
        assert!(contrast(super::ink(bg), bg) >= 4.5, "{bg:?}");
    }
}

/// The fill colours and textures of every rectangle and mesh `shapes` paint, nested ones included.
fn fills(shapes: &[egui::epaint::ClippedShape]) -> Vec<(egui::Color32, egui::TextureId)> {
    fn walk(shape: &egui::Shape, out: &mut Vec<(egui::Color32, egui::TextureId)>) {
        match shape {
            egui::Shape::Rect(r) => out.push((r.fill, r.fill_texture_id())),
            egui::Shape::Mesh(m) => out.push((egui::Color32::TRANSPARENT, m.texture_id)),
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    shapes.iter().for_each(|c| walk(&c.shape, &mut out));
    out
}

#[test]
fn the_palette_and_the_plugins_window_draw_each_plugins_tile() {
    let dir = std::env::temp_dir().join(format!("figcraft-plugin-tiles-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    std::fs::write(dir.join("assets").join("icon.svg"), SVG).unwrap();
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(8, 8, image::Rgba([200, 40, 40, 255])).write_to(&mut png, image::ImageFormat::Png).unwrap();
    std::fs::write(dir.join("assets").join("icon.png"), png.into_inner()).unwrap();
    let violet = egui::Color32::from_rgb(0x7A, 0x3F, 0xD0);
    let mut s = Session::new();
    for manifest in [
        json!({"id": "org.test.vector", "name": "Vector", "main": "p.wasm", "icon": "icon.svg"}),
        json!({"id": "org.test.picture", "name": "Picture", "main": "p.wasm", "icon": "icon.png", "color": "#202020"}),
        json!({"id": "org.test.violet", "name": "Violet", "main": "p.wasm", "color": "#7A3FD0"}),
        json!({"id": "org.test.plain", "name": "Plain", "main": "p.wasm"}),
    ] {
        let manifest = figcraft_engine::plugins::Manifest::from_value(&manifest).unwrap();
        s.prefs.plugins.push(InstalledPlugin {
            manifest,
            path: Some(dir.join("figcraft-plugin.json").to_string_lossy().into()),
            source: None,
            pinned_command: None,
        });
    }
    let mut u = crate::layers_drag_tests::Ui::new(s);
    // One surface at a time: the palette and the Plugins window overlap.
    for surface in ["palette", "Plugins window"] {
        let palette = surface == "palette";
        u.app.ui.palette = palette.then(String::new);
        u.app.ui.palette_tab = crate::menus::PaletteTab::Plugins;
        u.app.ui.plugins_window = !palette;
        // Enough frames for the surface's fade-in to end.
        let mut shapes = Vec::new();
        for _ in 0..30 {
            shapes = u.frame_output(Vec::new()).shapes;
        }
        let drawn = fills(&shapes);
        // The icons the tiles drew this frame, at the frame's pixel scale.
        let icons: Vec<egui::TextureId> = u.ctx.data_mut(|d| {
            let c = d.get_temp_mut_or_default::<super::IconCache>(egui::Id::unique("plugin_tile_icons"));
            c.icons.iter().filter_map(|(_, t)| t.as_ref().map(egui::TextureHandle::id)).collect()
        });
        assert_eq!(icons.len(), 2, "the SVG and the PNG icon are drawn in the {surface}");
        for tex in icons {
            assert!(drawn.iter().any(|(_, t)| *t == tex), "each icon is painted in the {surface}");
        }
        assert!(drawn.iter().any(|(c, _)| *c == violet), "Violet's colour fills its tile in the {surface}");
    }
    let _ = std::fs::remove_dir_all(dir);
}
