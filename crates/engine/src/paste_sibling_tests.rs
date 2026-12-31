//! Cmd/Ctrl+V with one layer inside a frame selected pastes next to it, in its parent (#2355).

use serde_json::{Value, json};

use crate::Session;
use crate::params::id_of;
use figcraft_doc::{NodeId, NodeKind};
use figcraft_geom::Shape as _;

fn id(v: &Value) -> NodeId {
    id_of(&v["id"]).unwrap()
}

fn sess() -> Session {
    Session::new()
}

fn rect(s: &mut Session, parent: Option<NodeId>, x: f64, y: f64) -> NodeId {
    let mut p = json!({"x": x, "y": y, "width": 40, "height": 20});
    if let Some(parent) = parent {
        p["parent"] = json!(parent);
    }
    id(&s.execute("shape.rectangle", &p).unwrap())
}

fn kids(s: &Session, parent: NodeId) -> Vec<NodeId> {
    s.doc().unwrap().node(parent).unwrap().children.clone()
}

fn parent_of(s: &Session, n: NodeId) -> Option<NodeId> {
    s.doc().unwrap().node(n).unwrap().parent
}

fn paste(s: &mut Session) -> Vec<NodeId> {
    s.execute("edit.paste", &json!({})).unwrap()["ids"].as_array().unwrap().iter().filter_map(id_of).collect()
}

#[test]
fn paste_with_a_layer_in_an_auto_layout_frame_selected_goes_right_after_it() {
    let mut s = sess();
    let a = rect(&mut s, None, 0.0, 0.0);
    let b = rect(&mut s, None, 0.0, 30.0);
    let r = s.execute("layout.add", &json!({"ids": [a, b], "direction": "vertical"})).unwrap();
    let frame = id_of(&r["ids"][0]).unwrap();
    s.execute("node.set", &json!({"id": frame, "props": {"gap": 10}})).unwrap();
    let h0 = s.doc().unwrap().node(frame).unwrap().height;
    assert_eq!(h0, 50.0);
    assert_eq!(kids(&s, frame), vec![a, b]);
    s.set_selection(vec![b]);
    s.execute("edit.copy", &json!({})).unwrap();
    let pasted = paste(&mut s);
    assert_eq!(pasted.len(), 1);
    assert_eq!(parent_of(&s, pasted[0]), Some(frame), "the copy joins the selected layer's frame");
    assert_eq!(kids(&s, frame), vec![a, b, pasted[0]], "right after the selected layer in the flow");
    assert_eq!(s.doc().unwrap().node(frame).unwrap().height, h0 + 20.0 + 10.0, "the frame grew by the copy's height plus the gap");
    assert_eq!(s.selection(), pasted);
}

#[test]
fn paste_with_a_layer_in_a_plain_frame_selected_stays_in_the_frame_in_place() {
    let mut s = sess();
    let frame = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 200, "height": 200})).unwrap());
    let a = rect(&mut s, Some(frame), 10.0, 10.0);
    let b = rect(&mut s, Some(frame), 100.0, 100.0);
    s.set_selection(vec![a]);
    s.execute("edit.copy", &json!({})).unwrap();
    let pasted = paste(&mut s);
    assert_eq!(pasted.len(), 1);
    assert_eq!(parent_of(&s, pasted[0]), Some(frame));
    assert_eq!(kids(&s, frame), vec![a, pasted[0], b], "just above the selected layer");
    let wb = s.doc().unwrap().world_bounds(pasted[0]).unwrap();
    assert_eq!((wb.x0, wb.y0), (10.0, 10.0), "at the selected layer's position");
    assert_eq!(s.selection(), pasted);
}

#[test]
fn paste_with_a_top_level_layer_selected_is_unchanged() {
    let mut s = sess();
    let a = rect(&mut s, None, 10.0, 10.0);
    let page = parent_of(&s, a).unwrap();
    let before = kids(&s, page);
    s.set_selection(vec![a]);
    s.execute("edit.copy", &json!({})).unwrap();
    let pasted = paste(&mut s);
    assert_eq!(parent_of(&s, pasted[0]), Some(page));
    let mut want = before;
    want.push(pasted[0]);
    assert_eq!(kids(&s, page), want, "on the page, on top, as before");
}

#[test]
fn paste_with_two_layers_selected_is_unchanged() {
    let mut s = sess();
    let frame = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 200, "height": 200})).unwrap());
    let a = rect(&mut s, Some(frame), 10.0, 10.0);
    let b = rect(&mut s, Some(frame), 100.0, 100.0);
    let page = parent_of(&s, frame).unwrap();
    s.set_selection(vec![a, b]);
    s.execute("edit.copy", &json!({})).unwrap();
    let pasted = paste(&mut s);
    assert_eq!(pasted.len(), 2);
    assert!(pasted.iter().all(|p| parent_of(&s, *p) == Some(page)), "on the page, as before");
    assert_eq!(kids(&s, frame), vec![a, b]);
}

#[test]
fn paste_with_a_layer_inside_an_instance_selected_is_unchanged() {
    let mut s = sess();
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 100, "height": 50, "name": "Button"})).unwrap());
    s.execute("text.create", &json!({"text": "OK", "x": 10, "y": 10, "parent": f})).unwrap();
    let c = id(&s.execute("component.create", &json!({"ids": [f]})).unwrap());
    let inst = id(&s.execute("instance.create", &json!({"component": c, "x": 200, "y": 0})).unwrap());
    let page = parent_of(&s, inst).unwrap();
    let inner = kids(&s, inst)[0];
    let inner_kids = kids(&s, inst);
    let other = rect(&mut s, None, 500.0, 500.0);
    s.set_selection(vec![other]);
    s.execute("edit.copy", &json!({})).unwrap();
    s.set_selection(vec![inner]);
    let pasted = paste(&mut s);
    assert_eq!(parent_of(&s, pasted[0]), Some(page), "an instance's children are fixed: the copy goes to the page");
    assert_eq!(kids(&s, inst), inner_kids);
}

/// Two rectangles at (10, 10) and (100, 100) wrapped by `wrap` inside a frame: the wrapper and the two.
fn wrapped_in_a_frame(s: &mut Session, wrap: &str) -> (NodeId, NodeId, NodeId) {
    let frame = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 400, "height": 400})).unwrap());
    let (a, b) = (rect(s, Some(frame), 10.0, 10.0), rect(s, Some(frame), 100.0, 100.0));
    s.set_selection(vec![a, b]);
    s.execute(wrap, &json!({})).unwrap();
    (parent_of(s, a).unwrap(), a, b)
}

fn bounds(s: &Session, n: NodeId) -> figcraft_geom::Rect {
    s.doc().unwrap().world_bounds(n).unwrap()
}

#[test]
fn paste_with_a_layer_in_a_group_or_boolean_selected_goes_right_above_it() {
    for (wrap, first) in ["object.group", "bool.union", "bool.subtract"].into_iter().flat_map(|w| [(w, true), (w, false)]) {
        let mut s = sess();
        let (group, a, b) = wrapped_in_a_frame(&mut s, wrap);
        let (before, page) = (bounds(&s, group), s.page().unwrap());
        let top_level = kids(&s, page);
        let picked = if first { a } else { b };
        s.set_selection(vec![picked]);
        s.execute("edit.copy", &json!({})).unwrap();
        let copy = paste(&mut s)[0];
        assert_eq!(kids(&s, group), if first { vec![a, copy, b] } else { vec![a, b, copy] }, "{wrap}");
        assert_eq!(bounds(&s, copy), bounds(&s, picked), "{wrap}: in place");
        assert_eq!(bounds(&s, group), before, "{wrap}: the group keeps its size");
        assert_eq!(kids(&s, page), top_level, "{wrap}: nothing new on the page");
        assert!(s.undo().unwrap());
        assert_eq!(kids(&s, group), vec![a, b], "{wrap}");
    }
}

#[test]
fn a_layer_on_the_frames_edge_pastes_in_place() {
    for (x, y) in [(0.0, 0.0), (360.0, 100.0), (100.0, 380.0), (360.0, 380.0)] {
        let mut s = sess();
        let (group, a, _) = wrapped_in_a_frame(&mut s, "object.group");
        s.execute("node.set", &json!({"id": a, "props": {"x": x, "y": y}})).unwrap();
        s.set_selection(vec![a]);
        s.execute("edit.copy", &json!({})).unwrap();
        let copy = paste(&mut s)[0];
        assert_eq!((parent_of(&s, copy), bounds(&s, copy)), (Some(group), bounds(&s, a)), "at {x}, {y}");
    }
}

#[test]
fn a_layer_cut_from_a_group_pastes_back_where_it_was() {
    let mut s = sess();
    let (group, a, b) = wrapped_in_a_frame(&mut s, "object.group");
    let (before, whole) = (bounds(&s, b), bounds(&s, group));
    s.set_selection(vec![b]);
    s.execute("edit.cut", &json!({})).unwrap();
    s.set_selection(vec![a]);
    let pasted = paste(&mut s)[0];
    assert_eq!(kids(&s, group), vec![a, pasted]);
    assert_eq!((bounds(&s, pasted), bounds(&s, group)), (before, whole));
}

#[test]
fn a_layer_copied_outside_the_groups_frame_pastes_inside_that_frame() {
    let mut s = sess();
    let (group, a, b) = wrapped_in_a_frame(&mut s, "object.group");
    let frame = parent_of(&s, group).unwrap();
    let far = rect(&mut s, None, 900.0, 900.0);
    s.set_selection(vec![far]);
    s.execute("edit.copy", &json!({})).unwrap();
    s.set_selection(vec![b]);
    let pasted = paste(&mut s)[0];
    assert_eq!(kids(&s, group), vec![a, b, pasted]);
    let (copy, frame) = (bounds(&s, pasted), bounds(&s, frame));
    assert_eq!(copy.intersect(frame), copy, "not clipped away by the frame");
}

/// The page box of a turned frame holds places outside its shape, where the frame hides a layer.
#[test]
fn a_paste_into_a_turned_frame_stays_in_place_only_inside_its_shape() {
    for (into_group, angle) in [(true, 30.0), (true, 90.0), (true, 135.0), (false, 30.0)] {
        let mut s = sess();
        let (group, a, _) = wrapped_in_a_frame(&mut s, "object.group");
        let frame = parent_of(&s, group).unwrap();
        s.execute("node.set", &json!({"id": frame, "props": {"rotation": angle}})).unwrap();
        let page_box = bounds(&s, frame);
        let shape = |s: &Session| s.doc().unwrap().world_transform(frame) * figcraft_geom::Rect::new(0.0, 0.0, 400.0, 400.0).to_path(0.1);
        let selected = if into_group { a } else { frame };

        // Near the shape's corner, turned with it: only its page box reaches out of the shape.
        let edge = rect(&mut s, Some(frame), 0.0, 0.0);
        let corner = rect(&mut s, None, page_box.x0 + 1.0, page_box.y0 + 1.0);
        let middle = rect(&mut s, None, page_box.center().x, page_box.center().y);
        for (copied, stays) in [(edge, true), (middle, true), (corner, angle == 90.0)] {
            s.set_selection(vec![copied]);
            s.execute("edit.copy", &json!({})).unwrap();
            s.set_selection(vec![selected]);
            let pasted = paste(&mut s)[0];
            let case = format!("group {into_group}, {angle} degrees, stays {stays}");
            assert_eq!(parent_of(&s, pasted), Some(if into_group { group } else { frame }), "{case}");
            assert!(shape(&s).contains(bounds(&s, pasted).center()), "{case}: the copy shows");
            let moved = (bounds(&s, pasted).center() - bounds(&s, copied).center()).hypot();
            assert_eq!(moved < 0.01, stays, "{case}: moved by {moved}");
        }
    }
}

#[test]
fn a_layer_pastes_into_a_group_on_the_page_where_it_was_copied() {
    let mut s = sess();
    let (a, b) = (rect(&mut s, None, 10.0, 10.0), rect(&mut s, None, 100.0, 100.0));
    let other = rect(&mut s, None, 200.0, 50.0);
    s.set_selection(vec![a, b]);
    s.execute("object.group", &json!({})).unwrap();
    s.set_selection(vec![other]);
    s.execute("edit.copy", &json!({})).unwrap();
    s.set_selection(vec![a]);
    let pasted = paste(&mut s)[0];
    assert_eq!(parent_of(&s, pasted), parent_of(&s, a));
    assert_eq!(bounds(&s, pasted), bounds(&s, other));
}

#[test]
fn paste_with_a_layer_in_an_instances_group_selected_goes_to_the_page() {
    let mut s = sess();
    let (group, ..) = wrapped_in_a_frame(&mut s, "object.group");
    let frame = parent_of(&s, group).unwrap();
    let main = id(&s.execute("component.create", &json!({"ids": [frame]})).unwrap());
    let instance = id(&s.execute("instance.create", &json!({"component": main, "x": 600, "y": 0})).unwrap());
    let inner_group = kids(&s, instance)[0];
    let inner = kids(&s, inner_group);
    s.set_selection(vec![inner[0]]);
    s.execute("edit.copy", &json!({})).unwrap();
    let pasted = paste(&mut s);
    assert_eq!(parent_of(&s, pasted[0]), s.page().ok());
    assert_eq!(kids(&s, inner_group), inner);
}

/// Where the frame doesn't clip, a layer past its turned edge shows, so it pastes back in place.
#[test]
fn a_layer_past_a_turned_frames_edge_pastes_back_in_place_when_it_shows() {
    for (in_group, clip, cut) in [(false, false, false), (true, false, false), (true, false, true), (false, true, false), (true, true, true)] {
        let mut s = sess();
        let (group, a, _) = wrapped_in_a_frame(&mut s, "object.group");
        let frame = parent_of(&s, group).unwrap();
        s.execute("node.set", &json!({"id": frame, "props": {"rotation": 45, "clip": clip}})).unwrap();
        let (page_box, from) = (bounds(&s, frame), if in_group { group } else { frame });
        let past = rect(&mut s, None, page_box.x0 + 20.0, page_box.y0 + 20.0);
        s.execute("node.reparent", &json!({"ids": [past], "parent": from})).unwrap();
        let was = bounds(&s, past);
        assert!(page_box.contains(was.center()) && !in_shape(&s, frame, was.center()), "past the edge, in the page box");

        s.set_selection(vec![past]);
        s.execute(if cut { "edit.cut" } else { "edit.copy" }, &json!({})).unwrap();
        s.set_selection(vec![if in_group { a } else { frame }]);
        let pasted = paste(&mut s)[0];
        let case = format!("in a group {in_group}, clip {clip}, cut {cut}");
        assert_eq!(parent_of(&s, pasted), Some(from), "{case}");
        let moved = (bounds(&s, pasted).center() - was.center()).hypot();
        assert_eq!(moved < 0.01, !clip, "{case}: moved by {moved}");
        assert!(!clip || in_shape(&s, frame, bounds(&s, pasted).center()), "{case}: moved to where it shows");
    }
}

/// The same past the frame's page box, and after the frame has moved on.
#[test]
fn a_layer_past_the_frames_box_pastes_back_at_its_place_in_the_frame() {
    for (clip, cut, step) in [(false, false, 0.0), (false, true, 0.0), (false, false, 60.0), (true, false, 0.0), (true, true, 60.0)] {
        let mut s = sess();
        let (group, a, b) = wrapped_in_a_frame(&mut s, "object.group");
        let frame = parent_of(&s, group).unwrap();
        s.execute("node.set", &json!({"id": frame, "props": {"clip": clip}})).unwrap();
        s.execute("node.set", &json!({"id": b, "props": {"x": 390, "y": 100}})).unwrap();
        let was = bounds(&s, b);
        assert!(was.x1 > bounds(&s, frame).x1, "past the edge");
        s.set_selection(vec![b]);
        s.execute(if cut { "edit.cut" } else { "edit.copy" }, &json!({})).unwrap();
        s.execute("node.set", &json!({"id": frame, "props": {"x": step, "y": step}})).unwrap();
        s.set_selection(vec![a]);
        let pasted = paste(&mut s)[0];
        let case = format!("clip {clip}, cut {cut}, frame moved by {step}");
        assert_eq!(parent_of(&s, pasted), Some(group), "{case}");
        let (copy, whole) = (bounds(&s, pasted), bounds(&s, frame));
        assert_eq!(copy == was + figcraft_geom::Vec2::new(step, step), !clip, "{case}: {copy:?}");
        assert!(!clip || copy.intersect(whole) == copy, "{case}: moved to where it shows");
    }
}

/// Whether a point on the page lies in the frame's own shape.
fn in_shape(s: &Session, frame: NodeId, at: figcraft_geom::Point) -> bool {
    let doc = s.doc().unwrap();
    doc.node(frame).unwrap().local_rect().contains(doc.world_transform(frame).inverse() * at)
}

/// Paste here with a layer in a frame selected: a copy the frame would clip away goes to the page.
#[test]
fn paste_here_where_the_selected_layers_frame_hides_the_copy_goes_to_the_page() {
    // (Clip content, the frame's turn, the copy's turn, the point on the page, whether the copy joins the group)
    let cases = [
        (true, 0.0, 0.0, (700.0, 50.0), false),
        (true, 0.0, 0.0, (200.0, 50.0), true),
        (true, 45.0, 45.0, (-250.0, 20.0), false),
        (false, 0.0, 0.0, (700.0, 50.0), true),
        // The point is in the frame, near its corner, and the turned copy starts beside it.
        (true, 45.0, 45.0, (340.0, 335.0), false),
        (true, 45.0, 45.0, (300.0, 300.0), true),
        (true, 0.0, 45.0, (395.0, 395.0), false),
        (true, 0.0, 45.0, (380.0, 380.0), true),
    ];
    for (clip, turn, copy_turn, (x, y), joins) in cases {
        let mut s = sess();
        let (group, a, _) = wrapped_in_a_frame(&mut s, "object.group");
        let frame = parent_of(&s, group).unwrap();
        s.execute("node.set", &json!({"id": frame, "props": {"rotation": turn, "clip": clip}})).unwrap();
        let copied = rect(&mut s, None, 900.0, 50.0);
        s.execute("node.set", &json!({"id": copied, "props": {"rotation": copy_turn}})).unwrap();
        s.set_selection(vec![copied]);
        s.execute("edit.copy", &json!({})).unwrap();
        s.set_selection(vec![a]);
        let out = s.execute("edit.paste", &json!({"x": x, "y": y})).unwrap();
        let pasted = id_of(&out["ids"][0]).unwrap();
        let case = format!("clip {clip}, turned {turn}, copy turned {copy_turn}, at {x}, {y}");
        assert_eq!(parent_of(&s, pasted), if joins { Some(group) } else { s.page().ok() }, "{case}");
        let b = bounds(&s, pasted);
        assert!((b.x0 - x).abs() < 0.01 && (b.y0 - y).abs() < 0.01, "{case}: at the pointer, {b:?}");
    }
}

/// A layer beside a masked one joins it only where the mask lets some of it show.
#[test]
fn a_copy_the_mask_would_hide_goes_to_the_page() {
    // (the copied layer's place, the point for Paste here, whether the copy joins the mask group)
    let cases = [
        ((400.0, 50.0), None, false),
        ((60.0, 60.0), None, true),
        ((400.0, 50.0), Some((500.0, 300.0)), false),
        ((400.0, 50.0), Some((50.0, 50.0)), true),
        // In the round mask's box, past its outline.
        ((400.0, 50.0), Some((95.0, 95.0)), false),
    ];
    for (from, pointer, joins) in cases {
        let mut s = sess();
        let mask = id(&s.execute("shape.ellipse", &json!({"x": 0, "y": 0, "width": 100, "height": 100})).unwrap());
        let photo = rect(&mut s, None, 40.0, 40.0);
        s.execute("object.mask", &json!({"ids": [mask, photo]})).unwrap();
        let group = parent_of(&s, photo).unwrap();
        let copied = rect(&mut s, None, from.0, from.1);
        s.set_selection(vec![copied]);
        s.execute("edit.copy", &json!({})).unwrap();
        s.set_selection(vec![photo]);
        let params = pointer.map_or(json!({}), |(x, y)| json!({"x": x, "y": y}));
        let pasted = id_of(&s.execute("edit.paste", &params).unwrap()["ids"][0]).unwrap();
        let case = format!("copied at {from:?}, pasted at {pointer:?}");
        assert_eq!(parent_of(&s, pasted), if joins { Some(group) } else { s.page().ok() }, "{case}");
        let b = bounds(&s, pasted);
        assert_eq!((b.x0, b.y0), pointer.unwrap_or(from), "{case}");
    }
}

/// Paste here with the clipping frame itself selected, square or round.
#[test]
fn paste_here_past_the_selected_frame_goes_to_the_page() {
    for (radius, (x, y), joins) in [(0, (300.0, 50.0), false), (0, (88.0, 88.0), true), (50, (88.0, 88.0), false), (50, (40.0, 40.0), true)] {
        let mut s = sess();
        let frame = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 100, "height": 100})).unwrap());
        s.execute("node.set", &json!({"id": frame, "props": {"clip": true, "cornerRadius": radius}})).unwrap();
        let copied = rect(&mut s, None, 900.0, 50.0);
        s.set_selection(vec![copied]);
        s.execute("edit.copy", &json!({})).unwrap();
        s.set_selection(vec![frame]);
        let pasted = id_of(&s.execute("edit.paste", &json!({"x": x, "y": y})).unwrap()["ids"][0]).unwrap();
        let case = format!("radius {radius}, at {x}, {y}");
        assert_eq!(parent_of(&s, pasted), if joins { Some(frame) } else { s.page().ok() }, "{case}");
        assert_eq!((bounds(&s, pasted).x0, bounds(&s, pasted).y0), (x, y), "{case}");
    }
}

/// A section doesn't clip either: a layer in a group past its edge keeps its place.
#[test]
fn a_layer_past_its_sections_edge_pastes_back_in_place() {
    let mut s = sess();
    let section = id(&s.execute("node.create", &json!({"type": "section", "x": 0, "y": 0, "width": 400, "height": 400})).unwrap());
    let (a, b) = (rect(&mut s, Some(section), 300.0, 100.0), rect(&mut s, Some(section), 390.0, 100.0));
    s.execute("object.group", &json!({"ids": [a, b]})).unwrap();
    let group = parent_of(&s, b).unwrap();
    s.set_selection(vec![b]);
    s.execute("edit.copy", &json!({})).unwrap();
    let pasted = paste(&mut s)[0];
    assert_eq!((parent_of(&s, pasted), bounds(&s, pasted)), (Some(group), bounds(&s, b)));
}

/// A round mask of 100 by 100 over a rectangle, in a group: the rectangle.
fn masked_photo(s: &mut Session) -> NodeId {
    let mask = id(&s.execute("shape.ellipse", &json!({"x": 0, "y": 0, "width": 100, "height": 100})).unwrap());
    let photo = rect(s, None, 40.0, 40.0);
    s.execute("object.mask", &json!({"ids": [mask, photo]})).unwrap();
    photo
}

/// Copy `copied`, delete it and paste it beside `beside`: whether the copies joined that layer's parent.
fn joins(s: &mut Session, copied: Vec<NodeId>, beside: NodeId, params: &Value) -> bool {
    s.set_selection(copied);
    s.execute("edit.copy", &json!({})).unwrap();
    s.execute("edit.delete", &json!({})).unwrap();
    s.set_selection(vec![beside]);
    let out = s.execute("edit.paste", params).unwrap();
    let parents: Vec<_> = out["ids"].as_array().unwrap().iter().map(|i| parent_of(s, id_of(i).unwrap())).collect();
    let joined = parents[0] == parent_of(s, beside);
    assert!(parents.iter().all(|p| *p == parents[0]) && (joined || parents[0] == s.page().ok()));
    joined
}

/// All that a layer paints counts, at the edge of a round mask and of a round frame.
#[test]
fn a_copy_joins_when_any_of_its_paint_shows() {
    let cases = [
        ("bare", json!({"opacity": 1}), false),
        ("centred stroke", json!({"strokes": ["#000000"], "strokeWeight": 20, "strokeAlign": "center"}), true),
        ("outside stroke", json!({"strokes": ["#000000"], "strokeWeight": 20, "strokeAlign": "outside"}), true),
        ("inside stroke", json!({"strokes": ["#000000"], "strokeWeight": 20, "strokeAlign": "inside"}), false),
        ("thin stroke", json!({"strokes": ["#000000"], "strokeWeight": 1, "strokeAlign": "center"}), false),
        (
            "clear stroke",
            json!({"strokes": [{"type": "solid", "color": "#000000", "opacity": 0}], "strokeWeight": 20, "strokeAlign": "center"}),
            false,
        ),
        ("shadow into it", json!({"effects": [{"type": "dropShadow", "offset": [-30, -30], "radius": 0}]}), true),
        ("shadow away", json!({"effects": [{"type": "dropShadow", "offset": [30, 30], "radius": 0}]}), false),
    ];
    for (name, props, shows) in cases {
        for (in_frame, in_group) in [(false, false), (false, true), (true, false), (true, true)] {
            let mut s = sess();
            let beside = if in_frame {
                let frame = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 100, "height": 100})).unwrap());
                s.execute("node.set", &json!({"id": frame, "props": {"clip": true, "cornerRadius": 50}})).unwrap();
                rect(&mut s, Some(frame), 40.0, 40.0)
            } else {
                masked_photo(&mut s)
            };
            let mut copied = rect(&mut s, None, 400.0, 400.0);
            s.execute("node.set", &json!({"id": copied, "props": props})).unwrap();
            if in_group {
                s.execute("object.group", &json!({"ids": [copied]})).unwrap();
                copied = parent_of(&s, copied).unwrap();
            }
            let joined = joins(&mut s, vec![copied], beside, &json!({"x": 90, "y": 90}));
            assert_eq!(joined, shows, "{name}, in a frame {in_frame}, in a group {in_group}");
        }
    }
}

/// A copied mask ends the run of the one under it, and masks the copies above itself.
#[test]
fn copied_masks_count_in_the_order_they_paste() {
    // (the copied mask's place, each copied rectangle's place and whether it is above that mask, whether they join)
    let cases = [
        // Outside the group's mask, inside the copied one.
        (300.0, vec![(330.0, true)], true),
        (300.0, vec![(330.0, false)], false),
        (300.0, vec![(330.0, false), (340.0, true)], true),
        // Inside the group's mask, outside the copied one.
        (300.0, vec![(30.0, false)], true),
        (300.0, vec![(30.0, false), (600.0, true)], true),
        (300.0, vec![(700.0, false), (30.0, true)], false),
    ];
    for (mask_x, rects, shows) in cases {
        for hidden in [false, true] {
            let mut s = sess();
            let photo = masked_photo(&mut s);
            let below: Vec<_> = rects.iter().filter(|r| !r.1).map(|r| rect(&mut s, None, r.0, 40.0)).collect();
            let mask = id(&s.execute("shape.ellipse", &json!({"x": mask_x, "y": 0, "width": 100, "height": 100})).unwrap());
            let above: Vec<_> = rects.iter().filter(|r| r.1).map(|r| rect(&mut s, None, r.0, 40.0)).collect();
            s.execute("node.set", &json!({"id": mask, "props": {"isMask": true, "visible": !hidden}})).unwrap();
            let copied = below.into_iter().chain([mask]).chain(above).collect();
            let joined = joins(&mut s, copied, photo, &json!({}));
            // A hidden mask masks nothing, and still ends the run under it.
            let expected = shows || hidden && rects.iter().any(|r| r.1);
            assert_eq!(joined, expected, "mask at {mask_x}, hidden {hidden}, {rects:?}");
        }
    }
}

/// What a copied frame lets out counts, and what it clips doesn't.
#[test]
fn a_copied_frames_layers_count_where_they_show() {
    for (clip, shows) in [(false, true), (true, false)] {
        let mut s = sess();
        let photo = masked_photo(&mut s);
        let frame = id(&s.execute("frame.create", &json!({"x": 400, "y": 400, "width": 50, "height": 50})).unwrap());
        s.execute("node.set", &json!({"id": frame, "props": {"clip": clip}})).unwrap();
        let child = rect(&mut s, Some(frame), -40.0, -40.0);
        assert!(bounds(&s, child).x0 < bounds(&s, frame).x0);
        assert_eq!(joins(&mut s, vec![frame], photo, &json!({"x": 90, "y": 90})), shows, "clip {clip}");
    }
}

/// A copy that shows nowhere, whatever it is pasted in, stays where the paste puts it.
#[test]
fn a_copy_without_paint_joins_the_selected_layer() {
    let mut s = sess();
    let photo = masked_photo(&mut s);
    let copied = rect(&mut s, None, 400.0, 400.0);
    s.execute("node.set", &json!({"id": copied, "props": {"visible": false}})).unwrap();
    assert!(joins(&mut s, vec![copied], photo, &json!({})));
}

/// A pattern draws its source layer, wherever that layer is.
#[test]
fn a_copy_filled_with_a_pattern_of_its_neighbour_joins_where_it_shows() {
    for (at, shows) in [((50.0, 50.0), true), ((300.0, 300.0), false)] {
        let mut s = sess();
        let photo = masked_photo(&mut s);
        let copied = rect(&mut s, None, 600.0, 0.0);
        s.execute("fill.set", &json!({"ids": [copied], "paint": {"type": "pattern", "source": photo.0}})).unwrap();
        assert_eq!(joins(&mut s, vec![copied], photo, &json!({"x": at.0, "y": at.1})), shows, "at {at:?}");
    }
}

/// An image copied in another file counts as it will draw here.
#[test]
fn an_image_from_another_file_joins_where_it_shows() {
    use base64::Engine as _;
    for (at, shows) in [((50.0, 50.0), true), ((300.0, 300.0), false)] {
        let mut s = sess();
        let mut png = Vec::new();
        let pixels = image::RgbImage::from_pixel(4, 4, image::Rgb([200, 10, 90]));
        pixels.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let data = base64::engine::general_purpose::STANDARD.encode(png);
        let image = id(&s.execute("image.place", &json!({"data": data, "x": 0, "y": 0, "width": 40, "height": 20})).unwrap());
        s.set_selection(vec![image]);
        s.execute("edit.copy", &json!({})).unwrap();
        s.execute("file.new", &json!({})).unwrap();
        let photo = masked_photo(&mut s);
        s.set_selection(vec![photo]);
        let out = s.execute("edit.paste", &json!({"x": at.0, "y": at.1})).unwrap();
        let joined = parent_of(&s, id_of(&out["ids"][0]).unwrap()) == parent_of(&s, photo);
        assert_eq!(joined, shows, "at {at:?}");
    }
}

/// A thin layer that shows counts, however far the other copies are.
#[test]
fn a_thin_copy_far_from_the_others_counts() {
    for (y, shows) in [(50.0, true), (150.0, false)] {
        let mut s = sess();
        let photo = masked_photo(&mut s);
        let thin = id(&s.execute("shape.rectangle", &json!({"x": 30, "y": y, "width": 40, "height": 1})).unwrap());
        let far = id(&s.execute("shape.rectangle", &json!({"x": 20000, "y": 50, "width": 1000, "height": 1000})).unwrap());
        assert_eq!(joins(&mut s, vec![thin, far], photo, &json!({})), shows, "at {y}");
    }
}

/// A group shows where its layers do, not in the gaps between them.
#[test]
fn a_copied_group_counts_by_its_layers() {
    // The group's place puts its gap, or its second rectangle, over the mask.
    for (x, shows) in [(-60.0, false), (-90.0, true)] {
        let mut s = sess();
        let photo = masked_photo(&mut s);
        let (a, b) = (rect(&mut s, None, 400.0, 400.0), rect(&mut s, None, 570.0, 400.0));
        s.execute("object.group", &json!({"ids": [a, b]})).unwrap();
        let group = parent_of(&s, a).unwrap();
        assert_eq!(joins(&mut s, vec![group], photo, &json!({"x": x, "y": 40})), shows, "at {x}");
    }
}

/// In an auto layout frame an absolute layer keeps its place, so the frame can hide it. One in the flow is placed.
#[test]
fn an_absolute_copy_the_auto_layout_frame_hides_goes_to_the_page() {
    for (absolute, at, shows) in [(true, 88.0, false), (true, 40.0, true), (false, 88.0, true)] {
        for beside_a_child in [false, true] {
            let mut s = sess();
            let frame = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 100, "height": 100})).unwrap());
            let child = rect(&mut s, Some(frame), 10.0, 10.0);
            let props = json!({"layout": "horizontal", "sizingH": "fixed", "sizingV": "fixed", "clip": true, "cornerRadius": 50});
            s.execute("node.set", &json!({"id": frame, "props": props})).unwrap();
            let copied = rect(&mut s, Some(frame), 10.0, 10.0);
            s.execute("node.set", &json!({"id": copied, "props": {"absolute": absolute}})).unwrap();
            assert_eq!((bounds(&s, frame).width(), bounds(&s, frame).height()), (100.0, 100.0));
            s.set_selection(vec![copied]);
            s.execute("edit.copy", &json!({})).unwrap();
            s.set_selection(vec![if beside_a_child { child } else { frame }]);
            let out = s.execute("edit.paste", &json!({"x": at, "y": at})).unwrap();
            let pasted = id_of(&out["ids"][0]).unwrap();
            let case = format!("absolute {absolute}, at {at}, beside a child {beside_a_child}");
            assert_eq!(parent_of(&s, pasted), if shows { Some(frame) } else { s.page().ok() }, "{case}");
            assert_eq!(bounds(&s, pasted).origin() == (at, at).into(), absolute, "{case}");
        }
    }
}

/// Layers that show nothing, hidden or without paint, don't keep a hidden copy in an auto layout frame.
#[test]
fn a_layer_that_shows_nothing_keeps_no_copy_in_an_auto_layout_frame() {
    let nothing = [json!({"visible": false}), json!({"fills": []}), json!({"visible": false, "absolute": true})];
    for (with, at, shows) in nothing.iter().flat_map(|props| [(props, 88.0, false), (props, 40.0, true)]) {
        let mut s = sess();
        let frame = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 100, "height": 100})).unwrap());
        let props = json!({"layout": "horizontal", "sizingH": "fixed", "sizingV": "fixed", "clip": true, "cornerRadius": 50});
        s.execute("node.set", &json!({"id": frame, "props": props})).unwrap();
        let (copied, other) = (rect(&mut s, Some(frame), 10.0, 10.0), rect(&mut s, Some(frame), 10.0, 10.0));
        s.execute("node.set", &json!({"id": copied, "props": {"absolute": true, "x": 10, "y": 10}})).unwrap();
        s.execute("node.set", &json!({"id": other, "props": with})).unwrap();
        s.set_selection(vec![copied, other]);
        s.execute("edit.copy", &json!({})).unwrap();
        let offset = bounds(&s, copied).origin() - bounds(&s, copied).union(bounds(&s, other)).origin();
        s.set_selection(vec![frame]);
        let out = s.execute("edit.paste", &json!({"x": at - offset.x, "y": at - offset.y})).unwrap();
        let pasted = id_of(&out["ids"][0]).unwrap();
        assert_eq!(parent_of(&s, pasted), if shows { Some(frame) } else { s.page().ok() }, "at {at}, beside {with}");
    }
}

/// However little of a copy shows, it stays in the frame.
#[test]
fn a_copy_that_shows_a_little_stays_in_the_frame() {
    for (x, shows) in [(399.75, true), (399.95, true), (400.0, false)] {
        for turn in [0.0, 90.0] {
            let mut s = sess();
            let (group, a, _) = wrapped_in_a_frame(&mut s, "object.group");
            let copied = rect(&mut s, None, 900.0, 50.0);
            s.execute("node.set", &json!({"id": copied, "props": {"rotation": turn}})).unwrap();
            s.set_selection(vec![copied]);
            s.execute("edit.copy", &json!({})).unwrap();
            s.set_selection(vec![a]);
            let out = s.execute("edit.paste", &json!({"x": x, "y": 100})).unwrap();
            let expected = if shows { Some(group) } else { s.page().ok() };
            assert_eq!(parent_of(&s, id_of(&out["ids"][0]).unwrap()), expected, "at {x}, turned by {turn}");
        }
    }
}

/// A repeat draws the copy again where the frames round it can show it.
#[test]
fn a_copy_joins_when_a_repeat_shows_it() {
    // The copy pastes 300 right of the photo: how far left the repeat draws it, whether the mask is
    // in the repeated group too, and whether another group repeats that one far away.
    for (left, mask_repeats, shows) in [(300.0, false, true), (100.0, false, false), (300.0, true, false)] {
        for repeated_again in [false, true] {
            let mut s = sess();
            let mask = id(&s.execute("shape.ellipse", &json!({"x": 0, "y": 0, "width": 100, "height": 100})).unwrap());
            let photo = rect(&mut s, None, 40.0, 40.0);
            let (width, other) = (bounds(&s, photo).width(), if mask_repeats { mask } else { photo });
            s.execute(
                if mask_repeats { "object.mask" } else { "object.group" },
                &json!({"ids": if mask_repeats { vec![mask, photo] } else { vec![photo] }}),
            )
            .unwrap();
            let group = parent_of(&s, photo).unwrap();
            // The group ends round the photo and the copy, or round its mask.
            let box_width = if mask_repeats { bounds(&s, other).width() } else { 300.0 + width };
            let repeat = |by: f64, box_width: f64| json!({"repeat": {"kind": "horizontal", "count": 2, "offset": by - box_width}});
            s.execute("node.set", &json!({"id": group, "props": repeat(-left, box_width)})).unwrap();
            let mut inside = group;
            if repeated_again {
                s.execute("object.group", &json!({"ids": [group]})).unwrap();
                inside = parent_of(&s, group).unwrap();
                s.execute("node.set", &json!({"id": inside, "props": {"repeat": {"kind": "vertical", "count": 3, "offset": 5000}}})).unwrap();
            }
            if !mask_repeats {
                s.execute("object.mask", &json!({"ids": [mask, inside]})).unwrap();
            }
            let copied = rect(&mut s, None, 700.0, 700.0);
            let case = format!("{left} left, mask in it {mask_repeats}, repeated again {repeated_again}");
            assert_eq!(joins(&mut s, vec![copied], photo, &json!({"x": 340, "y": 40})), shows, "{case}");
        }
    }
}

/// A mask that shows a sliver of the copy is enough, along either edge.
#[test]
fn a_sliver_in_a_mask_counts() {
    for (x, y) in [(30.0, 1.0), (1.0, 30.0)] {
        for (reach, shows) in [(0.05, true), (0.0, false)] {
            let mut s = sess();
            let mask = id(&s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 100, "height": 100})).unwrap());
            let photo = rect(&mut s, None, 40.0, 40.0);
            s.execute("object.mask", &json!({"ids": [mask, photo]})).unwrap();
            let copied = rect(&mut s, None, 400.0, 400.0);
            let at = |place: f64| if place == 1.0 { 100.0 - reach } else { place };
            assert_eq!(joins(&mut s, vec![copied], photo, &json!({"x": at(x), "y": at(y)})), shows, "{reach} in, at {x}, {y}");
        }
    }
}

/// A copy flush against a mask doesn't show, even where rounding leaves them a hair apart.
#[test]
fn a_copy_flush_against_a_mask_goes_to_the_page() {
    let mut s = sess();
    let mask = id(&s.execute("shape.rectangle", &json!({"x": 39.9, "y": 0, "width": 198.3, "height": 100})).unwrap());
    let photo = rect(&mut s, None, 60.0, 40.0);
    s.execute("object.mask", &json!({"ids": [mask, photo]})).unwrap();
    let copied = rect(&mut s, None, 400.0, 400.0);
    assert!(bounds(&s, mask).x1 > 238.2);
    assert!(!joins(&mut s, vec![copied], photo, &json!({"x": 238.2, "y": 40})));
}

/// A straight line has no height or no width, and still pastes in place where the view shows it.
#[test]
fn a_line_in_view_pastes_in_place() {
    for (wrap, turn) in [("object.group", 0.0), ("object.group", 90.0), ("object.mask", 0.0), ("object.mask", 90.0)] {
        for (view, stays) in [((0.0, 0.0), true), ((100.0, 100.0), true), ((9000.0, 9000.0), false)] {
            let mut s = sess();
            let below = rect(&mut s, None, -100.0, -100.0);
            s.execute("node.set", &json!({"id": below, "props": {"width": 300, "height": 300}})).unwrap();
            let line = id(&s.execute("shape.line", &json!({"x": 20, "y": 30, "width": 60})).unwrap());
            s.execute("node.set", &json!({"id": line, "props": {"rotation": turn}})).unwrap();
            let was = bounds(&s, line);
            assert!(was.width().min(was.height()) < 1e-6, "{was:?}");
            s.execute(wrap, &json!({"ids": [below, line]})).unwrap();
            let v = &mut s.ds_mut().unwrap().view;
            (v.cx, v.cy) = view;
            s.set_selection(vec![line]);
            s.execute("edit.copy", &json!({})).unwrap();
            let out = s.execute("edit.paste", &json!({})).unwrap();
            let pasted = id_of(&out["ids"][0]).unwrap();
            let case = format!("{wrap}, turned {turn}, the view at {view:?}");
            assert_eq!((bounds(&s, pasted).origin() - was.origin()).hypot() < 1e-6, stays, "{case}");
            assert!(!stays || parent_of(&s, pasted) == parent_of(&s, line), "{case}");
        }
    }
}

/// A copy counts by the part a mask leaves of it, however long the copy is.
#[test]
fn a_long_copy_counts_by_what_the_mask_leaves() {
    let sizes = [(1_000_000.0, 40.0), (1_000_000.0, 1.0), (40.0, 40.0)];
    let cases = sizes.iter().flat_map(|size| [(size, 99.0, true), (size, 101.0, false)]);
    for ((length, height), y, shows) in cases {
        let mut s = sess();
        let mask = id(&s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 1, "height": 100})).unwrap());
        let photo = rect(&mut s, None, 0.0, 0.0);
        s.execute("object.mask", &json!({"ids": [mask, photo]})).unwrap();
        let long = json!({"x": -length / 2.0, "y": y, "width": length, "height": height});
        let long = id(&s.execute("shape.rectangle", &long).unwrap());
        assert_eq!(joins(&mut s, vec![long], photo, &json!({})), shows, "{length} by {height} at {y}");
    }
}

/// A copied main pastes as an instance of what it is now, not of what it was when copied.
#[test]
fn a_copied_main_counts_as_the_instance_it_pastes() {
    for (then, now, shows) in [(0.0, 20.0, true), (20.0, 0.0, false)] {
        let mut s = sess();
        let frame = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 100, "height": 100})).unwrap());
        s.execute("node.set", &json!({"id": frame, "props": {"clip": true, "cornerRadius": 50}})).unwrap();
        let beside = rect(&mut s, Some(frame), 40.0, 40.0);
        let inside = rect(&mut s, None, 400.0, 400.0);
        s.execute("component.create", &json!({"ids": [inside]})).unwrap();
        let main = parent_of(&s, inside).filter(|p| Some(*p) != s.page().ok()).unwrap_or(inside);
        s.execute("node.set", &json!({"id": main, "props": {"clip": false}})).unwrap();
        let stroke = |s: &mut Session, weight: f64| {
            let strokes = if weight > 0.0 { json!(["#000000"]) } else { json!([]) };
            s.execute("node.set", &json!({"id": inside, "props": {"strokes": strokes, "strokeWeight": weight, "strokeAlign": "center"}})).unwrap();
        };
        stroke(&mut s, then);
        s.set_selection(vec![main]);
        s.execute("edit.copy", &json!({})).unwrap();
        stroke(&mut s, now);
        s.set_selection(vec![beside]);
        let out = s.execute("edit.paste", &json!({"x": 90, "y": 90})).unwrap();
        let pasted = id_of(&out["ids"][0]).unwrap();
        assert!(matches!(s.doc().unwrap().node(pasted).unwrap().kind, NodeKind::Instance { .. }));
        assert_eq!(parent_of(&s, pasted) == Some(frame), shows, "a stroke of {then} when copied, {now} now");
    }
}

/// Under a mask a copy stays in place wherever that shows, whether it fits in the frame or not. Without one, a layer
/// past the frame's edge is centred, unless that alone hides it.
#[test]
fn a_masked_layer_pastes_in_place_where_it_shows() {
    // (the frame round the layers; the mask, if any; the layer; whether its copy stays in place)
    type Box4 = [f64; 4];
    let cases: [(&str, Box4, Option<Box4>, Box4, bool); 6] = [
        ("a mask in the corner", [0.0, 0.0, 100.0, 100.0], Some([80.0, 40.0, 20.0, 20.0]), [80.0, 40.0, 40.0, 20.0], true),
        ("a mask past the edge", [0.0, 0.0, 100.0, 100.0], Some([80.0, 40.0, 40.0, 20.0]), [80.0, 40.0, 40.0, 20.0], true),
        ("a large photo cut to a part", [0.0, 0.0, 100.0, 100.0], Some([10.0, 10.0, 50.0, 50.0]), [-60.0, -90.0, 300.0, 200.0], true),
        ("a small photo", [0.0, 0.0, 100.0, 100.0], Some([10.0, 10.0, 50.0, 50.0]), [20.0, 20.0, 10.0, 10.0], true),
        ("no mask", [0.0, 0.0, 100.0, 100.0], None, [80.0, 40.0, 40.0, 20.0], false),
        ("no mask, the frame's middle cut off", [0.0, 0.0, 100.0, 400.0], None, [80.0, 40.0, 40.0, 20.0], true),
    ];
    for (name, [fx, fy, fw, fh], mask, [x, y, w, h], stays) in cases {
        for (in_group, moved, scrolled) in (0..8).map(|i| (i & 1 != 0, i & 2 != 0, i & 4 != 0)) {
            let mut s = sess();
            let outer = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 100, "height": 100})).unwrap());
            let made = json!({"parent": outer, "x": fx, "y": fy, "width": fw, "height": fh});
            let frame = id(&s.execute("frame.create", &made).unwrap());
            s.execute("node.set", &json!({"ids": [outer, frame], "props": {"clip": true}})).unwrap();
            let layer_at = |s: &mut Session, [x, y, w, h]: Box4| {
                id(&s.execute("shape.rectangle", &json!({"parent": frame, "x": x, "y": y, "width": w, "height": h})).unwrap())
            };
            let mask = mask.map(|at| layer_at(&mut s, at));
            let photo = layer_at(&mut s, [x, y, w, h]);
            if in_group {
                s.execute("object.group", &json!({"ids": [photo]})).unwrap();
            }
            if let Some(mask) = mask {
                let over = if in_group { parent_of(&s, photo).unwrap() } else { photo };
                s.execute("object.mask", &json!({"ids": [mask, over]})).unwrap();
            }
            s.set_selection(vec![photo]);
            s.execute("edit.copy", &json!({})).unwrap();
            if moved {
                s.execute("node.set", &json!({"id": outer, "props": {"x": 40, "y": 30}})).unwrap();
            }
            if scrolled {
                s.ds_mut().unwrap().view.cx = 5000.0;
            }
            let pasted = paste(&mut s)[0];
            let case = format!("{name}, in a group {in_group}, the frame moved {moved}, scrolled away {scrolled}");
            assert_eq!(parent_of(&s, pasted), parent_of(&s, photo), "{case}");
            // Without a mask, a frame that moved may have room where the layer was on the page.
            let stays = stays && (mask.is_some() || !moved);
            assert_eq!(bounds(&s, pasted) == bounds(&s, photo), stays, "{case}: {:?}", bounds(&s, pasted));
        }
    }
}
