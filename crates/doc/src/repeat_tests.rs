//! Repeats: which ones are drawn inside other repeats, hit testing their copies, and applying them.

use figcraft_geom::Point;

use crate::{Document, MAX_REPEAT_LOAD, NodeId, NodeKind, Repeat, RepeatKind, each_repeat};

/// A page with `levels` groups nested in one another, each repeating `count` times in a row, and a
/// 10 × 10 rectangle in the innermost. Returns the groups, outermost first, and the rectangle.
fn nested(count: u32, levels: usize) -> (Document, Vec<NodeId>, NodeId) {
    let mut d = Document::new("repeat");
    let mut parent = d.first_page().unwrap();
    let mut groups = Vec::new();
    for _ in 0..levels {
        parent = d.create(parent, NodeKind::Group, "G", 0.0, 0.0, 10.0, 10.0).unwrap();
        d.get_mut(parent).unwrap().repeat = Some(Box::new(Repeat { kind: RepeatKind::Horizontal, count, offset: 10.0 }));
        groups.push(parent);
    }
    let rect = d.create(parent, NodeKind::Rectangle, "R", 0.0, 0.0, 10.0, 10.0).unwrap();
    d.get_mut(rect).unwrap().fills = vec![figcraft_color::Paint::solid(figcraft_color::Color::BLACK)];
    (d, groups, rect)
}

/// How many times the rectangle under `groups` is drawn.
fn drawn(d: &Document, groups: &[NodeId]) -> u64 {
    let Some((g, inner)) = groups.split_first() else { return 1 };
    let mut total = 0;
    each_repeat(d, d.node(*g).unwrap(), |_| total += drawn(d, inner));
    total
}

#[test]
fn nested_repeats_multiply_up_to_the_cap() {
    let (d, groups, _) = nested(10, 3);
    assert_eq!(drawn(&d, &groups), 1000);
    let (d, groups, _) = nested(Repeat::MAX_COUNT, 3);
    let n = drawn(&d, &groups);
    assert!(n <= MAX_REPEAT_LOAD && n >= u64::from(Repeat::MAX_COUNT), "{n}");
    assert!(d.shown_repeat(d.node(groups[0]).unwrap()).is_some(), "the outer repeat still draws");
    assert!(d.shown_repeat(d.node(groups[2]).unwrap()).is_none(), "past the cap a repeat draws its layers once");
}

#[test]
fn a_radial_repeat_turns_copies_around_the_circle() {
    let rep = Repeat { kind: RepeatKind::Radial, count: 4, offset: 30.0 };
    // The box's centre goes round the circle's centre, 30 below it.
    let at: Vec<_> = rep.copies(10.0, 10.0).map(|t| t * Point::new(5.0, 5.0)).collect();
    let centre = Point::new(5.0, 35.0);
    assert!(at.iter().all(|p| ((*p - centre).hypot() - 30.0).abs() < 1e-9), "{at:?}");
    assert!((at[2] - Point::new(5.0, 65.0)).hypot() < 1e-9, "half way round is across the circle: {at:?}");
}

#[test]
fn a_click_on_a_copy_hits_its_layer() {
    let (d, _, rect) = nested(3, 1);
    let page = d.first_page().unwrap();
    // Copies at 20..30 and 40..50; nothing between them.
    assert_eq!(d.hit_test(page, Point::new(45.0, 5.0), 0.0, None), Some(rect));
    assert_eq!(d.hit_test(page, Point::new(15.0, 5.0), 0.0, None), None);
    let listed = crate::geometry::layers_at(&d, page, Point::new(45.0, 5.0), 0.0, None);
    assert_eq!(listed.iter().filter(|(i, _)| *i == rect).count(), 1, "{listed:?}");
}

#[test]
fn apply_keeps_each_copys_layers_together_and_refuses_past_its_budget() {
    let (mut d, groups, _) = nested(4, 1);
    let g = groups[0];
    d.create(g, NodeKind::Ellipse { start: 0.0, sweep: std::f64::consts::TAU, inner: 0.0 }, "E", 0.0, 0.0, 10.0, 10.0).unwrap();
    let before = d.clone();
    assert!(d.apply_repeat(g, 3).is_err());
    assert_eq!(d.node(g).unwrap().children, before.node(g).unwrap().children, "a refusal changes nothing");

    let made = d.apply_repeat(g, 100).unwrap();
    let n = d.node(g).unwrap();
    assert_eq!((n.children.len(), &n.repeat), (4, &None), "a group of its own per copy");
    assert!(n.children.iter().all(|c| d.node(*c).unwrap().children.len() == 2));
    assert_eq!(made, 2 * 3 + 4);
    // The fourth copy, three steps of 20 along.
    let last = d.world_bounds(*n.children.last().unwrap()).unwrap();
    assert!((last.x0 - 60.0).abs() < 1e-9, "{last:?}");
}

#[test]
fn an_export_copy_applies_nested_repeats_as_drawn() {
    let (d, groups, _) = nested(3, 2);
    let applied = d.with_repeats_applied(&[groups[0]]).unwrap();
    assert!(applied.nodes().all(|n| n.repeat_shown().is_none()));
    let rects = applied.nodes().filter(|n| matches!(n.kind, NodeKind::Rectangle)).count();
    assert_eq!(rects as u64, drawn(&d, &groups));
    assert_eq!(applied.world_render_bounds(groups[0]), d.world_render_bounds(groups[0]), "framed alike");
}

/// Past the cap, an inner repeat draws its layers once: the same through an export and Apply, and
/// it stays that way once the repeat around it is applied.
#[test]
fn a_capped_repeat_stays_single_through_export_and_apply() {
    let (mut d, groups, _) = nested(Repeat::MAX_COUNT, 2);
    let shown = drawn(&d, &groups);
    let rects = |d: &Document| d.nodes().filter(|n| matches!(n.kind, NodeKind::Rectangle)).count() as u64;
    let exported = d.with_repeats_applied(&[groups[0]]).unwrap();
    assert_eq!(rects(&exported), shown);
    assert!(exported.nodes().all(|n| n.repeat_shown().is_none()), "nothing left to multiply");
    d.apply_repeat(groups[0], crate::MAX_APPLIED_LAYERS).unwrap();
    assert_eq!(rects(&d), shown);
    assert!(d.nodes().all(|n| n.repeat_shown().is_none()), "the capped repeats were released");
}

/// The copies Apply makes keep the grain of the layers they copy, as the repeat drew them.
#[test]
fn applied_copies_keep_their_grain() {
    use crate::{Effect, EffectKind, Noise, Texture};
    let (mut d, groups, rect) = nested(3, 1);
    d.get_mut(rect).unwrap().effects = vec![
        Effect { kind: EffectKind::Noise(Noise::default()), visible: true },
        Effect { kind: EffectKind::Texture(Texture::default()), visible: true },
    ];
    d.apply_repeat(groups[0], 100).unwrap();
    let seeds: Vec<Option<u32>> = d
        .nodes()
        .filter(|n| n.id != rect && matches!(n.kind, NodeKind::Rectangle))
        .flat_map(|n| {
            n.effects.iter().map(|e| match &e.kind {
                EffectKind::Noise(nz) => nz.seed,
                EffectKind::Texture(t) => t.seed,
                _ => None,
            })
        })
        .collect();
    assert_eq!(seeds, vec![Some(rect.0 as u32); 4], "two copies, two effects each");
}
