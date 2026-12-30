//! Select matching layers (`select.matching`): the layer at the same place in each top-level frame
//! of the section, by ancestor names, depth and order among same-named siblings.

use serde_json::{Value, json};

use crate::Session;
use crate::params::id_of;
use figcraft_doc::NodeId;

fn ex(s: &mut Session, c: &str, p: Value) -> Value {
    s.execute(c, &p).unwrap_or_else(|e| panic!("{c}: {e}"))
}

fn make(s: &mut Session, c: &str, parent: Option<NodeId>, name: &str) -> NodeId {
    let mut p = json!({"x": 0, "y": 0, "width": 40, "height": 40, "name": name, "props": {"name": name}});
    if let Some(parent) = parent {
        p["parent"] = json!(parent);
    }
    id_of(&ex(s, c, p)["id"]).unwrap()
}

/// A screen named `name` in `section`: a Header frame with `icons` Icon rectangles and a Footer
/// frame with one. Returns the screen, its Header icons and its Footer icon.
fn screen(s: &mut Session, section: NodeId, name: &str, icons: usize) -> (NodeId, Vec<NodeId>, NodeId) {
    let screen = make(s, "frame.create", Some(section), name);
    let header = make(s, "frame.create", Some(screen), "Header");
    let icons = (0..icons).map(|_| make(s, "shape.rectangle", Some(header), "Icon")).collect();
    let footer = make(s, "frame.create", Some(screen), "Footer");
    (screen, icons, make(s, "shape.rectangle", Some(footer), "Icon"))
}

fn section(s: &mut Session, x: f64) -> NodeId {
    id_of(&ex(s, "node.create", json!({"type": "section", "x": x, "y": 0, "width": 2000, "height": 2000}))["id"]).unwrap()
}

fn matching(s: &mut Session, from: NodeId) -> Vec<NodeId> {
    ex(s, "select.set", json!({"ids": [from]}));
    ex(s, "select.matching", json!({}));
    s.selection()
}

#[test]
fn the_icon_at_the_same_place_in_each_screen_of_the_section_only() {
    let mut s = Session::new();
    let (one, other) = (section(&mut s, 0.0), section(&mut s, 5000.0));
    let (home, home_icons, home_footer) = screen(&mut s, one, "Home", 3);
    let (_, settings_icons, _) = screen(&mut s, one, "Settings", 2);
    let (_, short_icons, _) = screen(&mut s, one, "Profile", 1);
    let (_, far_icons, _) = screen(&mut s, other, "Home", 2);
    assert_eq!(s.doc().unwrap().node(home).unwrap().parent, Some(one), "the screens sit in their section");

    // The second Header icon: each screen's second, whatever the screen is called; not the Footer's,
    // not a screen with one Header icon, and nothing in the other section.
    assert_eq!(matching(&mut s, home_icons[1]), [home_icons[1], settings_icons[0]]);
    // The first is paired by its order among the Icons too.
    assert_eq!(matching(&mut s, settings_icons[1]), [home_icons[2], settings_icons[1], short_icons[0]]);
    // The other section's icon matches within its own section only.
    assert_eq!(matching(&mut s, far_icons[1]), [far_icons[1]]);
    // A Footer icon: the Footers' icons.
    assert!(matching(&mut s, home_footer).len() == 3 && !s.selection().contains(&home_icons[0]));
}

#[test]
fn matching_counts_forward_in_a_vertical_header() {
    let mut s = Session::new();
    let sec = section(&mut s, 0.0);
    let (_, home, _) = screen(&mut s, sec, "Home", 2);
    let (_, settings, _) = screen(&mut s, sec, "Settings", 2);
    let header = s.doc().unwrap().get(settings[0]).unwrap().parent.unwrap();
    ex(&mut s, "node.set", json!({"id": header, "props": {"layout": "vertical"}}));

    assert_eq!(matching(&mut s, home[1]), [home[1], settings[0]]);
    assert_eq!(matching(&mut s, settings[1]), [home[0], settings[1]]);
}

#[test]
fn matching_skips_a_nested_section_beside_the_screen() {
    let mut s = Session::new();
    let outer = section(&mut s, 0.0);
    let (_, icons, _) = screen(&mut s, outer, "Home", 1);
    let inner = id_of(&ex(&mut s, "node.create", json!({"type": "section", "parent": outer}))["id"]).unwrap();
    let header = make(&mut s, "frame.create", Some(inner), "Header");
    let nested = make(&mut s, "shape.rectangle", Some(header), "Icon");
    assert_eq!(s.doc().unwrap().node(inner).unwrap().parent, Some(outer), "the inner section sits in the outer one");

    assert_eq!(matching(&mut s, icons[0]), [icons[0]]);
    assert!(!s.selection().contains(&nested));
}

#[test]
fn an_extra_ancestor_or_another_type_is_no_match() {
    let mut s = Session::new();
    let sec = section(&mut s, 0.0);
    let (_, icons, _) = screen(&mut s, sec, "A", 1);
    // Header › Group › Icon sits deeper; an ellipse Icon is another type.
    let b = make(&mut s, "frame.create", Some(sec), "B");
    let header = make(&mut s, "frame.create", Some(b), "Header");
    let group = make(&mut s, "frame.create", Some(header), "Group");
    make(&mut s, "shape.rectangle", Some(group), "Icon");
    let c = make(&mut s, "frame.create", Some(sec), "C");
    let header = make(&mut s, "frame.create", Some(c), "Header");
    make(&mut s, "shape.ellipse", Some(header), "Icon");
    assert_eq!(matching(&mut s, icons[0]), [icons[0]]);
}
