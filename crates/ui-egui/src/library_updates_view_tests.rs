//! The Assets panel's Library updates view: what it compares, and how much of a long list it
//! renders.

use egui::Shape;
use figcraft_engine::Session;
use serde_json::{Value, json};

use crate::layers_drag_tests::Ui;
use crate::live_tests::{flat, has_text, text_center};

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    match s.execute(cmd, &p) {
        Ok(v) => v,
        Err(e) => panic!("{cmd} {p}: {e}"),
    }
}

/// A scratch library file for one test.
fn library_path(name: &str) -> (std::path::PathBuf, String) {
    let d = std::env::temp_dir().join(format!("figcraft-updates-view-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let path = d.join("kit.figcraft").to_string_lossy().into_owned();
    (d, path)
}

fn republish(lib: &mut Session) {
    ex(lib, "library.publish", json!({}));
    ex(lib, "file.save", json!({}));
}

fn shapes(u: &mut Ui) -> Vec<Shape> {
    flat(&u.frame_output(vec![]).shapes)
}

/// The Assets panel with its updates view open.
fn review(s: Session) -> Ui {
    let mut u = Ui::new(s);
    u.app.ui.left_tab = crate::LeftTab::Assets;
    let at = text_center(&shapes(&mut u), "Review");
    u.button(at, true);
    u.button(at, false);
    u.frame(vec![]);
    u
}

/// A variable whose library update changes only its Dark value shows the Dark values side by
/// side, not the unchanged first mode's.
#[test]
fn a_variable_changed_outside_its_first_mode_shows_that_mode() {
    let (d, path) = library_path("modes");
    let mut lib = Session::new();
    ex(&mut lib, "variable.createCollection", json!({"name": "Theme", "modes": ["Light", "Dark"]}));
    ex(
        &mut lib,
        "variable.create",
        json!({"collection": "Theme", "name": "primary", "type": "color", "values": {"Light": "#0000ff", "Dark": "#ffffff"}}),
    );
    let lid = ex(&mut lib, "library.publish", json!({}))["id"].clone();
    ex(&mut lib, "file.saveAs", json!({"path": path}));
    let mut s = Session::new();
    ex(&mut s, "library.add", json!({"path": path}));
    let r = ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 40, "height": 40}))["id"].clone();
    ex(&mut s, "library.bindVariable", json!({"library": lid, "variable": "primary", "field": "fill", "ids": [r]}));
    ex(&mut lib, "variable.set", json!({"variable": "primary", "mode": "Dark", "value": "#00ff00"}));
    republish(&mut lib);

    let mut u = review(s);
    let s = shapes(&mut u);
    assert!(has_text(&s, "primary"));
    assert!(has_text(&s, "Dark") && !has_text(&s, "Light"), "the changed mode is the one compared");
    assert!(has_text(&s, "FFFFFF") && has_text(&s, "00FF00"), "its value here beside the library's");
    let _ = std::fs::remove_dir_all(&d);
}

/// A shadow style whose blur changed and a text style whose face changed, each keeping its name
/// and kind: the changed property shows with its value here beside the library's.
#[test]
fn a_style_update_shows_the_property_that_changed() {
    let (d, path) = library_path("styles");
    let mut lib = Session::new();
    ex(&mut lib, "style.create", json!({"type": "effect", "name": "Raised", "value": [{"type": "dropShadow", "radius": 4}]}));
    let text = |face: &str| json!({"fontFamily": "Inter", "fontStyle": face, "fontSize": 16});
    ex(&mut lib, "style.create", json!({"type": "text", "name": "Body", "value": text("Regular")}));
    let lid = ex(&mut lib, "library.publish", json!({}))["id"].clone();
    ex(&mut lib, "file.saveAs", json!({"path": path}));
    let mut s = Session::new();
    ex(&mut s, "library.add", json!({"path": path}));
    let r = ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 40, "height": 40}))["id"].clone();
    ex(&mut s, "select.set", json!({"ids": [r]}));
    ex(&mut s, "library.applyStyle", json!({"library": lid, "style": "Raised"}));
    let t = ex(&mut s, "node.create", json!({"type": "text", "x": 0, "y": 80, "text": "Hi"}))["id"].clone();
    ex(&mut s, "select.set", json!({"ids": [t]}));
    ex(&mut s, "library.applyStyle", json!({"library": lid, "style": "Body"}));
    ex(&mut lib, "style.update", json!({"style": "Raised", "value": [{"type": "dropShadow", "radius": 12}]}));
    ex(&mut lib, "style.update", json!({"style": "Body", "value": text("Bold")}));
    republish(&mut lib);

    let mut u = review(s);
    let s = shapes(&mut u);
    assert!(has_text(&s, "Drop shadow · Blur") && has_text(&s, "4") && has_text(&s, "12"), "the blur, here and in the library");
    assert!(!has_text(&s, "Drop shadow · Spread"), "what didn't change isn't listed");
    assert!(has_text(&s, "Font style") && has_text(&s, "Regular") && has_text(&s, "Bold"), "the face, here and in the library");
    let _ = std::fs::remove_dir_all(&d);
}

/// A long list of component updates renders thumbnails only for the rows near the view, as the
/// asset tiles do, so the cache stays bounded however many updates there are.
#[test]
fn a_long_update_list_renders_only_the_thumbnails_near_the_view() {
    const N: usize = 16;
    let (d, path) = library_path("many");
    let mut lib = Session::new();
    let mains: Vec<Value> = (0..N)
        .map(|k| {
            let f = ex(&mut lib, "frame.create", json!({"x": k * 60, "y": 0, "width": 40, "height": 20, "name": format!("C{k}")}))["id"].clone();
            ex(&mut lib, "node.set", json!({"id": f, "props": {"fill": "#ff0000"}}));
            ex(&mut lib, "component.create", json!({"ids": [f]}))["id"].clone()
        })
        .collect();
    let lid = ex(&mut lib, "library.publish", json!({}))["id"].clone();
    ex(&mut lib, "file.saveAs", json!({"path": path}));
    let mut s = Session::new();
    ex(&mut s, "library.add", json!({"path": path}));
    for k in 0..N {
        ex(&mut s, "library.place", json!({"library": lid, "component": format!("C{k}"), "x": k * 60, "y": 0}));
    }
    for m in &mains {
        ex(&mut lib, "node.set", json!({"id": m, "props": {"fill": "#00ff00"}}));
    }
    republish(&mut lib);

    let mut u = review(s);
    for _ in 0..(N / 4) {
        u.frame(vec![]);
    }
    let rendered = crate::assets_panel::cached_thumbnails(&u.ctx).len();
    assert!(rendered > 0, "the rows in view show their thumbnails");
    assert!(rendered < N, "rows far out of view render none: {rendered} of {N}");
    let _ = std::fs::remove_dir_all(&d);
}
