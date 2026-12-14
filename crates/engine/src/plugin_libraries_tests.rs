//! A plugin enables the libraries it ships (#2752): `library.add` takes only a name its manifest's
//! `permissions.libraries` declares, read from the plugin's own `assets` folder; any other library,
//! a path, a plugin without the permission or one imported without its folder is refused.

use serde_json::{Value, json};

use crate::Session;
use crate::components::tests::ex;
use crate::plugins_tests::{OnRefusal, TempDir, install, layer_count, run_err, script, undo_len};

const ID: &str = "org.test.kit";

/// A plugin folder whose `assets` hold `Kit.figcraft`, a library with a `Logo` component; beside it
/// `Other.figcraft`, another library. The plugin makes `calls`; its allowlist names only
/// `library.place` (the libraries it names allow `library.add`). Returns the folder and the
/// library's id.
fn kit(name: &str, libraries: &[&str], calls: impl Fn(&str) -> Vec<(&'static str, Value)>) -> (TempDir, String) {
    let dir = TempDir(std::env::temp_dir().join(format!("figcraft-plugin-libraries-{name}-{}", std::process::id())));
    let assets = dir.0.join("plugin").join("assets");
    std::fs::create_dir_all(&assets).unwrap();
    let mut lib = Session::new();
    ex(&mut lib, "node.create", json!({"type": "component", "name": "Logo", "width": 20, "height": 20}));
    let id = ex(&mut lib, "library.publish", json!({}))["id"].as_str().unwrap().to_string();
    for file in [assets.join("Kit.figcraft"), dir.0.join("Other.figcraft")] {
        ex(&mut lib, "file.saveAs", json!({"path": file.to_string_lossy()}));
    }
    let manifest = json!({"id": ID, "name": "Kit", "version": "1.0.0", "main": "plugin.wasm", "api": 8,
                          "permissions": {"access": "write", "commands": ["library.place"], "libraries": libraries}});
    std::fs::write(dir.0.join("plugin").join("figcraft-plugin.json"), manifest.to_string()).unwrap();
    std::fs::write(dir.0.join("plugin").join("plugin.wasm"), script(&calls(&id), OnRefusal::Fail, "")).unwrap();
    (dir, id)
}

fn import(dir: &TempDir) -> Session {
    let mut s = Session::new();
    ex(&mut s, "plugin.import", json!({"path": dir.0.join("plugin").to_string_lossy()}));
    s
}

fn enabled(s: &Session) -> usize {
    s.doc().unwrap().libraries.enabled.len()
}

#[test]
fn a_plugin_enables_the_library_it_ships_and_places_from_it() {
    let (dir, _) = kit("ships", &["Kit.figcraft"], |id| {
        vec![("library.add", json!({"path": "Kit.figcraft"})), ("library.place", json!({"library": id, "component": "Logo"}))]
    });
    let mut s = import(&dir);
    let before = undo_len(&s);
    ex(&mut s, "plugin.run", json!({"id": ID}));
    let link = &s.doc().unwrap().libraries.enabled[0];
    assert!(std::path::Path::new(&link.path).starts_with(dir.0.join("plugin").join("assets")), "{}", link.path);
    assert_eq!(layer_count(&s), 1, "the component was placed");
    assert_eq!(undo_len(&s), before + 1, "one undo step");
    ex(&mut s, "edit.undo", json!({}));
    assert_eq!((enabled(&s), layer_count(&s)), (0, 0));
}

#[test]
fn any_other_library_or_plugin_is_refused() {
    let other = |dir: &std::path::Path| dir.join("Other.figcraft").to_string_lossy().into_owned();
    for (case, path) in [("absolute", None), ("relative", Some("../Other.figcraft")), ("undeclared", Some("Icons.figcraft"))] {
        let (dir, _) = kit(case, &["Kit.figcraft"], |_| vec![]);
        let path = path.map_or_else(|| other(&dir.0), str::to_string);
        std::fs::write(dir.0.join("plugin").join("plugin.wasm"), script(&[("library.add", json!({"path": path}))], OnRefusal::Fail, "")).unwrap();
        let mut s = import(&dir);
        assert!(run_err(&mut s, ID).contains("permissions.libraries"), "{case}");
        assert_eq!(enabled(&s), 0, "{case}");
    }

    // A declared library whose file is missing fails without telling the plugin where it looked.
    let (dir, _) = kit("missing", &["Kit.figcraft", "Gone.figcraft"], |_| vec![("library.add", json!({"path": "Gone.figcraft"}))]);
    let mut s = import(&dir);
    let e = run_err(&mut s, ID);
    assert!(e.contains("could not be enabled") && !e.contains("Gone.figcraft") && !e.contains("assets"), "{e}");
    assert_eq!(enabled(&s), 0);

    // Without the permission, `library.add` stays closed.
    let (dir, _) = kit("none", &[], |_| vec![("library.add", json!({"path": "Kit.figcraft"}))]);
    let mut s = import(&dir);
    assert!(run_err(&mut s, ID).contains("isn't available to plugins"));

    // Imported without its folder, a plugin has no assets to enable.
    let mut s = Session::new();
    let manifest = json!({"id": ID, "name": "Kit", "main": "plugin.wasm", "api": 8,
                          "permissions": {"access": "write", "libraries": ["Kit.figcraft"]}});
    install(&mut s, manifest, &script(&[("library.add", json!({"path": "Kit.figcraft"}))], OnRefusal::Fail, ""));
    assert!(run_err(&mut s, ID).contains("without its folder"));
    assert_eq!(enabled(&s), 0);
}
