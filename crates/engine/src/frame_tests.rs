//! Frame presets: placement beside existing frames, orientation swaps and sizes shared with the
//! prototype devices.

use serde_json::json;

use crate::Session;
use crate::params::id_of;

#[test]
fn presets_land_beside_existing_frames_and_swap_orientation() {
    let mut s = Session::new();
    let a = id_of(&s.execute("frame.create", &json!({"preset": "iPhone 16"})).unwrap()["id"]).unwrap();
    let ba = s.doc().unwrap().world_bounds(a).unwrap();
    assert_eq!((ba.width(), ba.height()), (393.0, 852.0));
    let view = s.ds().unwrap().view.clone();
    assert!((ba.center().x - view.cx).abs() <= 1.0 && (ba.center().y - view.cy).abs() <= 1.0, "first one in the view");
    let b = id_of(&s.execute("frame.create", &json!({"preset": "desktop"})).unwrap()["id"]).unwrap();
    let bb = s.doc().unwrap().world_bounds(b).unwrap();
    assert_eq!((bb.x0, bb.y0), (ba.x1 + 100.0, ba.y0), "to the right, top aligned");
    assert_eq!(s.doc().unwrap().node(b).unwrap().name, "Desktop");
    // Explicit positions still win.
    let c = id_of(&s.execute("frame.create", &json!({"preset": "A4", "x": 5, "y": 6})).unwrap()["id"]).unwrap();
    assert_eq!(s.doc().unwrap().world_bounds(c).unwrap().x0, 5.0);
    assert!(s.execute("frame.create", &json!({"preset": "Nope"})).is_err());
    // Swap orientation, one undo step.
    s.execute("frame.swapOrientation", &json!({"ids": [a]})).unwrap();
    let n = s.doc().unwrap().node(a).unwrap().clone();
    assert_eq!((n.width, n.height), (852.0, 393.0));
    s.undo().unwrap();
    assert_eq!(s.doc().unwrap().node(a).unwrap().width, 393.0);
}

fn frame(s: &mut Session, x: f64, y: f64) -> figcraft_doc::NodeId {
    id_of(&s.execute("frame.create", &json!({"x": x, "y": y, "width": 200, "height": 100})).unwrap()["id"]).unwrap()
}

fn left(s: &Session, id: figcraft_doc::NodeId) -> f64 {
    s.doc().unwrap().world_bounds(id).unwrap().x0
}

/// The frame "+": a copy at the frame's spacing, its neighbours on the right pushed by the copy's
/// width plus that gap, the rest left alone, as one undo step.
#[test]
fn add_beside_copies_at_the_spacing_and_pushes_the_row() {
    let mut s = Session::new();
    let a = frame(&mut s, 0.0, 0.0);
    let b = frame(&mut s, 240.0, 0.0);
    let c = frame(&mut s, 480.0, 50.0);
    let below = frame(&mut s, 240.0, 500.0);
    let rev = s.ds().unwrap().history.undo.len();
    let copy = id_of(&s.execute("frame.addBeside", &json!({"id": a})).unwrap()["id"]).unwrap();
    assert_eq!(left(&s, copy), left(&s, a) + 200.0 + 40.0, "the copy sits at the 40 gap to its neighbour");
    assert_eq!(s.selection(), vec![copy]);
    assert!(s.doc().unwrap().node(copy).unwrap().children.is_empty());
    assert_eq!((left(&s, b), left(&s, c)), (480.0, 720.0), "the row moves by the copy's width plus the gap");
    assert_eq!(left(&s, below), 240.0, "a layer outside the row stays");
    assert_eq!(s.ds().unwrap().history.undo.len(), rev + 1, "one undo step");
    s.undo().unwrap();
    assert!(!s.doc().unwrap().contains(copy));
    assert_eq!((left(&s, b), left(&s, c)), (240.0, 480.0));
}

/// With Alt (`empty`): an empty frame of the same size; a frame alone takes the default 100 gap,
/// one with only a left neighbour takes that gap.
#[test]
fn add_beside_empty_makes_a_frame_of_the_same_size() {
    let mut s = Session::new();
    let a = frame(&mut s, 0.0, 0.0);
    s.execute("shape.rectangle", &json!({"x": 10, "y": 10, "width": 20, "height": 20, "parent": a})).unwrap();
    let made = id_of(&s.execute("frame.addBeside", &json!({"id": a, "empty": true})).unwrap()["id"]).unwrap();
    let n = s.doc().unwrap().node(made).unwrap().clone();
    assert!(matches!(n.kind, figcraft_doc::NodeKind::Frame) && n.children.is_empty());
    assert_eq!((n.width, n.height), (200.0, 100.0));
    assert_eq!(left(&s, made), 300.0, "alone, the 100 gap");
    frame(&mut s, 0.0, 1000.0);
    let last = frame(&mut s, 260.0, 1000.0);
    let next = id_of(&s.execute("frame.addBeside", &json!({"id": last})).unwrap()["id"]).unwrap();
    assert_eq!(left(&s, next), 520.0, "only a left neighbour: its 60 gap");
}

/// Only a frame placed on the page takes a "+".
#[test]
fn add_beside_refuses_other_layers() {
    let mut s = Session::new();
    let a = frame(&mut s, 0.0, 0.0);
    let inner = id_of(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 20, "height": 20, "parent": a})).unwrap()["id"]).unwrap();
    let r = id_of(&s.execute("shape.rectangle", &json!({"x": 400, "y": 0, "width": 20, "height": 20})).unwrap()["id"]).unwrap();
    assert!(s.execute("frame.addBeside", &json!({"id": inner})).is_err());
    assert!(s.execute("frame.addBeside", &json!({"id": r})).is_err());
    assert!(s.execute("frame.addBeside", &json!({"ids": [a, r]})).is_err());
}

/// A hidden layer neither sets the spacing nor moves; a locked one in the way refuses the "+",
/// changing nothing.
#[test]
fn add_beside_leaves_hidden_and_locked_layers_alone() {
    let mut s = Session::new();
    let a = frame(&mut s, 0.0, 0.0);
    let hidden = frame(&mut s, 220.0, 0.0);
    s.execute("node.set", &json!({"ids": [hidden], "props": {"visible": false}})).unwrap();
    let copy = id_of(&s.execute("frame.addBeside", &json!({"id": a})).unwrap()["id"]).unwrap();
    assert_eq!(left(&s, copy), 300.0, "the hidden layer's 20 gap is not the spacing");
    assert_eq!(left(&s, hidden), 220.0, "the hidden layer stays");
    let locked = frame(&mut s, 1000.0, 0.0);
    s.execute("node.set", &json!({"ids": [locked], "props": {"locked": true}})).unwrap();
    let count = |s: &Session| s.doc().unwrap().node(s.ds().unwrap().page).unwrap().children.len();
    let (n, at) = (count(&s), left(&s, copy));
    assert!(s.execute("frame.addBeside", &json!({"id": a, "empty": true})).is_err());
    assert_eq!((count(&s), left(&s, copy), left(&s, locked)), (n, at, 1000.0), "refused, nothing made or moved");
}

/// With Alt beside a turned frame, the empty frame has the frame's size and turn, and doesn't
/// overlap the pushed neighbour.
#[test]
fn add_beside_empty_keeps_a_turned_frames_size_and_turn() {
    let mut s = Session::new();
    let a = frame(&mut s, 0.0, 0.0);
    s.execute("node.set", &json!({"ids": [a], "props": {"rotation": 90}})).unwrap();
    let ba = s.doc().unwrap().world_bounds(a).unwrap();
    let next = frame(&mut s, ba.x1 + 40.0, ba.y0);
    let made = id_of(&s.execute("frame.addBeside", &json!({"id": a, "empty": true})).unwrap()["id"]).unwrap();
    let doc = s.doc().unwrap();
    let (na, nm) = (doc.node(a).unwrap(), doc.node(made).unwrap());
    assert_eq!((nm.width, nm.height), (na.width, na.height), "the frame's own size");
    let (bm, bn) = (doc.world_bounds(made).unwrap(), doc.world_bounds(next).unwrap());
    assert_eq!((bm.width(), bm.height(), bm.y0), (ba.width(), ba.height(), ba.y0), "and its turn");
    assert_eq!(bm.x0 - ba.x1, 40.0);
    assert_eq!(bn.x0 - bm.x1, 40.0, "the neighbour sits the gap past it");
}

/// A layer that starts beside the frame but reaches into the new frame's place stays, so the
/// "+" is refused instead of putting a frame over it.
#[test]
fn add_beside_refuses_when_a_staying_layer_reaches_into_the_place() {
    let mut s = Session::new();
    let a = frame(&mut s, 0.0, 0.0);
    let wide = id_of(&s.execute("shape.rectangle", &json!({"x": 150, "y": 20, "width": 200, "height": 20})).unwrap()["id"]).unwrap();
    let n = s.doc().unwrap().node(s.ds().unwrap().page).unwrap().children.len();
    assert!(s.execute("frame.addBeside", &json!({"id": a})).is_err());
    assert_eq!(s.doc().unwrap().node(s.ds().unwrap().page).unwrap().children.len(), n);
    assert_eq!(left(&s, wide), 150.0);
}

/// #1691: the iPhone 17 family is there, and a preset named like a prototype device has its size.
#[test]
fn presets_keep_the_sizes_of_the_prototype_devices() {
    use crate::cmd::create::FRAME_PRESETS;
    use figcraft_doc::proto::PrototypeSettings;
    let mut s = Session::new();
    for (name, size) in
        [("iPhone 17", (402.0, 874.0)), ("iPhone 17 Pro", (402.0, 874.0)), ("iPhone 17 Pro Max", (440.0, 956.0)), ("iPhone Air", (420.0, 912.0))]
    {
        let id = id_of(&s.execute("frame.create", &json!({"preset": name})).unwrap()["id"]).unwrap();
        let n = s.doc().unwrap().node(id).unwrap();
        assert_eq!((n.name.as_str(), n.width, n.height), (name, size.0, size.1));
    }
    let shared = FRAME_PRESETS.iter().filter_map(|p| Some((p, PrototypeSettings::DEVICES.iter().find(|d| d.name == p.1)?)));
    let mut n = 0;
    for ((_, name, w, h), device) in shared {
        assert_eq!((*w, *h), (device.width, device.height), "{name}");
        n += 1;
    }
    assert!(n >= 8, "{n} presets are devices");
}

#[test]
fn add_beside_moves_a_set_as_one_and_pushes_only_the_chosen_side() {
    for (side, dx, dy) in [("left", -480.0, 0.0), ("right", 480.0, 0.0), ("above", 0.0, -140.0), ("below", 0.0, 140.0)] {
        let mut s = Session::new();
        let a = frame(&mut s, 0.0, 0.0);
        let b = frame(&mut s, 240.0, 0.0);
        let x = if dx < 0.0 { -240.0 } else { dx };
        let other = frame(&mut s, x, dy);
        let pos = |s: &Session, id| s.doc().unwrap().world_bounds(id).unwrap().origin();
        let result = s.execute("frame.addBeside", &json!({"ids":[a,b],"side":side})).unwrap();
        let copies = s.selection();
        assert_eq!(json!(copies), result["ids"]);
        assert_eq!(copies.len(), 2);
        assert!(copies.iter().all(|id| *id != a && *id != b));
        assert_eq!(pos(&s, copies[0]), figcraft_geom::Point::new(dx, dy));
        assert_eq!(pos(&s, copies[1]), figcraft_geom::Point::new(240.0 + dx, dy));
        assert_eq!(pos(&s, other), figcraft_geom::Point::new(x + dx, dy + dy));
        s.undo().unwrap();
        assert!(copies.iter().all(|id| !s.doc().unwrap().contains(*id)));
        assert_eq!(pos(&s, other), figcraft_geom::Point::new(x, dy));
    }
}

#[test]
fn add_beside_validates_the_side_and_obstacles_before_moving_a_column() {
    let mut s = Session::new();
    let a = frame(&mut s, 0.0, 0.0);
    let b = frame(&mut s, 0.0, 140.0);
    s.execute("node.set", &json!({"id": a, "props": {"locked":true}})).unwrap();
    let rev = s.ds().unwrap().history.undo.len();
    for side in [json!("above"), json!("diagonal"), json!([])] {
        assert!(s.execute("frame.addBeside", &json!({"id":b, "side":side})).is_err());
    }
    assert_eq!(s.ds().unwrap().history.undo.len(), rev);
    assert_eq!(s.doc().unwrap().world_bounds(a).unwrap().y0, 0.0);
}

#[test]
fn add_beside_can_make_empty_frames_for_the_whole_selection() {
    let mut s = Session::new();
    let a = frame(&mut s, 0.0, 0.0);
    let b = frame(&mut s, 240.0, 0.0);
    s.execute("shape.rectangle", &json!({"parent": a, "width": 10, "height": 10})).unwrap();
    s.execute("select.set", &json!({"ids":[a,b]})).unwrap();
    s.execute("frame.addBeside", &json!({"empty":true, "side":"above"})).unwrap();
    assert_eq!(s.selection().len(), 2);
    for id in s.selection() {
        assert!(s.doc().unwrap().get(id).unwrap().children.is_empty());
        assert_eq!(s.doc().unwrap().world_bounds(id).unwrap().y0, -200.0);
    }
}

#[test]
fn add_beside_reports_created_ids_even_off_the_active_page() {
    for empty in [true, false] {
        let mut s = Session::new();
        let original = s.ds().unwrap().page;
        let a = frame(&mut s, 0.0, 0.0);
        let b = frame(&mut s, 300.0, 0.0);
        s.execute("page.add", &json!({})).unwrap();
        let active = s.ds().unwrap().page;
        assert_ne!(original, active);
        let one = s.execute("frame.addBeside", &json!({"id":b, "empty":empty})).unwrap();
        let copy = id_of(&one["id"]).expect("the single-frame result has an id");
        let two = s.execute("frame.addBeside", &json!({"ids":[a,b], "side":"above", "empty":empty})).unwrap();
        let pair = two["ids"].as_array().unwrap();
        assert_eq!(pair.len(), 2);
        let made = [copy, id_of(&pair[0]).unwrap(), id_of(&pair[1]).unwrap()];
        for (i, id) in made.iter().enumerate() {
            assert_ne!(*id, a);
            assert_ne!(*id, b);
            assert!(!made[..i].contains(id));
            assert_eq!(s.doc().unwrap().page_of(*id), Some(original));
        }
        assert_eq!(s.ds().unwrap().page, active);
        assert!(s.selection().is_empty());
    }
}
