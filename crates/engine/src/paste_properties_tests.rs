//! Copy properties and Paste properties (Alt+Cmd/Ctrl+C and V) carry what a layer's look comes
//! from as well as its values: its colour, effect and grid styles, the variables bound to what is
//! copied and a frame's layout grids. A link the file pasted into doesn't have is left out.

use figcraft_doc::{LayoutGrid, NodeId};
use serde_json::{Value, json};

use crate::Session;

fn id(v: Value) -> NodeId {
    NodeId(v["id"].as_u64().unwrap())
}

fn frame(s: &mut Session, x: f64) -> NodeId {
    id(s.execute("frame.create", &json!({"x": x, "y": 0, "width": 100, "height": 100})).unwrap())
}

fn copy_onto(s: &mut Session, from: NodeId, to: NodeId) {
    s.execute("edit.copyProperties", &json!({"id": from})).unwrap();
    s.execute("edit.pasteProperties", &json!({"ids": [to]})).unwrap();
}

#[test]
fn layer_copy_supplies_both_paste_commands() {
    let mut s = Session::new();
    let (target, first, second) = (frame(&mut s, 0.0), frame(&mut s, 200.0), frame(&mut s, 400.0));
    s.execute("node.set", &json!({"id": second, "props": {"opacity": 0.25}})).unwrap();
    let page = s.page().unwrap();
    s.set_selection(vec![second, first]);
    s.execute("edit.copy", &json!({})).unwrap();
    s.execute("node.set", &json!({"id": second, "props": {"opacity": 1.0}})).unwrap();

    s.execute("edit.pasteProperties", &json!({"id": target})).unwrap();
    assert_eq!(s.doc().unwrap().get(target).unwrap().opacity, 0.25);
    s.execute("edit.paste", &json!({"parent": page})).unwrap();
    let pasted = s.selection();
    assert_eq!(pasted.len(), 2);
    assert!(pasted.iter().any(|id| s.doc().unwrap().get(*id).unwrap().opacity == 0.25));
}

#[test]
fn a_frame_pastes_its_styles_variables_and_layout_grids() {
    let mut s = Session::new();
    let (a, b, c) = (frame(&mut s, 0.0), frame(&mut s, 200.0), frame(&mut s, 400.0));
    s.execute("variable.createCollection", &json!({"name": "Tokens"})).unwrap();
    for (name, value) in [("surface", "#FF0000"), ("other", "#0000FF")] {
        s.execute("variable.create", &json!({"collection": "Tokens", "name": name, "type": "color", "value": value})).unwrap();
    }
    s.execute("variable.create", &json!({"collection": "Tokens", "name": "radius", "type": "number", "value": 16})).unwrap();
    s.execute("variable.bind", &json!({"ids": [a], "field": "fills/0/color", "variable": "surface"})).unwrap();
    s.execute("variable.bind", &json!({"ids": [a], "field": "cornerRadius", "variable": "radius"})).unwrap();
    s.execute("node.set", &json!({"ids": [a], "props": {"grids": [serde_json::to_value(LayoutGrid::default()).unwrap()]}})).unwrap();
    // B is bound to another colour, which the paste replaces.
    s.execute("variable.bind", &json!({"ids": [b], "field": "fills/0/color", "variable": "other"})).unwrap();
    let shadow = s.execute("style.create", &json!({"type": "effect", "name": "Shadow", "value": [{"type": "dropShadow"}]})).unwrap()["id"].clone();
    let green = s.execute("style.create", &json!({"type": "paint", "name": "Green", "value": "#00FF00"})).unwrap()["id"].clone();
    s.execute("style.apply", &json!({"ids": [c], "style": green})).unwrap();
    s.execute("style.apply", &json!({"ids": [c], "style": shadow})).unwrap();

    copy_onto(&mut s, a, b);
    let (na, nb) = (s.doc().unwrap().node(a).unwrap().clone(), s.doc().unwrap().node(b).unwrap().clone());
    assert_eq!(nb.bound.get("fills/0/color"), na.bound.get("fills/0/color"), "the fill follows the same variable");
    assert_eq!(nb.bound.get("cornerRadius"), na.bound.get("cornerRadius"), "and so do the corners");
    assert_eq!(nb.corners.radii, [16.0; 4]);
    assert_eq!(nb.grids, na.grids, "a frame's layout grids come along");

    copy_onto(&mut s, c, a);
    let (na, nc) = (s.doc().unwrap().node(a).unwrap().clone(), s.doc().unwrap().node(c).unwrap().clone());
    assert_eq!(na.styles.fill, nc.styles.fill, "the fill style is linked");
    assert!(nc.styles.effect.is_some() && na.styles.effect == nc.styles.effect, "the effect style too");
    assert!(!na.bound.contains_key("fills/0/color"), "the style replaces the fill's variable");
    assert!(!na.bound.contains_key("cornerRadius"), "C's corners aren't bound, so A's aren't any more");
    assert!(na.grids.is_empty(), "nor has it layout grids");
    assert_eq!(na.fills, nc.fills);
}

#[test]
fn links_another_file_lacks_paste_as_values() {
    let mut s = Session::new();
    let a = frame(&mut s, 0.0);
    s.execute("variable.createCollection", &json!({"name": "Tokens"})).unwrap();
    s.execute("variable.create", &json!({"collection": "Tokens", "name": "surface", "type": "color", "value": "#FF0000"})).unwrap();
    s.execute("variable.bind", &json!({"ids": [a], "field": "fills/0/color", "variable": "surface"})).unwrap();
    let st = s.execute("style.create", &json!({"type": "paint", "name": "Line", "value": "#00FF00"})).unwrap()["id"].clone();
    s.execute("node.set", &json!({"ids": [a], "props": {"strokes": [{"type": "solid", "color": "#000000"}]}})).unwrap();
    s.execute("style.apply", &json!({"ids": [a], "style": st, "target": "stroke"})).unwrap();
    s.execute("edit.copyProperties", &json!({"id": a})).unwrap();
    let copied = s.doc().unwrap().node(a).unwrap().clone();
    s.execute("file.new", &json!({})).unwrap();
    let b = frame(&mut s, 0.0);
    // This file's own style and variable come out with the copied ids: they are not the copied ones.
    s.execute("variable.createCollection", &json!({"name": "Theirs"})).unwrap();
    s.execute("variable.create", &json!({"collection": "Theirs", "name": "ink", "type": "color", "value": "#0000FF"})).unwrap();
    s.execute("style.create", &json!({"type": "paint", "name": "Ink", "value": "#0000FF"})).unwrap();
    let doc = s.doc().unwrap();
    let vid = copied.bound["fills/0/color"].as_str();
    assert!(doc.style(st.as_str().unwrap()).is_some() && doc.variables.get_by_id(vid).is_some(), "the ids are taken here");
    s.execute("edit.pasteProperties", &json!({"ids": [b]})).unwrap();
    let nb = s.doc().unwrap().node(b).unwrap();
    assert_eq!((nb.fills.clone(), nb.strokes.clone()), (copied.fills, copied.strokes), "the values arrive");
    assert!(nb.bound.is_empty() && nb.styles.fill.is_none() && nb.styles.stroke.is_none(), "{:?} {:?}", nb.bound, nb.styles);
}

#[test]
fn a_missing_style_unlinks_the_layers_own() {
    let mut s = Session::new();
    let (a, b) = (frame(&mut s, 0.0), frame(&mut s, 200.0));
    // B's own style gives the same colour, so the paste changes no value that would unlink it.
    let gone = s.execute("style.create", &json!({"type": "paint", "name": "Gone", "value": "#00FF00"})).unwrap()["id"].clone();
    let own = s.execute("style.create", &json!({"type": "paint", "name": "Own", "value": "#00FF00"})).unwrap()["id"].clone();
    s.execute("style.apply", &json!({"ids": [a], "style": gone, "target": "stroke"})).unwrap();
    s.execute("style.apply", &json!({"ids": [b], "style": own, "target": "stroke"})).unwrap();
    s.execute("edit.copyProperties", &json!({"id": a})).unwrap();
    s.execute("style.delete", &json!({"style": gone})).unwrap();

    s.execute("edit.pasteProperties", &json!({"ids": [b]})).unwrap();
    let nb = s.doc().unwrap().node(b).unwrap();
    assert!(nb.styles.stroke.is_none(), "A's strokes had no style here, so B's aren't linked: {:?}", nb.styles);
}

#[test]
fn a_binding_on_what_the_copy_doesnt_carry_stays() {
    let mut s = Session::new();
    let a = frame(&mut s, 0.0);
    let t = id(s.execute("text.create", &json!({"text": "Hi", "x": 0, "y": 200})).unwrap());
    s.execute("variable.createCollection", &json!({"name": "Tokens"})).unwrap();
    s.execute("variable.create", &json!({"collection": "Tokens", "name": "body", "type": "number", "value": 18})).unwrap();
    s.execute("variable.bind", &json!({"ids": [t], "field": "fontSize", "variable": "body"})).unwrap();
    let before = s.doc().unwrap().node(t).unwrap().bound.get("fontSize").cloned();

    copy_onto(&mut s, a, t);
    let nt = s.doc().unwrap().node(t).unwrap();
    assert!(before.is_some() && nt.bound.get("fontSize") == before.as_ref(), "a frame carries no font size: {:?}", nt.bound);
}

#[test]
fn text_being_edited_takes_the_copy_on_the_selected_chars_or_the_run_at_the_caret() {
    for agent in [None, Some("designer")] {
        check_paste_undo(agent);
    }
}

fn check_paste_undo(agent: Option<&str>) {
    let mut s = Session::new();
    let label = id(s.execute("text.create", &json!({"text": "Label", "x": 0, "y": 0})).unwrap());
    s.execute("node.set", &json!({"ids": [label], "props": {"fontStyle": "Bold", "fontSize": 24}})).unwrap();
    let t = id(s.execute("text.create", &json!({"text": "one two three", "x": 0, "y": 100})).unwrap());
    s.execute("node.set", &json!({"ids": [t], "props": {"fontSize": 40, "start": 8, "end": 13}})).unwrap();
    s.execute("edit.copyProperties", &json!({"id": label})).unwrap();
    let look = |s: &Session, i: usize| {
        let st = s.doc().unwrap().node(t).unwrap().kind.text().unwrap().style_at(i).clone();
        (st.font_style, st.font_size)
    };
    let (plain, big) = (look(&s, 0), look(&s, 10));
    let bold = ("Bold".to_string(), 24.0);

    s.execute("text.edit.begin", &json!({"id": t, "caret": 0})).unwrap();
    s.execute("text.edit.selectWord", &json!({"index": 5})).unwrap();
    let depth = s.undo_depth().0;
    s.execute_as(agent, "edit.pasteProperties", &json!({})).unwrap();
    assert_eq!((look(&s, 3), look(&s, 4), look(&s, 6), look(&s, 7)), (plain.clone(), bold.clone(), bold.clone(), plain.clone()), "only the word");
    assert_eq!(look(&s, 10), big);

    s.execute("text.edit.caret", &json!({"index": 10})).unwrap();
    s.execute_as(agent, "edit.pasteProperties", &json!({})).unwrap();
    assert_eq!(s.undo_depth().0, depth + 2, "one undo step per paste");
    assert_eq!((look(&s, 7), look(&s, 8), look(&s, 12)), (plain.clone(), bold.clone(), bold.clone()), "only the run at the caret");

    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!((look(&s, 5), look(&s, 10)), (bold, big.clone()), "each paste is its own step");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!((look(&s, 5), look(&s, 10)), (plain, big));
}

/// A text layer reading `chars`, being edited with chars `a..b` selected (a collapsed caret when
/// they're equal), after copying the properties of `label`.
fn editing(s: &mut Session, label: NodeId, chars: &str, a: usize, b: usize) -> NodeId {
    let t = id(s.execute("text.create", &json!({"text": chars, "x": 0, "y": 100})).unwrap());
    s.execute("edit.copyProperties", &json!({"id": label})).unwrap();
    s.execute("text.edit.begin", &json!({"id": t, "caret": a})).unwrap();
    s.execute("text.edit.caret", &json!({"index": b, "extend": true})).unwrap();
    t
}

fn style_at(s: &Session, t: NodeId, i: usize) -> figcraft_doc::TextStyle {
    s.doc().unwrap().node(t).unwrap().kind.text().unwrap().style_at(i).clone()
}

#[test]
fn a_pasted_size_sticks_on_chars_of_a_text_bound_to_a_size() {
    let mut s = Session::new();
    let label = id(s.execute("text.create", &json!({"text": "Label", "x": 0, "y": 0, "props": {"fontSize": 24}})).unwrap());
    s.execute("variable.createCollection", &json!({"name": "Tokens"})).unwrap();
    s.execute("variable.create", &json!({"collection": "Tokens", "name": "body", "type": "number", "value": 18})).unwrap();
    let t = id(s.execute("text.create", &json!({"text": "one two three", "x": 0, "y": 100})).unwrap());
    s.execute("variable.bind", &json!({"ids": [t], "field": "fontSize", "variable": "body"})).unwrap();
    s.execute("edit.copyProperties", &json!({"id": label})).unwrap();
    s.execute("text.edit.begin", &json!({"id": t, "caret": 4})).unwrap();
    s.execute("text.edit.caret", &json!({"index": 7, "extend": true})).unwrap();

    s.execute("edit.pasteProperties", &json!({})).unwrap();
    assert!(style_at(&s, t, 5).font_size > style_at(&s, t, 0).font_size, "the word takes the copied size");
    assert_eq!(style_at(&s, t, 0).font_size, style_at(&s, t, 10).font_size, "the rest keeps the variable's");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(style_at(&s, t, 5).font_size, style_at(&s, t, 0).font_size);
    assert!(s.doc().unwrap().node(t).unwrap().bound.contains_key("fontSize"), "undo gives the binding back");
}

#[test]
fn chars_take_the_fill_the_copied_texts_characters_show() {
    let mut s = Session::new();
    let label = id(s.execute("text.create", &json!({"text": "Red", "x": 0, "y": 0})).unwrap());
    // Coloured with all its characters selected: its chars are red, its layer fill isn't.
    s.execute("node.set", &json!({"ids": [label], "props": {"textFills": [{"type": "solid", "color": "#FF0000"}], "start": 0, "end": 3}})).unwrap();
    let layer_fill = s.doc().unwrap().node(label).unwrap().fills.clone();
    let red = style_at(&s, label, 0).fills;
    assert!(red.is_some() && red.as_ref() != Some(&layer_fill));
    let t = editing(&mut s, label, "one two", 4, 7);

    s.execute("edit.pasteProperties", &json!({})).unwrap();
    assert_eq!(style_at(&s, t, 5).fills, red, "the word shows the label's red");
    assert_ne!(style_at(&s, t, 0).fills, red, "its neighbours keep their own fill");
}

#[test]
fn malformed_targets_are_refused_while_editing_text() {
    let mut s = Session::new();
    let label = id(s.execute("text.create", &json!({"text": "Label", "x": 0, "y": 0, "props": {"fontSize": 24}})).unwrap());
    let t = editing(&mut s, label, "one two", 4, 7);
    let before = style_at(&s, t, 5);
    let steps = s.ds().unwrap().history.undo.len();
    assert!(s.execute("edit.pasteProperties", &json!({"ids": ["invalid", t.0]})).is_err());
    assert_eq!(style_at(&s, t, 5), before, "the text is as it was");
    assert_eq!(s.ds().unwrap().history.undo.len(), steps, "and so is the history");
}

/// A big bold label's properties copied, and two variants' centred "Go" labels edited together.
/// Returns the labels.
fn variant_labels(s: &mut Session) -> Vec<NodeId> {
    let label = id(s.execute("text.create", &json!({"text": "Label", "x": 0, "y": 300, "props": {"fontStyle": "Bold", "fontSize": 48}})).unwrap());
    s.execute("edit.copyProperties", &json!({"id": label})).unwrap();
    let mut variants = Vec::new();
    let mut texts = Vec::new();
    for (k, size) in ["S", "L"].into_iter().enumerate() {
        let f = id(s
            .execute("frame.create", &json!({"x": k as f64 * 200.0, "y": 0, "width": 120, "height": 40, "name": format!("Size={size}")}))
            .unwrap());
        texts.push(id(s
            .execute("text.create", &json!({"text": "Go", "x": 10, "y": 10, "parent": f, "props": {"name": "Label", "textAlign": "center"}}))
            .unwrap()));
        variants.push(id(s.execute("component.create", &json!({"ids": [f]})).unwrap()));
    }
    s.execute("component.combineVariants", &json!({"ids": variants})).unwrap();
    s.execute("component.multiEditVariants", &json!({"on": true})).unwrap();
    texts
}

#[test]
fn the_run_at_the_caret_stays_in_its_variant() {
    let mut s = Session::new();
    let texts = variant_labels(&mut s);
    let plain = style_at(&s, texts[1], 0);
    let at = |s: &Session, t: NodeId| s.doc().unwrap().node(t).unwrap().transform;
    let (place, place_s) = (at(&s, texts[1]), at(&s, texts[0]));

    s.execute("text.edit.begin", &json!({"id": texts[0], "caret": 1})).unwrap();
    s.execute("edit.pasteProperties", &json!({})).unwrap();
    assert_eq!(style_at(&s, texts[0], 0).font_style, "Bold", "the run at the caret takes the copy");
    if laid_out(&s, texts[0]) {
        assert_ne!(at(&s, texts[0]), place_s, "the bigger centred text grew about its middle");
    }
    assert_eq!((style_at(&s, texts[1], 0), at(&s, texts[1])), (plain.clone(), place), "the other variant's text is its own, where it was");
    s.execute("edit.undo", &json!({})).unwrap();
    s.execute("edit.redo", &json!({})).unwrap();
    assert_eq!(style_at(&s, texts[0], 0).font_style, "Bold");
    assert_eq!((style_at(&s, texts[1], 0), at(&s, texts[1])), (plain, place), "through undo and redo");
}

#[test]
fn typing_before_a_paste_reaches_the_other_variant() {
    let mut s = Session::new();
    let texts = variant_labels(&mut s);
    let plain = style_at(&s, texts[1], 0);
    let chars = |s: &Session, t: NodeId| s.doc().unwrap().node(t).unwrap().kind.text().unwrap().characters.clone();

    s.execute("text.edit.begin", &json!({"id": texts[0], "caret": 2})).unwrap();
    s.execute("text.edit.insert", &json!({"text": "!"})).unwrap();
    s.execute("text.edit.caret", &json!({"index": 0, "extend": true})).unwrap();
    s.execute("edit.pasteProperties", &json!({})).unwrap();
    assert!(s.ds().unwrap().text_edit.is_some(), "editing goes on");
    s.execute("text.edit.end", &json!({})).unwrap();
    assert_eq!(chars(&s, texts[1]), chars(&s, texts[0]), "the typing went over");
    assert_eq!(style_at(&s, texts[0], 0).font_style, "Bold");
    assert_eq!(style_at(&s, texts[1], 0), plain, "the paste stayed in its variant");
}

#[test]
fn a_run_over_the_whole_label_is_the_look_copied() {
    let mut s = Session::new();
    let label = id(s.execute("text.create", &json!({"text": "xLabel", "x": 0, "y": 0})).unwrap());
    s.execute("node.set", &json!({"ids": [label], "props": {"fontStyle": "Bold", "start": 1, "end": 6}})).unwrap();
    // The regular x goes: every char left is in the bold run.
    s.execute("text.edit.begin", &json!({"id": label, "caret": 1})).unwrap();
    s.execute("text.edit.key", &json!({"key": "Backspace"})).unwrap();
    s.execute("text.edit.end", &json!({})).unwrap();
    assert_eq!(style_at(&s, label, 0).font_style, "Bold");
    let t = editing(&mut s, label, "one two", 4, 7);
    s.execute("edit.pasteProperties", &json!({})).unwrap();
    assert_eq!(style_at(&s, t, 5).font_style, "Bold", "the word takes the look the label shows");
}

#[test]
fn a_fill_on_one_word_keeps_the_texts_size_variable() {
    let mut s = Session::new();
    let label = id(s.execute("text.create", &json!({"text": "Label", "x": 0, "y": 0, "props": {"fontSize": 18}})).unwrap());
    s.execute("node.set", &json!({"ids": [label], "props": {"fills": [{"type": "solid", "color": "#FF0000"}]}})).unwrap();
    s.execute("variable.createCollection", &json!({"name": "Tokens"})).unwrap();
    s.execute("variable.create", &json!({"collection": "Tokens", "name": "body", "type": "number", "value": 18})).unwrap();
    let t = id(s.execute("text.create", &json!({"text": "one two three", "x": 0, "y": 100})).unwrap());
    s.execute("variable.bind", &json!({"ids": [t], "field": "fontSize", "variable": "body"})).unwrap();
    s.execute("edit.copyProperties", &json!({"id": label})).unwrap();
    s.execute("text.edit.begin", &json!({"id": t, "caret": 4})).unwrap();
    s.execute("text.edit.caret", &json!({"index": 7, "extend": true})).unwrap();

    s.execute("edit.pasteProperties", &json!({})).unwrap();
    assert_ne!(style_at(&s, t, 5).fills, style_at(&s, t, 0).fills, "the word takes the label's fill");
    s.execute("text.edit.end", &json!({})).unwrap();
    s.execute("variable.set", &json!({"variable": "body", "value": 30})).unwrap();
    let sizes: Vec<f64> = [0, 5, 10].iter().map(|i| style_at(&s, t, *i).font_size).collect();
    assert_eq!(sizes, [30.0; 3], "every char still follows the variable");
}

#[test]
fn an_unlinked_copy_on_the_only_run_unlinks_the_layer() {
    let mut s = Session::new();
    let label = id(s.execute("text.create", &json!({"text": "Label", "x": 0, "y": 0})).unwrap());
    let st = s.execute("style.create", &json!({"type": "text", "name": "Body", "value": {"fontSize": 20}})).unwrap()["id"].clone();
    let t = id(s.execute("text.create", &json!({"text": "Linked", "x": 0, "y": 100})).unwrap());
    s.execute("style.apply", &json!({"ids": [t], "style": st})).unwrap();
    let linked = s.doc().unwrap().node(t).unwrap().styles.text.clone();
    assert!(linked.is_some());
    s.execute("edit.copyProperties", &json!({"id": label})).unwrap();
    s.execute("text.edit.begin", &json!({"id": t, "caret": 3})).unwrap();

    s.execute("edit.pasteProperties", &json!({})).unwrap();
    let n = s.doc().unwrap().node(t).unwrap();
    assert!(n.styles.text.is_none() && style_at(&s, t, 0).style_id.is_none(), "no shared style is left: {:?}", n.styles.text);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc().unwrap().node(t).unwrap().styles.text, linked, "undo gives the link back");
}

#[test]
fn the_same_paste_again_is_no_undo_step() {
    let mut s = Session::new();
    let label = id(s.execute("text.create", &json!({"text": "Label", "x": 0, "y": 0, "props": {"fontStyle": "Bold"}})).unwrap());
    let t = editing(&mut s, label, "one two", 4, 7);
    let plain = style_at(&s, t, 5);
    s.execute("edit.pasteProperties", &json!({})).unwrap();
    s.execute("edit.pasteProperties", &json!({})).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(style_at(&s, t, 5), plain, "one undo takes the paste back");
}

#[test]
fn longer_characters_keep_the_texts_size_variable() {
    let mut s = Session::new();
    s.execute("variable.createCollection", &json!({"name": "Tokens"})).unwrap();
    s.execute("variable.create", &json!({"collection": "Tokens", "name": "body", "type": "number", "value": 18})).unwrap();
    let t = id(s.execute("text.create", &json!({"text": "Go", "x": 0, "y": 0})).unwrap());
    s.execute("variable.bind", &json!({"ids": [t], "field": "fontSize", "variable": "body"})).unwrap();

    s.execute("node.set", &json!({"ids": [t], "props": {"characters": "Go further"}})).unwrap();
    assert!(s.doc().unwrap().node(t).unwrap().bound.contains_key("fontSize"), "new text changes no size");
    s.execute("variable.set", &json!({"variable": "body", "value": 30})).unwrap();
    assert_eq!((style_at(&s, t, 0).font_size, style_at(&s, t, 9).font_size), (30.0, 30.0), "the new text follows the variable");
}

#[test]
fn a_mixed_text_copies_the_layers_own_look() {
    let mut s = Session::new();
    let source = id(s.execute("text.create", &json!({"text": "Bold rest", "x": 0, "y": 0})).unwrap());
    s.execute("node.set", &json!({"ids": [source], "props": {"fontStyle": "Bold", "start": 0, "end": 4}})).unwrap();
    let target = id(s.execute("text.create", &json!({"text": "Target", "x": 0, "y": 100})).unwrap());
    copy_onto(&mut s, source, target);
    assert_eq!(style_at(&s, target, 0).font_style, style_at(&s, source, 6).font_style, "the opening word's bold isn't the layer's");
}

#[test]
fn at_the_start_of_a_run_the_paste_takes_the_run_typing_joins() {
    let mut s = Session::new();
    let label = id(s.execute("text.create", &json!({"text": "Label", "x": 0, "y": 0, "props": {"fontSize": 30}})).unwrap());
    s.execute("edit.copyProperties", &json!({"id": label})).unwrap();
    let t = id(s.execute("text.create", &json!({"text": "one two", "x": 0, "y": 100})).unwrap());
    s.execute("node.set", &json!({"ids": [t], "props": {"fontStyle": "Bold", "start": 4, "end": 7}})).unwrap();
    s.execute("text.edit.begin", &json!({"id": t, "caret": 4})).unwrap();

    s.execute("edit.pasteProperties", &json!({})).unwrap();
    assert_eq!(style_at(&s, t, 5).font_size, 30.0, "the bold word after the caret, as typing there would be");
    assert_ne!(style_at(&s, t, 2).font_size, 30.0, "not the regular text before it");
}

#[test]
fn an_image_fill_pasted_onto_chars_in_another_file_brings_its_image() {
    let mut s = Session::new();
    let label = id(s.execute("text.create", &json!({"text": "Label", "x": 0, "y": 0})).unwrap());
    let data = figcraft_doc::ImageData::new(std::sync::Arc::new(vec![1, 2, 3]), 2, 2);
    {
        let doc = s.doc_mut().unwrap();
        doc.images.insert("pic".into(), data.clone());
        doc.get_mut(label).unwrap().fills = vec![figcraft_color::Paint::image("pic", figcraft_color::ImageScaleMode::Fill)];
    }
    s.execute("edit.copyProperties", &json!({"id": label})).unwrap();
    s.execute("file.new", &json!({})).unwrap();
    let t = id(s.execute("text.create", &json!({"text": "one two", "x": 0, "y": 0})).unwrap());
    s.execute("text.edit.begin", &json!({"id": t, "caret": 4})).unwrap();
    s.execute("text.edit.caret", &json!({"index": 7, "extend": true})).unwrap();
    s.execute("edit.pasteProperties", &json!({})).unwrap();
    let fills = style_at(&s, t, 5).fills.unwrap_or_default();
    let key = match fills.first().map(|p| &p.kind) {
        Some(figcraft_color::PaintKind::Image(img)) => img.image.clone(),
        other => panic!("the word takes the image fill: {other:?}"),
    };
    assert_eq!(s.doc().unwrap().images.get(&key), Some(&data), "its image is in this file");
    assert!(style_at(&s, t, 0).fills.is_none(), "the other word keeps the layer's fill");
}

#[test]
fn a_pattern_fill_goes_on_chars_only_where_its_source_means_it() {
    let mut s = Session::new();
    let source = id(s.execute("text.create", &json!({"text": "Source", "x": 0, "y": 200})).unwrap());
    let label = id(s.execute("text.create", &json!({"text": "Label", "x": 0, "y": 0})).unwrap());
    s.execute("fill.pattern", &json!({"ids": [label], "source": source})).unwrap();
    let pattern = s.doc().unwrap().node(label).unwrap().fills.clone();
    let t = editing(&mut s, label, "one two", 4, 7);
    s.execute("edit.pasteProperties", &json!({})).unwrap();
    assert_eq!(style_at(&s, t, 5).fills, Some(pattern), "another layer's chars take the pattern");
    s.execute("text.edit.end", &json!({})).unwrap();

    s.execute("text.edit.begin", &json!({"id": source, "caret": 0})).unwrap();
    let before = style_at(&s, source, 0);
    assert!(s.execute("edit.pasteProperties", &json!({})).is_err(), "the source's chars would draw themselves");
    assert_eq!(style_at(&s, source, 0), before);
    s.execute("text.edit.end", &json!({})).unwrap();

    // In another file the source's id can name one of its own layers.
    s.execute("file.new", &json!({})).unwrap();
    let other = id(s.execute("text.create", &json!({"text": "Other", "x": 0, "y": 0})).unwrap());
    s.execute("text.edit.begin", &json!({"id": other, "caret": 0})).unwrap();
    assert!(s.execute("edit.pasteProperties", &json!({})).is_err(), "a pattern doesn't cross files");
    assert!(style_at(&s, other, 0).fills.is_none());
}

#[test]
fn a_pattern_whose_source_was_deleted_is_refused() {
    let mut s = Session::new();
    let source = id(s.execute("shape.rectangle", &json!({"x": 0, "y": 300, "width": 10, "height": 10})).unwrap());
    let label = id(s.execute("text.create", &json!({"text": "Label", "x": 0, "y": 0})).unwrap());
    s.execute("fill.pattern", &json!({"ids": [label], "source": source})).unwrap();
    let t = editing(&mut s, label, "one two", 4, 7);
    s.execute("text.edit.end", &json!({})).unwrap();
    s.execute("edit.delete", &json!({"ids": [source]})).unwrap();
    s.execute("text.edit.begin", &json!({"id": t, "caret": 4})).unwrap();
    s.execute("text.edit.caret", &json!({"index": 7, "extend": true})).unwrap();
    let before = style_at(&s, t, 5);
    assert!(s.execute("edit.pasteProperties", &json!({})).is_err(), "nothing would be drawn");
    assert_eq!(style_at(&s, t, 5), before, "the word keeps its fill");
}

/// Copy `props` as Copy properties would in the file in front.
fn copied(s: &mut Session, props: Value) {
    s.clipboard.props = Some(props);
    s.clipboard.props_source_doc = s.ds().unwrap().uid;
}

#[test]
fn pastes_on_a_blank_board_label_undo_one_at_a_time() {
    let mut s = crate::board_tests::board();
    let out = s.execute("board.sticky", &json!({"x": 0, "y": 0})).unwrap();
    let t = crate::board_tests::id(&out, "text");
    s.execute("text.edit.begin", &json!({"id": t})).unwrap();
    crate::textedit::insert(&mut s, " ").unwrap();
    copied(&mut s, json!({"fontSize": 30}));
    s.execute("edit.pasteProperties", &json!({})).unwrap();
    copied(&mut s, json!({"fontSize": 50}));
    s.execute("edit.pasteProperties", &json!({})).unwrap();
    assert_eq!(style_at(&s, t, 0).font_size, 50.0);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(style_at(&s, t, 0).font_size, 30.0, "the first undo brings back the first paste's look");
}

#[test]
fn pastes_on_an_emptied_label_a_slot_keeps_undo_one_at_a_time() {
    use crate::components::tests::{copy_of, ex, idv, kids};
    let mut s = Session::new();
    let (c, _, content, _) = crate::slot_tests::slot_card(&mut s);
    ex(&mut s, "component.editProperty", json!({"id": c, "name": "Content", "minItems": 1}));
    let i = idv(&ex(&mut s, "instance.create", json!({"component": c, "x": 400, "y": 0})));
    let slot = copy_of(&s, i, content);
    // A text drawn in the slot, then the slot's default content taken out: the text is all it holds.
    let b = s.doc().unwrap().world_bounds(slot).unwrap();
    s.set_tool(crate::tools::ToolId::Text);
    for kind in [crate::tools::PointerKind::Down, crate::tools::PointerKind::Up] {
        s.pointer(&crate::tools::PointerEvent::at(kind, b.x1 - 30.0, b.center().y, 1.0)).unwrap();
    }
    crate::textedit::insert(&mut s, "Hi").unwrap();
    crate::textedit::end(&mut s).unwrap();
    let typed = kids(&s, slot)[0];
    ex(&mut s, "edit.delete", json!({"ids": [typed]}));
    let t = kids(&s, slot)[0];
    // Emptied, as the slot's minimum keeps it when the edit ends.
    crate::textedit::begin(&mut s, t, None, false).unwrap();
    crate::textedit::key(&mut s, "Backspace", false, false, false).unwrap();
    copied(&mut s, json!({"fontSize": 30}));
    s.execute("edit.pasteProperties", &json!({})).unwrap();
    copied(&mut s, json!({"fontSize": 50}));
    s.execute("edit.pasteProperties", &json!({})).unwrap();
    assert_eq!(style_at(&s, t, 0).font_size, 50.0);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(style_at(&s, t, 0).font_size, 30.0, "the first undo brings back the first paste's look");
}

#[test]
fn just_after_a_mention_filling_the_label_the_mention_keeps_its_look() {
    let mut s = crate::board_tests::board();
    let out = s.execute("board.sticky", &json!({"x": 0, "y": 0})).unwrap();
    let t = crate::board_tests::id(&out, "text");
    crate::textedit::begin(&mut s, t, Some(0), false).unwrap();
    crate::textedit::insert(&mut s, "@ad").unwrap();
    s.execute("board.mention", &json!({"name": "Ada Lovelace"})).unwrap();
    // The space after the mention goes: the mention is all the label holds, the caret after it.
    crate::textedit::key(&mut s, "Backspace", false, false, false).unwrap();
    let td = s.doc().unwrap().node(t).unwrap().kind.text().unwrap().clone();
    assert_eq!(td.mentions().len(), 1);
    assert_eq!(s.ds().unwrap().text_edit.as_ref().map(|te| te.caret), Some(td.char_count()));
    let mention = style_at(&s, t, 0);
    copied(&mut s, json!({"fontSize": 40}));
    s.execute("edit.pasteProperties", &json!({})).unwrap();
    assert_eq!(style_at(&s, t, 0), mention, "typing there wouldn't take the mention's look: nor does the paste");
}

/// Whether text `t` lays out glyphs, so typing in it changes its size (CI has no fonts).
fn laid_out(s: &Session, t: NodeId) -> bool {
    figcraft_text::layout_node(s.doc().unwrap().node(t).unwrap()).is_some_and(|(l, _)| !l.glyphs.is_empty())
}

fn repeat_test_font() -> &'static str {
    const FAMILY: &str = "FigCraft Repeat Mono";
    static LOADED: std::sync::Once = std::sync::Once::new();
    LOADED.call_once(|| assert_eq!(figcraft_text::load_font_bytes(crate::text_behaviour_tests::synthetic_mono_font(FAMILY)), [FAMILY]));
    FAMILY
}

/// Text "a" with `line_height`, in a group repeated 1000 times down a column.
fn repeated_text(s: &mut Session, line_height: f64) -> NodeId {
    let t = id(s
        .execute("text.create", &json!({"text": "a", "x": 0, "y": 0, "props": {"fontFamily": repeat_test_font(), "lineHeight": line_height}}))
        .unwrap());
    let g = id(s.execute("object.group", &json!({"ids": [t]})).unwrap());
    s.execute("node.set", &json!({"ids": [g], "props": {"repeat": {"kind": "vertical", "count": 1000}}})).unwrap();
    t
}

/// A step to redo (which a recorded paste would clear), `props` copied, and text `t` edited with
/// `typed` typed on the canvas at its end.
fn typed_with_redo(s: &mut Session, t: NodeId, typed: &str, props: Value) {
    s.execute("shape.rectangle", &json!({"x": -900, "y": -900, "width": 10, "height": 10})).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    s.clipboard.props = Some(props);
    s.clipboard.props_source_doc = s.ds().unwrap().uid;
    let end = s.doc().unwrap().node(t).unwrap().kind.text().unwrap().char_count();
    s.execute("text.edit.begin", &json!({"id": t, "caret": end})).unwrap();
    crate::textedit::insert(s, typed).unwrap();
}

/// Paste properties is refused for a repeat, and the edit of `t` goes on where it was with its
/// typing (`t` shows `chars`), the history and the file as they were.
fn assert_refused(s: &mut Session, t: NodeId, chars: &str) {
    let history = |s: &Session| (s.ds().unwrap().history.undo.len(), s.ds().unwrap().history.redo.len());
    let (steps, edit, doc) = (history(s), s.ds().unwrap().text_edit.clone(), s.doc().unwrap().clone());
    let refused = s.execute("edit.pasteProperties", &json!({}));
    assert!(refused.as_ref().is_err_and(|e| e.to_string().contains("repeat")), "refused for the repeat: {refused:?}");
    let te = s.ds().unwrap().text_edit.clone();
    assert_eq!(te.map(|te| (te.id, te.caret, te.anchor)), edit.map(|te| (te.id, te.caret, te.anchor)), "the edit goes on where it was");
    assert_eq!(s.doc().unwrap().node(t).unwrap().kind.text().unwrap().characters, chars, "with its typing");
    assert_eq!((history(s), s.doc().unwrap()), (steps, &doc), "and the history and the file as they were");
}

#[test]
fn a_paste_taking_a_repeat_past_the_number_range_is_refused() {
    let mut s = Session::new();
    // One line of either height keeps the copies in range; the pasted one takes them past it.
    let t = repeated_text(&mut s, 1e303);
    typed_with_redo(&mut s, t, "x", json!({"lineHeight": 1e306}));
    assert_refused(&mut s, t, "ax");
}

#[test]
fn typing_that_takes_a_repeat_past_the_range_refuses_the_paste_that_would_bring_it_back() {
    let mut s = Session::new();
    // One tall line keeps the copies in range, two take them past it, and the pasted line height
    // would bring them back: undoing the paste would bring back what the typing did.
    let t = repeated_text(&mut s, 1e305);
    typed_with_redo(&mut s, t, "\nx", json!({"lineHeight": 10}));
    assert_refused(&mut s, t, "a\nx");
}

#[test]
fn typing_that_would_overflow_a_repeated_counterpart_refuses_the_paste() {
    let mut s = Session::new();
    let texts = variant_labels(&mut s);
    // Each label in a group of the same name, the other variant's repeated down in a column: one
    // line keeps its copies in the number range, two lines would take them past it.
    s.execute("component.multiEditVariants", &json!({"on": false})).unwrap();
    let mut groups = Vec::new();
    for t in &texts {
        s.execute("node.set", &json!({"ids": [t], "props": {"fontFamily": repeat_test_font(), "lineHeight": 1e305}})).unwrap();
        let g = id(s.execute("object.group", &json!({"ids": [t]})).unwrap());
        s.execute("node.set", &json!({"ids": [g], "props": {"name": "Box"}})).unwrap();
        groups.push(g);
    }
    s.execute("node.set", &json!({"ids": [groups[1]], "props": {"repeat": {"kind": "vertical", "count": 1000}}})).unwrap();
    s.execute("component.multiEditVariants", &json!({"on": true})).unwrap();
    let props = s.clipboard.props.clone().unwrap();
    typed_with_redo(&mut s, texts[0], "\nx", props);
    let other = |s: &Session| s.doc().unwrap().node(texts[1]).unwrap().kind.text().unwrap().characters.clone();
    assert_eq!(other(&s), "Go", "the typing goes over when the edit ends");
    assert_refused(&mut s, texts[0], "Go\nx");
}
