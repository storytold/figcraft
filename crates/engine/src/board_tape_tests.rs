//! Washi tape on boards: a strip laid by `board.tape` or the tape tool runs from where it
//! starts to where it ends, turned to match, lets what is under it show, recolours, changes its
//! pattern (a picture too), lengthens from its ends, saves, and refuses bad input; and an image on
//! a board crops with a double-click as in design files.

use figcraft_color::{ImageScaleMode, PaintKind};
use figcraft_doc::{BoardItem, NodeId, TapePattern};
use figcraft_geom::Point;
use serde_json::json;

use crate::Session;
use crate::board_tests::{board, id, node};
use crate::tools::{Handle, PointerEvent, PointerKind, ToolId};

fn near(a: Point, b: Point) -> bool {
    (a - b).hypot() < 1e-6
}

/// Where tape `t` starts and ends on the page: the middles of its short ends.
fn ends(s: &Session, t: NodeId) -> (Point, Point) {
    let doc = s.doc().unwrap();
    let (n, m) = (doc.node(t).unwrap(), doc.world_transform(t));
    (m * Point::new(0.0, n.height / 2.0), m * Point::new(n.width, n.height / 2.0))
}

/// Whether a click's piece of tape is about as long as the tape is thick.
fn squarish(s: &Session, t: NodeId) -> bool {
    let (a, b) = ends(s, t);
    let thick = node(s, t).height;
    (a - b).hypot() > thick / 2.0 && (a - b).hypot() < thick * 2.0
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
        assert!(near(start, Point::from(a)) && near(end, Point::from(b)), "{a:?} → {b:?}: {start:?} → {end:?}");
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
    assert!(near(a, Point::new(10.0, 10.0)) && near(b, Point::new(10.0, 310.0)), "{a:?} → {b:?}");
    assert!(matches!(node(&s, t[0]).board, Some(BoardItem::Tape { pattern: TapePattern::Grid, .. })));
    assert_eq!(s.ds().unwrap().history.undo.len(), steps + 1, "one undo step");
    // The tool stays for the next strip; a click lays a short piece, level, its middle at the click.
    assert_eq!(s.tool.tool, ToolId::Tape);
    s.pointer(&PointerEvent::at(PointerKind::Down, 500.0, 50.0, 1.0)).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Up, 500.0, 50.0, 1.0)).unwrap();
    let click = *tapes(&s).iter().find(|i| !t.contains(i)).expect("a click lays tape");
    let (a, b) = ends(&s, click);
    assert!(b.x > a.x && (a.y - 50.0).abs() < 1e-6 && (b.y - 50.0).abs() < 1e-6, "{a:?} → {b:?}");
    assert!(squarish(&s, click), "about as long as thick: {a:?} → {b:?}");
    assert!(near(a.midpoint(b), Point::new(500.0, 50.0)));
    assert_eq!(s.tool.tool, ToolId::Tape, "still laying tape");
    s.escape().unwrap();
    assert_eq!(s.tool.tool, ToolId::Move, "Escape goes back to selecting");
    s.execute("edit.undo", &json!({})).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(tapes(&s).is_empty(), "undo takes both away");
}

#[test]
fn a_drag_shorter_than_the_shortest_strip_at_high_zoom_lays_one_like_a_click() {
    let mut s = board();
    s.execute("tool.tape", &json!({})).unwrap();
    // 10 screen pixels at 20× zoom: a drag, but half a unit on the page.
    s.pointer(&PointerEvent::at(PointerKind::Down, 50.0, 50.0, 20.0)).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Move, 50.5, 50.0, 20.0)).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Up, 50.5, 50.0, 20.0)).unwrap();
    let t = tapes(&s);
    assert_eq!(t.len(), 1);
    let (a, b) = ends(&s, t[0]);
    assert!(near(a.midpoint(b), Point::new(50.0, 50.0)) && squarish(&s, t[0]), "{a:?} → {b:?}");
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
    let fills = |s: &Session, ids: &[NodeId]| ids.iter().map(|k| node(s, *k).fills.clone()).collect::<Vec<_>>();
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

#[test]
fn w_picks_the_tape_tool_on_boards() {
    use crate::keymap::{Context, Platform, lookup, parse};
    let (mods, key) = parse("W").unwrap();
    for p in [Platform::Mac, Platform::Other] {
        assert_eq!(lookup(p, Context::Canvas, key, mods).map(|b| b.id), Some("tool.tape"), "{p:?}");
    }
    let mut s = board();
    s.execute("tool.tape", &json!({})).unwrap();
    assert_eq!(s.tool.tool, ToolId::Tape);
}

/// How many segments the print of tape `t` is drawn with (none without a print).
fn print_pieces(s: &Session, t: NodeId) -> usize {
    let Some(BoardItem::Tape { print: Some(k), .. }) = node(s, t).board else { return 0 };
    match &node(s, k).kind {
        figcraft_doc::NodeKind::Vector { network } => network.segments.len(),
        _ => 0,
    }
}

#[test]
fn dragging_a_tape_end_lengthens_it_along_its_own_line_only() {
    let mut s = board();
    let t = id(&s.execute("board.tape", &json!({"x1": 100, "y1": 100, "x2": 260, "y2": 220, "pattern": "stripes"})).unwrap(), "id");
    let (a, b) = ends(&s, t);
    let (thick, pieces) = (node(&s, t).height, print_pieces(&s, t));
    let doc = s.doc().unwrap();
    // One handle at each end, none on the corners.
    for end in [a, b] {
        assert!(matches!(crate::tools::handle_at(doc, &[t], end, 1.0), Some(Handle::Edge(_))), "{end:?}");
    }
    let corners = crate::tools::selection_box(doc, &[t]).unwrap();
    assert!(corners.iter().all(|c| !matches!(crate::tools::handle_at(doc, &[t], *c, 1.0), Some(Handle::Corner(_)))));
    // Out along the line and sideways too: only the length changes.
    let along = (b - a) / (b - a).hypot();
    let side = figcraft_geom::Vec2::new(-along.y, along.x);
    let to = b + along * 100.0 + side * 40.0;
    s.pointer(&PointerEvent::at(PointerKind::Down, b.x, b.y, 1.0)).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Move, to.x, to.y, 1.0)).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Up, to.x, to.y, 1.0)).unwrap();
    let (a2, b2) = ends(&s, t);
    assert!(near(a, a2), "the other end stays: {a:?} → {a2:?}");
    assert!((b2 - a).hypot() > (b - a).hypot() + 50.0, "longer");
    assert!((b2 - a).cross(along).abs() < 1e-6, "on its own line: {b2:?}");
    assert!((node(&s, t).height - thick).abs() < 1e-9, "as thick as before");
    assert!(print_pieces(&s, t) > pieces, "the print repeats further rather than stretching");
}

#[test]
fn a_strip_resized_far_past_the_longest_keeps_its_print_bounded() {
    let mut s = board();
    let mut longest = Vec::new();
    for name in ["stripes", "dots", "grid"] {
        let t = id(&s.execute("board.tape", &json!({"x1": 0, "y1": 0, "x2": 10000, "y2": 0, "pattern": name})).unwrap(), "id");
        longest.push(print_pieces(&s, t));
        // Far longer and thicker than a strip can be laid: the print spaces out instead of growing.
        for (w, h) in [(1e9, 32.0), (10000.0, 1e9), (1e9, 1e9)] {
            s.execute("node.set", &json!({"id": t, "props": {"width": w, "height": h}})).unwrap();
            assert_eq!((node(&s, t).width, node(&s, t).height), (w, h), "{name} resized");
            let pieces = print_pieces(&s, t);
            // (Dots as big as the strip is thick may not fit along it at all.)
            assert!(pieces <= longest.last().unwrap() * 2 && (pieces > 0 || h > w), "{name} at {w} × {h}: {pieces} pieces");
        }
    }
    // Changing the pattern of a strip that size is bounded the same way.
    let cap = longest.iter().max().unwrap() * 2;
    let t = tapes(&s)[0];
    for name in ["dots", "grid", "stripes"] {
        s.execute("board.setTapePattern", &json!({"ids": [t], "pattern": name})).unwrap();
        assert!(print_pieces(&s, t) <= cap, "{name}: {} pieces", print_pieces(&s, t));
    }
}

#[test]
fn the_tape_tool_chosen_again_mid_drag_is_refused_and_the_strip_still_lays() {
    let mut s = board();
    s.execute("tool.tape", &json!({"pattern": "dots", "color": "blue"})).unwrap();
    let steps = s.ds().unwrap().history.undo.len();
    s.pointer(&PointerEvent::at(PointerKind::Down, 10.0, 10.0, 1.0)).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Move, 200.0, 10.0, 1.0)).unwrap();
    let kept = (s.tool.board.tape, s.tool.board.tape_color);
    assert!(s.execute("tool.tape", &json!({"pattern": "grid", "color": "green"})).is_err());
    assert!(s.execute("tool.tape", &json!({})).is_err());
    assert_eq!((s.tool.board.tape, s.tool.board.tape_color), kept, "the tool's choices stay");
    assert!(matches!(s.tool.gesture, crate::tools::Gesture::Tape { .. }) && s.ds().unwrap().interaction.is_some(), "the drag goes on");
    s.pointer(&PointerEvent::at(PointerKind::Up, 300.0, 10.0, 1.0)).unwrap();
    let t = tapes(&s);
    assert_eq!(t.len(), 1, "letting go lays the strip");
    let (a, b) = ends(&s, t[0]);
    assert!(near(a, Point::new(10.0, 10.0)) && near(b, Point::new(300.0, 10.0)), "{a:?} → {b:?}");
    assert!(matches!(node(&s, t[0]).board, Some(BoardItem::Tape { pattern: TapePattern::Dots, .. })));
    assert!(s.ds().unwrap().interaction.is_none());
    assert_eq!(s.ds().unwrap().history.undo.len(), steps + 1, "one undo step");
    // A later edit keeps its own step, and undo takes them away in turn.
    let sticky = id(&s.execute("board.sticky", &json!({"x": 0, "y": 200})).unwrap(), "id");
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(s.doc().unwrap().node(sticky).is_none() && tapes(&s).len() == 1);
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(tapes(&s).is_empty());
}

#[test]
fn switching_tools_during_a_tape_drag_drops_the_strip_and_keeps_edits_made_meanwhile() {
    let mut s = board();
    s.execute("tool.tape", &json!({})).unwrap();
    let steps = s.ds().unwrap().history.undo.len();
    s.pointer(&PointerEvent::at(PointerKind::Down, 10.0, 10.0, 1.0)).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Move, 300.0, 10.0, 1.0)).unwrap();
    assert_eq!(tapes(&s).len(), 1, "previewed");
    // An edit accepted during the drag, then another tool.
    let during = id(&s.execute("board.sticky", &json!({"x": 0, "y": 400})).unwrap(), "id");
    s.execute("tool.sticky", &json!({})).unwrap();
    assert!(tapes(&s).is_empty(), "the unfinished strip goes");
    assert!(s.ds().unwrap().interaction.is_none(), "and its interaction with it");
    assert!(s.doc().unwrap().node(during).is_some(), "the edit made during the drag stays");
    let after = id(&s.execute("board.sticky", &json!({"x": 0, "y": 200})).unwrap(), "id");
    s.pointer(&PointerEvent::at(PointerKind::Up, 300.0, 10.0, 1.0)).unwrap();
    assert!(tapes(&s).is_empty(), "letting go lays nothing");
    assert!(s.doc().unwrap().node(during).is_some() && s.doc().unwrap().node(after).is_some(), "both edits stay");
    assert_eq!(s.ds().unwrap().history.undo.len(), steps + 2, "each its own undo step");
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(s.doc().unwrap().node(after).is_none() && s.doc().unwrap().node(during).is_some(), "undo takes the later away");
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(s.doc().unwrap().node(during).is_none() && tapes(&s).is_empty(), "then the one made during the drag");
}

#[test]
fn an_edit_made_during_a_tape_drag_stays_as_the_pointer_moves_and_lets_go() {
    let mut s = board();
    s.execute("tool.tape", &json!({})).unwrap();
    let steps = s.ds().unwrap().history.undo.len();
    s.pointer(&PointerEvent::at(PointerKind::Down, 10.0, 10.0, 1.0)).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Move, 100.0, 10.0, 1.0)).unwrap();
    let during = id(&s.execute("board.sticky", &json!({"x": 0, "y": 400})).unwrap(), "id");
    for x in [200.0, 250.0] {
        s.pointer(&PointerEvent::at(PointerKind::Move, x, 10.0, 1.0)).unwrap();
        assert!(s.doc().unwrap().node(during).is_some(), "the edit stays as the strip follows the pointer");
        assert_eq!(tapes(&s).len(), 1, "one strip shown");
    }
    s.pointer(&PointerEvent::at(PointerKind::Up, 300.0, 10.0, 1.0)).unwrap();
    assert!(s.doc().unwrap().node(during).is_some(), "and once the strip is laid");
    let t = tapes(&s);
    assert_eq!(t.len(), 1, "the strip laid, the one shown gone");
    let (a, b) = ends(&s, t[0]);
    assert!(near(a, Point::new(10.0, 10.0)) && near(b, Point::new(300.0, 10.0)), "{a:?} → {b:?}");
    assert!(s.ds().unwrap().interaction.is_none());
    assert_eq!(s.ds().unwrap().history.undo.len(), steps + 2, "the edit and the strip, a step each");
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(tapes(&s).is_empty() && s.doc().unwrap().node(during).is_some(), "undo takes the strip away first");
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(s.doc().unwrap().node(during).is_none(), "then the edit");
    // Escape mid-drag takes away the strip shown, not an edit made meanwhile.
    s.pointer(&PointerEvent::at(PointerKind::Down, 10.0, 100.0, 1.0)).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Move, 200.0, 100.0, 1.0)).unwrap();
    let kept = id(&s.execute("board.sticky", &json!({"x": 0, "y": 600})).unwrap(), "id");
    s.escape().unwrap();
    assert!(tapes(&s).is_empty() && s.doc().unwrap().node(kept).is_some() && s.ds().unwrap().interaction.is_none());
    s.pointer(&PointerEvent::at(PointerKind::Up, 200.0, 100.0, 1.0)).unwrap();
    assert!(tapes(&s).is_empty() && s.doc().unwrap().node(kept).is_some(), "letting go after Escape lays nothing");
}

/// Press with the tape tool at `(x, y)` and drag to `x + 200`.
fn start_drag(s: &mut Session, x: f64, y: f64) {
    s.pointer(&PointerEvent::at(PointerKind::Down, x, y, 1.0)).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Move, x + 200.0, y, 1.0)).unwrap();
    assert_eq!(tapes(s).len(), 1, "previewed");
}

/// The drag is over: no gesture, no interaction, and moving and letting go lay nothing.
fn drag_is_over(s: &mut Session, x: f64, y: f64) {
    assert!(!matches!(s.tool.gesture, crate::tools::Gesture::Tape { .. }) && s.ds().unwrap().interaction.is_none());
    s.pointer(&PointerEvent::at(PointerKind::Move, x + 250.0, y, 1.0)).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Up, x + 300.0, y, 1.0)).unwrap();
    assert!(tapes(s).is_empty(), "letting go after undo or redo lays nothing");
    assert!(s.ds().unwrap().interaction.is_none());
}

#[test]
fn undo_during_a_tape_drag_with_no_history_takes_the_strip_shown_away() {
    let mut s = board();
    s.execute("tool.tape", &json!({})).unwrap();
    let steps = s.ds().unwrap().history.undo.len();
    let before = s.doc().unwrap().clone();
    start_drag(&mut s, 10.0, 10.0);
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(tapes(&s).is_empty(), "the strip shown goes");
    assert_eq!(*s.doc().unwrap(), before, "nothing else changed");
    assert_eq!(s.ds().unwrap().history.undo.len(), steps);
    drag_is_over(&mut s, 10.0, 10.0);
    // The tool still lays the next strip.
    s.pointer(&PointerEvent::at(PointerKind::Down, 10.0, 100.0, 1.0)).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Up, 210.0, 100.0, 1.0)).unwrap();
    assert_eq!(tapes(&s).len(), 1);
    assert_eq!(s.ds().unwrap().history.undo.len(), steps + 1);
}

#[test]
fn undo_and_redo_during_a_tape_drag_go_through_history_without_the_strip_shown() {
    let mut s = board();
    let sticky = id(&s.execute("board.sticky", &json!({"x": 0, "y": 400})).unwrap(), "id");
    s.execute("tool.tape", &json!({})).unwrap();
    start_drag(&mut s, 10.0, 10.0);
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(s.doc().unwrap().node(sticky).is_none(), "undo takes the last step back");
    assert!(tapes(&s).is_empty(), "and the strip shown goes");
    drag_is_over(&mut s, 10.0, 10.0);
    start_drag(&mut s, 10.0, 10.0);
    s.execute("edit.redo", &json!({})).unwrap();
    assert!(s.doc().unwrap().node(sticky).is_some(), "redo brings it back");
    assert!(tapes(&s).is_empty());
    drag_is_over(&mut s, 10.0, 10.0);
    // An edit made during the drag is the step undo takes back.
    start_drag(&mut s, 10.0, 10.0);
    let during = id(&s.execute("board.sticky", &json!({"x": 0, "y": 600})).unwrap(), "id");
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(s.doc().unwrap().node(during).is_none() && s.doc().unwrap().node(sticky).is_some() && tapes(&s).is_empty());
    drag_is_over(&mut s, 10.0, 10.0);
    s.execute("edit.redo", &json!({})).unwrap();
    assert!(s.doc().unwrap().node(during).is_some() && tapes(&s).is_empty(), "and redo brings it back");
}

/// The strip shown by the tape drag under way.
fn shown(s: &Session) -> NodeId {
    match s.tool.gesture {
        crate::tools::Gesture::Tape { preview: Some(p), .. } => p,
        _ => panic!("a tape drag showing a strip"),
    }
}

#[test]
fn a_tape_drag_ends_in_its_own_document_and_leaves_another_boards_tape_with_the_same_id() {
    let mut s = board();
    let first = s.active;
    // A second board with strips of its own, then back to the first.
    s.execute("file.newBoard", &json!({"name": "Other"})).unwrap();
    let (second, other) = (s.active, s.ds().unwrap().uid);
    for i in 0..3 {
        s.execute("board.tape", &json!({"x1": 0, "y1": i * 100, "x2": 200, "y2": i * 100})).unwrap();
    }
    let theirs = tapes(&s);
    let other_steps = s.ds().unwrap().history.undo.len();
    s.execute("doc.switch", &json!({"index": first})).unwrap();
    s.execute("tool.tape", &json!({})).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Down, 10.0, 10.0, 1.0)).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Move, 300.0, 10.0, 1.0)).unwrap();
    let p = shown(&s);
    assert!(theirs.contains(&p), "the strip shown has the id of a strip on the other board: {p:?} in {theirs:?}");
    let other_steps_now = |s: &Session| s.docs.iter().find(|d| d.uid == other).unwrap().history.undo.len();
    // Another tab chosen mid-drag: the drag ends on its own board, the other board is untouched.
    s.execute("doc.switch", &json!({"index": second})).unwrap();
    assert!(!matches!(s.tool.gesture, crate::tools::Gesture::Tape { .. }));
    assert_eq!(tapes(&s), theirs, "the other board keeps its strips");
    s.pointer(&PointerEvent::at(PointerKind::Up, 300.0, 10.0, 1.0)).unwrap();
    assert_eq!(tapes(&s), theirs, "letting go there lays nothing");
    assert_eq!(s.ds().unwrap().history.undo.len(), other_steps);
    s.execute("doc.switch", &json!({"index": first})).unwrap();
    assert!(tapes(&s).is_empty() && s.ds().unwrap().interaction.is_none(), "the first board has no strip left over");
    // The shown document changed without a command: letting go ends the drag where it began.
    s.pointer(&PointerEvent::at(PointerKind::Down, 10.0, 10.0, 1.0)).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Move, 300.0, 10.0, 1.0)).unwrap();
    assert!(theirs.contains(&shown(&s)));
    s.active = second;
    s.pointer(&PointerEvent::at(PointerKind::Up, 300.0, 10.0, 1.0)).unwrap();
    assert_eq!(tapes(&s), theirs, "the other board keeps its strips and gets none");
    assert_eq!(other_steps_now(&s), other_steps);
    s.active = first;
    assert!(tapes(&s).is_empty() && s.ds().unwrap().interaction.is_none());
}

#[test]
fn a_layer_put_inside_the_strip_shown_stays_when_the_strip_goes() {
    // Moving on, letting go and Escape each take the strip shown away.
    for end in ["move", "up", "escape"] {
        let mut s = board();
        s.execute("tool.tape", &json!({})).unwrap();
        s.pointer(&PointerEvent::at(PointerKind::Down, 10.0, 10.0, 1.0)).unwrap();
        s.pointer(&PointerEvent::at(PointerKind::Move, 300.0, 10.0, 1.0)).unwrap();
        let p = shown(&s);
        let page = node(&s, p).parent.unwrap();
        let r = id(&s.execute("shape.rectangle", &json!({"x": 20, "y": 4, "width": 30, "height": 10, "parent": p})).unwrap(), "id");
        let at = s.doc().unwrap().world_transform(r);
        match end {
            "move" => s.pointer(&PointerEvent::at(PointerKind::Move, 320.0, 10.0, 1.0)).unwrap(),
            "up" => s.pointer(&PointerEvent::at(PointerKind::Up, 300.0, 10.0, 1.0)).unwrap(),
            _ => s.escape().unwrap(),
        }
        let doc = s.doc().unwrap();
        assert!(doc.node(p).is_none(), "{end}: the strip shown goes");
        let n = doc.node(r).unwrap_or_else(|| panic!("{end}: the layer put inside stays"));
        assert_eq!(n.parent, Some(page), "{end}: on the page, where the strip was");
        assert!((doc.world_transform(r).translation() - at.translation()).hypot() < 1e-6, "{end}: in its place");
        if end == "move" {
            assert_eq!(tapes(&s).len(), 1, "a new strip shown");
            s.pointer(&PointerEvent::at(PointerKind::Up, 320.0, 10.0, 1.0)).unwrap();
            assert!(s.doc().unwrap().node(r).is_some(), "and still once the strip is laid");
        }
        assert!(s.ds().unwrap().interaction.is_none(), "{end}");
    }
}

/// A small PNG, base64 as `data` takes it.
fn picture() -> String {
    use base64::Engine as _;
    let img = image::RgbaImage::from_pixel(8, 16, image::Rgba([20, 120, 220, 255]));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    base64::engine::general_purpose::STANDARD.encode(out.into_inner())
}

fn pattern(s: &Session, t: NodeId) -> TapePattern {
    match node(s, t).board {
        Some(BoardItem::Tape { pattern, .. }) => pattern,
        _ => panic!("tape"),
    }
}

#[test]
fn a_placed_strip_changes_its_pattern_and_keeps_its_colour() {
    let mut s = board();
    let t = id(&s.execute("board.tape", &json!({"x1": 0, "y1": 0, "x2": 300, "y2": 0, "pattern": "dots", "color": "green"})).unwrap(), "id");
    let outline = |s: &Session| {
        let Some(BoardItem::Tape { outline: Some(o), .. }) = node(s, t).board else { panic!("an outline") };
        node(s, o).fills.clone()
    };
    let colour = outline(&s);
    for (name, want, printed) in [("stripes", TapePattern::Stripes, true), ("plain", TapePattern::Plain, false), ("grid", TapePattern::Grid, true)] {
        let r = s.execute("board.setTapePattern", &json!({"pattern": name})).unwrap();
        assert_eq!(r["ids"], json!([t]), "the selected strip");
        assert_eq!(pattern(&s, t), want);
        assert_eq!(print_pieces(&s, t) > 0, printed, "{name}");
        assert_eq!(outline(&s), colour, "{name} keeps the colour");
        assert!(node(&s, t).opacity < 1.0, "{name} stays see-through");
    }
    // A picture, tiled along the strip.
    s.execute("board.setTapePattern", &json!({"ids": [t], "pattern": "image", "data": picture()})).unwrap();
    assert_eq!(pattern(&s, t), TapePattern::Image);
    let Some(BoardItem::Tape { print: Some(k), .. }) = node(&s, t).board else { panic!("a print") };
    assert!(matches!(&node(&s, k).fills[..], [f] if matches!(&f.kind, PaintKind::Image(i) if i.scale_mode == ImageScaleMode::Tile)));
    // Recolouring leaves the picture.
    s.execute("board.setColor", &json!({"ids": [t], "color": "blue"})).unwrap();
    assert!(matches!(node(&s, k).fills[0].kind, PaintKind::Image(_)));
    // A strip laid with a picture.
    let r = s.execute("board.tape", &json!({"x1": 0, "y1": 100, "x2": 200, "y2": 100, "pattern": "image", "data": picture()})).unwrap();
    assert_eq!(pattern(&s, id(&r, "id")), TapePattern::Image);
    // Each change is one undo step.
    for _ in 0..3 {
        s.execute("edit.undo", &json!({})).unwrap();
    }
    assert_eq!(pattern(&s, t), TapePattern::Grid);
}

#[test]
fn changing_a_tape_pattern_refuses_bad_input() {
    let mut s = board();
    let t = id(&s.execute("board.tape", &json!({"x1": 0, "y1": 0, "x2": 300, "y2": 0, "pattern": "dots"})).unwrap(), "id");
    let sticky = id(&s.execute("board.sticky", &json!({"x": 0, "y": 200})).unwrap(), "id");
    for p in [
        json!({"ids": [t]}),
        json!({"ids": [t], "pattern": "tartan"}),
        json!({"ids": [sticky], "pattern": "grid"}),
        json!({"ids": [t], "pattern": "image"}),
        json!({"ids": [t], "pattern": "image", "data": "bm90IGFuIGltYWdl"}),
    ] {
        assert!(s.execute("board.setTapePattern", &p).is_err(), "{p}");
    }
    assert_eq!(pattern(&s, t), TapePattern::Dots, "unchanged");
    assert!(s.execute("tool.tape", &json!({"pattern": "image"})).is_err(), "the tool lays only drawn patterns");
    let mut d = Session::new();
    d.execute("file.new", &json!({})).unwrap();
    assert!(d.execute("board.setTapePattern", &json!({"pattern": "grid"})).is_err());
}
