//! Board shapes: every outline stays in its box with room for text, and files keep reading the
//! shapes they saved.

use figcraft_geom::Shape;
use figcraft_geom::kurbo::PathEl;
use serde_json::json;

use crate::{BoardShape, ShapeSet};

#[test]
fn every_shape_has_its_own_id_and_a_name() {
    let every: Vec<BoardShape> = BoardShape::every().collect();
    for (i, b) in every.iter().copied().enumerate() {
        assert_eq!(BoardShape::from_id(b.id()), Some(b));
        assert!(!b.label().is_empty());
        assert!(every[..i].iter().all(|o| o.id() != b.id() && o.label() != b.label()), "{}", b.id());
        // The name saved in a file is the id the commands take.
        assert_eq!(serde_json::to_value(b).unwrap(), json!(b.id()));
    }
}

#[test]
fn outlines_fill_their_box_and_leave_room_for_text() {
    for (w, h) in [(160.0, 160.0), (240.0, 80.0), (12.0, 300.0)] {
        for b in BoardShape::every() {
            let path = b.path(w, h);
            let r = path.bounding_box();
            let name = b.id();
            assert!(r.x0 >= -1e-6 && r.y0 >= -1e-6 && r.x1 <= w + 1e-6 && r.y1 <= h + 1e-6, "{name} leaves its {w}×{h} box: {r:?}");
            assert!(r.width() > w * 0.9 && r.height() > h * 0.75, "{name} doesn't fill its {w}×{h} box: {r:?}");
            assert!(path.area().abs() > w * h * 0.2, "{name} has little to fill");
        }
    }
    for b in BoardShape::every() {
        let [t, r, bottom, l] = b.text_insets();
        assert!(t + bottom < 0.9 && l + r < 0.9, "{} leaves no room for text", b.id());
    }
}

#[test]
fn the_flowchart_symbols_draw_lines_inside_them() {
    for b in [
        BoardShape::Database,
        BoardShape::Queue,
        BoardShape::MultipleDocuments,
        BoardShape::File,
        BoardShape::Folder,
        BoardShape::PredefinedProcess,
        BoardShape::InternalStorage,
        BoardShape::SummingJunction,
        BoardShape::Or,
    ] {
        assert!(b.path(160.0, 160.0).segments().count() > 4, "{}", b.id());
        // The lines are open: the outline closes once.
        let closes = b.path(160.0, 160.0).elements().iter().filter(|e| matches!(e, PathEl::ClosePath)).count();
        assert_eq!(closes, 1, "{}", b.id());
    }
}

/// The shapes older files saved keep their names.
#[test]
fn saved_shapes_keep_reading() {
    for (name, shape) in [
        ("rectangle", BoardShape::Rectangle),
        ("roundedRectangle", BoardShape::RoundedRectangle),
        ("ellipse", BoardShape::Ellipse),
        ("diamond", BoardShape::Diamond),
        ("triangle", BoardShape::Triangle),
        ("speechBubble", BoardShape::SpeechBubble),
        ("chevron", BoardShape::Chevron),
    ] {
        assert_eq!(serde_json::from_value::<BoardShape>(json!(name)).unwrap(), shape);
    }
}

/// Every shape is in a set the More shapes panel shows, and the toolbar's shapes are the basic and
/// flowchart sets.
#[test]
fn every_shape_is_in_a_set() {
    for b in BoardShape::every() {
        assert!(ShapeSet::ALL.iter().any(|s| s.shapes().contains(&b)), "{} is in no set", b.id());
    }
    let toolbar: Vec<BoardShape> = [ShapeSet::Basic, ShapeSet::Flowchart].iter().flat_map(|s| s.shapes().iter().copied()).collect();
    assert!(BoardShape::ALL.iter().all(|b| toolbar.contains(b)) && toolbar.len() == BoardShape::ALL.len());
    for s in ShapeSet::ALL {
        assert_eq!(ShapeSet::from_id(s.id()), Some(s));
    }
}

/// A search finds shapes by a part of their name, by another word for them and by their set's
/// name, and leaves out sets with nothing found.
#[test]
fn searching_finds_shapes_by_name_word_and_set() {
    let found = |q: &str| -> Vec<BoardShape> { ShapeSet::search(q).into_iter().flat_map(|(_, b)| b).collect() };
    assert!(found("data").contains(&BoardShape::Database));
    assert!(found("DATA").contains(&BoardShape::Database), "case is ignored");
    assert!(found("person").contains(&BoardShape::User));
    assert!(found("uml").contains(&BoardShape::FinalNode));
    assert!(!found("data").contains(&BoardShape::Star));
    assert!(found("no such shape").is_empty());
    let sets = ShapeSet::search("server");
    assert!(sets.iter().all(|(s, b)| *s == ShapeSet::Architecture && !b.is_empty()), "{sets:?}");
    assert_eq!(ShapeSet::search("  ").len(), ShapeSet::ALL.len(), "an empty search shows every set");
    // A set's name finds the shapes under it, not the same shapes in other sets; a shape's own
    // name or word finds it in every set it is in.
    let uml = ShapeSet::search("uml");
    assert!(uml.len() == 1 && uml[0].0 == ShapeSet::Uml && uml[0].1.contains(&BoardShape::Diamond), "{uml:?}");
    let activity = found("UML activity and state");
    assert!(activity.contains(&BoardShape::Diamond) && !activity.contains(&BoardShape::UmlClass));
    let decision = ShapeSet::search("decision");
    assert!(decision.iter().any(|(s, _)| *s == ShapeSet::Basic) && decision.iter().any(|(s, _)| *s == ShapeSet::Uml), "{decision:?}");
}

#[test]
fn diagram_boxes_keep_the_title_above_the_compartments() {
    for (query, rows) in [("uml class", 3), ("erd entity", 2)] {
        let found: Vec<_> = ShapeSet::search(query).into_iter().flat_map(|(_, shapes)| shapes).collect();
        let [shape] = found[..] else { panic!("expected one diagram box for {query}, got {found:?}") };
        for (w, h) in [(240.0, 120.0), (120.0, 240.0)] {
            let path = shape.path(w, h);
            let dividers: Vec<_> = path
                .segments()
                .filter_map(|s| match s {
                    figcraft_geom::kurbo::PathSeg::Line(l) if l.p0.y == l.p1.y && l.p0.y > 0.0 && l.p0.y < h && (l.p1.x - l.p0.x).abs() == w => {
                        Some(l.p0.y)
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(dividers.len() + 1, rows, "{query}");
            let [top, _, bottom, _] = shape.text_insets();
            assert!(top < 1.0 - bottom && dividers.iter().all(|y| (1.0 - bottom) * h < *y), "{query}");
        }
    }
}

/// Connectors attach to the middle of a shape's sides, so on the further shapes those points are
/// on the drawn outline, not in empty space beside it.
#[test]
fn the_further_shapes_are_drawn_through_the_middle_of_each_side() {
    use figcraft_geom::Point;
    use figcraft_geom::kurbo::ParamCurveNearest;
    for (w, h) in [(160.0, 160.0), (240.0, 120.0), (120.0, 240.0)] {
        for b in BoardShape::MORE {
            let path = b.path(w, h);
            for (side, p) in [("top", (w / 2.0, 0.0)), ("right", (w, h / 2.0)), ("bottom", (w / 2.0, h)), ("left", (0.0, h / 2.0))] {
                let p = Point::new(p.0, p.1);
                let d = path.segments().map(|s| s.nearest(p, 1e-9).distance_sq).fold(f64::INFINITY, f64::min).sqrt();
                assert!(d <= w.min(h) * 0.03, "{} at {w}×{h}: its {side} middle is {d:.1} from its outline", b.id());
            }
        }
    }
}
