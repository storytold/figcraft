//! An instance scaled with the Scale tool keeps its scale when it switches to another variant (or
//! is swapped to another main): the new main's layers show at the instance's scale, not the
//! main's, inside its scaled box.

use figcraft_doc::NodeId;
use serde_json::json;

use crate::Session;
use crate::params::id_of;

fn ex(s: &mut Session, cmd: &str, p: serde_json::Value) -> serde_json::Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

/// Two 24 × 24 icon variants, `name=menu` (a 20 × 2 bar at 2, 4) and `name=cards` (a 16 × 16
/// circle at 4, 4), and an instance of the first scaled to 0.75 (18 × 18).
fn scaled_icon() -> (Session, NodeId, Vec<NodeId>) {
    let mut s = Session::new();
    let mut variants = Vec::new();
    for (i, name) in ["menu", "cards"].iter().enumerate() {
        let f = id_of(&ex(&mut s, "frame.create", json!({"x": i as f64 * 44.0, "y": 0, "width": 24, "height": 24}))["id"]).unwrap();
        if i == 0 {
            ex(&mut s, "shape.rectangle", json!({"parent": f, "x": 2, "y": 4, "width": 20, "height": 2}));
        } else {
            ex(&mut s, "shape.ellipse", json!({"parent": f, "x": 4, "y": 4, "width": 16, "height": 16}));
        }
        ex(&mut s, "node.set", json!({"ids": [f], "props": {"name": format!("name={name}")}}));
        variants.push(id_of(&ex(&mut s, "component.create", json!({"ids": [f]}))["id"]).unwrap());
    }
    ex(&mut s, "component.combineVariants", json!({"ids": variants}));
    let i = id_of(&ex(&mut s, "instance.create", json!({"component": variants[0], "x": 200, "y": 0}))["id"]).unwrap();
    ex(&mut s, "transform.scale", json!({"ids": [i], "factor": 0.75}));
    (s, i, variants)
}

/// An instance's width, height and scale.
type Root = (f64, f64, f64);
/// A layer's width and height and its place (x, y) in its instance.
type Layer = (f64, f64, f64, f64);

/// The instance's size and scale, and its one layer's size and place in it.
fn shape(s: &Session, i: NodeId) -> (Root, Layer) {
    let d = s.doc().unwrap();
    let n = d.node(i).unwrap();
    let c = d.node(n.children[0]).unwrap();
    let t = c.transform.as_coeffs();
    ((n.width, n.height, n.scale_factor), (c.width, c.height, t[4], t[5]))
}

fn close(a: Layer, b: Layer) -> bool {
    [a.0 - b.0, a.1 - b.1, a.2 - b.2, a.3 - b.3].iter().all(|d| d.abs() < 1e-9)
}

#[test]
fn a_scaled_instance_keeps_its_scale_in_another_variant() {
    let (mut s, i, _) = scaled_icon();
    let (root, bar) = shape(&s, i);
    assert_eq!(root, (18.0, 18.0, 0.75));
    assert!(close(bar, (15.0, 1.5, 1.5, 3.0)), "{bar:?}");
    ex(&mut s, "instance.setProperties", json!({"ids": [i], "properties": {"name": "cards"}}));
    let (root, circle) = shape(&s, i);
    assert_eq!((root.0, root.1), (18.0, 18.0), "the box keeps its size");
    assert!((root.2 - 0.75).abs() < 1e-12, "and its scale: {}", root.2);
    assert!(close(circle, (12.0, 12.0, 3.0, 3.0)), "the other variant's layer at the instance's scale: {circle:?}");
    // Back again: the first variant's layer at the same scale, as it was.
    ex(&mut s, "instance.setProperties", json!({"ids": [i], "properties": {"name": "menu"}}));
    assert!(close(shape(&s, i).1, (15.0, 1.5, 1.5, 3.0)), "{:?}", shape(&s, i).1);
    // One undo step each.
    s.undo().unwrap();
    assert!(close(shape(&s, i).1, (12.0, 12.0, 3.0, 3.0)), "undo goes back to the circle");
}

#[test]
fn a_scaled_instance_swapped_to_another_main_keeps_its_scale() {
    let (mut s, i, variants) = scaled_icon();
    ex(&mut s, "instance.swap", json!({"ids": [i], "component": variants[1]}));
    let (root, circle) = shape(&s, i);
    assert!((root.2 - 0.75).abs() < 1e-12);
    assert!(close(circle, (12.0, 12.0, 3.0, 3.0)), "{circle:?}");
}

#[test]
fn a_scaled_instance_of_a_library_set_keeps_its_scale_in_another_variant() {
    let (mut kit, _, kit_variants) = scaled_icon();
    ex(&mut kit, "library.publish", json!({}));
    let dir = std::env::temp_dir().join(format!("figcraft-variant-scale-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("icons.figcraft");
    ex(&mut kit, "file.saveAs", json!({"path": path}));
    let mut s = Session::new();
    let lib = ex(&mut s, "library.add", json!({"path": path}))["id"].clone();
    let i = id_of(&ex(&mut s, "library.place", json!({"library": lib, "component": kit_variants[0], "x": 0, "y": 0}))["id"]).unwrap();
    ex(&mut s, "transform.scale", json!({"ids": [i], "factor": 0.75}));
    assert!(close(shape(&s, i).1, (15.0, 1.5, 1.5, 3.0)), "{:?}", shape(&s, i).1);
    ex(&mut s, "instance.setProperties", json!({"ids": [i], "properties": {"name": "cards"}}));
    let _ = std::fs::remove_dir_all(&dir);
    let (root, circle) = shape(&s, i);
    assert!((root.2 - 0.75).abs() < 1e-12, "{}", root.2);
    assert!(close(circle, (12.0, 12.0, 3.0, 3.0)), "the library variant's layer at the instance's scale: {circle:?}");
}

#[test]
fn an_instance_scaled_without_a_scale_factor_keeps_its_scale_in_another_variant() {
    let (mut s, i, _) = scaled_icon();
    s.doc_mut().unwrap().node_mut(i).unwrap().scale_factor = 1.0;
    ex(&mut s, "instance.setProperties", json!({"ids": [i], "properties": {"name": "cards"}}));
    let (root, circle) = shape(&s, i);
    assert_eq!(root, (18.0, 18.0, 1.0), "the box keeps its size and its factor");
    assert!(close(circle, (12.0, 12.0, 3.0, 3.0)), "the other variant's layer at the scale its layers showed: {circle:?}");
}

#[test]
fn a_resized_instance_whose_layers_kept_their_size_shows_the_other_variant_unscaled() {
    let (mut s, i, _) = scaled_icon();
    ex(&mut s, "transform.scale", json!({"ids": [i], "factor": 4.0 / 3.0}));
    s.doc_mut().unwrap().node_mut(i).unwrap().scale_factor = 1.0;
    ex(&mut s, "node.set", json!({"ids": [i], "props": {"width": 18, "height": 18}}));
    ex(&mut s, "instance.setProperties", json!({"ids": [i], "properties": {"name": "cards"}}));
    assert!(close(shape(&s, i).1, (16.0, 16.0, 4.0, 4.0)), "{:?}", shape(&s, i).1);
}

/// The scaled instance's layers after its main's bar is resized to 16 wide and a second bar is
/// added at 2, 10, in the library (with or without its scale factor kept) or in its own file.
fn after_main_edit(library: bool, factor_kept: bool) -> Vec<Layer> {
    let (mut kit, local, kit_variants) = scaled_icon();
    let dir = std::env::temp_dir().join(format!("figcraft-variant-scale-update-{}-{library}-{factor_kept}", std::process::id()));
    let (mut s, i) = if library {
        ex(&mut kit, "library.publish", json!({}));
        std::fs::create_dir_all(&dir).unwrap();
        ex(&mut kit, "file.saveAs", json!({"path": dir.join("icons.figcraft")}));
        let mut s = Session::new();
        let lib = ex(&mut s, "library.add", json!({"path": dir.join("icons.figcraft")}))["id"].clone();
        let i = id_of(&ex(&mut s, "library.place", json!({"library": lib, "component": kit_variants[0], "x": 0, "y": 0}))["id"]).unwrap();
        ex(&mut s, "transform.scale", json!({"ids": [i], "factor": 0.75}));
        (s, i)
    } else {
        let mut empty = Session::new();
        std::mem::swap(&mut kit, &mut empty);
        (empty, local)
    };
    if !factor_kept {
        s.doc_mut().unwrap().node_mut(i).unwrap().scale_factor = 1.0;
    }
    let edit = |t: &mut Session| {
        let bar = t.doc().unwrap().node(kit_variants[0]).unwrap().children[0];
        ex(t, "node.set", json!({"ids": [bar], "props": {"width": 16}}));
        ex(t, "shape.rectangle", json!({"parent": kit_variants[0], "x": 2, "y": 10, "width": 20, "height": 2}));
    };
    if library {
        edit(&mut kit);
        ex(&mut kit, "library.publish", json!({}));
        ex(&mut kit, "file.save", json!({}));
        ex(&mut s, "library.acceptUpdates", json!({}));
        let _ = std::fs::remove_dir_all(&dir);
    } else {
        edit(&mut s);
    }
    let d = s.doc().unwrap();
    let n = d.node(i).unwrap();
    assert_eq!((n.width, n.height), (18.0, 18.0));
    assert!((n.scale_factor - if factor_kept { 0.75 } else { 1.0 }).abs() < 1e-12, "the factor stays: {}", n.scale_factor);
    n.children
        .iter()
        .filter_map(|c| d.node(*c))
        .map(|c| {
            let t = c.transform.as_coeffs();
            (c.width, c.height, t[4], t[5])
        })
        .collect()
}

#[test]
fn a_scaled_instance_follows_its_main_at_its_scale() {
    for (library, factor_kept) in [(true, true), (true, false), (false, true), (false, false)] {
        let layers = after_main_edit(library, factor_kept);
        assert_eq!(layers.len(), 2, "library {library}, factor kept {factor_kept}");
        assert!(
            close(layers[0], (12.0, 1.5, 1.5, 3.0)),
            "the resized bar at the instance's scale (library {library}, factor kept {factor_kept}): {:?}",
            layers[0]
        );
        assert!(
            close(layers[1], (15.0, 1.5, 1.5, 7.5)),
            "the new bar at the instance's scale (library {library}, factor kept {factor_kept}): {:?}",
            layers[1]
        );
    }
}
