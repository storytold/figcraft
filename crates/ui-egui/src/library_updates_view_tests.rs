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

/// A gradient whose second stop changed and a column grid whose alignment changed: each shows
/// the changed value here beside the library's.
#[test]
fn gradient_and_grid_alignment_updates_show_their_values() {
    let (d, path) = library_path("gradient-grid");
    let mut lib = Session::new();
    let gradient = |end: &str| {
        json!([{"type": "gradient", "kind": "linear", "from": [0, 0.5], "to": [1, 0.5], "width": [0, 0],
            "stops": [{"position": 0, "color": "#ff0000"}, {"position": 1, "color": end}]}])
    };
    ex(&mut lib, "style.create", json!({"type": "paint", "name": "Sunset", "value": gradient("#0000ff")}));
    let grid = |align: &str| json!([{"kind": "columns", "count": 4, "size": 60, "gutter": 20, "align": align}]);
    ex(&mut lib, "style.create", json!({"type": "grid", "name": "Columns", "value": grid("stretch")}));
    let lid = ex(&mut lib, "library.publish", json!({}))["id"].clone();
    ex(&mut lib, "file.saveAs", json!({"path": path}));
    let mut s = Session::new();
    ex(&mut s, "library.add", json!({"path": path}));
    let f = ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 200, "height": 200}))["id"].clone();
    ex(&mut s, "select.set", json!({"ids": [f]}));
    ex(&mut s, "library.applyStyle", json!({"library": lid, "style": "Sunset"}));
    ex(&mut s, "library.applyStyle", json!({"library": lid, "style": "Columns"}));
    ex(&mut lib, "style.update", json!({"style": "Sunset", "value": gradient("#00ff00")}));
    ex(&mut lib, "style.update", json!({"style": "Columns", "value": grid("center")}));
    republish(&mut lib);

    let mut u = review(s);
    let s = shapes(&mut u);
    assert!(
        has_text(&s, "Gradient: FF0000 0%, 0000FF 100%") && has_text(&s, "Gradient: FF0000 0%, 00FF00 100%"),
        "the stops, here and in the library"
    );
    assert!(has_text(&s, "Columns · Alignment") && has_text(&s, "Stretch") && has_text(&s, "Center"), "the alignment, here and in the library");
    assert!(!has_text(&s, "Columns · Gutter"), "what didn't change isn't listed");
    let _ = std::fs::remove_dir_all(&d);
}

/// Two effects swapped, nothing else changed, and a gradient stop moved by a fraction of a
/// percent: both show what changed.
#[test]
fn effect_order_and_fractional_stop_updates_show() {
    let (d, path) = library_path("order");
    let mut lib = Session::new();
    let blur = json!({"type": "layerBlur", "radius": 4});
    let noise = json!({"type": "noise"});
    ex(&mut lib, "style.create", json!({"type": "effect", "name": "Grain", "value": [blur, noise]}));
    let gradient = |at: f64| {
        json!([{"type": "gradient", "kind": "linear", "from": [0, 0.5], "to": [1, 0.5], "width": [0, 0],
            "stops": [{"position": 0, "color": "#ff0000"}, {"position": at, "color": "#0000ff"}]}])
    };
    ex(&mut lib, "style.create", json!({"type": "paint", "name": "Sunset", "value": gradient(0.5)}));
    let lid = ex(&mut lib, "library.publish", json!({}))["id"].clone();
    ex(&mut lib, "file.saveAs", json!({"path": path}));
    let mut s = Session::new();
    ex(&mut s, "library.add", json!({"path": path}));
    let f = ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 200, "height": 200}))["id"].clone();
    ex(&mut s, "select.set", json!({"ids": [f]}));
    ex(&mut s, "library.applyStyle", json!({"library": lid, "style": "Grain"}));
    ex(&mut s, "library.applyStyle", json!({"library": lid, "style": "Sunset"}));
    ex(&mut lib, "style.update", json!({"style": "Grain", "value": [noise, blur]}));
    ex(&mut lib, "style.update", json!({"style": "Sunset", "value": gradient(0.50125)}));
    republish(&mut lib);

    let mut u = review(s);
    let s = shapes(&mut u);
    assert!(has_text(&s, "Order") && has_text(&s, "Layer blur, Noise") && has_text(&s, "Noise, Layer blur"), "the order, here and in the library");
    assert!(has_text(&s, "Gradient: FF0000 0%, 0000FF 50%") && has_text(&s, "Gradient: FF0000 0%, 0000FF 50.125%"), "the stop, to its fraction");
    let _ = std::fs::remove_dir_all(&d);
}

/// Gradient stops however close, and numbers however close, never read alike when they differ;
/// values stored in single precision read as typed.
#[test]
fn values_that_differ_never_read_alike() {
    let paint = |at: f64| -> figcraft_doc::StyleKind {
        serde_json::from_value(json!({"type": "paint", "paints": [{"type": "gradient", "kind": "linear", "from": [0, 0.5], "to": [1, 0.5],
            "width": [0, 0], "stops": [{"position": at, "color": "#ff0000"}]}]}))
        .unwrap()
    };
    let shown = |k: &figcraft_doc::StyleKind| crate::style_picker::style_properties(k)[0].1.1.clone();
    let (a, b) = (shown(&paint(0.000000001)), shown(&paint(0.000000002)));
    assert_ne!(a, b, "{a} and {b}");
    assert_eq!(shown(&paint(0.3)), "Gradient: FF0000 30%");
    let grid = |gutter: f64| -> figcraft_doc::StyleKind {
        serde_json::from_value(json!({"type": "grid", "grids": [{"kind": "columns", "gutter": gutter}]})).unwrap()
    };
    let gutter = |k: &figcraft_doc::StyleKind| crate::style_picker::style_properties(k).into_iter().find(|(l, _)| l.ends_with("Gutter")).unwrap().1.1;
    assert_ne!(gutter(&grid(20.0000001)), gutter(&grid(20.0000002)));
    // A double that a single-precision number would round to is still another double.
    assert_ne!(gutter(&grid(20.1)), gutter(&grid(f64::from(20.1_f32))));
    assert_eq!(gutter(&grid(20.0)), "20");
    // A single-precision setting reads as its own shortest digits, not its double's.
    let noise = |opacity: f32| {
        let fx = figcraft_doc::Effect { kind: figcraft_doc::EffectKind::Noise(figcraft_doc::Noise { opacity, ..Default::default() }), visible: true };
        let props = crate::style_picker::style_properties(&figcraft_doc::StyleKind::Effect { effects: vec![fx] });
        props.into_iter().find(|(l, _)| l.ends_with("Opacity")).unwrap().1.1
    };
    assert_eq!(noise(0.3), "0.3");
    assert_ne!(noise(0.3), noise(f32::from_bits(0.3_f32.to_bits() + 1)));
    // A text style's line height and letter spacing keep their digits and units.
    let text = |line: figcraft_doc::LineHeight, spacing: figcraft_doc::LetterSpacing| {
        let style = figcraft_doc::TextStyle { line_height: line, letter_spacing: spacing, ..Default::default() };
        let props = crate::style_picker::style_properties(&figcraft_doc::StyleKind::Text { style, paragraph: Default::default() });
        let at = |label: &str| props.iter().find(|(l, _)| l == label).unwrap().1.1.clone();
        (at("Line height"), at("Letter spacing"))
    };
    use figcraft_doc::{LetterSpacing as S, LineHeight as H};
    let (a, b) = (text(H::Pixels(20.001), S::Pixels(0.001)), text(H::Pixels(20.004), S::Pixels(0.004)));
    assert!(a.0 != b.0 && a.1 != b.1, "{a:?} and {b:?}");
    assert_eq!(text(H::Percent(120.0), S::Percent(-2.5)), ("120%".to_string(), "-2.5%".to_string()));
}

/// A new variable that reads another new one says on its row that it brings it.
#[test]
fn a_new_alias_row_names_the_new_variable_it_brings() {
    let (d, path) = library_path("requires");
    let mut lib = Session::new();
    ex(&mut lib, "variable.createCollection", json!({"name": "Theme"}));
    ex(&mut lib, "variable.create", json!({"collection": "Theme", "name": "size", "type": "number", "value": 1}));
    let lid = ex(&mut lib, "library.publish", json!({}))["id"].clone();
    ex(&mut lib, "file.saveAs", json!({"path": path}));
    let mut s = Session::new();
    ex(&mut s, "library.add", json!({"path": path}));
    ex(&mut s, "library.extendCollection", json!({"library": lid, "collection": "Theme", "name": "Mine"}));
    ex(&mut lib, "variable.create", json!({"collection": "Theme", "name": "gap", "type": "number", "value": 8}));
    ex(&mut lib, "variable.create", json!({"collection": "Theme", "name": "pad", "type": "number", "value": 0}));
    ex(&mut lib, "variable.set", json!({"variable": "pad", "value": {"alias": "gap"}}));
    republish(&mut lib);

    let mut u = review(s);
    let s = shapes(&mut u);
    assert!(has_text(&s, "pad") && has_text(&s, "Also accepts"), "the alias's row says it brings another");
    assert_eq!(texts_of(&s, "gap"), 2, "the variable it brings, as its own row and on the alias's");
    let _ = std::fs::remove_dir_all(&d);
}

fn texts_of(shapes: &[Shape], s: &str) -> usize {
    crate::live_tests::texts(shapes).iter().filter(|(t, _, _)| t == s).count()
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
