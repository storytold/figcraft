//! `design.audit`, `design.fix` and `design.rules`: the checks, the repairs and the report.

use figcraft_doc::{EffectKind, NodeId, NodeKind, Sizing};
use serde_json::{Value, json};

use crate::Session;
use crate::params::id_of;

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap()
}

fn id(v: &Value) -> NodeId {
    id_of(&v["id"]).unwrap()
}

fn rules(report: &Value) -> Vec<String> {
    report["findings"].as_array().unwrap().iter().filter_map(|f| f["rule"].as_str().map(str::to_string)).collect()
}

fn has(report: &Value, rule: &str) -> bool {
    rules(report).iter().any(|r| r == rule)
}

fn rule_nodes(report: &Value, rule: &str) -> Vec<u64> {
    report["findings"].as_array().unwrap().iter().filter(|f| f["rule"] == rule).filter_map(|f| f["node"].as_u64()).collect()
}

#[test]
fn reports_spacing_radius_copy_and_small_type() {
    let mut s = Session::new();
    let f = id(&ex(
        &mut s,
        "node.create",
        json!({"type": "frame", "x": 0, "y": 0, "width": 320, "height": 480,
               "props": {"layout": "vertical", "gap": 13, "padding": 11, "cornerRadius": 7}}),
    ));
    ex(&mut s, "text.create", json!({"text": "Welcome back, Sam!", "x": 0, "y": 0, "parent": f, "props": {"fontSize": 10}}));
    let r = ex(&mut s, "design.audit", json!({"scope": "page"}));
    for rule in ["spacing.off-grid", "radius.off-scale", "copy.exclamation", "type.too-small"] {
        assert!(has(&r, rule), "{rule} missing from {r}");
    }
    let spacing = r["findings"].as_array().unwrap().iter().find(|f| f["rule"] == "spacing.off-grid").unwrap();
    assert_eq!(spacing["suggestion"]["gap"], 12.0, "{r}");
    assert_eq!(spacing["suggestion"]["padding"], json!([12.0, 12.0, 12.0, 12.0]), "{r}");
    assert_eq!(spacing["details"]["gap"], 13.0, "{r}");
    assert_eq!(spacing["details"]["padding"], json!([11.0, 11.0, 11.0, 11.0]), "{r}");
    assert_eq!(spacing["details"]["grid"], 4.0, "{r}");
    assert_eq!(spacing["fixable"], true);
}

#[test]
fn reports_gradient_text_glow_and_low_contrast() {
    let mut s = Session::new();
    let t = id(&ex(&mut s, "text.create", json!({"text": "Ship it", "x": 0, "y": 0})));
    ex(&mut s, "node.set", json!({"id": t, "fills": [{"type": "linearGradient", "stops": ["#ff0000", "#0000ff"]}]}));
    let box_id = id(&ex(&mut s, "node.create", json!({"type": "frame", "x": 0, "y": 200, "width": 200, "height": 100})));
    ex(
        &mut s,
        "node.set",
        json!({"id": box_id, "props": {"effects": [{"type": "dropShadow", "color": "#00000040", "offset": [0, 0], "radius": 24}]}}),
    );
    let white = id(&ex(&mut s, "text.create", json!({"text": "Invisible", "x": 0, "y": 400})));
    ex(&mut s, "node.set", json!({"id": white, "props": {"fill": "#FFFFFF"}}));
    let r = ex(&mut s, "design.audit", json!({"scope": "page"}));
    for rule in ["color.gradient-text", "color.glow", "color.contrast"] {
        assert!(has(&r, rule), "{rule} missing from {r}");
    }
    let contrast = r["findings"].as_array().unwrap().iter().find(|f| f["rule"] == "color.contrast").unwrap();
    assert!(contrast["details"]["ratio"].as_f64().is_some_and(|v| v < 4.5), "{r}");
    assert_eq!(contrast["details"]["foreground"], "FFFFFF", "{r}");
}

#[test]
fn reports_a_gradient_on_a_shape() {
    let mut s = Session::new();
    let rect = id(&ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 100, "height": 50})));
    ex(&mut s, "node.set", json!({"id": rect, "fills": [{"type": "linearGradient", "stops": ["#ff0000", "#0000ff"]}]}));
    let r = ex(&mut s, "design.audit", json!({"scope": "page"}));
    assert!(has(&r, "color.gradient"), "{r}");
    assert!(!has(&r, "color.gradient-text"), "{r}");
}

#[test]
fn a_ramp_of_one_colour_is_not_a_gradient_wash() {
    let mut s = Session::new();
    // Polished metal: light edge, dark core, light edge, all one gold.
    let index = id(&ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 6, "height": 17})));
    let gold = ["#E9CE8A", "#D4AF37", "#8A6D1F", "#D4AF37", "#E9CE8A"];
    ex(&mut s, "node.set", json!({"id": index, "fills": [{"type": "linearGradient", "stops": gold}]}));
    // White and black have no hue to wash from.
    let shade = id(&ex(&mut s, "shape.rectangle", json!({"x": 20, "y": 0, "width": 40, "height": 40})));
    ex(&mut s, "node.set", json!({"id": shade, "fills": [{"type": "linearGradient", "stops": ["#ffffff", "#2563eb", "#000000"]}]}));
    let r = ex(&mut s, "design.audit", json!({"scope": "page", "rules": ["color.gradient"]}));
    assert!(rules(&r).is_empty(), "{r}");
}

#[test]
fn a_hairline_is_judged_against_the_gradient_behind_it() {
    let mut s = Session::new();
    let dial = id(&ex(&mut s, "node.create", json!({"type": "frame", "x": 0, "y": 0, "width": 200, "height": 200})));
    ex(&mut s, "node.set", json!({"id": dial, "fills": [{"type": "linearGradient", "stops": ["#0b1a3a", "#16284f"]}]}));
    let mut ring = |at: f64, colour: &str| {
        let props = json!({"fills": [], "stroke": colour, "strokeWeight": 1});
        id(&ex(&mut s, "node.create", json!({"type": "ellipse", "parent": dial, "x": at, "y": at, "width": 80, "height": 80, "props": props})))
    };
    let (quiet, loud) = (ring(10.0, "#1b2d55"), ring(100.0, "#ffffff"));
    let r = ex(&mut s, "design.audit", json!({"scope": "page", "rules": ["color.border-opacity"]}));
    let flagged: Vec<u64> = r["findings"].as_array().unwrap().iter().filter_map(|f| f["node"].as_u64()).collect();
    assert!(!flagged.contains(&quiet.0), "{r}");
    assert!(flagged.contains(&loud.0), "{r}");
}

#[test]
fn counts_type_sizes_and_families_across_the_scope() {
    let mut s = Session::new();
    for size in [12, 13, 14, 15, 16, 17, 18, 19] {
        ex(&mut s, "text.create", json!({"text": "Text", "x": 0, "y": size as f64 * 20.0, "props": {"fontSize": size}}));
    }
    let r = ex(&mut s, "design.audit", json!({"scope": "page"}));
    assert!(has(&r, "type.sizes"), "{r}");
    let f = r["findings"].as_array().unwrap().iter().find(|f| f["rule"] == "type.sizes").unwrap();
    assert!(f["message"].as_str().unwrap().contains("8 font sizes"), "{r}");
    assert_eq!(f["details"]["count"], 8, "{r}");
    assert_eq!(f["details"]["sizes"].as_array().map(Vec::len), Some(8), "{r}");
}

#[test]
fn selection_scope_ignores_other_layers() {
    let mut s = Session::new();
    let bad = id(&ex(
        &mut s,
        "node.create",
        json!({"type": "frame", "x": 0, "y": 0, "width": 200, "height": 100, "props": {"layout": "vertical", "gap": 13}}),
    ));
    let good = id(&ex(
        &mut s,
        "node.create",
        json!({"type": "frame", "x": 300, "y": 0, "width": 200, "height": 100, "props": {"layout": "vertical", "gap": 8}}),
    ));
    s.set_selection(vec![good]);
    let r = ex(&mut s, "design.audit", json!({"scope": "selection"}));
    assert!(!has(&r, "spacing.off-grid"), "{r}");
    s.set_selection(vec![bad]);
    let r = ex(&mut s, "design.audit", json!({"scope": "selection"}));
    assert!(has(&r, "spacing.off-grid"), "{r}");
}

/// An agent naming a frame as the scope is pointed at `ids`, which audits it (#3930).
#[test]
fn a_layer_id_as_scope_points_at_ids() {
    let mut s = Session::new();
    let created =
        ex(&mut s, "node.create", json!({"type": "frame", "x": 0, "y": 0, "width": 200, "height": 100, "props": {"layout": "vertical", "gap": 13}}));
    let f = id(&created);
    // The id as a result returns it (a number), and as a string.
    for scope in [created["id"].clone(), json!(f.to_string())] {
        let err = s.execute("design.audit", &json!({"scope": scope})).unwrap_err().to_string();
        assert!(err.contains("`ids`"), "{scope}: {err}");
    }
    let r = ex(&mut s, "design.audit", json!({"ids": [created["id"]]}));
    assert!(has(&r, "spacing.off-grid"), "{r}");
}

#[test]
fn a_nested_selection_is_audited_once() {
    let mut s = Session::new();
    let f = id(&ex(&mut s, "node.create", json!({"type": "frame", "x": 0, "y": 0, "width": 200, "height": 100})));
    let child = id(&ex(&mut s, "node.create", json!({"type": "rectangle", "parent": f, "x": 0, "y": 0, "width": 20, "height": 20})));
    s.set_selection(vec![f, child]);
    let r = ex(&mut s, "design.audit", json!({"scope": "selection"}));
    // The rectangle is only in the report through the frame's subtree.
    let rect_findings = r["findings"].as_array().unwrap().iter().filter(|f| f["path"].as_str().unwrap().contains("Rectangle")).count();
    assert!(rect_findings <= 1, "{r}");
}

#[test]
fn filters_by_rule_and_severity() {
    let mut s = Session::new();
    ex(&mut s, "node.create", json!({"type": "frame", "x": 0, "y": 0, "width": 200, "height": 100, "props": {"layout": "vertical", "gap": 13}}));
    let only = ex(&mut s, "design.audit", json!({"scope": "page", "rules": ["spacing.off-grid"]}));
    assert_eq!(rules(&only), vec!["spacing.off-grid".to_string()], "{only}");
    assert_eq!(only["byRule"]["spacing.off-grid"], 1, "{only}");
    let high = ex(&mut s, "design.audit", json!({"scope": "page", "minSeverity": "high"}));
    assert!(rules(&high).is_empty(), "{high}");
    assert_eq!(high["score"], 100.0, "{high}");
    let all = ex(&mut s, "design.audit", json!({"scope": "page"}));
    assert!(all["score"].as_f64().unwrap() < 100.0, "{all}");
    assert!(all["nodes"].as_u64().unwrap() >= 2, "the report counts the layers it walked: {all}");
}

#[test]
fn a_light_border_is_a_hairline() {
    let mut s = Session::new();
    let light = id(&ex(
        &mut s,
        "node.create",
        json!({
            "type": "frame", "x": 0, "y": 0, "width": 200, "height": 60,
            "props": {"stroke": "#E0E0E0", "strokeWeight": 1}
        }),
    ));
    let strong = id(&ex(
        &mut s,
        "node.create",
        json!({
            "type": "frame", "x": 0, "y": 100, "width": 200, "height": 60,
            "props": {"stroke": "#333333", "strokeWeight": 1}
        }),
    ));
    // An inside stroke on a dark panel sits on the panel, not on the page behind it.
    let dark_panel = id(&ex(
        &mut s,
        "node.create",
        json!({
            "type": "frame", "x": 0, "y": 200, "width": 200, "height": 60,
            "props": {"fill": "#1E1E1E", "stroke": "#2A2A2A", "strokeWeight": 1, "strokeAlign": "inside"}
        }),
    ));
    let r = ex(&mut s, "design.audit", json!({"scope": "page", "rules": ["color.border-opacity"]}));
    let flagged: Vec<u64> = r["findings"].as_array().unwrap().iter().filter_map(|f| f["node"].as_u64()).collect();
    assert!(!flagged.contains(&light.0), "{r}");
    assert!(flagged.contains(&strong.0), "{r}");
    assert!(!flagged.contains(&dark_panel.0), "a dark border on a dark panel is not a strong hairline: {r}");
}

#[test]
fn reports_emoji_and_default_names() {
    let mut s = Session::new();
    let f = id(&ex(&mut s, "node.create", json!({"type": "frame", "x": 0, "y": 0, "width": 200, "height": 100})));
    ex(&mut s, "text.create", json!({"text": "Ship it 🚀", "x": 0, "y": 0, "parent": f, "props": {"fontSize": 16}}));
    let r = ex(&mut s, "design.audit", json!({"scope": "page"}));
    assert!(has(&r, "icon.emoji"), "{r}");
    assert!(has(&r, "naming.auto"), "{r}");
}

#[test]
fn lists_the_rules() {
    let mut s = Session::new();
    let r = ex(&mut s, "design.rules", json!({}));
    let rules = r["rules"].as_array().unwrap();
    assert!(rules.len() >= 15, "{r}");
    let spacing = rules.iter().find(|r| r["id"] == "spacing.off-grid").unwrap();
    assert_eq!(spacing["severity"], "medium");
    assert_eq!(spacing["fixable"], true);
    assert_eq!(spacing["presets"], json!(["recommended", "strict"]));
    let accents = rules.iter().find(|r| r["id"] == "color.accents").unwrap();
    assert_eq!(accents["presets"], json!(["strict"]));
    assert_eq!(r["presets"].as_array().unwrap().len(), 3, "{r}");
}

#[test]
fn configure_changes_the_files_design_system() {
    let mut s = Session::new();
    let r = ex(
        &mut s,
        "design.configure",
        json!({"preset": "strict", "grid": 8, "radii": [0, 10, 20], "brand": ["#3366FF"], "disabled": ["icon.emoji"]}),
    );
    assert_eq!(r["preset"], "strict", "{r}");
    assert_eq!(r["grid"], 8.0, "{r}");
    assert_eq!(r["radii"], json!([0.0, 10.0, 20.0]), "{r}");
    assert_eq!(r["brand"], json!(["#3366FF"]), "{r}");
    assert_eq!(r["disabled"], json!(["icon.emoji"]), "{r}");
    assert_eq!(s.doc().unwrap().design_review.grid(), 8.0);
    // The settings are part of the file and undoable with it.
    let reset = ex(&mut s, "design.configure", json!({"reset": true}));
    assert_eq!(reset["preset"], "recommended", "{reset}");
    assert_eq!(reset["grid"], 4.0, "{reset}");
    assert!(s.doc().unwrap().design_review.is_default());
    assert!(s.execute("design.configure", &json!({"grid": 0})).is_err());
    assert!(s.execute("design.configure", &json!({"radii": ["wide"]})).is_err());
    assert!(s.execute("design.configure", &json!({"disabled": ["no.such.rule"]})).is_err());
}

#[test]
fn the_configured_grid_drives_spacing_and_the_fixer() {
    let mut s = Session::new();
    ex(&mut s, "design.configure", json!({"grid": 8}));
    let on = id(&ex(
        &mut s,
        "node.create",
        json!({"type": "frame", "x": 0, "y": 0, "width": 200, "height": 100,
               "props": {"layout": "vertical", "gap": 8, "padding": 8, "cornerRadius": 8}}),
    ));
    let off = id(&ex(
        &mut s,
        "node.create",
        json!({"type": "frame", "x": 300, "y": 0, "width": 200, "height": 100,
               "props": {"layout": "vertical", "gap": 6, "padding": 10, "cornerRadius": 12}}),
    ));
    let only = json!(["spacing.off-grid", "radius.off-scale"]);
    let r = ex(&mut s, "design.audit", json!({"scope": "page", "rules": &only}));
    assert!(!rule_nodes(&r, "spacing.off-grid").contains(&on.0), "{r}");
    assert!(!rule_nodes(&r, "radius.off-scale").contains(&on.0), "{r}");
    assert_eq!(rule_nodes(&r, "spacing.off-grid"), vec![off.0], "{r}");
    assert_eq!(rule_nodes(&r, "radius.off-scale"), vec![off.0], "{r}");
    assert!(r["grid"] == json!(8.0), "{r}");
    ex(&mut s, "design.fix", json!({"scope": "page"}));
    let n = s.doc().unwrap().node(off).unwrap();
    assert_eq!(n.layout.as_ref().unwrap().gap, 8.0);
    assert_eq!(n.layout.as_ref().unwrap().padding, [8.0; 4]);
    assert_eq!(n.corners.radii, [16.0; 4]);
}

#[test]
fn a_custom_radius_scale_is_the_only_scale() {
    let mut s = Session::new();
    ex(&mut s, "design.configure", json!({"radii": [10, 20]}));
    let ok = id(&ex(&mut s, "node.create", json!({"type": "frame", "x": 0, "y": 0, "width": 200, "height": 100, "props": {"cornerRadius": 10}})));
    let off = id(&ex(&mut s, "node.create", json!({"type": "frame", "x": 300, "y": 0, "width": 200, "height": 100, "props": {"cornerRadius": 8}})));
    let r = ex(&mut s, "design.audit", json!({"scope": "page", "rules": ["radius.off-scale"]}));
    assert!(!rule_nodes(&r, "radius.off-scale").contains(&ok.0), "{r}");
    assert_eq!(rule_nodes(&r, "radius.off-scale"), vec![off.0], "{r}");
    ex(&mut s, "design.fix", json!({"scope": "page"}));
    assert_eq!(s.doc().unwrap().node(off).unwrap().corners.radii, [10.0; 4]);
}

#[test]
fn presets_choose_the_rules_and_disabled_rules_stay_off() {
    let mut s = Session::new();
    for (i, fill) in ["#FF0000", "#00AA00", "#0000FF"].iter().enumerate() {
        ex(&mut s, "node.create", json!({"type": "rectangle", "x": i * 60, "y": 0, "width": 40, "height": 40, "props": {"fill": fill}}));
    }
    let stack = id(&ex(&mut s, "node.create", json!({"type": "frame", "x": 0, "y": 100, "width": 200, "height": 200})));
    for i in 0..3 {
        ex(&mut s, "node.create", json!({"type": "rectangle", "x": i * 20, "y": 0, "width": 10, "height": 10, "parent": stack}));
    }
    let off_grid = id(&ex(
        &mut s,
        "node.create",
        json!({"type": "frame", "x": 300, "y": 100, "width": 200, "height": 100, "props": {"layout": "vertical", "gap": 13}}),
    ));

    let recommended = ex(&mut s, "design.audit", json!({"scope": "page"}));
    assert_eq!(recommended["preset"], "recommended", "{recommended}");
    assert!(!has(&recommended, "color.accents"), "{recommended}");
    assert!(!has(&recommended, "layout.no-auto-layout"), "{recommended}");
    let strict = ex(&mut s, "design.audit", json!({"scope": "page", "preset": "strict"}));
    assert!(has(&strict, "color.accents"), "{strict}");
    assert!(has(&strict, "layout.no-auto-layout"), "{strict}");
    let a11y = ex(&mut s, "design.audit", json!({"scope": "page", "preset": "accessibility"}));
    assert!(!has(&a11y, "spacing.off-grid"), "{a11y}");

    // The file can make Strict its own, and a disabled rule is neither reported nor fixed.
    ex(&mut s, "design.configure", json!({"preset": "strict", "disabled": ["spacing.off-grid"]}));
    let file = ex(&mut s, "design.audit", json!({"scope": "page"}));
    assert_eq!(file["preset"], "strict", "{file}");
    assert!(has(&file, "color.accents"), "{file}");
    assert!(!has(&file, "spacing.off-grid"), "{file}");
    ex(&mut s, "design.fix", json!({"scope": "page"}));
    assert_eq!(s.doc().unwrap().node(off_grid).unwrap().layout.as_ref().unwrap().gap, 13.0, "a disabled rule is not fixed");
}

#[test]
fn contrast_is_checked_in_the_given_variable_modes() {
    let mut s = Session::new();
    ex(&mut s, "variable.createCollection", json!({"name": "Theme"}));
    ex(&mut s, "variable.addMode", json!({"collection": "Theme", "name": "Dark"}));
    ex(&mut s, "variable.create", json!({"collection": "Theme", "name": "surface", "type": "color", "value": "#FFFFFF"}));
    ex(&mut s, "variable.set", json!({"variable": "surface", "mode": "Dark", "value": "#222222"}));
    ex(&mut s, "variable.create", json!({"collection": "Theme", "name": "ink", "type": "color", "value": "#111111"}));
    ex(&mut s, "variable.set", json!({"variable": "ink", "mode": "Dark", "value": "#777777"}));
    let f = id(&ex(&mut s, "node.create", json!({"type": "frame", "x": 0, "y": 0, "width": 200, "height": 100, "props": {"fill": "#FFFFFF"}})));
    let t = id(&ex(&mut s, "text.create", json!({"text": "Read me", "x": 10, "y": 10, "parent": f})));
    ex(&mut s, "node.set", json!({"id": t, "fills": [{"type": "solid", "color": "#111111"}]}));
    ex(&mut s, "variable.bind", json!({"ids": [f], "field": "fill", "variable": "surface"}));
    ex(&mut s, "variable.bind", json!({"ids": [t], "field": "fill", "variable": "ink"}));
    let only = json!(["color.contrast"]);
    let light = ex(&mut s, "design.audit", json!({"scope": "page", "rules": &only}));
    assert!(!has(&light, "color.contrast"), "{light}");
    let dark = ex(&mut s, "design.audit", json!({"scope": "page", "rules": &only, "modes": {"Theme": "Dark"}}));
    assert!(has(&dark, "color.contrast"), "{dark}");
    assert_eq!(dark["modes"], json!({"Theme": "Dark"}), "{dark}");
    let finding = dark["findings"].as_array().unwrap().iter().find(|f| f["rule"] == "color.contrast").unwrap();
    assert_eq!(finding["fixable"], false, "{dark}");
    assert_eq!(finding["reason"], "modes", "{dark}");
    assert!(finding["message"].as_str().unwrap().contains("Theme: Dark"), "{finding}");
    assert!(s.execute("design.audit", &json!({"scope": "page", "modes": {"Theme": "Dusk"}})).is_err());
    assert!(s.execute("design.assert", &json!({"scope": "page", "modes": {"Theme": "Dark"}, "failOn": "high"})).is_err());
}

#[test]
fn unfixable_findings_carry_a_reason_code() {
    let mut s = Session::new();
    let bound = id(&ex(
        &mut s,
        "node.create",
        json!({"type": "frame", "x": 0, "y": 0, "width": 200, "height": 100, "props": {"layout": "vertical", "gap": 13}}),
    ));
    ex(&mut s, "variable.createCollection", json!({"name": "C"}));
    ex(&mut s, "variable.create", json!({"collection": "C", "name": "space", "type": "number", "value": 13}));
    ex(&mut s, "variable.bind", json!({"ids": [bound], "field": "gap", "variable": "space"}));
    let loose = id(&ex(
        &mut s,
        "node.create",
        json!({"type": "frame", "x": 300, "y": 0, "width": 200, "height": 100, "props": {"layout": "vertical", "gap": 13}}),
    ));
    let r = ex(&mut s, "design.audit", json!({"scope": "page", "rules": ["spacing.off-grid", "naming.auto"]}));
    let findings = r["findings"].as_array().unwrap();
    let bound_f = findings.iter().find(|f| f["node"] == bound.0 && f["rule"] == "spacing.off-grid").unwrap();
    assert_eq!(bound_f["fixable"], false, "{r}");
    assert_eq!(bound_f["reason"], "bound", "{r}");
    let loose_f = findings.iter().find(|f| f["node"] == loose.0 && f["rule"] == "spacing.off-grid").unwrap();
    assert_eq!(loose_f["fixable"], true, "{r}");
    assert!(loose_f.get("reason").is_none(), "{r}");
    let named = findings.iter().find(|f| f["rule"] == "naming.auto").unwrap();
    assert_eq!(named["reason"], "decision", "{r}");
}

#[test]
fn brand_colours_do_not_count_as_stray_accents() {
    let mut s = Session::new();
    for (i, fill) in ["#FF0000", "#00AA00", "#0000FF"].iter().enumerate() {
        ex(&mut s, "node.create", json!({"type": "rectangle", "x": i * 60, "y": 0, "width": 40, "height": 40, "props": {"fill": fill}}));
    }
    let loose = ex(&mut s, "design.audit", json!({"scope": "page", "preset": "strict"}));
    assert!(has(&loose, "color.accents"), "{loose}");
    let brand = ex(&mut s, "design.configure", json!({"brand": ["#FF0000", "#00AA00"]}));
    assert_eq!(brand["brand"], json!(["#FF0000", "#00AA00"]), "{brand}");
    let kept = ex(&mut s, "design.audit", json!({"scope": "page", "preset": "strict"}));
    assert!(!has(&kept, "color.accents"), "{kept}");
}

#[test]
fn junk_params_are_errors_not_panics() {
    let mut s = Session::new();
    for junk in [
        json!({"scope": {"x": 1}}),
        json!({"scope": "everything"}),
        json!({"rules": [1]}),
        json!({"rules": "spacing.off-grid"}),
        json!({"rules": ["no.such.rule"]}),
        json!({"minSeverity": "loud"}),
    ] {
        assert!(s.execute("design.audit", &junk).is_err(), "{junk} was accepted");
    }
    assert!(s.execute("design.audit", &json!({})).is_ok());
    // Nulls mean "the default", not junk.
    assert!(s.execute("design.audit", &json!({"scope": "document", "rules": null, "minSeverity": null})).is_ok());
}

fn spaced_frame(s: &mut Session) -> NodeId {
    id(&ex(
        s,
        "node.create",
        json!({"type": "frame", "x": 0, "y": 0, "width": 200, "height": 100,
               "props": {"layout": "vertical", "gap": 13, "padding": 11, "cornerRadius": 7}}),
    ))
}

#[test]
fn fix_snaps_spacing_and_radius_as_one_undo_step() {
    let mut s = Session::new();
    let f = spaced_frame(&mut s);
    let r = ex(&mut s, "design.fix", json!({"scope": "page"}));
    assert_eq!(r["dryRun"], false, "{r}");
    assert!(r["changed"].as_u64().unwrap() >= 1, "{r}");
    assert!(r["byRule"]["spacing.off-grid"].as_u64().unwrap() >= 1, "{r}");
    assert!(r["byRule"]["radius.off-scale"].as_u64().unwrap() >= 1, "{r}");
    {
        let n = s.doc().unwrap().node(f).unwrap();
        let al = n.layout.as_ref().unwrap();
        assert_eq!((al.gap, al.padding[0], al.padding[1]), (12.0, 12.0, 12.0));
        assert_eq!(n.corners.uniform(), Some(8.0));
    }
    let after = ex(&mut s, "design.audit", json!({"scope": "page"}));
    assert!(!has(&after, "spacing.off-grid"), "{after}");
    assert!(!has(&after, "radius.off-scale"), "{after}");
    // The whole repair is one undo step.
    ex(&mut s, "edit.undo", json!({}));
    let n = s.doc().unwrap().node(f).unwrap();
    assert_eq!(n.layout.as_ref().unwrap().gap, 13.0);
    assert_eq!(n.corners.uniform(), Some(7.0));
}

#[test]
fn dry_run_reports_without_changing_anything() {
    let mut s = Session::new();
    let f = spaced_frame(&mut s);
    let r = ex(&mut s, "design.fix", json!({"scope": "page", "dryRun": true}));
    assert_eq!(r["dryRun"], true, "{r}");
    assert!(r["changed"].as_u64().unwrap() >= 1, "{r}");
    assert_eq!(s.doc().unwrap().node(f).unwrap().layout.as_ref().unwrap().gap, 13.0);
}

#[test]
fn fix_filters_by_rule() {
    let mut s = Session::new();
    let f = spaced_frame(&mut s);
    ex(&mut s, "design.fix", json!({"scope": "page", "rules": ["radius.off-scale"]}));
    let n = s.doc().unwrap().node(f).unwrap();
    assert_eq!(n.layout.as_ref().unwrap().gap, 13.0, "spacing was not asked for");
    assert_eq!(n.corners.uniform(), Some(8.0));
}

#[test]
fn fix_caps_heading_weight_and_removes_tracking() {
    let mut s = Session::new();
    let heading = id(&ex(&mut s, "text.create", json!({"text": "Title", "x": 0, "y": 0, "props": {"fontSize": 28, "fontStyle": "Bold"}})));
    let small = id(&ex(
        &mut s,
        "text.create",
        json!({"text": "Label", "x": 0, "y": 60,
               "props": {"fontSize": 16, "letterSpacing": {"unit": "pixels", "value": -1.5}}}),
    ));
    let r = ex(&mut s, "design.fix", json!({"scope": "page"}));
    assert!(r["changed"].as_u64().unwrap() >= 2, "{r}");
    let doc = s.doc().unwrap();
    let NodeKind::Text(h) = &doc.node(heading).unwrap().kind else { panic!() };
    assert_eq!(h.style.weight(), 600);
    let NodeKind::Text(l) = &doc.node(small).unwrap().kind else { panic!() };
    assert_eq!(l.style.letter_spacing.resolve(16.0), 0.0);
    let after = ex(&mut s, "design.audit", json!({"scope": "page"}));
    assert!(!has(&after, "type.weight"), "{after}");
    assert!(!has(&after, "type.negative-tracking"), "{after}");
}

#[test]
fn fix_removes_glows_and_neutralises_coloured_shadows() {
    let mut s = Session::new();
    let f = id(&ex(&mut s, "node.create", json!({"type": "frame", "x": 0, "y": 0, "width": 200, "height": 100})));
    ex(
        &mut s,
        "node.set",
        json!({"id": f, "props": {"effects": [
            {"type": "dropShadow", "color": "#00000040", "offset": [0, 0], "radius": 24},
            {"type": "dropShadow", "color": "#7048E880", "offset": [0, 4], "radius": 12}
        ]}}),
    );
    let r = ex(&mut s, "design.fix", json!({"scope": "page"}));
    assert!(r["changed"].as_u64().unwrap() >= 1, "{r}");
    let effects = &s.doc().unwrap().node(f).unwrap().effects;
    assert_eq!(effects.len(), 1, "the glow is gone: {effects:?}");
    let EffectKind::DropShadow(shadow) = &effects[0].kind else { panic!() };
    assert_eq!((shadow.color.r, shadow.color.g, shadow.color.b), (0.0, 0.0, 0.0));
    let after = ex(&mut s, "design.audit", json!({"scope": "page"}));
    assert!(!has(&after, "color.glow"), "{after}");
    assert!(!has(&after, "color.colored-shadow"), "{after}");
}

#[test]
fn fix_leaves_content_and_gradients_alone() {
    let mut s = Session::new();
    let t = id(&ex(&mut s, "text.create", json!({"text": "Ship it 🚀!", "x": 0, "y": 0, "props": {"fontSize": 16}})));
    ex(&mut s, "node.set", json!({"id": t, "fills": [{"type": "linearGradient", "stops": ["#ff0000", "#0000ff"]}]}));
    ex(&mut s, "design.fix", json!({"scope": "page"}));
    let doc = s.doc().unwrap();
    let NodeKind::Text(td) = &doc.node(t).unwrap().kind else { panic!() };
    assert_eq!(td.characters, "Ship it 🚀!");
    assert!(matches!(&td.style.fills.as_deref().unwrap_or(&doc.node(t).unwrap().fills)[0].kind, figcraft_color::PaintKind::Gradient(_)));
}

#[test]
fn fix_darkens_low_contrast_text() {
    let mut s = Session::new();
    let f = id(&ex(&mut s, "node.create", json!({"type": "frame", "x": 0, "y": 0, "width": 200, "height": 100})));
    let t = id(&ex(&mut s, "text.create", json!({"text": "Invisible", "x": 0, "y": 0, "parent": f, "props": {"fontSize": 16, "fill": "#FFFFFF"}})));
    assert!(has(&ex(&mut s, "design.audit", json!({"scope": "page"})), "color.contrast"));
    let r = ex(&mut s, "design.fix", json!({"scope": "page", "rules": ["color.contrast"]}));
    assert!(r["changed"].as_u64().unwrap() >= 1, "{r}");
    {
        let doc = s.doc().unwrap();
        let n = doc.node(t).unwrap();
        let NodeKind::Text(td) = &n.kind else { panic!() };
        let paints = td.style.fills.as_deref().unwrap_or(&n.fills);
        let color = paints.iter().rev().find_map(|p| p.solid_color()).unwrap();
        assert!(color.contrast(figcraft_color::Color::WHITE) >= 4.5, "{color:?}");
    }
    assert!(!has(&ex(&mut s, "design.audit", json!({"scope": "page"})), "color.contrast"));
}

#[test]
fn reports_text_that_overflows_its_box() {
    // Measure with system fonts when the optional craft-fonts checkout is absent.
    figcraft_text::scan_system_fonts();
    let mut s = Session::new();
    let t = id(&ex(
        &mut s,
        "node.create",
        json!({"type": "text", "text": "A long headline that needs several lines in a narrow box",
               "x": 0, "y": 0, "width": 120, "height": 40,
               "props": {"fontSize": 24, "textAutoResize": "none"}}),
    ));
    let r = ex(&mut s, "design.audit", json!({"scope": "page"}));
    let f = r["findings"].as_array().unwrap().iter().find(|f| f["rule"] == "layout.text-overflow").unwrap_or_else(|| panic!("{r}"));
    assert_eq!(f["node"], t.0, "{r}");
}

#[test]
fn a_sibling_background_is_the_text_backdrop() {
    let mut s = Session::new();
    let f = id(&ex(&mut s, "node.create", json!({"type": "frame", "x": 0, "y": 0, "width": 300, "height": 200, "props": {"fill": "#F4F1EA"}})));
    ex(&mut s, "node.create", json!({"type": "rectangle", "parent": f, "x": 0, "y": 0, "width": 120, "height": 200, "props": {"fill": "#1E1E1E"}}));
    let white =
        id(&ex(&mut s, "text.create", json!({"text": "White on dark", "x": 20, "y": 20, "parent": f, "props": {"fontSize": 16, "fill": "#FFFFFF"}})));
    let dark =
        id(&ex(&mut s, "text.create", json!({"text": "Dark on dark", "x": 20, "y": 80, "parent": f, "props": {"fontSize": 16, "fill": "#111111"}})));
    let r = ex(&mut s, "design.audit", json!({"scope": "page", "rules": ["color.contrast"]}));
    let flagged = rule_nodes(&r, "color.contrast");
    assert!(!flagged.contains(&white.0), "white on the dark sibling is legible: {r}");
    assert!(flagged.contains(&dark.0), "dark on the dark sibling is not: {r}");
}

#[test]
fn a_background_inside_a_group_is_found() {
    let mut s = Session::new();
    let f = id(&ex(&mut s, "node.create", json!({"type": "frame", "x": 0, "y": 0, "width": 300, "height": 200, "props": {"fill": "#F4F1EA"}})));
    let rect = id(&ex(&mut s, "shape.rectangle", json!({"parent": f, "x": 0, "y": 0, "width": 120, "height": 200, "props": {"fill": "#1E1E1E"}})));
    s.set_selection(vec![rect]);
    ex(&mut s, "object.group", json!({}));
    let white = id(&ex(
        &mut s,
        "text.create",
        json!({"text": "White on grouped dark", "x": 20, "y": 20, "parent": f, "props": {"fontSize": 16, "fill": "#FFFFFF"}}),
    ));
    let r = ex(&mut s, "design.audit", json!({"scope": "page", "rules": ["color.contrast"]}));
    assert!(!rule_nodes(&r, "color.contrast").contains(&white.0), "the grouped background is under the text: {r}");
}

#[test]
fn fix_uses_the_sibling_background_for_contrast() {
    let mut s = Session::new();
    let f = id(&ex(&mut s, "node.create", json!({"type": "frame", "x": 0, "y": 0, "width": 300, "height": 200, "props": {"fill": "#F4F1EA"}})));
    ex(&mut s, "node.create", json!({"type": "rectangle", "parent": f, "x": 0, "y": 0, "width": 120, "height": 200, "props": {"fill": "#1E1E1E"}}));
    let white =
        id(&ex(&mut s, "text.create", json!({"text": "White on dark", "x": 20, "y": 20, "parent": f, "props": {"fontSize": 16, "fill": "#FFFFFF"}})));
    let dark =
        id(&ex(&mut s, "text.create", json!({"text": "Dark on dark", "x": 20, "y": 80, "parent": f, "props": {"fontSize": 16, "fill": "#111111"}})));
    ex(&mut s, "design.fix", json!({"scope": "page", "rules": ["color.contrast"]}));
    let doc = s.doc().unwrap();
    let fill = |id| {
        let n = doc.node(id).unwrap();
        let NodeKind::Text(t) = &n.kind else { panic!() };
        t.style.fills.as_deref().unwrap_or(&n.fills).iter().rev().find_map(|p| p.solid_color()).unwrap()
    };
    let w = fill(white);
    assert_eq!((w.r, w.g, w.b), (1.0, 1.0, 1.0), "the legible white text is left alone");
    let d = fill(dark);
    assert!(d.contrast(figcraft_color::Color::from_rgb8_const(0x1E, 0x1E, 0x1E)) >= 4.5, "the dark text is lightened: {d:?}");
}

#[test]
fn locked_layers_are_left_alone() {
    let mut s = Session::new();
    let f = spaced_frame(&mut s);
    ex(&mut s, "node.set", json!({"id": f, "props": {"locked": true}}));
    let r = ex(&mut s, "design.audit", json!({"scope": "page"}));
    assert!(!has(&r, "spacing.off-grid") && !has(&r, "radius.off-scale"), "{r}");
    ex(&mut s, "design.fix", json!({"scope": "page"}));
    let n = s.doc().unwrap().node(f).unwrap();
    assert_eq!((n.layout.as_ref().unwrap().gap, n.corners.uniform()), (13.0, Some(7.0)));
}

#[test]
fn a_bound_spacing_value_is_reported_but_not_fixed() {
    let mut s = Session::new();
    let f = spaced_frame(&mut s);
    ex(&mut s, "variable.createCollection", json!({"name": "C"}));
    ex(&mut s, "variable.create", json!({"collection": "C", "name": "gap", "type": "number", "value": 13}));
    ex(&mut s, "variable.bind", json!({"ids": [f], "field": "gap", "variable": "gap"}));
    let r = ex(&mut s, "design.audit", json!({"scope": "page", "rules": ["spacing.off-grid"]}));
    let finding = r["findings"].as_array().unwrap().iter().find(|f| f["rule"] == "spacing.off-grid").unwrap_or_else(|| panic!("{r}"));
    assert_eq!(finding["fixable"], false, "{r}");
    assert!(finding["message"].as_str().unwrap().contains("bound"), "{r}");
    ex(&mut s, "design.fix", json!({"scope": "page", "rules": ["spacing.off-grid"]}));
    assert_eq!(s.doc().unwrap().node(f).unwrap().layout.as_ref().unwrap().gap, 13.0);
}

#[test]
fn a_padding_binding_owns_the_spacing() {
    let mut s = Session::new();
    let f = spaced_frame(&mut s);
    ex(&mut s, "variable.createCollection", json!({"name": "C"}));
    ex(&mut s, "variable.create", json!({"collection": "C", "name": "space", "type": "number", "value": 11}));
    ex(&mut s, "variable.bind", json!({"ids": [f], "field": "padding", "variable": "space"}));
    let r = ex(&mut s, "design.audit", json!({"scope": "page", "rules": ["spacing.off-grid"]}));
    let finding = r["findings"].as_array().unwrap().iter().find(|f| f["rule"] == "spacing.off-grid").unwrap_or_else(|| panic!("{r}"));
    assert_eq!(finding["fixable"], false, "{r}");
    ex(&mut s, "design.fix", json!({"scope": "page", "rules": ["spacing.off-grid"]}));
    let n = s.doc().unwrap().node(f).unwrap();
    let al = n.layout.as_ref().unwrap();
    assert_eq!((al.gap, al.padding[0]), (13.0, 11.0), "a padding binding owns the whole layout");
}

#[test]
fn a_blended_background_is_not_sampled() {
    let mut s = Session::new();
    let f = id(&ex(&mut s, "node.create", json!({"type": "frame", "x": 0, "y": 0, "width": 300, "height": 200, "props": {"fill": "#F4F1EA"}})));
    ex(
        &mut s,
        "node.create",
        json!({"type": "rectangle", "parent": f, "x": 0, "y": 0, "width": 120, "height": 200, "props": {"fill": "#1E1E1E", "blend": "multiply"}}),
    );
    let dark = id(&ex(
        &mut s,
        "text.create",
        json!({"text": "Dark on a blended dark", "x": 20, "y": 20, "parent": f, "props": {"fontSize": 16, "fill": "#111111"}}),
    ));
    let r = ex(&mut s, "design.audit", json!({"scope": "page", "rules": ["color.contrast"]}));
    assert!(!rule_nodes(&r, "color.contrast").contains(&dark.0), "a blend mode makes the backdrop unknown: {r}");
}

#[test]
fn fix_with_ids_leaves_other_layers_alone() {
    let mut s = Session::new();
    let a = spaced_frame(&mut s);
    let b = spaced_frame(&mut s);
    let r = ex(&mut s, "design.fix", json!({"ids": [a]}));
    assert_eq!(r["scope"], "selection", "{r}");
    let doc = s.doc().unwrap();
    assert_eq!(doc.node(a).unwrap().layout.as_ref().unwrap().gap, 12.0);
    assert_eq!(doc.node(b).unwrap().layout.as_ref().unwrap().gap, 13.0);
}

#[test]
fn fix_with_exact_leaves_a_child_finding_alone() {
    let mut s = Session::new();
    let parent = id(&ex(
        &mut s,
        "node.create",
        json!({"type": "frame", "name": "Parent", "x": 0, "y": 0, "width": 200, "height": 100,
               "props": {"layout": "vertical", "cornerRadius": 3}}),
    ));
    let child = id(&ex(
        &mut s,
        "node.create",
        json!({"type": "rectangle", "name": "Child", "parent": parent, "x": 0, "y": 0, "width": 80, "height": 40,
               "props": {"cornerRadius": 3}}),
    ));
    let r = ex(&mut s, "design.fix", json!({"ids": [parent], "rules": ["radius.off-scale"], "exact": true}));
    assert_eq!(r["changed"], 1, "{r}");
    let doc = s.doc().unwrap();
    assert_ne!(doc.node(parent).unwrap().corners.radii[0], 3.0, "the root is repaired");
    assert_eq!(doc.node(child).unwrap().corners.radii[0], 3.0, "an ignored child finding stays: exact means the listed layers only");
}

#[test]
fn fix_with_exact_repairs_a_listed_parent_and_child() {
    let mut s = Session::new();
    let parent = id(&ex(
        &mut s,
        "node.create",
        json!({"type": "frame", "name": "Parent", "x": 0, "y": 0, "width": 200, "height": 100,
               "props": {"layout": "vertical", "cornerRadius": 3}}),
    ));
    let child = id(&ex(
        &mut s,
        "node.create",
        json!({"type": "rectangle", "name": "Child", "parent": parent, "x": 0, "y": 0, "width": 80, "height": 40,
               "props": {"cornerRadius": 3}}),
    ));
    let r = ex(&mut s, "design.fix", json!({"ids": [parent, child], "rules": ["radius.off-scale"], "exact": true}));
    assert_eq!(r["changed"], 2, "{r}");
    let doc = s.doc().unwrap();
    assert_ne!(doc.node(parent).unwrap().corners.radii[0], 3.0, "the root is repaired");
    assert_ne!(doc.node(child).unwrap().corners.radii[0], 3.0, "a listed child is repaired too");
}

#[test]
fn fix_dry_run_and_no_op_do_not_dirty_the_document() {
    let mut s = Session::new();
    let undo = s.ds().unwrap().history.undo.len();
    let redo = s.ds().unwrap().history.redo.len();
    let r = ex(&mut s, "design.fix", json!({"scope": "page", "dryRun": true}));
    assert_eq!(r["changed"], 0, "{r}");
    assert_eq!(s.ds().unwrap().history.undo.len(), undo, "a dry run adds no undo step");
    assert_eq!(s.ds().unwrap().history.redo.len(), redo, "a dry run keeps redo");
    assert!(!s.ds().unwrap().is_dirty(), "a dry run leaves the file saved");
    let r = ex(&mut s, "design.fix", json!({"scope": "page"}));
    assert_eq!(r["changed"], 0, "{r}");
    assert_eq!(s.ds().unwrap().history.undo.len(), undo, "a no-op fix adds no undo step");
    assert_eq!(s.ds().unwrap().history.redo.len(), redo, "a no-op fix keeps redo");
    assert!(!s.ds().unwrap().is_dirty(), "a no-op fix leaves the file saved");
}

#[test]
fn assert_fails_when_the_audit_is_truncated() {
    let mut s = Session::new();
    // The audit stops at the 50,000-node cap, so the badge at the end is never reached: white
    // text in a white frame, a contrast failure the truncated report cannot see.
    let page = s.page().unwrap();
    {
        let doc = s.doc_mut().unwrap();
        for i in 0..50_100 {
            doc.create(page, NodeKind::Rectangle, &format!("Filler {i}"), 0.0, 0.0, 1.0, 1.0).unwrap();
        }
    }
    let holder = id(&ex(
        &mut s,
        "node.create",
        json!({"type": "frame", "name": "Badge holder", "x": 0.0, "y": 0.0, "width": 40.0, "height": 24.0, "props": {"fill": "#FFFFFF"}}),
    ));
    let badge = id(&ex(&mut s, "text.create", json!({"text": "0", "name": "Badge", "parent": holder, "props": {"fill": "#FFFFFF"}})));
    // Auditing the badge alone reports it: the cap is what hides it, not innocence.
    let r = ex(&mut s, "design.audit", json!({"ids": [badge], "rules": ["color.contrast"]}));
    assert!(has(&r, "color.contrast"), "{r}");
    let r = ex(&mut s, "design.audit", json!({"scope": "page"}));
    assert_eq!(r["truncated"], true, "{r}");
    assert_eq!(r["limit"], 50_000, "{r}");
    // Every rule the file enables is named as unchecked: the report says what it could not see,
    // which is what the gate reads.
    let unchecked = r["unchecked"].as_array().map(Vec::as_slice).unwrap_or_default();
    assert!(unchecked.len() >= 20, "{r}");
    assert!(unchecked.iter().all(|e| e["reason"] == "truncated"), "{r}");
    assert!(unchecked.iter().any(|e| e["rule"] == "color.contrast"), "{r}");
    // The gate must not turn a truncated audit into a pass at score 100.
    let err = s.execute("design.assert", &json!({"scope": "page", "failOn": "high"})).unwrap_err().to_string();
    assert!(err.contains("stopped at the 50000-node limit"), "{err}");
}

#[test]
fn a_raised_limit_lets_a_huge_page_finish_and_assert_for_real() {
    let mut s = Session::new();
    let page = s.page().unwrap();
    {
        let doc = s.doc_mut().unwrap();
        for i in 0..50_100 {
            doc.create(page, NodeKind::Rectangle, &format!("Filler {i}"), 0.0, 0.0, 1.0, 1.0).unwrap();
        }
    }
    let holder = id(&ex(
        &mut s,
        "node.create",
        json!({"type": "frame", "name": "Badge holder", "x": 0.0, "y": 0.0, "width": 40.0, "height": 24.0, "props": {"fill": "#FFFFFF"}}),
    ));
    ex(&mut s, "text.create", json!({"text": "0", "name": "Badge", "parent": holder, "props": {"fill": "#FFFFFF"}}));
    // With the limit raised, the same page finishes: the audit is not truncated and reports the
    // badge's real contrast failure, so the gate fails on the finding, not on the cap.
    let r = ex(&mut s, "design.audit", json!({"scope": "page", "limit": 60_000, "rules": ["color.contrast"]}));
    assert_eq!(r["truncated"], false, "{r}");
    assert_eq!(r["limit"], 60_000, "{r}");
    assert!(has(&r, "color.contrast"), "{r}");
    let err = s.execute("design.assert", &json!({"scope": "page", "limit": 60_000, "failOn": "high"})).unwrap_err().to_string();
    assert!(err.contains("color.contrast"), "{err}");
}

#[test]
fn a_bad_limit_is_an_error() {
    let mut s = Session::new();
    for limit in [json!(999), json!(1_000_001), json!(5.5), json!("many")] {
        let err = s.execute("design.audit", &json!({"scope": "page", "limit": limit})).unwrap_err().to_string();
        assert!(err.contains("`limit` must be a whole number of nodes between 1,000 and 1,000,000"), "{err}");
    }
    // The bounds themselves are accepted.
    let r = ex(&mut s, "design.audit", json!({"scope": "page", "limit": 1_000}));
    assert_eq!(r["limit"], 1_000, "{r}");
}

#[test]
fn assert_refuses_a_scope_that_checks_nothing() {
    let mut s = Session::new();
    let f = id(&ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 10, "height": 10})));
    // An empty id list and a missing id check nothing: a CI gate must not read that as a pass.
    for ids in [json!([]), json!([999_999])] {
        for cmd in ["design.audit", "design.assert", "design.fix"] {
            let err = s.execute(cmd, &json!({"ids": ids})).unwrap_err().to_string();
            assert!(err.contains("`ids`"), "{cmd}: {err}");
        }
    }
    // The real layer still audits and gates as before.
    let r = ex(&mut s, "design.audit", json!({"ids": [f]}));
    assert_eq!(r["nodes"], 1, "{r}");
    assert!(s.execute("design.assert", &json!({"ids": [f]})).is_ok());
}

#[test]
fn a_limit_reached_by_hidden_nodes_is_not_truncation() {
    let mut s = Session::new();
    let page = s.page().unwrap();
    {
        let doc = s.doc_mut().unwrap();
        for i in 0..10 {
            let id = doc.create(page, NodeKind::Rectangle, &format!("Filler {i}"), 0.0, 0.0, 1.0, 1.0).unwrap();
            doc.get_mut(id).unwrap().visible = false;
        }
    }
    ex(&mut s, "text.create", json!({"text": "0", "x": 0.0, "y": 0.0, "props": {"fill": "#FFFFFF"}}));
    // Exactly limit visible nodes were audited; the stacked hidden ones are skips, not unchecked
    // work, so the walk is whole and the badge's finding stands on its own.
    let r = ex(&mut s, "design.audit", json!({"scope": "page", "limit": 1_001, "rules": ["color.contrast"]}));
    assert_eq!(r["truncated"], false, "{r}");
    assert!(has(&r, "color.contrast"), "{r}");
}

#[test]
fn fix_refuses_to_repair_a_truncated_scope() {
    let mut s = Session::new();
    let page = s.page().unwrap();
    let off_grid = id(&ex(
        &mut s,
        "node.create",
        json!({"type": "frame", "name": "Off grid", "x": 0.0, "y": 0.0, "width": 100.0, "height": 40.0,
               "props": {"layout": "vertical", "gap": 13}}),
    ));
    {
        let doc = s.doc_mut().unwrap();
        for i in 0..1_002 {
            doc.create(page, NodeKind::Rectangle, &format!("Filler {i}"), 0.0, 0.0, 1.0, 1.0).unwrap();
        }
    }
    // The off-grid frame sorts behind the fillers, so the capped walk never reaches it: the fix
    // must say the scope was incomplete rather than repair a prefix and claim success.
    let r = ex(&mut s, "design.fix", json!({"scope": "page", "limit": 1_000, "rules": ["spacing.off-grid"]}));
    assert_eq!(r["truncated"], true, "{r}");
    assert_eq!(r["changed"], 0, "{r}");
    let gap = s.doc().unwrap().node(off_grid).unwrap().layout.as_ref().unwrap().gap;
    assert_eq!(gap, 13.0, "nothing was repaired under truncation");
    // With the walk whole the same request repairs.
    let r = ex(&mut s, "design.fix", json!({"scope": "page", "limit": 2_000, "rules": ["spacing.off-grid"]}));
    assert_eq!(r["truncated"], false, "{r}");
    assert_eq!(r["changed"], 1, "{r}");
}

#[test]
fn assert_refuses_a_scope_whose_measured_checks_were_capped() {
    let mut s = Session::new();
    // 2,001 fixed-width overflowing boxes: the overflow check measures the first 2,000, so a
    // gate on that rule cannot prove a pass over this scope.
    for i in 0..2_001 {
        ex(
            &mut s,
            "text.create",
            json!({"text": "Overflowing line of interface copy", "name": &format!("Box {i}"), "x": 0.0, "y": 0.0,
                   "width": 60, "props": {"textAutoResize": "none"}}),
        );
    }
    let only = json!(["layout.text-overflow"]);
    let audit = ex(&mut s, "design.audit", json!({"scope": "page", "rules": &only}));
    assert!(audit["textUnmeasured"].as_u64().unwrap_or(0) >= 1, "{audit}");
    // The report names the rule the cap left unmeasured, which is what the gate reads.
    let unchecked = audit["unchecked"].as_array().map(Vec::as_slice).unwrap_or_default();
    assert_eq!(unchecked.len(), 1, "{audit}");
    assert_eq!(unchecked[0]["rule"], "layout.text-overflow", "{audit}");
    assert_eq!(unchecked[0]["reason"], "measure-cap", "{audit}");
    let err = s.execute("design.assert", &json!({"scope": "page", "rules": &only})).unwrap_err().to_string();
    assert!(err.contains("did not measure all of layout.text-overflow"), "{err}");
    // A gate that does not ask for the capped rule is unaffected.
    let other = json!(["color.gradient"]);
    assert!(s.execute("design.assert", &json!({"scope": "page", "rules": &other})).is_ok());
    // A file that disabled the capped rule would not have measured it either way: the run is
    // whole under its own settings, not incomplete. (The boxes are stacked, so the placement
    // rules are turned off too: they would find the overlaps and hit their own caps.)
    ex(&mut s, "design.configure", json!({"disabled": ["layout.text-overflow", "layout.text-overlap", "layout.text-outside", "layout.broken-word"]}));
    let audit = ex(&mut s, "design.audit", json!({"scope": "page"}));
    assert!(audit["textUnmeasured"].is_null(), "{audit}");
    assert!(audit["unchecked"].as_array().is_some_and(Vec::is_empty), "{audit}");
    assert!(s.execute("design.assert", &json!({"scope": "page"})).is_ok(), "a disabled rule leaves nothing unchecked");
}

#[test]
fn a_gate_naming_a_rule_the_file_skips_fails_unless_allowed() {
    let mut s = Session::new();
    ex(&mut s, "shape.rectangle", json!({"x": 0.0, "y": 0.0, "width": 10.0, "height": 10.0}));
    // The file turns the clipping rule off; naming it asks for a check the run does not do.
    ex(&mut s, "design.configure", json!({"disabled": ["layout.clipped"]}));
    let named = json!(["layout.clipped"]);
    let audit = ex(&mut s, "design.audit", json!({"scope": "page", "rules": &named}));
    assert_eq!(audit["unchecked"][0], json!({"rule": "layout.clipped", "reason": "disabled"}), "{audit}");
    let err = s.execute("design.assert", &json!({"scope": "page", "rules": &named})).unwrap_err().to_string();
    assert!(err.contains("the file's settings skip layout.clipped"), "{err}");
    // Deliberately allowing the skip passes, and the file's own whole review still passes
    // without naming the rule — that is the file's choice, not the gate's.
    assert!(s.execute("design.assert", &json!({"scope": "page", "rules": &named, "allowSkipped": true})).is_ok());
    assert!(s.execute("design.assert", &json!({"scope": "page"})).is_ok());
    // The same through the preset: `layout.no-auto-layout` is Strict-only.
    let strict_only = json!(["layout.no-auto-layout"]);
    let err = s.execute("design.assert", &json!({"scope": "page", "rules": &strict_only})).unwrap_err().to_string();
    assert!(err.contains("the file's settings skip layout.no-auto-layout"), "{err}");
    assert!(s.execute("design.assert", &json!({"scope": "page", "rules": &strict_only, "preset": "strict"})).is_ok());
    // The allowance never waives unchecked evidence: on a scope whose measured checks were
    // capped, `allowSkipped` still fails on the cap.
    for i in 0..2_001 {
        ex(
            &mut s,
            "text.create",
            json!({"text": "Overflowing line of interface copy", "name": &format!("Box {i}"), "x": 0.0, "y": 0.0,
                   "width": 60, "props": {"textAutoResize": "none"}}),
        );
    }
    let both = json!(["layout.clipped", "layout.text-overflow"]);
    let err = s.execute("design.assert", &json!({"scope": "page", "rules": &both, "allowSkipped": true})).unwrap_err().to_string();
    assert!(err.contains("did not measure all of layout.text-overflow"), "{err}");
}

#[test]
fn assert_refuses_an_explicit_empty_selection() {
    let mut s = Session::new();
    let f = id(&ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 10, "height": 10})));
    s.set_selection(vec![]);
    // With nothing selected, an explicit `selection` scope checks nothing: refused, while the
    // implicit default (no scope) still falls back to the page and an explicit empty `ids`
    // stays refused too.
    for p in [json!({"scope": "selection"}), json!({"scope": "selection", "ids": []}), json!({"ids": []})] {
        let err = s.execute("design.assert", &p).unwrap_err().to_string();
        assert!(err.contains("nothing is selected") || err.contains("`ids`"), "{p}: {err}");
    }
    // The layer is there: selecting it audits and gates as usual.
    s.set_selection(vec![f]);
    let r = ex(&mut s, "design.audit", json!({"scope": "selection"}));
    assert_eq!(r["nodes"], 1, "{r}");
    assert!(s.execute("design.assert", &json!({"scope": "selection"})).is_ok());
    // The implicit page default still works with nothing selected.
    s.set_selection(vec![]);
    assert!(s.execute("design.audit", &json!({})).is_ok());
}

#[test]
fn an_empty_rule_filter_is_refused() {
    let mut s = Session::new();
    ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 10, "height": 10}));
    for cmd in ["design.audit", "design.assert", "design.fix"] {
        let err = s.execute(cmd, &json!({"scope": "page", "rules": []})).unwrap_err().to_string();
        assert!(err.contains("`rules`"), "{cmd}: {err}");
    }
    // Naming a rule still works.
    assert!(ex(&mut s, "design.audit", json!({"scope": "page", "rules": ["color.accents"]})).is_object());
}

#[test]
fn hardcoded_values_that_match_variables_are_reported() {
    let mut s = Session::new();
    ex(&mut s, "variable.createCollection", json!({"name": "C"}));
    ex(&mut s, "variable.create", json!({"collection": "C", "name": "red", "type": "color", "value": "#FF0000"}));
    ex(&mut s, "variable.create", json!({"collection": "C", "name": "space", "type": "number", "value": 12}));
    let r = id(&ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 100, "height": 50, "props": {"fill": "#FF0000"}})));
    let f = id(&ex(
        &mut s,
        "node.create",
        json!({"type": "frame", "x": 0, "y": 100, "width": 200, "height": 100, "props": {"layout": "vertical", "gap": 12}}),
    ));
    let only_rules = json!(["token.hardcoded-color", "token.hardcoded-number"]);
    let before = ex(&mut s, "design.audit", json!({"scope": "page", "rules": &only_rules}));
    assert!(has(&before, "token.hardcoded-color"), "{before}");
    assert!(has(&before, "token.hardcoded-number"), "{before}");
    ex(&mut s, "variable.bind", json!({"ids": [r], "field": "fill", "variable": "red"}));
    ex(&mut s, "variable.bind", json!({"ids": [f], "field": "gap", "variable": "space"}));
    let after = ex(&mut s, "design.audit", json!({"scope": "page", "rules": &only_rules}));
    assert!(rules(&after).is_empty(), "{after}");
}

#[test]
fn assert_is_a_ci_gate_on_severity_and_score() {
    let mut s = Session::new();
    let _f = spaced_frame(&mut s);
    // Off-grid spacing is medium: a high gate passes, a medium gate fails.
    assert!(s.execute("design.assert", &json!({"scope": "page", "failOn": "high"})).is_ok());
    let err = s.execute("design.assert", &json!({"scope": "page", "failOn": "medium"})).unwrap_err().to_string();
    assert!(err.contains("spacing.off-grid"), "{err}");
    assert!(s.execute("design.assert", &json!({"scope": "page", "minScore": 100})).is_err());
    assert!(s.execute("design.assert", &json!({"scope": "page", "minScore": "high"})).is_err());
    assert!(s.execute("design.assert", &json!({"scope": "page", "failOn": "loud"})).is_err());
    // A frame on the grid and the scale has nothing to report.
    let mut clean = Session::new();
    ex(
        &mut clean,
        "node.create",
        json!({"type": "frame", "x": 0, "y": 0, "width": 200, "height": 100,
               "props": {"layout": "vertical", "gap": 8, "padding": 8, "cornerRadius": 8}}),
    );
    let ok = ex(&mut clean, "design.assert", json!({"scope": "page", "failOn": "medium"}));
    assert_eq!(ok["ok"], true, "{ok}");
    assert_eq!(ok["score"], 100.0, "{ok}");
}

#[test]
fn fix_junk_is_an_error_not_a_panic() {
    let mut s = Session::new();
    assert!(s.execute("design.fix", &json!({"scope": "everything"})).is_err());
    assert!(s.execute("design.fix", &json!({"rules": ["no.such.rule"]})).is_err());
    assert!(s.execute("design.fix", &json!({})).is_ok());
}

#[test]
fn a_fixed_frame_that_clips_children_is_reported() {
    let mut s = Session::new();
    let f = id(&ex(
        &mut s,
        "node.create",
        json!({"type": "frame", "name": "Card", "x": 0, "y": 0, "width": 200, "height": 40,
               "props": {"layout": "vertical", "gap": 8, "padding": 8, "fill": "#FFFFFF"}}),
    ));
    ex(&mut s, "text.create", json!({"text": "Row one", "parent": f}));
    ex(&mut s, "text.create", json!({"text": "Row two", "parent": f}));
    let only = json!(["layout.clipped"]);
    let r = ex(&mut s, "design.audit", json!({"scope": "page", "rules": &only}));
    assert!(has(&r, "layout.clipped"), "{r}");
    let finding = r["findings"].as_array().unwrap().iter().find(|f| f["rule"] == "layout.clipped").unwrap();
    assert_eq!(finding["fixable"], false, "{r}");
    assert_eq!(finding["suggestion"]["sizingV"], "hug", "{r}");
    // A frame that hugs grows with its rows, so it cannot clip.
    ex(&mut s, "node.set", json!({"id": f, "props": {"sizingV": "hug"}}));
    let after = ex(&mut s, "design.audit", json!({"scope": "page", "rules": &only}));
    assert!(rules(&after).is_empty(), "{after}");
}

#[test]
fn a_plain_clipping_frame_is_not_a_layout_finding() {
    let mut s = Session::new();
    let f = id(&ex(
        &mut s,
        "node.create",
        json!({"type": "frame", "name": "Crop", "x": 0, "y": 0, "width": 200, "height": 40,
               "props": {"fill": "#FFFFFF"}}),
    ));
    // A manual frame clipping its artwork is a crop, not a layout mistake: `sizingV` cannot fix it.
    ex(&mut s, "node.create", json!({"type": "rectangle", "parent": f, "x": 0, "y": 30, "width": 200, "height": 40}));
    let only = json!(["layout.clipped"]);
    let r = ex(&mut s, "design.audit", json!({"scope": "page", "rules": &only}));
    assert!(rules(&r).is_empty(), "clipping a manual frame is intentional: {r}");
}

#[test]
fn an_auto_layout_frame_hugs_the_axes_no_size_names() {
    let mut s = Session::new();
    let f = id(&ex(
        &mut s,
        "node.create",
        json!({"type": "frame", "name": "Card", "x": 0, "y": 0, "props": {"layout": "vertical", "gap": 8, "padding": 8}}),
    ));
    ex(&mut s, "text.create", json!({"text": "Row one", "parent": f}));
    ex(&mut s, "text.create", json!({"text": "Row two", "parent": f}));
    let n = s.doc().unwrap().node(f).unwrap();
    assert_eq!(n.child_layout.sizing_h, Sizing::Hug);
    assert_eq!(n.child_layout.sizing_v, Sizing::Hug);
    assert!(n.height > 40.0 && n.height < 90.0, "hug height fits the rows, got {}", n.height);
    // An explicit width stays fixed; the unnamed height hugs.
    let g = id(&ex(
        &mut s,
        "node.create",
        json!({"type": "frame", "name": "Bar", "x": 300, "y": 0, "width": 320, "props": {"layout": "vertical", "gap": 8}}),
    ));
    let n = s.doc().unwrap().node(g).unwrap();
    assert_eq!(n.child_layout.sizing_h, Sizing::Fixed);
    assert_eq!(n.child_layout.sizing_v, Sizing::Hug);
    // No auto layout: the 100×100 defaults stay.
    let p = id(&ex(&mut s, "node.create", json!({"type": "frame", "name": "Plain", "x": 700, "y": 0})));
    let n = s.doc().unwrap().node(p).unwrap();
    assert_eq!(n.child_layout.sizing_h, Sizing::Fixed);
    assert_eq!(n.width, 100.0);
    // A size in props is explicit too: it keeps that axis fixed and the other one hugs.
    let q = id(&ex(
        &mut s,
        "node.create",
        json!({"type": "frame", "name": "Props height", "x": 1000, "y": 0,
               "props": {"layout": "vertical", "height": 300}}),
    ));
    let n = s.doc().unwrap().node(q).unwrap();
    assert_eq!(n.height, 300.0);
    assert_eq!(n.child_layout.sizing_v, Sizing::Fixed);
    assert_eq!(n.child_layout.sizing_h, Sizing::Hug);
    let r = id(&ex(
        &mut s,
        "node.create",
        json!({"type": "frame", "name": "Props width", "x": 1000, "y": 400,
               "props": {"layout": "vertical", "w": 320}}),
    ));
    let n = s.doc().unwrap().node(r).unwrap();
    assert_eq!(n.width, 320.0);
    assert_eq!(n.child_layout.sizing_h, Sizing::Fixed);
    assert_eq!(n.child_layout.sizing_v, Sizing::Hug);
}

#[test]
fn an_icons_stroke_is_not_a_border() {
    let mut s = Session::new();
    ex(
        &mut s,
        "node.create",
        json!({"type": "vector", "name": "Chevron", "x": 0, "y": 0, "points": [[0, 0], [8, 8], [0, 16]],
               "props": {"stroke": "#6B7280", "strokeWeight": 1.5, "fills": []}}),
    );
    let only = json!(["color.border-opacity"]);
    let r = ex(&mut s, "design.audit", json!({"scope": "page", "rules": &only}));
    assert!(rules(&r).is_empty(), "an icon's stroke is its drawing, not a border: {r}");
    ex(
        &mut s,
        "node.create",
        json!({"type": "rectangle", "name": "Panel", "x": 100, "y": 0, "width": 48, "height": 48,
               "props": {"fills": [], "stroke": "#6B7280", "strokeWeight": 1.5}}),
    );
    let r = ex(&mut s, "design.audit", json!({"scope": "page", "rules": &only}));
    assert!(has(&r, "color.border-opacity"), "{r}");
}

#[test]
fn a_bad_parent_error_names_the_node() {
    let mut s = Session::new();
    let t = id(&ex(&mut s, "text.create", json!({"text": "Label", "x": 0, "y": 0})));
    let err = s.execute("node.create", &json!({"type": "rectangle", "parent": t, "x": 0, "y": 0})).unwrap_err().to_string();
    assert!(err.contains("TEXT \"Label\""), "{err}");
    assert!(err.contains("can't contain"), "{err}");
}

fn finding<'a>(report: &'a Value, rule: &str) -> &'a Value {
    report["findings"].as_array().unwrap().iter().find(|f| f["rule"] == rule).unwrap_or_else(|| panic!("{rule} missing from {report}"))
}

/// Text past the page edge and two texts on top of each other, in a frame without auto layout
/// (#3954), are found by the default preset.
#[test]
fn reports_text_outside_its_frame_and_overlapping_text() {
    figcraft_text::scan_system_fonts();
    let mut s = Session::new();
    let page = id(&ex(&mut s, "node.create", json!({"type": "frame", "name": "Page", "width": 400, "height": 300, "props": {"fill": "#ffffff"}})));
    let text = |s: &mut Session, x: f64, y: f64, width: f64, words: &str| {
        let props = json!({"fontSize": 30, "fill": "#111111", "textAutoResize": "none"});
        let p = json!({"type": "text", "parent": page, "x": x, "y": y, "width": width, "height": 36, "text": words, "props": props});
        id(&ex(s, "node.create", p))
    };
    let long = text(&mut s, 300.0, 200.0, 450.0, "Runs out of the page on the right");
    let top = text(&mut s, 290.0, 210.0, 85.0, "on top");
    let r = ex(&mut s, "design.audit", json!({"scope": "page"}));
    assert_eq!(r["preset"], "recommended", "{r}");
    let outside = finding(&r, "layout.text-outside");
    assert_eq!(rule_nodes(&r, "layout.text-outside"), vec![long.0], "{r}");
    assert_eq!(outside["details"]["frame"], page.0, "{r}");
    assert!(outside["details"]["sides"]["right"].as_f64().is_some_and(|d| d > 0.0), "{r}");
    assert!(outside["details"]["sides"].get("left").is_none(), "{r}");
    let overlap = finding(&r, "layout.text-overlap");
    assert_eq!(rule_nodes(&r, "layout.text-overlap"), vec![top.0], "{r}");
    assert_eq!(overlap["details"]["other"], long.0, "{r}");
    assert!(overlap["details"]["width"].as_f64().is_some_and(|w| w > 0.0), "{r}");
    assert!(overlap["details"]["height"].as_f64().is_some_and(|h| h > 0.0), "{r}");
}

#[test]
fn touching_hidden_and_separate_texts_are_not_overlaps() {
    let mut s = Session::new();
    let page = id(&ex(&mut s, "node.create", json!({"type": "frame", "width": 400, "height": 300})));
    let text = |s: &mut Session, parent: NodeId, x: f64, y: f64| {
        let p = json!({"type": "text", "parent": parent, "x": x, "y": y, "width": 100, "height": 20, "text": "Label",
                       "props": {"textAutoResize": "none"}});
        id(&ex(s, "node.create", p))
    };
    text(&mut s, page, 10.0, 10.0);
    // Directly below, edge to edge; and flush with the frame's right edge.
    text(&mut s, page, 10.0, 30.0);
    text(&mut s, page, 300.0, 10.0);
    let hidden = text(&mut s, page, 12.0, 12.0);
    ex(&mut s, "node.set", json!({"id": hidden, "props": {"visible": false}}));
    // Two top-level frames that overlap on the canvas, each with a text where the other's is.
    for x in [500.0, 520.0] {
        let f = id(&ex(&mut s, "node.create", json!({"type": "frame", "x": x, "y": 0, "width": 200, "height": 100})));
        text(&mut s, f, 30.0 - (x - 500.0), 10.0);
    }
    let r = ex(&mut s, "design.audit", json!({"scope": "page", "rules": ["layout.text-overlap", "layout.text-outside"]}));
    assert!(rules(&r).is_empty(), "{r}");
}

/// What counts is where the lines are drawn, not the box: empty box space neither overlaps nor
/// leaves the frame, and lines that wrap below a fixed box do.
#[test]
fn text_placement_measures_the_drawn_lines() {
    // Measure with system fonts when the optional craft-fonts checkout is absent.
    figcraft_text::scan_system_fonts();
    let mut s = Session::new();
    let page = id(&ex(&mut s, "node.create", json!({"type": "frame", "width": 400, "height": 100})));
    let text = |s: &mut Session, x: f64, y: f64, width: f64, words: &str| {
        let p = json!({"type": "text", "parent": page, "x": x, "y": y, "width": width, "height": 20, "text": words,
                       "props": {"fontSize": 12, "textAutoResize": "none"}});
        id(&ex(s, "node.create", p))
    };
    // Short left-aligned labels in wide boxes that overlap each other and pass the right edge.
    text(&mut s, 0.0, 10.0, 300.0, "Hi");
    text(&mut s, 150.0, 10.0, 300.0, "Yo");
    let only = json!(["layout.text-overlap", "layout.text-outside"]);
    let r = ex(&mut s, "design.audit", json!({"scope": "page", "rules": &only}));
    assert!(rules(&r).is_empty(), "{r}");
    // A narrow box near the bottom whose text wraps onto lines below it.
    let wraps = text(&mut s, 10.0, 70.0, 60.0, "Several words that wrap onto many lines");
    let r = ex(&mut s, "design.audit", json!({"scope": "page", "rules": &only}));
    assert_eq!(rule_nodes(&r, "layout.text-outside"), vec![wraps.0], "{r}");
    let sides = &finding(&r, "layout.text-outside")["details"]["sides"];
    assert!(sides["bottom"].as_f64().is_some_and(|d| d > 0.0) && sides.get("right").is_none(), "{r}");
}

/// A rotated frame keeps its own sides: text past its right edge is reported on the right.
#[test]
fn text_outside_a_rotated_frame_names_the_frame_side() {
    figcraft_text::scan_system_fonts();
    let mut s = Session::new();
    let frame = id(&ex(&mut s, "node.create", json!({"type": "frame", "width": 200, "height": 100})));
    let p = json!({"type": "text", "parent": frame, "x": 150, "y": 10, "width": 200, "height": 40, "text": "Wide label",
                   "props": {"fontSize": 30, "textAutoResize": "none"}});
    let t = id(&ex(&mut s, "node.create", p));
    ex(&mut s, "node.set", json!({"id": frame, "props": {"rotation": 90}}));
    let r = ex(&mut s, "design.audit", json!({"scope": "page", "rules": ["layout.text-outside"]}));
    assert_eq!(rule_nodes(&r, "layout.text-outside"), vec![t.0], "{r}");
    let sides = finding(&r, "layout.text-outside")["details"]["sides"].as_object().unwrap().keys().cloned().collect::<Vec<_>>();
    assert_eq!(sides, ["right"], "{r}");
}

/// Loose labels on the canvas are compared with each other.
#[test]
fn overlapping_canvas_labels_are_reported() {
    figcraft_text::scan_system_fonts();
    let mut s = Session::new();
    let below = id(&ex(&mut s, "text.create", json!({"text": "First label", "x": 0, "y": 0})));
    let above = id(&ex(&mut s, "text.create", json!({"text": "Second label", "x": 4, "y": 4})));
    let r = ex(&mut s, "design.audit", json!({"scope": "page", "rules": ["layout.text-overlap"]}));
    assert_eq!(rule_nodes(&r, "layout.text-overlap"), vec![above.0], "{r}");
    assert_eq!(finding(&r, "layout.text-overlap")["details"]["other"], below.0, "{r}");
}

/// A pile of stacked text gives a bounded report that says the comparison stopped, and a run
/// filtered to another rule does not compare at all.
#[test]
fn stacked_text_gives_a_bounded_overlap_report() {
    figcraft_text::scan_system_fonts();
    let mut s = Session::new();
    for _ in 0..40 {
        ex(&mut s, "text.create", json!({"text": "Stacked", "x": 0, "y": 0}));
    }
    let r = ex(&mut s, "design.audit", json!({"scope": "page", "rules": ["layout.text-overlap"]}));
    let found = rule_nodes(&r, "layout.text-overlap").len();
    assert!(found > 0 && found < 40 * 39 / 2, "{found}");
    let unchecked = r["unchecked"].as_array().unwrap();
    assert!(unchecked.iter().any(|u| u["rule"] == "layout.text-overlap" && u["reason"] == "measure-cap"), "{r}");
    let other = ex(&mut s, "design.audit", json!({"scope": "page", "rules": ["type.too-small"]}));
    assert!(other["unchecked"].as_array().unwrap().is_empty(), "{other}");
}

/// A script leaves its last layer selected; an audit without a scope then says it checked only that.
#[test]
fn a_selection_audit_says_it_did_not_check_the_page() {
    let mut s = Session::new();
    let t = id(&ex(&mut s, "text.create", json!({"text": "Label", "x": 0, "y": 0})));
    s.set_selection(vec![t]);
    let r = ex(&mut s, "design.audit", json!({}));
    assert_eq!(r["scope"], "selection", "{r}");
    assert!(r["note"].as_str().is_some_and(|n| n.contains("page")), "{r}");
    let page = ex(&mut s, "design.audit", json!({"scope": "page"}));
    assert!(page.get("note").is_none(), "{page}");
}

/// A small text at `x, y` in `parent`, for the overlap checks.
fn label_at(s: &mut Session, parent: NodeId, x: f64, y: f64, words: &str) -> NodeId {
    let p = json!({"type": "text", "parent": parent, "x": x, "y": y, "text": words, "props": {"fontSize": 12}});
    id(&ex(s, "node.create", p))
}

fn overlaps(s: &mut Session) -> Vec<u64> {
    rule_nodes(&ex(s, "design.audit", json!({"scope": "page", "rules": ["layout.text-overlap"]})), "layout.text-overlap")
}

/// Lines are compared one by one: a label in the blank beside a heading's short second line is
/// clear of it, and moved onto that line it is not.
#[test]
fn a_label_beside_a_shorter_line_does_not_overlap() {
    figcraft_text::scan_system_fonts();
    let mut s = Session::new();
    let page = id(&ex(&mut s, "node.create", json!({"type": "frame", "width": 600, "height": 200})));
    let p = json!({"type": "text", "parent": page, "x": 0, "y": 0, "text": "A much wider first line of heading\nOk", "props": {"fontSize": 20}});
    id(&ex(&mut s, "node.create", p));
    let label = label_at(&mut s, page, 150.0, 32.0, "Note");
    assert!(overlaps(&mut s).is_empty());
    ex(&mut s, "node.set", json!({"id": label, "props": {"x": 2}}));
    assert_eq!(overlaps(&mut s), vec![label.0]);
}

/// Labels keep their own shape when their frame turns: rows that are apart stay apart.
#[test]
fn separated_labels_rotated_together_do_not_overlap() {
    figcraft_text::scan_system_fonts();
    let mut s = Session::new();
    let frame = id(&ex(&mut s, "node.create", json!({"type": "frame", "width": 300, "height": 300})));
    label_at(&mut s, frame, 100.0, 100.0, "A longer row label");
    let second = label_at(&mut s, frame, 100.0, 130.0, "A longer row label");
    ex(&mut s, "node.set", json!({"id": frame, "props": {"rotation": 45}}));
    assert!(overlaps(&mut s).is_empty());
    ex(&mut s, "node.set", json!({"id": second, "props": {"y": 106}}));
    assert_eq!(overlaps(&mut s), vec![second.0]);
}

/// A clipping frame cuts text to its outline, rounded corners included: labels in the cut-off
/// corner of a round frame do not show, so they do not collide; inside it they do.
#[test]
fn labels_clipped_away_by_a_round_frame_do_not_overlap() {
    figcraft_text::scan_system_fonts();
    let mut s = Session::new();
    let p = json!({"type": "frame", "width": 200, "height": 200, "props": {"cornerRadius": 100, "clipsContent": true}});
    let frame = id(&ex(&mut s, "node.create", p));
    let under = label_at(&mut s, frame, 0.0, 0.0, "ab");
    let over = label_at(&mut s, frame, 2.0, 2.0, "ab");
    assert!(overlaps(&mut s).is_empty());
    for (t, x) in [(under, 90.0), (over, 92.0)] {
        ex(&mut s, "node.set", json!({"id": t, "props": {"x": x, "y": x}}));
    }
    assert_eq!(overlaps(&mut s), vec![over.0]);
}

/// Text that does not render is not checked: inside a section that hides its contents, or beneath
/// a hidden frame even when the audit starts below it.
#[test]
fn text_hidden_by_an_ancestor_is_not_placed() {
    figcraft_text::scan_system_fonts();
    let mut s = Session::new();
    let section = id(&ex(&mut s, "node.create", json!({"type": "section", "width": 300, "height": 300})));
    label_at(&mut s, section, 10.0, 10.0, "Stacked");
    label_at(&mut s, section, 12.0, 12.0, "Stacked");
    assert_eq!(overlaps(&mut s).len(), 1, "the stack is found while the section shows it");
    ex(&mut s, "node.set", json!({"id": section, "props": {"sectionContentsHidden": true}}));
    assert!(overlaps(&mut s).is_empty());

    let frame = id(&ex(&mut s, "node.create", json!({"type": "frame", "x": 400, "width": 100, "height": 100})));
    let a = label_at(&mut s, frame, 10.0, 10.0, "Stacked");
    let b = label_at(&mut s, frame, 12.0, 90.0, "Runs out");
    ex(&mut s, "node.set", json!({"id": frame, "props": {"visible": false}}));
    let r = ex(&mut s, "design.audit", json!({"ids": [a, b], "rules": ["layout.text-overlap", "layout.text-outside"]}));
    assert!(rules(&r).is_empty(), "{r}");
}

/// A fix over a scope whose overlap comparison was capped says its tallies are partial.
#[test]
fn fix_tallies_name_the_capped_rules() {
    figcraft_text::scan_system_fonts();
    let mut s = Session::new();
    for _ in 0..40 {
        ex(&mut s, "text.create", json!({"text": "Stacked", "x": 0, "y": 0}));
    }
    let r = ex(&mut s, "design.fix", json!({"scope": "page", "dryRun": true}));
    for tally in ["before", "after"] {
        let unchecked = r[tally]["unchecked"].as_array().unwrap();
        assert!(unchecked.iter().any(|u| u["rule"] == "layout.text-overlap" && u["reason"] == "measure-cap"), "{r}");
    }
}

/// The glyphs count, not the line's leading: small labels with tall line heights are clear of
/// each other until their letters meet.
#[test]
fn tall_line_heights_do_not_make_labels_overlap() {
    figcraft_text::scan_system_fonts();
    let mut s = Session::new();
    let page = id(&ex(&mut s, "node.create", json!({"type": "frame", "width": 300, "height": 300})));
    let label = |s: &mut Session, y: f64| {
        let p = json!({"type": "text", "parent": page, "x": 10, "y": y, "text": "Label", "props": {"fontSize": 12, "lineHeight": 80}});
        id(&ex(s, "node.create", p))
    };
    label(&mut s, 10.0);
    let lower = label(&mut s, 50.0);
    assert!(overlaps(&mut s).is_empty());
    ex(&mut s, "node.set", json!({"id": lower, "props": {"y": 14}}));
    assert_eq!(overlaps(&mut s), vec![lower.0]);
}

/// Text along a path is measured where its glyphs sit on the path, not by the path's flat box.
#[test]
fn text_on_a_path_is_measured_by_its_glyphs() {
    figcraft_text::scan_system_fonts();
    let mut s = Session::new();
    let page = id(&ex(&mut s, "node.create", json!({"type": "frame", "width": 300, "height": 100})));
    let t = label_at(&mut s, page, 0.0, 0.0, "Along the line");
    let v = id(&ex(&mut s, "vector.create", json!({"path": "M0 0 L200 0", "x": 10, "y": 4, "parent": page})));
    ex(&mut s, "text.onPath", json!({"ids": [t, v]}));
    let r = ex(&mut s, "design.audit", json!({"scope": "page", "rules": ["layout.text-outside"]}));
    assert_eq!(rule_nodes(&r, "layout.text-outside"), vec![t.0], "the letters rise above the frame: {r}");
    assert!(finding(&r, "layout.text-outside")["details"]["sides"].get("top").is_some(), "{r}");
    // A label far below the letters is clear; one across them overlaps.
    let other = label_at(&mut s, page, 10.0, 60.0, "Along the line");
    assert!(overlaps(&mut s).is_empty());
    ex(&mut s, "node.set", json!({"id": other, "props": {"y": -6}}));
    assert_eq!(overlaps(&mut s), vec![other.0]);
}

/// A text mask that does not show itself is no visible label.
#[test]
fn a_hidden_text_mask_is_not_a_label() {
    figcraft_text::scan_system_fonts();
    let mut s = Session::new();
    let page = id(&ex(&mut s, "node.create", json!({"type": "frame", "width": 300, "height": 300})));
    let mask = label_at(&mut s, page, 10.0, 10.0, "Stacked");
    label_at(&mut s, page, 12.0, 12.0, "Stacked");
    assert_eq!(overlaps(&mut s).len(), 1);
    ex(&mut s, "node.set", json!({"id": mask, "props": {"isMask": true, "showMask": false}}));
    assert!(overlaps(&mut s).is_empty());
    ex(&mut s, "node.set", json!({"id": mask, "props": {"showMask": true}}));
    assert_eq!(overlaps(&mut s).len(), 1, "a mask that shows itself is drawn");
}

/// Labels masked away by a mask below them do not show, so they do not collide; inside the mask
/// they do.
#[test]
fn labels_outside_their_mask_do_not_overlap() {
    figcraft_text::scan_system_fonts();
    let mut s = Session::new();
    let page = id(&ex(&mut s, "node.create", json!({"type": "frame", "width": 300, "height": 300})));
    let p = json!({"type": "rectangle", "parent": page, "x": 150, "y": 150, "width": 100, "height": 100,
                   "props": {"isMask": true, "maskType": "vector"}});
    id(&ex(&mut s, "node.create", p));
    let under = label_at(&mut s, page, 10.0, 10.0, "Stacked");
    let over = label_at(&mut s, page, 12.0, 12.0, "Stacked");
    assert!(overlaps(&mut s).is_empty());
    for (t, x) in [(under, 160.0), (over, 162.0)] {
        ex(&mut s, "node.set", json!({"id": t, "props": {"x": x, "y": x}}));
    }
    assert_eq!(overlaps(&mut s), vec![over.0]);
}

/// A section does not clip in the renderer, so its `clipsContent` flag does not hide a collision
/// past its edge.
#[test]
fn a_section_clip_flag_does_not_hide_overlaps() {
    figcraft_text::scan_system_fonts();
    let mut s = Session::new();
    let section = id(&ex(&mut s, "node.create", json!({"type": "section", "width": 100, "height": 100})));
    label_at(&mut s, section, 120.0, 10.0, "Stacked");
    label_at(&mut s, section, 122.0, 12.0, "Stacked");
    assert_eq!(overlaps(&mut s).len(), 1);
    ex(&mut s, "node.set", json!({"id": section, "props": {"clipsContent": true}}));
    assert_eq!(overlaps(&mut s).len(), 1);
}

/// The finding goes to the layer painted on top: reversed stacking moves it, the order of the
/// audited ids does not.
#[test]
fn overlap_goes_to_the_layer_painted_on_top() {
    figcraft_text::scan_system_fonts();
    let mut s = Session::new();
    // Reversed stacking is an auto layout setting: a negative gap makes the row's labels overlap.
    let p = json!({"type": "frame", "width": 300, "height": 300, "props": {"layout": "horizontal", "gap": -30}});
    let frame = id(&ex(&mut s, "node.create", p));
    let first = label_at(&mut s, frame, 0.0, 0.0, "Stacked");
    let second = label_at(&mut s, frame, 0.0, 0.0, "Stacked");
    let primary = |s: &mut Session, ids: Value| {
        let r = ex(s, "design.audit", json!({"ids": ids, "rules": ["layout.text-overlap"]}));
        (rule_nodes(&r, "layout.text-overlap"), finding(&r, "layout.text-overlap")["details"]["other"].clone())
    };
    assert_eq!(primary(&mut s, json!([first, second])), (vec![second.0], json!(first.0)));
    assert_eq!(primary(&mut s, json!([second, first])), (vec![second.0], json!(first.0)));
    ex(&mut s, "node.set", json!({"id": frame, "props": {"reverseZ": true}}));
    assert_eq!(primary(&mut s, json!([first, second])), (vec![first.0], json!(second.0)));
}

/// An alpha mask shows only where it paints with some alpha, a luminance mask only where it is
/// bright: stacked labels under a clear or a black mask do not show, so they do not collide.
#[test]
fn labels_under_a_clear_or_black_mask_do_not_overlap() {
    figcraft_text::scan_system_fonts();
    let mut s = Session::new();
    let page = id(&ex(&mut s, "node.create", json!({"type": "frame", "width": 300, "height": 300})));
    let p = json!({"type": "rectangle", "parent": page, "width": 300, "height": 300, "props": {"isMask": true, "fill": "#00000000"}});
    let mask = id(&ex(&mut s, "node.create", p));
    label_at(&mut s, page, 10.0, 10.0, "Stacked");
    label_at(&mut s, page, 12.0, 12.0, "Stacked");
    assert!(overlaps(&mut s).is_empty(), "a clear alpha mask shows nothing");
    ex(&mut s, "node.set", json!({"id": mask, "props": {"fill": "#000000"}}));
    assert_eq!(overlaps(&mut s).len(), 1, "an opaque alpha mask shows the labels");
    ex(&mut s, "node.set", json!({"id": mask, "props": {"maskType": "luminance"}}));
    assert!(overlaps(&mut s).is_empty(), "a black luminance mask shows nothing");
    ex(&mut s, "node.set", json!({"id": mask, "props": {"fill": "#ffffff"}}));
    assert_eq!(overlaps(&mut s).len(), 1, "a white luminance mask shows the labels");
}

/// Glyphs count one by one: a label in the wide gap between two words is clear of them, and
/// moved onto a word it is not.
#[test]
fn a_label_in_a_word_gap_does_not_overlap() {
    figcraft_text::scan_system_fonts();
    let mut s = Session::new();
    let page = id(&ex(&mut s, "node.create", json!({"type": "frame", "width": 600, "height": 200})));
    let p = json!({"type": "text", "parent": page, "x": 0, "y": 0, "text": format!("Left{}Right", " ".repeat(40)), "props": {"fontSize": 20}});
    id(&ex(&mut s, "node.create", p));
    let label = label_at(&mut s, page, 90.0, 4.0, "ab");
    assert!(overlaps(&mut s).is_empty());
    ex(&mut s, "node.set", json!({"id": label, "props": {"x": 4}}));
    assert_eq!(overlaps(&mut s), vec![label.0]);
}

/// Text with no paint draws nothing: with its only fill turned off it collides with nothing.
#[test]
fn text_without_visible_paint_does_not_overlap() {
    figcraft_text::scan_system_fonts();
    let mut s = Session::new();
    let page = id(&ex(&mut s, "node.create", json!({"type": "frame", "width": 300, "height": 300})));
    label_at(&mut s, page, 10.0, 10.0, "Stacked");
    let over = label_at(&mut s, page, 12.0, 12.0, "Stacked");
    assert_eq!(overlaps(&mut s).len(), 1);
    ex(&mut s, "node.set", json!({"id": over, "fills": [{"type": "solid", "color": "#111111", "visible": false}]}));
    assert!(overlaps(&mut s).is_empty());
    ex(&mut s, "node.set", json!({"id": over, "fills": [{"type": "solid", "color": "#111111", "visible": true}]}));
    assert_eq!(overlaps(&mut s), vec![over.0]);
}

/// An instance's text is measured where the instance draws it: an override that makes its labels
/// collide is found there, while the main component stays clean.
#[test]
fn an_instance_text_override_that_collides_is_found() {
    figcraft_text::scan_system_fonts();
    let mut s = Session::new();
    let card = id(&ex(&mut s, "node.create", json!({"type": "frame", "width": 300, "height": 60})));
    label_at(&mut s, card, 10.0, 10.0, "Ok");
    label_at(&mut s, card, 80.0, 10.0, "Cancel");
    let main = id(&ex(&mut s, "component.create", json!({"ids": [card]})));
    let inst = id(&ex(&mut s, "instance.create", json!({"component": main, "x": 0, "y": 200})));
    assert!(overlaps(&mut s).is_empty());
    let first = s.doc().unwrap().node(inst).unwrap().children[0];
    ex(&mut s, "text.set", json!({"id": first, "characters": "A much longer label than the button"}));
    let found = overlaps(&mut s);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(s.doc().unwrap().node(NodeId(found[0])).unwrap().parent == Some(inst), "the instance's label, not the main's");
}

/// A mask shows what its paint covers: a stroke-only alpha mask its band, not its empty middle,
/// and a luminance mask not where black is painted over its white.
#[test]
fn labels_where_a_mask_paints_nothing_do_not_overlap() {
    figcraft_text::scan_system_fonts();
    let stroke_only = json!({"isMask": true, "fills": [], "stroke": "#000000", "strokeWeight": 40, "strokeAlign": "inside"});
    let black_over_white = json!({"isMask": true, "maskType": "luminance", "fill": "#ffffff"});
    for (kind, props, black_middle) in [("rectangle", stroke_only, false), ("frame", black_over_white, true)] {
        let mut s = Session::new();
        let page = id(&ex(&mut s, "node.create", json!({"type": "frame", "width": 300, "height": 300})));
        let mask = id(&ex(&mut s, "node.create", json!({"type": kind, "parent": page, "width": 300, "height": 300, "props": props})));
        if black_middle {
            let p = json!({"type": "rectangle", "parent": mask, "x": 100, "y": 100, "width": 100, "height": 100, "props": {"fill": "#000000"}});
            ex(&mut s, "node.create", p);
        }
        // Stacked in the middle, where the mask paints nothing (or black), then on its painted edge.
        let under = label_at(&mut s, page, 140.0, 140.0, "ab");
        let over = label_at(&mut s, page, 142.0, 142.0, "ab");
        assert!(overlaps(&mut s).is_empty(), "{kind}: the middle shows nothing");
        for (t, x) in [(under, 10.0), (over, 12.0)] {
            ex(&mut s, "node.set", json!({"id": t, "props": {"x": x, "y": x}}));
        }
        assert_eq!(overlaps(&mut s), vec![over.0], "{kind}: the painted edge shows the labels");
    }
}

/// The text placement walk inside an instance stops at the node limit and leaves the placement
/// rules unchecked, without stopping the rest of the audit or a repair of other layers; a run
/// without the placement rules does not walk it at all.
#[test]
fn an_instance_walk_keeps_to_the_node_limit() {
    let mut s = Session::new();
    let card = id(&ex(&mut s, "node.create", json!({"type": "frame", "width": 300, "height": 60})));
    for _ in 0..1_001 {
        ex(&mut s, "node.create", json!({"type": "rectangle", "parent": card, "width": 4, "height": 4}));
    }
    let main = id(&ex(&mut s, "component.create", json!({"ids": [card]})));
    let inst = id(&ex(&mut s, "instance.create", json!({"component": main, "x": 0, "y": 200})));
    let r = ex(&mut s, "design.audit", json!({"ids": [inst], "limit": 1_000, "rules": ["layout.text-overlap"]}));
    assert_eq!(r["truncated"], false, "{r}");
    assert!(r["unchecked"].as_array().unwrap().iter().any(|u| u["rule"] == "layout.text-overlap" && u["reason"] == "measure-cap"), "{r}");
    let r = ex(&mut s, "design.audit", json!({"ids": [inst], "limit": 1_000, "rules": ["type.too-small"]}));
    assert_eq!((r["truncated"].clone(), r["nodes"].clone()), (json!(false), json!(1)), "{r}");

    let p = json!({"type": "frame", "x": 400, "width": 100, "height": 100, "props": {"layout": "vertical", "gap": 13}});
    let row = id(&ex(&mut s, "node.create", p));
    let r = ex(&mut s, "design.fix", json!({"ids": [inst, row], "limit": 1_000, "rules": ["spacing.off-grid"]}));
    assert_eq!((r["truncated"].clone(), r["changed"].clone()), (json!(false), json!(1)), "{r}");
    assert_ne!(s.doc().unwrap().node(row).unwrap().layout.as_ref().unwrap().gap, 13.0, "the frame was repaired");
}

/// An alpha mask shows where it draws with some alpha: stacked labels under the clear half of a
/// gradient do not collide, under its painted half they do.
#[test]
fn labels_under_the_clear_part_of_a_gradient_mask_do_not_overlap() {
    figcraft_text::scan_system_fonts();
    let mut s = Session::new();
    let page = id(&ex(&mut s, "node.create", json!({"type": "frame", "width": 300, "height": 300})));
    let mask = id(&ex(&mut s, "node.create", json!({"type": "rectangle", "parent": page, "width": 300, "height": 300, "props": {"isMask": true}})));
    let stops = json!([{"position": 0, "color": "#000000"}, {"position": 0.4, "color": "#000000"},
                       {"position": 0.5, "color": "#00000000"}, {"position": 1, "color": "#00000000"}]);
    ex(&mut s, "node.set", json!({"id": mask, "fills": [{"type": "gradient", "kind": "linear", "stops": stops, "from": [0, 0.5], "to": [1, 0.5]}]}));
    let under = label_at(&mut s, page, 200.0, 140.0, "ab");
    let over = label_at(&mut s, page, 202.0, 142.0, "ab");
    assert!(overlaps(&mut s).is_empty(), "the clear half shows nothing");
    for (t, x) in [(under, 10.0), (over, 12.0)] {
        ex(&mut s, "node.set", json!({"id": t, "props": {"x": x}}));
    }
    assert_eq!(overlaps(&mut s), vec![over.0], "the painted half shows the labels");
}

/// A text mask with only a stroke shows its stroked letters: labels on them collide, beside them
/// they do not show.
#[test]
fn labels_on_a_stroked_text_mask_overlap() {
    figcraft_text::scan_system_fonts();
    let mut s = Session::new();
    let page = id(&ex(&mut s, "node.create", json!({"type": "frame", "width": 600, "height": 400})));
    let p = json!({"type": "text", "parent": page, "x": 0, "y": 0, "text": "I", "props": {"fontSize": 200, "isMask": true, "stroke": "#000000", "strokeWeight": 40}});
    let mask = id(&ex(&mut s, "node.create", p));
    ex(&mut s, "node.set", json!({"id": mask, "fills": []}));
    let (w, h) = s.doc().unwrap().node(mask).map(|n| (n.width, n.height)).unwrap();
    let under = label_at(&mut s, page, w + 100.0, h / 2.0, "ab");
    let over = label_at(&mut s, page, w + 102.0, h / 2.0 + 2.0, "ab");
    assert!(overlaps(&mut s).is_empty(), "beside the letters the mask shows nothing");
    for (t, dx) in [(under, 0.0), (over, 2.0)] {
        ex(&mut s, "node.set", json!({"id": t, "props": {"x": w / 2.0 - 7.0 + dx}}));
    }
    assert_eq!(overlaps(&mut s), vec![over.0], "the stroked letter shows the labels");
}

/// A brush strokes a style's glyphs as one path, its stamps running on from letter to letter: the
/// reported overhang is where the renderer's stroke ends.
#[test]
fn a_brushed_text_stroke_is_measured_as_drawn() {
    figcraft_text::scan_system_fonts();
    let mut s = Session::new();
    let page = id(&ex(&mut s, "node.create", json!({"type": "frame", "width": 300, "height": 100})));
    let t = label_at(&mut s, page, 0.0, 40.0, "Wavy brush");
    let brush = json!({"preset": "dots", "scatter": 4, "seed": 7});
    ex(&mut s, "node.set", json!({"id": t, "fills": [], "props": {"stroke": "#000000", "strokeWeight": 6, "strokeAlign": "center", "brush": brush}}));
    let n = s.doc().unwrap().node(t).unwrap().clone();
    let x = 300.0 - n.width + 4.0;
    ex(&mut s, "node.set", json!({"id": t, "props": {"x": x}}));
    let (areas, _) = figcraft_render::draw::text_stroke_areas(&n).unwrap();
    let drawn = areas.iter().map(|a| figcraft_geom::Shape::bounding_box(&**a).x1).fold(f64::MIN, f64::max) + x - 300.0;
    assert!(drawn > 0.5, "the stroke passes the right edge: {drawn}");
    let r = ex(&mut s, "design.audit", json!({"scope": "page", "rules": ["layout.text-outside"]}));
    let right = finding(&r, "layout.text-outside")["details"]["sides"]["right"].as_f64().unwrap();
    assert!((right - drawn).abs() < 0.01, "reported {right}, drawn {drawn}");
}

/// A text's stroke is part of what it draws: an outside stroke that crosses the frame's edge or
/// meets the next label's stroke is found, though the letters alone fit.
#[test]
fn a_text_stroke_counts_in_its_placement() {
    figcraft_text::scan_system_fonts();
    let mut s = Session::new();
    let page = id(&ex(&mut s, "node.create", json!({"type": "frame", "width": 300, "height": 100})));
    let first = label_at(&mut s, page, 20.0, 40.0, "ab");
    let width = s.doc().unwrap().node(first).unwrap().width;
    let second = label_at(&mut s, page, 20.0 + width + 6.0, 40.0, "ab");
    let edge = label_at(&mut s, page, 300.0 - width - 2.0, 40.0, "ab");
    let only = json!(["layout.text-overlap", "layout.text-outside"]);
    let r = ex(&mut s, "design.audit", json!({"scope": "page", "rules": &only}));
    assert!(rules(&r).is_empty(), "{r}");
    for t in [first, second, edge] {
        ex(&mut s, "node.set", json!({"id": t, "props": {"stroke": "#000000", "strokeWeight": 10, "strokeAlign": "outside"}}));
    }
    let r = ex(&mut s, "design.audit", json!({"scope": "page", "rules": &only}));
    assert_eq!(rule_nodes(&r, "layout.text-outside"), vec![edge.0], "{r}");
    assert!(finding(&r, "layout.text-outside")["details"]["sides"]["right"].as_f64().is_some_and(|d| d > 0.0), "{r}");
    assert_eq!(rule_nodes(&r, "layout.text-overlap"), vec![second.0], "{r}");
}

/// An alpha mask's text runs past its fixed-height box and the renderer draws those lines too:
/// stacked labels over its last line collide, below all of it they show nothing.
#[test]
fn labels_over_the_overflowing_lines_of_a_text_mask_overlap() {
    figcraft_text::scan_system_fonts();
    let mut s = Session::new();
    let page = id(&ex(&mut s, "node.create", json!({"type": "frame", "width": 300, "height": 400})));
    let props = json!({"fontSize": 120, "fill": "#000000", "textAutoResize": "none", "isMask": true});
    let p = json!({"type": "text", "parent": page, "x": 0, "y": 0, "width": 300, "height": 40, "text": "I\nI", "props": props});
    let mask = id(&ex(&mut s, "node.create", p));
    let node = s.doc().unwrap().node(mask).unwrap().clone();
    let (layout, dy) = figcraft_text::layout_node(&node).unwrap();
    let stem = figcraft_geom::Shape::bounding_box(&layout.glyphs.last().unwrap().path()) + figcraft_geom::Vec2::new(0.0, dy);
    assert!(stem.y0 > node.height, "the second line is drawn below the box: {stem:?}");
    // Stacked on the middle of the second line's letter.
    let under = label_at(&mut s, page, stem.center().x - 7.0, stem.center().y, "ab");
    let over = label_at(&mut s, page, stem.center().x - 5.0, stem.center().y + 2.0, "ab");
    assert_eq!(overlaps(&mut s), vec![over.0], "the last line shows the labels");
    for (t, dy) in [(under, 0.0), (over, 2.0)] {
        ex(&mut s, "node.set", json!({"id": t, "props": {"y": stem.y1 + 30.0 + dy}}));
    }
    assert!(overlaps(&mut s).is_empty(), "below the mask nothing shows");
}

/// The stroke round a text mask's overflowing lines shows what it masks too: labels in the stroke
/// below the last line collide, and past the stroke they do not.
#[test]
fn labels_in_the_stroke_below_an_overflowing_text_mask_overlap() {
    figcraft_text::scan_system_fonts();
    let mut s = Session::new();
    let page = id(&ex(&mut s, "node.create", json!({"type": "frame", "width": 300, "height": 800})));
    let props = json!({"fontSize": 120, "fill": "#000000", "textAutoResize": "none", "isMask": true,
                       "stroke": "#000000", "strokeWeight": 120, "strokeAlign": "outside"});
    let p = json!({"type": "text", "parent": page, "x": 0, "y": 0, "width": 300, "height": 40, "text": "I\nI\nI\nI", "props": props});
    let mask = id(&ex(&mut s, "node.create", p));
    let node = s.doc().unwrap().node(mask).unwrap().clone();
    let (layout, dy) = figcraft_text::layout_node(&node).unwrap();
    let stem = figcraft_geom::Shape::bounding_box(&layout.glyphs.last().unwrap().path()) + figcraft_geom::Vec2::new(0.0, dy);
    let paint = figcraft_render::draw::paint_bounds(s.doc().unwrap(), mask).unwrap();
    // In the stroke under the second line's letter, below what the paint bounds take in.
    let y = paint.y1.max(stem.y1) + 8.0;
    assert!(y + 16.0 < stem.y1 + 120.0, "the labels sit in the stroke: {stem:?} {paint:?}");
    let under = label_at(&mut s, page, stem.center().x - 7.0, y, "ab");
    let over = label_at(&mut s, page, stem.center().x - 5.0, y + 2.0, "ab");
    assert_eq!(overlaps(&mut s), vec![over.0], "the stroke shows the labels");
    for (t, dy) in [(under, 0.0), (over, 2.0)] {
        ex(&mut s, "node.set", json!({"id": t, "props": {"y": stem.y1 + 140.0 + dy}}));
    }
    assert!(overlaps(&mut s).is_empty(), "past the stroke nothing shows");
}

/// A repeated group used as a mask strokes every copy of its overflowing text, nested repeats
/// past the copies an audit places included: labels in the stroke below the last copy, past the
/// earlier copies' stroke, collide, and past that stroke they do not.
#[test]
fn labels_in_the_stroke_below_a_repeated_text_mask_overlap() {
    figcraft_text::scan_system_fonts();
    let mut s = Session::new();
    let page = id(&ex(&mut s, "node.create", json!({"type": "frame", "width": 300, "height": 4000})));
    let props =
        json!({"fontSize": 120, "fill": "#000000", "textAutoResize": "none", "stroke": "#000000", "strokeWeight": 120, "strokeAlign": "outside"});
    let p = json!({"type": "text", "parent": page, "x": 0, "y": 0, "width": 300, "height": 40, "text": "I\nI\nI\nI", "props": props});
    let text = id(&ex(&mut s, "node.create", p));
    let inner = id(&ex(&mut s, "object.group", json!({"ids": [text]})));
    // A thousand copies stacked in place, three times over: more than the audit places, each
    // outer copy past where the earlier ones' stroke can reach.
    let gap = -s.doc().unwrap().node(inner).unwrap().height;
    let reach = s.doc().unwrap().node(text).unwrap().outline_reach();
    ex(&mut s, "node.set", json!({"id": inner, "props": {"repeat": {"kind": "vertical", "count": 1000, "offset": gap}}}));
    let group = id(&ex(&mut s, "object.group", json!({"ids": [inner]})));
    ex(&mut s, "node.set", json!({"id": group, "props": {"isMask": true, "repeat": {"kind": "vertical", "count": 3, "offset": reach + 200.0}}}));
    let doc = s.doc().unwrap();
    let node = doc.node(text).unwrap().clone();
    let (layout, dy) = figcraft_text::layout_node(&node).unwrap();
    let stem = figcraft_geom::Shape::bounding_box(&layout.glyphs.last().unwrap().path()) + figcraft_geom::Vec2::new(0.0, dy);
    let mut inner_last = figcraft_geom::Affine::IDENTITY;
    figcraft_doc::each_repeat(doc, doc.node(inner).unwrap(), |t| inner_last = t);
    let mut copies = Vec::new();
    figcraft_doc::each_repeat(doc, doc.node(group).unwrap(), |t| copies.push(t * inner_last));
    assert_eq!(copies.len(), 3, "the renderer draws every outer copy");
    let last = copies[2];
    // The copy before the last one, still among those the audit places.
    let first = figcraft_geom::transform_rect_bbox(copies[1], stem);
    let stem = figcraft_geom::transform_rect_bbox(last, stem);
    // In the stroke under the last copy's last letter, past the stroke of the earlier copies (a
    // group draws no further than its paint bounds, which take in the last copy).
    let y = stem.y1 + 30.0;
    assert!(y > first.y1 + reach, "the labels sit in the last copy's stroke only: {first:?} {stem:?}");
    let under = label_at(&mut s, page, stem.center().x - 7.0, y, "ab");
    let over = label_at(&mut s, page, stem.center().x - 5.0, y + 2.0, "ab");
    assert_eq!(overlaps(&mut s), vec![over.0], "the last copy's stroke shows the labels");
    for (t, dy) in [(under, 0.0), (over, 2.0)] {
        ex(&mut s, "node.set", json!({"id": t, "props": {"y": stem.y1 + 140.0 + dy}}));
    }
    assert!(overlaps(&mut s).is_empty(), "past the stroke nothing shows");
}

/// A boolean group draws its combined shape, not its operands: text that cuts a shape does not
/// collide with a label over the cut, and released from the group it draws and does.
#[test]
fn text_in_a_boolean_group_is_not_placed() {
    figcraft_text::scan_system_fonts();
    let mut s = Session::new();
    let page = id(&ex(&mut s, "node.create", json!({"type": "frame", "width": 300, "height": 100})));
    let rect = id(&ex(
        &mut s,
        "node.create",
        json!({"type": "rectangle", "parent": page, "x": 0, "y": 0, "width": 300, "height": 100, "props": {"fill": "#000000"}}),
    ));
    let text = label_at(&mut s, page, 20.0, 40.0, "abcdefgh");
    let cut = id(&ex(&mut s, "bool.subtract", json!({"ids": [rect, text]})));
    let label = label_at(&mut s, page, 22.0, 42.0, "abcdefgh");
    assert!(overlaps(&mut s).is_empty(), "the subtracted text draws nothing");
    ex(&mut s, "object.ungroup", json!({"ids": [cut]}));
    assert_eq!(overlaps(&mut s), vec![label.0], "released, the text draws under the label");
}

/// Locked layers are looked at only by the placement rules, on a budget of their own: a thousand
/// locked shapes neither stop an audit nor a repair of the layers after them at that limit, and a
/// locked label past its frame is still found.
#[test]
fn locked_layers_do_not_use_up_the_node_limit() {
    figcraft_text::scan_system_fonts();
    let mut s = Session::new();
    let page = s.page().unwrap();
    {
        let doc = s.doc_mut().unwrap();
        for i in 0..999 {
            let id = doc.create(page, NodeKind::Rectangle, &format!("Reference {i}"), 0.0, 0.0, 1.0, 1.0).unwrap();
            doc.get_mut(id).unwrap().locked = true;
        }
    }
    let off_grid = id(&ex(
        &mut s,
        "node.create",
        json!({"type": "frame", "name": "Off grid", "x": 0.0, "y": 0.0, "width": 100.0, "height": 40.0,
               "props": {"layout": "vertical", "gap": 13}}),
    ));
    let frame = id(&ex(&mut s, "node.create", json!({"type": "frame", "x": 200, "width": 100, "height": 60})));
    let label = label_at(&mut s, frame, 70.0, 20.0, "abcdefgh");
    ex(&mut s, "node.set", json!({"id": label, "props": {"locked": true}}));
    let r = ex(&mut s, "design.audit", json!({"scope": "page", "limit": 1_000, "rules": ["spacing.off-grid"]}));
    assert_eq!(r["truncated"], false, "{r}");
    assert_eq!(rule_nodes(&r, "spacing.off-grid"), vec![off_grid.0], "{r}");
    let r = ex(&mut s, "design.audit", json!({"scope": "page", "limit": 1_000, "rules": ["layout.text-outside"]}));
    assert_eq!((&r["truncated"], rule_nodes(&r, "layout.text-outside")), (&json!(false), vec![label.0]), "{r}");
    let r = ex(&mut s, "design.fix", json!({"scope": "page", "limit": 1_000, "rules": ["spacing.off-grid"]}));
    assert_eq!(r["changed"], 1, "{r}");
}

/// A locked layer still draws: locking a label, or its parent, keeps its placement findings,
/// while hiding it clears them.
#[test]
fn locked_text_is_still_placed() {
    figcraft_text::scan_system_fonts();
    let mut s = Session::new();
    let page = id(&ex(&mut s, "node.create", json!({"type": "frame", "width": 100, "height": 60})));
    label_at(&mut s, page, 70.0, 20.0, "abcdefgh");
    let b = label_at(&mut s, page, 72.0, 22.0, "abcdefgh");
    let only = json!(["layout.text-overlap", "layout.text-outside"]);
    let audit = |s: &mut Session| {
        let r = ex(s, "design.audit", json!({"scope": "page", "rules": &only}));
        (rule_nodes(&r, "layout.text-overlap").len(), rule_nodes(&r, "layout.text-outside").len())
    };
    let open = audit(&mut s);
    assert!(open.0 == 1 && open.1 == 2, "{open:?}");
    ex(&mut s, "node.set", json!({"id": b, "props": {"locked": true}}));
    assert_eq!(audit(&mut s), open, "a locked label");
    ex(&mut s, "node.set", json!({"id": b, "props": {"locked": false}}));
    ex(&mut s, "node.set", json!({"id": page, "props": {"locked": true}}));
    assert_eq!(audit(&mut s), open, "a locked parent");
    ex(&mut s, "node.set", json!({"id": b, "props": {"visible": false}}));
    assert_eq!(audit(&mut s), (0, 1), "a hidden label");
}

/// A repeated group draws its text once per copy: a copy that lands on another label collides with
/// it and one that passes the frame's edge runs out of it, though the original fits.
#[test]
fn text_copies_of_a_repeated_group_are_placed_where_drawn() {
    figcraft_text::scan_system_fonts();
    let mut s = Session::new();
    let page = id(&ex(&mut s, "node.create", json!({"type": "frame", "width": 300, "height": 100})));
    let label = label_at(&mut s, page, 10.0, 40.0, "abcdefgh");
    let group = id(&ex(&mut s, "object.group", json!({"ids": [label]})));
    ex(&mut s, "node.set", json!({"ids": [group], "props": {"repeat": {"kind": "horizontal", "count": 2, "offset": 4}}}));
    let width = s.doc().unwrap().node(group).unwrap().width;
    let copy_x = 10.0 + width + 4.0;
    // On the copy's first letters; the frame ends halfway along the copy.
    let other = label_at(&mut s, page, copy_x + 2.0, 42.0, "ab");
    ex(&mut s, "node.set", json!({"id": page, "props": {"width": copy_x + width / 2.0}}));
    let only = json!(["layout.text-overlap", "layout.text-outside"]);
    let r = ex(&mut s, "design.audit", json!({"scope": "page", "rules": &only}));
    assert_eq!(rule_nodes(&r, "layout.text-outside"), vec![label.0], "{r}");
    assert!(finding(&r, "layout.text-outside")["details"]["sides"]["right"].as_f64().is_some_and(|d| d > 0.0), "{r}");
    assert_eq!(rule_nodes(&r, "layout.text-overlap"), vec![other.0], "{r}");
    assert_eq!(finding(&r, "layout.text-overlap")["details"]["other"], label.0, "{r}");
    ex(&mut s, "node.set", json!({"id": page, "props": {"width": 300}}));
    ex(&mut s, "node.set", json!({"id": other, "props": {"x": 10, "y": 70}}));
    let r = ex(&mut s, "design.audit", json!({"scope": "page", "rules": &only}));
    assert!(rules(&r).is_empty(), "{r}");
}

/// A word broken in the middle is named (#3973); soft hyphens, spaces, hyphens and CJK text, which
/// allow the break, give no finding.
#[test]
fn reports_words_broken_in_the_middle() {
    figcraft_text::scan_system_fonts();
    let mut s = Session::new();
    let text = |s: &mut Session, y: f64, words: &str| {
        let props = json!({"fontSize": 24, "textAutoResize": "height"});
        id(&ex(s, "node.create", json!({"type": "text", "x": 0, "y": y, "width": 120, "text": words, "props": props})))
    };
    let broken = text(&mut s, 0.0, "Die Donaudampfschifffahrt");
    for (i, words) in
        ["Die Donau\u{AD}dampf\u{AD}schiff\u{AD}fahrt", "Nord-Ostsee-Kanal am Meer", "中文文本可以在任何字符之间换行"].iter().enumerate()
    {
        text(&mut s, 300.0 * (i + 1) as f64, words);
    }
    let r = ex(&mut s, "design.audit", json!({"scope": "page"}));
    assert_eq!(rule_nodes(&r, "layout.broken-word"), vec![broken.0], "{r}");
    let f = finding(&r, "layout.broken-word");
    assert_eq!(f["details"]["words"], json!(["Donaudampfschifffahrt"]), "{r}");
    // The rule runs when it is the only one asked for, and a locked layer still draws.
    ex(&mut s, "node.set", json!({"id": broken, "props": {"locked": true}}));
    let r = ex(&mut s, "design.audit", json!({"scope": "page", "rules": ["layout.broken-word"]}));
    assert_eq!(rule_nodes(&r, "layout.broken-word"), vec![broken.0], "{r}");
}
