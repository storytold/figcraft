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

#[test]
fn extended_collection_inheritance_and_reset_override_refuse_cycles() {
    let mut s = Session::new();
    ex(&mut s, "variable.createCollection", json!({"name": "Base", "modes": ["M"]}));
    let p_id = vid(ex(&mut s, "variable.create", json!({"collection": "Base", "name": "p", "type": "number", "value": 8})));
    let ext_id = ex(&mut s, "variable.extendCollection", json!({"collection": "Base", "name": "Ext"}))["id"].as_str().unwrap().to_string();
    let e_id = s.doc().unwrap().variables.variables.iter().find(|v| v.collection == ext_id && v.name == "p").unwrap().id.clone();

    // Also add a transitive second-level extension Ext2 -> Ext -> Base.
    let ext2_id = ex(&mut s, "variable.extendCollection", json!({"collection": ext_id, "name": "Ext2"}))["id"].as_str().unwrap().to_string();
    let e2_id = s.doc().unwrap().variables.variables.iter().find(|v| v.collection == ext2_id && v.name == "p").unwrap().id.clone();

    let before = json!(s.doc().unwrap().variables);
    // Direct inheritance cycle: E inherits P, so P = E + 1 would propagate back into E and loop.
    let msg = err(&mut s, "variable.set", json!({"variable": p_id, "value": {"calc": {"op": "add", "args": [{"variable": e_id}, {"literal": 1}]}}}));
    assert!(msg.contains("refer back to itself"), "direct inheritance cycle: {msg}");
    assert_eq!(json!(s.doc().unwrap().variables), before, "direct refusal left variables untouched");

    // Transitive inheritance cycle through Ext2 -> Ext -> Base.
    let msg = err(&mut s, "variable.set", json!({"variable": p_id, "value": {"calc": {"op": "add", "args": [{"variable": e2_id}, {"literal": 1}]}}}));
    assert!(msg.contains("refer back to itself"), "transitive inheritance cycle: {msg}");
    assert_eq!(json!(s.doc().unwrap().variables), before, "transitive refusal left variables untouched");

    // Overriding E breaks inheritance in mode M, so P = E + 1 is now valid (E = 20, P = 21).
    ex(&mut s, "variable.set", json!({"variable": e_id, "value": 20}));
    ex(&mut s, "variable.set", json!({"variable": p_id, "value": {"calc": {"op": "add", "args": [{"variable": e_id}, {"literal": 1}]}}}));
    assert_eq!(s.doc().unwrap().variables.resolve(&p_id, &Default::default()), Some(figcraft_doc::VariableValue::Number(21.0)));

    // Resetting E's override would restore P's calculation into E and create a cycle: refused!
    let before_reset = json!(s.doc().unwrap().variables);
    let msg = err(&mut s, "variable.resetOverride", json!({"variable": e_id}));
    assert!(msg.contains("refer back to itself"), "resetOverride cycle: {msg}");
    assert_eq!(json!(s.doc().unwrap().variables), before_reset, "failed resetOverride left variables untouched");
}

#[test]
fn add_mode_and_import_refuse_inherited_calculation_cycles() {
    let mut s = Session::new();
    ex(&mut s, "variable.createCollection", json!({"name": "Base", "modes": ["M1"]}));
    let p_id = vid(ex(&mut s, "variable.create", json!({"collection": "Base", "name": "p", "type": "number", "value": 8})));
    let ext_id = ex(&mut s, "variable.extendCollection", json!({"collection": "Base", "name": "Ext"}))["id"].as_str().unwrap().to_string();
    let e_id = s.doc().unwrap().variables.variables.iter().find(|v| v.collection == ext_id && v.name == "p").unwrap().id.clone();

    // Valid state: E overrides P in M1 with 20, and P (in Base) is E + 1.
    ex(&mut s, "variable.set", json!({"variable": e_id, "value": 20}));
    ex(&mut s, "variable.set", json!({"variable": p_id, "value": {"calc": {"op": "add", "args": [{"variable": e_id}, {"literal": 1}]}}}));
    let before = json!(s.doc().unwrap().variables);

    // Adding a mode to Base leaves E unoverridden in the new mode, which would inherit E + 1 -> loop.
    let msg = err(&mut s, "variable.addMode", json!({"collection": "Base", "name": "M2"}));
    assert!(msg.contains("refer back to itself"), "addMode cycle: {msg}");
    assert_eq!(json!(s.doc().unwrap().variables), before, "refused addMode left modes and variables untouched");

    // Importing a new mode into Base hits the same path and is refused atomically.
    let import_json = json!({
        "variableCollections": {
            "COL:IMP": {
                "id": "COL:IMP",
                "name": "Base",
                "modes": [{"modeId": "M:1", "name": "M1"}, {"modeId": "M:2", "name": "M2"}],
                "defaultModeId": "M:1",
                "variableIds": ["V:IMP"]
            }
        },
        "variables": {
            "V:IMP": {
                "id": "V:IMP",
                "name": "other",
                "variableCollectionId": "COL:IMP",
                "resolvedType": "FLOAT",
                "valuesByMode": {"M:1": 5, "M:2": 6}
            }
        }
    });
    let msg = err(&mut s, "variable.import", json!({"variables": import_json}));
    assert!(msg.contains("refer back to itself"), "import add-mode cycle: {msg}");
    assert_eq!(json!(s.doc().unwrap().variables), before, "refused import left modes and variables untouched");

    // Transitive extension Ext2 -> Ext -> Base also refuses addMode when Ext2 overrides M1.
    let ext2_id = ex(&mut s, "variable.extendCollection", json!({"collection": ext_id, "name": "Ext2"}))["id"].as_str().unwrap().to_string();
    let e2_id = s.doc().unwrap().variables.variables.iter().find(|v| v.collection == ext2_id && v.name == "p").unwrap().id.clone();
    ex(&mut s, "variable.set", json!({"variable": e2_id, "value": 30}));
    ex(&mut s, "variable.set", json!({"variable": p_id, "value": {"calc": {"op": "add", "args": [{"variable": e2_id}, {"literal": 1}]}}}));
    let before_t = json!(s.doc().unwrap().variables);
    let msg = err(&mut s, "variable.addMode", json!({"collection": "Base", "name": "M2"}));
    assert!(msg.contains("refer back to itself"), "transitive addMode cycle: {msg}");
    assert_eq!(json!(s.doc().unwrap().variables), before_t, "refused transitive addMode left variables untouched");

    // Safe non-default mode: M2 is plain 10 (no override needed), so duplicating M2 into M3 succeeds.
    ex(&mut s, "variable.set", json!({"variable": p_id, "value": 10}));
    ex(&mut s, "variable.addMode", json!({"collection": "Base", "name": "M2"}));
    ex(&mut s, "variable.set", json!({"variable": e_id, "mode": "M1", "value": 20}));
    ex(
        &mut s,
        "variable.set",
        json!({"variable": p_id, "mode": "M1", "value": {"calc": {"op": "add", "args": [{"variable": e_id}, {"literal": 1}]}}}),
    );
    ex(&mut s, "variable.addMode", json!({"collection": "Base", "name": "M3", "from": "M2"}));
    assert_eq!(s.doc().unwrap().variables.collection("Base").unwrap().modes.len(), 3);
    assert_eq!(s.doc().unwrap().variables.collection(&ext_id).unwrap().modes.len(), 3);

    // Duplicating M1 (which holds E + 1) is still refused.
    let before_m1 = json!(s.doc().unwrap().variables);
    let msg = err(&mut s, "variable.addMode", json!({"collection": "Base", "name": "M4", "from": "M1"}));
    assert!(msg.contains("refer back to itself"), "addMode from M1 cycle: {msg}");
    assert_eq!(json!(s.doc().unwrap().variables), before_m1);

    // Own variable in extended collection: own[M1] reads E.P, Base.P[M2] reads own + 1 (E.P overrides M2).
    // Adding M4 from M2 copies own[M1] = E.P into own[M4] and inherits Base.P[M2] = own + 1 into E.P[M4] -> loop.
    let own_id = vid(ex(&mut s, "variable.create", json!({"collection": ext_id, "name": "own", "type": "number", "value": 5})));
    ex(&mut s, "variable.set", json!({"variable": own_id, "mode": "M1", "value": {"alias": e_id}}));
    ex(&mut s, "variable.set", json!({"variable": e_id, "mode": "M2", "value": 40}));
    ex(
        &mut s,
        "variable.set",
        json!({"variable": p_id, "mode": "M2", "value": {"calc": {"op": "add", "args": [{"variable": own_id}, {"literal": 1}]}}}),
    );
    let before_own = json!(s.doc().unwrap().variables);
    let msg = err(&mut s, "variable.addMode", json!({"collection": "Base", "name": "M4", "from": "M2"}));
    assert!(msg.contains("refer back to itself"), "own-variable addMode cycle: {msg}");
    assert_eq!(json!(s.doc().unwrap().variables), before_own);
}

#[test]
fn all_variable_exports_warn_when_number_calculations_flatten() {
    let mut s = Session::new();
    ex(&mut s, "variable.createCollection", json!({"name": "Radius", "modes": ["Compact", "Comfy"]}));
    ex(&mut s, "variable.create", json!({"collection": "Radius", "name": "control", "type": "number", "values": {"Compact": 8, "Comfy": 12}}));
    ex(
        &mut s,
        "variable.create",
        json!({
            "collection": "Radius",
            "name": "focus",
            "type": "number",
            "value": {"calc": {"op": "add", "args": [{"variable": "control"}, {"literal": 4}]}}
        }),
    );
    for fmt in ["json", "css", "tailwind", "dart", "uno", "dtcg"] {
        let out = ex(&mut s, "variable.export", json!({"format": fmt}));
        let warnings = out["warnings"].as_array().unwrap_or_else(|| panic!("{fmt}: expected flattening warning, got {out}"));
        assert!(
            warnings.iter().any(|w| w.as_str().unwrap_or("").contains("focus") && w.as_str().unwrap_or("").contains("plain number")),
            "{fmt}: {warnings:?}"
        );
    }
}

#[test]
fn partial_export_with_external_number_calc_alias_uses_mode_and_warns_consistently() {
    let mut s = Session::new();
    ex(&mut s, "variable.createCollection", json!({"name": "A", "modes": ["Light", "Dark"]}));
    ex(&mut s, "variable.createCollection", json!({"name": "B", "modes": ["Default"]}));
    let a_base =
        vid(ex(&mut s, "variable.create", json!({"collection": "A", "name": "a_base", "type": "number", "values": {"Light": 10, "Dark": 20}})));
    let b_div = vid(ex(&mut s, "variable.create", json!({"collection": "B", "name": "b_div", "type": "number", "value": 2})));
    let b_calc = vid(ex(
        &mut s,
        "variable.create",
        json!({
            "collection": "B",
            "name": "b_calc",
            "type": "number",
            "value": {"calc": {"op": "add", "args": [{"variable": a_base}, {"literal": 4}]}}
        }),
    ));
    let b_bad = vid(ex(
        &mut s,
        "variable.create",
        json!({
            "collection": "B",
            "name": "b_bad",
            "type": "number",
            "value": {"calc": {"op": "div", "args": [{"variable": a_base}, {"variable": b_div}]}}
        }),
    ));
    ex(&mut s, "variable.create", json!({"collection": "A", "name": "a_good", "type": "number", "value": {"alias": b_calc}}));
    ex(&mut s, "variable.create", json!({"collection": "A", "name": "a_bad", "type": "number", "value": {"alias": b_bad}}));
    // Now make b_bad divide by zero so a_bad fails to resolve.
    ex(&mut s, "variable.set", json!({"variable": b_div, "value": 0}));

    // REST JSON partial export of only collection A resolves a_good in BOTH Light (14) and Dark (24),
    // warns that a_good flattened, and omits a_bad with an unresolved warning.
    let json_out = ex(&mut s, "variable.export", json!({"format": "json", "collections": ["A"]}));
    let parsed: Value = serde_json::from_str(json_out["text"].as_str().unwrap()).unwrap();
    let coll_a = parsed["meta"]["variableCollections"].as_object().unwrap().values().find(|c| c["name"] == "A").unwrap();
    let light_id = coll_a["modes"].as_array().unwrap().iter().find(|m| m["name"] == "Light").unwrap()["modeId"].as_str().unwrap();
    let dark_id = coll_a["modes"].as_array().unwrap().iter().find(|m| m["name"] == "Dark").unwrap()["modeId"].as_str().unwrap();
    let vars_obj = parsed["meta"]["variables"].as_object().unwrap();
    let a_good_v = vars_obj.values().find(|v| v["name"] == "a_good").unwrap();
    assert_eq!(a_good_v["valuesByMode"][light_id], json!(14.0), "Light mode resolves a_base=10 + 4");
    assert_eq!(a_good_v["valuesByMode"][dark_id], json!(24.0), "Dark mode resolves a_base=20 + 4 (not default Light=14)");
    let a_bad_v = vars_obj.values().find(|v| v["name"] == "a_bad").unwrap();
    assert!(a_bad_v["valuesByMode"].as_object().unwrap().is_empty(), "broken external calc alias is omitted: {a_bad_v}");
    let json_warnings = json_out["warnings"].as_array().unwrap();
    assert!(
        json_warnings.iter().any(|w| w.as_str().unwrap_or("").contains("a_good") && w.as_str().unwrap_or("").contains("plain number")),
        "{json_warnings:?}"
    );
    assert!(
        json_warnings.iter().any(|w| w.as_str().unwrap_or("").contains("a_bad") && w.as_str().unwrap_or("").contains("left out")),
        "{json_warnings:?}"
    );

    // Every other format also warns when a_bad is omitted and when a_good is written as a plain number.
    for fmt in ["css", "tailwind", "dart", "uno", "dtcg"] {
        let out = ex(&mut s, "variable.export", json!({"format": fmt, "collections": ["A"]}));
        let warnings = out["warnings"].as_array().unwrap_or_else(|| panic!("{fmt}: expected warnings, got {out}"));
        assert!(warnings.iter().any(|w| w.as_str().unwrap_or("").contains("a_bad")), "{fmt}: expected unresolved warning for a_bad: {warnings:?}");
        assert!(
            warnings.iter().any(|w| w.as_str().unwrap_or("").contains("a_good") && w.as_str().unwrap_or("").contains("plain number")),
            "{fmt}: expected flattening warning for a_good: {warnings:?}"
        );
    }
    let dtcg_dark = ex(&mut s, "variable.export", json!({"format": "dtcg", "collections": ["A"], "mode": "Dark"}));
    let dtcg_parsed: Value = serde_json::from_str(dtcg_dark["text"].as_str().unwrap()).unwrap();
    assert_eq!(dtcg_parsed["A"]["a_good"]["$value"]["value"], 24.0, "DTCG Dark resolves a_good to 24");
}

#[test]
fn partial_export_resolves_external_calc_aliases_and_mode_specific_failures() {
    let mut s = Session::new();
    ex(&mut s, "variable.createCollection", json!({"name": "A", "modes": ["Light", "Dark"]}));
    ex(&mut s, "variable.createCollection", json!({"name": "B", "modes": ["Default"]}));
    let a_base =
        vid(ex(&mut s, "variable.create", json!({"collection": "A", "name": "a_base", "type": "number", "values": {"Light": 10, "Dark": 20}})));
    let a_div = vid(ex(&mut s, "variable.create", json!({"collection": "A", "name": "a_div", "type": "number", "values": {"Light": 2, "Dark": 0}})));
    let b_calc = vid(ex(
        &mut s,
        "variable.create",
        json!({
            "collection": "B",
            "name": "b_calc",
            "type": "number",
            "value": {"calc": {"op": "add", "args": [{"variable": a_base}, {"literal": 4}]}}
        }),
    ));
    let b_mode_bad = vid(ex(
        &mut s,
        "variable.create",
        json!({
            "collection": "B",
            "name": "b_mode_bad",
            "type": "number",
            "value": {"calc": {"op": "div", "args": [{"literal": 10}, {"variable": a_div}]}}
        }),
    ));
    ex(&mut s, "variable.create", json!({"collection": "A", "name": "a_good", "type": "number", "value": {"alias": b_calc}}));
    let a_mode_bad =
        vid(ex(&mut s, "variable.create", json!({"collection": "A", "name": "a_mode_bad", "type": "number", "value": {"alias": b_mode_bad}})));
    ex(&mut s, "variable.create", json!({"collection": "A", "name": "a_mid", "type": "number", "value": {"alias": a_mode_bad}}));

    // CSS and Tailwind resolve external calc aliases per exported mode, never emit dangling var(),
    // omit mode-specific failures (and aliases to them) in Dark, and warn consistently.
    for fmt in ["css", "tailwind"] {
        let out = ex(&mut s, "variable.export", json!({"format": fmt, "collections": ["A"]}));
        let text = out["text"].as_str().unwrap();
        let (light, dark) = text.split_once("[data-a=\"Dark\"]").unwrap();
        assert!(!text.contains("var(--b_calc)") && !text.contains("var(--b_mode_bad)"), "{fmt}: dangling external var():\n{text}");
        assert!(!text.contains("var(--a_mode_bad)"), "{fmt}: dangling ref to mode-failing variable:\n{text}");
        assert!(light.contains("--a_good: 14px;") && dark.contains("--a_good: 24px;"), "{fmt}: a_good per mode:\n{text}");
        assert!(light.contains("--a_mode_bad: 5px;") && !dark.contains("--a_mode_bad"), "{fmt}: a_mode_bad omitted in Dark:\n{text}");
        assert!(light.contains("--a_mid: 5px;") && !dark.contains("--a_mid"), "{fmt}: a_mid omitted in Dark:\n{text}");
        let warnings = out["warnings"].as_array().unwrap_or_else(|| panic!("{fmt}: expected warnings, got {out}"));
        for name in ["a_good", "a_mode_bad", "a_mid"] {
            assert!(
                warnings.iter().any(|w| w.as_str().unwrap_or("").contains(name) && w.as_str().unwrap_or("").contains("plain number")),
                "{fmt}: missing flattening warning for {name}: {warnings:?}"
            );
        }
        for name in ["a_mode_bad", "a_mid"] {
            assert!(
                warnings.iter().any(|w| w.as_str().unwrap_or("").contains(name) && w.as_str().unwrap_or("").contains("left out")),
                "{fmt}: missing unresolved warning for {name}: {warnings:?}"
            );
        }
    }

    // JSON partial export matches: a_mode_bad and a_mid resolve to 5 in Light and are omitted in Dark.
    let json_out = ex(&mut s, "variable.export", json!({"format": "json", "collections": ["A"]}));
    let parsed: Value = serde_json::from_str(json_out["text"].as_str().unwrap()).unwrap();
    let coll_a = parsed["meta"]["variableCollections"].as_object().unwrap().values().find(|c| c["name"] == "A").unwrap();
    let light_id = coll_a["modes"].as_array().unwrap().iter().find(|m| m["name"] == "Light").unwrap()["modeId"].as_str().unwrap();
    let dark_id = coll_a["modes"].as_array().unwrap().iter().find(|m| m["name"] == "Dark").unwrap()["modeId"].as_str().unwrap();
    let vars_obj = parsed["meta"]["variables"].as_object().unwrap();
    for name in ["a_mode_bad", "a_mid"] {
        let v = vars_obj.values().find(|v| v["name"] == name).unwrap();
        assert_eq!(v["valuesByMode"][light_id], json!(5.0), "json {name} Light: {v}");
        assert!(v["valuesByMode"].get(dark_id).is_none(), "json {name} Dark must be omitted: {v}");
    }
    let jw = json_out["warnings"].as_array().unwrap();
    assert!(jw.iter().any(|w| w.as_str().unwrap_or("").contains("a_mid") && w.as_str().unwrap_or("").contains("left out")), "{jw:?}");

    // Dart, Uno, and DTCG also warn on the mode-specific failure (and flatten a_good).
    for fmt in ["dart", "uno", "dtcg"] {
        let out = ex(&mut s, "variable.export", json!({"format": fmt, "collections": ["A"]}));
        let warnings = out["warnings"].as_array().unwrap_or_else(|| panic!("{fmt}: expected warnings, got {out}"));
        assert!(
            warnings.iter().any(|w| w.as_str().unwrap_or("").contains("a_good") && w.as_str().unwrap_or("").contains("plain number")),
            "{fmt}: {warnings:?}"
        );
        for name in ["a_mode_bad", "a_mid"] {
            assert!(warnings.iter().any(|w| w.as_str().unwrap_or("").contains(name)), "{fmt}: missing warning for {name}: {warnings:?}");
        }
    }
    let dtcg_out = ex(&mut s, "variable.export", json!({"format": "dtcg", "collections": ["A"]}));
    let dtcg: Value = serde_json::from_str(dtcg_out["text"].as_str().unwrap()).unwrap();
    let ext_key = figcraft_format::dtcg::EXTENSION;
    assert_eq!(dtcg["A"]["a_mid"]["$value"]["value"], 5.0);
    assert!(dtcg["A"]["a_mid"]["$extensions"][ext_key]["modes"].get("Dark").is_none(), "dtcg a_mid Dark must be omitted: {dtcg}");
    let dtcg_dark = ex(&mut s, "variable.export", json!({"format": "dtcg", "collections": ["A"], "mode": "Dark"}));
    let dtcg_dark_parsed: Value = serde_json::from_str(dtcg_dark["text"].as_str().unwrap()).unwrap();
    assert!(dtcg_dark_parsed["A"].get("a_mode_bad").is_none() && dtcg_dark_parsed["A"].get("a_mid").is_none(), "{dtcg_dark_parsed}");
}

#[test]
fn plain_long_alias_chain_and_plain_external_alias_export_without_calc_regressions() {
    // 1. A 34-hop plain alias chain (no calculations) stays preserved in json and css exports.
    let mut s = Session::new();
    ex(&mut s, "variable.createCollection", json!({"name": "Chain", "modes": ["M"]}));
    let mut prev = vid(ex(&mut s, "variable.create", json!({"collection": "Chain", "name": "n0", "type": "number", "value": 42})));
    for i in 1..=34 {
        prev =
            vid(ex(&mut s, "variable.create", json!({"collection": "Chain", "name": format!("n{i}"), "type": "number", "value": {"alias": prev}})));
    }
    let json_out = ex(&mut s, "variable.export", json!({"format": "json"}));
    let parsed: Value = serde_json::from_str(json_out["text"].as_str().unwrap()).unwrap();
    let tail = parsed["meta"]["variables"].as_object().unwrap().values().find(|v| v["name"] == "n34").unwrap();
    let tail_val = tail["valuesByMode"].as_object().unwrap().values().next().unwrap();
    assert_eq!(tail_val["type"], "VARIABLE_ALIAS", "34-hop plain alias chain preserved in json: {tail}");
    let css_text = ex(&mut s, "variable.export", json!({"format": "css"}))["text"].as_str().unwrap().to_string();
    assert!(css_text.contains("--n34: var(--n33);"), "34-hop plain alias chain preserved in css:\n{css_text}");

    // 2. A plain external alias (no calculations) in partial export resolves per mode in css/json/dtcg
    // without emitting a calculation-flattening warning.
    let mut t = Session::new();
    ex(&mut t, "variable.createCollection", json!({"name": "A", "modes": ["Light", "Dark"]}));
    ex(&mut t, "variable.createCollection", json!({"name": "B", "modes": ["Default"]}));
    let a_base =
        vid(ex(&mut t, "variable.create", json!({"collection": "A", "name": "a_base", "type": "number", "values": {"Light": 10, "Dark": 20}})));
    let b_plain = vid(ex(&mut t, "variable.create", json!({"collection": "B", "name": "b_plain", "type": "number", "value": {"alias": a_base}})));
    ex(&mut t, "variable.create", json!({"collection": "A", "name": "a_plain", "type": "number", "value": {"alias": b_plain}}));

    let css_out = ex(&mut t, "variable.export", json!({"format": "css", "collections": ["A"]}));
    let css_t = css_out["text"].as_str().unwrap();
    let (light, dark) = css_t.split_once("[data-a=\"Dark\"]").unwrap();
    assert!(!css_t.contains("var(--b_plain)"), "no dangling external var() in css:\n{css_t}");
    assert!(light.contains("--a_plain: 10px;") && dark.contains("--a_plain: 20px;"), "plain external alias resolved per mode in css:\n{css_t}");
    assert!(css_out.get("warnings").is_none(), "no calc warning for plain external alias in css: {css_out}");

    let json_out = ex(&mut t, "variable.export", json!({"format": "json", "collections": ["A"]}));
    let jp: Value = serde_json::from_str(json_out["text"].as_str().unwrap()).unwrap();
    let coll_a = jp["meta"]["variableCollections"].as_object().unwrap().values().find(|c| c["name"] == "A").unwrap();
    let light_id = coll_a["modes"].as_array().unwrap().iter().find(|m| m["name"] == "Light").unwrap()["modeId"].as_str().unwrap();
    let dark_id = coll_a["modes"].as_array().unwrap().iter().find(|m| m["name"] == "Dark").unwrap()["modeId"].as_str().unwrap();
    let a_plain_v = jp["meta"]["variables"].as_object().unwrap().values().find(|v| v["name"] == "a_plain").unwrap();
    assert_eq!(a_plain_v["valuesByMode"][light_id], json!(10.0));
    assert_eq!(a_plain_v["valuesByMode"][dark_id], json!(20.0));
    assert!(json_out.get("warnings").is_none(), "no calc warning for plain external alias in json: {json_out}");

    let dtcg_out = ex(&mut t, "variable.export", json!({"format": "dtcg", "collections": ["A"]}));
    let dp: Value = serde_json::from_str(dtcg_out["text"].as_str().unwrap()).unwrap();
    let ext_key = figcraft_format::dtcg::EXTENSION;
    assert_eq!(dp["A"]["a_plain"]["$value"]["value"], 10.0);
    assert_eq!(dp["A"]["a_plain"]["$extensions"][ext_key]["modes"]["Dark"]["value"], 20.0);
    assert!(dtcg_out.get("warnings").is_none(), "no calc warning for plain external alias in dtcg: {dtcg_out}");
}
