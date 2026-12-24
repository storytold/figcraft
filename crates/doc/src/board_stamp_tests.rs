//! #1808: what an imported stamp sits on is found through boxes filed by place, and comes out as
//! the one-by-one search finds it.

use figcraft_geom::Point;

use crate::{BoardItem, Document, NodeKind, Stamp, StampTargets, stamp_target};

/// Overlapping layers of many sizes, one as wide as them all, a hidden one and a stamp: for every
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
    let targets = StampTargets::new(&doc, page);
    let mut budget = usize::MAX;
    for gx in -10..=110 {
        for gy in -10..=110 {
            let p = Point::new(f64::from(gx) * 10.0 + 3.0, f64::from(gy) * 10.0 + 3.0);
            assert_eq!(targets.find(p, &mut budget), Some(stamp_target(&doc, page, p, None)), "at {p:?}");
        }
    }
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
