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
fn the_layers_under_a_point_come_from_every_copy_that_covers_it() {
    let mut d = Document::new("repeat");
    let page = d.first_page().unwrap();
    // Two copies 20 apart of a group holding A (0..10) and B (20..30): the second copy's A lies on B.
    let g = d.create(page, NodeKind::Group, "G", 0.0, 0.0, 30.0, 10.0).unwrap();
    d.get_mut(g).unwrap().repeat = Some(Box::new(Repeat { kind: RepeatKind::Horizontal, count: 2, offset: -10.0 }));
    let inner = d.create(g, NodeKind::Group, "S", 0.0, 0.0, 30.0, 10.0).unwrap();
    let [a, b] = [0.0, 20.0].map(|x| {
        let r = d.create(inner, NodeKind::Rectangle, "R", x, 0.0, 10.0, 10.0).unwrap();
        d.get_mut(r).unwrap().fills = vec![figcraft_color::Paint::solid(figcraft_color::Color::BLACK)];
        r
    });
    let listed: Vec<NodeId> = crate::geometry::layers_at(&d, page, Point::new(25.0, 5.0), 0.0, None).into_iter().map(|(i, _)| i).collect();
    let at = |i: NodeId| listed.iter().position(|x| *x == i);
    assert!(at(a).is_some() && at(b).is_some(), "both copies' layers: {listed:?}");
    assert!(at(a) < at(b), "the top copy's layer first: {listed:?}");
    assert_eq!(listed.iter().filter(|i| **i == inner).count(), 1, "{listed:?}");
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
fn a_refused_fit_leaves_the_repeat_and_its_layers_in_place() {
    for wrap in [false, true] {
        let (mut d, groups, rect) = nested(2, 1);
        let group = groups[0];
        if wrap {
            d.create(group, NodeKind::Rectangle, "Second", 12.0, 0.0, 4.0, 4.0).unwrap();
        }
        d.get_mut(group).unwrap().transform = figcraft_geom::Affine::scale_non_uniform(0.0, 1.0);
        let _ = d.take_dirty();
        d.mark_dirty([rect]);
        let mut before = d.clone();
        assert!(d.apply_repeat(group, 10).is_err());
        assert_eq!(d, before);
        assert_eq!(d.dirty(), before.dirty());
        assert_eq!(d.alloc_id(), before.alloc_id());
    }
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
                EffectKind::Noise(nz) => nz.anchor.map(|a| a.seed),
                EffectKind::Texture(t) => t.anchor.map(|a| a.seed),
                _ => None,
            })
        })
        .collect();
    assert_eq!(seeds, vec![Some(rect.0 as u32); 4], "two copies, two effects each");
}

/// A group of 120 small rectangles repeated 1000 times under `parent`: more layers than an export
/// may make.
fn oversized(d: &mut Document, parent: NodeId) -> NodeId {
    let g = d.create(parent, NodeKind::Group, "Big", 0.0, 0.0, 120.0, 1.0).unwrap();
    for i in 0..120 {
        d.create(g, NodeKind::Rectangle, "r", f64::from(i), 0.0, 1.0, 1.0).unwrap();
    }
    d.get_mut(g).unwrap().repeat = Some(Box::new(Repeat { kind: RepeatKind::Radial, count: 1000, offset: 100.0 }));
    g
}

/// A pattern paint tiling `source`.
fn pattern(source: NodeId, visible: bool) -> figcraft_color::Paint {
    figcraft_color::Paint { visible, ..figcraft_color::Paint::pattern(source.0) }
}

/// An export expands the repeats it draws, and only those: hidden layers and switched-off pattern
/// paints pointing at an oversized repeat don't stop it, while a pattern a text run fills with
/// brings its source's copies along, and every box keeps its place and size.
#[test]
fn an_export_expands_only_the_repeats_it_draws() {
    let mut d = Document::new("export");
    let page = d.first_page().unwrap();
    let frame = d.create(page, NodeKind::Frame, "F", 0.0, 0.0, 100.0, 100.0).unwrap();
    let hidden = oversized(&mut d, frame);
    d.get_mut(hidden).unwrap().visible = false;
    let elsewhere = oversized(&mut d, page);
    let off = d.create(frame, NodeKind::Rectangle, "Off", 0.0, 0.0, 10.0, 10.0).unwrap();
    d.get_mut(off).unwrap().fills = vec![pattern(elsewhere, false)];
    assert!(d.with_repeats_applied(&[elsewhere]).is_err(), "too many layers to make");
    assert!(matches!(d.with_repeats_applied(&[frame]), Ok(std::borrow::Cow::Borrowed(_))), "nothing it draws repeats");

    // A text run filled with a pattern of a repeated group outside the export.
    let mut src_doc = d.clone();
    let source = src_doc.create(page, NodeKind::Group, "Source", 200.0, 0.0, 10.0, 10.0).unwrap();
    src_doc.create(source, NodeKind::Rectangle, "R", 200.0, 0.0, 10.0, 10.0).unwrap();
    src_doc.get_mut(source).unwrap().repeat = Some(Box::new(Repeat { kind: RepeatKind::Horizontal, count: 3, offset: 4.0 }));
    let text = src_doc.create(frame, NodeKind::Text(Default::default()), "T", 0.0, 0.0, 50.0, 20.0).unwrap();
    if let NodeKind::Text(t) = &mut src_doc.get_mut(text).unwrap().kind {
        t.style.fills = Some(vec![pattern(source, true)]);
    }
    let before = src_doc.node(source).unwrap().clone();
    let applied = src_doc.with_repeats_applied(&[frame]).unwrap();
    let after = applied.node(source).unwrap();
    assert_eq!(after.repeat_shown(), None, "the source's copies are made");
    assert_eq!(after.children.len(), 3);
    assert_eq!(
        (after.transform, after.width, after.height),
        (before.transform, before.width, before.height),
        "its box, and so the pattern cell, stays"
    );
    assert!(applied.node(hidden).is_none(), "hidden layers aren't copied");
}

/// A writer that keeps hidden layers (to show later) gets their repeats expanded too; one that
/// leaves them out doesn't copy them at all.
#[test]
fn hidden_repeats_are_expanded_only_for_writers_that_keep_hidden_layers() {
    let (mut d, groups, _) = nested(3, 1);
    let page = d.first_page().unwrap();
    d.get_mut(groups[0]).unwrap().visible = false;
    // A shown repeat, so the export copy is made at all.
    let other = d.create(page, NodeKind::Group, "Other", 0.0, 80.0, 10.0, 10.0).unwrap();
    d.create(other, NodeKind::Rectangle, "R", 0.0, 0.0, 10.0, 10.0).unwrap();
    d.get_mut(other).unwrap().repeat = Some(Box::new(Repeat { kind: RepeatKind::Horizontal, count: 2, offset: 0.0 }));
    let kept = d.with_repeats_applied_to(&[page], true).unwrap();
    let hidden = kept.node(groups[0]).unwrap();
    assert_eq!((hidden.repeat_shown(), hidden.children.len(), hidden.visible), (None, 3, false), "expanded, still hidden");
    assert!(d.with_repeats_applied(&[page]).unwrap().node(groups[0]).is_none());
}

/// A rectangle under `parent` filled with a pattern of `source`.
fn filled(d: &mut Document, parent: NodeId, source: NodeId) -> NodeId {
    let r = d.create(parent, NodeKind::Rectangle, "Filled", 0.0, 0.0, 10.0, 10.0).unwrap();
    d.get_mut(r).unwrap().fills = vec![pattern(source, true)];
    r
}

/// The export copy leaves out what the writers don't draw (a hidden root, a fully transparent
/// group, what a hidden mask holds, a source past the pattern nesting), and keeps it for a writer
/// that keeps hidden layers.
#[test]
fn an_export_copy_leaves_out_what_is_not_drawn() {
    let mut d = Document::new("export");
    let page = d.first_page().unwrap();
    let hidden = oversized(&mut d, page);
    d.get_mut(hidden).unwrap().visible = false;
    let clear = oversized(&mut d, page);
    d.get_mut(clear).unwrap().opacity = 0.0;
    assert!(d.with_repeats_applied(&[hidden, clear]).is_ok());
    assert!(d.with_repeats_applied(&[page]).is_ok());
    assert!(d.with_repeats_applied_to(&[page], true).is_err(), "kept to show later, they are copied");

    // A hidden mask in a repeated group still ends the run of the mask below, but what it holds
    // isn't copied.
    let mut d = Document::new("mask");
    let page = d.first_page().unwrap();
    let g = d.create(page, NodeKind::Group, "G", 0.0, 0.0, 10.0, 10.0).unwrap();
    let mask = oversized(&mut d, g);
    let m = d.get_mut(mask).unwrap();
    (m.repeat, m.is_mask, m.visible) = (None, true, false);
    d.create(g, NodeKind::Rectangle, "R", 0.0, 0.0, 10.0, 10.0).unwrap();
    d.get_mut(g).unwrap().repeat = Some(Box::new(Repeat { kind: RepeatKind::Radial, count: 1000, offset: 100.0 }));
    let applied = d.with_repeats_applied(&[g]).unwrap();
    assert!(applied.node(mask).is_some_and(|m| m.is_mask && m.children.is_empty()), "the mask stays, without its layers");
    assert_eq!(applied.nodes().filter(|n| n.is_mask).count(), 1000, "in each copy");

    // Patterns nest two deep: a source three patterns down isn't drawn, but the same source two
    // down by another way is.
    let mut d = Document::new("nesting");
    let page = d.first_page().unwrap();
    let deep = oversized(&mut d, page);
    let [one, two] = ["One", "Two"].map(|name| d.create(page, NodeKind::Group, name, 0.0, 0.0, 10.0, 10.0).unwrap());
    filled(&mut d, two, deep);
    filled(&mut d, one, two);
    let far = filled(&mut d, page, one);
    assert!(d.with_repeats_applied(&[far]).is_ok());
    let near = filled(&mut d, page, two);
    assert!(d.with_repeats_applied(&[far, near]).is_err());
}

/// A hidden pattern source isn't drawn, so its repeat isn't copied (unless kept to show later); a
/// shown source under a hidden group still is.
#[test]
fn a_hidden_pattern_source_is_not_expanded() {
    let mut d = Document::new("hidden source");
    let page = d.first_page().unwrap();
    let source = oversized(&mut d, page);
    d.get_mut(source).unwrap().visible = false;
    let shown = filled(&mut d, page, source);
    assert!(d.with_repeats_applied(&[shown]).is_ok());
    assert!(d.with_repeats_applied_to(&[shown], true).is_err(), "kept to show later, it is copied");

    let mut d = Document::new("hidden around");
    let page = d.first_page().unwrap();
    let around = d.create(page, NodeKind::Group, "Around", 0.0, 0.0, 10.0, 10.0).unwrap();
    d.get_mut(around).unwrap().visible = false;
    let source = oversized(&mut d, around);
    let shown = filled(&mut d, page, source);
    assert!(d.with_repeats_applied(&[shown]).is_err(), "the source is drawn");
}

/// A boolean's fully transparent operand still shapes its outline, so a repeat's export copy keeps
/// it in every copy.
#[test]
fn a_transparent_boolean_operand_stays_in_the_export_copy() {
    let mut d = Document::new("cutter");
    let page = d.first_page().unwrap();
    let g = d.create(page, NodeKind::Group, "G", 0.0, 0.0, 20.0, 20.0).unwrap();
    let bo = d.create(g, NodeKind::BooleanOp { op: crate::BoolOp::Subtract }, "Cut", 0.0, 0.0, 20.0, 20.0).unwrap();
    d.create(bo, NodeKind::Rectangle, "Base", 0.0, 0.0, 20.0, 20.0).unwrap();
    let cutter = d.create(bo, NodeKind::Rectangle, "Cutter", 5.0, 5.0, 10.0, 10.0).unwrap();
    d.get_mut(cutter).unwrap().opacity = 0.0;
    d.get_mut(g).unwrap().repeat = Some(Box::new(Repeat { kind: RepeatKind::Horizontal, count: 3, offset: 4.0 }));
    let applied = d.with_repeats_applied(&[page]).unwrap();
    assert_eq!(applied.nodes().filter(|n| n.name == "Cutter").count(), 3);
}

/// A repeated mask lets what it masks show through each of its copies: a click there picks the
/// masked layer, and one in a gap between copies picks nothing.
#[test]
fn a_masked_layer_is_picked_through_every_copy_of_its_mask() {
    let mut d = Document::new("repeated mask");
    let page = d.first_page().unwrap();
    let black = || vec![figcraft_color::Paint::solid(figcraft_color::Color::BLACK)];
    // Mask copies at 0..10, 20..30 and 40..50; the masked bar spans them all.
    let mask = d.create(page, NodeKind::Group, "Mask", 0.0, 0.0, 10.0, 10.0).unwrap();
    let dot = d.create(mask, NodeKind::Rectangle, "Dot", 0.0, 0.0, 10.0, 10.0).unwrap();
    d.get_mut(dot).unwrap().fills = black();
    let m = d.get_mut(mask).unwrap();
    m.is_mask = true;
    m.repeat = Some(Box::new(Repeat { kind: RepeatKind::Horizontal, count: 3, offset: 10.0 }));
    let bar = d.create(page, NodeKind::Rectangle, "Bar", 0.0, 0.0, 50.0, 10.0).unwrap();
    d.get_mut(bar).unwrap().fills = black();
    for x in [5.0, 25.0, 45.0] {
        assert_eq!(d.hit_test(page, Point::new(x, 5.0), 0.0, None), Some(bar), "through the copy at {x}");
        let listed = crate::geometry::layers_at(&d, page, Point::new(x, 5.0), 0.0, None);
        assert!(listed.iter().any(|(i, _)| *i == bar), "listed at {x}: {listed:?}");
    }
    assert_eq!(d.hit_test(page, Point::new(15.0, 5.0), 0.0, None), None, "in the gap");
}

/// A vector mask's shown layers shape its outline however transparent, so a repeat's export copy
/// keeps them in every copy.
#[test]
fn a_transparent_layer_of_a_vector_mask_stays_in_the_export_copy() {
    let mut d = Document::new("vector mask");
    let page = d.first_page().unwrap();
    let g = d.create(page, NodeKind::Group, "G", 0.0, 0.0, 20.0, 20.0).unwrap();
    let mask = d.create(g, NodeKind::Group, "Mask", 0.0, 0.0, 20.0, 20.0).unwrap();
    d.create(mask, NodeKind::Rectangle, "Solid", 0.0, 0.0, 10.0, 20.0).unwrap();
    let clear = d.create(mask, NodeKind::Rectangle, "Clear", 10.0, 0.0, 10.0, 20.0).unwrap();
    d.get_mut(clear).unwrap().opacity = 0.0;
    let m = d.get_mut(mask).unwrap();
    (m.is_mask, m.mask_type) = (true, crate::MaskType::Vector);
    d.create(g, NodeKind::Rectangle, "Masked", 0.0, 0.0, 20.0, 20.0).unwrap();
    d.get_mut(g).unwrap().repeat = Some(Box::new(Repeat { kind: RepeatKind::Horizontal, count: 3, offset: 4.0 }));
    let applied = d.with_repeats_applied(&[page]).unwrap();
    assert_eq!(applied.nodes().filter(|n| n.name == "Clear").count(), 3);
}

/// What only shapes an outline doesn't tile its pattern paints: a transparent boolean cutter
/// filled with a pattern of an oversized repeat doesn't bring that repeat into the export.
#[test]
fn an_outline_only_layers_pattern_is_not_followed() {
    let mut d = Document::new("cutter pattern");
    let page = d.first_page().unwrap();
    let source = oversized(&mut d, page);
    let g = d.create(page, NodeKind::Group, "G", 0.0, 200.0, 20.0, 20.0).unwrap();
    let bo = d.create(g, NodeKind::BooleanOp { op: crate::BoolOp::Subtract }, "Cut", 0.0, 0.0, 20.0, 20.0).unwrap();
    d.create(bo, NodeKind::Rectangle, "Base", 0.0, 0.0, 20.0, 20.0).unwrap();
    let cutter = filled(&mut d, bo, source);
    d.get_mut(cutter).unwrap().opacity = 0.0;
    d.get_mut(g).unwrap().repeat = Some(Box::new(Repeat { kind: RepeatKind::Horizontal, count: 3, offset: 4.0 }));
    let applied = d.with_repeats_applied(&[g]).unwrap();
    assert_eq!(applied.nodes().filter(|n| n.name == "Filled").count(), 3, "the cutter stays in each copy");
}

/// A repeated vector mask lets what it masks show through its transparent layers too: its outline
/// is all its shown layers' shapes. Picked there in a later copy, not in the gap after it.
#[test]
fn a_masked_layer_is_picked_through_a_transparent_layer_of_a_repeated_vector_mask() {
    let mut d = Document::new("repeated vector mask");
    let page = d.first_page().unwrap();
    let black = || vec![figcraft_color::Paint::solid(figcraft_color::Color::BLACK)];
    // Mask copies at 0..20, 30..50 and 60..80, each solid on its left half and clear on its right.
    let mask = d.create(page, NodeKind::Group, "Mask", 0.0, 0.0, 20.0, 10.0).unwrap();
    for (x, opacity) in [(0.0, 1.0), (10.0, 0.0)] {
        let r = d.create(mask, NodeKind::Rectangle, "R", x, 0.0, 10.0, 10.0).unwrap();
        let n = d.get_mut(r).unwrap();
        (n.fills, n.opacity) = (black(), opacity);
    }
    let m = d.get_mut(mask).unwrap();
    (m.is_mask, m.mask_type) = (true, crate::MaskType::Vector);
    m.repeat = Some(Box::new(Repeat { kind: RepeatKind::Horizontal, count: 3, offset: 10.0 }));
    let bar = d.create(page, NodeKind::Rectangle, "Bar", 0.0, 0.0, 80.0, 10.0).unwrap();
    d.get_mut(bar).unwrap().fills = black();
    let at = Point::new(45.0, 5.0);
    assert_eq!(d.hit_test(page, at, 0.0, None), Some(bar), "through the clear half of the second copy");
    assert!(crate::geometry::layers_at(&d, page, at, 0.0, None).iter().any(|(i, _)| *i == bar));
    assert_eq!(d.hit_test(page, Point::new(55.0, 5.0), 0.0, None), None, "in the gap");

    // The right half shown, but filled only with an image painted fully transparent: its shape
    // still opens the mask.
    let right = d.node(mask).unwrap().children[1];
    let n = d.get_mut(right).unwrap();
    n.opacity = 1.0;
    n.fills = vec![figcraft_color::Paint { opacity: 0.0, ..figcraft_color::Paint::image("img", figcraft_color::ImageScaleMode::Fill) }];
    assert_eq!(d.hit_test(page, at, 0.0, None), Some(bar), "through the image's shape in the second copy");
    assert!(crate::geometry::layers_at(&d, page, at, 0.0, None).iter().any(|(i, _)| *i == bar));
    assert_eq!(d.hit_test(page, Point::new(55.0, 5.0), 0.0, None), None, "in the gap");
}

/// A clear alpha mask inside a repeated vector mask still shapes the vector mask's outline: its
/// layers stay in every copy of the export.
#[test]
fn a_clear_alpha_mask_in_a_vector_mask_keeps_its_shapes() {
    let mut d = Document::new("clear in vector");
    let page = d.first_page().unwrap();
    let g = d.create(page, NodeKind::Group, "G", 0.0, 0.0, 20.0, 20.0).unwrap();
    let mask = d.create(g, NodeKind::Group, "Mask", 0.0, 0.0, 20.0, 20.0).unwrap();
    let clear = d.create(mask, NodeKind::Group, "Clear", 0.0, 0.0, 20.0, 20.0).unwrap();
    d.create(clear, NodeKind::Rectangle, "Shape", 0.0, 0.0, 20.0, 20.0).unwrap();
    let c = d.get_mut(clear).unwrap();
    (c.is_mask, c.opacity) = (true, 0.0);
    let m = d.get_mut(mask).unwrap();
    (m.is_mask, m.mask_type) = (true, crate::MaskType::Vector);
    d.create(g, NodeKind::Rectangle, "Masked", 0.0, 0.0, 20.0, 20.0).unwrap();
    d.get_mut(g).unwrap().repeat = Some(Box::new(Repeat { kind: RepeatKind::Horizontal, count: 3, offset: 4.0 }));
    let applied = d.with_repeats_applied(&[page]).unwrap();
    assert_eq!(applied.nodes().filter(|n| n.name == "Shape").count(), 3);
}

/// A boolean operand whose own fill tiles a repeated source, and which another layer tiles in
/// turn: as that pattern's source its paints are drawn, so the source's copies are made.
#[test]
fn an_operand_that_is_also_a_pattern_source_brings_its_own_pattern_along() {
    let mut d = Document::new("operand source");
    let page = d.first_page().unwrap();
    let source = d.create(page, NodeKind::Group, "Source", 300.0, 0.0, 10.0, 10.0).unwrap();
    d.create(source, NodeKind::Rectangle, "S", 0.0, 0.0, 10.0, 10.0).unwrap();
    d.get_mut(source).unwrap().repeat = Some(Box::new(Repeat { kind: RepeatKind::Horizontal, count: 3, offset: 2.0 }));
    let g = d.create(page, NodeKind::Group, "G", 0.0, 0.0, 20.0, 20.0).unwrap();
    // The tiling layer first, so the walk meets the operand as an operand before as a source.
    let tiler = d.create(g, NodeKind::Rectangle, "Tiler", 0.0, 0.0, 20.0, 20.0).unwrap();
    let bo = d.create(g, NodeKind::BooleanOp { op: crate::BoolOp::Union }, "Union", 0.0, 0.0, 20.0, 20.0).unwrap();
    let operand = filled(&mut d, bo, source);
    d.get_mut(tiler).unwrap().fills = vec![pattern(operand, true)];
    d.get_mut(g).unwrap().repeat = Some(Box::new(Repeat { kind: RepeatKind::Horizontal, count: 2, offset: 2.0 }));
    let applied = d.with_repeats_applied(&[g]).unwrap();
    assert_eq!(applied.node(source).unwrap().repeat_shown(), None, "the source's copies are made");
}

/// Nothing in a fully transparent alpha mask is drawn: a pattern there of an oversized repeat
/// doesn't stop the export, and the mask stays to end its run.
#[test]
fn a_clear_alpha_masks_patterns_are_not_followed() {
    let mut d = Document::new("clear mask");
    let page = d.first_page().unwrap();
    let source = oversized(&mut d, page);
    let g = d.create(page, NodeKind::Group, "G", 0.0, 200.0, 20.0, 20.0).unwrap();
    let mask = d.create(g, NodeKind::Group, "Mask", 0.0, 0.0, 20.0, 20.0).unwrap();
    filled(&mut d, mask, source);
    let m = d.get_mut(mask).unwrap();
    (m.is_mask, m.opacity) = (true, 0.0);
    d.create(g, NodeKind::Rectangle, "Masked", 0.0, 0.0, 20.0, 20.0).unwrap();
    d.get_mut(g).unwrap().repeat = Some(Box::new(Repeat { kind: RepeatKind::Horizontal, count: 2, offset: 2.0 }));
    let applied = d.with_repeats_applied(&[g]).unwrap();
    assert_eq!(applied.nodes().filter(|n| n.is_mask).count(), 2, "the mask stays in each copy");
}

/// A repeated vector mask of an empty, unfilled frame: its box is its outline, so the masked
/// layer is clicked and listed through a later copy, and not in the gap after it.
#[test]
fn a_masked_layer_is_picked_through_an_empty_frame_of_a_repeated_vector_mask() {
    let mut d = Document::new("empty frame mask");
    let page = d.first_page().unwrap();
    // Mask copies at 0..10, 20..30 and 40..50.
    let mask = d.create(page, NodeKind::Group, "Mask", 0.0, 0.0, 10.0, 10.0).unwrap();
    let frame = d.create(mask, NodeKind::Frame, "Empty", 0.0, 0.0, 10.0, 10.0).unwrap();
    d.get_mut(frame).unwrap().fills.clear();
    let m = d.get_mut(mask).unwrap();
    (m.is_mask, m.mask_type) = (true, crate::MaskType::Vector);
    m.repeat = Some(Box::new(Repeat { kind: RepeatKind::Horizontal, count: 3, offset: 10.0 }));
    let bar = d.create(page, NodeKind::Rectangle, "Bar", 0.0, 0.0, 50.0, 10.0).unwrap();
    d.get_mut(bar).unwrap().fills = vec![figcraft_color::Paint::solid(figcraft_color::Color::BLACK)];
    let at = Point::new(45.0, 5.0);
    assert_eq!(d.hit_test(page, at, 0.0, None), Some(bar), "through the third copy");
    assert!(crate::geometry::layers_at(&d, page, at, 0.0, None).iter().any(|(i, _)| *i == bar));
    let gap = Point::new(35.0, 5.0);
    assert_eq!(d.hit_test(page, gap, 0.0, None), None, "in the gap");
    assert!(!crate::geometry::layers_at(&d, page, gap, 0.0, None).iter().any(|(i, _)| *i == bar));
}

/// A vector mask's region with no shown paint isn't in its outline: nothing is picked through it.
#[test]
fn a_vector_mask_region_without_a_shown_paint_lets_nothing_through() {
    let mut d = Document::new("unpainted region");
    let page = d.first_page().unwrap();
    let mask = d.create(page, NodeKind::Group, "Mask", 0.0, 0.0, 10.0, 10.0).unwrap();
    let square = figcraft_geom::rounded_rect(10.0, 10.0, [0.0; 4], 0.0);
    let mut network = crate::VectorNetwork::from_path(&square);
    for r in &mut network.regions {
        r.fills = Some(vec![figcraft_color::Paint { visible: false, ..figcraft_color::Paint::solid(figcraft_color::Color::BLACK) }]);
    }
    d.create(mask, NodeKind::Vector { network: network.into() }, "Shape", 0.0, 0.0, 10.0, 10.0).unwrap();
    let m = d.get_mut(mask).unwrap();
    (m.is_mask, m.mask_type) = (true, crate::MaskType::Vector);
    m.repeat = Some(Box::new(Repeat { kind: RepeatKind::Horizontal, count: 2, offset: 10.0 }));
    let bar = d.create(page, NodeKind::Rectangle, "Bar", 0.0, 0.0, 30.0, 10.0).unwrap();
    d.get_mut(bar).unwrap().fills = vec![figcraft_color::Paint::solid(figcraft_color::Color::BLACK)];
    assert_ne!(d.hit_test(page, Point::new(25.0, 5.0), 0.0, None), Some(bar));
}

/// A stroke the writers skip (no weight) tiles nothing, so its pattern's source isn't expanded; a
/// stroke they draw brings it along.
#[test]
fn a_pattern_on_a_stroke_without_weight_is_not_followed() {
    let mut d = Document::new("stroke");
    let page = d.first_page().unwrap();
    let source = oversized(&mut d, page);
    let r = d.create(page, NodeKind::Rectangle, "Stroked", 0.0, 0.0, 10.0, 10.0).unwrap();
    let n = d.get_mut(r).unwrap();
    (n.strokes, n.stroke.weight) = (vec![pattern(source, true)], 0.0);
    assert!(d.with_repeats_applied(&[r]).is_ok());
    d.get_mut(r).unwrap().stroke.weight = 1.0;
    assert!(d.with_repeats_applied(&[r]).is_err(), "the stroke is drawn, and its source with it");
}

/// A copy of a text tiling a pattern of a layer copied with it tiles that copy, in its own fill
/// and in a run's, as a copied layer's fill does.
#[test]
fn applied_copies_of_a_text_tile_the_copy_of_their_source() {
    let (mut d, groups, rect) = nested(3, 1);
    let g = groups[0];
    let mut td = crate::TextData::new("Hi");
    td.style.fills = Some(vec![pattern(rect, true)]);
    let text = d.create(g, NodeKind::Text(td.into()), "T", 0.0, 0.0, 10.0, 10.0).unwrap();
    if let NodeKind::Text(t) = &mut d.get_mut(text).unwrap().kind {
        let mut run = t.style.clone();
        (run.fills, run.font_size) = (Some(vec![pattern(rect, true)]), 30.0);
        t.runs.push(crate::StyleRun { start: 1, end: 2, style: run });
    }
    d.apply_repeat(g, 100).unwrap();
    for copy in d.node(g).unwrap().children.clone() {
        let kids = &d.node(copy).unwrap().children;
        let (source, text) = (kids[0], kids[1]);
        let sources: Vec<u64> = d
            .node(text)
            .unwrap()
            .own_paints()
            .filter_map(|p| match &p.kind {
                figcraft_color::PaintKind::Pattern(pt) => Some(pt.source),
                _ => None,
            })
            .collect();
        assert!(sources.len() >= 2 && sources.iter().all(|s| *s == source.0), "{sources:?} tile {source:?}");
    }
}

/// What a fully transparent alpha mask masks isn't drawn, so its repeats aren't expanded for an
/// export; a mask that shows something, or a hidden one (which masks nothing), lets them be, and
/// so does a pattern tiling one of them elsewhere.
#[test]
fn what_a_clear_mask_masks_is_not_expanded() {
    let mut d = Document::new("clear mask");
    let page = d.first_page().unwrap();
    let g = d.create(page, NodeKind::Group, "G", 0.0, 0.0, 10.0, 10.0).unwrap();
    let mask = d.create(g, NodeKind::Rectangle, "Mask", 0.0, 0.0, 10.0, 10.0).unwrap();
    let m = d.get_mut(mask).unwrap();
    (m.is_mask, m.opacity) = (true, 0.0);
    let big = oversized(&mut d, g);
    assert!(d.with_repeats_applied(&[g]).is_ok());
    assert!(d.with_repeats_applied_to(&[g], true).is_err(), "kept to show later, it is copied");
    for (opacity, visible) in [(1.0, true), (0.0, false)] {
        let mut shown = d.clone();
        let m = shown.get_mut(mask).unwrap();
        (m.opacity, m.visible) = (opacity, visible);
        assert!(shown.with_repeats_applied(&[g]).is_err(), "opacity {opacity}, visible {visible}");
    }
    filled(&mut d, page, big);
    assert!(d.with_repeats_applied(&[page]).is_err(), "tiled elsewhere, it is drawn");
}

/// A pattern's source in a clear mask's run, inside a repeated group: it stays to be drawn by
/// itself for the pattern, but no copy of the group shows it, so the copies leave it out and its
/// layers don't count against the export's budget a thousand times over.
#[test]
fn a_source_a_clear_mask_hides_is_not_copied_with_its_group() {
    let mut d = Document::new("clear mask source");
    let page = d.first_page().unwrap();
    let g = d.create(page, NodeKind::Group, "G", 0.0, 0.0, 10.0, 10.0).unwrap();
    d.create(g, NodeKind::Rectangle, "Dot", 0.0, 0.0, 2.0, 2.0).unwrap();
    let mask = d.create(g, NodeKind::Rectangle, "Mask", 0.0, 0.0, 10.0, 10.0).unwrap();
    let m = d.get_mut(mask).unwrap();
    (m.is_mask, m.opacity) = (true, 0.0);
    let source = d.create(g, NodeKind::Frame, "Source", 0.0, 0.0, 10.0, 10.0).unwrap();
    for i in 0..100 {
        d.create(source, NodeKind::Rectangle, "r", f64::from(i % 10), 0.0, 1.0, 1.0).unwrap();
    }
    d.get_mut(g).unwrap().repeat = Some(Box::new(Repeat { kind: RepeatKind::Horizontal, count: 1000, offset: 2.0 }));
    filled(&mut d, page, source);
    let out = d.with_repeats_applied(&[page]).unwrap();
    assert!(out.contains(source), "the source stays for its pattern");
    assert_eq!(out.nodes().filter(|n| n.name == "Dot").count(), 1000, "every copy shows the dot");
    assert_eq!(out.nodes().filter(|n| n.name == "Source").count(), 1, "the source isn't copied");
}

/// The same with the source one level further in, in a frame the clear mask hides: the frame stays
/// as the way down to the source, but the copies leave it out too.
#[test]
fn a_source_inside_a_layer_a_clear_mask_hides_is_not_copied_with_its_group() {
    let mut d = Document::new("clear mask holder");
    let page = d.first_page().unwrap();
    let g = d.create(page, NodeKind::Group, "G", 0.0, 0.0, 10.0, 10.0).unwrap();
    d.create(g, NodeKind::Rectangle, "Dot", 0.0, 0.0, 2.0, 2.0).unwrap();
    let mask = d.create(g, NodeKind::Rectangle, "Mask", 0.0, 0.0, 10.0, 10.0).unwrap();
    let m = d.get_mut(mask).unwrap();
    (m.is_mask, m.opacity) = (true, 0.0);
    let holder = d.create(g, NodeKind::Frame, "Holder", 0.0, 0.0, 10.0, 10.0).unwrap();
    let source = d.create(holder, NodeKind::Frame, "Source", 0.0, 0.0, 10.0, 10.0).unwrap();
    for i in 0..100 {
        d.create(source, NodeKind::Rectangle, "r", f64::from(i % 10), 0.0, 1.0, 1.0).unwrap();
    }
    d.get_mut(g).unwrap().repeat = Some(Box::new(Repeat { kind: RepeatKind::Horizontal, count: 1000, offset: 2.0 }));
    filled(&mut d, page, source);
    let out = d.with_repeats_applied(&[page]).unwrap();
    assert!(out.contains(source) && out.contains(holder), "the source and the way down to it stay");
    assert_eq!(out.nodes().filter(|n| n.name == "Dot").count(), 1000, "every copy shows the dot");
    assert_eq!(out.nodes().filter(|n| n.name == "Holder" || n.name == "Source").count(), 2, "neither is copied");
}

/// A repeated group both tiled as a pattern and an operand of a boolean: what a clear mask hides
/// in it isn't painted in the tiles, but still shapes the boolean's outline, as on the canvas. So
/// every copy keeps it.
#[test]
fn a_layer_a_clear_mask_hides_stays_in_copies_that_shape_an_outline() {
    let mut d = Document::new("operand and source");
    let page = d.first_page().unwrap();
    let bo = d.create(page, NodeKind::BooleanOp { op: crate::BoolOp::Union }, "Union", 0.0, 0.0, 20.0, 20.0).unwrap();
    let g = d.create(bo, NodeKind::Group, "G", 0.0, 0.0, 10.0, 10.0).unwrap();
    d.create(g, NodeKind::Rectangle, "Dot", 0.0, 0.0, 2.0, 2.0).unwrap();
    let mask = d.create(g, NodeKind::Rectangle, "Mask", 0.0, 0.0, 10.0, 10.0).unwrap();
    let m = d.get_mut(mask).unwrap();
    (m.is_mask, m.opacity) = (true, 0.0);
    d.create(g, NodeKind::Rectangle, "Hidden", 4.0, 4.0, 4.0, 4.0).unwrap();
    d.get_mut(g).unwrap().repeat = Some(Box::new(Repeat { kind: RepeatKind::Horizontal, count: 3, offset: 2.0 }));
    filled(&mut d, page, g);
    let out = d.with_repeats_applied(&[page]).unwrap();
    assert_eq!(out.nodes().filter(|n| n.name == "Hidden").count(), 3, "each copy keeps its part of the outline");
}
