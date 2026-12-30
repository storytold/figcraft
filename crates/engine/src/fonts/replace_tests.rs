//! `font.replace`: a missing family swapped for an installed one on text layers, styled ranges,
//! text styles and instance overrides, in one undo step.

use figcraft_doc::{NodeId, NodeKind, StyleKind, TextStyle, VariableValue};
use serde_json::{Value, json};

use super::replace::closest_style;
use crate::params::id_of;
use crate::{EngineError, Session};

const MISSING: &str = "FigCraft Missing Replaced";
const OTHER: &str = "FigCraft Missing Kept";

/// An installed family (a synthetic font loaded into the font database), the same on every machine.
fn installed() -> &'static str {
    const FAMILY: &str = "FigCraft Replace Mono";
    static LOADED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    LOADED.get_or_init(|| {
        assert_eq!(figcraft_text::load_font_bytes(crate::text_behaviour_tests::synthetic_mono_font(FAMILY)), [FAMILY]);
    });
    FAMILY
}

fn id(v: Value) -> NodeId {
    id_of(&v["id"]).unwrap()
}

fn text(s: &mut Session, chars: &str, family: &str, parent: Option<NodeId>) -> NodeId {
    let mut p = json!({"text": chars, "x": 0, "y": 0, "props": {"fontFamily": family}});
    if let Some(parent) = parent {
        p["parent"] = json!(parent);
    }
    id(s.execute("text.create", &p).unwrap())
}

/// The family of each span of layer `id`.
fn families(s: &Session, id: NodeId) -> Vec<String> {
    let NodeKind::Text(t) = &s.doc().unwrap().node(id).unwrap().kind else { panic!("not text") };
    t.spans().iter().map(|(_, _, st)| st.font_family.clone()).collect()
}

fn style_family(s: &Session, sid: &str) -> String {
    match &s.doc().unwrap().style(sid).unwrap().kind {
        StyleKind::Text { style, .. } => style.font_family.clone(),
        _ => panic!("not a text style"),
    }
}

fn missing_listed(s: &mut Session) -> Vec<String> {
    let r = s.execute("text.missingFonts", &json!({})).unwrap();
    r["families"].as_array().unwrap().iter().map(|f| f["family"].as_str().unwrap().to_string()).collect()
}

#[test]
fn runs_styles_and_instance_overrides_move_to_the_new_family_in_one_undo_step() {
    let to = installed();
    let mut s = Session::new();
    let plain = text(&mut s, "Hamburgefonstiv", MISSING, None);
    // A layer in another missing family with a range in the replaced one.
    let mixed = text(&mut s, "Hello world", OTHER, None);
    s.execute("text.style", &json!({"id": mixed, "start": 0, "end": 5, "fontFamily": MISSING})).unwrap();
    // A text style set in it.
    let heading = s.execute("style.create", &json!({"type": "text", "name": "Heading", "from": plain})).unwrap()["id"].as_str().unwrap().to_string();
    // A main component in the kept family, whose instance overrides its text with the replaced one.
    let main = id(s.execute("frame.create", &json!({"x": 0, "y": 200, "width": 200, "height": 60})).unwrap());
    let main_text = text(&mut s, "Card", OTHER, Some(main));
    let comp = id(s.execute("component.create", &json!({"ids": [main]})).unwrap());
    let inst = id(s.execute("instance.create", &json!({"component": comp, "x": 300, "y": 200})).unwrap());
    let copy = s.doc().unwrap().node(inst).unwrap().children[0];
    s.execute("node.set", &json!({"id": copy, "props": {"fontFamily": MISSING}})).unwrap();
    assert!(s.doc().unwrap().node(copy).unwrap().overrides.contains("textStyle"), "the instance overrides its font");
    assert!(missing_listed(&mut s).contains(&MISSING.to_string()));
    // Its box as another computer measured it in a fallback font when the file was saved.
    let doc = s.doc_mut().unwrap();
    doc.get_mut(plain).unwrap().width = 10.0;
    doc.take_dirty();
    let width_before = 10.0;

    let r = s.execute("font.replace", &json!({"from": {"family": MISSING}, "to": {"family": to}})).unwrap();
    assert_eq!(r["family"], to);
    assert_eq!(r["styles"], json!([heading]));
    for layer in [plain, mixed, copy] {
        assert!(r["layers"].as_array().unwrap().contains(&json!(layer)), "{layer:?} is listed: {r}");
    }

    assert_eq!(families(&s, plain), [to]);
    assert_eq!(families(&s, mixed), [to, OTHER], "only the range set in it moves");
    assert_eq!(style_family(&s, &heading), to);
    assert_eq!(families(&s, copy), [to]);
    assert!(s.doc().unwrap().node(copy).unwrap().overrides.contains("textStyle"), "still the instance's own font");
    assert_eq!(families(&s, main_text), [OTHER], "the main component keeps its font");
    let width_after = s.doc().unwrap().node(plain).unwrap().width;
    // The synthetic font's glyphs are half an em wide: the box is measured again in it.
    let NodeKind::Text(t) = &s.doc().unwrap().node(plain).unwrap().kind else { panic!("not text") };
    let mono = 0.5 * t.style.font_size * 15.0;
    assert!((width_after - mono).abs() < 1.0 && (width_before - mono).abs() > 1.0, "refit from {width_before} to {width_after} (≈{mono})");
    assert!(!missing_listed(&mut s).contains(&MISSING.to_string()), "it leaves the list");

    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(families(&s, plain), [MISSING]);
    assert_eq!(families(&s, mixed), [MISSING, OTHER]);
    assert_eq!(style_family(&s, &heading), MISSING);
    assert_eq!(families(&s, copy), [MISSING]);
    assert!(missing_listed(&mut s).contains(&MISSING.to_string()), "one undo brings it all back");
}

#[test]
fn a_style_given_narrows_what_moves_and_what_it_becomes() {
    let to = installed();
    let mut s = Session::new();
    let bold = text(&mut s, "Bold", MISSING, None);
    s.execute("node.set", &json!({"id": bold, "props": {"fontStyle": "Bold"}})).unwrap();
    let regular = text(&mut s, "Regular", MISSING, None);
    s.execute("font.replace", &json!({"from": {"family": MISSING, "style": "bold"}, "to": {"family": to, "style": "regular"}})).unwrap();
    let doc = s.doc().unwrap();
    let style = |id| match &doc.node(id).unwrap().kind {
        NodeKind::Text(t) => (t.style.font_family.clone(), t.style.font_style.clone()),
        _ => panic!("not text"),
    };
    assert_eq!(style(bold), (to.to_string(), "Regular".to_string()), "the installed spelling");
    assert_eq!(style(regular), (MISSING.to_string(), "Regular".to_string()));
}

#[test]
fn refused_without_an_installed_target_or_anything_to_replace() {
    let to = installed();
    let mut s = Session::new();
    let layer = text(&mut s, "Text", MISSING, None);
    let refused = |s: &mut Session, p: Value| matches!(s.execute("font.replace", &p), Err(EngineError::BadParams { .. }));
    assert!(refused(&mut s, json!({"from": MISSING, "to": OTHER})), "the target isn't installed");
    assert!(refused(&mut s, json!({"from": "FigCraft Missing Unused", "to": to})), "nothing is set in it");
    assert!(refused(&mut s, json!({"from": MISSING, "to": {"family": to, "style": "Ultra Wide"}})), "no such style");
    assert!(refused(&mut s, json!({"from": MISSING})));
    assert!(refused(&mut s, json!({"from": {"name": MISSING}, "to": to})));
    assert_eq!(families(&s, layer), [MISSING]);
}

#[test]
fn the_closest_style_keeps_the_name_else_the_slant_and_nearest_weight() {
    let styles: Vec<(String, u16)> =
        [("Light", 300), ("Regular", 400), ("Italic", 400), ("Bold", 700), ("Bold Italic", 700)].map(|(n, w)| (n.to_string(), w)).to_vec();
    let of = |style: &str| closest_style(&styles, &TextStyle { font_style: style.into(), ..TextStyle::default() });
    assert_eq!(of("bold").as_deref(), Some("Bold"));
    assert_eq!(of("Semi Bold").as_deref(), Some("Bold"));
    assert_eq!(of("Semi Bold Italic").as_deref(), Some("Bold Italic"));
    assert_eq!(of("Thin").as_deref(), Some("Light"));
    assert_eq!(of("Medium Italic").as_deref(), Some("Italic"));
    assert_eq!(closest_style(&[], &TextStyle::default()), None);
}

/// A font family variable `Family` in collection `Type`, `MISSING` in Light and `OTHER` in Dark.
fn family_variable(s: &mut Session) -> String {
    s.execute("variable.createCollection", &json!({"name": "Type", "modes": ["Light", "Dark"]})).unwrap();
    let v = json!({"collection": "Type", "name": "Family", "type": "string", "values": {"Light": MISSING, "Dark": OTHER}});
    s.execute("variable.create", &v).unwrap();
    s.doc().unwrap().variables.get("Family").unwrap().id.clone()
}

fn variable_values(s: &Session, id: &str) -> Vec<String> {
    let var = s.doc().unwrap().variables.get_by_id(id).unwrap();
    var.values.values().filter_map(|v| if let VariableValue::String(f) = v { Some(f.clone()) } else { None }).collect()
}

#[test]
fn font_variables_holding_the_family_hold_the_new_one_and_their_layers_follow() {
    let to = installed();
    let mut s = Session::new();
    let var = family_variable(&mut s);
    let bound = text(&mut s, "Bound", OTHER, None);
    s.execute("variable.bind", &json!({"ids": [bound], "field": "fontFamily", "variable": "Family"})).unwrap();
    assert_eq!(families(&s, bound), [MISSING], "the default mode sets it");
    let direct = text(&mut s, "Direct", MISSING, None);
    assert!(missing_listed(&mut s).contains(&MISSING.to_string()));

    let r = s.execute("font.replace", &json!({"from": MISSING, "to": to})).unwrap();
    assert_eq!(r["variables"], json!([var]));
    assert!(r.get("kept").is_none(), "{r}");
    let mut values = variable_values(&s, &var);
    values.sort();
    assert_eq!(values, [OTHER, to], "the other mode's family stays");
    assert_eq!(families(&s, bound), [to]);
    assert!(s.doc().unwrap().node(bound).unwrap().bound.contains_key("fontFamily"), "still bound");
    assert_eq!(families(&s, direct), [to]);
    assert!(!missing_listed(&mut s).contains(&MISSING.to_string()));

    s.execute("edit.undo", &json!({})).unwrap();
    assert!(variable_values(&s, &var).contains(&MISSING.to_string()));
    assert_eq!(families(&s, bound), [MISSING]);
}

#[test]
fn a_family_only_a_variable_names_is_replaced_but_not_for_one_style() {
    let to = installed();
    let mut s = Session::new();
    let var = family_variable(&mut s);
    let st = json!({"type": "text", "name": "Body", "value": {"fontFamily": OTHER}});
    let body = s.execute("style.create", &st).unwrap()["id"].as_str().unwrap().to_string();
    s.execute("style.bind", &json!({"style": body, "field": "fontFamily", "variable": "Family"})).unwrap();
    assert_eq!(style_family(&s, &body), MISSING, "the default mode sets it");
    // A family variable sets every style: replacing one style leaves it.
    let one_style = s.execute("font.replace", &json!({"from": {"family": MISSING, "style": "Regular"}, "to": to}));
    assert!(matches!(&one_style, Err(EngineError::BadParams { msg, .. }) if msg.contains("variable")), "{one_style:?}");
    s.execute("font.replace", &json!({"from": MISSING, "to": to})).unwrap();
    assert!(variable_values(&s, &var).contains(&to.to_string()));
    assert_eq!(style_family(&s, &body), to);
    assert!(!missing_listed(&mut s).contains(&MISSING.to_string()));
}

#[test]
fn library_copies_keep_the_font_while_this_files_layers_and_instances_change() {
    let to = installed();
    let dir = std::env::temp_dir().join(format!("figcraft-font-replace-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // A library whose Card component's text is set in the missing family.
    let mut kit = Session::new();
    let card = id(ok(&mut kit, "node.create", json!({"type": "component", "width": 200, "height": 60, "name": "Card"})));
    text(&mut kit, "Card", MISSING, Some(card));
    let lib = ok(&mut kit, "library.publish", json!({}))["id"].as_str().unwrap().to_string();
    let path = dir.join("kit.figcraft").to_string_lossy().into_owned();
    ok(&mut kit, "file.saveAs", json!({"path": path}));

    let mut s = Session::new();
    ok(&mut s, "library.add", json!({"path": path}));
    ok(&mut s, "library.import", json!({"library": lib, "component": "Card"}));
    let main = s.doc().unwrap().nodes().find(|n| n.name == "Card" && matches!(n.kind, NodeKind::Component { .. })).unwrap().id;
    let remote_text = s.doc().unwrap().node(main).unwrap().children[0];
    assert!(s.doc().unwrap().is_remote(remote_text));
    // Only the library's copy uses it: nothing here can change.
    let only = s.execute("font.replace", &json!({"from": MISSING, "to": to}));
    assert!(matches!(&only, Err(EngineError::BadParams { msg, .. }) if msg.contains("library")), "{only:?}");

    let inst = id(ok(&mut s, "instance.create", json!({"component": main, "x": 0, "y": 300})));
    let copy = s.doc().unwrap().node(inst).unwrap().children[0];
    let own = text(&mut s, "Own", MISSING, None);
    let r = ok(&mut s, "font.replace", json!({"from": MISSING, "to": to}));
    assert_eq!(r["kept"]["layers"], json!([remote_text]), "{r}");
    assert_eq!(families(&s, own), [to]);
    assert_eq!(families(&s, copy), [to], "the instance takes it as its own");
    assert!(s.doc().unwrap().node(copy).unwrap().overrides.contains("textStyle"));
    assert_eq!(families(&s, remote_text), [MISSING], "the read-only library copy is left alone");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn an_inherited_family_changes_where_it_is_inherited_from() {
    let to = installed();
    let mut s = Session::new();
    let parent = family_variable(&mut s);
    ok(&mut s, "variable.extendCollection", json!({"collection": "Type", "name": "Brand"}));
    let inheriting = s.doc().unwrap().variables.variables.iter().find(|v| v.extends.as_deref() == Some(parent.as_str())).unwrap().id.clone();
    let layer = text(&mut s, "Brand", OTHER, None);
    ok(&mut s, "variable.bind", json!({"ids": [layer], "field": "fontFamily", "variable": inheriting}));
    assert_eq!(families(&s, layer), [MISSING], "it inherits the default mode's family");

    let r = ok(&mut s, "font.replace", json!({"from": MISSING, "to": to}));
    assert_eq!(r["variables"], json!([parent]), "the value changes where it is inherited from: {r}");
    let doc = s.doc().unwrap();
    let ext = doc.variables.get_by_id(&inheriting).unwrap();
    assert!(ext.overrides.is_empty(), "the inheriting variable still inherits");
    assert!(variable_values(&s, &inheriting).contains(&to.to_string()), "and follows the new family");
    assert_eq!(families(&s, layer), [to]);
    assert!(!missing_listed(&mut s).contains(&MISSING.to_string()));

    ok(&mut s, "edit.undo", json!({}));
    assert!(variable_values(&s, &inheriting).contains(&MISSING.to_string()));
    assert_eq!(families(&s, layer), [MISSING]);
    assert!(missing_listed(&mut s).contains(&MISSING.to_string()));
}

#[test]
fn a_style_variable_keeps_its_style_and_one_the_family_lacks_is_reported() {
    let to = installed();
    let mut s = Session::new();
    ok(&mut s, "variable.createCollection", json!({"name": "Weights", "modes": ["Default"]}));
    ok(&mut s, "variable.create", json!({"collection": "Weights", "name": "Strong", "type": "string", "value": "Bold"}));
    let bold = text(&mut s, "Bold", MISSING, None);
    ok(&mut s, "variable.bind", json!({"ids": [bold], "field": "fontStyle", "variable": "Strong"}));
    let plain = text(&mut s, "Plain", MISSING, None);
    ok(&mut s, "node.set", json!({"id": plain, "props": {"fontStyle": "Bold"}}));

    // The synthetic family has only Regular.
    let r = ok(&mut s, "font.replace", json!({"from": MISSING, "to": to}));
    assert_eq!(r["styleFromVariable"]["layers"], json!([bold]), "{r}");
    let style = |s: &Session, id| match &s.doc().unwrap().node(id).unwrap().kind {
        NodeKind::Text(t) => (t.style.font_family.clone(), t.style.font_style.clone()),
        _ => panic!("not text"),
    };
    assert_eq!(style(&s, bold), (to.to_string(), "Bold".to_string()), "the variable's style stays");
    assert!(s.doc().unwrap().node(bold).unwrap().bound.contains_key("fontStyle"), "still bound");
    assert_eq!(style(&s, plain), (to.to_string(), "Regular".to_string()), "a style of its own takes the closest");
}

fn ok(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"))
}
