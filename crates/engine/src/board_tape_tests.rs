//! Washi tape on boards: a strip laid by `board.tape` or the tape tool runs from where it
//! starts to where it ends, turned to match, lets what is under it show, recolours, saves, and
//! refuses bad input; and an image on a board crops with a double-click as in design files.

use figcraft_color::{ImageScaleMode, PaintKind};
use figcraft_doc::{BoardItem, NodeId, TapePattern};
use figcraft_geom::Point;
use serde_json::json;

use crate::Session;
use crate::board_tests::{board, id, node};
use crate::tools::{PointerEvent, PointerKind};

fn near(a: Point, b: Point) -> bool {
    (a - b).hypot() < 1e-6
}

/// Where tape `t` starts and ends on the page: the middles of its short ends.
fn ends(s: &Session, t: NodeId) -> (Point, Point) {
    let doc = s.doc().unwrap();
    let (n, m) = (doc.node(t).unwrap(), doc.world_transform(t));
    (m * Point::new(0.0, n.height / 2.0), m * Point::new(n.width, n.height / 2.0))
}

fn tapes(s: &Session) -> Vec<NodeId> {
    s.doc().unwrap().nodes().filter(|n| matches!(n.board, Some(BoardItem::Tape { .. }))).map(|n| n.id).collect()
}

#[test]
fn tape_runs_from_its_start_to_its_end_at_any_angle_and_lets_what_is_under_it_show() {
    let mut s = board();
    for (a, b) in [((0.0, 0.0), (300.0, 0.0)), ((100.0, 100.0), (40.0, -200.0)), ((-50.0, 20.0), (-350.0, 20.0))] {
        let r = s.execute("board.tape", &json!({"x1": a.0, "y1": a.1, "x2": b.0, "y2": b.1, "pattern": "dots"})).unwrap();
        let t = id(&r, "id");
        let (start, end) = ends(&s, t);
        assert!(near(start, Point::from(a)) && near(end, Point::from(b)), "{a:?} â†’ {b:?}: {start:?} â†’ {end:?}");
        assert!(matches!(node(&s, t).board, Some(BoardItem::Tape { pattern: TapePattern::Dots, .. })));
        assert_eq!(s.selection(), vec![t]);
    }
    // See-through: no pixel of a strip is fully opaque.
    let t = tapes(&s)[0];
    let px = figcraft_render::render_node(s.doc().unwrap(), t, 1.0).unwrap();
    let alphas: Vec<u8> = px.data().chunks(4).map(|p| p[3]).collect();
    assert!(alphas.iter().any(|a| *a > 0), "it draws");
    assert!(alphas.iter().all(|a| *a < 255), "and never hides what is under it");
}

#[test]
fn the_tape_tool_lays_a_strip_along_a_drag_or_one_centred_on_a_click() {
    let mut s = board();
    s.execute("tool.tape", &json!({"pattern": "grid", "color": "blue"})).unwrap();
    let steps = s.ds().unwrap().history.undo.len();
    s.pointer(&PointerEvent::at(PointerKind::Down, 10.0, 10.0, 1.0)).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Move, 10.0, 200.0, 1.0)).unwrap();
    assert_eq!(tapes(&s).len(), 1, "shown while dragged");
    s.pointer(&PointerEvent::at(PointerKind::Up, 10.0, 310.0, 1.0)).unwrap();
    let t = tapes(&s);
    assert_eq!(t.len(), 1);
    let (a, b) = ends(&s, t[0]);
    assert!(near(a, Point::new(10.0, 10.0)) && near(b, Point::new(10.0, 310.0)), "{a:?} â†’ {b:?}");
    assert!(matches!(node(&s, t[0]).board, Some(BoardItem::Tape { pattern: TapePattern::Grid, .. })));
    assert_eq!(s.ds().unwrap().history.undo.len(), steps + 1, "one undo step");
    // A click: a strip of some length, level, its middle at the click.
    s.execute("tool.tape", &json!({})).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Down, 500.0, 50.0, 1.0)).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Up, 500.0, 50.0, 1.0)).unwrap();
    let click = *tapes(&s).iter().find(|i| !t.contains(i)).expect("a click lays tape");
    let (a, b) = ends(&s, click);
    assert!(b.x - a.x > 50.0 && (a.y - 50.0).abs() < 1e-6 && (b.y - 50.0).abs() < 1e-6, "{a:?} â†’ {b:?}");
    assert!(near(a.midpoint(b), Point::new(500.0, 50.0)));
    s.execute("edit.undo", &json!({})).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(tapes(&s).is_empty(), "undo takes both away");
}

#[test]
fn a_drag_shorter_than_the_shortest_strip_at_high_zoom_lays_one_like_a_click() {
    let mut s = board();
    s.execute("tool.tape", &json!({})).unwrap();
    // 10 screen pixels at 20Ã— zoom: a drag, but half a unit on the page.
    s.pointer(&PointerEvent::at(PointerKind::Down, 50.0, 50.0, 20.0)).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Move, 50.5, 50.0, 20.0)).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Up, 50.5, 50.0, 20.0)).unwrap();
    let t = tapes(&s);
    assert_eq!(t.len(), 1);
    let (a, b) = ends(&s, t[0]);
    assert!(near(a.midpoint(b), Point::new(50.0, 50.0)) && b.x - a.x > 50.0, "{a:?} â†’ {b:?}");
}

#[test]
fn tape_recolours_and_survives_saving() {
    let mut s = board();
    let t = id(&s.execute("board.tape", &json!({"x1": 0, "y1": 0, "x2": 200, "y2": 80, "pattern": "stripes"})).unwrap(), "id");
    let fills = |s: &Session| -> Vec<_> {
        let doc = s.doc().unwrap();
        doc.node(t).unwrap().children.iter().map(|k| doc.node(*k).unwrap().fills.clone()).collect()
    };
    let before = fills(&s);
    s.execute("board.setColor", &json!({"ids": [t], "color": "green"})).unwrap();
    let after = fills(&s);
    assert_eq!(after.len(), 2, "outline and print");
    assert!(before.iter().zip(&after).all(|(x, y)| x != y), "both take the new colour");
    assert_ne!(after[0], after[1], "the print shows on the tape");
    let (doc, _) = figcraft_format::from_json(&figcraft_format::to_json(s.doc().unwrap()).unwrap().to_string()).unwrap();
    let (n, back) = (doc.node(t).unwrap(), s.doc().unwrap().node(t).unwrap());
    assert_eq!((&n.board, n.transform, n.opacity), (&back.board, back.transform, back.opacity));
}

#[test]
fn recolouring_tape_paints_its_own_parts_whatever_their_names_and_nothing_put_inside() {
    let mut s = board();
    let t = id(&s.execute("board.tape", &json!({"x1": 0, "y1": 0, "x2": 200, "y2": 0})).unwrap(), "id");
    let parts = node(&s, t).children;
    for (k, name) in parts.iter().zip(["Edge", "Pattern"]) {
        s.execute("node.set", &json!({"id": k, "props": {"name": name}})).unwrap();
    }
    // Layers put inside, first where the outline was: a vector named like a part, and a rectangle.
    let mut inside = Vec::new();
    for (cmd, p) in [
        (
            "vector.create",
            json!({"points": [[0, 0], [20, 0], [20, 20]], "closed": true, "parent": t, "index": 0, "name": "Tape", "props": {"fill": "#123456"}}),
        ),
        (
            "vector.create",
            json!({"points": [[0, 0], [20, 0], [20, 20]], "closed": true, "parent": t, "index": 0, "name": "Print", "props": {"fill": "#123456"}}),
        ),
        ("shape.rectangle", json!({"x": 10, "y": 0, "width": 20, "height": 20, "parent": t, "index": 0, "props": {"fill": "#123456"}})),
    ] {
        inside.push(id(&s.execute(cmd, &p).unwrap(), "id"));
    }
    let fills = |s: &Session, ids: &[NodeId]| ids.iter().map(|k| node(s, *k).fills).collect::<Vec<_>>();
    let (before_parts, before_inside) = (fills(&s, &parts), fills(&s, &inside));
    s.execute("board.setColor", &json!({"ids": [t], "color": "green"})).unwrap();
    assert!(fills(&s, &parts).iter().zip(&before_parts).all(|(a, b)| a != b), "renamed parts still recolour");
    assert_eq!(fills(&s, &inside), before_inside, "what was put inside keeps its fill");
    // A copy recolours its own parts, not the original's.
    s.execute("edit.duplicate", &json!({"ids": [t]})).unwrap();
    let copy = s.selection()[0];
    let kept = fills(&s, &parts);
    s.execute("board.setColor", &json!({"ids": [copy], "color": "blue"})).unwrap();
    assert_eq!(fills(&s, &parts), kept, "the original keeps its colour");
    let Some(BoardItem::Tape { outline: Some(o), .. }) = node(&s, copy).board else { panic!("a tape copy") };
    assert!(node(&s, copy).children.contains(&o) && node(&s, o).fills != kept[0], "the copy's outline is its own, recoloured");
}

#[test]
fn recolouring_tape_whose_parts_are_gone_is_refused() {
    let mut s = board();
    let t = id(&s.execute("board.tape", &json!({"x1": 0, "y1": 0, "x2": 200, "y2": 0, "pattern": "plain"})).unwrap(), "id");
    s.execute("edit.delete", &json!({"ids": node(&s, t).children})).unwrap();
    assert!(s.execute("board.setColor", &json!({"ids": [t], "color": "green"})).is_err());
}

#[test]
fn a_refused_tape_tool_call_keeps_the_pattern_and_colour() {
    let mut s = board();
    s.execute("tool.tape", &json!({"pattern": "dots", "color": "blue"})).unwrap();
    let kept = (s.tool.board.tape, s.tool.board.tape_color);
    assert!(s.execute("tool.tape", &json!({"pattern": "grid", "color": "nope"})).is_err());
    assert_eq!((s.tool.board.tape, s.tool.board.tape_color), kept, "a bad colour");
    let mut d = Session::new();
    d.execute("file.new", &json!({})).unwrap();
    let kept = (d.tool.board.tape, d.tool.board.tape_color);
    assert!(d.execute("tool.tape", &json!({"pattern": "grid", "color": "blue"})).is_err());
    assert_eq!((d.tool.board.tape, d.tool.board.tape_color), kept, "a design file");
}

#[test]
fn tape_refuses_bad_points_patterns_and_design_files() {
    let mut s = board();
    for p in [
        json!({"x1": 0, "y1": 0, "x2": 0, "y2": 0}),
        json!({"x1": 0, "y1": 0, "x2": 1e12, "y2": 0}),
        json!({"x1": 0, "y1": 0, "x2": 20000, "y2": 0}),
        json!({"x1": "NaN", "y1": 0, "x2": 10, "y2": 0}),
        json!({"x1": 0, "y1": 0, "x2": 10}),
        json!({"x1": 0, "y1": 0, "x2": 100, "y2": 0, "pattern": "tartan"}),
        json!({"x1": 0, "y1": 0, "x2": 100, "y2": 0, "color": "nope"}),
    ] {
        assert!(s.execute("board.tape", &p).is_err(), "{p}");
    }
    assert!(tapes(&s).is_empty());
    let mut d = Session::new();
    d.execute("file.new", &json!({})).unwrap();
    assert!(d.execute("board.tape", &json!({"x1": 0, "y1": 0, "x2": 100, "y2": 0})).is_err());
}

#[test]
fn a_double_click_on_an_image_on_a_board_crops_it() {
    let mut s = board();
    let layer = crate::image_crop_tests::image_layer(&mut s);
    s.execute("select.set", &json!({"ids": [layer]})).unwrap();
    crate::image_crop_tests::double_click(&mut s, 100.0, 75.0);
    let PaintKind::Image(img) = &node(&s, layer).fills[0].kind else { panic!("image fill") };
    assert_eq!(img.scale_mode, ImageScaleMode::Crop);
}
