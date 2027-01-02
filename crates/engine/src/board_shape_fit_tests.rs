//! Board shapes with text grow taller to fit their text and shrink back, never below the height
//! they were last given; one made shorter than its text by hand keeps that height until it is
//! fitted again. Text metrics depend on the fonts at hand, so these compare heights
//! with each other instead of with numbers.

use figcraft_doc::{BoardItem, NodeId, TextAutoResize};
use figcraft_geom::Rect;
use serde_json::json;

use crate::board::cuts_text;
use crate::board_tests::{board, drawn, id, node};
use crate::collab_live_tests::Room;
use crate::{EngineError, Session};

/// Text taller than a 160 × 80 shape's room: lines broken by hand at a large size. Without fonts
/// glyphs can measure nothing wide and line breaks nothing tall, but one line at `BIG` still
/// needs more room than the shape has.
const LONG: &str = "One\nshape\nholding\nmore\nlines\nthan\nits\noutline\nhas\nroom\nfor";
const BIG: f64 = 96.0;

/// A 160 × 80 shape at (0, 0): its id and its text's.
fn shape(s: &mut Session, kind: &str) -> (NodeId, NodeId) {
    let r = s.execute("board.shape", &json!({"x": 0, "y": 0, "width": 160, "height": 80, "shape": kind})).unwrap();
    (id(&r, "id"), id(&r, "text"))
}

/// Text `chars` at the shapes' default size.
fn write(s: &mut Session, text: NodeId, chars: &str) {
    s.execute("node.set", &json!({"id": text, "props": {"characters": chars, "fontSize": 16}})).unwrap();
}

/// Text that no longer fits.
fn fill(s: &mut Session, text: NodeId) {
    s.execute("node.set", &json!({"id": text, "props": {"characters": LONG, "fontSize": BIG}})).unwrap();
}

fn bounds(s: &Session, id: NodeId) -> Rect {
    s.doc().unwrap().world_bounds(id).unwrap()
}

fn top(s: &Session, id: NodeId) -> f64 {
    bounds(s, id).y0
}

fn cut(s: &Session, sh: NodeId) -> bool {
    cuts_text(s.doc().unwrap(), sh)
}

fn set_height(s: &Session, id: NodeId) -> Option<f64> {
    match node(s, id).board {
        Some(BoardItem::Shape { fit, .. }) => fit.set_height,
        other => panic!("not a shape: {other:?}"),
    }
}

/// The text sits inside the shape's box.
fn text_inside(s: &Session, sh: NodeId, text: NodeId) -> bool {
    let doc = s.doc().unwrap();
    let (b, t) = (doc.world_bounds(sh).unwrap(), doc.world_bounds(text).unwrap());
    t.y0 >= b.y0 - 1e-6 && t.y1 <= b.y1 + 1e-6
}

#[test]
fn a_shape_grows_down_to_fit_its_text_and_shrinks_back_to_its_height() {
    let mut s = board();
    let (sh, text) = shape(&mut s, "rectangle");
    write(&mut s, text, "short");
    assert_eq!((node(&s, sh).width, node(&s, sh).height), (160.0, 80.0), "a short text fits");
    fill(&mut s, text);
    let n = node(&s, sh);
    assert!(n.height > 80.0, "grows taller: {}", n.height);
    assert_eq!(n.width, 160.0, "keeps its width");
    assert_eq!(top(&s, sh), 0.0, "and its top");
    assert!(text_inside(&s, sh, text), "the text fits");
    assert_eq!(set_height(&s, sh), Some(80.0), "the height it was given is kept");
    let outline = node(&s, sh).children[0];
    assert_eq!(node(&s, outline).height, n.height, "the outline follows");
    write(&mut s, text, "short again");
    assert_eq!(node(&s, sh).height, 80.0, "back to the height it was given");
    assert_eq!(set_height(&s, sh), Some(80.0), "it keeps the height it was given");
    write(&mut s, text, "");
    assert_eq!(node(&s, sh).height, 80.0, "never below it");
}

#[test]
fn every_kind_of_shape_fits_its_text() {
    for kind in ["ellipse", "diamond", "triangle", "star", "plus", "speechBubble", "database", "umlClass", "erdEntity"] {
        let mut s = board();
        let (sh, text) = shape(&mut s, kind);
        fill(&mut s, text);
        assert!(node(&s, sh).height > 80.0, "{kind} grows");
        assert!(text_inside(&s, sh, text), "{kind}: the text fits");
    }
}

#[test]
fn a_resize_below_the_text_is_kept_and_cuts_the_text_off_until_it_is_fitted() {
    let mut s = board();
    let (sh, text) = shape(&mut s, "rectangle");
    fill(&mut s, text);
    let fit = node(&s, sh).height;
    s.execute("node.set", &json!({"id": sh, "props": {"height": 40}})).unwrap();
    assert_eq!(node(&s, sh).height, 40.0, "too short for its text: kept");
    assert!(cut(&s, sh), "the text is cut off");
    assert!(node(&s, text).kind.text().unwrap().truncates(), "with an ellipsis");
    assert!(text_inside(&s, sh, text), "inside the shape");
    write(&mut s, text, "more text that still needs more room than forty");
    fill(&mut s, text);
    assert_eq!(node(&s, sh).height, 40.0, "typing doesn't grow it");
    s.execute("board.fitShape", &json!({"ids": [sh]})).unwrap();
    assert_eq!(node(&s, sh).height, fit, "fitted: as tall as the text needs again");
    assert!(!cut(&s, sh));
    assert_eq!(node(&s, text).kind.text().unwrap().auto_resize, TextAutoResize::Height, "the text grows with its lines again");
    write(&mut s, text, "a");
    assert_eq!(node(&s, sh).height, 40.0, "and shrinks back to the height it was given");
    fill(&mut s, text);
    assert_eq!(node(&s, sh).height, fit, "typing grows it again");
    // A taller height than the text needs is kept as it is, and ends the cut-off.
    s.execute("node.set", &json!({"id": sh, "props": {"height": 40}})).unwrap();
    assert!(cut(&s, sh));
    s.execute("node.set", &json!({"id": sh, "props": {"height": fit + 300.0}})).unwrap();
    assert!(!cut(&s, sh));
    write(&mut s, text, "");
    assert_eq!(node(&s, sh).height, fit + 300.0);
}

#[test]
fn fit_shape_refuses_what_is_not_a_shape_with_text() {
    let mut s = board();
    let (sh, text) = shape(&mut s, "rectangle");
    let sticky = id(&s.execute("board.sticky", &json!({"x": 400, "y": 0})).unwrap(), "id");
    for bad in [json!([sticky]), json!([sh, text]), json!([999_999])] {
        assert!(s.execute("board.fitShape", &json!({"ids": bad})).is_err(), "{bad}");
    }
    let mut d = Session::new();
    d.execute("file.new", &json!({})).unwrap();
    assert!(matches!(d.execute("board.fitShape", &json!({"ids": [1]})), Err(EngineError::Disabled(..))), "not on a design file");
}

#[test]
fn round_and_diamond_shapes_grow_both_ways_and_shrink_back_to_exactly_where_they_were() {
    for kind in ["diamond", "ellipse", "rectangle", "roundedRectangle"] {
        let both = matches!(kind, "diamond" | "ellipse");
        let mut s = board();
        let (sh, text) = shape(&mut s, kind);
        s.execute("node.set", &json!({"id": sh, "props": {"x": 13.7, "y": 21.3}})).unwrap();
        let given = bounds(&s, sh);
        for _ in 0..3 {
            fill(&mut s, text);
            let grown = bounds(&s, sh);
            assert!(grown.y1 > given.y1, "{kind}: grows down");
            if both {
                assert!(grown.y0 < given.y0, "{kind}: and up");
                assert!((grown.center().y - given.center().y).abs() < 1e-6, "{kind}: about its centre");
            } else {
                assert_eq!(grown.y0, given.y0, "{kind}: its top stays put");
            }
            assert_eq!((grown.x0, grown.x1), (given.x0, given.x1), "{kind}: its sides stay put");
            write(&mut s, text, "Three words here");
            write(&mut s, text, "short");
            assert_eq!(bounds(&s, sh), given, "{kind}: back to exactly the box it was given");
        }
        // Moved while grown: it shrinks back where it was moved to.
        fill(&mut s, text);
        let y = node(&s, sh).transform.as_coeffs()[5];
        s.execute("node.set", &json!({"id": sh, "props": {"y": y + 100.0}})).unwrap();
        write(&mut s, text, "short");
        let back = bounds(&s, sh);
        assert!((back.y0 - (given.y0 + 100.0)).abs() < 1e-6, "{kind}: {back:?}");
    }
}

#[test]
fn a_wider_shape_keeps_its_height() {
    let mut s = board();
    let (sh, text) = shape(&mut s, "rectangle");
    fill(&mut s, text);
    let grown = node(&s, sh).height;
    s.execute("node.set", &json!({"id": sh, "props": {"width": 640}})).unwrap();
    assert_eq!(node(&s, sh).height, grown, "it doesn't shrink to its text");
    assert!(!cut(&s, sh));
}

#[test]
fn a_shape_type_with_a_smaller_text_room_needs_more_height() {
    let mut s = board();
    let (sh, text) = shape(&mut s, "rectangle");
    fill(&mut s, text);
    let rect = node(&s, sh).height;
    s.execute("board.setStyle", &json!({"ids": [sh], "shape": "star"})).unwrap();
    assert!(node(&s, sh).height > rect, "a star's room is smaller");
    assert_eq!(node(&s, sh).width, 160.0);
    assert!(text_inside(&s, sh, text));
    s.execute("board.setStyle", &json!({"ids": [sh], "shape": "rectangle"})).unwrap();
    assert_eq!(node(&s, sh).height, rect, "and back");
    assert_eq!(set_height(&s, sh), Some(80.0), "the height it was given stays through both");
}

#[test]
fn a_larger_text_size_grows_the_shape_and_undo_takes_it_back() {
    let mut s = board();
    let (sh, text) = shape(&mut s, "rectangle");
    write(&mut s, text, "Three words here");
    assert_eq!(node(&s, sh).height, 80.0);
    s.execute("board.setStyle", &json!({"ids": [sh], "fontSize": 64})).unwrap();
    assert!(node(&s, sh).height > 80.0, "taller at the extra large size");
    assert_eq!(node(&s, sh).width, 160.0);
    s.undo().unwrap();
    assert_eq!(node(&s, sh).height, 80.0, "undo");
    s.redo().unwrap();
    assert!(node(&s, sh).height > 80.0, "redo");
}

#[test]
fn a_connector_follows_the_grown_shape() {
    let mut s = board();
    let (sh, text) = shape(&mut s, "rectangle");
    let r = s.execute("board.connector", &json!({"from": sh, "to": {"x": 80, "y": 600}, "fromSide": "bottom"})).unwrap();
    let c = id(&r, "id");
    let start = drawn(&s, c)[0];
    fill(&mut s, text);
    let grown = drawn(&s, c)[0];
    assert!(grown.y > start.y, "the end on the bottom side moves down with it: {start:?} → {grown:?}");
    assert_eq!(grown.x, start.x);
}

#[test]
fn a_pasted_grown_shape_keeps_the_height_it_was_given() {
    let mut s = board();
    let (sh, text) = shape(&mut s, "rectangle");
    fill(&mut s, text);
    let grown = node(&s, sh).height;
    s.execute("edit.duplicate", &json!({"ids": [sh]})).unwrap();
    let copy = s.selection()[0];
    assert_ne!(copy, sh);
    assert_eq!(node(&s, copy).height, grown);
    assert_eq!(set_height(&s, copy), Some(80.0));
    let copy_text = crate::board::text_of(s.doc().unwrap(), copy).unwrap();
    write(&mut s, copy_text, "short");
    assert_eq!(node(&s, copy).height, 80.0, "shrinks back to the original's height");
}

#[test]
fn growth_is_capped_and_finite() {
    let mut s = board();
    let (sh, text) = shape(&mut s, "star");
    s.execute("node.set", &json!({"id": text, "props": {"characters": "word\n".repeat(500), "fontSize": 1000}})).unwrap();
    let h = node(&s, sh).height;
    assert!(h.is_finite() && h > 80.0 && h <= 100_000.0, "{h}");
    assert_eq!(node(&s, sh).width, 160.0);
}

#[test]
fn edits_in_a_live_session_end_with_the_same_heights() {
    let mut s = board();
    let (sh, text) = shape(&mut s, "rectangle");
    let mut room = Room::new(s.doc().unwrap().clone(), 2, 11);
    room.s(0).execute("node.set", &json!({"id": text, "props": {"characters": LONG, "fontSize": BIG}})).unwrap();
    room.settle();
    room.check();
    assert!(room.server.document().node(sh).unwrap().height > 80.0);
    assert_eq!(set_height(room.s(1), sh), Some(80.0), "the other person's copy keeps the height it was given");
    room.s(1).execute("node.set", &json!({"id": text, "props": {"characters": "short", "fontSize": 16}})).unwrap();
    room.settle();
    room.check();
    assert_eq!(room.server.document().node(sh).unwrap().height, 80.0);
}

#[test]
fn a_shape_shortened_by_hand_keeps_its_height_when_another_persons_grown_height_is_merged_in() {
    let mut s = board();
    let (sh, text) = shape(&mut s, "rectangle");
    fill(&mut s, text);
    let grown = node(&s, sh).height;
    s.execute("node.set", &json!({"id": sh, "props": {"height": 40}})).unwrap();
    assert!(cut(&s, sh));
    // A live session merges in another person's concurrent typing: the height their text grew the
    // shape to arrives on its own, this shape's fit (made shorter by hand) unchanged.
    let before = s.doc().unwrap().clone();
    let mut merged = before.clone();
    figcraft_layout::set_size(&mut merged, sh, 160.0, grown + 50.0);
    crate::normalize(&mut merged, &before);
    assert_eq!(merged.node(sh).unwrap().height, 40.0, "it stays as short as it was made");
    assert!(cuts_text(&merged, sh), "its text still cut off");
}

#[test]
fn text_growing_while_someone_else_changes_the_outline_keeps_the_height_it_was_given() {
    for seed in [3, 11, 29] {
        let mut s = board();
        let (sh, text) = shape(&mut s, "rectangle");
        let given = bounds(&s, sh);
        let mut room = Room::new(s.doc().unwrap().clone(), 2, seed);
        // At once: one person's text grows the shape, the other turns it into a diamond.
        room.s(0).execute("node.set", &json!({"id": text, "props": {"characters": LONG, "fontSize": BIG}})).unwrap();
        room.s(1).execute("board.setStyle", &json!({"ids": [sh], "shape": "diamond"})).unwrap();
        room.settle();
        room.check();
        assert!(room.server.document().node(sh).unwrap().height > 80.0, "seed {seed}: grown for the text");
        assert_eq!(set_height(room.s(1), sh), Some(80.0), "seed {seed}: the height it was given is kept");
        room.s(1).execute("node.set", &json!({"id": text, "props": {"characters": "short", "fontSize": 16}})).unwrap();
        room.settle();
        room.check();
        assert_eq!(room.server.document().node(sh).unwrap().height, 80.0, "seed {seed}: back to the height it was given");
        assert_eq!(room.server.document().world_bounds(sh).unwrap(), given, "seed {seed}: and to its box");
    }
}

#[test]
fn a_shape_saved_before_heights_were_kept_loads_as_tall_as_it_is() {
    let item: BoardItem = serde_json::from_value(json!({"type": "shape", "shape": "diamond"})).unwrap();
    assert!(matches!(item, BoardItem::Shape { fit, .. } if fit.is_unset()));
    let mut s = board();
    let (sh, text) = shape(&mut s, "rectangle");
    fill(&mut s, text);
    let saved = serde_json::to_value(node(&s, sh).board).unwrap();
    assert_eq!(saved["fit"]["setHeight"], json!(80.0));
}

#[test]
fn blank_lines_take_room_too() {
    let mut s = board();
    let (sh, text) = shape(&mut s, "rectangle");
    s.execute("node.set", &json!({"id": text, "props": {"characters": " \n".repeat(10), "fontSize": BIG}})).unwrap();
    assert!(node(&s, sh).height > 80.0, "grows for lines with nothing on them");
    assert!(text_inside(&s, sh, text));
}

#[test]
fn a_resize_close_to_the_fitted_height_is_still_the_height_given() {
    let mut s = board();
    let (sh, text) = shape(&mut s, "rectangle");
    fill(&mut s, text);
    let given = node(&s, sh).height + 0.25;
    s.execute("node.set", &json!({"id": sh, "props": {"height": given}})).unwrap();
    assert_eq!(node(&s, sh).height, given);
    write(&mut s, text, "short");
    assert_eq!(node(&s, sh).height, given, "the shape keeps the height it was given, not the one before");
}

#[test]
fn a_resize_a_little_below_the_text_is_kept_too() {
    let mut s = board();
    let (sh, text) = shape(&mut s, "rectangle");
    fill(&mut s, text);
    let given = node(&s, sh).height - 0.25;
    s.execute("node.set", &json!({"id": sh, "props": {"height": given}})).unwrap();
    assert_eq!(node(&s, sh).height, given, "a quarter below what the text needs is still the height given");
    assert!(cut(&s, sh), "the text is cut off");
    fill(&mut s, text);
    assert_eq!(node(&s, sh).height, given, "typing doesn't grow it");
}

#[test]
fn a_height_set_to_the_one_a_grown_shape_has_is_the_one_it_keeps() {
    let mut s = board();
    let (sh, text) = shape(&mut s, "rectangle");
    fill(&mut s, text);
    let grown = node(&s, sh).height;
    assert_eq!(set_height(&s, sh), Some(80.0));
    s.execute("node.set", &json!({"id": sh, "props": {"height": grown}})).unwrap();
    assert_eq!(node(&s, sh).height, grown);
    assert_eq!(set_height(&s, sh), Some(grown), "the height set is the one given now");
    write(&mut s, text, "short");
    assert_eq!(node(&s, sh).height, grown, "it doesn't shrink below the height set");
    assert!(!cut(&s, sh));
}

#[test]
fn changing_the_outline_back_and_forth_leaves_the_shape_where_it_was_given() {
    let mut s = board();
    let (sh, text) = shape(&mut s, "rectangle");
    s.execute("node.set", &json!({"id": sh, "props": {"x": 13.7, "y": 21.3}})).unwrap();
    let given = bounds(&s, sh);
    fill(&mut s, text);
    let rect = bounds(&s, sh);
    assert_eq!(rect.y0, given.y0, "a rectangle grows down");
    let restyle = |s: &mut Session, kind: &str| {
        s.execute("board.setStyle", &json!({"ids": [sh], "shape": kind})).unwrap();
        bounds(s, sh)
    };
    let diamond = restyle(&mut s, "diamond");
    assert!((diamond.center().y - given.center().y).abs() < 1e-6, "a diamond grows about the given box's centre: {diamond:?}");
    for round in 0..4 {
        assert_eq!(restyle(&mut s, "rectangle"), rect, "round {round}: the rectangle is where it was");
        assert_eq!(restyle(&mut s, "diamond"), diamond, "round {round}: the diamond is where it was");
    }
    write(&mut s, text, "short");
    assert_eq!(bounds(&s, sh), given, "and it shrinks back to exactly the box it was given");
}

#[test]
fn text_set_to_truncate_is_left_as_it_is() {
    let mut s = board();
    let (sh, text) = shape(&mut s, "rectangle");
    s.execute("node.set", &json!({"id": text, "props": {"textAutoResize": "truncate"}})).unwrap();
    fill(&mut s, text);
    let truncates = |s: &Session| node(s, text).kind.text().unwrap().auto_resize == TextAutoResize::Truncate;
    assert!(truncates(&s), "the text still truncates");
    assert_eq!(node(&s, sh).height, 80.0, "and the shape doesn't grow for it");
    s.execute("node.set", &json!({"id": sh, "props": {"width": 240}})).unwrap();
    assert!(truncates(&s), "a resize keeps it");
    assert!(!cut(&s, sh), "it isn't cut off by the shape");
}

#[test]
fn a_shape_whose_width_an_auto_layout_changes_fits_its_text_at_that_width() {
    const WORDS: &str = "Several words that wrap onto more lines the narrower the shape is";
    let mut s = board();
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 480, "height": 600})).unwrap(), "id");
    let r = s.execute("board.shape", &json!({"x": 0, "y": 0, "width": 160, "height": 80, "shape": "rectangle", "parent": f})).unwrap();
    let (sh, text) = (id(&r, "id"), id(&r, "text"));
    s.execute("layout.add", &json!({"ids": [f]})).unwrap();
    s.execute("node.set", &json!({"id": f, "props": {"layoutMode": "vertical", "sizingH": "fixed", "width": 480, "padding": 0}})).unwrap();
    s.execute("node.set", &json!({"id": sh, "props": {"sizingH": "fill"}})).unwrap();
    s.execute("node.set", &json!({"id": text, "props": {"characters": WORDS, "fontSize": 24}})).unwrap();
    assert_eq!(node(&s, sh).width, 480.0, "the layout makes it as wide as the frame");
    let wide = node(&s, sh).height;
    // The same text in a shape made 120 wide: the height the narrow one needs (with the fonts at
    // hand; without them every width needs the same).
    let r = s.execute("board.shape", &json!({"x": 600, "y": 0, "width": 120, "height": 80, "shape": "rectangle"})).unwrap();
    s.execute("node.set", &json!({"id": id(&r, "text"), "props": {"characters": WORDS, "fontSize": 24}})).unwrap();
    let narrow = node(&s, id(&r, "id")).height;
    s.execute("node.set", &json!({"id": f, "props": {"width": 120}})).unwrap();
    assert_eq!(node(&s, sh).width, 120.0, "the layout narrows it");
    assert_eq!(node(&s, sh).height, narrow, "and it fits its text at that width");
    assert!(text_inside(&s, sh, text));
    s.execute("node.set", &json!({"id": f, "props": {"width": 480}})).unwrap();
    assert_eq!(node(&s, sh).height, wide, "wider again, it shrinks back");
}
