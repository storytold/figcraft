//! Where Paste puts layers copied from one frame into another, and Paste to replace with SVG from
//! another app (#2967).

use serde_json::{Value, json};

use crate::Session;
use crate::params::id_of;
use figcraft_doc::NodeId;

fn id(v: &Value) -> NodeId {
    id_of(&v["id"]).unwrap()
}

fn frame(s: &mut Session, x: f64, size: f64) -> NodeId {
    id(&s.execute("frame.create", &json!({"x": x, "y": 0, "width": size, "height": size})).unwrap())
}

/// A 30 × 30 icon at (20, 30) in a frame at the origin, copied; then `size` frame at x 1000 selected.
fn copy_icon_then_select_frame(s: &mut Session, size: f64) -> NodeId {
    let a = frame(s, 0.0, 200.0);
    let icon = id(&s.execute("shape.rectangle", &json!({"x": 20, "y": 30, "width": 30, "height": 30, "parent": a})).unwrap());
    s.execute("edit.copy", &json!({"ids": [icon]})).unwrap();
    let b = frame(s, 1000.0, size);
    s.set_selection(vec![b]);
    b
}

fn pasted_box(s: &mut Session) -> figcraft_geom::Rect {
    let r = s.execute("edit.paste", &json!({})).unwrap();
    s.doc().unwrap().world_bounds(id_of(&r["ids"][0]).unwrap()).unwrap()
}

#[test]
fn a_copy_from_a_frame_pastes_at_the_same_place_in_another() {
    let mut s = Session::new();
    copy_icon_then_select_frame(&mut s, 200.0);
    let b = pasted_box(&mut s);
    assert_eq!((b.x0, b.y0), (1020.0, 30.0));
}

#[test]
fn a_copy_that_would_stick_out_of_a_smaller_frame_pastes_in_its_middle() {
    let mut s = Session::new();
    let f = copy_icon_then_select_frame(&mut s, 40.0);
    let b = pasted_box(&mut s);
    let fb = s.doc().unwrap().world_bounds(f).unwrap();
    assert_eq!(b.center(), fb.center());
}

#[test]
fn svg_from_another_app_replaces_the_selection_and_our_copy_stays() {
    let mut s = Session::new();
    let page = s.page().unwrap();
    let kept = id(&s.execute("shape.ellipse", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap());
    s.execute("edit.copy", &json!({"ids": [kept]})).unwrap();
    let old = id(&s.execute("shape.rectangle", &json!({"x": 300, "y": 200, "width": 40, "height": 40})).unwrap());
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24"><path d="M0 0H24V24Z" fill="#f00"/></svg>"##;
    let r = s.execute("edit.pasteReplace", &json!({"ids": [old], "svg": svg})).unwrap();
    let new = id_of(&r["ids"][0]).unwrap();
    let doc = s.doc().unwrap();
    assert!(doc.node(old).is_none(), "the replaced layer is gone");
    let b = doc.world_bounds(new).unwrap();
    assert_eq!((b.x0, b.y0, doc.node(new).unwrap().parent), (300.0, 200.0, Some(page)), "the SVG takes its place");
    assert!(!doc.node(new).unwrap().children.is_empty(), "with the SVG's drawing");
    assert_eq!(s.clipboard.nodes[0].0, kept, "our own copy is still on the clipboard");
}
