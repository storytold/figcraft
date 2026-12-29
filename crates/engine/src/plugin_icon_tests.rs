//! A plugin's icon (#3091): its manifest names an `.svg` or `.png` of its `assets` folder, which
//! [`plugins::icon`] reads for the menus' tiles; a missing file or a plugin imported without its
//! folder has none (the tile falls back to its letter).

use serde_json::json;

use crate::Session;
use crate::components::tests::ex;
use crate::plugins::{self, PluginIcon};
use crate::plugins_tests::{OnRefusal, TempDir, install, script};

const ID: &str = "org.test.icon";
const SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24"><rect width="24" height="24" fill="#02DA96"/></svg>"##;

/// A plugin folder whose manifest names `icon`, with `files` in its `assets` folder.
fn folder(name: &str, icon: &str, files: &[(&str, &[u8])]) -> (TempDir, Session) {
    let dir = TempDir(std::env::temp_dir().join(format!("figcraft-plugin-icon-{name}-{}", std::process::id())));
    let assets = dir.0.join("assets");
    std::fs::create_dir_all(&assets).unwrap();
    for (file, data) in files {
        std::fs::write(assets.join(file), data).unwrap();
    }
    let manifest = json!({"id": ID, "name": "Icon", "main": "plugin.wasm", "icon": icon, "color": "#02da96"});
    std::fs::write(dir.0.join("figcraft-plugin.json"), manifest.to_string()).unwrap();
    std::fs::write(dir.0.join("plugin.wasm"), script(&[], OnRefusal::Fail, "")).unwrap();
    let mut s = Session::new();
    ex(&mut s, "plugin.import", json!({"path": dir.0.to_string_lossy()}));
    (dir, s)
}

#[test]
fn an_svg_icon_is_read_from_the_plugins_assets() {
    let (dir, mut s) = folder("svg", "assets/icon.svg", &[("icon.svg", SVG.as_bytes())]);
    let listed = ex(&mut s, "plugin.list", json!({}));
    assert_eq!((listed["plugins"][0]["icon"].as_str(), listed["plugins"][0]["color"].as_str()), (Some("icon.svg"), Some("#02DA96")));
    let Some(PluginIcon::Vector(doc, layer)) = plugins::icon(&s, ID) else { panic!("no vector icon") };
    assert!(doc.node(layer).is_some_and(|n| n.width > 0.0 && n.height > 0.0));
    // Imported again (a new icon, same id and version): the menus' tiles know to draw it again.
    let before = s.plugins.installs;
    ex(&mut s, "plugin.import", json!({"path": dir.0.to_string_lossy()}));
    assert!(s.plugins.installs > before);
}

#[test]
fn a_png_icon_comes_back_as_its_bytes() {
    let (_dir, s) = folder("png", "icon.png", &[("icon.png", b"\x89PNG not really")]);
    assert!(matches!(plugins::icon(&s, ID), Some(PluginIcon::Picture(b)) if b.starts_with(b"\x89PNG")));
}

#[test]
fn no_icon_without_the_file_or_the_folder() {
    let (_dir, s) = folder("missing", "icon.svg", &[]);
    assert!(plugins::icon(&s, ID).is_none());
    let (_dir, s) = folder("broken", "icon.svg", &[("icon.svg", b"<svg")]);
    assert!(plugins::icon(&s, ID).is_none());
    let mut s = Session::new();
    install(&mut s, json!({"id": ID, "name": "Icon", "main": "plugin.wasm", "icon": "icon.svg"}), &script(&[], OnRefusal::Fail, ""));
    assert!(plugins::icon(&s, ID).is_none());
}
