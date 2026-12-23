//! Importing a development plugin that reads the web (#1883): picking its manifest installs
//! nothing until the user approves the hosts it shows; one that doesn't read the web is imported at
//! once.

use figcraft_engine::Session;
use serde_json::json;

use crate::layers_drag_tests::Ui;
use crate::plugins_browse_tests::{centre, click, named, shows};

/// A plugin folder in the temp folder whose manifest has `permissions`; its manifest's path.
fn folder(tag: &str, permissions: serde_json::Value) -> String {
    let dir = std::env::temp_dir().join(format!("figcraft-import-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let wasm =
        wat::parse_str(r#"(module (memory (export "memory") 1) (func (export "figcraft_run") (param i32) (result i32) i32.const 0))"#).unwrap();
    std::fs::write(dir.join("p.wasm"), wasm).unwrap();
    let manifest =
        json!({"id": format!("org.test.{tag}"), "name": "Catalogue", "version": "1.0.0", "main": "p.wasm", "api": 9, "permissions": permissions});
    let path = dir.join("figcraft-plugin.json");
    std::fs::write(&path, manifest.to_string()).unwrap();
    path.to_string_lossy().into_owned()
}

#[test]
fn a_plugin_that_reads_the_web_is_imported_only_once_its_hosts_are_approved() {
    let mut u = Ui::new(Session::new());
    u.ctx.enable_accesskit();
    let path = folder("web", json!({"network": {"allowedDomains": ["catalogue.example.org"]}}));
    crate::plugins_ui::picked(&mut u.app, path.clone());
    assert!(u.app.session.prefs.plugins.is_empty(), "nothing is installed before the user approves");
    assert!(u.app.ui.plugins_manage.import.is_some(), "it asks first");
    // A new window's first frame only measures it.
    u.frame(vec![]);
    assert!(shows(&mut u, "https://catalogue.example.org"), "the confirmation names the host");
    let import = named(&mut u, "Import");
    click(&mut u, centre(&import[0]));
    let p = &u.app.session.prefs.plugins;
    assert_eq!(p.len(), 1);
    assert!(p[0].manifest.permissions.network.is_some());
    assert_eq!(u.app.ui.plugins_manage.import, None);
    let _ = std::fs::remove_dir_all(std::path::Path::new(&path).parent().unwrap());

    // One that doesn't read the web needs no approval.
    let plain = folder("plain", json!({"access": "read"}));
    crate::plugins_ui::picked(&mut u.app, plain.clone());
    assert_eq!(u.app.session.prefs.plugins.len(), 2);
    assert_eq!(u.app.ui.plugins_manage.import, None);
    let _ = std::fs::remove_dir_all(std::path::Path::new(&plain).parent().unwrap());
}

/// A plugin that sends data (API 12) says so in its confirmation, with its methods.
#[test]
fn the_confirmation_says_when_a_plugin_sends_data() {
    let mut u = Ui::new(Session::new());
    u.ctx.enable_accesskit();
    let path = folder("send", json!({}));
    let manifest = json!({"id": "org.test.send", "name": "Sender", "version": "1.0.0", "main": "p.wasm", "api": 12,
                          "permissions": {"access": "write", "network": {"allowedDomains": ["api.example.org"], "methods": ["GET", "POST"]}}});
    std::fs::write(&path, manifest.to_string()).unwrap();
    crate::plugins_ui::picked(&mut u.app, path.clone());
    assert!(u.app.session.prefs.plugins.is_empty(), "nothing is installed before the user approves");
    u.frame(vec![]);
    assert!(shows(&mut u, "send data"), "the confirmation says it sends data");
    assert!(shows(&mut u, "GET, POST"), "and names its methods");
    let _ = std::fs::remove_dir_all(std::path::Path::new(&path).parent().unwrap());
}

/// A plugin that enables team libraries waits for approval too, and the confirmation names the
/// library's server without the link's token.
#[test]
fn a_plugin_that_enables_team_libraries_is_imported_only_once_approved() {
    let mut u = Ui::new(Session::new());
    u.ctx.enable_accesskit();
    let path = folder("team", json!({}));
    let link = "figcraft://join?host=design.example.org:47900&file=f1&token=0123456789abcdef";
    let manifest = json!({"id": "org.test.team", "name": "Team kit", "version": "1.0.0", "main": "p.wasm", "api": 11,
                          "permissions": {"access": "write", "teamLibraries": [link]}});
    std::fs::write(&path, manifest.to_string()).unwrap();
    crate::plugins_ui::picked(&mut u.app, path.clone());
    assert!(u.app.session.prefs.plugins.is_empty(), "nothing is installed before the user approves");
    u.frame(vec![]);
    assert!(shows(&mut u, "design.example.org:47900"), "the confirmation names the server");
    assert!(!shows(&mut u, "0123456789abcdef"), "but not the token");
    let import = named(&mut u, "Import");
    click(&mut u, centre(&import[0]));
    assert_eq!(u.app.session.prefs.plugins.len(), 1);
    let _ = std::fs::remove_dir_all(std::path::Path::new(&path).parent().unwrap());
}
