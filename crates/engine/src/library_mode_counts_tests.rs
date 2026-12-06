//! What a file reports of a library's variable modes: how many of its layers choose each one, and
//! how often it chose one (choosing it on a layer, or copying or duplicating a layer that has it)
//! and set one back to automatic. A layer inside an instance has its component's modes and doesn't
//! count; local collections count nothing; an undo takes the layers back, not the totals.

use serde_json::{Value, json};

use crate::Session;
use crate::components::tests::{ex, idv};
use crate::library_server::mode_report;
use figcraft_collab::message::ModeReport;
use figcraft_doc::NodeId;

/// A second file using a library that publishes a Theme collection with Light and Dark: its
/// session, the library's id and the local copy of the collection (once a mode was chosen).
fn user() -> (Session, String) {
    let mut a = Session::new();
    let theme = ex(&mut a, "variable.createCollection", json!({"name": "Theme", "modes": ["Light", "Dark"]}));
    ex(&mut a, "variable.create", json!({"name": "Surface", "type": "color", "collection": theme["id"], "value": "#FFFFFF"}));
    ex(&mut a, "library.publish", json!({}));
    let path = std::env::temp_dir().join(format!("figcraft-mode-counts-{}-{:?}.figcraft", std::process::id(), std::thread::current().id()));
    ex(&mut a, "file.save", json!({"path": path.to_string_lossy()}));
    let mut b = Session::new();
    let id = ex(&mut b, "library.add", json!({"path": path.to_string_lossy()}))["id"].as_str().unwrap().to_string();
    (b, id)
}

fn frame(s: &mut Session, x: i32) -> NodeId {
    idv(&ex(s, "frame.create", json!({"x": x, "y": 0, "width": 40, "height": 40})))
}

fn choose(s: &mut Session, lib: &str, mode: &str, ids: &[NodeId]) -> Value {
    ex(s, "library.setVariableMode", json!({"library": lib, "collection": "Theme", "mode": mode, "ids": ids.iter().map(|i| i.0).collect::<Vec<_>>()}))
}

/// The report's (layers, inserted, detached) for the mode whose id ends with `suffix` (`mode1`:
/// Light, `mode2`: Dark).
fn counts(r: &ModeReport, suffix: &str) -> (u32, u32, u32) {
    let of = |list: &[((String, String), u32)]| list.iter().find(|(k, _)| k.1.ends_with(suffix)).map_or(0, |c| c.1);
    (of(&r.layers), of(&r.inserted), of(&r.detached))
}

fn report(s: &Session, lib: &str) -> ModeReport {
    mode_report(s.doc().unwrap(), lib).expect("the file uses the library's collection")
}

#[test]
fn choosing_a_mode_reports_it_and_setting_it_back_drops_it() {
    let (mut s, lib) = user();
    assert!(mode_report(s.doc().unwrap(), &lib).is_none(), "nothing of the library's collections yet");
    let (one, two) = (frame(&mut s, 0), frame(&mut s, 100));
    let local = choose(&mut s, &lib, "Dark", &[one, two])["collection"].clone();
    assert_eq!(counts(&report(&s, &lib), "mode2"), (2, 2, 0));
    choose(&mut s, &lib, "Dark", &[one]);
    assert_eq!(counts(&report(&s, &lib), "mode2"), (2, 2, 0), "a layer that has it already adds nothing");

    ex(&mut s, "variable.setMode", json!({"ids": [two.0], "collection": local, "mode": null}));
    assert_eq!(counts(&report(&s, &lib), "mode2"), (1, 2, 1), "set back to automatic");
    choose(&mut s, &lib, "Light", &[one]);
    let r = report(&s, &lib);
    assert_eq!((counts(&r, "mode2"), counts(&r, "mode1")), ((0, 2, 1), (1, 1, 0)), "another mode replaces it: no detach");

    ex(&mut s, "edit.undo", json!({}));
    assert_eq!(counts(&report(&s, &lib), "mode2"), (1, 2, 1), "an undo gives the layer back, the totals stay");
}

#[test]
fn duplicating_a_layer_with_a_mode_chooses_it_again() {
    let (mut s, lib) = user();
    let one = frame(&mut s, 0);
    choose(&mut s, &lib, "Dark", &[one]);
    ex(&mut s, "select.set", json!({"ids": [one.0]}));
    ex(&mut s, "edit.duplicate", json!({}));
    assert_eq!(counts(&report(&s, &lib), "mode2"), (2, 2, 0));
}

#[test]
fn local_collections_and_layers_inside_instances_count_nothing() {
    let (mut s, lib) = user();
    let own = ex(&mut s, "variable.createCollection", json!({"name": "Own", "modes": ["A", "B"]}));
    let one = frame(&mut s, 0);
    ex(&mut s, "variable.setMode", json!({"ids": [one.0], "collection": own["id"], "mode": "B"}));
    assert!(mode_report(s.doc().unwrap(), &lib).is_none(), "a local collection isn't the library's");

    // A component whose inner frame chooses Dark: its instance's inner frame doesn't count.
    let outer = frame(&mut s, 200);
    let inner = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 10, "height": 10, "parent": outer.0})));
    choose(&mut s, &lib, "Dark", &[inner]);
    let main = ex(&mut s, "component.create", json!({"ids": [outer.0]}))["id"].clone();
    ex(&mut s, "instance.create", json!({"component": main, "x": 400, "y": 0}));
    assert_eq!(counts(&report(&s, &lib), "mode2").0, 1, "the main's frame alone");
}
