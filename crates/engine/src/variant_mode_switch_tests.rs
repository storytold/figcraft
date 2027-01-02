//! A nested instance whose variant property is bound to a string variable switches variant when
//! the mode around it changes, and keeps what the main around it overrides: a Button main makes
//! its Chip's tint red, and a Button instance in a frame set to Dark shows the Dark Chip with that
//! red tint (the reference tool applies an enclosing main's overrides over whichever variant).

use serde_json::{Value, json};

use crate::Session;
use figcraft_doc::{NodeId, NodeKind, Sizing};

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    match s.execute(cmd, &p) {
        Ok(v) => v,
        Err(e) => panic!("{cmd}: {e}"),
    }
}

fn id_of(v: &Value) -> u64 {
    v["id"].as_u64().or_else(|| v["ids"][0].as_u64()).unwrap_or_else(|| panic!("no id in {v}"))
}

/// A `name` frame holding a `Tint` rectangle filled `fill`; returns (frame, tint).
fn variant(s: &mut Session, name: &str, x: f64, fill: &str) -> (u64, u64) {
    let f = id_of(&ex(s, "frame.create", json!({"x": x, "y": 0, "width": 40, "height": 20, "name": name})));
    let t =
        id_of(&ex(s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 40, "height": 20, "parent": f, "name": "Tint", "props": {"fill": fill}})));
    (f, t)
}

fn fill_hex(s: &Session, id: NodeId) -> String {
    s.doc().unwrap().node(id).unwrap().fills[0].solid_color().unwrap().to_hex()
}

/// The scene: Light and Dark Chip variants (a white or black `Tint`), a Button main holding a
/// Chip whose tint it makes red and whose Mode it binds to the variable, and a Button instance in
/// a `Screen` frame. Returns the session, the screen and the Button instance.
fn scene() -> (Session, u64, u64) {
    let mut s = Session::new();
    ex(&mut s, "file.new", json!({}));
    ex(&mut s, "variable.createCollection", json!({"name": "Scheme", "modes": ["Light", "Dark"]}));
    ex(&mut s, "variable.create", json!({"collection": "Scheme", "name": "Mode", "type": "string", "values": {"Light": "Light", "Dark": "Dark"}}));
    let (light, _) = variant(&mut s, "Mode=Light", 0.0, "#FFFFFF");
    let (dark, _) = variant(&mut s, "Mode=Dark", 60.0, "#000000");
    for f in [light, dark] {
        ex(&mut s, "component.create", json!({"ids": [f]}));
    }
    let comps: Vec<u64> = [light, dark]
        .iter()
        .map(|f| {
            let doc = s.doc().unwrap();
            let n = doc.node(NodeId(*f)).unwrap();
            if matches!(n.kind, NodeKind::Component { .. }) { *f } else { n.children[0].0 }
        })
        .collect();
    ex(&mut s, "component.combineVariants", json!({"ids": comps}));
    // A Button main holding a Chip (Light) whose tint it makes red, its Mode bound to the variable.
    let button = id_of(&ex(&mut s, "frame.create", json!({"x": 200, "y": 0, "width": 40, "height": 20, "name": "Button"})));
    let chip = id_of(&ex(&mut s, "instance.create", json!({"component": comps[0], "x": 0, "y": 0, "parent": button})));
    ex(&mut s, "component.create", json!({"ids": [button]}));
    let tint_in_main = {
        let doc = s.doc().unwrap();
        doc.subtree(NodeId(chip)).into_iter().find(|i| doc.node(*i).is_some_and(|n| n.name == "Tint")).unwrap()
    };
    ex(&mut s, "node.set", json!({"ids": [tint_in_main.0], "props": {"fill": "#FF0000"}}));
    ex(&mut s, "variable.bind", json!({"ids": [chip], "field": "componentProperties/Mode", "variable": "Mode"}));
    // A screen with a Button, switched to Dark.
    let screen = id_of(&ex(&mut s, "frame.create", json!({"x": 0, "y": 200, "width": 100, "height": 60, "name": "Screen"})));
    let main_button = {
        let doc = s.doc().unwrap();
        doc.nodes().find(|n| n.name == "Button" && matches!(n.kind, NodeKind::Component { .. })).unwrap().id
    };
    let used = id_of(&ex(&mut s, "instance.create", json!({"component": main_button.0, "x": 10, "y": 10, "parent": screen})));
    (s, screen, used)
}

/// The Button instance's Chip shows the Dark variant with the Button main's red tint.
fn assert_dark_with_red_tint(s: &Session, used: u64) {
    let doc = s.doc().unwrap();
    let used_chip = doc
        .subtree(NodeId(used))
        .into_iter()
        .find(|i| doc.node(*i).is_some_and(|n| matches!(n.kind, NodeKind::Instance { .. }) && n.id.0 != used))
        .unwrap();
    let NodeKind::Instance { component, .. } = &doc.node(used_chip).unwrap().kind else { panic!("not an instance") };
    assert_eq!(doc.node(*component).unwrap().name, "Mode=Dark");
    let tint = doc.subtree(used_chip).into_iter().find(|i| doc.node(*i).is_some_and(|n| n.name == "Tint")).unwrap();
    assert_eq!(fill_hex(s, tint), "FF0000", "the Button main's red tint stays on the Dark variant");
}

#[test]
fn a_nested_variant_bound_to_a_mode_keeps_its_mains_overrides_when_the_mode_switches() {
    let (mut s, screen, used) = scene();
    ex(&mut s, "variable.setMode", json!({"ids": [screen], "collection": "Scheme", "mode": "Dark"}));
    assert_dark_with_red_tint(&s, used);
}

/// Rebuilding the instances of a component that just arrived (what loading the file as a library
/// does) keeps a nested instance a component stretched past its own main.
#[test]
fn rebuilding_a_component_keeps_a_nested_instance_stretched_past_its_variant() {
    let mut s = Session::new();
    ex(&mut s, "file.new", json!({}));
    let glass = id_of(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 48, "height": 48, "name": "Glass"})));
    ex(
        &mut s,
        "shape.rectangle",
        json!({"x": 0, "y": 0, "width": 48, "height": 48, "parent": glass, "name": "Fill", "props": {"constraints": {"horizontal": "leftRight", "vertical": "topBottom"}}}),
    );
    ex(&mut s, "component.create", json!({"ids": [glass]}));
    let main = {
        let doc = s.doc().unwrap();
        let n = doc.node(NodeId(glass)).unwrap();
        if matches!(n.kind, NodeKind::Component { .. }) { glass } else { n.children[0].0 }
    };
    let bar = id_of(&ex(&mut s, "frame.create", json!({"x": 0, "y": 80, "width": 200, "height": 40, "name": "Bar"})));
    let nested = id_of(&ex(&mut s, "instance.create", json!({"component": main, "x": 0, "y": 0, "parent": bar})));
    ex(
        &mut s,
        "node.set",
        json!({"id": nested, "props": {"x": -4, "y": -4, "width": 208, "height": 48, "absolute": true, "constraints": {"horizontal": "leftRight", "vertical": "topBottom"}}}),
    );
    ex(&mut s, "component.create", json!({"ids": [bar]}));
    let inside = {
        let doc = s.doc().unwrap();
        doc.subtree(NodeId(bar)).into_iter().find(|i| doc.node(*i).is_some_and(|n| matches!(n.kind, NodeKind::Instance { .. }))).unwrap()
    };
    crate::components::sync_instance(s.doc_mut().unwrap(), inside);
    let doc = s.doc().unwrap();
    let n = doc.node(inside).unwrap();
    assert!(n.width > 150.0 && n.height > 40.0, "the stretched glass stays, got {}×{}", n.width, n.height);
    let fill = doc.subtree(inside).into_iter().find(|i| doc.node(*i).is_some_and(|c| c.name == "Fill")).unwrap();
    let f = doc.node(fill).unwrap();
    assert!(f.width > 150.0, "its fill stretches with it, got {}", f.width);
}

/// An unresized nested instance still has its main's previous size, so growing the main reaches it.
/// One the enclosing component stretched keeps that size. A full rebuild is what a size edit falls
/// back to when another copy of the main no longer matches it.
#[test]
fn an_unresized_nested_instance_follows_its_main_while_a_stretched_one_keeps_its_size() {
    let mut s = Session::new();
    ex(&mut s, "file.new", json!({}));
    let glass = id_of(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 48, "height": 48, "name": "Glass"})));
    ex(&mut s, "component.create", json!({"ids": [glass]}));
    let main = {
        let doc = s.doc().unwrap();
        let n = doc.node(NodeId(glass)).unwrap();
        if matches!(n.kind, NodeKind::Component { .. }) { glass } else { n.children[0].0 }
    };
    let mut hold = |name: &str, y: f64, resize: bool| {
        let bar = id_of(&ex(&mut s, "frame.create", json!({"x": 0, "y": y, "width": 220, "height": 60, "name": name})));
        let nested = id_of(&ex(&mut s, "instance.create", json!({"component": main, "x": 0, "y": 0, "parent": bar})));
        if resize {
            ex(
                &mut s,
                "node.set",
                json!({"id": nested, "props": {"width": 200, "height": 48, "absolute": true, "constraints": {"horizontal": "leftRight", "vertical": "topBottom"}}}),
            );
        }
        ex(&mut s, "component.create", json!({"ids": [bar]}));
        let doc = s.doc().unwrap();
        doc.subtree(NodeId(bar)).into_iter().find(|i| doc.node(*i).is_some_and(|n| matches!(n.kind, NodeKind::Instance { .. }))).unwrap()
    };
    let plain = hold("Plain", 80.0, false);
    let stretched = hold("Stretched", 180.0, true);
    crate::components::FULL_REBUILD.with(|f| f.set(true));
    ex(&mut s, "node.set", json!({"id": main, "props": {"width": 80, "height": 70}}));
    crate::components::FULL_REBUILD.with(|f| f.set(false));
    let doc = s.doc().unwrap();
    let plain_n = doc.node(plain).unwrap();
    assert!(plain_n.width > 70.0 && plain_n.height > 60.0, "the unresized copy follows the main, got {}×{}", plain_n.width, plain_n.height);
    assert!(!plain_n.overrides.contains("size"), "following the main is not a size override");
    let stretched_n = doc.node(stretched).unwrap();
    assert!(stretched_n.width > 150.0, "the stretched copy keeps the component's size, got {}", stretched_n.width);
}

/// A 48×48 Glass main and a Bar component holding an instance of it sized 120×48; returns the
/// session, the Glass main and that nested instance.
fn bar_with_wide_glass() -> (Session, u64, NodeId) {
    let mut s = Session::new();
    ex(&mut s, "file.new", json!({}));
    let glass = id_of(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 48, "height": 48, "name": "Glass"})));
    ex(&mut s, "component.create", json!({"ids": [glass]}));
    let main = {
        let doc = s.doc().unwrap();
        let n = doc.node(NodeId(glass)).unwrap();
        if matches!(n.kind, NodeKind::Component { .. }) { glass } else { n.children[0].0 }
    };
    let bar = id_of(&ex(&mut s, "frame.create", json!({"x": 0, "y": 80, "width": 220, "height": 60, "name": "Bar"})));
    ex(&mut s, "instance.create", json!({"component": main, "x": 0, "y": 0, "parent": bar}));
    ex(&mut s, "component.create", json!({"ids": [bar]}));
    let nested = {
        let doc = s.doc().unwrap();
        doc.nodes().find(|n| matches!(n.kind, NodeKind::Instance { component, .. } if component == NodeId(main))).unwrap().id
    };
    ex(&mut s, "node.set", json!({"id": nested.0, "props": {"width": 120, "height": 48}}));
    (s, main, nested)
}

/// The Glass main grows to the nested instance's 120 and then shrinks to 80.
fn pass_main_through_120(s: &mut Session, main: u64) {
    for width in [120, 80] {
        ex(s, "node.set", json!({"id": main, "props": {"width": width}}));
    }
}

/// A nested instance the user sized keeps that size while its main grows to it and then past it:
/// meeting the main's size once does not hand the size back to the main.
#[test]
fn a_users_nested_size_stays_after_the_main_reaches_it_and_moves_on() {
    let (mut s, main, nested) = bar_with_wide_glass();
    pass_main_through_120(&mut s, main);
    let n = s.doc().unwrap().node(nested).unwrap();
    assert!(n.width > 100.0, "the user's width stays, got {}", n.width);
    assert!(n.overrides.contains("size"), "the size is still the user's override");
}

/// The same with a size the component placed and no override recorded (as a file can carry it):
/// the first edit sees the width differ from the main's old one, so the second keeps it too.
#[test]
fn a_placed_nested_size_stays_after_the_main_passes_through_it() {
    let (mut s, main, nested) = bar_with_wide_glass();
    s.doc_mut().unwrap().node_mut(nested).unwrap().overrides.clear();
    pass_main_through_120(&mut s, main);
    let n = s.doc().unwrap().node(nested).unwrap();
    assert!(n.width > 100.0, "the placed width stays, got {}", n.width);
}

/// A size the component placed is a size override like a user's resize: one override holds both
/// axes, so the two answer later main edits (width, then height) with the same size.
#[test]
fn a_placed_nested_size_answers_main_edits_as_a_users_size_does() {
    let edited = |placed: bool| {
        let (mut s, main, nested) = bar_with_wide_glass();
        if placed {
            s.doc_mut().unwrap().node_mut(nested).unwrap().overrides.clear();
        }
        ex(&mut s, "node.set", json!({"id": main, "props": {"width": 60}}));
        ex(&mut s, "node.set", json!({"id": main, "props": {"height": 70}}));
        let n = s.doc().unwrap().node(nested).unwrap();
        (n.width, n.height)
    };
    assert_eq!(edited(true), edited(false));
}

/// A placed instance under a hugging main, with no size or resizing override yet, keeps the size
/// it was given and the Fixed sizing that holds it. The rebuild would otherwise take the main's Hug.
#[test]
fn a_placed_instance_under_a_hugging_main_keeps_its_fixed_size() {
    let mut s = Session::new();
    ex(&mut s, "file.new", json!({}));
    let glass = id_of(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 48, "height": 48, "name": "Glass"})));
    ex(&mut s, "node.set", json!({"id": glass, "props": {"layout": "horizontal", "padding": 0, "gap": 0, "sizingH": "hug", "sizingV": "hug"}}));
    ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 48, "height": 48, "parent": glass, "name": "Fill"}));
    ex(&mut s, "component.create", json!({"ids": [glass]}));
    let main = {
        let doc = s.doc().unwrap();
        let n = doc.node(NodeId(glass)).unwrap();
        if matches!(n.kind, NodeKind::Component { .. }) { glass } else { n.children[0].0 }
    };
    let bar = id_of(&ex(&mut s, "frame.create", json!({"x": 0, "y": 80, "width": 220, "height": 60, "name": "Bar"})));
    let nested = id_of(&ex(&mut s, "instance.create", json!({"component": main, "x": 0, "y": 0, "parent": bar})));
    ex(&mut s, "node.set", json!({"id": nested, "props": {"width": 200, "height": 44, "sizingH": "fixed", "sizingV": "fixed"}}));
    ex(&mut s, "component.create", json!({"ids": [bar]}));
    let inside = {
        let doc = s.doc().unwrap();
        doc.subtree(NodeId(bar)).into_iter().find(|i| doc.node(*i).is_some_and(|n| matches!(n.kind, NodeKind::Instance { .. }))).unwrap()
    };
    {
        let n = s.doc_mut().unwrap().node_mut(inside).unwrap();
        n.overrides.remove("size");
        n.overrides.remove("resizing");
    }
    crate::components::sync_instance(s.doc_mut().unwrap(), inside);
    let n = s.doc().unwrap().node(inside).unwrap();
    assert!(n.width > 150.0 && n.height > 40.0, "the placed size stays, got {}×{}", n.width, n.height);
    assert_eq!((n.child_layout.sizing_h, n.child_layout.sizing_v), (Sizing::Fixed, Sizing::Fixed), "Hug from the main does not replace it");
}

/// A 48×48 Light glass variant and a `dark_width`×48 Dark one, a Bar main placing the Light one at
/// `placed` with its Mode bound to the variable, and a Bar instance in a frame switched to Dark.
/// Returns the session and the glass pane in that instance.
fn switched_pane(dark_width: f64, placed: (f64, f64)) -> (Session, NodeId) {
    let mut s = Session::new();
    ex(&mut s, "file.new", json!({}));
    ex(&mut s, "variable.createCollection", json!({"name": "Scheme", "modes": ["Light", "Dark"]}));
    ex(&mut s, "variable.create", json!({"collection": "Scheme", "name": "Mode", "type": "string", "values": {"Light": "Light", "Dark": "Dark"}}));
    let mut pane = |name: &str, x: f64, width: f64| {
        let f = id_of(&ex(&mut s, "frame.create", json!({"x": x, "y": 0, "width": width, "height": 48, "name": name})));
        ex(
            &mut s,
            "shape.rectangle",
            json!({"x": 0, "y": 0, "width": width, "height": 48, "parent": f, "name": "Fill", "props": {"constraints": {"horizontal": "leftRight", "vertical": "topBottom"}}}),
        );
        f
    };
    let light = pane("Mode=Light", 0.0, 48.0);
    let dark = pane("Mode=Dark", 80.0, dark_width);
    for f in [light, dark] {
        ex(&mut s, "component.create", json!({"ids": [f]}));
    }
    let comps: Vec<u64> = [light, dark]
        .iter()
        .map(|f| {
            let doc = s.doc().unwrap();
            let n = doc.node(NodeId(*f)).unwrap();
            if matches!(n.kind, NodeKind::Component { .. }) { *f } else { n.children[0].0 }
        })
        .collect();
    ex(&mut s, "component.combineVariants", json!({"ids": comps}));
    let bar = id_of(&ex(&mut s, "frame.create", json!({"x": 0, "y": 120, "width": 236, "height": 54, "name": "Bar"})));
    ex(&mut s, "node.set", json!({"id": bar, "props": {"layout": "horizontal"}}));
    let glass = id_of(&ex(&mut s, "instance.create", json!({"component": comps[0], "x": 0, "y": 0, "parent": bar})));
    ex(
        &mut s,
        "node.set",
        json!({"id": glass, "props": {"x": -4, "y": -4, "width": placed.0, "height": placed.1, "absolute": true, "constraints": {"horizontal": "leftRight", "vertical": "topBottom"}}}),
    );
    ex(&mut s, "component.create", json!({"ids": [bar]}));
    let glass_in_main = {
        let doc = s.doc().unwrap();
        let light = NodeId(comps[0]);
        let dark = NodeId(comps[1]);
        doc.subtree(NodeId(bar))
            .into_iter()
            .find(|i| doc.node(*i).is_some_and(|n| matches!(n.kind, NodeKind::Instance { component, .. } if component == light || component == dark)))
            .unwrap()
    };
    ex(&mut s, "variable.bind", json!({"ids": [glass_in_main.0], "field": "componentProperties/Mode", "variable": "Mode"}));
    let screen = id_of(&ex(&mut s, "frame.create", json!({"x": 0, "y": 300, "width": 300, "height": 80, "name": "Screen"})));
    let main_bar = {
        let doc = s.doc().unwrap();
        doc.nodes().find(|n| n.name == "Bar" && matches!(n.kind, NodeKind::Component { .. })).unwrap().id
    };
    let used = id_of(&ex(&mut s, "instance.create", json!({"component": main_bar.0, "x": 10, "y": 10, "parent": screen})));
    ex(&mut s, "variable.setMode", json!({"ids": [screen], "collection": "Scheme", "mode": "Dark"}));
    let doc = s.doc().unwrap();
    let pane = doc
        .subtree(NodeId(used))
        .into_iter()
        .find(|i| {
            doc.node(*i).is_some_and(
                |n| matches!(n.kind, NodeKind::Instance { component, .. } if doc.node(component).is_some_and(|c| c.name.starts_with("Mode="))),
            )
        })
        .unwrap();
    (s, pane)
}

/// A glass pane the bar stretches over itself (a 48 variant placed at 244×62) keeps that size when
/// its Mode variable switches variant. The variant's own size would leave a small square.
#[test]
fn a_stretched_nested_variant_keeps_its_placed_size_when_the_mode_switches() {
    let (s, pane) = switched_pane(48.0, (244.0, 62.0));
    let doc = s.doc().unwrap();
    let n = doc.node(pane).unwrap();
    assert!(n.width > 200.0 && n.height > 50.0, "the stretched glass stays over the bar, got {}×{}", n.width, n.height);
    let fill = doc.subtree(pane).into_iter().find(|i| doc.node(*i).is_some_and(|c| c.name == "Fill")).unwrap();
    let f = doc.node(fill).unwrap();
    assert!(f.width > 200.0 && f.height > 50.0, "its fill stretches with it, got {}×{}", f.width, f.height);
}

/// A pane the bar stretches only in height keeps that height, and its width follows the Dark
/// variant, which is wider than the Light one it was placed from.
#[test]
fn a_nested_variant_stretched_on_one_axis_follows_the_new_variant_on_the_other() {
    let (s, pane) = switched_pane(72.0, (48.0, 62.0));
    let n = s.doc().unwrap().node(pane).unwrap();
    assert!(n.height > 50.0, "the stretched height stays, got {}", n.height);
    assert!(n.width > 60.0, "the width follows the wider Dark variant, got {}", n.width);
}

/// After the switch kept that height, widening the Dark main still widens the pane: the size kept
/// for one axis does not hold the other at the variant's old width.
#[test]
fn a_kept_height_does_not_stop_the_width_following_a_later_main_edit() {
    let (mut s, pane) = switched_pane(72.0, (48.0, 62.0));
    let dark = s.doc().unwrap().nodes().find(|n| n.name == "Mode=Dark" && matches!(n.kind, NodeKind::Component { .. })).unwrap().id;
    ex(&mut s, "node.set", json!({"id": dark.0, "props": {"width": 96}}));
    let n = s.doc().unwrap().node(pane).unwrap();
    assert!(n.width > 80.0, "the width follows the edited Dark main, got {}", n.width);
    assert!(n.height > 50.0, "the stretched height stays, got {}", n.height);
}

/// Light and Dark Chip variants and a `Mode` string variable set to Light; returns the session and
/// the two variants.
fn chip_variants() -> (Session, [u64; 2]) {
    let mut s = Session::new();
    ex(&mut s, "file.new", json!({}));
    ex(&mut s, "variable.createCollection", json!({"name": "Demo"}));
    ex(&mut s, "variable.create", json!({"collection": "Demo", "name": "Mode", "type": "string", "value": "Light"}));
    let (light, _) = variant(&mut s, "Mode=Light", 0.0, "#FFFFFF");
    let (dark, _) = variant(&mut s, "Mode=Dark", 60.0, "#000000");
    for f in [light, dark] {
        ex(&mut s, "component.create", json!({"ids": [f]}));
    }
    let comps = [light, dark].map(|f| {
        let doc = s.doc().unwrap();
        let n = doc.node(NodeId(f)).unwrap();
        if matches!(n.kind, NodeKind::Component { .. }) { f } else { n.children[0].0 }
    });
    ex(&mut s, "component.combineVariants", json!({"ids": comps}));
    (s, comps)
}

fn variant_shown(s: &Session, id: NodeId) -> String {
    let doc = s.doc().unwrap();
    let NodeKind::Instance { component, .. } = &doc.node(id).unwrap().kind else { panic!("not an instance") };
    doc.node(*component).unwrap().name.clone()
}

/// A Chip's Mode bound inside a Button instance (not in the Button main) keeps following the
/// variable after the first switch: the rebuild that switch causes keeps the binding.
#[test]
fn a_variant_bound_inside_an_instance_keeps_following_the_variable() {
    let (mut s, comps) = chip_variants();
    let button = id_of(&ex(&mut s, "frame.create", json!({"x": 200, "y": 0, "width": 40, "height": 20, "name": "Button"})));
    ex(&mut s, "instance.create", json!({"component": comps[0], "x": 0, "y": 0, "parent": button}));
    ex(&mut s, "component.create", json!({"ids": [button]}));
    let main_button = s.doc().unwrap().nodes().find(|n| n.name == "Button" && matches!(n.kind, NodeKind::Component { .. })).unwrap().id;
    let used = id_of(&ex(&mut s, "instance.create", json!({"component": main_button.0, "x": 0, "y": 100})));
    let chip = {
        let doc = s.doc().unwrap();
        doc.subtree(NodeId(used)).into_iter().find(|i| *i != NodeId(used) && matches!(doc.node(*i).unwrap().kind, NodeKind::Instance { .. })).unwrap()
    };
    ex(&mut s, "variable.bind", json!({"ids": [chip.0], "field": "componentProperties/Mode", "variable": "Mode"}));
    for mode in ["Dark", "Light", "Dark", "Light"] {
        ex(&mut s, "variable.set", json!({"variable": "Mode", "value": mode}));
        assert_eq!(variant_shown(&s, chip), format!("Mode={mode}"));
    }
    assert!(s.doc().unwrap().node(chip).unwrap().overrides.contains("props"), "the binding is the copy's own");
    ex(&mut s, "variable.bind", json!({"ids": [chip.0], "field": "componentProperties/Mode", "variable": null}));
    assert!(!s.doc().unwrap().node(chip).unwrap().overrides.contains("props"), "unbound, the copy follows its main again");
}

/// A Card copy inside a Panel instance keeps a property value of its own when the Panel main binds
/// another of its properties: the shared binding does not cover the Card's other values.
#[test]
fn a_nested_copy_s_own_property_value_stays_beside_a_property_its_main_binds() {
    let mut s = Session::new();
    ex(&mut s, "file.new", json!({}));
    ex(&mut s, "variable.createCollection", json!({"name": "Flags"}));
    ex(&mut s, "variable.create", json!({"collection": "Flags", "name": "badge", "type": "boolean", "value": true}));
    let card = id_of(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 200, "height": 100, "name": "Card"})));
    let title = id_of(&ex(&mut s, "text.create", json!({"text": "Hello", "x": 10, "y": 10, "parent": card})));
    let dot = id_of(&ex(&mut s, "shape.ellipse", json!({"x": 170, "y": 10, "width": 20, "height": 20, "parent": card})));
    let card = id_of(&ex(&mut s, "component.create", json!({"ids": [card]})));
    ex(&mut s, "component.addProperty", json!({"id": dot, "name": "Show dot", "type": "boolean", "default": true}));
    ex(&mut s, "component.addProperty", json!({"id": card, "name": "Title", "type": "text", "layer": title}));
    let panel = id_of(&ex(&mut s, "frame.create", json!({"x": 0, "y": 200, "width": 240, "height": 140, "name": "Panel"})));
    let card_in_main = id_of(&ex(&mut s, "instance.create", json!({"component": card, "x": 0, "y": 0, "parent": panel})));
    let panel = id_of(&ex(&mut s, "component.create", json!({"ids": [panel]})));
    ex(&mut s, "variable.bind", json!({"ids": [card_in_main], "field": "componentProperties/Show dot", "variable": "badge"}));
    let used = id_of(&ex(&mut s, "instance.create", json!({"component": panel, "x": 300, "y": 200})));
    let (card_copy, title_copy) = {
        let doc = s.doc().unwrap();
        let card_copy = doc.subtree(NodeId(used)).into_iter().find(|i| doc.node(*i).unwrap().source == Some(NodeId(card_in_main))).unwrap();
        let title_copy = doc.subtree(card_copy).into_iter().find(|i| matches!(doc.node(*i).unwrap().kind, NodeKind::Text(_))).unwrap();
        (card_copy, title_copy)
    };
    ex(&mut s, "instance.setProperties", json!({"ids": [card_copy.0], "properties": {"Title": "Mine"}}));
    assert_eq!(s.doc().unwrap().node(title_copy).unwrap().kind.text().unwrap().characters, "Mine");
}

/// A top-level instance's bound property is its own, as its property values are: no override.
#[test]
fn a_variant_bound_on_a_top_level_instance_is_no_override() {
    let (mut s, comps) = chip_variants();
    let chip = id_of(&ex(&mut s, "instance.create", json!({"component": comps[0], "x": 0, "y": 100})));
    ex(&mut s, "variable.bind", json!({"ids": [chip], "field": "componentProperties/Mode", "variable": "Mode"}));
    ex(&mut s, "variable.set", json!({"variable": "Mode", "value": "Dark"}));
    let n = s.doc().unwrap().node(NodeId(chip)).unwrap();
    assert!(n.overrides.is_empty(), "{:?}", n.overrides);
}

/// An opened file settles the same way: its layers inherit the main's overrides (as a `.fig`
/// file's instances do) when the variant switches on load.
#[test]
fn an_opened_files_nested_variant_keeps_its_mains_overrides() {
    let (mut s, screen, used) = scene();
    let doc = s.doc_mut().unwrap();
    let coll = doc.variables.collections.iter().find(|c| c.name == "Scheme").unwrap().clone();
    let dark = coll.modes.iter().find(|m| m.name == "Dark").unwrap().id.clone();
    doc.get_mut(NodeId(screen)).unwrap().var_modes.insert(coll.id.clone(), dark);
    crate::cmd::styles::apply_prop_bindings_on_load(doc);
    assert_dark_with_red_tint(&s, used);
}

/// Each instance in the `Screen` frame: the variant it shows and its `Label` text.
fn screen_shows(s: &Session) -> Vec<(String, String)> {
    let doc = s.doc().unwrap();
    let screen = doc.nodes().find(|n| n.name == "Screen").unwrap();
    screen
        .children
        .iter()
        .map(|i| {
            let NodeKind::Instance { component, .. } = &doc.node(*i).unwrap().kind else { panic!("not an instance") };
            let label = doc.subtree(*i).into_iter().find_map(|l| doc.node(l).filter(|n| n.name == "Label")).unwrap();
            (doc.node(*component).unwrap().name.clone(), label.kind.text().unwrap().characters.clone())
        })
        .collect()
}

/// A boolean variable picks between `On=false` and `On=true` variants and a number variable
/// between `Size=1` and `Size=2`: switching the frame's mode switches both instances, keeps their
/// typed labels, and the saved file opens showing the same.
#[test]
fn boolean_and_number_variables_select_variants_when_the_mode_switches() {
    let mut s = Session::new();
    ex(&mut s, "file.new", json!({}));
    ex(&mut s, "variable.createCollection", json!({"name": "Scheme", "modes": ["Light", "Dark"]}));
    ex(&mut s, "variable.create", json!({"collection": "Scheme", "name": "On", "type": "boolean", "values": {"Light": false, "Dark": true}}));
    ex(&mut s, "variable.create", json!({"collection": "Scheme", "name": "Size", "type": "number", "values": {"Light": 1, "Dark": 2}}));
    let screen = id_of(&ex(&mut s, "frame.create", json!({"x": 0, "y": 200, "width": 300, "height": 80, "name": "Screen"})));
    for (row, (prop, values)) in [("On", ["false", "true"]), ("Size", ["1", "2"])].into_iter().enumerate() {
        let comps: Vec<u64> = values
            .iter()
            .enumerate()
            .map(|(k, v)| {
                let f =
                    id_of(&ex(&mut s, "frame.create", json!({"x": k * 60, "y": row * 60, "width": 40, "height": 20, "name": format!("{prop}={v}")})));
                ex(&mut s, "text.create", json!({"text": *v, "x": 0, "y": 0, "parent": f, "props": {"name": "Label"}}));
                id_of(&ex(&mut s, "component.create", json!({"ids": [f]})))
            })
            .collect();
        ex(&mut s, "component.combineVariants", json!({"ids": comps}));
        let used = id_of(&ex(&mut s, "instance.create", json!({"component": comps[0], "x": row * 100, "y": 0, "parent": screen})));
        ex(&mut s, "variable.bind", json!({"ids": [used], "field": format!("componentProperties/{prop}"), "variable": prop}));
        let label = {
            let doc = s.doc().unwrap();
            doc.subtree(NodeId(used)).into_iter().find(|i| doc.node(*i).is_some_and(|n| n.name == "Label")).unwrap()
        };
        ex(&mut s, "text.set", json!({"id": label.0, "characters": format!("Typed {prop}")}));
    }
    ex(&mut s, "variable.setMode", json!({"ids": [screen], "collection": "Scheme", "mode": "Dark"}));
    let want = vec![("On=true".to_string(), "Typed On".to_string()), ("Size=2".to_string(), "Typed Size".to_string())];
    assert_eq!(screen_shows(&s), want);
    use base64::Engine as _;
    let data = base64::engine::general_purpose::STANDARD.encode(figcraft_format::save_bytes(s.doc().unwrap(), None).unwrap());
    let mut reopened = Session::new();
    ex(&mut reopened, "file.open", json!({"data": data, "name": "typed-variants.figcraft"}));
    assert_eq!(screen_shows(&reopened), want, "the reopened file shows the same variants and labels");
}

/// A number picks the variant spelled with all its digits: `1.234` is not `1.23`.
#[test]
fn a_number_variable_selects_the_variant_with_its_exact_value() {
    check_mode_variants("number", json!({"Light": 1.23, "Dark": 1.234}), &["1.23", "1.234"], [0, 1]);
}

#[test]
fn boolean_variant_names_accept_title_case_and_prefer_exact_matches() {
    let modes = json!({"Light": false, "Dark": true});
    check_mode_variants("boolean", modes.clone(), &["False", "True"], [0, 1]);
    check_mode_variants("boolean", modes, &["False", "True", "false", "true"], [2, 3]);
}

fn check_mode_variants(kind: &str, modes: Value, names: &[&str], expected: [usize; 2]) {
    let mut s = Session::new();
    ex(&mut s, "file.new", json!({}));
    ex(&mut s, "variable.createCollection", json!({"name": "Scheme", "modes": ["Light", "Dark"]}));
    ex(&mut s, "variable.create", json!({"collection": "Scheme", "name": "Size", "type": kind, "values": modes}));
    let comps: Vec<u64> = names
        .iter()
        .enumerate()
        .map(|(k, v)| {
            let f = id_of(&ex(&mut s, "frame.create", json!({"x": k * 60, "y": 0, "width": 40, "height": 20, "name": format!("Size={v}")})));
            id_of(&ex(&mut s, "component.create", json!({"ids": [f]})))
        })
        .collect();
    ex(&mut s, "component.combineVariants", json!({"ids": comps}));
    let screen = id_of(&ex(&mut s, "frame.create", json!({"x": 0, "y": 200, "width": 100, "height": 60, "name": "Screen"})));
    let used = id_of(&ex(&mut s, "instance.create", json!({"component": comps[0], "x": 0, "y": 0, "parent": screen})));
    ex(&mut s, "variable.bind", json!({"ids": [used], "field": "componentProperties/Size", "variable": "Size"}));
    let shown = |s: &Session| match s.doc().unwrap().node(NodeId(used)).unwrap().kind {
        NodeKind::Instance { component, .. } => component.0,
        _ => panic!("not an instance"),
    };
    assert_eq!(shown(&s), comps[expected[0]]);
    ex(&mut s, "variable.setMode", json!({"ids": [screen], "collection": "Scheme", "mode": "Dark"}));
    assert_eq!(shown(&s), comps[expected[1]]);
    ex(&mut s, "variable.setMode", json!({"ids": [screen], "collection": "Scheme", "mode": "Light"}));
    assert_eq!(shown(&s), comps[expected[0]]);
}

/// A variant property takes string, number and boolean variables, never a colour.
#[test]
fn a_colour_variable_cannot_select_a_variant() {
    let (mut s, _, _) = scene();
    ex(&mut s, "variable.create", json!({"collection": "Scheme", "name": "Ink", "type": "color", "values": {"Light": "#000000", "Dark": "#FFFFFF"}}));
    let chip = s
        .doc()
        .unwrap()
        .nodes()
        .find(|n| matches!(n.kind, NodeKind::Instance { .. }) && n.bound.contains_key("componentProperties/Mode"))
        .unwrap()
        .id;
    assert!(s.execute("variable.bind", &json!({"ids": [chip.0], "field": "componentProperties/Mode", "variable": "Ink"})).is_err());
}
