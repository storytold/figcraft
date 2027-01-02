//! Overrides on and inside nested instances across swaps, variant switches, main updates, detach
//! and copy/paste.

use crate::Session;
use crate::components::tests::{button, copy_of, ex, fill, healthy, idv, kids, node};
use crate::components::*;
use figcraft_doc::*;
use serde_json::{Value, json};

/// A 24×24 icon component at (`x`, 300) with one 20×20 rectangle named `layer`.
fn icon(s: &mut Session, x: f64, name: &str, layer: &str) -> NodeId {
    let f = idv(&ex(s, "frame.create", json!({"x": x, "y": 300, "width": 24, "height": 24, "name": name})));
    ex(s, "shape.rectangle", json!({"x": 2, "y": 2, "width": 20, "height": 20, "parent": f, "props": {"name": layer, "fill": "#111111"}}));
    idv(&ex(s, "component.create", json!({"ids": [f]})))
}

fn main_of(s: &Session, id: NodeId) -> NodeId {
    match node(s, id).kind {
        NodeKind::Instance { component, .. } => component,
        _ => panic!("{id} is not an instance"),
    }
}

#[test]
fn swapping_a_nested_instance_keeps_overrides_on_matching_layers() {
    let mut s = Session::new();
    let (_icon, shape, button, nested) = button(&mut s);
    let other = icon(&mut s, 200.0, "Other", "Shape");
    let unrelated = icon(&mut s, 300.0, "Unrelated", "Glyph");
    let i = idv(&ex(&mut s, "instance.create", json!({"component": button, "x": 300, "y": 400})));
    let inested = copy_of(&s, i, nested);
    let ishape = kids(&s, inested)[0];
    ex(&mut s, "node.set", json!({"id": ishape, "props": {"fill": "#ff00ff", "opacity": 0.5}}));
    // A main with a same-named layer: the overrides carry over.
    ex(&mut s, "instance.swap", json!({"ids": [inested], "component": other}));
    healthy(&s);
    let ishape = kids(&s, inested)[0];
    assert_eq!(main_of(&s, inested), other);
    assert_eq!(fill(&s, ishape), "FF00FF");
    assert_eq!(node(&s, ishape).opacity, 0.5);
    assert!(node(&s, ishape).overrides.contains("fills"));
    // ... and survive edits of the outer main and of the swapped-in main.
    ex(&mut s, "node.set", json!({"id": button, "props": {"fill": "#00ff00"}}));
    let other_shape = kids(&s, other)[0];
    ex(&mut s, "node.set", json!({"id": other_shape, "props": {"cornerRadius": 5, "fill": "#222222"}}));
    healthy(&s);
    let ishape = kids(&s, copy_of(&s, i, nested))[0];
    assert_eq!(fill(&s, ishape), "FF00FF");
    assert_eq!(node(&s, ishape).corners.radii, [5.0; 4]);
    // No matching layer: the overrides go.
    ex(&mut s, "instance.swap", json!({"ids": [inested], "component": unrelated}));
    healthy(&s);
    assert_eq!(fill(&s, kids(&s, inested)[0]), "111111");
    // Back to the original: it shows its main again.
    ex(&mut s, "component.resetOverride", json!({"id": inested, "group": "component"}));
    healthy(&s);
    assert_eq!(fill(&s, kids(&s, inested)[0]), fill(&s, copy_of(&s, nested, shape)));
}

#[test]
fn variant_switch_keeps_nested_overrides_and_swaps() {
    let mut s = Session::new();
    let ic = icon(&mut s, 0.0, "Icon", "Shape");
    let star = icon(&mut s, 100.0, "Star", "Shape");
    let mut variants = Vec::new();
    for (k, state) in ["Default", "Hover"].iter().enumerate() {
        let f =
            idv(&ex(&mut s, "frame.create", json!({"x": k as f64 * 200.0, "y": 0, "width": 120, "height": 40, "name": format!("State={state}")})));
        ex(
            &mut s,
            "shape.rectangle",
            json!({"x": 0, "y": 0, "width": 120, "height": 40, "parent": f, "props": {"name": "Bg", "fill": if k == 0 { "#ffffff" } else { "#eeeeee" }}}),
        );
        ex(&mut s, "instance.create", json!({"component": ic, "x": 8, "y": 8, "parent": f}));
        variants.push(idv(&ex(&mut s, "component.create", json!({"ids": [f]}))));
    }
    let set = idv(&ex(&mut s, "component.combineVariants", json!({"ids": variants.clone()})));
    let i = idv(&ex(&mut s, "instance.create", json!({"component": set, "x": 0, "y": 200})));
    let inested = kids(&s, i)[1];
    let ishape = kids(&s, inested)[0];
    ex(&mut s, "node.set", json!({"id": ishape, "props": {"fill": "#ff8800"}}));
    ex(&mut s, "node.set", json!({"id": inested, "props": {"opacity": 0.4}}));
    ex(&mut s, "instance.setProperties", json!({"ids": [i], "properties": {"State": "Hover"}}));
    healthy(&s);
    let inested = kids(&s, i)[1];
    assert_eq!(fill(&s, kids(&s, i)[0]), "EEEEEE", "the new variant shows");
    assert_eq!(fill(&s, kids(&s, inested)[0]), "FF8800", "override inside the nested instance kept");
    assert_eq!(node(&s, inested).opacity, 0.4, "override on the nested instance kept");
    // A swap override on the nested instance survives switching back.
    ex(&mut s, "instance.swap", json!({"ids": [inested], "component": star}));
    ex(&mut s, "instance.setProperties", json!({"ids": [i], "properties": {"State": "Default"}}));
    healthy(&s);
    let inested = kids(&s, i)[1];
    assert_eq!(main_of(&s, inested), star);
    assert_eq!(fill(&s, kids(&s, inested)[0]), "FF8800");
}

#[test]
fn nested_overrides_survive_main_restructuring() {
    let mut s = Session::new();
    let (_icon, shape, button, nested) = button(&mut s);
    let other = icon(&mut s, 200.0, "Other", "Shape");
    let i = idv(&ex(&mut s, "instance.create", json!({"component": button, "x": 300, "y": 400})));
    let ishape = copy_of(&s, i, copy_of(&s, nested, shape));
    ex(&mut s, "node.set", json!({"id": ishape, "props": {"fill": "#ff00ff"}}));
    // The main wraps its nested instance in a frame, then reorders it.
    let wrap = idv(&ex(&mut s, "object.frameSelection", json!({"ids": [nested]})));
    healthy(&s);
    let ishape = copy_of(&s, i, copy_of(&s, nested, shape));
    assert_eq!(fill(&s, ishape), "FF00FF", "kept when the main moves the nested instance into a frame");
    ex(&mut s, "node.reorder", json!({"id": wrap, "index": 5}));
    healthy(&s);
    assert_eq!(fill(&s, copy_of(&s, i, copy_of(&s, nested, shape))), "FF00FF");
    // The main swaps its nested instance to a main with the same layer.
    ex(&mut s, "instance.swap", json!({"ids": [nested], "component": other}));
    healthy(&s);
    let inested = copy_of(&s, i, nested);
    assert_eq!(main_of(&s, inested), other);
    assert_eq!(fill(&s, kids(&s, inested)[0]), "FF00FF");
}

#[test]
fn detach_keeps_swapped_nested_instances_and_their_overrides() {
    let mut s = Session::new();
    let (_icon, _shape, button, nested) = button(&mut s);
    let other = icon(&mut s, 200.0, "Other", "Glyph");
    let i = idv(&ex(&mut s, "instance.create", json!({"component": button, "x": 300, "y": 400})));
    let inested = copy_of(&s, i, nested);
    ex(&mut s, "instance.swap", json!({"ids": [inested], "component": other}));
    let iglyph = kids(&s, inested)[0];
    ex(&mut s, "node.set", json!({"id": iglyph, "props": {"fill": "#00aaff"}}));
    ex(&mut s, "component.detach", json!({"ids": [i]}));
    healthy(&s);
    assert_eq!(main_of(&s, inested), other);
    assert_eq!(node(&s, inested).source, Some(other));
    assert!(!node(&s, inested).overrides.contains("component"));
    let glyph = kids(&s, other)[0];
    assert_eq!(node(&s, iglyph).source, Some(glyph));
    assert_eq!(fill(&s, iglyph), "00AAFF");
    ex(&mut s, "node.set", json!({"id": glyph, "props": {"fill": "#000000", "cornerRadius": 3}}));
    assert_eq!(fill(&s, iglyph), "00AAFF");
    assert_eq!(node(&s, iglyph).corners.radii, [3.0; 4]);
    healthy(&s);
}

#[test]
fn copied_instances_keep_their_overrides() {
    let mut s = Session::new();
    let (icon, shape, button, nested) = button(&mut s);
    ex(&mut s, "component.addProperty", json!({"id": icon, "name": "Filled", "type": "boolean", "default": true, "layer": shape}));
    ex(&mut s, "component.exposeInstance", json!({"id": nested}));
    let i = idv(&ex(&mut s, "instance.create", json!({"component": button, "x": 300, "y": 400})));
    let inested = copy_of(&s, i, nested);
    let ishape = kids(&s, inested)[0];
    let ilabel = kids(&s, i)[1];
    ex(&mut s, "node.set", json!({"id": ishape, "props": {"fill": "#ff00ff"}}));
    ex(&mut s, "text.set", json!({"id": ilabel, "characters": "Copied"}));
    ex(&mut s, "instance.setProperties", json!({"ids": [inested], "properties": {"Filled": false}}));
    // The whole instance: overrides and property values come along, and survive main edits.
    ex(&mut s, "edit.copy", json!({"ids": [i]}));
    s.set_selection(vec![]);
    let j = ex(&mut s, "edit.paste", json!({"x": 300, "y": 800}))["ids"][0].as_u64().map(NodeId).unwrap();
    healthy(&s);
    ex(&mut s, "node.set", json!({"id": shape, "props": {"cornerRadius": 4}}));
    ex(&mut s, "node.set", json!({"id": button, "props": {"fill": "#eeeeee"}}));
    healthy(&s);
    let jnested = copy_of(&s, j, nested);
    let jshape = kids(&s, jnested)[0];
    assert_eq!(fill(&s, jshape), "FF00FF");
    assert!(!node(&s, jshape).visible, "property value of the nested instance kept");
    assert_eq!(node(&s, jshape).corners.radii, [4.0; 4]);
    assert_eq!(node(&s, kids(&s, j)[1]).kind.text().unwrap().characters, "Copied");
    assert_eq!(fill(&s, j), "EEEEEE");
    // A nested instance copied out on its own becomes an instance of its own main, same look.
    let inested = copy_of(&s, i, nested);
    ex(&mut s, "edit.copy", json!({"ids": [inested]}));
    s.set_selection(vec![]);
    let k = ex(&mut s, "edit.paste", json!({"x": 900, "y": 800}))["ids"][0].as_u64().map(NodeId).unwrap();
    healthy(&s);
    assert!(!inside_instance(s.doc().unwrap(), k));
    assert_eq!(node(&s, k).source, Some(icon));
    let kshape = kids(&s, k)[0];
    assert_eq!(node(&s, kshape).source, Some(shape));
    assert_eq!(fill(&s, kshape), "FF00FF");
    assert!(node(&s, kshape).overrides.contains("fills"));
    assert!(!node(&s, kshape).visible);
    assert!(!node(&s, kshape).overrides.contains("visible"), "set by its property, not an override");
    ex(&mut s, "instance.setProperties", json!({"ids": [k], "properties": {"Filled": true}}));
    assert!(node(&s, kids(&s, k)[0]).visible);
    ex(&mut s, "node.set", json!({"id": shape, "props": {"cornerRadius": 7}}));
    assert_eq!(node(&s, kids(&s, k)[0]).corners.radii, [7.0; 4]);
    assert_eq!(fill(&s, kids(&s, k)[0]), "FF00FF");
    // A plain layer copied out of an instance is a plain layer.
    let ilabel = kids(&s, i)[1];
    ex(&mut s, "edit.copy", json!({"ids": [ilabel]}));
    s.set_selection(vec![]);
    let t = ex(&mut s, "edit.paste", json!({"x": 900, "y": 1000}))["ids"][0].as_u64().map(NodeId).unwrap();
    assert!(node(&s, t).source.is_none() && node(&s, t).overrides.is_empty());
    healthy(&s);
}

/// `button()` with the main's copy of the icon's Shape filled red, and an instance-swap property
/// `Icon` on the nested icon: (icon, shape, button, nested).
fn button_with_icon_override(s: &mut Session) -> (NodeId, NodeId, NodeId, NodeId) {
    let (icon_main, shape, button, nested) = button(s);
    let main_shape = copy_of(s, nested, shape);
    ex(s, "node.set", json!({"id": main_shape, "props": {"fill": "#ff0000"}}));
    ex(s, "component.addProperty", json!({"id": button, "name": "Icon", "type": "instanceSwap", "default": icon_main, "layer": nested}));
    (icon_main, shape, button, nested)
}

/// Swap instance `i`'s icon to `to` by its instance-swap property `Icon`.
fn swap_icon(s: &mut Session, i: NodeId, to: NodeId) {
    ex(s, "instance.setProperties", json!({"ids": [i], "properties": {"Icon": to}}));
    healthy(s);
}

#[test]
fn a_main_override_carries_onto_a_swapped_nested_instance() {
    // Documented: overrides survive a swap when layer names match, and a swapped icon takes the
    // colour the main component set (forum thread with staff replies). Rows: by the instance-swap
    // property and by instance.swap, onto a matching and an unmatched name. The main's size
    // override is geometry and stays out; the instance's own override wins over the main's.
    let mut s = Session::new();
    let (_icon, shape, button, nested) = button_with_icon_override(&mut s);
    let main_shape = copy_of(&s, nested, shape);
    ex(&mut s, "node.set", json!({"id": main_shape, "props": {"width": 10}}));
    let other = icon(&mut s, 200.0, "Other", "Shape");
    let unmatched = icon(&mut s, 300.0, "Unmatched", "Glyph");
    for (by_property, to, want) in [(true, other, "FF0000"), (false, other, "FF0000"), (true, unmatched, "111111"), (false, unmatched, "111111")] {
        let i = idv(&ex(&mut s, "instance.create", json!({"component": button, "x": 300, "y": 400})));
        if by_property {
            swap_icon(&mut s, i, to);
        } else {
            let inested = copy_of(&s, i, nested);
            ex(&mut s, "instance.swap", json!({"ids": [inested], "component": to}));
            healthy(&s);
        }
        let glyph = kids(&s, copy_of(&s, i, nested))[0];
        assert_eq!(fill(&s, glyph), want, "by property {by_property}, to {to}");
        assert_eq!(node(&s, glyph).width, 20.0, "the main's size override stays out");
    }
    let i = idv(&ex(&mut s, "instance.create", json!({"component": button, "x": 300, "y": 600})));
    let glyph = kids(&s, copy_of(&s, i, nested))[0];
    ex(&mut s, "node.set", json!({"id": glyph, "props": {"fill": "#0000ff"}}));
    swap_icon(&mut s, i, other);
    assert_eq!(fill(&s, kids(&s, copy_of(&s, i, nested))[0]), "0000FF", "the instance's own override wins");
}

#[test]
fn a_main_override_carries_onto_a_swap_one_level_deeper() {
    // As above for a Button instance inside a Toolbar main, swapped in a Toolbar instance.
    let mut s = Session::new();
    let (_icon, _shape, button, nested) = button_with_icon_override(&mut s);
    let other = icon(&mut s, 200.0, "Other", "Shape");
    let bar = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 600, "width": 300, "height": 60, "name": "Toolbar"})));
    let inner = idv(&ex(&mut s, "instance.create", json!({"component": button, "x": 10, "y": 10, "parent": bar})));
    let toolbar = idv(&ex(&mut s, "component.create", json!({"ids": [bar]})));
    let t = idv(&ex(&mut s, "instance.create", json!({"component": toolbar, "x": 0, "y": 800})));
    let icon_in_t = copy_of(&s, t, copy_of(&s, inner, nested));
    ex(&mut s, "instance.swap", json!({"ids": [icon_in_t], "component": other}));
    healthy(&s);
    assert_eq!(fill(&s, kids(&s, icon_in_t)[0]), "FF0000");
}

#[test]
fn a_swapped_nested_instance_keeps_the_main_override_it_took() {
    // Documented (staff reply): later edits of the main's icon colour don't reach instances that
    // swapped, and do reach the rest. Undo and redo follow; resetting the override shows the icon
    // main's own fill.
    let mut s = Session::new();
    let (_icon, shape, button, nested) = button_with_icon_override(&mut s);
    let other = icon(&mut s, 200.0, "Other", "Shape");
    let swapped = idv(&ex(&mut s, "instance.create", json!({"component": button, "x": 300, "y": 400})));
    let kept = idv(&ex(&mut s, "instance.create", json!({"component": button, "x": 300, "y": 500})));
    swap_icon(&mut s, swapped, other);
    let glyph = |s: &Session, i: NodeId| fill(s, kids(s, copy_of(s, i, nested))[0]);
    let main_shape = copy_of(&s, nested, shape);
    ex(&mut s, "node.set", json!({"id": main_shape, "props": {"fill": "#00ff00"}}));
    healthy(&s);
    assert_eq!((glyph(&s, swapped), glyph(&s, kept)), ("FF0000".into(), "00FF00".into()));
    s.undo().unwrap();
    assert_eq!((glyph(&s, swapped), glyph(&s, kept)), ("FF0000".into(), "FF0000".into()));
    s.redo().unwrap();
    assert_eq!((glyph(&s, swapped), glyph(&s, kept)), ("FF0000".into(), "00FF00".into()));
    let swapped_glyph = kids(&s, copy_of(&s, swapped, nested))[0];
    ex(&mut s, "component.resetOverride", json!({"id": swapped_glyph, "group": "fills"}));
    healthy(&s);
    assert_eq!(glyph(&s, swapped), "111111");
}

#[test]
fn a_swapped_in_icon_keeps_its_own_overrides_to_itself() {
    // Docs silent; pinned: what an icon main overrides inside itself stays that main's. After a
    // swap to it, its edits still reach the instance; a second swap doesn't carry them on.
    let mut s = Session::new();
    let (_icon, _shape, button, nested) = button_with_icon_override(&mut s);
    let dot = icon(&mut s, 200.0, "Dot", "Shape");
    let with_dot = |s: &mut Session, x: f64, name: &str, fill: Option<&str>| {
        let f = idv(&ex(s, "frame.create", json!({"x": x, "y": 300, "width": 24, "height": 24, "name": name})));
        let d = idv(&ex(s, "instance.create", json!({"component": dot, "x": 0, "y": 0, "parent": f})));
        if let Some(c) = fill {
            let shape = kids(s, d)[0];
            ex(s, "node.set", json!({"id": shape, "props": {"fill": c}}));
        }
        (idv(&ex(s, "component.create", json!({"ids": [f]}))), d)
    };
    let (other2, dot2) = with_dot(&mut s, 300.0, "Other2", Some("#0000ff"));
    let (other3, _) = with_dot(&mut s, 400.0, "Other3", None);
    let i = idv(&ex(&mut s, "instance.create", json!({"component": button, "x": 300, "y": 400})));
    swap_icon(&mut s, i, other2);
    let shape_in = |s: &Session| kids(s, kids(s, copy_of(s, i, nested))[0])[0];
    assert_eq!(fill(&s, shape_in(&s)), "0000FF");
    let shape2 = kids(&s, dot2)[0];
    ex(&mut s, "node.set", json!({"id": shape2, "props": {"fill": "#00ffff"}}));
    healthy(&s);
    assert_eq!(fill(&s, shape_in(&s)), "00FFFF", "Other2's own edit reaches it");
    swap_icon(&mut s, i, other3);
    assert_eq!(fill(&s, shape_in(&s)), "111111", "Other2's override doesn't carry onto Other3");
}

#[test]
fn a_swapped_out_icons_own_overrides_stay_with_it() {
    // Docs silent; pinned: what the Button's default icon main overrides inside itself isn't the
    // Button main's to carry. Icon A colours its Base's Shape green; swapping to icon B, also built
    // on Base, shows Base's own fill.
    let mut s = Session::new();
    let base = icon(&mut s, 0.0, "Base", "Shape");
    let on_base = |s: &mut Session, x: f64, name: &str| {
        let f = idv(&ex(s, "frame.create", json!({"x": x, "y": 500, "width": 24, "height": 24, "name": name})));
        let b = idv(&ex(s, "instance.create", json!({"component": base, "x": 0, "y": 0, "parent": f})));
        (idv(&ex(s, "component.create", json!({"ids": [f]}))), b)
    };
    let (a, a_base) = on_base(&mut s, 100.0, "A");
    let (b, _) = on_base(&mut s, 200.0, "B");
    let a_shape = kids(&s, a_base)[0];
    ex(&mut s, "node.set", json!({"id": a_shape, "props": {"fill": "#00ff00"}}));
    let f = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 700, "width": 40, "height": 40, "name": "Button"})));
    let nested = idv(&ex(&mut s, "instance.create", json!({"component": a, "x": 4, "y": 4, "parent": f})));
    let button = idv(&ex(&mut s, "component.create", json!({"ids": [f]})));
    ex(&mut s, "component.addProperty", json!({"id": button, "name": "Icon", "type": "instanceSwap", "default": a, "layer": nested}));
    let i = idv(&ex(&mut s, "instance.create", json!({"component": button, "x": 0, "y": 800})));
    swap_icon(&mut s, i, b);
    let shape = kids(&s, kids(&s, copy_of(&s, i, nested))[0])[0];
    assert_eq!(fill(&s, shape), "111111");
    assert!(node(&s, shape).overrides.is_empty());
}

fn box_props() -> Value {
    json!({"padding": [2, 0, 2, 0], "fill": "#ff0000"})
}

/// A Form main with a text property `Title` and a nested Box showing the first of two variants, and
/// a Form instance whose Box switched to the second: (variants, the main's Box, the instance, its Box).
/// The variants differ in width, and the second has a min width. The main's Box has the overrides `box_props`.
fn form_with_switched_box(s: &mut Session) -> ([NodeId; 2], NodeId, NodeId, NodeId) {
    let variants = [("false", 100), ("true", 140)].map(|(checked, width)| {
        let f = idv(&ex(
            s,
            "frame.create",
            json!({"x": width * 10, "y": 0, "width": width, "height": 40, "name": format!("Checked={checked}"), "props": {"fill": "#ffffff"}}),
        ));
        ex(s, "text.create", json!({"text": "Box", "parent": f}));
        ex(s, "node.set", json!({"id": f, "props": {"layoutMode": "horizontal", "padding": [6, 10, 6, 10]}}));
        idv(&ex(s, "component.create", json!({"ids": [f]})))
    });
    ex(s, "node.set", json!({"id": variants[1], "props": {"minWidth": 20}}));
    ex(s, "component.combineVariants", json!({"ids": variants}));
    let f = idv(&ex(s, "frame.create", json!({"x": 0, "y": 200, "width": 200, "height": 100, "name": "Form"})));
    let title = idv(&ex(s, "text.create", json!({"text": "Title", "parent": f})));
    let nested = idv(&ex(s, "instance.create", json!({"component": variants[0], "x": 0, "y": 40, "parent": f})));
    let form = idv(&ex(s, "component.create", json!({"ids": [f]})));
    ex(s, "component.addProperty", json!({"id": form, "name": "Title", "type": "text", "default": "Title", "layer": title}));
    ex(s, "node.set", json!({"id": nested, "props": box_props()}));
    let i = idv(&ex(s, "instance.create", json!({"component": form, "x": 300, "y": 200})));
    let inested = copy_of(s, i, nested);
    ex(s, "instance.setProperties", json!({"ids": [inested], "properties": {"Checked": "true"}}));
    assert_eq!(main_of(s, inested), variants[1]);
    (variants, nested, i, inested)
}

/// Rebuild Form instance `i` by setting its `Title`.
fn retitle(s: &mut Session, i: NodeId, title: &str) {
    ex(s, "instance.setProperties", json!({"ids": [i], "properties": {"Title": title}}));
    healthy(s);
}

#[test]
fn an_override_equal_to_the_outer_mains_stays_after_a_nested_variant_switch() {
    // The switched Box shows its variant's own values: setting those of the Form main's Box again is
    // an override, and setting the variant's own values back clears it.
    let mut s = Session::new();
    let (variants, nested, i, inested) = form_with_switched_box(&mut s);
    let look = |s: &Session, id: NodeId| (node(s, id).layout.as_ref().unwrap().padding, fill(s, id));
    ex(&mut s, "node.set", json!({"id": inested, "props": box_props()}));
    retitle(&mut s, i, "Changed");
    assert_eq!(look(&s, inested), look(&s, nested));
    ex(&mut s, "node.set", json!({"id": inested, "props": {"padding": [6, 10, 6, 10], "fill": "#ffffff"}}));
    retitle(&mut s, i, "Again");
    assert_eq!(look(&s, inested), look(&s, variants[1]));
    let overrides = node(&s, inested).overrides.clone();
    assert!(!overrides.contains("padding") && !overrides.contains("fills"), "the shown variant's own values are no override: {overrides:?}");
}

#[test]
fn a_switched_nested_instance_keeps_the_outer_mains_size_and_resizing_set_on_it() {
    let mut s = Session::new();
    let (variants, nested, i, inested) = form_with_switched_box(&mut s);
    let sizing = |s: &Session, id: NodeId| node(s, id).child_layout.sizing_v;
    ex(&mut s, "node.set", json!({"id": variants[1], "props": {"sizingV": "hug"}}));
    assert_eq!((sizing(&s, nested), sizing(&s, inested)), (Sizing::Fixed, Sizing::Hug));
    ex(&mut s, "node.set", json!({"id": inested, "props": {"sizingV": "fixed"}}));
    retitle(&mut s, i, "Fixed");
    assert_eq!(sizing(&s, inested), Sizing::Fixed);
    // Hug is no override once the main's Box hugs too, though the shown variant has a min width.
    ex(&mut s, "node.set", json!({"id": variants[0], "props": {"sizingV": "hug"}}));
    ex(&mut s, "node.set", json!({"id": inested, "props": {"sizingV": "hug"}}));
    assert!(!node(&s, inested).overrides.contains("resizing"));

    let width = node(&s, nested).width;
    assert_ne!(node(&s, inested).width, width);
    ex(&mut s, "transform.resize", json!({"ids": [inested], "width": width}));
    retitle(&mut s, i, "Resized");
    assert_eq!(node(&s, inested).width, width);
}

#[test]
fn a_switched_nested_instance_with_a_size_of_its_own_keeps_the_shown_variants_sizing_set_on_it() {
    // A size override makes a rebuild take the sizing of the main's Box, so the variant's is an override.
    let mut s = Session::new();
    let (variants, _, i, inested) = form_with_switched_box(&mut s);
    let sizing = |s: &Session| node(s, inested).child_layout.sizing_v;
    ex(&mut s, "node.set", json!({"id": variants[1], "props": {"sizingV": "hug"}}));
    ex(&mut s, "transform.resize", json!({"ids": [inested], "width": 170}));
    retitle(&mut s, i, "Resized");
    assert_eq!(sizing(&s), Sizing::Fixed);
    ex(&mut s, "node.set", json!({"id": inested, "props": {"sizingV": "hug"}}));
    retitle(&mut s, i, "Hugging");
    assert_eq!(sizing(&s), Sizing::Hug);
}

#[test]
fn a_stretched_nested_instance_keeps_the_shown_variants_size_set_on_it() {
    // Constraints stretch the switched Box past its variant, so the variant's own width is an override.
    let mut s = Session::new();
    let (variants, nested, i, inested) = form_with_switched_box(&mut s);
    ex(&mut s, "node.set", json!({"id": nested, "props": {"constraints": {"horizontal": "leftRight", "vertical": "top"}}}));
    ex(&mut s, "transform.resize", json!({"ids": [i], "width": 300}));
    retitle(&mut s, i, "Stretched");
    let width = node(&s, variants[1]).width;
    assert!(node(&s, inested).width > width);
    ex(&mut s, "transform.resize", json!({"ids": [inested], "width": width}));
    retitle(&mut s, i, "Resized");
    assert_eq!(node(&s, inested).width, width);
}

#[test]
fn a_resizing_override_leaves_a_later_resize_of_a_switched_instance_an_override() {
    // The Box's own fixed sizing makes a rebuild start from the width of the main's hugging Box.
    let mut s = Session::new();
    let (variants, _, i, inested) = form_with_switched_box(&mut s);
    ex(&mut s, "node.set", json!({"id": variants[0], "props": {"sizingH": "hug"}}));
    ex(&mut s, "node.set", json!({"id": inested, "props": {"sizingH": "fixed", "minWidth": 10}}));
    retitle(&mut s, i, "Fixed");
    let width = node(&s, variants[1]).width;
    assert_ne!(node(&s, inested).width, width);
    ex(&mut s, "transform.resize", json!({"ids": [inested], "width": width}));
    retitle(&mut s, i, "Resized");
    assert_eq!(node(&s, inested).width, width);
}

#[test]
fn a_switched_nested_instance_keeps_the_outer_mains_variables_bound_on_it() {
    // The Opacity variable has the variant's own value: only the binding differs from the variant.
    // Binding it is an override, also where the Box has an opacity override already.
    for opacity_first in [false, true] {
        let mut s = Session::new();
        let (_, nested, i, inested) = form_with_switched_box(&mut s);
        ex(&mut s, "variable.createCollection", json!({"name": "Sizes", "modes": ["Default"]}));
        for name in ["Width", "Opacity"] {
            ex(&mut s, "variable.create", json!({"collection": "Sizes", "name": name, "type": "number", "value": 100}));
        }
        let bind = |s: &mut Session, id: NodeId| {
            ex(s, "variable.bind", json!({"ids": [id], "field": "width", "variable": "Width"}));
            ex(s, "variable.bind", json!({"ids": [id], "field": "opacity", "variable": "Opacity"}));
        };
        bind(&mut s, nested);
        if opacity_first {
            ex(&mut s, "node.set", json!({"id": inested, "props": {"opacity": 0.5}}));
        }
        bind(&mut s, inested);
        let bound = node(&s, inested).bound.clone();
        assert!(bound.contains_key("width") && bound.contains_key("opacity"));
        retitle(&mut s, i, "Bound");
        assert_eq!(node(&s, inested).bound, bound, "opacity set first: {opacity_first}");
    }
}

#[test]
fn a_mode_set_on_a_switched_nested_instance_leaves_the_shown_variants_fill_to_the_variant() {
    // The shown variant binds its fill and the main's Box doesn't: the fill another mode resolves to
    // is no override, so a later edit of the variant's fill still reaches the Box.
    let mut s = Session::new();
    let (variants, _, i, inested) = form_with_switched_box(&mut s);
    ex(&mut s, "variable.createCollection", json!({"name": "Tone", "modes": ["A", "B"]}));
    ex(&mut s, "variable.create", json!({"collection": "Tone", "name": "Base", "type": "color", "values": {"A": "#00ff00", "B": "#0000ff"}}));
    ex(&mut s, "variable.bind", json!({"ids": [variants[1]], "field": "fill", "variable": "Base"}));
    ex(&mut s, "variable.setMode", json!({"ids": [inested], "collection": "Tone", "mode": "B"}));
    assert_eq!(fill(&s, inested), "0000FF");
    ex(&mut s, "node.set", json!({"id": variants[1], "props": {"fill": "#123456"}}));
    retitle(&mut s, i, "Edited");
    assert_eq!(fill(&s, inested), "123456");
}

#[test]
fn a_swapped_nested_instance_keeps_the_name_of_the_outer_mains_layer_given_to_it() {
    let mut s = Session::new();
    let (_icon, _shape, button, nested) = button(&mut s);
    let other = icon(&mut s, 200.0, "Other", "Shape");
    let i = idv(&ex(&mut s, "instance.create", json!({"component": button, "x": 300, "y": 400})));
    let inested = copy_of(&s, i, nested);
    ex(&mut s, "instance.swap", json!({"ids": [inested], "component": other}));
    let shown = node(&s, inested).name.clone();
    let name = node(&s, nested).name.clone();
    assert_ne!(shown, name);
    ex(&mut s, "node.set", json!({"id": inested, "props": {"name": name}}));
    crate::components::sync_instance(s.doc_mut().unwrap(), i);
    assert_eq!(node(&s, inested).name, name);
    ex(&mut s, "node.set", json!({"id": inested, "props": {"name": shown}}));
    assert!(!node(&s, inested).overrides.contains("name"));
}

#[test]
fn a_slot_the_main_filled_shows_the_swapped_in_mains_content() {
    // Docs silent on slot content across a swap; pinned: a Chip the Panel main put in its card's
    // slot doesn't carry onto the swapped-in card, which shows its own default content.
    let mut s = Session::new();
    let card = |s: &mut Session, x: f64, name: &str| {
        let f = idv(&ex(s, "frame.create", json!({"x": x, "y": 0, "width": 100, "height": 60, "name": name})));
        let content = idv(&ex(s, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 60, "parent": f, "name": "Content"})));
        ex(s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 40, "height": 20, "parent": content, "props": {"name": format!("{name} default")}}));
        let c = idv(&ex(s, "component.create", json!({"ids": [f]})));
        ex(s, "component.makeSlot", json!({"id": content}));
        c
    };
    let (a, b) = (card(&mut s, 0.0, "A"), card(&mut s, 200.0, "B"));
    let chip = icon(&mut s, 400.0, "Chip", "Dot");
    let f = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 400, "width": 200, "height": 100, "name": "Panel"})));
    let nested = idv(&ex(&mut s, "instance.create", json!({"component": a, "x": 0, "y": 0, "parent": f})));
    let panel = idv(&ex(&mut s, "component.create", json!({"ids": [f]})));
    ex(&mut s, "instance.slotInsert", json!({"id": nested, "slot": "Content", "component": chip, "replace": true}));
    ex(&mut s, "component.addProperty", json!({"id": panel, "name": "Card", "type": "instanceSwap", "default": a, "layer": nested}));
    let i = idv(&ex(&mut s, "instance.create", json!({"component": panel, "x": 0, "y": 700})));
    ex(&mut s, "instance.setProperties", json!({"ids": [i], "properties": {"Card": b}}));
    healthy(&s);
    let content = kids(&s, copy_of(&s, i, nested))[0];
    let names: Vec<String> = kids(&s, content).into_iter().map(|k| node(&s, k).name.clone()).collect();
    assert_eq!(names, ["B default"]);
    assert!(!node(&s, content).overrides.contains(SLOT));
}
