//! `node.set` doesn't store what can't apply: auto layout keys go only to layers that can have auto
//! layout (the others are named in `warnings`, and with none of them the call is refused), and a
//! `fontStyle` the family lacks says which face draws instead.

use serde_json::{Value, json};

use crate::{EngineError, Session};

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

fn id(v: &Value) -> crate::NodeId {
    crate::params::id_of(v).unwrap()
}

fn bad_msg(r: crate::Result<Value>) -> String {
    match r {
        Err(EngineError::BadParams { msg, .. }) => msg,
        other => panic!("expected BadParams, got {other:?}"),
    }
}

#[test]
fn auto_layout_keys_on_layers_without_auto_layout_are_refused() {
    let mut s = Session::new();
    let t = id(&ex(&mut s, "node.create", json!({"type": "text", "text": "Hi"}))["id"]);
    let r = id(&ex(&mut s, "node.create", json!({"type": "rectangle"}))["id"]);
    for (target, key, value) in [(t, "gap", json!(8)), (r, "padding", json!(4)), (t, "mainAlign", json!("center")), (r, "wrap", json!(true))] {
        let msg = bad_msg(s.execute("node.set", &json!({"ids": [target], "props": {key: value}})));
        assert!(msg.contains(key) && msg.contains("auto layout"), "{msg}");
        assert!(s.doc().unwrap().node(target).unwrap().layout.is_none(), "no hidden auto layout on {target}");
    }
    // Frames still take them, with or without a layout mode first.
    let f = id(&ex(&mut s, "node.create", json!({"type": "frame"}))["id"]);
    let out = ex(&mut s, "node.set", json!({"ids": [f], "props": {"gap": 8, "padding": 4}}));
    assert_eq!(s.doc().unwrap().node(f).unwrap().layout.as_ref().map(|l| l.gap), Some(8.0));
    assert!(out.get("warnings").is_none(), "{out}");
}

#[test]
fn with_several_layers_the_frames_take_auto_layout_keys_and_the_others_are_named() {
    let mut s = Session::new();
    let f = id(&ex(&mut s, "node.create", json!({"type": "frame", "name": "Card"}))["id"]);
    let t = id(&ex(&mut s, "node.create", json!({"type": "text", "text": "Hi", "name": "Title"}))["id"]);
    let out = ex(&mut s, "node.set", json!({"ids": [f, t], "props": {"gap": 8, "opacity": 0.5}}));
    let doc = s.doc().unwrap();
    assert_eq!(doc.node(f).unwrap().layout.as_ref().map(|l| l.gap), Some(8.0));
    assert!(doc.node(t).unwrap().layout.is_none(), "no hidden auto layout on the text");
    assert_eq!(doc.node(t).unwrap().opacity, 0.5, "the text still gets the other keys");
    let w = out["warnings"][0].as_str().unwrap();
    assert!(w.contains("`gap`") && w.contains(&format!("{t} “Title”")) && w.contains("TEXT"), "{w}");
    // One undo step for all of it.
    ex(&mut s, "edit.undo", json!({}));
    assert!(s.doc().unwrap().node(f).unwrap().layout.as_ref().is_none_or(|l| l.gap != 8.0));
}

#[test]
fn a_font_style_draws_in_the_nearest_face_and_says_so_when_it_differs() {
    figcraft_text::scan_system_fonts();
    // Any installed family with a regular and a bold face and nothing heavier (CI machines differ).
    let pick = figcraft_text::family_names().into_iter().find_map(|f| {
        let st = figcraft_text::family_styles(&f);
        let has = |w: u16| st.iter().any(|x| figcraft_doc::style_weight(x) == w && !x.to_lowercase().contains("italic"));
        (has(400) && has(700) && !st.iter().any(|x| figcraft_doc::style_weight(x) > 700)).then_some((f, st))
    });
    let Some((family, styles)) = pick else { return };
    let mut s = Session::new();
    let t = id(&ex(&mut s, "node.create", json!({"type": "text", "text": "Hi", "props": {"fontFamily": family}}))["id"]);
    let set = |s: &mut Session, style: &str| ex(s, "node.set", json!({"ids": [t], "props": {"fontStyle": style}}));
    // Any spelling of a style it has, and names that resolve to the weight they ask for, say nothing.
    let bold = styles.iter().find(|x| figcraft_doc::style_weight(x) == 700).unwrap().clone();
    for style in [bold.clone(), bold.to_uppercase(), bold.replace(' ', ""), "Roman".into(), "Normal".into()] {
        let out = set(&mut s, &style);
        assert!(out.get("warnings").is_none(), "{style}: {out}");
    }
    // A heavier weight than the family has applies (as a text layer resolves it) and says which face draws.
    let out = set(&mut s, "Black");
    let w = out["warnings"][0].as_str().unwrap();
    assert!(w.contains(&family) && w.contains("`Black`") && w.contains("nearest"), "{w}");
    assert_eq!(s.doc().unwrap().node(t).unwrap().kind.text().unwrap().spans()[0].2.font_style, "Black");
    // A family that isn't installed keeps any style name (files from elsewhere name theirs): one
    // warning names the family (#2935), and the fallback's face when it lacks that weight (#3447).
    let out = ex(&mut s, "node.set", json!({"ids": [t], "props": {"fontFamily": "No Such Family 7f3a", "fontStyle": "Hairline"}}));
    let w = out["warnings"].as_array().unwrap();
    let text = w[0].as_str().unwrap();
    assert!(w.len() == 1 && text.contains("isn't installed") && !text.contains("`Hairline`"), "{out}");
    let fallback = figcraft_text::find_face("No Such Family 7f3a", "Hairline").unwrap();
    assert_eq!(text.contains(&format!("in {} (Hairline not available)", fallback.style)), !fallback.draws_style("Hairline"), "{text}");
}

#[test]
fn a_missing_familys_warning_follows_the_style_its_text_ends_up_in() {
    // #3447: the style the text is set in once the call applies, however the call reached it: a
    // `fontWeight`, a style kept from before, or a style change alone. Which faces the fallback has
    // differs by machine; `fontdb_names_tests` covers `draws_style` with faces of known styles.
    figcraft_text::scan_system_fonts();
    const MISSING: &str = "No Such Family 3447";
    let mut s = Session::new();
    let t = id(&ex(&mut s, "node.create", json!({"type": "text", "text": "Hi", "props": {"fontStyle": "Bold"}}))["id"]);
    let style = |s: &Session| s.doc().unwrap().node(t).unwrap().kind.text().unwrap().spans()[0].2.font_style.clone();
    let check = |s: &mut Session, props: Value| {
        let out = ex(s, "node.set", json!({"ids": [t], "props": props}));
        let w: Vec<&str> = out["warnings"].as_array().map(|w| w.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
        let missing: Vec<&&str> = w.iter().filter(|w| w.contains(MISSING) && w.contains("isn't installed")).collect();
        assert_eq!(missing.len(), 1, "{props}: {out}");
        let st = style(s);
        let drawn = figcraft_text::find_face(MISSING, &st).unwrap();
        assert_eq!(missing[0].contains(&format!("({st} not available)")), !drawn.draws_style(&st), "{props}: {out}");
    };
    // A Bold layer moved to a missing family keeps Bold.
    check(&mut s, json!({"fontFamily": MISSING}));
    assert_eq!(style(&s), "Bold");
    check(&mut s, json!({"fontStyle": "Black Italic"}));
    check(&mut s, json!({"fontWeight": 100}));
    assert_ne!(style(&s), "Black Italic");
}

#[test]
fn a_font_family_that_isnt_installed_says_so_and_where_to_get_it() {
    figcraft_text::scan_system_fonts();
    let mut s = Session::new();
    let create = |s: &mut Session, family: &str| ex(s, "node.create", json!({"type": "text", "text": "Hi", "props": {"fontFamily": family}}));
    // No source has it: the warning says so, from `node.create` and from `node.set` alike, and the
    // family is kept (a file may need a font this computer lacks).
    let out = create(&mut s, "Robotoo 7f3a");
    let w = out["warnings"][0].as_str().unwrap();
    assert!(w.contains("Robotoo 7f3a") && w.contains("isn't installed") && w.contains("No font source"), "{w}");
    let t = id(&out["id"]);
    let out = ex(&mut s, "node.set", json!({"ids": [t], "props": {"fontFamily": "Robotoo 7f3b"}}));
    let w = out["warnings"][0].as_str().unwrap();
    assert!(w.contains("Robotoo 7f3b") && w.contains("No font source"), "{w}");
    assert_eq!(s.doc().unwrap().node(t).unwrap().kind.text().unwrap().spans()[0].2.font_family, "Robotoo 7f3b");
    // A family the font store has names its source and the download, which waits for the user to
    // allow downloads (the tests' store never has them on).
    if let Some(family) = crate::fonts::downloadable("").into_iter().next() {
        let w = create(&mut s, &family)["warnings"][0].as_str().unwrap().to_string();
        let src = crate::fonts::source(&family).unwrap();
        assert!(w.contains(&src) && w.contains("font.download") && w.contains("ask the user"), "{w}");
    }
    // An installed family says nothing.
    if let Some(family) = figcraft_text::family_names().into_iter().next() {
        assert!(create(&mut s, &family).get("warnings").is_none());
    }
}

#[test]
fn creating_text_in_a_font_style_the_family_lacks_says_so_as_node_set_does() {
    figcraft_text::scan_system_fonts();
    // Any installed family with a regular and a bold face and nothing heavier (CI machines differ).
    let pick = figcraft_text::family_names().into_iter().find_map(|f| {
        let st = figcraft_text::family_styles(&f);
        let has = |w: u16| st.iter().any(|x| figcraft_doc::style_weight(x) == w && !x.to_lowercase().contains("italic"));
        (has(400) && has(700) && !st.iter().any(|x| figcraft_doc::style_weight(x) > 700)).then_some((f, st))
    });
    let Some((family, styles)) = pick else { return };
    let mut s = Session::new();
    let asked = || json!({"fontFamily": family, "fontStyle": "Black"});
    // `node.create` warns the same as `node.set` does.
    let out = ex(&mut s, "node.create", json!({"type": "text", "text": "Hi", "props": asked()}));
    let w = out["warnings"][0].as_str().unwrap();
    assert!(w.contains(&family) && w.contains("`Black`") && w.contains("nearest"), "{w}");
    // `text.create` says so too.
    let out = ex(&mut s, "text.create", json!({"text": "Hi", "props": asked()}));
    let w = out["warnings"][0].as_str().unwrap();
    assert!(w.contains(&family) && w.contains("`Black`") && w.contains("nearest"), "{w}");
    // So does a `command.batch` step, at the step that creates the text.
    let out =
        ex(&mut s, "command.batch", json!({"commands": [{"command": "node.create", "params": {"type": "text", "text": "Hi", "props": asked()}}]}));
    let w = out[0]["warnings"][0].as_str().unwrap();
    assert!(w.contains(&family) && w.contains("`Black`") && w.contains("nearest"), "{w}");
    // A style the family has says nothing, and the result is `{id}` alone as before.
    let bold = styles.iter().find(|x| figcraft_doc::style_weight(x) == 700).unwrap().clone();
    let out = ex(&mut s, "node.create", json!({"type": "text", "text": "Hi", "props": {"fontFamily": family, "fontStyle": bold}}));
    assert!(out.get("warnings").is_none(), "{out}");
    assert_eq!(out.as_object().unwrap().len(), 1, "{out}");
    // A layer without text says nothing either.
    let out = ex(&mut s, "node.create", json!({"type": "rectangle", "props": {"fill": "#FF0000"}}));
    assert!(out.get("warnings").is_none(), "{out}");
    assert_eq!(out.as_object().unwrap().len(), 1, "{out}");
}

#[test]
fn a_refused_call_changes_nothing() {
    let mut s = Session::new();
    let t = id(&ex(&mut s, "node.create", json!({"type": "text", "text": "Hi"}))["id"]);
    let before = s.doc().unwrap().node(t).unwrap().fills.clone();
    // `fill` comes before `gap` (keys apply in order), so this checks the rollback.
    assert!(s.execute("node.set", &json!({"ids": [t], "props": {"fill": "#FF0000", "gap": 8}})).is_err());
    assert_eq!(s.doc().unwrap().node(t).unwrap().fills, before);
}
