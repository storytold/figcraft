//! Retained renders after edits inside transformed and clipping containers: every render must match
//! a full render of the same view (the engine's random walk drives whole documents through it).

use std::sync::Arc;

use figcraft_color::{Color, Paint};
use figcraft_doc::{Blur, Document, Effect, EffectKind, NodeId, NodeKind, Transform3D};
use figcraft_geom::Affine;

use crate::retained_tests::assert_same;
use crate::{Options, Retained, View, Work, render_view};

fn check(r: &mut Retained, doc: &Arc<Document>, page: NodeId, v: &View, what: &str) {
    let (shown, pix, work) = r.render(doc, page, v, &Options::default()).unwrap();
    let pix = pix.clone();
    let full = render_view(doc, page, &shown, &Options::default()).unwrap();
    assert_same(&pix, &full, &format!("{what} ({work:?})"));
}

#[test]
fn moving_a_child_of_a_rotated_frame() {
    let mut d = Document::new("rot");
    let page = d.first_page().unwrap();
    let f = d.create(page, NodeKind::Frame, "F", 100.0, 100.0, 300.0, 200.0).unwrap();
    d.get_mut(f).unwrap().transform = figcraft_geom::set_rotation_about_center(d.node(f).unwrap().transform, 300.0, 200.0, 25.0);
    let c = d.create(f, NodeKind::Rectangle, "C", 40.0, 40.0, 80.0, 60.0).unwrap();
    d.get_mut(c).unwrap().fills = vec![Paint::solid(Color::from_hex("E03030").unwrap())];
    let doc = Arc::new(d);
    let v = View { origin: (0.0, 0.0), scale: 1.0, width: 500, height: 450 };
    let mut r = Retained::default();
    check(&mut r, &doc, page, &v, "first");
    let mut d2 = (*doc).clone();
    let pw = d2.world_transform(f);
    let n = d2.get_mut(c).unwrap();
    n.transform = pw.inverse() * Affine::translate((150.0, 60.0)) * pw * n.transform;
    check(&mut r, &Arc::new(d2), page, &v, "moved");
}

/// A clipping frame whose right edge lands exactly on a pixel boundary at 40 %: float noise in
/// one render's origin and not another's put the edge a hair past the boundary, and the clip,
/// rounded outwards, let a whole column of the child through.
#[test]
fn a_clip_edge_on_a_pixel_boundary_clips_the_same_in_every_render() {
    let mut d = Document::new("clip");
    let page = d.first_page().unwrap();
    let f = d.create(page, NodeKind::Frame, "F", 212.0, 198.0, 220.0, 70.0).unwrap();
    d.get_mut(f).unwrap().fills = vec![Paint::solid(Color::from_hex("FFE0B0").unwrap())];
    let c = d.create(f, NodeKind::Rectangle, "C", 58.0, 10.0, 40.0, 40.0).unwrap();
    d.get_mut(c).unwrap().fills = vec![Paint::solid(Color::from_hex("3070E0").unwrap())];
    d.get_mut(c).unwrap().effects.push(Effect { kind: EffectKind::LayerBlur(Blur { radius: 3.0, ..Blur::default() }), visible: true });
    let doc = Arc::new(d);
    // The frame's new right edge (x 280) is device pixel 172 exactly.
    let v = View { origin: (-150.0, 132.8), scale: 0.4, width: 320, height: 240 };
    for lod in [false, true] {
        let opts = Options { lod, ..Default::default() };
        let mut r = Retained::default();
        r.render(&doc, page, &v, &opts).unwrap();
        let mut smaller = (*doc).clone();
        smaller.get_mut(f).unwrap().width = 68.0;
        smaller.get_mut(f).unwrap().height = 54.0;
        let smaller = Arc::new(smaller);
        let (shown, pix, work) = r.render(&smaller, page, &v, &opts).unwrap();
        assert!(matches!(work, Work::Partial { .. }), "{work:?}");
        let pix = pix.clone();
        assert_same(&pix, &render_view(&smaller, page, &shown, &opts).unwrap(), &format!("lod {lod}"));
    }
}
/// What a patched render reports as changed ([`Retained::patched`]) takes in every pixel that
/// differs from the image before: whoever holds that image needs no more to have the new one.
#[test]
fn a_patched_render_says_where_it_differs_from_the_one_before() {
    let mut d = Document::new("patched");
    let page = d.first_page().unwrap();
    let back = d.create(page, NodeKind::Rectangle, "Back", 0.0, 0.0, 200.0, 140.0).unwrap();
    d.get_mut(back).unwrap().fills = vec![Paint::solid(Color::from_hex("F4F6F5").unwrap())];
    let shape = d.create(page, NodeKind::Ellipse { start: 0.0, sweep: std::f64::consts::TAU, inner: 0.0 }, "Shape", 30.0, 30.0, 72.0, 49.0).unwrap();
    d.get_mut(shape).unwrap().fills = vec![Paint::solid(Color::from_hex("7FAE9C").unwrap())];
    let v = View { origin: (0.0, 0.0), scale: 3.0, width: 600, height: 400 };
    let doc = Arc::new(d);
    let mut r = Retained::default();
    r.render(&doc, page, &v, &Options::default()).unwrap();
    assert!(r.patched().is_none(), "a full render");
    let before = r.image().unwrap().clone();
    let mut d2 = (*doc).clone();
    d2.get_mut(shape).unwrap().height = 30.0;
    let d2 = Arc::new(d2);
    let (_, after, work) = r.render(&d2, page, &v, &Options::default()).unwrap();
    let after = after.clone();
    let areas = r.patched().expect("patched in place").to_vec();
    let Work::Partial { pixels } = work else { panic!("{work:?}") };
    assert_eq!(areas.iter().map(|a| u64::from(a[2]) * u64::from(a[3])).sum::<u64>(), pixels);
    let w = after.width() as usize;
    let (mut differ, mut outside) = (0, 0);
    for (i, (a, b)) in before.data().chunks_exact(4).zip(after.data().chunks_exact(4)).enumerate() {
        if a != b {
            differ += 1;
            let (x, y) = ((i % w) as u32, (i / w) as u32);
            outside += usize::from(!areas.iter().any(|&[ax, ay, aw, ah]| x >= ax && y >= ay && x < ax + aw && y < ay + ah));
        }
    }
    assert!(differ > 1000 && outside == 0, "{differ} pixels differ, {outside} of them outside {areas:?}");
    // The same again: nothing to hand over. A pan: every pixel moved.
    r.render(&d2, page, &v, &Options::default()).unwrap();
    assert_eq!(r.patched(), Some(&[][..]));
    r.render(&d2, page, &View { origin: (2.0, 0.0), ..v }, &Options::default()).unwrap();
    assert!(r.patched().is_none(), "a pan");
}

/// A closed zigzag of `2 * teeth + 2` points, 240 × 120 units at (20, 20): a ridge.
fn ridge(d: &mut Document, page: NodeId, teeth: usize) -> NodeId {
    let mut pts = vec![figcraft_geom::Point::new(0.0, 120.0)];
    for i in 0..=teeth * 2 {
        pts.push(figcraft_geom::Point::new(240.0 * i as f64 / (teeth * 2) as f64, if i % 2 == 0 { 60.0 } else { 10.0 }));
    }
    pts.push(figcraft_geom::Point::new(240.0, 120.0));
    let network = figcraft_doc::VectorNetwork::from_points(&pts, true);
    let id = d.create(page, NodeKind::Vector { network: network.into() }, "Ridge", 20.0, 20.0, 240.0, 120.0).unwrap();
    d.get_mut(id).unwrap().fills = vec![Paint::solid(Color::from_hex("7FAE9C").unwrap())];
    id
}

fn move_point(d: &mut Document, id: NodeId, point: usize, by: (f64, f64)) {
    if let NodeKind::Vector { network } = &mut d.get_mut(id).unwrap().kind {
        network.vertices[point].x += by.0;
        network.vertices[point].y += by.1;
    }
}

/// A point of a vector dragged while the vector fills the view (zoomed to it, as the vector
/// editor does): the shape looks different only around the point's segments, and only that is
/// drawn again. (Its whole box was, and past 60 % of the view that made every frame of the
/// drag a full render.)
#[test]
fn a_moved_point_redraws_the_vector_around_it_only() {
    type Style = fn(&mut figcraft_doc::Node);
    let styles: [(&str, Style); 4] = [
        ("filled", |_| {}),
        ("stroked, mitred", |n| {
            n.strokes = vec![Paint::solid(Color::from_hex("203040").unwrap())];
            n.stroke.weight = 6.0;
            n.stroke.miter_limit = 4.0;
        }),
        ("rounded points", |n| {
            if let NodeKind::Vector { network } = &mut n.kind {
                network.vertices.iter_mut().for_each(|v| v.radius = 9.0);
            }
        }),
        ("stroked only", |n| {
            n.fills.clear();
            n.strokes = vec![Paint::solid(Color::from_hex("203040").unwrap())];
            n.stroke.weight = 3.0;
        }),
    ];
    for (what, style) in styles {
        let mut d = Document::new("ridge");
        let page = d.first_page().unwrap();
        let id = ridge(&mut d, page, 6);
        style(d.get_mut(id).unwrap());
        let doc = Arc::new(d);
        // The ridge is 720 × 360 of the view's 780 × 420 pixels.
        let v = View { origin: (10.0, 10.0), scale: 3.0, width: 780, height: 420 };
        let mut r = Retained::default();
        check(&mut r, &doc, page, &v, what);
        let mut d2 = (*doc).clone();
        move_point(&mut d2, id, 6, (4.0, -7.0));
        let d2 = Arc::new(d2);
        let (_, _, work) = r.render(&d2, page, &v, &Options::default()).unwrap();
        let Work::Partial { pixels } = work else { panic!("{what}: a full render ({work:?})") };
        // A tooth of six each way from the point, and what the stroke adds (36 pixels each way
        // for the mitred one); the ridge's box is 259,200 pixels.
        assert!(pixels < 780 * 420 * 2 / 5, "{what}: {pixels} pixels drawn again");
        check(&mut r, &d2, page, &v, what);
        // And back: the same again.
        let (_, _, work) = r.render(&doc, page, &v, &Options::default()).unwrap();
        assert!(matches!(work, Work::Partial { .. }), "{what}: {work:?}");
        check(&mut r, &doc, page, &v, what);
    }
}

/// What depends on the whole outline is drawn again whole: a gradient laid out in the vector's
/// box, dashes that run on from the moved point, an open path's closing line.
#[test]
fn a_moved_point_redraws_a_vector_whole_when_its_look_depends_on_all_of_it() {
    type Style = fn(&mut figcraft_doc::Node);
    let styles: [(&str, Style); 3] = [
        ("dashed", |n| {
            n.strokes = vec![Paint::solid(Color::from_hex("203040").unwrap())];
            n.stroke.weight = 3.0;
            n.stroke.dashes = vec![8.0, 5.0];
        }),
        ("a shadow", |n| n.effects.push(Effect::inner_shadow())),
        ("an open path", |n| {
            if let NodeKind::Vector { network } = &mut n.kind {
                network.segments.pop();
            }
        }),
    ];
    for (what, style) in styles {
        let mut d = Document::new("ridge");
        let page = d.first_page().unwrap();
        let id = ridge(&mut d, page, 6);
        style(d.get_mut(id).unwrap());
        let doc = Arc::new(d);
        let v = View { origin: (10.0, 10.0), scale: 3.0, width: 780, height: 420 };
        let mut r = Retained::default();
        check(&mut r, &doc, page, &v, what);
        let mut d2 = (*doc).clone();
        move_point(&mut d2, id, 6, (4.0, -7.0));
        let d2 = Arc::new(d2);
        assert_eq!(r.render(&d2, page, &v, &Options::default()).unwrap().2, Work::Full, "{what}");
        check(&mut r, &d2, page, &v, what);
    }
}

/// A vector's strokes are as wide on the page as its transform makes them. Scaled up with its
/// points scaled down to match, its paths stay where they were and every stroke doubles: with a
/// point moved too, all of it is drawn again, not the area around that point.
#[test]
fn a_moved_point_with_a_scaled_vector_redraws_all_of_it() {
    let mut d = Document::new("ridge");
    let page = d.first_page().unwrap();
    let id = ridge(&mut d, page, 6);
    let n = d.get_mut(id).unwrap();
    n.strokes = vec![Paint::solid(Color::from_hex("203040").unwrap())];
    n.stroke.weight = 3.0;
    let doc = Arc::new(d);
    let v = View { origin: (10.0, 10.0), scale: 3.0, width: 780, height: 420 };
    let mut r = Retained::default();
    check(&mut r, &doc, page, &v, "first");
    let mut d2 = (*doc).clone();
    let n = d2.get_mut(id).unwrap();
    n.transform *= Affine::scale(2.0);
    (n.width, n.height) = (n.width / 2.0, n.height / 2.0);
    if let NodeKind::Vector { network } = &mut n.kind {
        for p in &mut network.vertices {
            (p.x, p.y) = (p.x / 2.0, p.y / 2.0);
        }
    }
    move_point(&mut d2, id, 6, (2.0, -3.5));
    check(&mut r, &Arc::new(d2), page, &v, "scaled, a point moved");
}

/// A shape edited inside a card with a drop shadow: the card's shadow is cast from its outline,
/// which the shape can't change, so only the shape's area is drawn again. (The card's whole
/// area was, shadow and all: at a zoom where the card is larger than the view, every frame of
/// a drag was a full render.)
#[test]
fn an_edit_inside_a_card_with_a_shadow_redraws_the_edited_layer_only() {
    let c = crate::zoom_bench_tests::card(true);
    let v = View { origin: (488.0, 372.0), scale: 3.0, width: 600, height: 400 };
    let doc = Arc::new(c.doc.clone());
    let mut r = Retained::default();
    check(&mut r, &doc, c.page, &v, "first");
    let mut d2 = (*doc).clone();
    d2.get_mut(c.shape).unwrap().height = 30.0;
    let d2 = Arc::new(d2);
    let (_, _, work) = r.render(&d2, c.page, &v, &Options::default()).unwrap();
    // The shape is 72 x 49 units, 216 x 147 pixels here; the card and its shadow fill the view.
    let Work::Partial { pixels } = work else { panic!("a full render: {work:?}") };
    assert!(pixels < 230 * 160, "{pixels} pixels drawn again");
    check(&mut r, &d2, c.page, &v, "edited");
}

/// Zoomed out with levels of detail a shadow is cast from its layer's pixels, and those change
/// with what its children paint: a child on the layer's edge changes the edge's pixels, and
/// with them the shadow, away from the child.
#[test]
fn an_edit_inside_a_layer_whose_shadow_is_cast_from_its_pixels_redraws_the_shadow() {
    let mut d = Document::new("lod");
    let page = d.first_page().unwrap();
    let f = d.create(page, NodeKind::Frame, "F", 101.0, 100.0, 60.0, 60.0).unwrap();
    let n = d.get_mut(f).unwrap();
    n.fills = vec![Paint::solid(Color::from_hex("F4F6F5").unwrap())];
    n.clip = false;
    n.effects.push(Effect {
        kind: EffectKind::DropShadow(figcraft_doc::Shadow {
            color: Color::BLACK,
            offset: (100.0, 0.0),
            radius: 0.0,
            show_behind: true,
            ..Default::default()
        }),
        visible: true,
    });
    let c = d.create(f, NodeKind::Rectangle, "C", 0.0, 0.0, 40.0, 40.0).unwrap();
    d.get_mut(c).unwrap().fills = vec![Paint::solid(Color::from_hex("E03030").unwrap())];
    let opts = Options { lod: true, ..Default::default() };
    let v = View { origin: (0.0, 0.0), scale: 0.5, width: 200, height: 150 };
    let same = |r: &mut Retained, doc: &Arc<Document>, what: &str| {
        let (shown, pix, work) = r.render(doc, page, &v, &opts).unwrap();
        let pix = pix.clone();
        // To the pixel: what differs here is one column of the shadow, less than `assert_same` lets pass.
        let full = render_view(doc, page, &shown, &opts).unwrap();
        let differ = pix.data().iter().zip(full.data()).filter(|(a, b)| a != b).count();
        assert_eq!(differ, 0, "{what} ({work:?})");
    };
    let doc = Arc::new(d);
    let mut r = Retained::default();
    same(&mut r, &doc, "first");
    let mut d2 = (*doc).clone();
    d2.get_mut(c).unwrap().visible = false;
    same(&mut r, &Arc::new(d2), "the child hidden");
}

/// A preserved 3D parent tilted about X, with a child tilted about Y: the child paints outside the
/// parent's flat composition's box. Rotating the parent must damage the child's whole projected
/// area, not only the flat bounds, or the previous image's child pixels scatter around the new
/// one until another edit redraws them.
#[test]
fn rotating_a_preserved_3d_parent_redraws_its_child_where_it_paints() {
    let mut d = Document::new("preserved 3d retained");
    let page = d.first_page().unwrap();
    let parent = d.create(page, NodeKind::Frame, "Parent", 100.0, 100.0, 300.0, 300.0).unwrap();
    d.get_mut(parent).unwrap().fills = vec![Paint::solid(Color::from_hex("F4F6F5").unwrap())];
    d.get_mut(parent).unwrap().clip = false;
    let child = d.create(parent, NodeKind::Rectangle, "Child", 70.0, 70.0, 160.0, 120.0).unwrap();
    d.get_mut(child).unwrap().fills = vec![Paint::solid(Color::from_hex("E03030").unwrap())];
    d.get_mut(parent)
        .unwrap()
        .effects
        .push(Effect { kind: EffectKind::Transform3D(Transform3D { rotation: [60.0, 0.0, 0.0], ..Transform3D::default() }), visible: true });
    d.get_mut(child).unwrap().effects.push(Effect {
        kind: EffectKind::Transform3D(Transform3D { rotation: [0.0, 60.0, 0.0], depth: 200.0, ..Transform3D::default() }),
        visible: true,
    });
    let doc = Arc::new(d);
    let v = View { origin: (0.0, 0.0), scale: 1.0, width: 700, height: 650 };
    let mut r = Retained::default();
    check(&mut r, &doc, page, &v, "initial");

    for rotation in [[40.0, 0.0, 0.0], [70.0, 20.0, 0.0], [20.0, -30.0, 0.0]] {
        let mut after = (*doc).clone();
        let EffectKind::Transform3D(t) = &mut after.get_mut(parent).unwrap().effects[0].kind else { panic!("the parent's 3D effect") };
        t.rotation = rotation;
        let after = Arc::new(after);
        let (shown, pix, work) = r.render(&after, page, &v, &Options::default()).unwrap();
        let pix = pix.clone();
        assert_same(&pix, &render_view(&after, page, &shown, &Options::default()).unwrap(), &format!("parent rotation {rotation:?} ({work:?})"));
    }
}
