//! [`Document::share_equal_layers`]: layers that hold the same share it, and nothing else changes.

use figcraft_color::{Color, Paint};
use figcraft_geom::Point;

use crate::fingerprint::HASHED;
use crate::*;

/// A document of `n` layers named by their place, each set up by `set`.
fn doc_of(n: usize, kind: impl Fn(usize) -> NodeKind, set: impl Fn(usize, &mut Node)) -> (Document, Vec<NodeId>) {
    let mut doc = Document::new("Share");
    let page = doc.first_page().unwrap();
    let ids: Vec<NodeId> = (0..n).map(|i| doc.create(page, kind(i), &format!("L{i}"), i as f64, 0.0, 10.0, 10.0).unwrap()).collect();
    for (i, id) in ids.iter().enumerate() {
        set(i, doc.node_mut(*id).unwrap());
    }
    doc.take_dirty();
    (doc, ids)
}

/// Shares `doc`'s equal layers, checking that only memory changes.
fn share(doc: &mut Document) {
    let json = serde_json::to_string(&doc).unwrap();
    doc.share_equal_layers();
    assert_eq!(serde_json::to_string(&doc).unwrap(), json);
    assert!(doc.dirty().is_empty(), "sharing is no edit");
}

#[test]
fn layers_that_hold_the_same_share_it_and_a_second_pass_changes_nothing() {
    let net = |x: f64| VectorNetwork::from_points(&[Point::new(0.0, 0.0), Point::new(x, 0.0), Point::new(x, x)], true);
    let kind = |i: usize| match i / 2 {
        0 => NodeKind::Text(TextData::new("Label").into()),
        1 => NodeKind::Vector { network: net(5.0).into() },
        2 => NodeKind::Vector { network: net(6.0).into() },
        _ => NodeKind::Rectangle,
    };
    // Every pair looks alike but the last, where one has a wider stroke; all have the same rare fields.
    let (mut doc, ids) = doc_of(8, kind, |i, n| {
        n.fills = vec![Paint::solid(Color::from_rgb8_const(10, 20, 30))];
        n.stroke.weight = if i == 7 { 2.0 } else { 1.0 };
        n.dev_note = "same".into();
    });
    share(&mut doc);
    let looks = |doc: &Document| -> Vec<Shared<NodeLook>> { ids.iter().map(|id| doc.node(*id).unwrap().look.clone()).collect() };
    let first = looks(&doc);
    assert!(first[..6].chunks(2).all(|pair| pair[0].ptr_eq(&pair[1])));
    assert!(!first[7].ptr_eq(&first[6]) && first.iter().all(|l| l.rare.ptr_eq(&first[0].rare)));
    let same_kind = |a: usize, b: usize| match (&doc.node(ids[a]).unwrap().kind, &doc.node(ids[b]).unwrap().kind) {
        (NodeKind::Text(a), NodeKind::Text(b)) => a.ptr_eq(b),
        (NodeKind::Vector { network: a }, NodeKind::Vector { network: b }) => a.ptr_eq(b),
        _ => false,
    };
    assert!(same_kind(0, 1) && same_kind(2, 3) && same_kind(4, 5) && !same_kind(3, 4));

    share(&mut doc);
    assert!(looks(&doc).iter().zip(&first).all(|(a, b)| a.ptr_eq(b)));

    // An edit of one is still its own.
    doc.node_mut(ids[0]).unwrap().fills.clear();
    assert_eq!((doc.node(ids[0]).unwrap().fills.len(), doc.node(ids[1]).unwrap().fills.len()), (0, 1));
}

#[test]
fn layers_equal_only_for_eq_or_only_in_json_stay_apart() {
    let paint = |opacity: f32, color_alpha: f32| Paint { opacity, color_alpha, ..Paint::solid(Color::WHITE) };
    // `==` leaves out the alpha a paint's colour had and takes -0.0 for 0.0; JSON has one `null` for
    // everything that is no number.
    let paints = [paint(0.5, 0.5), paint(0.5, 0.25), paint(0.0, 0.5), paint(-0.0, 0.5)];
    let (mut doc, ids) = doc_of(
        8,
        |_| NodeKind::Rectangle,
        |i, n| match i {
            0..4 => n.fills = vec![paints[i].clone()],
            4 | 5 => n.stroke.weight = f64::NAN,
            _ => n.stroke.weight = if i == 6 { f64::INFINITY } else { f64::NEG_INFINITY },
        },
    );
    share(&mut doc);
    let look = |i: usize| &doc.node(ids[i]).unwrap().look;
    for a in 0..8 {
        for b in 0..a {
            assert!(!look(a).ptr_eq(look(b)), "{a} and {b}");
        }
    }
    assert!(doc.node(ids[3]).unwrap().fills[0].opacity.is_sign_negative());
}

#[test]
fn a_long_list_is_not_hashed_again_for_every_copy_that_changes_something_else() {
    // About how many bytes sharing hashes for copies of a layer with a list of `len`, each changed by `change`.
    let hashed = |len: usize, list: fn(&mut Node, usize), change: fn(&mut Node)| {
        let (mut doc, ids) = doc_of(1, |_| NodeKind::Frame, |_, n| list(n, len));
        let page = doc.first_page().unwrap();
        let made: Vec<NodeId> = (0..100)
            .map(|_| {
                let mut n = doc.node(ids[0]).unwrap().clone();
                (n.id, n.parent) = (doc.alloc_id(), None);
                change(&mut n);
                let id = n.id;
                doc.insert(n, page, None).unwrap();
                id
            })
            .collect();
        let before = HASHED.get();
        doc.share_equal_layers();
        (HASHED.get() - before, doc, ids[0], made)
    };
    let guides = |n: &mut Node, len: usize| n.guides = (0..len).map(|i| Guide { vertical: true, offset: i as f64 }).collect();
    let dashes = |n: &mut Node, len: usize| n.stroke.dashes = vec![1.0; len];
    let round = |n: &mut Node| n.corners.radii = [4.0; 4];
    // The list in the look changed, in the rare fields it shares, and in the rare fields changed.
    for (list, change) in [(dashes as fn(&mut Node, usize), round as fn(&mut Node)), (guides, round), (guides, |n| n.exposed = true)] {
        let (short, long) = (hashed(3_000, list, change).0, hashed(30_000, list, change).0);
        assert!(long < short * 2, "ten times the list: {long} bytes hashed instead of {short}");
    }
    // However long the rare fields are, looks that share them and are otherwise equal share one.
    let (_, doc, source, made) = hashed(30_000, guides, round);
    let look = |id: NodeId| &doc.node(id).unwrap().look;
    assert!(made.iter().all(|id| look(*id).ptr_eq(look(made[0])) && look(*id).rare.ptr_eq(&look(source).rare)));
}
