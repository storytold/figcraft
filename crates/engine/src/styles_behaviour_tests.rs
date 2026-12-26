//! Styles behaviour suite, written from the public documentation of styles in design tools:
//! what a style holds, creating one from a selection, applying, editing (every user follows),
//! detaching (values stay), editing a styled property, organising (folders by "/" names, order,
//! duplicates), descriptions and deleting a used style. Each case gives the rule's source in one
//! line; "docs silent" marks behaviour the documentation doesn't describe (pinned as it is).

use serde_json::{Value, json};
use std::collections::BTreeMap;

use crate::Session;
use crate::params::id_of;
use figcraft_color::{Color, Paint};
use figcraft_doc::{ListStyle, Node, NodeId, NodeKind, ParagraphStyle, Region, StyleKind, TextData};

fn id(v: Value) -> NodeId {
    id_of(&v["id"]).unwrap()
}

fn sid(v: Value) -> String {
    v["id"].as_str().unwrap().to_string()
}

fn rect(s: &mut Session, x: f64) -> NodeId {
    id(s.execute("shape.rectangle", &json!({"x": x, "y": 0, "width": 40, "height": 40, "props": {"fill": "#FF0000"}})).unwrap())
}

fn text(s: &mut Session, x: f64) -> NodeId {
    id(s.execute("text.create", &json!({"text": "Hello", "x": x, "y": 100})).unwrap())
}

fn node(s: &Session, n: NodeId) -> Node {
    s.doc().unwrap().node(n).unwrap().clone()
}

fn hex(s: &Session, n: NodeId) -> Vec<String> {
    node(s, n).fills.iter().filter_map(|p| p.solid_color()).map(|c| c.to_hex()).collect()
}

fn font_size(s: &Session, n: NodeId) -> f64 {
    node(s, n).kind.text().unwrap().style.font_size
}

fn run(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"))
}

/// One layer of each style type linked to a style made from it: (layer, style id, kind).
fn styled(s: &mut Session) -> Vec<(NodeId, String, &'static str)> {
    let r = rect(s, 0.0);
    run(s, "effect.add", json!({"ids": [r], "type": "dropShadow"}));
    run(s, "grid.add", json!({"ids": [r]}));
    run(s, "node.set", json!({"id": r, "props": {"strokes": ["#00FF00"]}}));
    let t = text(s, 0.0);
    let mut out = Vec::new();
    for (ty, layer) in [("paint", r), ("stroke", r), ("effect", r), ("grid", r), ("text", t)] {
        let st = sid(run(s, "style.create", json!({"type": ty, "name": format!("S/{ty}"), "from": layer})));
        out.push((layer, st, ty));
    }
    out
}

/// What a layer shows for a style kind (comparable before/after).
fn shown(s: &Session, n: NodeId, kind: &str) -> String {
    let n = node(s, n);
    match kind {
        "paint" => format!("{:?}", n.fills),
        "stroke" => format!("{:?}", n.strokes),
        "effect" => format!("{:?}", n.effects),
        "grid" => format!("{:?}", n.grids),
        _ => format!("{:?}", n.kind.text().map(|t| t.style.as_text_style())),
    }
}

fn link(s: &Session, n: NodeId, kind: &str) -> Option<String> {
    let r = node(s, n).styles;
    match kind {
        "paint" => r.fill,
        "stroke" => r.stroke,
        "effect" => r.effect,
        "grid" => r.grid,
        _ => r.text,
    }
}

/// The key linking a style of `kind` (a paint style links fills).
fn style_key(kind: &str) -> String {
    if kind == "paint" { "fillStyle".into() } else { format!("{kind}Style") }
}

/// `node.create` params for an unselected layer that takes `kind` styles, with `props`.
fn new_layer(kind: &str, props: Value) -> Value {
    if kind == "text" {
        json!({"type": "text", "text": "Hej", "select": false, "props": props})
    } else {
        json!({"type": "frame", "select": false, "props": props})
    }
}

#[test]
fn a_style_holds_the_whole_property_and_links_its_source() {
    // Documented: colour styles can hold several fills (gradients, images); effect styles combine
    // several effects; creating a style from a selection uses (and links) its properties.
    let mut s = Session::new();
    let r = rect(&mut s, 0.0);
    run(&mut s, "node.set", json!({"id": r, "props": {"fills": ["#FF0000", "#0000FF80"]}}));
    run(&mut s, "effect.add", json!({"ids": [r], "type": "dropShadow"}));
    run(&mut s, "effect.add", json!({"ids": [r], "type": "layerBlur"}));
    let paint = sid(run(&mut s, "style.create", json!({"type": "paint", "name": "Brand/Duo", "from": r})));
    let fx = sid(run(&mut s, "style.create", json!({"type": "effect", "name": "Depth", "from": r})));
    let b = rect(&mut s, 100.0);
    run(&mut s, "style.apply", json!({"ids": [b], "style": paint}));
    run(&mut s, "style.apply", json!({"ids": [b], "style": fx}));
    let cases: [(&str, usize, usize); 2] =
        [("two fills in one colour style", node(&s, b).fills.len(), 2), ("two effects", node(&s, b).effects.len(), 2)];
    for (what, got, want) in cases {
        assert_eq!(got, want, "{what}");
    }
    assert_eq!(hex(&s, b), ["FF0000", "0000FF"]);
    assert_eq!(node(&s, r).styles.fill.as_deref(), Some(paint.as_str()), "the source layer is linked");
    assert_eq!(node(&s, r).styles.effect.as_deref(), Some(fx.as_str()));
    // A paint style applies to strokes too (documented: colour styles for fills and strokes).
    run(&mut s, "style.apply", json!({"ids": [b], "style": paint, "target": "stroke"}));
    assert_eq!(node(&s, b).strokes.len(), 2);
    assert_eq!(node(&s, b).styles.stroke.as_deref(), Some(paint.as_str()));
}

#[test]
fn editing_a_style_updates_every_layer_using_it() {
    // Documented: a style edit reaches every layer linked to it. Table: per kind, give the style a
    // new definition and check a second user follows.
    let mut s = Session::new();
    let rows = styled(&mut s);
    let other_rect = rect(&mut s, 300.0);
    let other_text = text(&mut s, 300.0);
    for (_, st, kind) in &rows {
        let user = if *kind == "text" { other_text } else { other_rect };
        let target = if *kind == "stroke" { json!("stroke") } else { Value::Null };
        run(&mut s, "style.apply", json!({"ids": [user], "style": st, "target": target}));
        assert_eq!(link(&s, user, kind).as_deref(), Some(st.as_str()), "{kind}: linked");
    }
    // New definitions.
    let edits: [(&str, Value); 5] = [
        ("paint", json!(["#123456"])),
        ("stroke", json!(["#654321"])),
        ("effect", json!([])),
        ("grid", json!([])),
        ("text", json!({"fontSize": 31})),
    ];
    for (kind, value) in edits {
        let (_, st, _) = rows.iter().find(|r| r.2 == kind).unwrap();
        run(&mut s, "style.update", json!({"style": st, "value": value}));
    }
    assert_eq!(hex(&s, other_rect), ["123456"], "paint: fills follow");
    assert_eq!(node(&s, other_rect).strokes.first().and_then(|p| p.solid_color()).map(|c| c.to_hex()).as_deref(), Some("654321"), "stroke");
    assert!(node(&s, other_rect).effects.is_empty(), "effect");
    assert!(node(&s, other_rect).grids.is_empty(), "grid");
    assert_eq!(font_size(&s, other_text), 31.0, "text");
    // The source layers follow too, and stay linked.
    for (layer, st, kind) in &rows {
        assert_eq!(link(&s, *layer, kind).as_deref(), Some(st.as_str()), "{kind}: source still linked");
    }
    assert_eq!(font_size(&s, rows[4].0), 31.0);
    // One undo step puts the style and its users back.
    s.undo().unwrap();
    assert_ne!(font_size(&s, other_text), 31.0);
    assert_eq!(hex(&s, other_rect), ["123456"], "earlier edits stay");
}

#[test]
fn detaching_keeps_the_current_values() {
    // Documented: a detached layer keeps its current values and stops following the style.
    let mut s = Session::new();
    let rows = styled(&mut s);
    for (layer, st, kind) in &rows {
        let before = shown(&s, *layer, kind);
        let which = if *kind == "paint" { "fill" } else { kind };
        run(&mut s, "style.detach", json!({"ids": [layer], "which": which}));
        assert_eq!(link(&s, *layer, kind), None, "{kind}: unlinked");
        assert_eq!(shown(&s, *layer, kind), before, "{kind}: values kept");
        let value = match *kind {
            "text" => json!({"fontSize": 50}),
            "paint" | "stroke" => json!(["#ABCDEF"]),
            _ => json!([]),
        };
        run(&mut s, "style.update", json!({"style": st, "value": value}));
        assert_eq!(shown(&s, *layer, kind), before, "{kind}: style edits no longer reach it");
    }
}

#[test]
fn deleting_a_used_style_keeps_the_values() {
    // Documented: deleting a style unlinks the layers using it; they keep what they show.
    let mut s = Session::new();
    let rows = styled(&mut s);
    for (layer, st, kind) in &rows {
        let before = shown(&s, *layer, kind);
        run(&mut s, "style.delete", json!({"style": st}));
        assert_eq!(link(&s, *layer, kind), None, "{kind}: unlinked");
        assert_eq!(shown(&s, *layer, kind), before, "{kind}: values kept");
    }
    assert!(s.doc().unwrap().styles.is_empty());
    // Undo brings the style and the link back.
    s.undo().unwrap();
    assert_eq!(link(&s, rows[4].0, "text").as_deref(), Some(rows[4].1.as_str()));
}

#[test]
fn deleting_several_styles_is_one_undo_step() {
    // Documented: several local styles, adjacent or not, can be deleted together; their layers keep
    // what they show. Docs silent on undo; pinned: one step brings every style and link back.
    let mut s = Session::new();
    let rows = styled(&mut s);
    // The paint style on the rectangle and the text style on the text: not adjacent in the list.
    let picked = [&rows[0], &rows[4]];
    let before: Vec<String> = picked.iter().map(|(l, _, k)| shown(&s, *l, k)).collect();
    let styles_before = s.doc().unwrap().styles.len();
    run(&mut s, "style.delete", json!({"styles": [picked[0].1, picked[1].1]}));
    for ((layer, st, kind), was) in picked.iter().zip(&before) {
        assert!(s.doc().unwrap().style(st).is_none(), "{kind}: definition gone");
        assert_eq!(link(&s, *layer, kind), None, "{kind}: unlinked");
        assert_eq!(&shown(&s, *layer, kind), was, "{kind}: values kept");
    }
    assert_eq!(link(&s, rows[1].0, "stroke").as_deref(), Some(rows[1].1.as_str()), "an unpicked style stays linked");
    // A bad id or a non-string entry deletes nothing.
    for bad in [json!("nope"), json!(null), json!(7)] {
        assert!(s.execute("style.delete", &json!({"styles": [rows[2].1, bad]})).is_err(), "{bad}");
        assert!(s.doc().unwrap().style(&rows[2].1).is_some(), "{bad}: the valid style stays");
        assert_eq!(link(&s, rows[2].0, "effect").as_deref(), Some(rows[2].1.as_str()), "{bad}: its link stays");
    }
    s.undo().unwrap();
    assert_eq!(s.doc().unwrap().styles.len(), styles_before, "both definitions back");
    for (layer, st, kind) in picked {
        assert_eq!(link(&s, *layer, kind).as_deref(), Some(st.as_str()), "{kind}: link back");
    }
}

#[test]
fn deleting_styles_keeps_an_instance_showing_its_own_modes() {
    // Docs: deleted styles leave layers looking the same. Pinned: an instance in another mode than
    // its main keeps the colour it showed, and one undo brings back every link.
    let mut s = Session::new();
    run(&mut s, "variable.createCollection", json!({"name": "Tokens", "modes": ["Light", "Dark"]}));
    run(&mut s, "variable.create", json!({"collection": "Tokens", "name": "surface", "type": "color", "value": "#FFFFFF"}));
    run(&mut s, "variable.set", json!({"variable": "surface", "mode": "Dark", "value": "#000000"}));
    let surface = sid(run(&mut s, "style.create", json!({"type": "paint", "name": "Surface", "value": ["#FFFFFF"]})));
    run(&mut s, "style.bind", json!({"style": surface, "field": "fill", "variable": "surface"}));
    run(&mut s, "variable.create", json!({"collection": "Tokens", "name": "accent", "type": "color", "value": "#FFFFFF"}));
    run(&mut s, "variable.set", json!({"variable": "accent", "mode": "Dark", "value": "#FF00FF"}));
    let accent = sid(run(&mut s, "style.create", json!({"type": "paint", "name": "Accent", "value": ["#FFFFFF"]})));
    run(&mut s, "style.bind", json!({"style": accent, "field": "fill", "variable": "accent"}));
    let shape = rect(&mut s, 0.0);
    run(&mut s, "style.apply", json!({"ids": [shape], "style": surface}));
    let accent_shape = rect(&mut s, 80.0);
    run(&mut s, "style.apply", json!({"ids": [accent_shape], "style": accent}));
    let vector = id(run(&mut s, "vector.create", json!({"path": "M0 60h30v30z M40 60h30v30z"})));
    {
        let n = s.doc_mut().unwrap().get_mut(vector).unwrap();
        let NodeKind::Vector { network } = &mut n.kind else { panic!("a vector") };
        network.regions = network
            .faces()
            .into_iter()
            .zip([&surface, &accent])
            .map(|(face, style)| Region { fill_style: Some(style.clone()), fills: Some(vec![Paint::solid(Color::WHITE)]), ..face.region() })
            .collect();
    }
    let main = id(run(&mut s, "component.create", json!({"ids": [shape, vector, accent_shape]})));
    // The instance goes into a frame already in the dark mode: no mode switch edits it.
    let dark = id(run(&mut s, "node.create", json!({"type": "frame", "x": 300, "y": 0, "width": 200, "height": 200})));
    run(&mut s, "variable.setMode", json!({"ids": [dark], "collection": "Tokens", "mode": "Dark"}));
    let inst = id(run(&mut s, "instance.create", json!({"component": main, "parent": dark, "x": 10, "y": 10})));
    let copy_of = |s: &Session, src: NodeId| {
        let doc = s.doc().unwrap();
        doc.node(inst).unwrap().children.iter().copied().find(|c| doc.node(*c).unwrap().source == Some(src)).expect("the instance's copy")
    };
    let (inst_shape, inst_vector) = (copy_of(&s, shape), copy_of(&s, vector));
    let other_layer = rect(&mut s, 600.0);
    let other = sid(run(&mut s, "style.create", json!({"type": "paint", "name": "Other", "from": other_layer})));
    let shown = |s: &Session| (hex(s, shape), hex(s, inst_shape), region_hex(s, vector), region_hex(s, inst_vector), hex(s, other_layer));
    let before = shown(&s);
    assert_ne!(before.0, before.1, "the instance's rectangle shows the dark mode");
    assert_ne!(before.2, before.3, "so does its vector's region");
    for n in [inst_shape, inst_vector] {
        assert!(!node(&s, n).overrides.contains("fills"), "no fill override before the delete");
    }
    // The main vector's own fill is apart from its region's: editing it leaves the dark region be.
    run(&mut s, "node.set", json!({"id": vector, "props": {"fills": ["#FF0000"]}}));
    assert_eq!(region_hex(&s, inst_vector), before.3, "a layer-wide fill edit keeps the region's colour");
    let surviving = regions(&s, inst_vector)[1].clone();
    assert_eq!(surviving.fill_style.as_ref(), Some(&accent));
    assert_ne!(surviving.fills, regions(&s, vector)[1].fills);
    run(&mut s, "style.delete", json!({"styles": [surface, other]}));
    let inst_accent = copy_of(&s, accent_shape);
    assert_eq!(hex(&s, inst_accent), ["FF00FF"]);
    assert_eq!(link(&s, inst_accent, "paint").as_ref(), Some(&accent));
    assert_eq!(regions(&s, inst_vector)[1], surviving, "the surviving link still shows its Dark paint");
    assert_eq!(s.doc().unwrap().styles.len(), 1);
    assert_eq!(shown(&s), before, "every layer and region looks the same");
    assert!([shape, inst_shape, other_layer].iter().all(|n| link(&s, *n, "paint").is_none()), "the layers lost their links");
    assert!([vector, inst_vector].iter().all(|n| regions(&s, *n)[0].fill_style.is_none()), "the regions lost theirs");
    unfill_first_face_keeps_the_other(&mut s, vector, inst_vector, &surviving);
    s.undo().unwrap();
    assert_eq!(s.doc().unwrap().styles.len(), 3);
    assert_eq!(shown(&s), before, "undo restores the links in each layer's mode");
    for (n, st) in [(shape, &surface), (inst_shape, &surface), (other_layer, &other)] {
        assert_eq!(link(&s, n, "paint").as_deref(), Some(st.as_str()), "{n:?}: link back");
    }
    for n in [vector, inst_vector] {
        assert_eq!(regions(&s, n)[0].fill_style.as_deref(), Some(surface.as_str()), "{n:?}: region link back");
    }
    // An instance vector with a fill of its own still takes the main's region edits.
    run(&mut s, "node.set", json!({"id": inst_vector, "props": {"fills": ["#00FF00"]}}));
    assert!(node(&s, inst_vector).overrides.contains("fills"));
    run(&mut s, "fill.set", json!({"ids": [vector], "regions": [0], "index": 0, "color": "#0000FF"}));
    assert_eq!(region_hex(&s, inst_vector), "0000FF", "the main's region edit reaches the instance");
    assert_eq!(hex(&s, inst_vector), ["00FF00"], "the instance keeps its layer fill");
}

/// Unfilling the main's first face (whose detached paint the instance kept) drops that override
/// and leaves the instance's other face with its own paint and link.
fn unfill_first_face_keeps_the_other(s: &mut Session, vector: NodeId, inst_vector: NodeId, surviving: &Region) {
    run(s, "vector.edit.begin", json!({"id": vector}));
    let segment = regions(s, vector)[0].loops[0][0];
    run(s, "vector.edit.addVertex", json!({"segment": segment}));
    assert_eq!(region_hex(s, inst_vector), "000000", "splitting an edge keeps the detached face's Dark paint");
    assert!(regions(s, inst_vector)[0].fill_style.is_none());
    let result = run(s, "vector.edit.paint", json!({"x": 20, "y": 65}));
    assert_eq!(result["filled"], false);
    let [remaining] = regions(s, inst_vector) else { panic!("one face should remain") };
    assert_eq!(remaining.loops, surviving.loops);
    assert_eq!(remaining.fill_style, surviving.fill_style);
    assert_eq!(remaining.fills, surviving.fills, "unfilling the detached face keeps the other face's paint");
    assert!(!node(s, inst_vector).overrides.iter().any(|g| g.starts_with(crate::components::REGION_FILL)));
    s.undo().unwrap(); // Unfill.
    s.undo().unwrap(); // Split.
}

fn regions(s: &Session, id: NodeId) -> &[Region] {
    &crate::vectoredit::network(s.doc().unwrap(), id).expect("a vector").regions
}

#[test]
fn deleting_paint_styles_keeps_text_bounds_and_the_surviving_face_paint() {
    let mut s = Session::new();
    run(&mut s, "variable.createCollection", json!({"name": "Tokens", "modes": ["Light", "Dark"]}));
    run(&mut s, "variable.create", json!({"collection": "Tokens", "name": "size", "type": "number", "values": {"Light": 12, "Dark": 32}}));
    run(
        &mut s,
        "variable.create",
        json!({"collection": "Tokens", "name": "ink", "type": "color", "values": {"Light": "#FFFFFF", "Dark": "#000000"}}),
    );
    let family = "Style Bounds Test";
    figcraft_text::load_font_bytes(crate::text_behaviour_tests::synthetic_mono_font(family));
    let make_label =
        |s: &mut Session| id(run(s, "text.create", json!({"text": "Hello", "props": {"fontFamily": family, "textAutoResize": "widthAndHeight"}})));
    let label = make_label(&mut s);
    let body = sid(run(&mut s, "style.create", json!({"type": "text", "name": "Body", "from": label})));
    run(&mut s, "style.bind", json!({"style": body, "field": "fontSize", "variable": "size"}));
    let direct = make_label(&mut s);
    run(&mut s, "variable.bind", json!({"ids": [direct], "field": "fontSize", "variable": "size"}));
    let vector = id(run(&mut s, "vector.create", json!({"path": "M0 15L30 0v30z M40 0h30v30z"})));
    let paint = sid(run(&mut s, "style.create", json!({"type": "paint", "name": "Base", "from": vector})));
    let ink = sid(run(&mut s, "style.create", json!({"type": "paint", "name": "Ink", "value": ["#FFFFFF"]})));
    run(&mut s, "style.bind", json!({"style": ink, "field": "fill", "variable": "ink"}));
    let n = s.doc_mut().unwrap().get_mut(vector).unwrap();
    let NodeKind::Vector { network } = &mut n.kind else { panic!("a vector") };
    network.regions = network.faces().into_iter().map(|f| f.region()).collect();
    network.regions[1].fill_style = Some(ink.clone());
    let main = id(run(&mut s, "component.create", json!({"ids": [label, direct, vector]})));
    let dark = id(run(&mut s, "node.create", json!({"type": "frame", "x": 300, "width": 200, "height": 200})));
    run(&mut s, "variable.setMode", json!({"ids": [dark], "collection": "Tokens", "mode": "Dark"}));
    let inst = id(run(&mut s, "instance.create", json!({"component": main, "parent": dark})));
    let copy = |src| node(&s, inst).children.into_iter().find(|c| node(&s, *c).source == Some(src)).unwrap();
    let (inst_label, inst_direct, inst_vector) = (copy(label), copy(direct), copy(vector));
    let bounds = |s: &Session, id| {
        let n = node(s, id);
        (n.width, n.height)
    };
    let before = bounds(&s, inst_label);
    let light = bounds(&s, label);
    assert_eq!(font_size(&s, inst_label), 32.0);
    assert!(before.0 > light.0 && before.1 > light.1, "Dark {before:?}, Light {light:?}");
    assert_eq!(bounds(&s, inst_direct), before);
    let binding = node(&s, inst_direct).bound["fontSize"].clone();
    let boundary = regions(&s, inst_vector)[1].loops.clone();
    let fills = regions(&s, inst_vector)[1].fills.clone();
    assert_ne!(fills, regions(&s, vector)[1].fills);
    run(&mut s, "style.delete", json!({"styles": [paint, ink]}));
    assert_eq!(font_size(&s, inst_label), 32.0);
    assert_eq!(link(&s, inst_label, "text"), Some(body));
    assert_eq!(node(&s, inst_direct).bound.get("fontSize"), Some(&binding));
    assert_eq!(font_size(&s, inst_direct), 32.0);
    assert_eq!(bounds(&s, inst_direct), before);
    assert_eq!(bounds(&s, inst_label), before);
    run(&mut s, "vector.edit.begin", json!({"id": vector}));
    let segment = regions(&s, vector)[0].loops[0][0];
    run(&mut s, "vector.edit.delete", json!({"segments": [segment]}));
    let check_face = |s: &Session| {
        let remaining = regions(s, inst_vector).last().unwrap();
        assert_ne!(remaining.loops, boundary, "the surviving boundary's segments were renumbered");
        assert_eq!(remaining.fills, fills);
        assert!(remaining.fill_style.is_none());
    };
    check_face(&s);
    s.undo().unwrap();
    let origin = node(&s, vector).transform;
    run(&mut s, "vector.edit.delete", json!({"vertices": [0]}));
    assert_ne!(node(&s, vector).transform, origin, "removing the left tip moves the local origin");
    check_face(&s);
}

#[test]
fn deleting_an_inherited_text_style_keeps_future_font_edits_inherited() {
    let mut s = Session::new();
    let label = text(&mut s, 0.0);
    let body = sid(run(&mut s, "style.create", json!({"type": "text", "name": "Body", "from": label})));
    let paint = sid(run(&mut s, "style.create", json!({"type": "paint", "name": "Ink", "value": ["#FFFFFF"]})));
    let main = id(run(&mut s, "component.create", json!({"ids": [label]})));
    let inst = id(run(&mut s, "instance.create", json!({"component": main})));
    let copy = node(&s, inst).children[0];
    assert_eq!(link(&s, copy, "text"), Some(body.clone()));
    run(&mut s, "style.delete", json!({"styles": [body, paint]}));
    assert_eq!(link(&s, copy, "text"), None);
    run(&mut s, "node.set", json!({"id": label, "props": {"fontSize": 37}}));
    assert_eq!(font_size(&s, copy), 37.0);
}

fn two_styled_ranges(characters: &str) -> (Session, NodeId, NodeId, NodeId, String, String, String) {
    let mut s = Session::new();
    run(&mut s, "variable.createCollection", json!({"name": "Tokens", "modes": ["Light", "Dark"]}));
    run(&mut s, "variable.create", json!({"collection": "Tokens", "name": "size", "type": "number", "values": {"Light": 12, "Dark": 32}}));
    let label = id(run(&mut s, "text.create", json!({"text": characters})));
    let body = sid(run(&mut s, "style.create", json!({"type": "text", "name": "Body", "value": {"fontSize": 20}})));
    let accent = sid(run(&mut s, "style.create", json!({"type": "text", "name": "Accent", "value": {"fontSize": 12}})));
    let paint = sid(run(&mut s, "style.create", json!({"type": "paint", "name": "Ink", "value": ["#FFFFFF"]})));
    run(&mut s, "style.bind", json!({"style": accent, "field": "fontSize", "variable": "size"}));
    run(&mut s, "style.apply", json!({"ids": [label], "style": body, "start": 2, "end": 5}));
    run(&mut s, "style.apply", json!({"ids": [label], "style": accent, "start": 0, "end": 2}));
    let main = id(run(&mut s, "component.create", json!({"ids": [label]})));
    let inst = id(run(&mut s, "instance.create", json!({"component": main})));
    run(&mut s, "variable.setMode", json!({"ids": [inst], "collection": "Tokens", "mode": "Dark"}));
    let copy = node(&s, inst).children[0];
    (s, label, inst, copy, body, accent, paint)
}

#[test]
fn editing_an_instance_shifts_its_detached_text_values() {
    let (mut s, label, _, copy, _, accent, paint) = two_styled_ranges("Hello");
    run(&mut s, "style.delete", json!({"styles": [accent, paint]}));
    assert!(node(&s, copy).overrides.contains("textValues/0/2/fontSize"));
    run(&mut s, "text.edit.begin", json!({"id": copy, "caret": 0}));
    run(&mut s, "text.edit.insert", json!({"text": "🌿"}));
    run(&mut s, "text.edit.end", json!({}));
    // Typing at the start of a styled run extends that run, including the new character.
    assert!(node(&s, copy).overrides.contains("textValues/0/3/fontSize"));
    assert!(!node(&s, copy).overrides.contains("textValues/0/2/fontSize"));
    run(&mut s, "text.style", json!({"id": label, "start": 0, "end": 5, "fontSize": 37}));
    let layer = node(&s, copy);
    let text = layer.kind.text().unwrap();
    assert_eq!(text.characters, "🌿Hello");
    assert_eq!(text.style_at(1).font_size, 32.0);
    assert_eq!(text.style_at(2).font_size, 32.0);
}

#[test]
fn deleting_one_of_two_equal_characters_keeps_the_survivors_size() {
    for rebuild in [false, true] {
        let (mut s, label, _, copy, _, accent, paint) = two_styled_ranges("Heello");
        run(&mut s, "style.delete", json!({"styles": [accent, paint]}));
        let size = |s: &Session, i| node(s, copy).kind.text().unwrap().style_at(i).font_size;
        assert_eq!((size(&s, 1), size(&s, 2)), (32.0, 20.0));
        run(&mut s, "text.edit.begin", json!({"id": label, "caret": 2}));
        let patches = crate::components::PATCHED.with(std::cell::Cell::get);
        crate::components::FULL_REBUILD.with(|f| f.set(rebuild));
        run(&mut s, "text.edit.key", json!({"key": "Backspace"}));
        crate::components::FULL_REBUILD.with(|f| f.set(false));
        assert_eq!(crate::components::PATCHED.with(std::cell::Cell::get) > patches, !rebuild);
        run(&mut s, "text.edit.end", json!({}));
        assert_eq!(node(&s, copy).kind.text().unwrap().characters, "Hello");
        assert_eq!((size(&s, 0), size(&s, 1)), (32.0, 20.0));
    }
}

#[test]
fn deleting_paint_styles_keeps_component_property_text_with_a_bound_style() {
    let mut s = Session::new();
    run(&mut s, "variable.createCollection", json!({"name": "Tokens", "modes": ["Light", "Dark"]}));
    run(&mut s, "variable.create", json!({"collection": "Tokens", "name": "size", "type": "number", "values": {"Light": 12, "Dark": 32}}));
    let label = text(&mut s, 0.0);
    let body = sid(run(&mut s, "style.create", json!({"type": "text", "name": "Body", "from": label})));
    run(&mut s, "style.bind", json!({"style": body, "field": "fontSize", "variable": "size"}));
    let a = rect(&mut s, 80.0);
    let b = rect(&mut s, 160.0);
    let paints = [a, b].map(|id| sid(run(&mut s, "style.create", json!({"type": "paint", "name": "Ink", "from": id}))));
    assert_ne!(paints[0], paints[1]);
    let main = id(run(&mut s, "component.create", json!({"ids": [label, a, b]})));
    run(&mut s, "component.addProperty", json!({"id": main, "name": "Label", "type": "text", "layer": label}));
    let inst = id(run(&mut s, "instance.create", json!({"component": main})));
    run(&mut s, "variable.setMode", json!({"ids": [inst], "collection": "Tokens", "mode": "Dark"}));
    run(&mut s, "instance.setProperties", json!({"ids": [inst], "properties": {"Label": "Hello world"}}));
    let copy = node(&s, inst).children.into_iter().find(|c| node(&s, *c).source == Some(label)).unwrap();
    let before = node(&s, copy);
    let t = before.kind.text().unwrap();
    assert_eq!(node(&s, label).kind.text().unwrap().characters, "Hello");
    assert_eq!(t.characters, "Hello world");
    assert!((0..t.char_count()).all(|i| t.style_at(i).style_id.as_ref() == Some(&body) && t.style_at(i).font_size == 32.0));
    crate::components::FULL_REBUILD.with(|f| f.set(true));
    run(&mut s, "style.delete", json!({"styles": paints}));
    crate::components::FULL_REBUILD.with(|f| f.set(false));
    assert_eq!(node(&s, copy).kind, before.kind);
    assert_eq!(link(&s, copy, "text"), Some(body));
}

#[test]
fn deleting_styles_keeps_a_detached_range_in_component_property_text() {
    let mut s = Session::new();
    let label = text(&mut s, 0.0);
    let shape = rect(&mut s, 80.0);
    let paint = sid(run(&mut s, "style.create", json!({"type": "paint", "name": "Ink", "from": shape})));
    let accent = sid(run(&mut s, "style.create", json!({"type": "text", "name": "Accent", "value": {"fontSize": 32}})));
    let main = id(run(&mut s, "component.create", json!({"ids": [label, shape]})));
    run(&mut s, "component.addProperty", json!({"id": main, "name": "Label", "type": "text", "layer": label}));
    let inst = id(run(&mut s, "instance.create", json!({"component": main})));
    run(&mut s, "instance.setProperties", json!({"ids": [inst], "properties": {"Label": "Hello world"}}));
    let copy = node(&s, inst).children.into_iter().find(|c| node(&s, *c).source == Some(label)).unwrap();
    run(&mut s, "style.apply", json!({"ids": [copy], "style": accent, "start": 6, "end": 11}));
    run(&mut s, "style.delete", json!({"styles": [accent, paint]}));
    let layer = node(&s, copy);
    let t = layer.kind.text().unwrap();
    assert_eq!(t.characters, "Hello world");
    assert!((6..11).all(|i| t.style_at(i).font_size == 32.0 && t.style_at(i).style_id.is_none()));
    assert_eq!(t.style_at(5).font_size, font_size(&s, label));
    assert_eq!(link(&s, shape, "paint"), None);
    s.undo().unwrap();
    assert!(s.doc().unwrap().style(&accent).is_some());
    assert!(s.doc().unwrap().style(&paint).is_some());
    assert_eq!(node(&s, copy).kind.text().unwrap().style_at(6).style_id, Some(accent));
    assert_eq!(link(&s, shape, "paint"), Some(paint));
}

#[test]
fn deleting_a_mode_bound_range_keeps_only_its_detached_size() {
    let (mut s, label, inst, copy, _, accent, paint) = two_styled_ranges("Hello");
    run(&mut s, "style.delete", json!({"styles": [accent, paint]}));
    run(&mut s, "text.edit.begin", json!({"id": label, "caret": 0}));
    run(&mut s, "text.edit.insert", json!({"text": "🌿"}));
    run(&mut s, "text.edit.end", json!({}));
    run(&mut s, "text.style", json!({"id": label, "start": 1, "end": 3, "fontStyle": "Italic"}));
    run(&mut s, "text.style", json!({"id": label, "start": 3, "end": 6, "fontSize": 37}));
    let check = |s: &Session, copy, prefix: &str, inherited_size| {
        let n = node(s, copy);
        let text = n.kind.text().unwrap();
        assert_eq!(text.characters, format!("{prefix}Hello"));
        let start = prefix.chars().count();
        for i in start..start + 2 {
            assert_eq!(text.style_at(i).style_id, None);
            assert_eq!(text.style_at(i).font_size, 32.0);
            assert_eq!(text.style_at(i).font_style, "Italic");
        }
        assert_eq!(text.style_at(start + 2).font_size, inherited_size);
    };
    check(&s, copy, "🌿", 37.0);
    let doc = s.doc_mut().unwrap();
    let main = doc.get_mut(label).unwrap().kind.text_mut().unwrap();
    main.replace_range(0, 0, "!");
    main.restyle(4, 7, |style| style.font_size = 41.0);
    crate::components::sync_instance(doc, inst);
    check(&s, node(&s, inst).children[0], "!🌿", 41.0);
}

#[test]
fn deleting_a_static_range_keeps_it_inherited_beside_a_mode_bound_range() {
    let (mut s, label, _, copy, body, accent, paint) = two_styled_ranges("Hello");
    let style = |s: &Session, layer, pos| node(s, layer).kind.text().unwrap().style_at(pos).clone();
    assert_eq!(style(&s, copy, 2), style(&s, label, 2));
    assert_eq!(style(&s, label, 0).font_size, 12.0);
    assert_eq!(style(&s, copy, 0).font_size, 32.0);
    run(&mut s, "style.delete", json!({"styles": [body, paint]}));
    let surviving = style(&s, copy, 0);
    assert_eq!(surviving.style_id, Some(accent));
    assert_eq!(surviving.font_size, 32.0);
    run(&mut s, "text.style", json!({"id": label, "start": 2, "end": 5, "fontSize": 37}));
    assert_eq!(style(&s, copy, 2).style_id, None);
    assert_eq!(style(&s, copy, 2).font_size, 37.0);
    assert_eq!(style(&s, copy, 0), surviving);
}

#[test]
fn deleting_paints_keeps_default_mode_text_in_a_copy_of_a_dark_main() {
    let mut s = Session::new();
    run(&mut s, "variable.createCollection", json!({"name": "Tokens", "modes": ["Light", "Dark"]}));
    run(&mut s, "variable.create", json!({"collection": "Tokens", "name": "size", "type": "number", "values": {"Light": 12, "Dark": 32}}));
    let family = "Inherited Text Mode Test";
    figcraft_text::load_font_bytes(crate::text_behaviour_tests::synthetic_mono_font(family));
    let label = id(run(&mut s, "text.create", json!({"text": "Hello", "props": {"fontFamily": family, "textAutoResize": "widthAndHeight"}})));
    let body = sid(run(&mut s, "style.create", json!({"type": "text", "name": "Body", "from": label})));
    run(&mut s, "style.bind", json!({"style": body, "field": "fontSize", "variable": "size"}));
    let a = rect(&mut s, 0.0);
    let b = rect(&mut s, 80.0);
    let paint = |s: &mut Session, name, layer: NodeId| sid(run(s, "style.create", json!({"type": "paint", "name": name, "from": layer})));
    let paints = [paint(&mut s, "First", a), paint(&mut s, "Second", b)];
    let main = id(run(&mut s, "component.create", json!({"ids": [label, a, b]})));
    let inst = id(run(&mut s, "instance.create", json!({"component": main})));
    let copy = node(&s, inst).children.into_iter().find(|c| node(&s, *c).source == Some(label)).unwrap();
    let bounds = |s: &Session| (node(s, copy).width, node(s, copy).height);
    let light_bounds = bounds(&s);
    run(&mut s, "variable.setMode", json!({"ids": [inst], "collection": "Tokens", "mode": "Light"}));
    run(&mut s, "variable.setMode", json!({"ids": [main], "collection": "Tokens", "mode": "Dark"}));
    assert_eq!(font_size(&s, label), 32.0);
    assert_eq!(font_size(&s, copy), 12.0);
    run(&mut s, "style.delete", json!({"styles": paints}));
    assert_eq!(font_size(&s, copy), 12.0);
    assert_eq!(bounds(&s), light_bounds);
    assert_eq!(link(&s, copy, "text"), Some(body));
}

#[test]
fn deleting_styles_keeps_instance_text_values_and_lets_alignment_follow_the_main() {
    let mut s = Session::new();
    run(&mut s, "variable.createCollection", json!({"name": "Tokens", "modes": ["Light", "Dark"]}));
    run(&mut s, "variable.create", json!({"collection": "Tokens", "name": "size", "type": "number", "values": {"Light": 12, "Dark": 32}}));
    let family = "Style Own Text Test";
    figcraft_text::load_font_bytes(crate::text_behaviour_tests::synthetic_mono_font(family));
    let bound_label = |s: &mut Session, name: &str| {
        let label = id(run(s, "text.create", json!({"text": "Hello", "props": {"fontFamily": family, "textAutoResize": "widthAndHeight"}})));
        let st = sid(run(s, "style.create", json!({"type": "text", "name": name, "from": label})));
        run(s, "style.bind", json!({"style": st, "field": "fontSize", "variable": "size"}));
        (label, st)
    };
    let (own, body) = bound_label(&mut s, "Body");
    let (caption, caption_style) = bound_label(&mut s, "Caption");
    let shape = rect(&mut s, 200.0);
    let paint = sid(run(&mut s, "style.create", json!({"type": "paint", "name": "Base", "from": shape})));
    let main = id(run(&mut s, "component.create", json!({"ids": [own, caption, shape]})));
    let dark = id(run(&mut s, "node.create", json!({"type": "frame", "x": 300, "width": 300, "height": 300})));
    run(&mut s, "variable.setMode", json!({"ids": [dark], "collection": "Tokens", "mode": "Dark"}));
    let inst = id(run(&mut s, "instance.create", json!({"component": main, "parent": dark})));
    let copy = |s: &Session, src| node(s, inst).children.into_iter().find(|c| node(s, *c).source == Some(src)).unwrap();
    let (inst_own, inst_caption) = (copy(&s, own), copy(&s, caption));
    let bounds = |s: &Session, id| {
        let n = node(s, id);
        (n.width, n.height)
    };
    // The instance sets its label to 12, Body's stored (Light) size, on top of the Dark Body.
    run(&mut s, "node.set", json!({"id": inst_own, "props": {"fontSize": 12}}));
    let own_bounds = bounds(&s, inst_own);
    run(&mut s, "text.set", json!({"id": inst_caption, "characters": "Hello world"}));
    let caption_bounds = bounds(&s, inst_caption);
    assert_eq!(font_size(&s, inst_caption), 32.0);
    run(&mut s, "style.delete", json!({"styles": [caption_style, paint]}));
    assert_eq!(font_size(&s, inst_own), 12.0, "the instance's own size stays");
    assert_eq!(link(&s, inst_own, "text"), Some(body), "and so does its surviving link");
    assert_eq!(bounds(&s, inst_own), own_bounds);
    assert_eq!(font_size(&s, inst_caption), 32.0, "the detached caption keeps its Dark size");
    assert_eq!(link(&s, inst_caption, "text"), None);
    assert_eq!(bounds(&s, inst_caption), caption_bounds);
    let caption_text = node(&s, inst_caption);
    let caption_text = caption_text.kind.text().unwrap();
    assert_eq!(caption_text.characters, "Hello world");
    assert!((0..caption_text.char_count()).all(|i| caption_text.style_at(i).font_size == 32.0));
    // Alignment the instance never set still follows the main.
    run(&mut s, "node.set", json!({"id": caption, "props": {"textAlignHorizontal": "center"}}));
    let align = |s: &Session, id| node(s, id).kind.text().unwrap().align_h;
    assert_eq!(align(&s, inst_caption), align(&s, caption), "the main's alignment reaches the instance");
    assert_ne!(align(&s, inst_caption), node(&s, own).kind.text().unwrap().align_h, "it changed");
    assert_eq!(font_size(&s, inst_caption), 32.0, "with its detached size");
    assert_eq!(font_size(&s, inst_own), 12.0);
    s.undo().unwrap(); // Alignment.
    s.undo().unwrap(); // Both styles.
    assert!(s.doc().unwrap().style(&caption_style).is_some());
    assert!(s.doc().unwrap().style(&paint).is_some());
    assert_eq!(link(&s, inst_caption, "text"), Some(caption_style));
    assert_eq!(link(&s, copy(&s, shape), "paint"), Some(paint));
}

#[test]
fn healing_a_corner_keeps_an_instances_detached_face_paint() {
    let mut s = Session::new();
    run(&mut s, "variable.createCollection", json!({"name": "Tokens", "modes": ["Light", "Dark"]}));
    run(
        &mut s,
        "variable.create",
        json!({"collection": "Tokens", "name": "ink", "type": "color", "values": {"Light": "#FFFFFF", "Dark": "#000000"}}),
    );
    let ink = sid(run(&mut s, "style.create", json!({"type": "paint", "name": "Ink", "value": ["#FFFFFF"]})));
    run(&mut s, "style.bind", json!({"style": ink, "field": "fill", "variable": "ink"}));
    let vector = id(run(&mut s, "vector.create", json!({"path": "M0 0h30v30h-30z M40 0h30v30z"})));
    {
        let n = s.doc_mut().unwrap().get_mut(vector).unwrap();
        let NodeKind::Vector { network } = &mut n.kind else { panic!("a vector") };
        // Only the square is linked to the mode-bound style; the triangle has a plain white fill.
        network.regions = network.faces().into_iter().map(|f| f.region()).collect();
        for r in &mut network.regions {
            r.fills = Some(vec![Paint::solid(Color::WHITE)]);
            r.fill_style = (r.loops[0].len() == 4).then(|| ink.clone());
        }
    }
    let main = id(run(&mut s, "component.create", json!({"ids": [vector]})));
    let dark = id(run(&mut s, "node.create", json!({"type": "frame", "x": 300, "width": 200, "height": 200})));
    run(&mut s, "variable.setMode", json!({"ids": [dark], "collection": "Tokens", "mode": "Dark"}));
    let inst = id(run(&mut s, "instance.create", json!({"component": main, "parent": dark})));
    let inst_vector = node(&s, inst).children[0];
    run(&mut s, "style.delete", json!({"styles": [ink]}));
    let square = regions(&s, vector).iter().position(|r| r.loops[0].len() == 4).expect("the square");
    let dark_paint = regions(&s, inst_vector)[square].fills.clone();
    assert_ne!(dark_paint, regions(&s, vector)[square].fills, "the instance keeps its Dark paint");
    let square_corners: Vec<usize> = {
        let NodeKind::Vector { network } = &node(&s, vector).kind else { panic!("a vector") };
        regions(&s, vector)[square].loops[0].iter().map(|&i| network.segments[i].a).collect()
    };
    let detached = |s: &Session| node(s, inst_vector).overrides.iter().any(|g| g.starts_with(crate::components::REGION_FILL));
    assert!(detached(&s));
    // Delete and Heal turns the square into a triangle: the instance's face keeps its paint.
    run(&mut s, "vector.edit.begin", json!({"id": vector}));
    run(&mut s, "vector.deleteHeal", json!({"vertices": [square_corners[0]]}));
    let triangles: Vec<_> = regions(&s, inst_vector).iter().map(|r| (r.loops[0].len(), r.fills.clone())).collect();
    assert!(triangles.iter().all(|(edges, _)| *edges == 3), "both faces are triangles now: {triangles:?}");
    assert!(triangles.iter().any(|(_, fills)| *fills == dark_paint), "the healed face keeps its detached paint");
    assert!(detached(&s), "and its override");
    s.undo().unwrap();
    // Removing the whole face drops its override.
    run(&mut s, "vector.edit.delete", json!({"vertices": square_corners}));
    assert_eq!(regions(&s, inst_vector).len(), 1);
    assert_ne!(regions(&s, inst_vector)[0].fills, dark_paint, "the removed face's paint is gone");
    assert!(!detached(&s), "with its override");
}

#[test]
fn removing_a_face_does_not_transfer_detached_paint_to_a_coincident_subpath() {
    let mut s = Session::new();
    run(&mut s, "variable.createCollection", json!({"name": "Tokens", "modes": ["Light", "Dark"]}));
    run(&mut s, "variable.create", json!({"collection": "Tokens", "name": "ink", "type": "color", "values": {"Light": "#FFFFFF", "Dark": "#000000"}}));
    let ink = sid(run(&mut s, "style.create", json!({"type": "paint", "name": "Ink", "value": ["#FFFFFF"]})));
    run(&mut s, "style.bind", json!({"style": ink, "field": "fill", "variable": "ink"}));
    let vector = id(run(&mut s, "vector.create", json!({"path": "M0 0h30v30h-30z M0 0h30v30z"})));
    {
        let n = s.doc_mut().unwrap().get_mut(vector).unwrap();
        let NodeKind::Vector { network } = &mut n.kind else { panic!("a vector") };
        // Independent subpaths with coincident coordinates, but distinct vertex indices.
        network.regions = vec![
            Region { loops: vec![vec![0, 1, 2, 3]], fill_style: Some(ink.clone()), fills: Some(vec![Paint::solid(Color::WHITE)]), ..Default::default() },
            Region { loops: vec![vec![4, 5, 6]], fills: Some(vec![Paint::solid(Color::WHITE)]), ..Default::default() },
        ];
    }
    let main = id(run(&mut s, "component.create", json!({"ids": [vector]})));
    let inst = id(run(&mut s, "instance.create", json!({"component": main})));
    run(&mut s, "variable.setMode", json!({"ids": [inst], "collection": "Tokens", "mode": "Dark"}));
    let copy = node(&s, inst).children[0];
    run(&mut s, "style.delete", json!({"styles": [ink]}));
    assert_ne!(regions(&s, copy)[0].fills, regions(&s, vector)[0].fills);
    run(&mut s, "vector.edit.begin", json!({"id": vector}));
    run(&mut s, "vector.edit.delete", json!({"vertices": [0, 1, 2, 3]}));
    assert_eq!(regions(&s, copy).len(), 1);
    assert_eq!(regions(&s, copy)[0].fills, Some(vec![Paint::solid(Color::WHITE)]));
    assert!(!node(&s, copy).overrides.iter().any(|g| g.starts_with(crate::components::REGION_FILL)));
}

#[test]
fn deleting_a_hole_keeps_the_surrounding_instances_detached_fill() {
    let mut s = Session::new();
    run(&mut s, "variable.createCollection", json!({"name": "Tokens", "modes": ["Light", "Dark"]}));
    run(
        &mut s,
        "variable.create",
        json!({"collection": "Tokens", "name": "ink", "type": "color", "values": {"Light": "#FFFFFF", "Dark": "#000000"}}),
    );
    let ink = sid(run(&mut s, "style.create", json!({"type": "paint", "name": "Ink", "value": ["#FFFFFF"]})));
    run(&mut s, "style.bind", json!({"style": ink, "field": "fill", "variable": "ink"}));
    let vector = id(run(&mut s, "vector.create", json!({"path": "M0 0h100v100H0z M25 25v50h50V25z"})));
    let n = s.doc_mut().unwrap().get_mut(vector).unwrap();
    let NodeKind::Vector { network } = &mut n.kind else { panic!("a vector") };
    let mut ring = network.faces().into_iter().find(|f| f.loops.len() == 2).unwrap().region();
    let hole: Vec<_> = ring.loops[1].iter().map(|&i| network.segments[i].a).collect();
    ring.fill_style = Some(ink.clone());
    ring.fills = Some(vec![Paint::solid(Color::WHITE)]);
    network.regions = vec![ring];
    let main = id(run(&mut s, "component.create", json!({"ids": [vector]})));
    let inst = id(run(&mut s, "instance.create", json!({"component": main})));
    run(&mut s, "variable.setMode", json!({"ids": [inst], "collection": "Tokens", "mode": "Dark"}));
    let copy = node(&s, inst).children[0];
    run(&mut s, "style.delete", json!({"styles": [ink]}));
    assert_eq!(region_hex(&s, copy), "000000");
    assert_ne!(region_hex(&s, vector), region_hex(&s, copy));
    run(&mut s, "vector.edit.begin", json!({"id": vector}));
    run(&mut s, "vector.edit.delete", json!({"vertices": hole}));
    assert_eq!(regions(&s, copy)[0].loops.len(), 1);
    assert_eq!(region_hex(&s, copy), "000000");
}

fn region_hex(s: &Session, id: NodeId) -> String {
    regions(s, id)[0].fills.iter().flatten().filter_map(|p| p.solid_color()).map(|c| c.to_hex()).collect()
}

#[test]
fn deleting_by_id_list_never_matches_a_style_named_like_an_id() {
    // Docs silent; pinned: the listed ids are exact, so a style renamed to another's id stays.
    let mut s = Session::new();
    let ids: Vec<String> =
        ["A", "B", "C"].iter().map(|n| sid(run(&mut s, "style.create", json!({"type": "paint", "name": n, "value": ["#FF0000"]})))).collect();
    run(&mut s, "style.update", json!({"style": ids[0], "name": ids[1]}));
    run(&mut s, "style.delete", json!({"styles": [ids[1], ids[2]]}));
    let left: Vec<String> = s.doc().unwrap().styles.iter().map(|st| st.id.clone()).collect();
    assert_eq!(left, [ids[0].clone()]);
}

#[test]
fn editing_a_styled_property_detaches_that_style_only() {
    // Docs silent on direct edits (the panel shows the style until it's detached); pinned: a value
    // of the layer's own is no longer the style's, so that link goes and later style edits don't
    // overwrite it. A text style keeps its link, the edit a local change on top of it (#2435).
    // Other links and unrelated edits keep the link.
    let mut s = Session::new();
    let rows = styled(&mut s);
    let r = rows[0].0;
    // Moving or renaming the layer keeps every link.
    run(&mut s, "node.set", json!({"id": r, "props": {"x": 25, "name": "Moved"}}));
    for (layer, st, kind) in &rows {
        assert_eq!(link(&s, *layer, kind).as_deref(), Some(st.as_str()), "{kind}: unrelated edit keeps the link");
    }
    let edits: [(&str, Value); 5] = [
        ("paint", json!({"fills": ["#00FFFF"]})),
        ("stroke", json!({"strokes": ["#FFFF00"]})),
        ("effect", json!({"effects": []})),
        ("grid", json!({"layoutGrids": []})),
        ("text", json!({"fontSize": 40})),
    ];
    for (kind, props) in edits {
        let (layer, st, _) = rows.iter().find(|x| x.2 == kind).unwrap().clone();
        run(&mut s, "node.set", json!({"id": layer, "props": props}));
        let kept = (kind == "text").then_some(st.as_str());
        assert_eq!(link(&s, layer, kind).as_deref(), kept, "{kind}: the edited property's link goes (a text style's stays)");
        let after = shown(&s, layer, kind);
        let value = if kind == "text" {
            json!({"fontSize": 9})
        } else if kind == "paint" || kind == "stroke" {
            json!(["#111111"])
        } else {
            json!(null)
        };
        if !value.is_null() {
            run(&mut s, "style.update", json!({"style": st, "value": value}));
            assert_eq!(shown(&s, layer, kind), after, "{kind}: the edit isn't overwritten by the style");
        }
    }
    // Editing one paint's colour through its row detaches the fill style too (it did already).
    let b = rect(&mut s, 200.0);
    let st = sid(run(&mut s, "style.create", json!({"type": "paint", "name": "P", "from": b})));
    run(&mut s, "fill.set", json!({"ids": [b], "index": 0, "color": "#222222"}));
    assert_eq!(node(&s, b).styles.fill, None);
    let _ = st;
}

#[test]
fn a_style_link_wins_over_values_in_the_same_call() {
    // Docs silent on one call setting both (a linked layer shows its style's values; editing one
    // detaches it); pinned: the link wins whatever the keys are called, on node.create and
    // node.set, and a deviation set in a later call unlinks as before (a text style stays linked,
    // the deviation a local change on top of it, #2435).
    let mut s = Session::new();
    let rows = styled(&mut s);
    let pairs: [(&str, &str, Value); 12] = [
        ("paint", "fill", json!("#123456")),
        ("paint", "fills", json!(["#123456"])),
        ("stroke", "stroke", json!("#123456")),
        ("stroke", "strokes", json!(["#123456"])),
        ("effect", "effects", json!([])),
        ("grid", "grids", json!([])),
        ("grid", "layoutGrids", json!([])),
        ("text", "fontStyle", json!("Bold")),
        ("text", "lineHeight", json!(40)),
        ("text", "textDecoration", json!("underline")),
        ("text", "letterSpacing", json!(5)),
        ("text", "variationSettings", json!({"wght": 700})),
    ];
    for (kind, key, value) in pairs {
        let (source, st, _) = rows.iter().find(|r| r.2 == kind).unwrap().clone();
        let link_key = style_key(kind);
        let props = json!({key: value.clone(), link_key.as_str(): st.clone()});
        let made = id(run(&mut s, "node.create", new_layer(kind, props.clone())));
        let set = if kind == "text" { text(&mut s, 400.0) } else { rect(&mut s, 400.0) };
        run(&mut s, "node.set", json!({"id": set, "props": props}));
        for (how, layer) in [("node.create", made), ("node.set", set)] {
            assert_eq!(link(&s, layer, kind).as_deref(), Some(st.as_str()), "{how} `{key}` + `{link_key}`: linked");
            assert_eq!(shown(&s, layer, kind), shown(&s, source, kind), "{how} `{key}` + `{link_key}`: the style's values");
        }
        run(&mut s, "node.set", json!({"id": set, "props": {key: value}}));
        let kept = (kind == "text").then_some(st.as_str());
        assert_eq!(link(&s, set, kind).as_deref(), kept, "`{key}` in a later call unlinks (a text style stays linked)");
        assert_ne!(shown(&s, set, kind), shown(&s, source, kind), "`{key}` in a later call applies");
    }
}

#[test]
fn a_style_link_leaves_values_its_style_does_not_set() {
    // Docs silent; pinned: alignment given beside a text style applies, on node.create and node.set.
    let mut s = Session::new();
    let st = styled(&mut s).into_iter().find(|r| r.2 == "text").unwrap().1;
    let props = json!({"textStyle": st, "textAlign": "center"});
    let made = id(run(&mut s, "node.create", new_layer("text", props.clone())));
    let set = text(&mut s, 400.0);
    run(&mut s, "node.set", json!({"id": set, "props": props}));
    for (how, layer) in [("node.create", made), ("node.set", set)] {
        assert_eq!(link(&s, layer, "text").as_deref(), Some(st.as_str()), "{how}: linked");
        assert_eq!(node(&s, layer).kind.text().unwrap().align_h, figcraft_doc::TextAlignH::Center, "{how}: `textAlign` applies");
    }
}

#[test]
fn applying_a_style_replaces_variables_bound_to_that_property() {
    // Documented: applying a style sets the property to the style's values. Docs silent on bound
    // variables; pinned: the style's paints replace the bound ones (else the variable would win on
    // the next edit), and binding a variable to a styled paint is an edit (the style detaches).
    let mut s = Session::new();
    run(&mut s, "variable.createCollection", json!({"name": "C"}));
    run(&mut s, "variable.create", json!({"collection": "C", "name": "brand", "type": "color", "value": "#0D99FF"}));
    let r = rect(&mut s, 0.0);
    let st = sid(run(&mut s, "style.create", json!({"type": "paint", "name": "Red", "value": ["#FF0000"]})));
    run(&mut s, "variable.bind", json!({"ids": [r], "field": "fill", "variable": "brand"}));
    assert_eq!(hex(&s, r), ["0D99FF"]);
    run(&mut s, "style.apply", json!({"ids": [r], "style": st}));
    assert_eq!(hex(&s, r), ["FF0000"], "the style's paint shows");
    assert!(node(&s, r).bound.is_empty(), "the fill binding went");
    assert_eq!(node(&s, r).styles.fill.as_deref(), Some(st.as_str()));
    // A later variable edit doesn't reach it.
    run(&mut s, "variable.set", json!({"variable": "brand", "value": "#00FF00"}));
    assert_eq!(hex(&s, r), ["FF0000"]);
    // Binding the variable to the styled fill: the variable's colour shows and the style detaches.
    run(&mut s, "variable.bind", json!({"ids": [r], "field": "fill", "variable": "brand"}));
    assert_eq!(hex(&s, r), ["00FF00"]);
    assert_eq!(node(&s, r).styles.fill, None);
    // Bindings of other properties stay when a paint style is applied.
    run(&mut s, "variable.create", json!({"collection": "C", "name": "w", "type": "number", "value": 64}));
    run(&mut s, "variable.bind", json!({"ids": [r], "field": "width", "variable": "w"}));
    run(&mut s, "style.apply", json!({"ids": [r], "style": st}));
    assert!(node(&s, r).bound.contains_key("width"));
    assert_eq!(node(&s, r).width, 64.0);
}

#[test]
fn text_styles_go_on_text_layers_and_chars() {
    // Documented: text styles apply to whole text layers or selected text. A text style is no
    // property of other layers: they're left alone; a selection without text is refused.
    let mut s = Session::new();
    let t = text(&mut s, 0.0);
    let r = rect(&mut s, 200.0);
    let st = sid(run(&mut s, "style.create", json!({"type": "text", "name": "Body", "value": {"fontSize": 22}})));
    run(&mut s, "style.apply", json!({"ids": [t, r], "style": st}));
    assert_eq!(font_size(&s, t), 22.0);
    assert_eq!(node(&s, t).styles.text.as_deref(), Some(st.as_str()));
    assert_eq!(node(&s, r).styles.text, None, "a rectangle takes no text style");
    assert!(s.execute("style.apply", &json!({"ids": [r], "style": st})).is_err(), "no text layer to take it");
    // On some chars (#72): only those take it, and the layer shows no single link.
    let t2 = text(&mut s, 300.0);
    run(&mut s, "style.apply", json!({"ids": [t2], "style": st, "start": 0, "end": 2}));
    let tx = node(&s, t2);
    let td = tx.kind.text().unwrap();
    assert_eq!(td.style_at(0).font_size, 22.0);
    assert_ne!(td.style_at(4).font_size, 22.0);
    assert_eq!(tx.styles.text, None, "mixed: the layer isn't linked as a whole");
}

#[test]
fn text_styles_carry_paragraph_spacing_indent_lists_and_features() {
    // "Supported in text styles": "Paragraph spacing and indentation", "Lists" and "OpenType
    // features", beside the character properties (Create and apply text styles). A style made
    // from a text takes them, applying it sets them, editing one on a styled text unlinks it.
    let mut s = Session::new();
    let td = |s: &Session, n: NodeId| -> TextData { node(s, n).kind.text().unwrap().clone() };
    let t = text(&mut s, 0.0);
    let props = json!({"characters": "One\nTwo", "paragraphSpacing": 12, "paragraphIndent": 8, "listStyle": "bulleted", "features": {"tnum": true, "liga": false}});
    run(&mut s, "node.set", json!({"id": t, "props": props}));
    let st = sid(run(&mut s, "style.create", json!({"type": "text", "name": "Audit", "from": t})));
    let listed = run(&mut s, "style.list", json!({"type": "text"}));
    let audit = listed.as_array().unwrap().iter().find(|x| x["id"] == json!(st)).unwrap();
    assert_eq!(
        audit["paragraph"],
        json!({"paragraph_spacing": 12.0, "paragraph_indent": 8.0, "list": "bulleted", "features": {"liga": false, "tnum": true}})
    );
    // Applying it sets them on a plain text, every paragraph in the list; the layer links.
    let t2 = text(&mut s, 300.0);
    run(&mut s, "node.set", json!({"id": t2, "props": {"characters": "A\nB\nC"}}));
    run(&mut s, "style.apply", json!({"ids": [t2], "style": st}));
    let d = td(&s, t2);
    assert_eq!((d.paragraph_spacing, d.paragraph_indent), (12.0, 8.0));
    assert!((0..3).all(|p| d.para_list(p).list == ListStyle::Bulleted), "{:?}", d.paragraphs);
    assert_eq!(d.features, BTreeMap::from([("liga".to_string(), false), ("tnum".to_string(), true)]));
    assert_eq!(node(&s, t2).styles.text.as_deref(), Some(st.as_str()));
    // Redefining the style moves its layers' paragraph values with the rest.
    let value = json!({"fontSize": 22, "paragraphSpacing": 20, "listStyle": "numbered", "openTypeFeatures": {"tnum": true}});
    run(&mut s, "style.update", json!({"style": st, "value": value}));
    let d = td(&s, t2);
    assert_eq!((d.paragraph_spacing, d.paragraph_indent, d.para_list(1).list), (20.0, 0.0, ListStyle::Numbered));
    assert_eq!(d.features, BTreeMap::from([("tnum".to_string(), true)]));
    assert_eq!(font_size(&s, t2), 22.0);
    assert_eq!(node(&s, t2).styles.text.as_deref(), Some(st.as_str()), "still linked after the update");
    // Editing a paragraph value the style sets unlinks the text, as editing its font does.
    run(&mut s, "node.set", json!({"id": t2, "props": {"paragraphSpacing": 5}}));
    assert_eq!(node(&s, t2).styles.text, None, "paragraph spacing edited: unlinked");
    assert!(td(&s, t2).spans().iter().all(|(_, _, x)| x.style_id.is_none()));
    // On a range, the list goes to the paragraphs touched; the spacing is the layer's. Taking
    // the paragraph out of the style's list unlinks its chars.
    let t3 = text(&mut s, 600.0);
    run(&mut s, "node.set", json!({"id": t3, "props": {"characters": "A\nB\nC"}}));
    run(&mut s, "style.apply", json!({"ids": [t3], "style": st, "start": 0, "end": 1}));
    let d = td(&s, t3);
    assert_eq!((d.para_list(0).list, d.para_list(1).list, d.paragraph_spacing), (ListStyle::Numbered, ListStyle::None, 20.0));
    assert_eq!(d.style_at(0).style_id.as_deref(), Some(st.as_str()));
    run(&mut s, "node.set", json!({"id": t3, "props": {"start": 0, "end": 1, "listStyle": "none"}}));
    assert_eq!(td(&s, t3).style_at(0).style_id, None, "its paragraph left the style's list");
    // A definition given as a value takes the node.set spellings; junk is refused.
    let value = json!({"fontSize": 11, "paragraphSpacing": 4, "listStyle": "bulleted", "features": {"liga": false}});
    let st2 = sid(run(&mut s, "style.create", json!({"type": "text", "name": "Note", "value": value})));
    let want = ParagraphStyle {
        paragraph_spacing: 4.0,
        list: ListStyle::Bulleted,
        features: BTreeMap::from([("liga".to_string(), false)]),
        ..Default::default()
    };
    assert!(matches!(&s.doc().unwrap().style(&st2).unwrap().kind, StyleKind::Text { paragraph, .. } if **paragraph == want));
    assert!(s.execute("style.create", &json!({"type": "text", "name": "Bad", "value": {"listStyle": "dotted"}})).is_err());
    assert!(s.execute("style.create", &json!({"type": "text", "name": "Bad", "value": {"paragraphSpacing": "wide"}})).is_err());
}

#[test]
fn text_styles_carry_the_wrap_style() {
    // Explore text properties: a wrap style can be set on the text layer, a paragraph or a text
    // style. A style made from a text takes its wrap style, applying it sets it,
    // editing it on a styled text unlinks it.
    use figcraft_doc::WrapStyle::{Auto, Balance, Pretty};
    let mut s = Session::new();
    let td = |s: &Session, n: NodeId| -> TextData { node(s, n).kind.text().unwrap().clone() };
    let t = text(&mut s, 0.0);
    run(&mut s, "node.set", json!({"id": t, "props": {"characters": "One\nTwo", "wrapStyle": "balance"}}));
    let st = sid(run(&mut s, "style.create", json!({"type": "text", "name": "Even", "from": t})));
    let listed = run(&mut s, "style.list", json!({"type": "text"}));
    let even = listed.as_array().unwrap().iter().find(|x| x["id"] == json!(st)).unwrap();
    assert_eq!(even["paragraph"]["wrap_style"], json!("balance"), "{even}");
    // Applying it sets the layer's wrap style, with no paragraph overrides, and links the layer.
    let t2 = text(&mut s, 300.0);
    run(&mut s, "node.set", json!({"id": t2, "props": {"characters": "A\nB"}}));
    run(&mut s, "style.apply", json!({"ids": [t2], "style": st}));
    let d = td(&s, t2);
    assert_eq!(d.wrap_style, Balance);
    assert!(d.paragraphs.iter().all(|p| p.wrap.is_none()), "{:?}", d.paragraphs);
    assert_eq!(node(&s, t2).styles.text.as_deref(), Some(st.as_str()));
    // Redefining the style moves the layer and keeps the link.
    run(&mut s, "style.update", json!({"style": st, "value": {"wrapStyle": "pretty"}}));
    let d = td(&s, t2);
    assert_eq!((d.para_wrap_style(0), d.para_wrap_style(1)), (Pretty, Pretty));
    assert_eq!(node(&s, t2).styles.text.as_deref(), Some(st.as_str()), "still linked after the update");
    // Editing the wrap style on the styled text unlinks it.
    run(&mut s, "node.set", json!({"id": t2, "props": {"wrapStyle": "auto"}}));
    assert_eq!(td(&s, t2).wrap_style, Auto);
    assert_eq!(node(&s, t2).styles.text, None, "wrap style edited: unlinked");
    // On a range, the paragraphs touched take it as their own and the layer keeps its style.
    let t3 = text(&mut s, 600.0);
    run(&mut s, "node.set", json!({"id": t3, "props": {"characters": "A\nB"}}));
    run(&mut s, "style.apply", json!({"ids": [t3], "style": st, "start": 0, "end": 1}));
    let d = td(&s, t3);
    assert_eq!((d.wrap_style, d.para_wrap_style(0), d.para_wrap_style(1)), (Auto, Pretty, Auto));
    // A definition given as a value takes the node.set spellings; junk is refused.
    let st2 = sid(run(&mut s, "style.create", json!({"type": "text", "name": "Note", "value": {"wrapStyle": "balance"}})));
    let want = ParagraphStyle { wrap_style: Balance, ..Default::default() };
    assert!(matches!(&s.doc().unwrap().style(&st2).unwrap().kind, StyleKind::Text { paragraph, .. } if **paragraph == want));
    assert!(s.execute("style.create", &json!({"type": "text", "name": "Bad", "value": {"wrapStyle": "zigzag"}})).is_err());
    assert!(s.execute("style.create", &json!({"type": "text", "name": "Bad", "value": {"textWrap": 3}})).is_err());
}

#[test]
fn styles_are_organised_by_slash_names_order_and_duplicates() {
    // Documented: "/" in a name groups styles in folders; moving a style to another folder renames
    // it to match ("Brand/Teal" into Brand/Site → "Brand/Site/Teal"); dragging changes the
    // order; a duplicate lands right under its original. Renaming a folder renames what's in it
    // (the folder is part of each name). Docs silent on the duplicate's name: "<name> copy", as
    // for variables.
    let mut s = Session::new();
    let mk = |s: &mut Session, name: &str| sid(run(s, "style.create", json!({"type": "paint", "name": name, "value": ["#FF00FF"]})));
    let a = mk(&mut s, "Brand/Teal");
    let b = mk(&mut s, "Brand/Site/Ink");
    let c = mk(&mut s, "Gray/100");
    let names = |s: &Session| s.doc().unwrap().styles.iter().map(|x| x.name.clone()).collect::<Vec<_>>();
    // Into a folder: renamed, placed where dropped (before `c`).
    run(&mut s, "style.move", json!({"styles": [a], "folder": "Brand/Site", "before": c}));
    assert_eq!(names(&s), ["Brand/Site/Ink", "Brand/Site/Teal", "Gray/100"]);
    // Reorder only (no folder given): to the top.
    run(&mut s, "style.move", json!({"styles": [c], "before": b}));
    assert_eq!(names(&s), ["Gray/100", "Brand/Site/Ink", "Brand/Site/Teal"]);
    // Out of every folder (folder ""), to the end.
    run(&mut s, "style.move", json!({"styles": [b], "folder": ""}));
    assert_eq!(names(&s), ["Gray/100", "Brand/Site/Teal", "Ink"]);
    // Renaming a folder renames what's in it (and only that: "Brand/Siteplan" isn't inside).
    mk(&mut s, "Brand/Siteplan/X");
    run(&mut s, "style.renameFolder", json!({"folder": "Brand/Site", "name": "Brand/News"}));
    assert_eq!(names(&s), ["Gray/100", "Brand/News/Teal", "Ink", "Brand/Siteplan/X"]);
    // With a type, only that type's styles in the folder are renamed.
    run(&mut s, "style.create", json!({"type": "text", "name": "Brand/News/Body", "value": {"fontFamily": "Inter"}}));
    run(&mut s, "style.renameFolder", json!({"folder": "Brand/News", "name": "Brand/Blog", "type": "text"}));
    assert_eq!(names(&s), ["Gray/100", "Brand/News/Teal", "Ink", "Brand/Siteplan/X", "Brand/Blog/Body"]);
    assert!(s.execute("style.renameFolder", &json!({"folder": "Brand/News", "name": "X", "type": "colour"})).is_err());
    // A duplicate sits right below its original, with the same definition and description.
    run(&mut s, "style.update", json!({"style": c, "description": "Lightest"}));
    let d = sid(run(&mut s, "style.duplicate", json!({"style": c})));
    assert_eq!(names(&s)[..2], ["Gray/100".to_string(), "Gray/100 copy".to_string()]);
    let doc = s.doc().unwrap();
    let (orig, copy) = (doc.style(&c).unwrap(), doc.style(&d).unwrap());
    assert_eq!((copy.kind.clone(), copy.description.as_str()), (orig.kind.clone(), "Lightest"));
    // Names are trimmed per folder part; empty names are refused; each move is one undo step.
    run(&mut s, "style.update", json!({"style": d, "name": " Gray / 200 "}));
    assert_eq!(s.doc().unwrap().style(&d).unwrap().name, "Gray/200");
    assert!(s.execute("style.update", &json!({"style": d, "name": " / "})).is_err());
    assert!(s.execute("style.create", &json!({"type": "paint", "name": "", "value": ["#000000"]})).is_err());
    assert!(s.execute("style.move", &json!({"styles": ["nope"]})).is_err());
    let before = names(&s);
    run(&mut s, "style.move", json!({"styles": [d], "before": c}));
    s.undo().unwrap();
    assert_eq!(names(&s), before);
}

#[test]
fn descriptions_and_library_styles() {
    // Documented: styles have descriptions (shown in the picker). Library styles are read-only in
    // files using them (edits happen in the library file; covered by `library_tests`).
    let mut s = Session::new();
    let st = sid(run(&mut s, "style.create", json!({"type": "paint", "name": "A", "value": ["#000000"], "description": "Primary text"})));
    assert_eq!(s.doc().unwrap().style(&st).unwrap().description, "Primary text");
    run(&mut s, "style.update", json!({"style": st, "description": "Body text"}));
    assert_eq!(s.doc().unwrap().style(&st).unwrap().description, "Body text");
}

#[test]
fn a_style_without_paragraph_values_keeps_a_bulleted_text_linked() {
    // Styles from older files set no paragraph values, so a list or spacing on their text isn't
    // an edit of the style: it stays linked (docs silent, pinned to how such files worked).
    let mut s = Session::new();
    let t = text(&mut s, 0.0);
    run(
        &mut s,
        "node.set",
        json!({"id": t, "props": {"characters": "A
B"}}),
    );
    let st = sid(run(&mut s, "style.create", json!({"type": "text", "name": "Plain", "value": {"fontSize": 11}})));
    run(&mut s, "style.apply", json!({"ids": [t], "style": st}));
    run(&mut s, "node.set", json!({"id": t, "props": {"listStyle": "bulleted", "paragraphSpacing": 6}}));
    assert_eq!(node(&s, t).styles.text.as_deref(), Some(st.as_str()));
}
