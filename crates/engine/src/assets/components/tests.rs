//! Component / instance behaviour tests (overrides, structure, nesting, variants, properties).

use super::*;
use crate::{EngineError, Session, params::id_of};
use serde_json::{Value, json};

pub(crate) fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    match s.execute(cmd, &p) {
        Ok(v) => v,
        Err(e) => panic!("{cmd} {p}: {e}"),
    }
}

pub(crate) fn idv(v: &Value) -> NodeId {
    id_of(&v["id"]).unwrap()
}

pub(crate) fn node(s: &Session, id: NodeId) -> Node {
    s.doc().unwrap().node(id).unwrap().clone()
}

pub(crate) fn kids(s: &Session, id: NodeId) -> Vec<NodeId> {
    node(s, id).children
}

pub(crate) fn fill(s: &Session, id: NodeId) -> String {
    node(s, id).fills.first().and_then(|p| p.solid_color()).map(|c| c.to_hex()).unwrap_or_default()
}

pub(crate) fn chars(s: &Session, id: NodeId) -> String {
    node(s, id).kind.text().map(|t| t.characters.clone()).unwrap_or_default()
}

pub(crate) fn healthy(s: &Session) {
    let doc = s.doc().unwrap();
    assert!(doc.validate().is_empty(), "{:?}", doc.validate());
    assert!(mirror_issues(doc).is_empty(), "{:?}", mirror_issues(doc));
}

/// The instance layer mirroring main layer `src`.
pub(crate) fn copy_of(s: &Session, inst: NodeId, src: NodeId) -> NodeId {
    let doc = s.doc().unwrap();
    doc.subtree(inst).into_iter().find(|i| doc.node(*i).and_then(|n| n.source) == Some(src)).unwrap()
}

/// Card: 200×100 component with "Bg" rectangle, "Title" text and "Dot" ellipse.
pub(crate) fn card(s: &mut Session) -> (NodeId, NodeId, NodeId, NodeId) {
    let f = idv(&ex(s, "frame.create", json!({"x": 0, "y": 0, "width": 200, "height": 100, "name": "Card"})));
    let bg =
        idv(&ex(s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 200, "height": 100, "parent": f, "props": {"name": "Bg", "fill": "#eeeeee"}})));
    let title = idv(&ex(s, "text.create", json!({"text": "Hello", "x": 10, "y": 10, "parent": f, "props": {"name": "Title"}})));
    let dot =
        idv(&ex(s, "shape.ellipse", json!({"x": 170, "y": 10, "width": 20, "height": 20, "parent": f, "props": {"name": "Dot", "fill": "#ff0000"}})));
    let c = idv(&ex(s, "component.create", json!({"ids": [f]})));
    (c, bg, title, dot)
}

#[test]
fn resetting_a_hidden_instance_restores_its_mains_visibility() {
    let mut s = Session::new();
    let (main, ..) = card(&mut s);
    let inst = idv(&ex(&mut s, "instance.create", json!({"component": main, "x": 300, "y": 0})));
    ex(&mut s, "node.set", json!({"id": inst, "props": {"visible": false, "opacity": 0.5}}));
    ex(&mut s, "node.set", json!({"id": main, "props": {"layout": "horizontal"}}));
    assert!(!node(&s, inst).visible, "a main edit keeps the override");

    ex(&mut s, "component.resetInstance", json!({"ids": [inst]}));
    assert!(node(&s, inst).visible);
    assert_eq!(node(&s, inst).opacity, node(&s, main).opacity);
    s.undo().unwrap();
    assert!(!node(&s, inst).visible);
    ex(&mut s, "component.resetOverride", json!({"id": inst, "group": "visible"}));
    assert!(node(&s, inst).visible);
    assert_ne!(node(&s, inst).opacity, node(&s, main).opacity);

    ex(&mut s, "node.set", json!({"id": main, "props": {"visible": false, "layout": "vertical"}}));
    assert!(node(&s, inst).visible, "ordinary rebuilds keep the placed instance's visibility");
    healthy(&s);
}

#[test]
fn overrides_survive_main_edits() {
    let mut s = Session::new();
    let (c, bg, title, dot) = card(&mut s);
    let i = idv(&ex(&mut s, "instance.create", json!({"component": c, "x": 300, "y": 0})));
    healthy(&s);
    let (ibg, ititle, idot) = (copy_of(&s, i, bg), copy_of(&s, i, title), copy_of(&s, i, dot));
    // Overrides on the instance.
    ex(&mut s, "node.set", json!({"id": ibg, "props": {"fill": "#00ff00", "stroke": "#0000ff", "strokeWeight": 2, "name": "Background"}}));
    ex(&mut s, "node.set", json!({"id": ibg, "props": {"effects": [{"type": "dropShadow"}]}}));
    ex(&mut s, "text.set", json!({"id": ititle, "characters": "Overridden"}));
    ex(&mut s, "node.set", json!({"id": idot, "props": {"visible": false}}));
    let ov = node(&s, ibg).overrides;
    for g in ["fills", "strokes", "effects", "name"] {
        assert!(ov.contains(g), "{g} in {ov:?}");
    }
    // Main edits: overridden groups stay, the rest follows.
    ex(&mut s, "node.set", json!({"id": bg, "props": {"fill": "#123456", "cornerRadius": 8, "name": "Bg2", "strokeWeight": 5}}));
    ex(&mut s, "text.set", json!({"id": title, "characters": "Main text"}));
    ex(&mut s, "node.set", json!({"id": title, "props": {"fontSize": 30}}));
    ex(&mut s, "node.set", json!({"id": dot, "props": {"fill": "#00ffff", "width": 10, "visible": true}}));
    ex(&mut s, "node.set", json!({"id": c, "props": {"fill": "#fafafa"}}));
    healthy(&s);
    assert_eq!(copy_of(&s, i, bg), ibg, "ids are stable across syncs");
    let n = node(&s, ibg);
    assert_eq!(fill(&s, ibg), "00FF00");
    assert_eq!(n.name, "Background");
    assert_eq!(n.corners.radii, [8.0; 4], "non-overridden corners follow");
    assert_eq!(n.stroke.weight, 2.0, "overridden stroke keeps its weight");
    assert_eq!(n.effects.len(), 1);
    assert_eq!(chars(&s, ititle), "Overridden");
    assert_eq!(node(&s, ititle).kind.text().unwrap().style.font_size, 30.0, "text style follows the main");
    let d = node(&s, idot);
    assert!(!d.visible);
    assert_eq!(d.width, 10.0, "the main's size reaches the layer");
    assert_eq!(fill(&s, idot), "00FFFF");
    assert_eq!(fill(&s, i), "FAFAFA");
    // Per-group reset.
    ex(&mut s, "component.resetOverride", json!({"id": ibg, "group": "fills"}));
    assert_eq!(fill(&s, ibg), "123456");
    assert_eq!(node(&s, ibg).name, "Background", "other overrides stay");
    assert!(s.execute("component.resetOverride", &json!({"id": ibg, "group": "bogus"})).is_err());
    // Reset all.
    ex(&mut s, "component.resetInstance", json!({"ids": [i]}));
    assert_eq!(node(&s, ibg).name, "Bg2");
    assert_eq!(chars(&s, ititle), "Main text");
    assert!(node(&s, idot).visible);
    assert_eq!(node(&s, idot).width, 10.0);
    assert!(s.doc().unwrap().subtree(i).iter().all(|d| node(&s, *d).overrides.is_empty()));
    healthy(&s);
}

#[test]
fn main_structure_edits_propagate() {
    let mut s = Session::new();
    let (c, bg, title, dot) = card(&mut s);
    let i = idv(&ex(&mut s, "instance.create", json!({"component": c, "x": 300, "y": 0})));
    let idot = copy_of(&s, i, dot);
    ex(&mut s, "node.set", json!({"id": idot, "props": {"fill": "#000000"}}));
    // Add a layer.
    let star = idv(&ex(&mut s, "shape.star", json!({"x": 100, "y": 50, "width": 20, "height": 20, "parent": c})));
    healthy(&s);
    assert_eq!(kids(&s, i).len(), 4);
    // Reorder: dot to the bottom.
    ex(&mut s, "node.reorder", json!({"id": dot, "index": 0}));
    healthy(&s);
    assert_eq!(kids(&s, i)[0], idot);
    assert_eq!(fill(&s, idot), "000000");
    // Remove layers.
    ex(&mut s, "edit.delete", json!({"ids": [title, star]}));
    healthy(&s);
    assert_eq!(kids(&s, i).len(), 2);
    assert_eq!(fill(&s, idot), "000000", "overrides on surviving layers stay");
    assert_eq!(copy_of(&s, i, bg), kids(&s, i)[1]);
    // Undo restores the layer in the instance too.
    s.undo().unwrap();
    assert_eq!(kids(&s, i).len(), 4);
    healthy(&s);
}

#[test]
fn instances_refuse_structure_edits() {
    let mut s = Session::new();
    let (c, bg, _title, dot) = card(&mut s);
    let i = idv(&ex(&mut s, "instance.create", json!({"component": c, "x": 300, "y": 0})));
    let (ibg, idot) = (copy_of(&s, i, bg), copy_of(&s, i, dot));
    let before = s.doc().unwrap().clone();
    let undo = s.ds().unwrap().history.undo.len();
    let refused = [
        ("shape.rectangle", json!({"x": 0, "y": 0, "width": 5, "height": 5, "parent": i})),
        ("node.reorder", json!({"id": idot, "index": 0})),
        ("object.group", json!({"ids": [ibg, idot]})),
        ("node.reparent", json!({"ids": [idot], "parent": s.page().unwrap()})),
        ("edit.duplicate", json!({"ids": [idot]})),
        ("component.create", json!({"ids": [idot]})),
    ];
    for (cmd, p) in refused {
        let r = s.execute(cmd, &p);
        assert!(matches!(r, Err(EngineError::Disabled(..)) | Err(EngineError::BadParams { .. })), "{cmd} should be refused: {r:?}");
        assert_eq!(*s.doc().unwrap(), before, "{cmd} rolled back");
    }
    assert_eq!(s.ds().unwrap().history.undo.len(), undo);
    // Delete on a layer inside hides it instead (an override), as the reference tool does.
    ex(&mut s, "edit.delete", json!({"ids": [ibg]}));
    assert!(s.doc().unwrap().node(ibg).is_some_and(|n| !n.visible), "hidden, not removed");
    assert_eq!(s.doc().unwrap().node(i).unwrap().children, before.node(i).unwrap().children, "the structure is intact");
    healthy(&s);
    // Deleting the whole instance is fine.
    ex(&mut s, "edit.delete", json!({"ids": [i]}));
    healthy(&s);
}

/// Icon component (one "Shape" rectangle) and a Button component holding an Icon instance.
pub(crate) fn button(s: &mut Session) -> (NodeId, NodeId, NodeId, NodeId) {
    let f = idv(&ex(s, "frame.create", json!({"x": 0, "y": 300, "width": 24, "height": 24, "name": "Icon"})));
    let shape = idv(&ex(
        s,
        "shape.rectangle",
        json!({"x": 2, "y": 2, "width": 20, "height": 20, "parent": f, "props": {"name": "Shape", "fill": "#111111"}}),
    ));
    let icon = idv(&ex(s, "component.create", json!({"ids": [f]})));
    let b = idv(&ex(s, "frame.create", json!({"x": 0, "y": 400, "width": 120, "height": 40, "name": "Button"})));
    let nested = idv(&ex(s, "instance.create", json!({"component": icon, "x": 8, "y": 8, "parent": b})));
    ex(s, "text.create", json!({"text": "Go", "x": 40, "y": 10, "parent": b, "props": {"name": "Label"}}));
    let button = idv(&ex(s, "component.create", json!({"ids": [b]})));
    (icon, shape, button, nested)
}

#[test]
fn nested_instances_and_swaps() {
    let mut s = Session::new();
    let (icon, shape, button, nested) = button(&mut s);
    let i = idv(&ex(&mut s, "instance.create", json!({"component": button, "x": 300, "y": 400})));
    healthy(&s);
    // The button instance's icon copy mirrors the main's nested instance.
    let inested = copy_of(&s, i, nested);
    let nested_shape = copy_of(&s, nested, shape);
    let ishape = copy_of(&s, i, nested_shape);
    assert!(matches!(node(&s, inested).kind, NodeKind::Instance { component, .. } if component == icon));
    // Override inside the nested instance, then edit the Icon main.
    ex(&mut s, "node.set", json!({"id": ishape, "props": {"fill": "#ff00ff"}}));
    ex(&mut s, "node.set", json!({"id": shape, "props": {"fill": "#222222", "cornerRadius": 6}}));
    healthy(&s);
    assert_eq!(fill(&s, nested_shape), "222222", "main's nested instance follows the icon");
    assert_eq!(fill(&s, ishape), "FF00FF", "override inside the nested copy kept");
    assert_eq!(node(&s, ishape).corners.radii, [6.0; 4], "icon edit reaches the button instance");
    // Main-level override on the nested instance reaches instances.
    ex(&mut s, "node.set", json!({"id": nested_shape, "props": {"strokeWeight": 3, "stroke": "#00ff00"}}));
    assert!(node(&s, nested_shape).overrides.contains("strokes"));
    assert_eq!(node(&s, ishape).stroke.weight, 3.0);
    // Swap the nested instance through an instance-swap property.
    let f2 = idv(&ex(&mut s, "frame.create", json!({"x": 100, "y": 300, "width": 24, "height": 24, "name": "Star icon"})));
    ex(&mut s, "shape.star", json!({"x": 0, "y": 0, "width": 24, "height": 24, "parent": f2, "props": {"name": "Glyph"}}));
    ex(&mut s, "shape.ellipse", json!({"x": 0, "y": 0, "width": 4, "height": 4, "parent": f2, "props": {"name": "Spark"}}));
    let icon2 = idv(&ex(&mut s, "component.create", json!({"ids": [f2]})));
    ex(&mut s, "component.addProperty", json!({"id": button, "name": "Icon", "type": "instanceSwap", "default": icon, "layer": nested}));
    healthy(&s);
    ex(&mut s, "instance.setProperties", json!({"ids": [i], "properties": {"Icon": icon2}}));
    healthy(&s);
    let inested = copy_of(&s, i, nested);
    assert!(matches!(node(&s, inested).kind, NodeKind::Instance { component, .. } if component == icon2));
    assert_eq!(kids(&s, inested).len(), 2, "swapped nested instance shows the new main's layers");
    // Main edits keep the swap; the swapped icon follows its own main.
    ex(&mut s, "node.set", json!({"id": button, "props": {"fill": "#0000ff"}}));
    ex(&mut s, "shape.rectangle", json!({"x": 10, "y": 10, "width": 4, "height": 4, "parent": icon2}));
    healthy(&s);
    let inested = copy_of(&s, i, nested);
    assert!(matches!(node(&s, inested).kind, NodeKind::Instance { component, .. } if component == icon2));
    assert_eq!(kids(&s, inested).len(), 3);
    // Swapping directly (instance.swap on the nested copy) is an override that survives main edits.
    ex(&mut s, "instance.setProperties", json!({"ids": [i], "properties": {"Icon": icon}}));
    let inested = copy_of(&s, i, nested);
    ex(&mut s, "instance.swap", json!({"ids": [inested], "component": icon2}));
    assert!(node(&s, inested).overrides.contains("component"));
    ex(&mut s, "node.set", json!({"id": button, "props": {"fill": "#00ff00"}}));
    healthy(&s);
    assert!(matches!(node(&s, inested).kind, NodeKind::Instance { component, .. } if component == icon2));
    ex(&mut s, "component.resetOverride", json!({"id": inested, "group": "component"}));
    assert!(matches!(node(&s, inested).kind, NodeKind::Instance { component, .. } if component == icon));
    healthy(&s);
    // A nested instance can't be swapped into a component that contains it.
    assert!(s.execute("instance.swap", &json!({"ids": [nested], "component": button})).is_err());
}

#[test]
fn variant_switch_keeps_compatible_overrides() {
    let mut s = Session::new();
    let mut variants = Vec::new();
    for (k, (state, color)) in [("Default", "#ff0000"), ("Hover", "#0000ff")].iter().enumerate() {
        let f =
            idv(&ex(&mut s, "frame.create", json!({"x": k as f64 * 150.0, "y": 0, "width": 100, "height": 40, "name": format!("State={state}")})));
        ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 100, "height": 40, "parent": f, "props": {"name": "Bg", "fill": color}}));
        ex(&mut s, "text.create", json!({"text": *state, "x": 10, "y": 10, "parent": f, "props": {"name": "Label"}}));
        variants.push(idv(&ex(&mut s, "component.create", json!({"ids": [f]}))));
    }
    let set = idv(&ex(&mut s, "component.combineVariants", json!({"ids": variants.clone()})));
    let i = idv(&ex(&mut s, "instance.create", json!({"component": set, "x": 0, "y": 200})));
    assert_eq!(node(&s, i).name, node(&s, set).name, "instances of variants are named after the set");
    let label = kids(&s, i)[1];
    ex(&mut s, "text.set", json!({"id": label, "characters": "Buy"}));
    ex(&mut s, "instance.setProperties", json!({"ids": [i], "properties": {"State": "Hover"}}));
    healthy(&s);
    assert!(matches!(node(&s, i).kind, NodeKind::Instance { component, .. } if component == variants[1]));
    let k = kids(&s, i);
    assert_eq!(fill(&s, k[0]), "0000FF");
    assert_eq!(chars(&s, k[1]), "Buy", "text override survives the variant switch");
    assert!(s.execute("instance.setProperties", &json!({"ids": [i], "properties": {"State": "Pressed"}})).is_err());
    assert!(s.execute("instance.setProperties", &json!({"ids": [i], "properties": {"Nope": 1}})).is_err());
    // Adding a variant value names it Prop=Value and grows the set.
    let h0 = node(&s, set).height;
    let v3 = idv(&ex(&mut s, "component.addVariant", json!({"id": set, "property": "State", "value": "Pressed"})));
    assert_eq!(node(&s, v3).name, "State=Pressed");
    assert!(node(&s, set).height > h0);
    assert!(s.execute("component.addVariant", &json!({"id": set, "property": "State", "value": "Pressed"})).is_err());
    ex(&mut s, "instance.setProperties", json!({"ids": [i], "properties": {"State": "Pressed"}}));
    assert!(matches!(node(&s, i).kind, NodeKind::Instance { component, .. } if component == v3));
    // A second variant property, renamed, then a value renamed.
    ex(&mut s, "component.addProperty", json!({"id": set, "name": "Size", "type": "variant", "default": "Large"}));
    assert_eq!(node(&s, variants[0]).name, "State=Default, Size=Large");
    ex(&mut s, "component.editProperty", json!({"id": set, "name": "Size", "newName": "Scale"}));
    ex(&mut s, "component.editProperty", json!({"id": set, "name": "State", "value": "Hover", "newValue": "Over"}));
    assert_eq!(node(&s, variants[1]).name, "State=Over, Scale=Large");
    ex(&mut s, "component.deleteProperty", json!({"id": set, "name": "Scale"}));
    assert_eq!(node(&s, variants[1]).name, "State=Over");
    healthy(&s);
}

#[test]
fn typed_text_stays_across_variants_that_nest_it_differently() {
    let mut s = Session::new();
    // Each variant's Label layers, by the frames holding them.
    let shapes: [(&str, &[&[&str]]); 4] =
        [("Kind=Plain", &[&["text"]]), ("Kind=Boxed", &[&["div", "text"]]), ("Kind=Twice", &[&["a"], &["b"]]), ("Kind=Moved", &[&["a"], &["c"]])];
    let mut labels = Vec::new();
    let mut variants = Vec::new();
    for (k, (name, paths)) in shapes.into_iter().enumerate() {
        let v = idv(&ex(&mut s, "frame.create", json!({"x": k as f64 * 300.0, "y": 0, "width": 200, "height": 60, "name": name})));
        for frames in paths {
            let mut parent = v;
            for f in *frames {
                parent = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 200, "height": 60, "parent": parent, "name": f})));
            }
            labels.push(idv(&ex(&mut s, "text.create", json!({"text": "I agree", "x": 0, "y": 0, "parent": parent, "props": {"name": "Label"}}))));
        }
        variants.push(idv(&ex(&mut s, "component.create", json!({"ids": [v]}))));
    }
    ex(&mut s, "component.combineVariants", json!({"ids": variants.clone()}));
    let i = idv(&ex(&mut s, "instance.create", json!({"component": variants[0], "x": 0, "y": 300})));
    let typed = copy_of(&s, i, labels[0]);
    ex(&mut s, "text.set", json!({"id": typed, "characters": "Architect"}));

    ex(&mut s, "instance.setProperties", json!({"ids": [i], "properties": {"Kind": "Boxed"}}));
    healthy(&s);
    assert_eq!(chars(&s, copy_of(&s, i, labels[1])), "Architect", "one frame deeper, same name");
    ex(&mut s, "instance.setProperties", json!({"ids": [i], "properties": {"Kind": "Plain"}}));
    assert_eq!(chars(&s, copy_of(&s, i, labels[0])), "Architect", "and back");

    ex(&mut s, "instance.setProperties", json!({"ids": [i], "properties": {"Kind": "Twice"}}));
    healthy(&s);
    let texts: Vec<String> = labels[2..4].iter().map(|l| chars(&s, copy_of(&s, i, *l))).collect();
    assert_eq!(texts, ["I agree", "I agree"], "two layers of that name: neither is the one typed into");

    // `a › Label` matches by path; the leftover `b › Label` and `c › Label` still share a name with it.
    let typed = copy_of(&s, i, labels[3]);
    ex(&mut s, "text.set", json!({"id": typed, "characters": "Architect"}));
    ex(&mut s, "instance.setProperties", json!({"ids": [i], "properties": {"Kind": "Moved"}}));
    healthy(&s);
    let texts: Vec<String> = labels[4..].iter().map(|l| chars(&s, copy_of(&s, i, *l))).collect();
    assert_eq!(texts, ["I agree", "I agree"], "a name two layers share doesn't pair what path matching left over");
}

#[test]
fn detach_keeps_the_look() {
    let mut s = Session::new();
    let (icon, shape, button, nested) = button(&mut s);
    let i = idv(&ex(&mut s, "instance.create", json!({"component": button, "x": 300, "y": 400})));
    let inested = copy_of(&s, i, nested);
    let ishape = kids(&s, inested)[0];
    let ilabel = kids(&s, i)[1];
    ex(&mut s, "node.set", json!({"id": ishape, "props": {"fill": "#abcdef"}}));
    ex(&mut s, "text.set", json!({"id": ilabel, "characters": "Detached"}));
    ex(&mut s, "node.set", json!({"id": i, "props": {"fill": "#fedcba"}}));
    // A nested instance alone can't be detached.
    assert!(s.execute("component.detach", &json!({"ids": [inested]})).is_err());
    ex(&mut s, "component.detach", json!({"ids": [i]}));
    healthy(&s);
    assert_eq!(node(&s, i).kind.type_name(), "FRAME");
    assert_eq!(fill(&s, i), "FEDCBA");
    assert_eq!(chars(&s, ilabel), "Detached");
    assert!(node(&s, ilabel).source.is_none());
    // The nested instance stays an instance of Icon, re-linked to it with its override kept.
    assert!(matches!(node(&s, inested).kind, NodeKind::Instance { component, .. } if component == icon));
    assert_eq!(node(&s, ishape).source, Some(shape));
    assert_eq!(fill(&s, ishape), "ABCDEF");
    ex(&mut s, "node.set", json!({"id": shape, "props": {"cornerRadius": 4, "fill": "#000000"}}));
    assert_eq!(fill(&s, ishape), "ABCDEF");
    assert_eq!(node(&s, ishape).corners.radii, [4.0; 4]);
    // Detached layers are ordinary layers now.
    ex(&mut s, "edit.delete", json!({"ids": [ilabel]}));
    healthy(&s);
}

#[test]
fn deleted_main_keeps_instances_and_restores() {
    let mut s = Session::new();
    let (c, bg, title, _dot) = card(&mut s);
    let a = idv(&ex(&mut s, "instance.create", json!({"component": c, "x": 300, "y": 0})));
    let b = idv(&ex(&mut s, "instance.create", json!({"component": c, "x": 600, "y": 0})));
    let atitle = copy_of(&s, a, title);
    ex(&mut s, "text.set", json!({"id": atitle, "characters": "Instance A"}));
    assert!(s.execute("component.restoreMain", &json!({"id": a})).is_err(), "main still exists");
    ex(&mut s, "edit.delete", json!({"ids": [c]}));
    healthy(&s);
    assert_eq!(kids(&s, a).len(), 3, "instances keep working without their main");
    assert!(s.execute("component.goToMain", &json!({"id": a})).is_err());
    // Editing an orphan instance still works.
    let bbg = copy_of(&s, b, bg);
    ex(&mut s, "node.set", json!({"id": bbg, "props": {"fill": "#333333"}}));
    // Restore from B: the main comes back with its old id in B's place.
    let bx = s.doc().unwrap().world_bounds(b).unwrap();
    let r = idv(&ex(&mut s, "component.restoreMain", json!({"id": b})));
    assert_eq!(r, c);
    assert!(!s.doc().unwrap().contains(b));
    assert_eq!(s.doc().unwrap().world_bounds(c).unwrap(), bx);
    assert!(matches!(node(&s, c).kind, NodeKind::Component { .. }));
    healthy(&s);
    // A re-links: main edits reach it, its override stays.
    assert_eq!(node(&s, atitle).source, Some(title));
    ex(&mut s, "node.set", json!({"id": bg, "props": {"cornerRadius": 9}}));
    assert_eq!(node(&s, copy_of(&s, a, bg)).corners.radii, [9.0; 4]);
    assert_eq!(fill(&s, copy_of(&s, a, bg)), "333333", "the restored main has B's look");
    assert_eq!(chars(&s, atitle), "Instance A");
    healthy(&s);
}

#[test]
fn resized_instances_follow_constraints_and_auto_layout() {
    let mut s = Session::new();
    let (c, bg, _title, dot) = card(&mut s);
    ex(&mut s, "node.set", json!({"id": dot, "props": {"constraints": {"horizontal": "right"}}}));
    ex(&mut s, "node.set", json!({"id": bg, "props": {"constraints": {"horizontal": "leftRight", "vertical": "topBottom"}}}));
    let i = idv(&ex(&mut s, "instance.create", json!({"component": c, "x": 300, "y": 0})));
    ex(&mut s, "node.set", json!({"id": i, "props": {"width": 300, "height": 150}}));
    let (ibg, idot) = (copy_of(&s, i, bg), copy_of(&s, i, dot));
    assert_eq!(node(&s, idot).transform.as_coeffs()[4], 270.0);
    assert_eq!((node(&s, ibg).width, node(&s, ibg).height), (300.0, 150.0));
    assert!(node(&s, idot).overrides.is_empty(), "constraint moves aren't overrides");
    assert!(node(&s, i).overrides.contains("size"));
    // A main edit keeps the instance's size and the constraint layout.
    ex(&mut s, "node.set", json!({"id": dot, "props": {"fill": "#00ff00"}}));
    assert_eq!(node(&s, i).width, 300.0);
    assert_eq!(node(&s, idot).transform.as_coeffs()[4], 270.0);
    assert_eq!(node(&s, ibg).width, 300.0);
    // Main resized: instances without a size override follow it.
    let j = idv(&ex(&mut s, "instance.create", json!({"component": c, "x": 700, "y": 0})));
    ex(&mut s, "node.set", json!({"id": c, "props": {"width": 220}}));
    assert_eq!(node(&s, j).width, 220.0);
    assert_eq!(node(&s, i).width, 300.0);
    // Auto layout: a longer text override makes a hugging instance grow.
    let row = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 600, "width": 50, "height": 30, "name": "Chip"})));
    let t = idv(&ex(&mut s, "text.create", json!({"text": "Hi", "x": 0, "y": 0, "parent": row})));
    ex(&mut s, "layout.add", json!({"ids": [row]}));
    let chip = idv(&ex(&mut s, "component.create", json!({"ids": [row]})));
    let ci = idv(&ex(&mut s, "instance.create", json!({"component": chip, "x": 300, "y": 600})));
    let w0 = node(&s, ci).width;
    let it = copy_of(&s, ci, t);
    let tw0 = node(&s, it).width;
    ex(&mut s, "text.set", json!({"id": it, "characters": "A much longer chip label"}));
    // Without a measurable font (CI has no craft-fonts) the text keeps its size; only check the
    // hug when the text actually grew.
    if node(&s, it).width > tw0 {
        assert!(node(&s, ci).width > w0, "auto layout instance hugs its overridden text");
    }
    healthy(&s);
}

#[test]
fn nested_instance_layers_follow_constraints_after_rebuilds() {
    let mut s = Session::new();
    // Graph: no auto layout, a bottom-pinned Base and a scaling Ramp.
    let g = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 320, "height": 96, "name": "Graph"})));
    let pts = |p: Value| json!({"points": p, "closed": true, "parent": g});
    let base = idv(&ex(&mut s, "vector.create", pts(json!([[0, 86], [320, 86], [320, 96], [0, 96]]))));
    let ramp = idv(&ex(&mut s, "vector.create", pts(json!([[0, 96], [320, 10], [320, 96]]))));
    ex(&mut s, "node.set", json!({"id": base, "props": {"constraints": {"horizontal": "scale", "vertical": "bottom"}}}));
    ex(&mut s, "node.set", json!({"id": ramp, "props": {"constraints": {"horizontal": "scale", "vertical": "scale"}}}));
    let graph = idv(&ex(&mut s, "component.create", json!({"ids": [g]})));
    // Readout: vertical auto layout, a header and a Graph that fills it.
    let r = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 400, "width": 398, "height": 300, "name": "Readout"})));
    let head = idv(&ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 398, "height": 60, "parent": r})));
    let ng = idv(&ex(&mut s, "instance.create", json!({"component": graph, "x": 0, "y": 60, "parent": r})));
    ex(&mut s, "node.set", json!({"id": r, "props": {"layout": "vertical", "padding": 0, "gap": 0}}));
    ex(&mut s, "node.set", json!({"id": ng, "props": {"sizingH": "fill", "sizingV": "fill"}}));
    let readout = idv(&ex(&mut s, "component.create", json!({"ids": [r]})));
    let i = idv(&ex(&mut s, "instance.create", json!({"component": readout, "x": 600, "y": 400})));
    ex(&mut s, "node.set", json!({"id": i, "props": {"height": 400}}));
    let (main_ramp_h, main_h) = (node(&s, ramp).height, node(&s, graph).height);
    let check = |s: &Session, when: &str| {
        let nested = copy_of(s, i, ng);
        let (b, rp) = (copy_of(s, nested, copy_of(s, ng, base)), copy_of(s, nested, copy_of(s, ng, ramp)));
        let h = node(s, nested).height;
        assert!(h > main_h + 1.0, "{when}: the nested graph grew ({h})");
        let bottom = node(s, b).transform.as_coeffs()[5] + node(s, b).height;
        assert!((bottom - h).abs() < 0.5, "{when}: Base on the bottom edge ({bottom} of {h})");
        let share = node(s, rp).height / h;
        assert!((share - main_ramp_h / main_h).abs() < 0.01, "{when}: Ramp scaled with the box ({share})");
    };
    check(&s, "after the instance resize");
    ex(&mut s, "node.set", json!({"id": head, "props": {"fill": "#ff0000"}}));
    check(&s, "after a Readout main edit");
    ex(&mut s, "node.set", json!({"id": ramp, "props": {"x": 70}}));
    check(&s, "after a Graph main edit");
    healthy(&s);
}

/// The tail of `component_properties_apply_to_instances`: unbind, delete, then a variant property.
fn unbind_delete_and_vary(s: &mut Session, c: NodeId, i: NodeId, title: NodeId, dot: NodeId) {
    // Unbind and delete.
    ex(s, "component.bindProperty", json!({"layer": dot, "property": null, "field": "visible"}));
    assert!(node(s, copy_of(s, i, dot)).visible);
    ex(s, "component.deleteProperty", json!({"id": c, "name": "Heading"}));
    assert!(node(s, title).prop_refs.is_empty());
    assert!(matches!(&node(s, i).kind, NodeKind::Instance { props, .. } if !props.contains_key("Heading")));
    // "Show dot" is still defined but no layer reads it any more: the main lists it, the instance doesn't (#2022).
    let desc = ex(s, "component.properties", json!({"id": c}));
    assert_eq!(desc["properties"].as_array().unwrap().len(), 1);
    let desc = ex(s, "component.properties", json!({"id": i}));
    assert!(desc["properties"].as_array().unwrap().is_empty());
    // A variant property on a lone component makes it a component set.
    let set = idv(&ex(s, "component.addProperty", json!({"id": c, "name": "Theme", "type": "variant", "default": "Light"})));
    assert!(matches!(node(s, set).kind, NodeKind::ComponentSet { .. }));
    assert_eq!(node(s, c).name, "Theme=Light");
}

#[test]
fn component_properties_apply_to_instances() {
    let mut s = Session::new();
    let (c, _bg, title, dot) = card(&mut s);
    // Boolean bound to the dot's visibility (created from the selected layer).
    ex(&mut s, "component.addProperty", json!({"id": dot, "name": "Show dot", "type": "boolean", "default": true}));
    assert_eq!(node(&s, dot).prop_refs.get("visible").map(String::as_str), Some("Show dot"));
    ex(&mut s, "component.addProperty", json!({"id": c, "name": "Title", "type": "text", "layer": title}));
    let i = idv(&ex(&mut s, "instance.create", json!({"component": c, "x": 300, "y": 0})));
    let (ititle, idot) = (copy_of(&s, i, title), copy_of(&s, i, dot));
    assert_eq!(chars(&s, ititle), "Hello", "text property defaults to the layer's text");
    ex(&mut s, "instance.setProperties", json!({"ids": [i], "properties": {"Show dot": false, "Title": "From prop"}}));
    assert!(!node(&s, idot).visible);
    assert_eq!(chars(&s, ititle), "From prop");
    assert!(node(&s, idot).overrides.is_empty(), "property values aren't overrides");
    // Main edits keep the property values.
    ex(&mut s, "node.set", json!({"id": dot, "props": {"fill": "#00ff00"}}));
    assert!(!node(&s, idot).visible);
    assert_eq!(chars(&s, ititle), "From prop");
    // Rename the property: bindings and instance values follow.
    ex(&mut s, "component.editProperty", json!({"id": c, "name": "Title", "newName": "Heading", "default": "Default heading"}));
    assert_eq!(node(&s, title).prop_refs.get("characters").map(String::as_str), Some("Heading"));
    assert!(matches!(&node(&s, i).kind, NodeKind::Instance { props, .. } if props.get("Heading") == Some(&json!("From prop"))));
    assert_eq!(chars(&s, ititle), "From prop");
    let j = idv(&ex(&mut s, "instance.create", json!({"component": c, "x": 600, "y": 0})));
    assert_eq!(chars(&s, copy_of(&s, j, title)), "Default heading");
    // Wrong types and names are refused.
    assert!(s.execute("instance.setProperties", &json!({"ids": [i], "properties": {"Show dot": "maybe"}})).is_err());
    assert!(s.execute("component.bindProperty", &json!({"layer": dot, "property": "Heading"})).is_err());
    assert!(s.execute("component.bindProperty", &json!({"layer": ititle, "property": "Heading"})).is_err());
    assert!(s.execute("component.addProperty", &json!({"id": c, "name": "Heading", "type": "text"})).is_err());
    unbind_delete_and_vary(&mut s, c, i, title, dot);
    healthy(&s);
}

/// The default of boolean property `name` on component `c`.
fn bool_default(s: &Session, c: NodeId, name: &str) -> Option<bool> {
    match &node(s, c).kind {
        NodeKind::Component { props, .. } => match props.get(name) {
            Some(PropDef::Boolean { default }) => Some(*default),
            _ => None,
        },
        _ => None,
    }
}

#[test]
fn boolean_property_default_is_the_mains_visibility() {
    let mut s = Session::new();
    let (c, bg, title, dot) = card(&mut s);
    // #993: a `false` default hides the bound layer in the main, not only in instances.
    ex(&mut s, "component.addProperty", json!({"id": c, "name": "Show dot", "type": "boolean", "default": false, "layer": dot}));
    assert!(!node(&s, dot).visible);
    let i = idv(&ex(&mut s, "instance.create", json!({"component": c, "x": 300, "y": 0})));
    assert!(!node(&s, copy_of(&s, i, dot)).visible);
    // Without a default, the property takes the layer's visibility.
    ex(&mut s, "node.set", json!({"id": bg, "props": {"visible": false}}));
    ex(&mut s, "component.addProperty", json!({"id": c, "name": "Show bg", "type": "boolean", "layer": bg}));
    assert_eq!(bool_default(&s, c, "Show bg"), Some(false));
    assert!(!node(&s, bg).visible);
    // Binding a layer to an existing property shows it as the default says.
    ex(&mut s, "component.bindProperty", json!({"layer": title, "property": "Show dot"}));
    assert!(!node(&s, title).visible);
    // A new default shows or hides every bound layer of the main; instances keep their values.
    ex(&mut s, "instance.setProperties", json!({"ids": [i], "properties": {"Show dot": false}}));
    ex(&mut s, "component.editProperty", json!({"id": c, "name": "Show dot", "default": true}));
    assert!(node(&s, dot).visible && node(&s, title).visible);
    assert!(!node(&s, copy_of(&s, i, dot)).visible, "the instance's own value stays");
    // Renamed with a new default in one go.
    ex(&mut s, "component.editProperty", json!({"id": c, "name": "Show dot", "newName": "Dot", "default": false}));
    assert!(!node(&s, dot).visible && !node(&s, title).visible);
    assert_eq!(bool_default(&s, c, "Dot"), Some(false));
    // Showing a bound layer on the main is the property's new default, for its other layers too.
    ex(&mut s, "node.set", json!({"id": dot, "props": {"visible": true}}));
    assert_eq!(bool_default(&s, c, "Dot"), Some(true));
    assert!(node(&s, title).visible);
    let j = idv(&ex(&mut s, "instance.create", json!({"component": c, "x": 600, "y": 0})));
    assert!(node(&s, copy_of(&s, j, dot)).visible && node(&s, copy_of(&s, j, title)).visible);
    assert!(!node(&s, copy_of(&s, i, dot)).visible, "existing instances keep their values");
    // Hiding a layer inside an instance is an override there, not a new default.
    let jdot = copy_of(&s, j, dot);
    ex(&mut s, "node.set", json!({"id": jdot, "props": {"visible": false}}));
    assert_eq!(bool_default(&s, c, "Dot"), Some(true));
    assert!(node(&s, dot).visible);
    // Undo puts the default and the layers back together.
    s.undo().unwrap();
    s.undo().unwrap();
    s.undo().unwrap();
    assert_eq!(bool_default(&s, c, "Dot"), Some(false));
    assert!(!node(&s, dot).visible && !node(&s, title).visible);
    healthy(&s);
}

#[test]
fn boolean_property_default_follows_across_variants() {
    let mut s = Session::new();
    let mut variants = Vec::new();
    let mut labels = Vec::new();
    for (k, state) in ["Default", "Hover"].iter().enumerate() {
        let f =
            idv(&ex(&mut s, "frame.create", json!({"x": k as f64 * 150.0, "y": 0, "width": 100, "height": 40, "name": format!("State={state}")})));
        labels.push(idv(&ex(&mut s, "text.create", json!({"text": *state, "x": 10, "y": 10, "parent": f, "props": {"name": "Label"}}))));
        variants.push(idv(&ex(&mut s, "component.create", json!({"ids": [f]}))));
    }
    let set = idv(&ex(&mut s, "component.combineVariants", json!({"ids": variants.clone()})));
    ex(&mut s, "component.addProperty", json!({"id": set, "name": "Show label", "type": "boolean", "default": false, "layer": labels[0]}));
    ex(&mut s, "component.bindProperty", json!({"layer": labels[1], "property": "Show label"}));
    assert!(labels.iter().all(|l| !node(&s, *l).visible));
    ex(&mut s, "component.editProperty", json!({"id": set, "name": "Show label", "default": true}));
    assert!(labels.iter().all(|l| node(&s, *l).visible));
    // Hiding the label in one variant is the set's default: the other variant's label follows.
    ex(&mut s, "node.set", json!({"id": labels[1], "props": {"visible": false}}));
    assert!(variants.iter().all(|v| bool_default(&s, *v, "Show label") == Some(false)));
    assert!(!node(&s, labels[0]).visible);
    let i = idv(&ex(&mut s, "instance.create", json!({"component": set, "x": 0, "y": 200})));
    assert!(!node(&s, kids(&s, i)[0]).visible);
    healthy(&s);
}

/// The default of text or instance swap property `name` on component `c`.
fn value_default(s: &Session, c: NodeId, name: &str) -> Value {
    match &node(s, c).kind {
        NodeKind::Component { props, .. } => props.get(name).map(prop_default_value).unwrap_or_default(),
        _ => Value::Null,
    }
}

/// The main component instance `id` shows.
fn shows(s: &Session, id: NodeId) -> Option<NodeId> {
    match node(s, id).kind {
        NodeKind::Instance { component, .. } => Some(component),
        _ => None,
    }
}

/// A 16x16 component named `name`.
fn icon(s: &mut Session, x: f64, name: &str) -> NodeId {
    let f = idv(&ex(s, "frame.create", json!({"x": x, "y": 300, "width": 16, "height": 16, "name": name})));
    idv(&ex(s, "component.create", json!({"ids": [f]})))
}

#[test]
fn text_property_default_is_the_mains_text() {
    // #2179: as a boolean property's default is its bound layers' visibility on the main (#993),
    // a text property's default is its bound layer's text there, in both directions.
    let mut s = Session::new();
    let (c, _bg, title, _dot) = card(&mut s);
    ex(&mut s, "component.addProperty", json!({"id": c, "name": "Title", "type": "text", "layer": title}));
    let i = idv(&ex(&mut s, "instance.create", json!({"component": c, "x": 300, "y": 0})));
    let before = chars(&s, copy_of(&s, i, title));
    ex(&mut s, "node.set", json!({"id": title, "props": {"characters": "Submit"}}));
    assert_eq!(value_default(&s, c, "Title"), json!(chars(&s, title)));
    let j = idv(&ex(&mut s, "instance.create", json!({"component": c, "x": 600, "y": 0})));
    assert_eq!(chars(&s, copy_of(&s, j, title)), chars(&s, title), "a new instance shows what its main shows");
    assert_eq!(chars(&s, copy_of(&s, i, title)), before, "an existing instance keeps its value");
    ex(&mut s, "component.editProperty", json!({"id": c, "name": "Title", "default": "Send"}));
    assert_eq!(json!(chars(&s, title)), value_default(&s, c, "Title"), "a new default shows on the main");
    let k = idv(&ex(&mut s, "instance.create", json!({"component": c, "x": 900, "y": 0})));
    assert_eq!(chars(&s, copy_of(&s, k, title)), chars(&s, title));
    // Editing the text inside an instance is that instance's value, not a new default.
    let kt = copy_of(&s, k, title);
    ex(&mut s, "node.set", json!({"id": kt, "props": {"characters": "Mine"}}));
    assert_eq!(json!(chars(&s, title)), value_default(&s, c, "Title"));
    assert_ne!(chars(&s, title), chars(&s, kt));
    // One undo step each puts the default and the main's text back together.
    s.undo().unwrap();
    s.undo().unwrap();
    s.undo().unwrap();
    assert_eq!(chars(&s, title), "Submit");
    assert_eq!(value_default(&s, c, "Title"), json!("Submit"));
    s.undo().unwrap();
    s.undo().unwrap();
    assert_eq!(value_default(&s, c, "Title"), json!(chars(&s, title)));
    assert_eq!(chars(&s, title), before);
    healthy(&s);
}

#[test]
fn instance_swap_property_default_is_what_the_main_shows() {
    let mut s = Session::new();
    let (a, b) = (icon(&mut s, 0.0, "IconA"), icon(&mut s, 40.0, "IconB"));
    let (c, _bg, _title, _dot) = card(&mut s);
    let nested = idv(&ex(&mut s, "instance.create", json!({"component": a, "parent": c, "x": 10, "y": 60})));
    ex(&mut s, "component.addProperty", json!({"id": c, "name": "Icon", "type": "instanceSwap", "layer": nested}));
    let i = idv(&ex(&mut s, "instance.create", json!({"component": c, "x": 300, "y": 0})));
    ex(&mut s, "instance.swap", json!({"ids": [nested], "component": b}));
    assert_eq!(value_default(&s, c, "Icon"), json!(b.0));
    let j = idv(&ex(&mut s, "instance.create", json!({"component": c, "x": 600, "y": 0})));
    assert_eq!(shows(&s, copy_of(&s, j, nested)), shows(&s, nested), "a new instance shows what its main shows");
    assert_eq!(shows(&s, copy_of(&s, i, nested)), Some(a), "an existing instance keeps its value");
    ex(&mut s, "component.editProperty", json!({"id": c, "name": "Icon", "default": a}));
    assert_eq!(shows(&s, nested), Some(a), "a new default shows on the main");
    // Swapping inside an instance is that instance's value, not a new default.
    let jn = copy_of(&s, j, nested);
    ex(&mut s, "instance.swap", json!({"ids": [jn], "component": b}));
    assert_eq!(value_default(&s, c, "Icon"), json!(a.0));
    assert_eq!(shows(&s, nested), Some(a));
    s.undo().unwrap();
    s.undo().unwrap();
    assert_eq!(shows(&s, nested), Some(b));
    assert_eq!(value_default(&s, c, "Icon"), json!(b.0));
    healthy(&s);
}

#[test]
fn text_and_instance_swap_defaults_in_a_set_keep_each_variants_value() {
    // The variants of a set share one default, but each variant's bound layers show its own text
    // and icon: a new instance of a variant shows that variant, and editing one variant on the main
    // changes neither the shared default nor the other variant.
    let mut s = Session::new();
    let (a, b, c) = (icon(&mut s, 0.0, "IconA"), icon(&mut s, 40.0, "IconB"), icon(&mut s, 80.0, "IconC"));
    let (mut variants, mut labels, mut icons) = (Vec::new(), Vec::new(), Vec::new());
    for (k, (state, main)) in [("A", a), ("B", b)].into_iter().enumerate() {
        let f =
            idv(&ex(&mut s, "frame.create", json!({"x": k as f64 * 150.0, "y": 0, "width": 120, "height": 40, "name": format!("State={state}")})));
        labels.push(idv(&ex(&mut s, "text.create", json!({"text": state, "x": 30, "y": 10, "parent": f, "props": {"name": "Label"}}))));
        icons.push(idv(&ex(&mut s, "instance.create", json!({"component": main, "parent": f, "x": 4, "y": 10}))));
        variants.push(idv(&ex(&mut s, "component.create", json!({"ids": [f]}))));
    }
    let set = idv(&ex(&mut s, "component.combineVariants", json!({"ids": variants.clone()})));
    ex(&mut s, "component.addProperty", json!({"id": set, "name": "Label", "type": "text", "layer": labels[0]}));
    ex(&mut s, "component.bindProperty", json!({"layer": labels[1], "property": "Label"}));
    ex(&mut s, "component.addProperty", json!({"id": set, "name": "Icon", "type": "instanceSwap", "layer": icons[0]}));
    ex(&mut s, "component.bindProperty", json!({"layer": icons[1], "property": "Icon"}));
    let defaults = |s: &Session| variants.iter().map(|v| (value_default(s, *v, "Label"), value_default(s, *v, "Icon"))).collect::<Vec<_>>();
    // Each new instance of a variant looks like that variant's main.
    let looks_like_main = |s: &mut Session| {
        for k in 0..2 {
            let i = idv(&ex(s, "instance.create", json!({"component": variants[k], "x": 0, "y": 200})));
            assert_eq!(chars(s, copy_of(s, i, labels[k])), chars(s, labels[k]));
            assert_eq!(shows(s, copy_of(s, i, icons[k])), shows(s, icons[k]));
        }
    };
    looks_like_main(&mut s);
    let ia = idv(&ex(&mut s, "instance.create", json!({"component": variants[0], "x": 300, "y": 200})));
    let (shared, a_label) = (defaults(&s), chars(&s, labels[0]));
    ex(&mut s, "node.set", json!({"id": labels[1], "props": {"characters": "B 2"}}));
    ex(&mut s, "instance.swap", json!({"ids": [icons[1]], "component": c}));
    assert_eq!(defaults(&s), shared, "one variant's edit is not the set's default");
    assert_eq!((chars(&s, labels[0]), shows(&s, icons[0])), (a_label.clone(), Some(a)), "nor the other variant's value");
    looks_like_main(&mut s);
    ex(&mut s, "component.resetInstance", json!({"ids": [ia]}));
    assert_eq!(chars(&s, copy_of(&s, ia, labels[0])), a_label);
    // A new default shows in the variants that showed the old one; a variant's own value stays.
    ex(&mut s, "component.editProperty", json!({"id": set, "name": "Label", "default": "Send"}));
    ex(&mut s, "component.editProperty", json!({"id": set, "name": "Icon", "default": b}));
    assert_eq!((chars(&s, labels[0]), shows(&s, icons[0])), ("Send".to_string(), Some(b)));
    assert_eq!((chars(&s, labels[1]), shows(&s, icons[1])), ("B 2".to_string(), Some(c)));
    looks_like_main(&mut s);
    // Undo the two new instances, then each new default with its layers.
    for _ in 0..4 {
        s.undo().unwrap();
    }
    assert_eq!((chars(&s, labels[0]), shows(&s, icons[0])), (a_label, Some(a)));
    assert_eq!(defaults(&s), shared);
    healthy(&s);
}

#[test]
fn push_changes_to_main() {
    let mut s = Session::new();
    let (c, bg, _title, _dot) = card(&mut s);
    let a = idv(&ex(&mut s, "instance.create", json!({"component": c, "x": 300, "y": 0})));
    let b = idv(&ex(&mut s, "instance.create", json!({"component": c, "x": 600, "y": 0})));
    let abg = copy_of(&s, a, bg);
    ex(&mut s, "node.set", json!({"id": abg, "props": {"fill": "#445566"}}));
    ex(&mut s, "component.pushChanges", json!({"id": a}));
    assert_eq!(fill(&s, bg), "445566");
    assert_eq!(fill(&s, copy_of(&s, b, bg)), "445566");
    assert!(node(&s, copy_of(&s, a, bg)).overrides.is_empty());
    healthy(&s);
}

/// Random edits on mains and instances keep the document valid and instances mirroring mains.
#[test]
fn random_edit_sequences_keep_instances_consistent() {
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn pick<T: Copy>(&mut self, v: &[T]) -> Option<T> {
            if v.is_empty() { None } else { v.get((self.next() % v.len() as u64) as usize).copied() }
        }
    }
    for seed in 1..=std::env::var("FC_SEEDS").ok().and_then(|v| v.parse().ok()).unwrap_or(24u64) {
        let mut r = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let mut s = Session::new();
        let (icon, _shape, button, _nested) = button(&mut s);
        let (card_c, ..) = card(&mut s);
        let comps = [icon, button, card_c];
        for c in comps {
            for k in 0..2 {
                ex(&mut s, "instance.create", json!({"component": c, "x": 500 + k * 200, "y": c.0 * 10}));
            }
        }
        for step in 0..60 {
            let doc = s.doc().unwrap().clone();
            let main_layers: Vec<NodeId> = comps.iter().flat_map(|c| doc.subtree(*c)).filter(|i| doc.contains(*i)).collect();
            let inst_layers: Vec<NodeId> =
                doc.nodes().filter(|n| n.source.is_some() && owning_instance(&doc, n.id).is_some()).map(|n| n.id).collect();
            let roots: Vec<NodeId> =
                doc.nodes().filter(|n| matches!(n.kind, NodeKind::Instance { .. }) && !inside_instance(&doc, n.id)).map(|n| n.id).collect();
            let containers: Vec<NodeId> = main_layers
                .iter()
                .copied()
                .filter(|i| {
                    doc.node(*i).is_some_and(|n| n.kind.is_container())
                        && !inside_instance(&doc, *i)
                        && !matches!(doc.node(*i).map(|n| &n.kind), Some(NodeKind::Instance { .. }))
                })
                .collect();
            let color = format!("#{:06x}", r.next() % 0xFF_FFFF);
            let (cmd, p) = match r.next() % 18 {
                14 => ("text.set", json!({"id": r.pick(&inst_layers), "characters": format!("T{}", r.next() % 9)})),
                15 => ("component.detach", json!({"ids": [r.pick(&roots)]})),
                16 => ("component.pushChanges", json!({"id": r.pick(&roots)})),
                17 => ("node.set", json!({"id": r.pick(&inst_layers), "props": {"name": format!("I{}", r.next() % 3)}})),
                0 => (
                    "shape.rectangle",
                    json!({"x": (r.next() % 50) as f64, "y": 5, "width": 8, "height": 8, "parent": r.pick(&containers), "props": {"name": format!("R{step}")}}),
                ),
                1 => ("edit.delete", json!({"ids": [r.pick(&main_layers).filter(|i| !comps.contains(i))]})),
                2 => ("node.reorder", json!({"id": r.pick(&main_layers), "index": r.next() % 3})),
                3 => ("node.set", json!({"id": r.pick(&main_layers), "props": {"fill": color}})),
                4 => ("node.set", json!({"id": r.pick(&main_layers), "props": {"name": format!("N{}", r.next() % 4)}})),
                5 => ("node.set", json!({"id": r.pick(&inst_layers), "props": {"fill": color}})),
                6 => ("node.set", json!({"id": r.pick(&inst_layers), "props": {"visible": r.next().is_multiple_of(2)}})),
                7 => ("node.set", json!({"id": r.pick(&inst_layers), "props": {"width": 5 + r.next() % 40}})),
                8 => ("node.set", json!({"id": r.pick(&roots), "props": {"width": 20 + r.next() % 200, "height": 20 + r.next() % 100}})),
                9 => ("edit.delete", json!({"ids": [r.pick(&inst_layers)]})),
                10 => ("component.resetInstance", json!({"ids": [r.pick(&roots)]})),
                11 => ("component.resetOverride", json!({"id": r.pick(&inst_layers)})),
                12 => (
                    "instance.swap",
                    json!({"ids": [r.pick(&inst_layers).filter(|i| matches!(doc.node(*i).map(|n| &n.kind), Some(NodeKind::Instance { .. })))], "component": r.pick(&[icon, card_c])}),
                ),
                _ => ("node.set", json!({"id": r.pick(&main_layers), "props": {"width": 5 + r.next() % 120}})),
            };
            if std::env::var("FC_DUMP").ok().as_deref() == Some(&format!("{seed}:{step}")) {
                for n in s.doc().unwrap().nodes() {
                    eprintln!(
                        "{} {:?} {} parent={:?} src={:?} kids={:?} ov={:?}",
                        n.id,
                        n.name,
                        match &n.kind {
                            NodeKind::Instance { component, .. } => format!("INST({component})"),
                            k => k.type_name().into(),
                        },
                        n.parent,
                        n.source,
                        n.children,
                        n.overrides
                    );
                }
            }
            let res = s.execute(cmd, &p);
            if let Err(EngineError::Internal { cmd, msg }) = &res {
                panic!("seed {seed} step {step}: {cmd} panicked: {msg}");
            }
            let doc = s.doc().unwrap();
            assert!(doc.validate().is_empty(), "seed {seed} step {step} {cmd} {p}: {:?}", doc.validate());
            assert!(mirror_issues(doc).is_empty(), "seed {seed} step {step} {cmd} {p} -> {res:?}: {:?}", mirror_issues(doc));
        }
        // Undo everything: still valid at every step.
        while s.undo().unwrap() {
            assert!(s.doc().unwrap().validate().is_empty());
        }
    }
}

#[test]
fn place_instances_into_frames_and_auto_layout_slots() {
    let mut s = Session::new();
    let c = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 40, "height": 20, "name": "Chip"})));
    let c = idv(&ex(&mut s, "component.create", json!({"ids": [c]})));
    // A component made from one shape is named after it.
    let star = idv(&ex(&mut s, "shape.star", json!({"x": 0, "y": 200, "width": 24, "height": 24, "name": "Icon / Star"})));
    let sc = idv(&ex(&mut s, "component.create", json!({"ids": [star]})));
    assert_eq!(node(&s, sc).name, "Icon / Star");
    // On empty canvas: on the page, centred on the point.
    let a = idv(&ex(&mut s, "instance.place", json!({"component": c, "x": 500, "y": 500})));
    let b = s.doc().unwrap().world_bounds(a).unwrap();
    assert_eq!((b.x0, b.y0), (480.0, 490.0));
    assert_eq!(node(&s, a).parent, s.ds().unwrap().doc.first_page());
    // Into a plain frame under the point (frame-relative position).
    let f = idv(&ex(&mut s, "frame.create", json!({"x": 1000, "y": 0, "width": 300, "height": 300})));
    let r = ex(&mut s, "instance.place", json!({"component": c, "x": 1100, "y": 100}));
    let i = idv(&r);
    assert_eq!(node(&s, i).parent, Some(f));
    assert_eq!(s.doc().unwrap().world_bounds(i).unwrap().x0, 1080.0);
    // Into a horizontal auto layout row between its two children.
    let row = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 400, "width": 300, "height": 40})));
    let k1 = idv(&ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 50, "height": 20, "parent": row})));
    let k2 = idv(&ex(&mut s, "shape.rectangle", json!({"x": 100, "y": 0, "width": 50, "height": 20, "parent": row})));
    ex(&mut s, "layout.add", json!({"ids": [row]}));
    let b1 = s.doc().unwrap().world_bounds(k1).unwrap();
    let b2 = s.doc().unwrap().world_bounds(k2).unwrap();
    let mid = (b1.x1 + b2.x0) / 2.0;
    let j = idv(&ex(&mut s, "instance.place", json!({"component": c, "x": mid, "y": b1.center().y})));
    assert_eq!(kids(&s, row), vec![k1, j, k2], "inserted between");
    // One undo step.
    s.undo().unwrap();
    assert_eq!(kids(&s, row), vec![k1, k2]);
    // Never inside its own main component: lands on the page instead.
    let own = s.doc().unwrap().world_bounds(c).unwrap().center();
    let k = idv(&ex(&mut s, "instance.place", json!({"component": c, "x": own.x, "y": own.y})));
    assert_eq!(node(&s, k).parent, s.ds().unwrap().doc.first_page());
    // Junk.
    for j in [json!({}), json!({"component": c}), json!({"component": 99999, "x": 0, "y": 0}), json!({"component": c, "x": "NaN", "y": 1e308})] {
        assert!(s.execute("instance.place", &j).is_err(), "{j}");
    }
    healthy(&s);
}

#[test]
fn exposed_nested_instances_show_their_properties_on_instances() {
    let mut s = Session::new();
    let (icon, shape, button, nested) = button(&mut s);
    ex(&mut s, "component.addProperty", json!({"id": icon, "name": "Filled", "type": "boolean", "default": true, "layer": shape}));
    let i = idv(&ex(&mut s, "instance.create", json!({"component": button, "x": 300, "y": 400})));
    let exposed = |s: &mut Session| ex(s, "instance.exposed", json!({"id": i}))["instances"].as_array().unwrap().len();
    assert_eq!(exposed(&mut s), 0);
    ex(&mut s, "component.exposeInstance", json!({"id": nested}));
    assert!(node(&s, nested).exposed);
    healthy(&s);
    let inested = copy_of(&s, i, nested);
    let list = ex(&mut s, "instance.exposed", json!({"id": i}));
    assert_eq!(list["instances"][0]["id"], json!(inested.0));
    // The nested copy's property is set from the outer instance and survives main edits.
    ex(&mut s, "instance.setProperties", json!({"ids": [inested], "properties": {"Filled": false}}));
    let ishape = copy_of(&s, inested, copy_of(&s, nested, shape));
    assert!(!node(&s, ishape).visible);
    ex(&mut s, "node.set", json!({"id": button, "props": {"fill": "#00ff00"}}));
    let inested = copy_of(&s, i, nested);
    let ishape = copy_of(&s, inested, copy_of(&s, nested, shape));
    assert!(!node(&s, ishape).visible, "kept across main edits");
    healthy(&s);
    // Un-exposing hides it again; one undo step each.
    ex(&mut s, "component.exposeInstance", json!({"id": nested, "exposed": false}));
    assert_eq!(exposed(&mut s), 0);
    s.undo().unwrap();
    assert_eq!(exposed(&mut s), 1);
    // Only nested instances inside a main can be exposed.
    assert!(s.execute("component.exposeInstance", &json!({"id": i})).is_err());
    assert!(s.execute("component.exposeInstance", &json!({"id": inested})).is_err());
    assert!(s.execute("component.exposeInstance", &json!({"id": shape})).is_err());
}

#[test]
fn a_mains_layers_bound_to_one_text_property_follow_each_other() {
    // #2179 review: with two layers bound to Title, editing one is the new default and the other
    // shows it too, so a new instance (which starts from the first bound layer) shows it.
    let mut s = Session::new();
    let (c, _bg, title, _dot) = card(&mut s);
    ex(&mut s, "component.addProperty", json!({"id": c, "name": "Title", "type": "text", "layer": title}));
    let sub = idv(&ex(&mut s, "text.create", json!({"text": "Hello", "x": 10, "y": 50, "parent": c, "props": {"name": "Subtitle"}})));
    ex(&mut s, "component.bindProperty", json!({"layer": sub, "property": "Title"}));
    ex(&mut s, "node.set", json!({"id": sub, "props": {"characters": "Submit"}}));
    assert_eq!(value_default(&s, c, "Title"), json!("Submit"));
    assert_eq!(chars(&s, title), "Submit", "the other bound layer follows");
    let i = idv(&ex(&mut s, "instance.create", json!({"component": c, "x": 300, "y": 0})));
    assert_eq!(chars(&s, copy_of(&s, i, title)), "Submit");
    assert_eq!(chars(&s, copy_of(&s, i, sub)), "Submit");
    healthy(&s);
}

#[test]
fn a_text_default_with_crlf_is_stored_as_the_layers_hold_it() {
    let mut s = Session::new();
    let (c, _bg, title, _dot) = card(&mut s);
    ex(&mut s, "component.addProperty", json!({"id": c, "name": "Title", "type": "text", "layer": title}));
    ex(&mut s, "component.editProperty", json!({"id": c, "name": "Title", "default": "A\r\nB"}));
    assert_eq!(value_default(&s, c, "Title"), json!(chars(&s, title)), "the default and the layer agree");
    // So the next default still reaches the layer.
    ex(&mut s, "component.editProperty", json!({"id": c, "name": "Title", "default": "C"}));
    assert_eq!(chars(&s, title), "C");
}

#[test]
fn a_second_bound_instance_shows_the_new_icons_layers() {
    // #2179 review: the other bound instance of a lone main, swapped to follow an edited one,
    // shows the new icon's layers, not the old one's, and copies of the main do too.
    let mut s = Session::new();
    let marked = |s: &mut Session, x: f64, name: &str| {
        let f = idv(&ex(s, "frame.create", json!({"x": x, "y": 300, "width": 16, "height": 16, "name": name})));
        ex(s, "shape.rectangle", json!({"x": x, "y": 300, "width": 8, "height": 8, "parent": f, "props": {"name": format!("{name} mark")}}));
        idv(&ex(s, "component.create", json!({"ids": [f]})))
    };
    let (a, b) = (marked(&mut s, 0.0, "IconA"), marked(&mut s, 40.0, "IconB"));
    let (c, _bg, _title, _dot) = card(&mut s);
    let first = idv(&ex(&mut s, "instance.create", json!({"component": a, "parent": c, "x": 10, "y": 60})));
    let second = idv(&ex(&mut s, "instance.create", json!({"component": a, "parent": c, "x": 40, "y": 60})));
    ex(&mut s, "component.addProperty", json!({"id": c, "name": "Icon", "type": "instanceSwap", "layer": first}));
    ex(&mut s, "component.bindProperty", json!({"layer": second, "property": "Icon"}));
    ex(&mut s, "instance.swap", json!({"ids": [first], "component": b}));
    assert_eq!(shows(&s, second), Some(b), "the other bound instance follows");
    let names = |s: &Session, id: NodeId| kids(s, id).iter().map(|k| node(s, *k).name).collect::<Vec<_>>();
    assert_eq!(names(&s, second), ["IconB mark"], "with the new icon's layers");
    let i = idv(&ex(&mut s, "instance.create", json!({"component": c, "x": 300, "y": 0})));
    assert_eq!(names(&s, copy_of(&s, i, second)), ["IconB mark"]);
    healthy(&s);
}

/// Three 24 × 24 icons in a row, combined into a set of `name=…` variants; `layout`: the set gets
/// a horizontal auto layout too.
fn icon_set(layout: bool) -> (Session, NodeId, Vec<NodeId>) {
    let mut s = Session::new();
    let mut variants = Vec::new();
    for (i, name) in ["globe", "card", "box"].iter().enumerate() {
        let f = idv(&ex(&mut s, "frame.create", json!({"x": i as f64 * 44.0, "y": 0, "width": 24, "height": 24})));
        ex(&mut s, "node.set", json!({"ids": [f], "props": {"name": format!("name={name}")}}));
        variants.push(idv(&ex(&mut s, "component.create", json!({"ids": [f]}))));
    }
    let set = idv(&ex(&mut s, "component.combineVariants", json!({"ids": variants.clone()})));
    if layout {
        ex(&mut s, "layout.add", json!({"ids": [set], "direction": "horizontal"}));
    }
    (s, set, variants)
}

fn world(s: &Session, id: NodeId) -> figcraft_geom::Rect {
    s.doc().unwrap().world_bounds(id).unwrap()
}

#[test]
fn a_variant_duplicated_beside_takes_its_value_with_copy_and_the_place_next_to_it() {
    let (mut s, set, v) = icon_set(false);
    // The middle icon has a neighbour on its right: the copy goes under the set instead.
    let copy = idv(&ex(&mut s, "component.addVariant", json!({"id": v[1], "beside": true})));
    assert_eq!(node(&s, copy).name, "name=card copy");
    assert!(world(&s, copy).y0 > world(&s, v[1]).y1, "no room on the right: below the variants");
    // The last one has room on its right.
    let copy2 = idv(&ex(&mut s, "component.addVariant", json!({"id": v[2], "beside": true})));
    assert_eq!(node(&s, copy2).name, "name=box copy");
    let (b, c) = (world(&s, v[2]), world(&s, copy2));
    assert_eq!((c.x0 - b.x1, c.y0), (20.0, b.y0), "20 px to its right, level with it");
    assert!(world(&s, set).x1 >= c.x1, "the set grows around it");
    // Again from the same variant: the name stays unique.
    let copy3 = idv(&ex(&mut s, "component.addVariant", json!({"id": v[0], "beside": true})));
    let again = idv(&ex(&mut s, "component.addVariant", json!({"id": v[0], "beside": true})));
    assert_eq!((node(&s, copy3).name.as_str(), node(&s, again).name.as_str()), ("name=globe copy", "name=globe copy 2"));
    assert_eq!(s.selection(), vec![again], "the copy is selected");
    healthy(&s);
}

#[test]
fn in_an_auto_layout_set_the_copy_follows_its_variant() {
    let (mut s, set, v) = icon_set(true);
    let copy = idv(&ex(&mut s, "component.addVariant", json!({"id": v[0], "beside": true})));
    assert_eq!(kids(&s, set), vec![v[0], copy, v[1], v[2]], "next in the set's order");
    assert!(world(&s, copy).x0 > world(&s, v[0]).x1 && world(&s, copy).x1 < world(&s, v[1]).x0 + 1.0, "laid out between them");
    healthy(&s);
}

#[test]
fn an_absolutely_positioned_variants_copy_is_placed_off_it_in_an_auto_layout_set() {
    let (mut s, _, v) = icon_set(true);
    ex(&mut s, "node.set", json!({"ids": [v[2]], "props": {"absolute": true}}));
    let copy = idv(&ex(&mut s, "component.addVariant", json!({"id": v[2], "beside": true})));
    let (b, c) = (world(&s, v[2]), world(&s, copy));
    assert!(c.x0 >= b.x1 || c.y0 >= b.y1, "out of the flow like its variant, but not on top of it");
    healthy(&s);
}

#[test]
fn return_to_instance_goes_back_until_something_else_is_selected() {
    let mut s = Session::new();
    let f = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 60, "name": "Button"})));
    let main = idv(&ex(&mut s, "component.create", json!({"ids": [f]})));
    let kit = s.page().unwrap();
    let screens = idv(&ex(&mut s, "page.add", json!({"name": "Screens"})));
    let inst = idv(&ex(&mut s, "instance.create", json!({"component": main, "x": 900, "y": 700})));
    let refused = |s: &mut Session| matches!(s.execute("component.returnToInstance", &json!({})), Err(EngineError::Disabled(_, _)));
    assert!(refused(&mut s), "nothing to return to before Go to main component");

    ex(&mut s, "component.goToMain", json!({"id": inst}));
    assert_eq!((s.page().unwrap(), s.ds().unwrap().selection.clone()), (kit, vec![main]));
    assert!(s.can_return_to_instance());
    let r = ex(&mut s, "component.returnToInstance", json!({}));
    assert_eq!(idv(&r), inst);
    let ds = s.ds().unwrap();
    assert_eq!((ds.page, ds.selection.clone()), (screens, vec![inst]), "back on the instance's page, the instance selected");
    let shown = ds.doc.world_bounds(inst).unwrap().center();
    assert_eq!((ds.view.cx, ds.view.cy), (shown.x, shown.y), "zoomed to the instance");
    assert!(refused(&mut s), "the way back is used once");

    // Selecting something else ends it, even when the main is selected again.
    ex(&mut s, "component.goToMain", json!({"id": inst}));
    ex(&mut s, "select.none", json!({}));
    ex(&mut s, "select.set", json!({"ids": [main]}));
    assert!(refused(&mut s), "another selection ends the way back");

    // So does going to another page and coming back.
    ex(&mut s, "component.goToMain", json!({"id": inst}));
    ex(&mut s, "page.select", json!({"id": screens}));
    ex(&mut s, "page.select", json!({"id": kit}));
    ex(&mut s, "select.set", json!({"ids": [main]}));
    assert!(refused(&mut s), "another page ends the way back");

    // An instance deleted since has nowhere to go back to.
    ex(&mut s, "component.goToMain", json!({"id": inst}));
    ex(&mut s, "edit.delete", json!({"ids": [inst]}));
    assert!(refused(&mut s), "the instance is gone");
}

#[test]
fn a_canvas_selection_ends_return_to_instance_while_nothing_checks_it() {
    // A click on the canvas selects without a command, and with the interface hidden nothing asks
    // whether the button is on offer: picking another layer and then the main again still ends it.
    let mut s = Session::new();
    let f = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 60, "name": "Button"})));
    let main = idv(&ex(&mut s, "component.create", json!({"ids": [f]})));
    let other = idv(&ex(&mut s, "frame.create", json!({"x": 300, "y": 0, "width": 50, "height": 50})));
    let inst = idv(&ex(&mut s, "instance.create", json!({"component": main, "x": 0, "y": 400})));
    ex(&mut s, "component.goToMain", json!({"id": inst}));
    s.set_selection(vec![main]);
    assert!(s.can_return_to_instance(), "selecting the main again changes nothing");
    s.set_selection(vec![other]);
    s.set_selection(vec![main]);
    assert!(!s.can_return_to_instance(), "another layer was selected in between");
}

#[test]
fn return_to_instance_outlives_background_commands_and_failed_batches() {
    let mut s = Session::new();
    let f = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 60, "name": "Button"})));
    let main = idv(&ex(&mut s, "component.create", json!({"ids": [f]})));
    let inst = idv(&ex(&mut s, "instance.create", json!({"component": main, "x": 0, "y": 400})));
    let shown = s.ds().unwrap().uid;
    ex(&mut s, "file.new", json!({"name": "Other"}));
    let other = s.ds().unwrap().uid;
    s.active = 0;
    ex(&mut s, "component.goToMain", json!({"id": inst}));

    // A request routed to the other file, in the background, leaves the tab on screen alone.
    let forward = s.bring_forward(&json!(other)).unwrap();
    ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 50, "height": 50}));
    s.put_back(forward);
    assert_eq!(s.ds().unwrap().uid, shown);
    assert!(s.can_return_to_instance(), "a background command keeps the way back");

    // A batch that selects something else and then fails is undone, the way back with it.
    let r = s.execute(
        "command.batch",
        &json!({"commands": [
            {"command": "select.set", "params": {"ids": [inst]}},
            {"command": "node.set", "params": {"id": 999999, "props": {"name": "must fail"}}}
        ]}),
    );
    assert!(r.is_err());
    assert_eq!(s.ds().unwrap().selection, vec![main]);
    assert!(s.can_return_to_instance(), "a failed batch keeps the way back");

    // Bringing the other file to the front is going elsewhere, even after coming back.
    ex(&mut s, "doc.switch", json!({"index": 1}));
    ex(&mut s, "doc.switch", json!({"index": 0}));
    assert!(!s.can_return_to_instance(), "another tab ends the way back");
}
