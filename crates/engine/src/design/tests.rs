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

#[test]
fn a_nested_selection_is_audited_once() {
    let mut s = Session::new();
    let f = id(&ex(&mut s, "node.create", json!({"type": "frame", "x": 0, "y": 0, "width": 200, "height": 100})));
    let child = id(&ex(
        &mut s,
        "node.create",
        json!({"type": "rectangle", "parent": f, "x": 0, "y": 0, "width": 20, "height": 20,"props":{"cornerRadius":7}}),
    ));
    s.set_selection(vec![f, child]);
    let r = ex(&mut s, "design.audit", json!({"scope": "selection"}));
    // The rectangle is only in the report through the frame's subtree.
    let rect_findings = r["findings"].as_array().unwrap().iter().filter(|f| f["path"].as_str().unwrap().contains("Rectangle")).count();
    assert!(rect_findings >= 1, "the child is not dropped: {r}");
    assert_eq!(rule_nodes(&r, "radius.off-scale"), vec![child.0], "the child's deterministic finding occurs once: {r}");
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

fn text_on_white(s: &mut Session, text: &str, y: f64, fill: &str, opacity: f64) -> NodeId {
    let f = id(&ex(s, "node.create", json!({"type": "frame", "x": 0, "y": y, "width": 200, "height": 100, "props": {"fill": "#FFFFFF"}})));
    let t = id(&ex(s, "text.create", json!({"text": text, "x": 0, "y": y, "parent": f, "props": {"fontSize": 16, "fill": fill}})));
    ex(s, "node.set", json!({"id": t, "props": {"opacity": opacity}}));
    t
}

#[test]
fn faded_text_is_measured_as_it_shows() {
    let mut s = Session::new();
    let solid = text_on_white(&mut s, "Solid", 0.0, "#000000", 1.0);
    let faded = text_on_white(&mut s, "Faded", 200.0, "#000000", 0.1);
    let only = json!(["color.contrast"]);
    let r = ex(&mut s, "design.audit", json!({"scope": "page", "rules": only}));
    let flagged = rule_nodes(&r, "color.contrast");
    assert!(!flagged.contains(&solid.0), "{r}");
    assert!(flagged.contains(&faded.0), "black at 10% on white is unreadable: {r}");
    let err = s.execute("design.assert", &json!({"scope": "page", "rules": only})).unwrap_err().to_string();
    assert!(err.contains("color.contrast"), "{err}");

    // No shade of the paint can carry 10% opacity to the ratio, so the fixer must not claim one.
    let r = ex(&mut s, "design.fix", json!({"scope": "page", "rules": only}));
    assert_eq!(r["changed"], 0, "{r}");
    assert!(rule_nodes(&ex(&mut s, "design.audit", json!({"scope": "page", "rules": only})), "color.contrast").contains(&faded.0));
}

#[test]
fn fix_darkens_faded_text_until_it_shows_legibly() {
    let mut s = Session::new();
    // #767676 just passes 4.5:1 on white at full opacity, and fails once faded.
    let t = text_on_white(&mut s, "Faded grey", 0.0, "#767676", 0.6);
    let only = json!(["color.contrast"]);
    assert!(has(&ex(&mut s, "design.audit", json!({"scope": "page", "rules": only})), "color.contrast"));
    let r = ex(&mut s, "design.fix", json!({"scope": "page", "rules": only}));
    assert!(r["changed"].as_u64().unwrap() >= 1, "{r}");
    let n = s.doc().unwrap().node(t).unwrap();
    assert!(n.opacity < 1.0, "the layer keeps its opacity");
    assert!(!has(&ex(&mut s, "design.audit", json!({"scope": "page", "rules": only})), "color.contrast"));
}

#[test]
fn reports_text_that_overflows_its_box() {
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
    let tokens = ex(&mut s, "design.audit", json!({"ids":[f],"preset":"strict","rules":["token.hardcoded-number"]}));
    assert!(!has(&tokens, "token.hardcoded-number"), "bound shorthand padding is already token owned: {tokens}");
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
    for i in 0..999 {
        let doc = s.doc_mut().unwrap();
        let filler = doc.create(page, NodeKind::Rectangle, &format!("Visible {i}"), 400.0, 400.0, 1.0, 1.0).unwrap();
        let node = doc.get_mut(filler).unwrap();
        node.fills.clear();
        node.strokes.clear();
    }
    ex(&mut s, "text.create", json!({"text":"0","x":0,"y":0,"props":{"fill":"#FFFFFF"}}));
    for i in 0..10 {
        let doc = s.doc_mut().unwrap();
        let id = doc.create(page, NodeKind::Rectangle, &format!("Hidden {i}"), 0.0, 0.0, 1.0, 1.0).unwrap();
        doc.get_mut(id).unwrap().visible = false;
    }
    let r = ex(&mut s, "design.audit", json!({"scope":"page","limit":1001,"rules":["color.contrast"]}));
    assert_eq!(r["nodes"], 1001, "the visible budget is exactly exhausted: {r}");
    assert_eq!(r["truncated"], false, "hidden tail is not unchecked work: {r}");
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
    // whole under its own settings, not incomplete.
    ex(&mut s, "design.configure", json!({"disabled": ["layout.text-overflow"]}));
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

#[test]
fn review_capped_backdrop_is_not_a_clean_contrast_gate() {
    let mut s = Session::new();
    let f = id(&ex(&mut s, "node.create", json!({"type":"frame","width":300,"height":200})));
    ex(&mut s, "node.create", json!({"type":"rectangle","parent":f,"width":300,"height":200,"props":{"fill":"#000000"}}));
    for _ in 0..513 {
        let doc = s.doc_mut().unwrap();
        let outside = doc.create(f, NodeKind::Rectangle, "Outside", 400.0, 400.0, 10.0, 10.0).unwrap();
        doc.get_mut(outside).unwrap().fills = vec![figcraft_color::Paint::solid(figcraft_color::Color::WHITE)];
    }
    let text = id(&ex(&mut s, "text.create", json!({"text":"Hidden failure","parent":f,"x":10,"y":10,"props":{"fill":"#000000"}})));
    let args = json!({"ids":[text],"rules":["color.contrast"]});
    let audit = ex(&mut s, "design.audit", args.clone());
    assert!(!has(&audit, "color.contrast"), "the capped scan cannot see the background: {audit}");
    assert!(audit["unchecked"].as_array().unwrap().iter().any(|v| v["rule"] == "color.contrast" && v["reason"] == "backdrop-cap"), "{audit}");
    assert!(s.execute("design.assert", &args).is_err(), "incomplete evidence must not pass");
    let mut skipped = args.clone();
    skipped["allowSkipped"] = json!(true);
    assert!(s.execute("design.assert", &skipped).is_err(), "allowSkipped cannot waive incomplete sampling");
}

#[test]
fn review_requested_mode_resolves_opacity_before_sampling() {
    for (surface, ink) in [("#FFFFFF00", "#111111"), ("#FFFFFF", "#11111100"), ("#FFFFFF00", "#11111100")] {
        let mut s = Session::new();
        ex(&mut s, "variable.createCollection", json!({"name":"Theme"}));
        ex(&mut s, "variable.addMode", json!({"collection":"Theme","name":"Dark"}));
        for (name, base, dark) in [("surface", surface, "#222222"), ("ink", ink, "#777777")] {
            ex(&mut s, "variable.create", json!({"collection":"Theme","name":name,"type":"color","value":base}));
            ex(&mut s, "variable.set", json!({"variable":name,"mode":"Dark","value":dark}));
        }
        let f = id(&ex(&mut s, "node.create", json!({"type":"frame","width":200,"height":100,"props":{"fill":surface}})));
        let t = id(&ex(&mut s, "text.create", json!({"text":"Read me","parent":f,"x":10,"y":10,"props":{"fill":ink}})));
        ex(&mut s, "variable.bind", json!({"ids":[f],"field":"fill","variable":"surface"}));
        ex(&mut s, "variable.bind", json!({"ids":[t],"field":"fill","variable":"ink"}));
        let audit = ex(&mut s, "design.audit", json!({"ids":[t],"rules":["color.contrast"],"modes":{"Theme":"Dark"}}));
        assert!(has(&audit, "color.contrast"), "opaque requested colors must be sampled: {surface}/{ink}: {audit}");
    }
}

#[test]
fn review_explicit_instance_descendants_are_audited() {
    let mut s = Session::new();
    let f = id(&ex(&mut s, "node.create", json!({"type":"frame","width":200,"height":100,"props":{"fill":"#FFFFFF"}})));
    ex(&mut s, "text.create", json!({"text":"Unreadable","parent":f,"x":10,"y":10,"props":{"fill":"#FFFFFF"}}));
    s.set_selection(vec![f]);
    ex(&mut s, "component.create", json!({}));
    let instance = id(&ex(&mut s, "instance.create", json!({"component":f})));
    let child = s.doc().unwrap().node(instance).unwrap().children[0];
    let alone = ex(&mut s, "design.audit", json!({"ids":[child],"rules":["color.contrast"]}));
    assert!(rule_nodes(&alone, "color.contrast").contains(&child.0), "{alone}");
    let args = json!({"ids":[instance,child],"rules":["color.contrast"]});
    let together = ex(&mut s, "design.audit", args.clone());
    assert!(rule_nodes(&together, "color.contrast").contains(&child.0), "{together}");
    assert!(s.execute("design.assert", &args).is_err());
}

#[test]
fn review_dry_run_matches_interacting_repairs_and_preserves_hidden_shadows() {
    let mut s = Session::new();
    let f = id(&ex(
        &mut s,
        "node.create",
        json!({"type":"frame","width":100,"height":100,"props":{"effects":[
        {"type":"dropShadow","color":"#FF000080","offset":[0,0],"radius":24},
        {"type":"dropShadow","color":"#00FF0080","offset":[4,4],"radius":2,"visible":false}]}}),
    ));
    let before = s.doc().unwrap().clone();
    let preview = ex(&mut s, "design.fix", json!({"ids":[f],"rules":["color.glow","color.colored-shadow"],"dryRun":true}));
    assert_eq!(s.doc().unwrap(), &before, "a preview must not edit the live document");
    let actual = ex(&mut s, "design.fix", json!({"ids":[f],"rules":["color.glow","color.colored-shadow"]}));
    for key in ["changed", "skipped", "byRule", "before", "after"] {
        assert_eq!(preview[key], actual[key], "preview differs at {key}");
    }
    assert_eq!(s.doc().unwrap().node(f).unwrap().effects, vec![before.node(f).unwrap().effects[1].clone()], "hidden paint is preserved exactly");
}

#[test]
fn review_spacing_repairs_leave_accepted_near_grid_values_unchanged() {
    let mut s = Session::new();
    let f = id(&ex(&mut s, "node.create", json!({"type":"frame","width":100,"height":100,"props":{"layout":"vertical","gap":4.02,"padding":11}})));
    ex(&mut s, "design.fix", json!({"ids":[f],"rules":["spacing.off-grid"]}));
    let layout = s.doc().unwrap().node(f).unwrap().layout.as_ref().unwrap();
    assert_eq!(layout.gap, 4.02, "the audit accepted the gap");
    assert_ne!(layout.padding[0], 11.0, "the rejected padding is repaired");
}

#[test]
fn review_contrast_uses_the_bold_cutoff_and_a_reachable_repair_shade() {
    let mut s = Session::new();
    let f = id(&ex(&mut s, "node.create", json!({"type":"frame","width":300,"height":200,"props":{"fill":"#999999"}})));
    let t = id(&ex(
        &mut s,
        "text.create",
        json!({"parent":f,"text":"Read this","x":10,"y":10,"props":{"fontSize":18,"fontWeight":700,"fill":"#999999"}}),
    ));
    ex(&mut s, "design.fix", json!({"ids":[t],"rules":["color.contrast"]}));
    let n = s.doc().unwrap().node(t).unwrap();
    let NodeKind::Text(text) = &n.kind else { panic!("not text") };
    let color = super::audit::text_color(n, text).unwrap();
    assert!(
        color.contrast(figcraft_color::Color::from_hex("999999").unwrap()) >= 4.5,
        "18px bold is not large text, and black-side repair can reach the ratio"
    );
    let report = ex(&mut s, "design.audit", json!({"ids":[t],"rules":["color.contrast"]}));
    assert!(!has(&report, "color.contrast"), "{report}");
}

#[test]
fn review_brand_settings_round_trip_their_alpha() {
    let mut s = Session::new();
    let settings = ex(&mut s, "design.configure", json!({"grid":4,"brand":["#FF000080","#00AA00"]}));
    let before = s.doc().unwrap().design_review.clone();
    ex(&mut s, "design.configure", settings);
    assert_eq!(s.doc().unwrap().design_review, before, "reapplying returned settings must preserve brand ownership");
}

#[test]
fn review_transparent_sibling_groups_are_not_opaque_backdrops() {
    let mut s = Session::new();
    let child = id(&ex(&mut s, "node.create", json!({"type":"rectangle","width":200,"height":100,"props":{"fill":"#000000"}})));
    let group = id(&ex(&mut s, "object.group", json!({"ids":[child]})));
    s.doc_mut().unwrap().get_mut(group).unwrap().opacity = 0.0;
    let text = id(&ex(&mut s, "text.create", json!({"text":"Legible","x":10,"y":10,"props":{"fill":"#000000"}})));
    let before = s.doc().unwrap().node(text).unwrap().clone();
    let report = ex(&mut s, "design.audit", json!({"ids":[text],"rules":["color.contrast"]}));
    assert!(!has(&report, "color.contrast"), "invisible black is not the backdrop: {report}");
    ex(&mut s, "design.fix", json!({"ids":[text],"rules":["color.contrast"]}));
    assert_eq!(s.doc().unwrap().node(text).unwrap(), &before, "do not repair an invented contrast failure");
}

#[test]
fn second_review_invisible_group_does_not_hide_a_contrast_failure() {
    for opacity in [0.0, 0.5] {
        let mut s = Session::new();
        let frame = id(&ex(&mut s, "node.create", json!({"type":"frame","width":200,"height":100,"props":{"fill":"#FFFFFF"}})));
        let child = id(&ex(&mut s, "node.create", json!({"type":"rectangle","parent":frame,"width":200,"height":100,"props":{"fill":"#000000"}})));
        let group = id(&ex(&mut s, "object.group", json!({"ids":[child]})));
        s.doc_mut().unwrap().get_mut(group).unwrap().opacity = opacity;
        let text = id(&ex(&mut s, "text.create", json!({"parent":frame,"text":"Invisible ink","x":10,"y":10,"props":{"fill":"#FFFFFF"}})));
        let report = ex(&mut s, "design.audit", json!({"ids":[text],"rules":["color.contrast"]}));
        assert_eq!(
            has(&report, "color.contrast"),
            opacity == 0.0,
            "skip invisible paint, but do not invent a backdrop for translucent groups: {report}"
        );
        if opacity == 0.0 {
            let result = s.execute("design.assert", &json!({"ids":[text],"rules":["color.contrast"]}));
            assert!(result.is_err(), "the gate must reject white ink on its white frame: {result:?}");
        }
    }
}

#[test]
fn third_review_blended_groups_do_not_invent_contrast_or_repairs() {
    use figcraft_color::BlendMode;
    for blend in [BlendMode::Multiply, BlendMode::Normal, BlendMode::PassThrough] {
        let mut s = Session::new();
        let frame = id(&ex(&mut s, "node.create", json!({"type":"frame","width":200,"height":100,"props":{"fill":"#000000"}})));
        let child = id(&ex(&mut s, "node.create", json!({"type":"rectangle","parent":frame,"width":200,"height":100,"props":{"fill":"#FFFFFF"}})));
        let group = id(&ex(&mut s, "object.group", json!({"ids":[child]})));
        s.doc_mut().unwrap().get_mut(group).unwrap().blend = blend;
        let text = id(&ex(&mut s, "text.create", json!({"parent":frame,"text":"Group contrast","x":10,"y":10,"props":{"fill":"#FFFFFF"}})));
        let before = s.doc().unwrap().node(text).unwrap().clone();
        let args = json!({"ids":[text],"rules":["color.contrast"]});
        let report = ex(&mut s, "design.audit", args.clone());
        assert_eq!(
            has(&report, "color.contrast"),
            blend != BlendMode::Multiply,
            "only supported group compositing has a known white backdrop: {report}"
        );
        if blend == BlendMode::Multiply {
            ex(&mut s, "design.fix", args);
            assert_eq!(s.doc().unwrap().node(text).unwrap(), &before, "unknown compositing must not cause a guessed repair");
        }
    }
}

#[test]
fn fourth_review_blended_frame_overflow_uses_painted_bounds_and_clips() {
    // Command-level audits use real text layout and repair state for each compositing case.
    use figcraft_color::BlendMode;
    for (blend, clip, opacity, ink, contrast) in [
        (BlendMode::Multiply, false, 1.0, "#FFFFFF", false),
        (BlendMode::Normal, false, 1.0, "#FFFFFF", true),
        (BlendMode::PassThrough, false, 1.0, "#FFFFFF", true),
        (BlendMode::Normal, false, 0.5, "#FFFFFF", false),
        (BlendMode::Multiply, true, 1.0, "#000000", true),
    ] {
        let mut s = Session::new();
        let frame = id(&ex(&mut s, "node.create", json!({"type":"frame","width":400,"height":200,"props":{"fill":"#000000"}})));
        let overlay = id(&ex(&mut s, "node.create", json!({"type":"frame","parent":frame,"x":10,"y":10,"width":40,"height":40})));
        let n = s.doc_mut().unwrap().get_mut(overlay).unwrap();
        n.fills.clear();
        n.clip = clip;
        n.blend = blend;
        n.opacity = opacity;
        ex(&mut s, "node.create", json!({"type":"rectangle","parent":overlay,"x":80,"width":200,"height":100,"props":{"fill":"#FFFFFF"}}));
        let text = id(&ex(&mut s, "text.create", json!({"parent":frame,"text":"Ink","x":100,"y":20,"props":{"fill":ink}})));
        let before = s.doc().unwrap().node(text).unwrap().clone();
        let args = json!({"ids":[text],"rules":["color.contrast"]});
        let report = ex(&mut s, "design.audit", args.clone());
        assert_eq!(
            has(&report, "color.contrast"),
            contrast,
            "overflow must inherit its frame's composition while clipped overflow paints nothing: {report}"
        );
        if !contrast {
            ex(&mut s, "design.fix", args);
            assert_eq!(s.doc().unwrap().node(text).unwrap(), &before, "do not repair guessed contrast in overflow");
        }
    }
}

#[test]
fn review_blended_text_is_unchecked_in_default_and_requested_modes() {
    use figcraft_color::BlendMode;
    for per_range_fill in [false, true] {
        for blend in [BlendMode::Normal, BlendMode::PassThrough, BlendMode::Screen, BlendMode::Multiply, BlendMode::Difference] {
            for requested_mode in [false, true] {
                let mut s = Session::new();
                let frame = id(&ex(&mut s, "node.create", json!({"type":"frame","width":200,"height":100,"props":{"fill":"#FFFFFF"}})));
                let text = id(&ex(&mut s, "text.create", json!({"parent":frame,"text":"Blended text","x":10,"y":10,"props":{"fill":"#000000"}})));
                let node = s.doc_mut().unwrap().get_mut(text).unwrap();
                node.blend = blend;
                if per_range_fill {
                    let fills = node.fills.clone();
                    let NodeKind::Text(t) = &mut node.kind else { panic!("text fixture must be text") };
                    t.restyle(0, 3, |style| style.fills = Some(fills.clone()));
                    assert!(t.runs.iter().any(|run| run.style.fills.is_some()), "the fixture must retain an explicit range fill");
                }
                let mut args = json!({"ids":[text],"rules":["color.contrast"]});
                if requested_mode {
                    ex(&mut s, "variable.createCollection", json!({"name":"Theme"}));
                    ex(&mut s, "variable.addMode", json!({"collection":"Theme","name":"Dark"}));
                    ex(&mut s, "variable.create", json!({"collection":"Theme","name":"ink","type":"color","value":"#000000"}));
                    ex(&mut s, "variable.bind", json!({"ids":[text],"field":"fill","variable":"ink"}));
                    args["modes"] = json!({"Theme":"Dark"});
                }
                let report = ex(&mut s, "design.audit", args.clone());
                assert!(
                    !per_range_fill
                        || matches!(&s.doc().unwrap().node(text).unwrap().kind, NodeKind::Text(t) if t.runs.iter().any(|run| run.style.fills.is_some())),
                    "the audited text must still contain the explicit range fill"
                );
                let unsupported = !matches!(blend, BlendMode::Normal | BlendMode::PassThrough);
                assert_eq!(
                    report["unchecked"].as_array().unwrap().iter().any(|v| v["rule"] == "color.contrast" && v["reason"] == "text-blend"),
                    unsupported,
                    "{blend:?}, per-range fills {per_range_fill}, requested modes {requested_mode}: {report}"
                );
                assert!(!has(&report, "color.contrast"), "unsupported compositing must not invent a ratio: {report}");
                assert_eq!(s.execute("design.assert", &args).is_err(), unsupported, "the gate must not certify unmeasured blended text");
                args["allowSkipped"] = json!(true);
                assert_eq!(s.execute("design.assert", &args).is_err(), unsupported, "allowSkipped must not waive incomplete measurement");
            }
        }
    }
}

#[test]
fn review_blended_text_repairs_preserve_the_original_paint() {
    use figcraft_color::BlendMode;
    for per_range_fill in [false, true] {
        for blend in [BlendMode::Screen, BlendMode::Multiply, BlendMode::Difference] {
            for ink in ["#FFFFFF", "#777777"] {
                let mut s = Session::new();
                let frame = id(&ex(&mut s, "node.create", json!({"type":"frame","width":200,"height":100,"props":{"fill":"#FFFFFF"}})));
                let text = id(&ex(&mut s, "text.create", json!({"parent":frame,"text":"Keep the paint","x":10,"y":10,"props":{"fill":ink}})));
                let node = s.doc_mut().unwrap().get_mut(text).unwrap();
                node.blend = blend;
                if per_range_fill {
                    let fills = node.fills.clone();
                    let NodeKind::Text(t) = &mut node.kind else { panic!("text fixture must be text") };
                    t.restyle(0, 3, |style| style.fills = Some(fills.clone()));
                    assert!(t.runs.iter().any(|run| run.style.fills.is_some()), "the fixture must retain an explicit range fill");
                }
                let before = s.doc().unwrap().clone();
                for dry_run in [true, false] {
                    let result = ex(&mut s, "design.fix", json!({"ids":[text],"rules":["color.contrast"],"dryRun":dry_run}));
                    for stage in ["before", "after"] {
                        assert!(
                            result[stage]["unchecked"]
                                .as_array()
                                .is_some_and(|items| items.iter().any(|v| v["rule"] == "color.contrast" && v["reason"] == "text-blend")),
                            "a repair summary must disclose unmeasured compositing: {result}"
                        );
                    }
                    assert_eq!(s.doc().unwrap(), &before, "unknown blend compositing must not cause a guessed repair: {blend:?}, {ink}, {result}");
                }
            }
        }
    }
}
