//! Images on mind map nodes (`board.mindMapImage`, `board.mindMapRemoveImage`): the picture sits
//! above the node's text, the node's box takes its room, and the map lays itself out around it in
//! every layout; it saves, syncs, undoes as one step and comes off again.

use std::io::Cursor;

use base64::Engine as _;
use figcraft_doc::{Document, NodeId};
use figcraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;
use crate::board::{MIND_IMAGE_MAX, mind_image_of, text_of};
use crate::board_mindmap_tests::{bx, map};
use crate::board_tests::{board, id};
use crate::collab_live_tests::Room;

/// A `w` × `h` PNG, base64 as the command takes it.
fn png(w: u32, h: u32) -> String {
    let img = image::RgbaImage::from_pixel(w, h, image::Rgba([40, 120, 200, 255]));
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    base64::engine::general_purpose::STANDARD.encode(out.into_inner())
}

fn picture(s: &mut Session, node: NodeId, w: u32, h: u32) -> Value {
    s.execute("board.mindMapImage", &json!({"id": node, "data": png(w, h)})).unwrap()
}

fn add_child(s: &mut Session, node: NodeId) -> NodeId {
    id(&s.execute("board.mindMapAdd", &json!({"id": node})).unwrap(), "id")
}

fn overlap(a: Rect, b: Rect) -> bool {
    a.x0 < b.x1 && b.x0 < a.x1 && a.y0 < b.y1 && b.y0 < a.y1
}

/// No two nodes of `nodes` overlap.
fn apart(s: &Session, nodes: &[NodeId]) -> bool {
    nodes.iter().enumerate().all(|(i, a)| nodes.iter().skip(i + 1).all(|b| !overlap(bx(s, *a), bx(s, *b))))
}

/// The picture of `node` stands above its text, inside the node's box.
fn above_its_text(doc: &Document, node: NodeId) -> bool {
    let (Some(pic), Some(text)) = (mind_image_of(doc, node), text_of(doc, node)) else { return false };
    let (p, t, n) = (doc.world_bounds(pic).unwrap(), doc.world_bounds(text).unwrap(), doc.world_bounds(node).unwrap());
    p.y1 <= t.y0 && n.contains(p.center()) && n.contains(t.center()) && p.x0 >= n.x0 - 1e-6 && p.x1 <= n.x1 + 1e-6
}

#[test]
fn a_picture_sits_above_its_text_and_the_node_grows_to_hold_it() {
    let mut s = board();
    let (_, kids, _) = map(&mut s);
    let was = bx(&s, kids[1]);
    let depth = s.undo_depth().0;
    let out = picture(&mut s, kids[1], 400, 200);
    assert_eq!(s.undo_depth().0, depth + 1, "one undo step");
    let doc = s.doc().unwrap();
    assert!(above_its_text(doc, kids[1]));
    let pic = bx(&s, id(&out, "image"));
    assert!(pic.width() <= MIND_IMAGE_MAX + 1e-6 && pic.width() > pic.height(), "fitted, its shape kept: {pic:?}");
    let now = bx(&s, kids[1]);
    assert!(now.height() > was.height() + pic.height() - 1e-6 && now.width() >= pic.width(), "{was:?} → {now:?}");
    // Another picture takes the place of the first.
    picture(&mut s, kids[1], 20, 60);
    let doc = s.doc().unwrap();
    assert_eq!(doc.node(kids[1]).unwrap().children.len(), 2, "one picture and the text");
    assert!(bx(&s, mind_image_of(doc, kids[1]).unwrap()).height() > bx(&s, mind_image_of(doc, kids[1]).unwrap()).width());
    // Undo takes back each picture, and the node is its text alone again.
    s.execute("edit.undo", &json!({})).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(mind_image_of(s.doc().unwrap(), kids[1]), None);
    assert_eq!(bx(&s, kids[1]).size(), was.size());
}

#[test]
fn a_node_with_a_picture_lays_out_in_every_layout() {
    for layout in ["right", "left", "both", "down"] {
        let mut s = board();
        let (root, kids, _) = map(&mut s);
        let grandchild = add_child(&mut s, kids[1]);
        s.execute("board.mindMapLayout", &json!({"id": root, "layout": layout})).unwrap();
        picture(&mut s, kids[1], 300, 300);
        picture(&mut s, root, 120, 80);
        let doc = s.doc().unwrap();
        assert!(above_its_text(doc, kids[1]) && above_its_text(doc, root), "{layout}");
        let all = [root, kids[0], kids[1], kids[2], grandchild];
        assert!(apart(&s, &all), "{layout}: no node overlaps another: {:?}", all.map(|n| bx(&s, n)));
        // Every child stays clear of its parent on its side, the picture's room included.
        let (r, k, g) = (bx(&s, root), bx(&s, kids[1]), bx(&s, grandchild));
        let clear = |parent: Rect, child: Rect| match layout {
            "right" => child.x0 > parent.x1,
            "left" => child.x1 < parent.x0,
            "down" => child.y0 > parent.y1,
            _ => child.x0 > parent.x1 || child.x1 < parent.x0,
        };
        assert!(clear(r, k) && clear(k, g), "{layout}: {r:?} {k:?} {g:?}");
        // The node with the picture is centred on its own child, as any node is on its children.
        if layout == "down" {
            assert!((k.center().x - g.center().x).abs() < 1e-6, "{layout}");
        } else {
            assert!((k.center().y - g.center().y).abs() < 1e-6, "{layout}");
        }
    }
}

#[test]
fn a_removed_picture_puts_the_map_back() {
    let mut s = board();
    let (root, kids, _) = map(&mut s);
    let before: Vec<Rect> = [root, kids[0], kids[1], kids[2]].iter().map(|n| bx(&s, *n)).collect();
    picture(&mut s, kids[0], 200, 200);
    assert!(bx(&s, kids[1]).y0 > before[2].y0 || bx(&s, kids[0]).y0 < before[1].y0, "the map made room");
    // The taller node keeps its place among its siblings.
    let (a, b, c) = (bx(&s, kids[0]), bx(&s, kids[1]), bx(&s, kids[2]));
    assert!(a.y1 < b.y0 && b.y1 < c.y0, "in order, apart: {a:?} {b:?} {c:?}");
    s.execute("select.set", &json!({"ids": [kids[0]]})).unwrap();
    let depth = s.undo_depth().0;
    let out = s.execute("board.mindMapRemoveImage", &json!({})).unwrap();
    assert_eq!((id(&out, "id"), s.undo_depth().0), (kids[0], depth + 1));
    let after: Vec<Rect> = [root, kids[0], kids[1], kids[2]].iter().map(|n| bx(&s, *n)).collect();
    assert_eq!(after, before);
    assert!(s.execute("board.mindMapRemoveImage", &json!({"id": kids[0]})).is_err(), "nothing left to remove");
}

#[test]
fn a_picture_saves_and_reaches_everyone_in_a_live_session() {
    let mut s = board();
    let (_, kids, _) = map(&mut s);
    let hash = picture(&mut s, kids[2], 64, 32)["hash"].as_str().unwrap().to_string();
    let bytes = figcraft_format::save_bytes(s.doc().unwrap(), None).unwrap();
    let (back, _) = figcraft_format::load_bytes(&bytes).unwrap();
    let pic = mind_image_of(&back, kids[2]).expect("the picture is saved");
    assert!(back.images.contains_key(&hash) && back.node(pic).is_some_and(|n| !n.fills.is_empty()));
    // A picture already in the file goes on another node by its hash, in a live session.
    let mut room = Room::new(s.doc().unwrap().clone(), 2, 21);
    room.s(0).execute("board.mindMapImage", &json!({"id": kids[0], "image": hash})).unwrap();
    room.settle();
    room.check();
    let doc = room.server.document();
    assert!(mind_image_of(doc, kids[0]).is_some() && doc.images.contains_key(&hash));
}

#[test]
fn a_new_picture_added_in_a_live_session_reaches_the_others_with_its_bytes() {
    let mut s = board();
    let (root, kids, _) = map(&mut s);
    let mut room = Room::new(s.doc().unwrap().clone(), 2, 22);
    // Bytes nobody has yet, sent after everyone joined.
    let out = room.s(0).execute("board.mindMapImage", &json!({"id": kids[1], "data": png(90, 45)})).unwrap();
    let hash = out["hash"].as_str().unwrap().to_string();
    room.settle();
    room.check();
    let sent = room.s(0).doc().unwrap().images.get(&hash).and_then(|d| d.bytes()).expect("the sender holds the bytes");
    for doc in [room.server.document().clone(), room.s(1).doc().unwrap().clone()] {
        let pic = mind_image_of(&doc, kids[1]).expect("the picture's layer arrived");
        assert_eq!(doc.images.get(&hash).and_then(|d| d.bytes()), Some(sent.clone()), "the image's bytes arrived");
        assert!(doc.node(pic).is_some_and(|n| !n.fills.is_empty()));
    }
    // The other person sees the same layout, the node taller and its siblings clear of it.
    let other = room.s(1);
    let (a, b, c) = (bx(other, kids[0]), bx(other, kids[1]), bx(other, kids[2]));
    assert!(b.height() > 45.0 && a.y1 < b.y0 && b.y1 < c.y0, "{a:?} {b:?} {c:?}");
    assert!(above_its_text(other.doc().unwrap(), kids[1]) && b.x0 > bx(other, root).x1);
}

#[test]
fn a_layer_put_in_a_node_is_never_taken_for_its_picture() {
    let mut s = board();
    let (_, kids, _) = map(&mut s);
    // Another layer moved into the node's frame, an image-filled rectangle at that.
    let other = id(&s.execute("shape.rectangle", &json!({"x": 900, "y": 900, "width": 50, "height": 30})).unwrap(), "id");
    s.execute("image.place", &json!({"data": png(10, 10), "target": other})).unwrap();
    s.execute("node.reparent", &json!({"ids": [other], "parent": kids[1], "index": 0})).unwrap();
    let kept = |s: &Session| s.doc().unwrap().node(other).map(|n| (n.fills.clone(), n.width, n.height, n.parent));
    let was = kept(&s);
    assert!(was.is_some());
    assert_eq!(mind_image_of(s.doc().unwrap(), kids[1]), None, "not the node's picture");
    assert!(s.execute("board.mindMapRemoveImage", &json!({"id": kids[1]})).is_err(), "nothing to remove");
    // Adding, replacing and removing the picture leave the other layer as it was.
    let first = id(&picture(&mut s, kids[1], 300, 100), "image");
    assert_ne!(first, other);
    assert_eq!(kept(&s), was);
    assert_eq!(id(&picture(&mut s, kids[1], 40, 80), "image"), first, "the picture is replaced in place");
    assert_eq!(kept(&s), was);
    let out = s.execute("board.mindMapRemoveImage", &json!({"id": kids[1]})).unwrap();
    assert_eq!(id(&out, "removed"), first);
    assert_eq!(kept(&s), was, "the other layer is still there");
    assert_eq!(mind_image_of(s.doc().unwrap(), kids[1]), None);
}

#[test]
fn a_picture_needs_a_mind_map_node_and_a_readable_image() {
    let mut s = board();
    let (_, _, lines) = map(&mut s);
    let sticky = id(&s.execute("board.sticky", &json!({"x": 900, "y": 0})).unwrap(), "id");
    let good = png(8, 8);
    for p in [json!({"id": sticky, "data": good}), json!({"id": lines[0], "data": good})] {
        assert!(s.execute("board.mindMapImage", &p).is_err(), "{p}");
    }
    let (root, ..) = map(&mut s);
    let damaged = base64::engine::general_purpose::STANDARD.encode(b"\x89PNG not really");
    for p in [json!({"id": root}), json!({"id": root, "data": damaged}), json!({"id": root, "image": "nope"})] {
        assert!(s.execute("board.mindMapImage", &p).is_err(), "{p}");
    }
    assert_eq!(mind_image_of(s.doc().unwrap(), root), None);
    let mut d = Session::new();
    d.execute("file.new", &json!({})).unwrap();
    assert!(matches!(d.execute("board.mindMapImage", &json!({"data": good})), Err(crate::EngineError::Disabled(..))), "board files only");
}
