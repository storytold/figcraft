//! Effects through the session: adding every kind by name, editing noise/texture/glass, scaling,
//! inspecting and generated CSS, plus the 3D transform's defaults, copy/paste and undo.

use serde_json::{Value, json};

use crate::Session;
use crate::codegen::{CodeLang, code_for};
use crate::params::id_of;
use figcraft_doc::{Effect, EffectKind, Glass, NoiseMode};

fn rect(s: &mut Session) -> figcraft_doc::NodeId {
    id_of(&s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 100, "height": 60})).unwrap()["id"]).unwrap()
}

/// A 3D transform effect object as the commands take it.
fn fx3d(rotation: [f64; 3], depth: f64, origin: [f64; 2], backface: bool) -> Value {
    json!({"type": "transform3D", "rotation": rotation, "depth": depth, "origin": origin, "backface": backface})
}

/// The stored effect at `index` as JSON, checked to be a 3D transform.
fn effect_3d(s: &Session, id: figcraft_doc::NodeId, index: usize) -> Value {
    let n = s.doc().unwrap().node(id).unwrap();
    let e = serde_json::to_value(&n.effects[index]).unwrap();
    assert_eq!(e["type"], "transform3D", "{e}");
    e
}

fn assert_3d(s: &Session, id: figcraft_doc::NodeId, index: usize, want: &Value) {
    let got = effect_3d(s, id, index);
    for key in ["type", "rotation", "depth", "origin", "backface"] {
        assert_eq!(got[key], want[key], "{key}: {got}");
    }
}

#[test]
fn effect_add_takes_every_type() {
    let mut s = Session::new();
    let r = rect(&mut s);
    for (_, ty) in Effect::TYPES {
        s.execute("effect.add", &json!({"ids": [r], "type": ty})).unwrap();
    }
    s.execute("effect.add", &json!({"ids": [r], "type": "GLASS"})).unwrap();
    let n = s.doc().unwrap().node(r).unwrap();
    let labels: Vec<&str> = n.effects.iter().map(Effect::label).collect();
    let mut want: Vec<&str> = Effect::TYPES.iter().map(|(label, _)| *label).collect();
    want.push("Glass");
    assert_eq!(labels, want);
    let err = s.execute("effect.add", &json!({"ids": [r], "type": "sparkle"})).unwrap_err();
    assert!(err.to_string().contains("sparkle"), "{err}");
    // Undo removes one at a time.
    s.undo().unwrap();
    assert_eq!(s.doc().unwrap().node(r).unwrap().effects.len(), Effect::TYPES.len());
}

#[test]
fn effect_set_edits_noise_texture_and_glass() {
    let mut s = Session::new();
    let r = rect(&mut s);
    s.execute(
        "effect.add",
        &json!({"ids": [r], "effect": {"type": "noise", "mode": "duo", "size": 2, "density": 0.4, "secondary": {"r": 1, "g": 1, "b": 1, "a": 1}}}),
    )
    .unwrap();
    s.execute("effect.add", &json!({"ids": [r], "effect": {"type": "texture", "radius": 6, "clipToShape": true}})).unwrap();
    s.execute("effect.set", &json!({"ids": [r], "index": 1, "effect": {"type": "glass", "refraction": 0.3, "frost": 10, "splay": 0.5}})).unwrap();
    let n = s.doc().unwrap().node(r).unwrap();
    let EffectKind::Noise(nz) = &n.effects[0].kind else { panic!("{:?}", n.effects) };
    assert_eq!((nz.mode, nz.size, nz.density), (NoiseMode::Duo, 2.0, 0.4));
    let EffectKind::Glass(g) = &n.effects[1].kind else { panic!("{:?}", n.effects) };
    assert_eq!((g.refraction, g.frost, g.splay, g.depth), (0.3, 10.0, 0.5, Glass::default().depth));
    // Junk is refused, not stored.
    assert!(s.execute("effect.set", &json!({"ids": [r], "index": 0, "effect": {"type": "noise", "mode": "rainbow"}})).is_err());
    assert!(s.execute("effect.set", &json!({"ids": [r], "index": 0, "effect": {"type": "glass", "depth": "deep"}})).is_err());
}

/// A key an effect doesn't have is refused, naming what it takes: serde dropped it without a word,
/// so a shadow given `offsetX`/`offsetY` (the names variable bindings use) kept the default offset.
#[test]
fn effects_refuse_keys_they_dont_have() {
    let mut s = Session::new();
    let r = rect(&mut s);
    let shadow = json!({"type": "dropShadow", "color": "#00000040", "offsetX": 0, "offsetY": 1, "radius": 3});
    let err = s.execute("node.set", &json!({"ids": [r], "props": {"effects": [shadow]}})).unwrap_err().to_string();
    assert!(err.contains("effects[0]") && err.contains("offsetX, offsetY") && err.contains("offset"), "{err}");
    assert!(s.doc().unwrap().node(r).unwrap().effects.is_empty(), "nothing stored");
    let err = s.execute("effect.add", &json!({"ids": [r], "effect": {"type": "layerBlur", "radious": 8}})).unwrap_err().to_string();
    assert!(err.contains("radious"), "{err}");
    s.execute("effect.add", &json!({"ids": [r], "type": "dropShadow"})).unwrap();
    let err = s.execute("effect.set", &json!({"ids": [r], "index": 0, "effect": {"type": "dropShadow", "spred": 2}})).unwrap_err().to_string();
    assert!(err.contains("spred"), "{err}");
    // Every kind's own keys still go in, camelCase or snake_case, and so does what inspect reports.
    for ty in ["innerShadow", "layerBlur", "backgroundBlur", "noise", "texture", "glass"] {
        s.execute("effect.add", &json!({"ids": [r], "type": ty})).unwrap();
    }
    let reported = crate::inspect::node_json(s.doc().unwrap(), r, 0)["effects"].clone();
    s.execute("node.set", &json!({"ids": [r], "props": {"effects": reported}})).unwrap();
    let camel = json!({"type": "dropShadow", "offset": [0, 1], "showBehind": true, "visible": true});
    let snake = json!({"type": "innerShadow", "offset": [0, 1], "show_behind": false});
    s.execute("node.set", &json!({"ids": [r], "props": {"effects": [camel, snake]}})).unwrap();
}

#[test]
fn scaling_scales_grain_and_glass() {
    let mut s = Session::new();
    let r = rect(&mut s);
    for ty in ["noise", "texture", "glass"] {
        s.execute("effect.add", &json!({"ids": [r], "type": ty})).unwrap();
    }
    s.execute("transform.scale", &json!({"ids": [r], "factor": 2})).unwrap();
    let n = s.doc().unwrap().node(r).unwrap();
    let EffectKind::Noise(nz) = &n.effects[0].kind else { panic!() };
    let EffectKind::Texture(t) = &n.effects[1].kind else { panic!() };
    let EffectKind::Glass(g) = &n.effects[2].kind else { panic!() };
    let d = Glass::default();
    assert_eq!((nz.size, t.size, t.radius, g.depth, g.frost), (1.0, 1.0, 8.0, d.depth * 2.0, d.frost * 2.0));
    // Unitless values stay.
    assert_eq!((g.refraction, nz.density), (d.refraction, 0.5));
}

#[test]
fn scaling_a_frost_from_an_older_file_starts_from_what_it_draws() {
    // A frost of 150, saved before the 0–100 range, draws at 100: halved, it draws at 50.
    let mut s = Session::new();
    let r = rect(&mut s);
    s.execute("effect.add", &json!({"ids": [r], "type": "glass"})).unwrap();
    s.execute("effect.set", &json!({"ids": [r], "index": 0, "effect": {"type": "glass", "frost": 150}})).unwrap();
    s.execute("transform.scale", &json!({"ids": [r], "factor": 0.5})).unwrap();
    let EffectKind::Glass(g) = &s.doc().unwrap().node(r).unwrap().effects[0].kind else { panic!() };
    assert_eq!(g.frost, 50.0);
}

#[test]
fn inspect_shows_a_frost_from_an_older_file_as_it_draws() {
    // A frost of 150, saved before the 0–100 range, draws at 100: Dev Mode says 100 as CSS does.
    let mut s = Session::new();
    let r = rect(&mut s);
    s.execute("effect.add", &json!({"ids": [r], "type": "glass"})).unwrap();
    s.execute("effect.set", &json!({"ids": [r], "index": 0, "effect": {"type": "glass", "frost": 150}})).unwrap();
    let doc = s.doc().unwrap();
    let sections = crate::devinspect::properties(doc, r);
    let glass = &sections.iter().find(|s| s.title == "Effects").unwrap().rows[0];
    assert!(glass.value.contains(" frost 100 "), "{}", glass.value);
    assert!(code_for(doc, r, CodeLang::Css).contains("backdrop-filter: blur(50px);"));
}

#[test]
fn inspect_and_css_show_the_new_effects() {
    let mut s = Session::new();
    let r = rect(&mut s);
    for ty in ["noise", "texture", "glass"] {
        s.execute("effect.add", &json!({"ids": [r], "type": ty})).unwrap();
    }
    let doc = s.doc().unwrap();
    let sections = crate::devinspect::properties(doc, r);
    let fx = sections.iter().find(|s| s.title == "Effects").unwrap();
    let labels: Vec<&str> = fx.rows.iter().map(|p| p.label.as_str()).collect();
    assert_eq!(labels, vec!["Noise", "Texture", "Glass"]);
    assert!(fx.rows[2].value.contains("refraction 80%"), "{}", fx.rows[2].value);
    let css = code_for(doc, r, CodeLang::Css);
    assert!(css.contains("backdrop-filter: blur(2px);"), "{css}");
}

#[test]
fn negative_or_fractional_index_is_refused_not_item_zero() {
    let mut s = Session::new();
    let r = rect(&mut s);
    s.execute("effect.add", &json!({"ids": [r], "type": "layerBlur"})).unwrap();
    s.execute("export.add", &json!({"ids": [r]})).unwrap();
    s.execute("export.add", &json!({"ids": [r]})).unwrap();
    let before = s.doc().unwrap().node(r).unwrap().clone();
    assert_eq!(before.exports.len(), 2);
    for index in [json!(-1), json!(-0.5), json!(1.5)] {
        let set = json!({"ids": [r], "index": index, "effect": {"type": "dropShadow"}});
        assert!(s.execute("effect.set", &set).is_err(), "effect.set index {index}");
        let upd = json!({"ids": [r], "index": index, "format": "svg"});
        assert!(s.execute("export.update", &upd).is_err(), "export.update index {index}");
        assert!(s.execute("export.remove", &json!({"ids": [r], "index": index})).is_err(), "export.remove index {index}");
        let n = s.doc().unwrap().node(r).unwrap();
        assert_eq!(n.effects, before.effects, "index {index}");
        assert_eq!(n.exports, before.exports, "index {index}");
    }
}

#[test]
fn transform_3d_adds_with_the_contract_defaults() {
    let mut s = Session::new();
    let r = rect(&mut s);
    s.execute("effect.add", &json!({"ids": [r], "type": "transform3D"})).unwrap();
    let n = s.doc().unwrap().node(r).unwrap();
    assert_eq!(n.effects.len(), 1);
    assert!(matches!(&n.effects[0].kind, EffectKind::Transform3D(_)), "{:?}", n.effects);
    assert_eq!(n.effects[0].label(), "3D transform");
    assert_3d(&s, r, 0, &fx3d([0.0, 0.0, 0.0], 0.0, [50.0, 50.0], true));
    // The UI's spaced name adds the same effect.
    s.execute("effect.add", &json!({"ids": [r], "type": "3D transform"})).unwrap();
    assert_3d(&s, r, 1, &fx3d([0.0, 0.0, 0.0], 0.0, [50.0, 50.0], true));
}

#[test]
fn transform_3d_set_updates_every_field_and_round_trips() {
    let mut s = Session::new();
    let r = rect(&mut s);
    s.execute("effect.add", &json!({"ids": [r], "type": "transform3D"})).unwrap();
    let want = fx3d([45.0, 0.0, 0.0], 100.0, [0.0, 50.0], false);
    s.execute("effect.set", &json!({"ids": [r], "index": 0, "effect": want.clone()})).unwrap();
    assert_3d(&s, r, 0, &want);
    // What was stored goes back into `effect.set` unchanged.
    let stored = effect_3d(&s, r, 0);
    s.execute("effect.set", &json!({"ids": [r], "index": 0, "effect": stored})).unwrap();
    assert_3d(&s, r, 0, &want);
    // A whole effect, not a patch: naming only depth resets the other fields.
    s.execute("effect.set", &json!({"ids": [r], "index": 0, "effect": {"type": "transform3D", "depth": 25.0}})).unwrap();
    assert_3d(&s, r, 0, &fx3d([0.0, 0.0, 0.0], 25.0, [50.0, 50.0], true));
}

#[test]
fn transform_3d_adds_and_sets_the_same_effect_on_two_layers() {
    let mut s = Session::new();
    let a = rect(&mut s);
    let b = rect(&mut s);
    let want = fx3d([45.0, 0.0, 0.0], 100.0, [0.0, 50.0], false);
    s.execute("effect.add", &json!({"ids": [a, b], "effect": want.clone()})).unwrap();
    assert_3d(&s, a, 0, &want);
    assert_3d(&s, b, 0, &want);
    let changed = fx3d([-30.0, 15.0, 90.0], -12.5, [100.0, 0.0], true);
    s.execute("effect.set", &json!({"ids": [a, b], "index": 0, "effect": changed.clone()})).unwrap();
    assert_3d(&s, a, 0, &changed);
    assert_3d(&s, b, 0, &changed);
}

#[test]
fn transform_3d_multiselect_with_different_values_replaces_the_whole_effect() {
    let mut s = Session::new();
    let a = rect(&mut s);
    let b = rect(&mut s);
    s.execute("effect.add", &json!({"ids": [a, b], "type": "transform3D"})).unwrap();
    let one = fx3d([45.0, 0.0, 0.0], 100.0, [50.0, 50.0], true);
    let two = fx3d([0.0, 30.0, 0.0], 0.0, [0.0, 50.0], false);
    s.execute("effect.set", &json!({"ids": [a], "index": 0, "effect": one.clone()})).unwrap();
    s.execute("effect.set", &json!({"ids": [b], "index": 0, "effect": two.clone()})).unwrap();
    assert_3d(&s, a, 0, &one);
    assert_3d(&s, b, 0, &two);
    // The UI sends the whole effect for a mixed selection: setting one value sets every field,
    // and both layers end up equal rather than keeping their old depth or origin.
    let whole = fx3d([10.0, 20.0, 30.0], 0.0, [50.0, 50.0], true);
    s.execute("effect.set", &json!({"ids": [a, b], "index": 0, "effect": whole.clone()})).unwrap();
    assert_3d(&s, a, 0, &whole);
    assert_3d(&s, b, 0, &whole);
}

#[test]
fn transform_3d_duplicate_copies_the_effect_and_values() {
    let mut s = Session::new();
    let r = rect(&mut s);
    let want = fx3d([45.0, 0.0, 0.0], 100.0, [0.0, 50.0], false);
    s.execute("effect.add", &json!({"ids": [r], "effect": want.clone()})).unwrap();
    let copy = id_of(&s.execute("edit.duplicate", &json!({"ids": [r]})).unwrap()["ids"][0]).unwrap();
    let original = s.doc().unwrap().node(r).unwrap().effects.clone();
    let duplicate = s.doc().unwrap().node(copy).unwrap().effects.clone();
    assert_eq!(duplicate, original);
    assert_3d(&s, copy, 0, &want);
}

#[test]
fn transform_3d_undo_redo_covers_add_and_set() {
    let mut s = Session::new();
    let r = rect(&mut s);
    let defaults = fx3d([0.0, 0.0, 0.0], 0.0, [50.0, 50.0], true);
    let want = fx3d([45.0, 0.0, 0.0], 100.0, [0.0, 50.0], false);
    s.execute("effect.add", &json!({"ids": [r], "type": "transform3D"})).unwrap();
    s.execute("effect.set", &json!({"ids": [r], "index": 0, "effect": want.clone()})).unwrap();
    s.undo().unwrap();
    assert_3d(&s, r, 0, &defaults);
    s.undo().unwrap();
    assert!(s.doc().unwrap().node(r).unwrap().effects.is_empty());
    s.redo().unwrap();
    assert_3d(&s, r, 0, &defaults);
    s.redo().unwrap();
    assert_3d(&s, r, 0, &want);
}

#[test]
fn transform_3d_refuses_unknown_keys_and_types() {
    let mut s = Session::new();
    let r = rect(&mut s);
    let bad = json!({"type": "transform3D", "rotation": [45.0, 0.0, 0.0], "perspective": 30.0});
    let err = s.execute("effect.add", &json!({"ids": [r], "effect": bad})).unwrap_err().to_string();
    assert!(err.contains("perspective"), "{err}");
    assert!(s.doc().unwrap().node(r).unwrap().effects.is_empty(), "nothing stored");
    s.execute("effect.add", &json!({"ids": [r], "type": "transform3D"})).unwrap();
    let set = json!({"ids": [r], "index": 0, "effect": {"type": "transform3D", "origin": [0.0, 50.0], "skew": 5.0}});
    let err = s.execute("effect.set", &set).unwrap_err().to_string();
    assert!(err.contains("skew"), "{err}");
    assert_3d(&s, r, 0, &fx3d([0.0, 0.0, 0.0], 0.0, [50.0, 50.0], true));
    // An unknown type fails as a name and as an effect object.
    for p in [json!({"ids": [r], "type": "transform4D"}), json!({"ids": [r], "effect": {"type": "transform4D"}})] {
        let err = s.execute("effect.add", &p).unwrap_err().to_string();
        assert!(err.contains("transform4D"), "{err}");
    }
    assert_eq!(s.doc().unwrap().node(r).unwrap().effects.len(), 1);
}

#[test]
fn transform_3d_copy_and_paste_carries_the_effect() {
    let mut s = Session::new();
    let a = rect(&mut s);
    let b = rect(&mut s);
    let want = fx3d([45.0, 0.0, 0.0], 100.0, [0.0, 50.0], false);
    s.execute("effect.add", &json!({"ids": [a], "effect": want.clone()})).unwrap();
    let copied = s.execute("effect.copy", &json!({"id": a, "index": 0})).unwrap();
    assert_eq!(copied["type"], "transform3D");
    s.execute("effect.add", &json!({"ids": [b], "type": "transform3D"})).unwrap();
    s.execute("effect.paste", &json!({"ids": [b], "index": 0})).unwrap();
    assert_3d(&s, b, 0, &want);
    // With no index, the paste adds another copy on top.
    s.execute("effect.paste", &json!({"ids": [b]})).unwrap();
    assert_3d(&s, b, 1, &want);
}

/// A frame with one child, both at the page origin.
fn frame_with_child(s: &mut Session) -> (figcraft_doc::NodeId, figcraft_doc::NodeId) {
    let f = id_of(&s.execute("node.create", &json!({"type": "frame", "width": 200, "height": 200})).unwrap()["id"]).unwrap();
    let c = id_of(&s.execute("node.create", &json!({"type": "rectangle", "parent": f, "width": 100, "height": 100})).unwrap()["id"]).unwrap();
    (f, c)
}

#[test]
fn a_preserved_3d_container_only_takes_3d_effects() {
    let mut s = Session::new();
    let (f, c) = frame_with_child(&mut s);
    s.execute("effect.add", &json!({"ids": [c], "type": "transform3D"})).unwrap();
    assert!(s.doc().unwrap().preserves_3d_children(f));

    let err = s.execute("effect.add", &json!({"ids": [f], "type": "dropShadow"})).unwrap_err().to_string();
    assert!(err.contains("only takes 3D effects"), "{err}");
    let err = s.execute("node.set", &json!({"id": f, "props": {"effects": [{"type": "layerBlur", "radius": 4}]}})).unwrap_err().to_string();
    assert!(err.contains("only takes 3D effects"), "{err}");
    s.execute("effect.add", &json!({"ids": [f], "type": "transform3D"})).unwrap();
    let err = s.execute("effect.set", &json!({"ids": [f], "index": 0, "effect": {"type": "dropShadow"}})).unwrap_err().to_string();
    assert!(err.contains("only takes 3D effects"), "{err}");
    assert!(s.doc().unwrap().node(f).unwrap().effects[0].kind.is_3d(), "the 3D effect stays");
}

#[test]
fn turning_preserve_3d_on_removes_other_effects_in_one_undo_step() {
    let mut s = Session::new();
    let (f, c) = frame_with_child(&mut s);
    s.execute("effect.add", &json!({"ids": [c], "type": "transform3D"})).unwrap();
    s.execute("node.set", &json!({"id": f, "props": {"preserve3D": false}})).unwrap();
    s.execute("effect.add", &json!({"ids": [f], "type": "dropShadow"})).unwrap();
    assert_eq!(s.doc().unwrap().node(f).unwrap().effects.len(), 1);

    s.execute("node.set", &json!({"id": f, "props": {"preserve3D": true}})).unwrap();
    let n = s.doc().unwrap().node(f).unwrap();
    assert!(n.preserve_3d);
    assert!(n.effects.is_empty(), "the drop shadow goes when the layer preserves 3D");

    s.undo().unwrap();
    let n = s.doc().unwrap().node(f).unwrap();
    assert!(!n.preserve_3d, "undo brings the flat choice back");
    assert_eq!(n.effects.len(), 1, "and the effect it removed");
    assert!(!n.effects[0].kind.is_3d());
}

#[test]
fn a_new_3d_child_drops_its_preserved_parents_other_effects() {
    let mut s = Session::new();
    let (f, c) = frame_with_child(&mut s);
    s.execute("effect.add", &json!({"ids": [f], "type": "dropShadow"})).unwrap();
    let out = s.execute("effect.add", &json!({"ids": [c], "type": "transform3D"})).unwrap();
    assert!(out["warnings"].as_array().is_some_and(|w| w.iter().any(|w| w.as_str().unwrap_or("").contains("Drop shadow"))), "{out}");
    assert!(s.doc().unwrap().node(f).unwrap().effects.is_empty(), "the parent keeps only 3D effects");
    s.undo().unwrap();
    assert_eq!(s.doc().unwrap().node(f).unwrap().effects.len(), 1, "undo restores the parent's effect");
    assert!(s.doc().unwrap().node(c).unwrap().effects.is_empty());
}
