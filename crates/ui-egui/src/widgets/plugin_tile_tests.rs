//! A plugin's tile reads its icon once: an SVG becomes a texture at the tile's pixel size, and an
//! icon that can't be drawn is remembered as missing instead of read again every frame.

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

    let (broken, s) = session("org.test.broken", "<svg");
    let m = &s.prefs.plugins[0].manifest;
    assert!(super::icon(&ctx, &s, m).is_none());
    // Fixed on disk, the same version is still remembered as missing: nothing is read per frame.
    std::fs::write(broken.join("assets").join("icon.svg"), SVG).unwrap();
    assert!(super::icon(&ctx, &s, m).is_none());
    for d in [dir, broken] {
        let _ = std::fs::remove_dir_all(d);
    }
}
