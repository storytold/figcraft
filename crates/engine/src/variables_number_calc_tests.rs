//! Number calculations: `{calc: {op: add|sub|mul|div, args: [{variable} | {literal}, …]}}` as
//! per-mode variable values — create and set shapes, lazy propagation to bound layers and mode
//! switches, composition over aliases and other calculations, set-time refusal of cycles, divide
//! by zero, overflow and bad operands (leaving the variable untouched), deletion flattening,
//! undo/redo exactness, save/load round trip, exports, prototype expression refusal and junk input.

use serde_json::{Value, json};

use crate::Session;
use crate::components::tests::ex;
use crate::error::EngineError;
use crate::plugins_tests::rect;
use crate::variables_behaviour_tests::vid;
use crate::widgets_tests::err;

/// A "Radius" collection (mode M) with `radius/control` = 8, `space/pad` = 2 and colour `ink`.
fn seeds() -> Session {
    let mut s = Session::new();
    ex(&mut s, "variable.createCollection", json!({"name": "Radius", "modes": ["M"]}));
    ex(&mut s, "variable.create", json!({"collection": "Radius", "name": "radius/control", "type": "number", "value": 8}));
    ex(&mut s, "variable.create", json!({"collection": "Radius", "name": "space/pad", "type": "number", "value": 2}));
    ex(&mut s, "variable.create", json!({"collection": "Radius", "name": "ink", "type": "color", "value": "#FF0000"}));
    s
}

fn corner_radius(s: &Session, id: figcraft_doc::NodeId) -> f64 {
    s.doc().unwrap().node(id).unwrap().corners.radii[0]
}

#[test]
fn create_accepts_number_calc_and_propagates_to_bound_layers() {
    let mut s = seeds();
    // Issue #4380 use case: focus outline radius = radius/control + 4.
    let focus = vid(ex(
        &mut s,
        "variable.create",
        json!({
            "collection": "Radius",
            "name": "radius/focus",
            "type": "number",
            "value": {"calc": {"op": "add", "args": [{"variable": "radius/control"}, {"literal": 4}]}}
        }),
    ));
    let b = rect(&mut s, 0.0);
    ex(&mut s, "variable.bind", json!({"ids": [b], "field": "cornerRadius", "variable": focus}));
    assert_eq!(corner_radius(&s, b), 12.0, "8 + 4 = 12");

    // Updating the source updates the bound layer without re-setting `radius/focus`.
    ex(&mut s, "variable.set", json!({"variable": "radius/control", "value": 12}));
    assert_eq!(corner_radius(&s, b), 16.0, "12 + 4 = 16");

    // Sub, mul, div and variable-to-variable / literal-on-left operands.
    ex(
        &mut s,
        "variable.set",
        json!({"variable": "radius/focus", "value": {"calc": {"op": "sub", "args": [{"variable": "radius/control"}, {"variable": "space/pad"}]}}}),
    );
    assert_eq!(corner_radius(&s, b), 10.0, "12 - 2 = 10");

    ex(
        &mut s,
        "variable.set",
        json!({"variable": "radius/focus", "value": {"calc": {"op": "mul", "args": [{"literal": 2}, {"variable": "radius/control"}]}}}),
    );
    assert_eq!(corner_radius(&s, b), 24.0, "2 * 12 = 24");

    ex(
        &mut s,
        "variable.set",
        json!({"variable": "radius/focus", "value": {"calc": {"op": "div", "args": [{"variable": "radius/control"}, {"variable": "space/pad"}]}}}),
    );
    assert_eq!(corner_radius(&s, b), 6.0, "12 / 2 = 6");

    // Composes through aliases and other calculations.
    ex(&mut s, "variable.create", json!({"collection": "Radius", "name": "ctrl-alias", "type": "number", "value": {"alias": "radius/control"}}));
    ex(
        &mut s,
        "variable.create",
        json!({
            "collection": "Radius",
            "name": "chained",
            "type": "number",
            "value": {"calc": {"op": "add", "args": [{"variable": "radius/focus"}, {"variable": "ctrl-alias"}]}}
        }),
    );
    let b2 = rect(&mut s, 0.0);
    ex(&mut s, "variable.bind", json!({"ids": [b2], "field": "cornerRadius", "variable": "chained"}));
    assert_eq!(corner_radius(&s, b2), 18.0, "(12 / 2) + 12 = 18");
}

#[test]
fn per_mode_operands_follow_each_collections_chosen_mode() {
    let mut s = Session::new();
    ex(&mut s, "variable.createCollection", json!({"name": "Core", "modes": ["Compact", "Comfy"]}));
    ex(&mut s, "variable.createCollection", json!({"name": "Extra", "modes": ["Tight", "Loose"]}));
    ex(&mut s, "variable.create", json!({"collection": "Core", "name": "base", "type": "number", "values": {"Compact": 8, "Comfy": 12}}));
    ex(&mut s, "variable.create", json!({"collection": "Extra", "name": "offset", "type": "number", "values": {"Tight": 2, "Loose": 6}}));
    let calc = json!({"calc": {"op": "add", "args": [{"variable": "base"}, {"variable": "offset"}]}});
    ex(&mut s, "variable.create", json!({"collection": "Core", "name": "outer", "type": "number", "values": {"Compact": calc, "Comfy": calc}}));
    let b = rect(&mut s, 0.0);
    ex(&mut s, "variable.bind", json!({"ids": [b], "field": "cornerRadius", "variable": "outer"}));
    assert_eq!(corner_radius(&s, b), 10.0, "Compact + Tight = 8 + 2");
    ex(&mut s, "variable.setMode", json!({"ids": [b], "collection": "Core", "mode": "Comfy"}));
    assert_eq!(corner_radius(&s, b), 14.0, "Comfy + Tight = 12 + 2");
    ex(&mut s, "variable.setMode", json!({"ids": [b], "collection": "Extra", "mode": "Loose"}));
    assert_eq!(corner_radius(&s, b), 18.0, "Comfy + Loose = 12 + 6");
}

#[test]
fn bad_shapes_cycles_and_divide_by_zero_are_refused_without_touching_variables() {
    let mut s = seeds();
    ex(&mut s, "variable.create", json!({"collection": "Radius", "name": "zero", "type": "number", "value": 0}));
    let before = json!(s.doc().unwrap().variables);
    let want_operand = "calc operands are {variable: …} or {literal: number}";
    let cases: Vec<(&str, Value, &str)> = vec![
        (
            "self reference",
            json!({"variable": "radius/control", "value": {"calc": {"op": "add", "args": [{"variable": "radius/control"}, {"literal": 4}]}}}),
            "the number calculation would refer back to itself",
        ),
        (
            "unknown operand",
            json!({"variable": "radius/control", "value": {"calc": {"op": "add", "args": [{"variable": "ghost"}, {"literal": 4}]}}}),
            "no variable `ghost` to calculate from",
        ),
        (
            "colour operand",
            json!({"variable": "radius/control", "value": {"calc": {"op": "add", "args": [{"variable": "ink"}, {"literal": 4}]}}}),
            "number calculations take number variables: `ink` is a color one",
        ),
        (
            "calc on colour variable",
            json!({"variable": "ink", "value": {"calc": {"op": "add", "args": [{"variable": "radius/control"}, {"literal": 4}]}}}),
            "number calculations only fit number variables",
        ),
        (
            "bad op",
            json!({"variable": "radius/control", "value": {"calc": {"op": "pow", "args": [{"variable": "space/pad"}, {"literal": 2}]}}}),
            "`op` must be add, sub, mul or div",
        ),
        (
            "wrong arity",
            json!({"variable": "radius/control", "value": {"calc": {"op": "add", "args": [{"variable": "space/pad"}]}}}),
            "`args` must be two operands",
        ),
        ("bare operand", json!({"variable": "radius/control", "value": {"calc": {"op": "add", "args": ["space/pad", 4]}}}), want_operand),
        (
            "two-key operand",
            json!({"variable": "radius/control", "value": {"calc": {"op": "add", "args": [{"variable": "space/pad", "literal": 1}, {"literal": 4}]}}}),
            want_operand,
        ),
        (
            "bool literal",
            json!({"variable": "radius/control", "value": {"calc": {"op": "add", "args": [{"variable": "space/pad"}, {"literal": true}]}}}),
            "calc literal must be a finite number",
        ),
        (
            "string literal",
            json!({"variable": "radius/control", "value": {"calc": {"op": "add", "args": [{"variable": "space/pad"}, {"literal": "4"}]}}}),
            "calc literal must be a finite number",
        ),
        (
            "unknown key in calc",
            json!({"variable": "radius/control", "value": {"calc": {"op": "add", "args": [{"variable": "space/pad"}, {"literal": 4}], "round": true}}}),
            "calc: {op, args}",
        ),
        (
            "divide by literal zero",
            json!({"variable": "radius/control", "value": {"calc": {"op": "div", "args": [{"variable": "space/pad"}, {"literal": 0}]}}}),
            "divides by zero",
        ),
        (
            "divide by variable currently zero",
            json!({"variable": "radius/control", "value": {"calc": {"op": "div", "args": [{"variable": "space/pad"}, {"variable": "zero"}]}}}),
            "divides by zero",
        ),
        (
            "overflow",
            json!({"variable": "radius/control", "value": {"calc": {"op": "mul", "args": [{"literal": 1e308}, {"literal": 10}]}}}),
            "doesn't resolve to a finite number",
        ),
    ];
    for (label, p, want) in cases {
        let msg = err(&mut s, "variable.set", p);
        assert!(msg.contains(want), "{label}: {msg}");
    }
    // Sibling keys beside `calc` are refused.
    let calc = json!({"op": "add", "args": [{"variable": "space/pad"}, {"literal": 4}]});
    for (label, value) in
        [("alias beside calc", json!({"alias": "space/pad", "calc": calc.clone()})), ("extra key beside calc", json!({"calc": calc, "unit": "px"}))]
    {
        let msg = err(&mut s, "variable.set", json!({"variable": "radius/control", "value": value}));
        assert!(msg.contains("on its own"), "{label}: {msg}");
    }
    assert_eq!(json!(s.doc().unwrap().variables), before, "refusals left every variable untouched");

    // Indirect cycle: control reads pad, then pad must not read control.
    ex(
        &mut s,
        "variable.set",
        json!({"variable": "radius/control", "value": {"calc": {"op": "add", "args": [{"variable": "space/pad"}, {"literal": 4}]}}}),
    );
    let msg = err(
        &mut s,
        "variable.set",
        json!({"variable": "space/pad", "value": {"calc": {"op": "sub", "args": [{"variable": "radius/control"}, {"literal": 2}]}}}),
    );
    assert!(msg.contains("the number calculation would refer back to itself"), "indirect cycle: {msg}");
}

#[test]
fn undo_redo_delete_flatten_and_save_load_roundtrip() {
    let mut s = seeds();
    let focus = vid(ex(
        &mut s,
        "variable.create",
        json!({"collection": "Radius", "name": "radius/focus", "type": "number", "value": {"calc": {"op": "add", "args": [{"variable": "radius/control"}, {"literal": 4}]}}}),
    ));
    let b = rect(&mut s, 0.0);
    ex(&mut s, "variable.bind", json!({"ids": [b], "field": "cornerRadius", "variable": focus}));
    assert_eq!(corner_radius(&s, b), 12.0);

    // Undo / redo through a calculation edit.
    ex(
        &mut s,
        "variable.set",
        json!({"variable": "radius/focus", "value": {"calc": {"op": "mul", "args": [{"variable": "radius/control"}, {"literal": 2}]}}}),
    );
    assert_eq!(corner_radius(&s, b), 16.0);
    ex(&mut s, "edit.undo", json!({}));
    assert_eq!(corner_radius(&s, b), 12.0);
    ex(&mut s, "edit.redo", json!({}));
    assert_eq!(corner_radius(&s, b), 16.0);

    // Save & load preserves the calculation and its live propagation.
    let dir = std::env::temp_dir().join(format!("figcraft-numcalc-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("calc.figcraft");
    ex(&mut s, "file.save", json!({"path": path.to_string_lossy()}));
    let mut loaded = Session::new();
    ex(&mut loaded, "file.open", json!({"path": path.to_string_lossy()}));
    let _ = std::fs::remove_dir_all(&dir);
    let list = ex(&mut loaded, "variable.list", json!({}));
    let loaded_focus = list["variables"].as_array().unwrap().iter().find(|v| v["name"] == "radius/focus").unwrap();
    assert_eq!(loaded_focus["values"].as_object().unwrap().values().next().unwrap()["type"], "numberCalc");
    ex(&mut loaded, "variable.set", json!({"variable": "radius/control", "value": 10}));
    let loaded_rect = loaded.doc().unwrap().nodes().find(|n| n.bound.contains_key("cornerRadius")).unwrap().id;
    assert_eq!(corner_radius(&loaded, loaded_rect), 20.0, "reloaded calculation still follows source");

    // Deleting the source flattens the calculation to its resolved value; undo restores it.
    let before_del = json!(s.doc().unwrap().variables);
    ex(&mut s, "variable.delete", json!({"variable": "radius/control"}));
    assert_eq!(corner_radius(&s, b), 16.0);
    let stored: Vec<_> = s.doc().unwrap().variables.get("radius/focus").unwrap().values.values().cloned().collect();
    assert_eq!(stored, [figcraft_doc::VariableValue::Number(16.0)]);
    ex(&mut s, "edit.undo", json!({}));
    assert_eq!(json!(s.doc().unwrap().variables), before_del);
}

#[test]
fn exports_flatten_number_calculations_per_mode_and_warn_when_unresolved() {
    let mut s = Session::new();
    ex(&mut s, "variable.createCollection", json!({"name": "Radius", "modes": ["Compact", "Comfy"]}));
    ex(&mut s, "variable.create", json!({"collection": "Radius", "name": "control", "type": "number", "values": {"Compact": 8, "Comfy": 12}}));
    ex(&mut s, "variable.create", json!({"collection": "Radius", "name": "divisor", "type": "number", "values": {"Compact": 2, "Comfy": 4}}));
    let plus4 = json!({"calc": {"op": "add", "args": [{"variable": "control"}, {"literal": 4}]}});
    let ratio = json!({"calc": {"op": "div", "args": [{"variable": "control"}, {"variable": "divisor"}]}});
    ex(&mut s, "variable.create", json!({"collection": "Radius", "name": "focus", "type": "number", "value": plus4}));
    ex(&mut s, "variable.create", json!({"collection": "Radius", "name": "half", "type": "number", "value": ratio}));

    // JSON export writes resolved values per mode, no calculation shape leaks.
    let json_out = ex(&mut s, "variable.export", json!({"format": "json"}));
    let parsed: Value = serde_json::from_str(json_out["text"].as_str().unwrap()).unwrap();
    let focus_v = parsed["meta"]["variables"].as_object().unwrap().values().find(|v| v["name"] == "focus").unwrap();
    let mut per_mode: Vec<f64> = focus_v["valuesByMode"].as_object().unwrap().values().map(|v| v.as_f64().unwrap()).collect();
    per_mode.sort_by(|a, b| a.total_cmp(b));
    assert_eq!(per_mode, [12.0, 16.0]);

    // CSS, DTCG, Dart and Uno all resolve per mode.
    let css_text = ex(&mut s, "variable.export", json!({"format": "css"}))["text"].as_str().unwrap().to_string();
    assert!(css_text.contains("--focus: 12px;") && css_text.contains("--focus: 16px;"), "{css_text}");
    let dtcg_out = ex(&mut s, "variable.export", json!({"format": "dtcg"}));
    let dtcg: Value = serde_json::from_str(dtcg_out["text"].as_str().unwrap()).unwrap();
    assert_eq!(dtcg["Radius"]["focus"]["$value"]["value"], 12.0);
    let dart_text = ex(&mut s, "variable.export", json!({"format": "dart"}))["text"].as_str().unwrap().to_string();
    assert!(dart_text.contains("static const double focus = 12;") && dart_text.contains("static const double focus = 16;"), "{dart_text}");
    let uno_text = ex(&mut s, "variable.export", json!({"format": "uno"}))["text"].as_str().unwrap().to_string();
    assert!(uno_text.contains("12d") && uno_text.contains("16d"), "{uno_text}");

    // Changing divisor in Comfy to 0 makes `half` unresolvable in Comfy: exports omit it cleanly
    // and report a warning.
    ex(&mut s, "variable.set", json!({"variable": "divisor", "mode": "Comfy", "value": 0}));
    for fmt in ["json", "css", "dart", "uno"] {
        let out = ex(&mut s, "variable.export", json!({"format": fmt}));
        let warnings = out["warnings"].as_array().unwrap_or_else(|| panic!("{fmt}: expected warnings, got {out}"));
        assert!(warnings.iter().any(|w| w.as_str().unwrap_or("").contains("half")), "{fmt}: {warnings:?}");
    }
    // DTCG warns when the shown mode doesn't resolve.
    let dtcg_comfy = ex(&mut s, "variable.export", json!({"format": "dtcg", "mode": "Comfy"}));
    assert!(dtcg_comfy["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap_or("").contains("half")), "dtcg: {dtcg_comfy}");
}

#[test]
fn prototype_expressions_refuse_number_calc_literal_and_parsers_survive_junk() {
    let mut s = seeds();
    let calc_lit = json!({
        "value": {
            "type": "numberCalc",
            "value": {"op": "add", "left": {"variable": "radius/control"}, "right": {"literal": 4}}
        }
    });
    let msg = err(&mut s, "proto.evaluate", json!({"expr": calc_lit}));
    assert!(msg.contains("Not a value"), "{msg}");

    // REST import skips a hand-written numberCalc with a warning.
    let text = json!({
        "variableCollections": {"COL:X": {"id": "COL:X", "name": "Imp", "modes": [{"modeId": "M:1", "name": "M"}], "defaultModeId": "M:1", "variableIds": ["V:9"]}},
        "variables": {"V:9": {"id": "V:9", "name": "ghost", "variableCollectionId": "COL:X", "resolvedType": "FLOAT",
                              "valuesByMode": {"M:1": {"type": "numberCalc", "value": {"op": "add", "left": {"literal": 1}, "right": {"literal": 2}}}}}}
    });
    let out = ex(&mut s, "variable.import", json!({"variables": text}));
    assert!(out["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap_or("").contains("calculations")), "{out}");

    // Junk inputs never panic.
    let junk = [json!(null), json!(1e308), json!(-0.0), json!("NaN"), json!([]), json!({}), json!({"variable": 1})];
    for j in &junk {
        for value in [
            json!({"calc": j}),
            json!({"calc": {"op": j, "args": [j, j]}}),
            json!({"calc": {"op": "add", "args": [{"variable": "radius/control"}, {"literal": j}]}}),
        ] {
            let mut t = seeds();
            if let Err(EngineError::Internal { cmd, msg }) = t.execute("variable.set", &json!({"variable": "space/pad", "value": value})) {
                panic!("{cmd} panicked on {value}: {msg}");
            }
        }
    }
}
