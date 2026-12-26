//! Effects through the session: adding every kind by name, editing noise/texture/glass, scaling,
//! inspecting and generated CSS.

use serde_json::json;

use crate::Session;
use crate::codegen::{CodeLang, code_for};
use crate::params::id_of;
use figcraft_doc::{Effect, EffectKind, Glass, NoiseMode};

fn rect(s: &mut Session) -> figcraft_doc::NodeId {
    id_of(&s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 100, "height": 60})).unwrap()["id"]).unwrap()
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
    assert_eq!(labels, vec!["Drop shadow", "Inner shadow", "Layer blur", "Background blur", "Noise", "Texture", "Glass", "Shader", "Glass"]);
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
    for ty in ["innerShadow", "layerBlur", "backgroundBlur", "noise", "texture", "glass", "shader"] {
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
    for ty in ["noise", "texture", "glass", "shader"] {
        s.execute("effect.add", &json!({"ids": [r], "type": ty})).unwrap();
    }
    s.execute("transform.scale", &json!({"ids": [r], "factor": 2})).unwrap();
    let n = s.doc().unwrap().node(r).unwrap();
    let EffectKind::Noise(nz) = &n.effects[0].kind else { panic!() };
    let EffectKind::Texture(t) = &n.effects[1].kind else { panic!() };
    let EffectKind::Glass(g) = &n.effects[2].kind else { panic!() };
    let EffectKind::Shader(sh) = &n.effects[3].kind else { panic!() };
    let (d, dsh) = (Glass::default(), figcraft_doc::Shader::default());
    assert_eq!((nz.size, t.size, t.radius, g.depth, g.frost), (1.0, 1.0, 8.0, d.depth * 2.0, d.frost * 2.0));
    assert_eq!(sh.scale, dsh.scale * 2.0, "the pattern scales with the layer");
    // Unitless values stay.
    assert_eq!((g.refraction, nz.density, sh.angle), (d.refraction, 0.5, dsh.angle));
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
fn generated_css_says_a_shader_is_left_out() {
    let mut s = Session::new();
    let r = rect(&mut s);
    s.execute("effect.add", &json!({"ids": [r], "type": "dropShadow"})).unwrap();
    let before = code_for(s.doc().unwrap(), r, CodeLang::Css);
    assert!(!before.contains("left out"), "{before}");
    s.execute("effect.add", &json!({"ids": [r], "type": "shader"})).unwrap();
    let css = code_for(s.doc().unwrap(), r, CodeLang::Css);
    assert!(css.contains("Shader effect left out"), "{css}");
    // What CSS can draw is still there.
    assert!(css.contains("box-shadow:"), "{css}");
    // A hidden shader draws nothing: nothing to report.
    s.execute("effect.set", &json!({"ids": [r], "index": 1, "effect": {"type": "shader", "visible": false}})).unwrap();
    assert!(!code_for(s.doc().unwrap(), r, CodeLang::Css).contains("left out"));
}

#[test]
fn generated_markup_says_a_shader_is_left_out() {
    let mut s = Session::new();
    let r = rect(&mut s);
    for lang in [CodeLang::Html, CodeLang::React] {
        assert!(!code_for(s.doc().unwrap(), r, lang).contains("left out"), "{lang:?}");
    }
    s.execute("effect.add", &json!({"ids": [r], "type": "shader"})).unwrap();
    for lang in [CodeLang::Html, CodeLang::React] {
        let code = code_for(s.doc().unwrap(), r, lang);
        assert!(code.contains("Shader effect left out"), "{lang:?}: {code}");
    }
}

#[test]
fn shader_code_that_cant_be_drawn_is_kept_and_reported() {
    let mut s = Session::new();
    let r = rect(&mut s);
    let good = s.execute("effect.add", &json!({"ids": [r], "effect": {"type": "shader", "pattern": "code", "source": "fract(x)"}})).unwrap();
    assert!(good.get("warnings").is_none(), "{good}");
    let long = vec!["x"; 300].join(" + ");
    for (cmd, source, says) in [("effect.set", "sin(x", "character 5"), ("effect.add", long.as_str(), "steps for every pixel")] {
        let mut p = json!({"ids": [r], "effect": {"type": "shader", "pattern": "code", "source": source}});
        if cmd == "effect.set" {
            p["index"] = json!(0);
        }
        let reply = s.execute(cmd, &p).unwrap();
        let warning = reply["warnings"][0].as_str().unwrap_or_default();
        assert!(warning.contains(says), "{cmd}: {reply}");
    }
    assert_eq!(s.doc().unwrap().node(r).unwrap().effects.len(), 2);
    // A whole effect list set at once says the same, per shader.
    let shader = |source: &str| json!({"type": "shader", "pattern": "code", "source": source});
    let reply = s.execute("node.set", &json!({"ids": [r], "props": {"effects": [shader("fract(x)"), shader("sin(x"), shader(&long)]}})).unwrap();
    let warnings: Vec<&str> = reply["warnings"].as_array().into_iter().flatten().filter_map(|w| w.as_str()).collect();
    assert_eq!(warnings.len(), 2, "{reply}");
    assert!(warnings[0].contains("character 5") && warnings[1].contains("steps for every pixel"), "{reply}");
    assert!(s.execute("node.set", &json!({"ids": [r], "props": {"effects": [shader("fract(x)")]}})).unwrap().get("warnings").is_none());
}

#[test]
fn scaling_a_shader_starts_from_the_period_it_draws() {
    // A period below the range draws at its smallest: doubled, it draws twice that.
    let mut s = Session::new();
    let r = rect(&mut s);
    s.execute("effect.add", &json!({"ids": [r], "effect": {"type": "shader", "scale": 0.1}})).unwrap();
    s.execute("transform.scale", &json!({"ids": [r], "factor": 2})).unwrap();
    let EffectKind::Shader(sh) = &s.doc().unwrap().node(r).unwrap().effects[0].kind else { panic!() };
    let (lo, hi) = figcraft_doc::Shader::SCALE_RANGE;
    assert_eq!(sh.scale, lo * 2.0);
    // A huge layer scale stays in range.
    s.execute("transform.scale", &json!({"ids": [r], "factor": 1e6})).unwrap();
    let EffectKind::Shader(sh) = &s.doc().unwrap().node(r).unwrap().effects[0].kind else { panic!() };
    assert_eq!(sh.scale, hi);
}

#[test]
fn inspect_and_css_show_the_new_effects() {
    let mut s = Session::new();
    let r = rect(&mut s);
    for ty in ["noise", "texture", "glass", "shader"] {
        s.execute("effect.add", &json!({"ids": [r], "type": ty})).unwrap();
    }
    let doc = s.doc().unwrap();
    let sections = crate::devinspect::properties(doc, r);
    let fx = sections.iter().find(|s| s.title == "Effects").unwrap();
    let labels: Vec<&str> = fx.rows.iter().map(|p| p.label.as_str()).collect();
    assert_eq!(labels, vec!["Noise", "Texture", "Glass", "Shader"]);
    assert!(fx.rows[2].value.contains("refraction 80%"), "{}", fx.rows[2].value);
    assert!(fx.rows[3].value.starts_with("Waves "), "{}", fx.rows[3].value);
    let css = code_for(doc, r, CodeLang::Css);
    assert!(css.contains("backdrop-filter: blur(2px);"), "{css}");
    // Glass past the range draws at its most: that is what shows.
    s.execute("effect.set", &json!({"ids": [r], "index": 2, "effect": {"type": "glass", "saturation": 8}})).unwrap();
    let sections = crate::devinspect::properties(s.doc().unwrap(), r);
    let fx = sections.iter().find(|s| s.title == "Effects").unwrap();
    assert!(fx.rows[2].value.ends_with(" saturation 400%"), "{}", fx.rows[2].value);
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

/// Dev mode and CSS show how colourful a background blur makes what it blurs, where it changes it.
#[test]
fn inspect_and_css_show_a_background_blurs_saturation() {
    let mut s = Session::new();
    let r = rect(&mut s);
    s.execute("effect.add", &json!({"ids": [r], "type": "backgroundBlur"})).unwrap();
    for (saturation, row, css) in [(1.0, "10", "blur(5px);"), (1.8, "10 saturation 180%", "blur(5px) saturate(1.8);")] {
        s.execute("effect.set", &json!({"ids": [r], "index": 0, "effect": {"type": "backgroundBlur", "radius": 10, "saturation": saturation}}))
            .unwrap();
        let sections = crate::devinspect::properties(s.doc().unwrap(), r);
        assert_eq!(sections.iter().find(|s| s.title == "Effects").unwrap().rows[0].value, row);
        let code = code_for(s.doc().unwrap(), r, CodeLang::Css);
        assert!(code.contains(&format!("backdrop-filter: {css}")), "{code}");
    }
}
