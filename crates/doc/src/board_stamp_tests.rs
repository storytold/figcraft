//! #1808: what an imported stamp sits on is found through boxes filed by place, and comes out as
//! the one-by-one search finds it.

use figcraft_geom::Point;

use crate::{BoardItem, Document, NodeId, NodeKind, Stamp, StampTargets, stamp_search_root, stamp_target, stamp_target_of};

/// Sections and a group on `page` with layers in them: one beyond its open section's box, one in a
/// group, one past the edge of a section whose clip flag is set (sections never clip what they
/// show), and a section hiding a layer: their ids.
fn nested(doc: &mut Document, page: NodeId) -> [NodeId; 4] {
    let section = |doc: &mut Document, x: f64, hidden: bool| {
        doc.create(page, NodeKind::Section { contents_hidden: hidden }, "Section", x, 300.0, 200.0, 200.0).unwrap()
    };
    let open = section(doc, 300.0, false);
    let beyond = doc.create(open, NodeKind::Frame, "Beyond", 150.0, 50.0, 150.0, 60.0).unwrap();
    let group = doc.create(open, NodeKind::Group, "Group", 20.0, 120.0, 60.0, 60.0).unwrap();
    let grouped = doc.create(group, NodeKind::Frame, "Grouped", 0.0, 0.0, 60.0, 60.0).unwrap();
    let flagged = section(doc, 700.0, false);
    doc.node_mut(flagged).unwrap().clip = true;
    let overflowing = doc.create(flagged, NodeKind::Frame, "Overflowing", 100.0, 100.0, 300.0, 50.0).unwrap();
    let hiding = section(doc, 1100.0, true);
    doc.create(hiding, NodeKind::Frame, "Hidden", 20.0, 20.0, 50.0, 50.0).unwrap();
    [beyond, grouped, overflowing, hiding]
}

/// A stamp sits on what a section shows: a layer in it beyond its box (its clip flag set or not)
/// or in a group in it, but not one in a section hiding its contents.
#[test]
fn stamps_sit_on_what_sections_show() {
    let mut doc = Document::new("Board");
    let page = doc.first_page().unwrap();
    let [beyond, grouped, overflowing, hiding] = nested(&mut doc, page);
    let on = |x, y| stamp_target(&doc, page, Point::new(x, y), None);
    assert_eq!(on(560.0, 380.0), Some(beyond));
    assert_eq!(on(350.0, 450.0), Some(grouped));
    assert_eq!(on(850.0, 420.0), Some(overflowing));
    assert_eq!(on(950.0, 420.0), Some(overflowing));
    assert_eq!(on(1140.0, 340.0), Some(hiding));
}

/// Overlapping layers of many sizes, one as wide as them all, a hidden one, a stamp and the layers
/// of [`nested`] sections: for every
/// point of a grid over them, the filed search and the plain one agree.
#[test]
fn filed_targets_find_the_topmost_layer_as_the_plain_search_does() {
    let mut doc = Document::new("Board");
    let page = doc.first_page().unwrap();
    doc.create(page, NodeKind::Frame, "Everything", -50.0, -50.0, 1100.0, 1100.0).unwrap();
    for i in 0..40u32 {
        let (x, y) = (f64::from(i % 8) * 120.0, f64::from(i / 8) * 190.0);
        doc.create(page, NodeKind::Frame, &format!("Box {i}"), x, y, 60.0 + f64::from(i % 5) * 40.0, 80.0 + f64::from(i % 3) * 60.0).unwrap();
    }
    let hidden = doc.create(page, NodeKind::Frame, "Hidden", 0.0, 0.0, 500.0, 500.0).unwrap();
    doc.node_mut(hidden).unwrap().visible = false;
    let stamp = doc.create(page, NodeKind::Frame, "Stamp", 100.0, 100.0, 40.0, 40.0).unwrap();
    doc.node_mut(stamp).unwrap().board = Some(BoardItem::Stamp { stamp: Stamp::Star, author: String::new(), on: None });
    let [beyond, _, _, _] = nested(&mut doc, page);
    // A stamp sorted into a section looks from the page, never at the section holding it.
    let section = doc.node(beyond).unwrap().parent.unwrap();
    let sorted = doc.create(section, NodeKind::Frame, "Sorted stamp", 10.0, 10.0, 40.0, 40.0).unwrap();
    doc.node_mut(sorted).unwrap().board = Some(BoardItem::Stamp { stamp: Stamp::Heart, author: String::new(), on: None });
    let targets = StampTargets::new(&doc, page);
    let from_root = StampTargets::new(&doc, stamp_search_root(&doc, section));
    let mut budget = usize::MAX;
    for gx in -10..=140 {
        for gy in -10..=110 {
            let p = Point::new(f64::from(gx) * 10.0 + 3.0, f64::from(gy) * 10.0 + 3.0);
            assert_eq!(targets.find(p, &mut budget), Some(stamp_target(&doc, page, p, None)), "at {p:?}");
            assert_eq!(from_root.find_for(&doc, sorted, p, &mut budget), Some(stamp_target_of(&doc, sorted, p)), "at {p:?}");
        }
    }
    assert_ne!(stamp_target_of(&doc, sorted, Point::new(320.0, 320.0)), Some(section));
    assert_eq!(stamp_target_of(&doc, sorted, Point::new(560.0, 380.0)), Some(beyond));
}

/// The search stops when its budget runs out, rather than looking on.
#[test]
fn filed_targets_stop_at_their_budget() {
    let mut doc = Document::new("Board");
    let page = doc.first_page().unwrap();
    for i in 0..10 {
        doc.create(page, NodeKind::Frame, &format!("Wide {i}"), 0.0, 0.0, 1000.0, 1000.0).unwrap();
    }
    let targets = StampTargets::new(&doc, page);
    let mut budget = 0;
    assert_eq!(targets.find(Point::new(500.0, 500.0), &mut budget), None);
    let mut budget = 100;
    assert!(targets.find(Point::new(500.0, 500.0), &mut budget).flatten().is_some());
}
