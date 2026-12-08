//! `font.replace`: a missing family swapped for an installed one on text layers, styled ranges,
//! text styles and instance overrides, in one undo step.

use figcraft_doc::{NodeId, NodeKind, StyleKind, TextStyle};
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
