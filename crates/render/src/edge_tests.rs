//! What a layer paints is cut by its outline once: a pixel the outline covers in part shows as
//! much of the layer as it covers, however many effects and fills end there.

use figcraft_color::{BlendMode, Color, Paint};
use figcraft_doc::{Blur, Document, Effect, EffectKind, NodeKind, Shadow};

use super::*;

const SIZE: u32 = 64;

/// A five-sided dot (straight edges cover the same however they are drawn) on a flat grey frame, `scale` pixels a unit.
fn dot(blend: BlendMode, fill: Paint, effects: &[EffectKind], scale: f64) -> Pixmap {
    let mut d = Document::new("one edge");
    let p = d.first_page().unwrap();
    let f = d.create(p, NodeKind::Frame, "Frame", 0.0, 0.0, f64::from(SIZE), f64::from(SIZE)).unwrap();
    d.get_mut(f).unwrap().fills = vec![Paint::solid(grey(0.5))];
    let id = d.create(f, NodeKind::Polygon { count: 5 }, "Dot", 12.3, 12.6, 40.0, 40.0).unwrap();
    let n = d.get_mut(id).unwrap();
    n.blend = blend;
    n.fills = vec![fill];
    n.effects = effects.iter().map(|kind| Effect { kind: kind.clone(), visible: true }).collect();
    render_node(&d, f, scale).unwrap()
}

fn grey(v: f32) -> Color {
    Color::new(v, v, v, 1.0)
}

/// A half-strength black shadow moved far off: as an inner one it covers all of the dot evenly,
/// as a drop shadow it falls out of sight.
fn far() -> Shadow {
    Shadow { color: Color { a: 0.5, ..Color::BLACK }, offset: (100.0, 0.0), radius: 0.0, ..Shadow::default() }
}

fn red(p: &Pixmap) -> Vec<f64> {
    p.data().as_chunks::<4>().0.iter().map(|c| f64::from(c[0])).collect()
}

/// The furthest a pixel of `got` is from its place between the frame's colour and the dot's, as
/// far as the plain black dot covers it; with how many pixels lie on the edge.
fn off(got: &Pixmap, scale: f64) -> (f64, usize) {
    let plain = red(&dot(BlendMode::Normal, Paint::solid(Color::BLACK), &[], scale));
    let got_px = red(got);
    let w = got.width() as usize;
    let (out, within) = (got_px[0], got_px[got_px.len() / 2 + w / 2]);
    let mut edge = 0;
    let mut worst: f64 = 0.0;
    for (g, p) in got_px.iter().zip(&plain) {
        let cover = 1.0 - p / plain[0];
        edge += usize::from(cover > 0.02 && cover < 0.98);
        worst = worst.max((g - (out + (within - out) * cover)).abs());
    }
    (worst, edge)
}

#[test]
fn an_edge_pixel_shows_as_much_of_the_layer_as_the_outline_covers() {
    let light = Paint::solid(grey(0.9));
    let multiply = Paint { blend: BlendMode::Multiply, ..Paint::solid(grey(0.4)) };
    let inner = EffectKind::InnerShadow(far());
    let blur = EffectKind::BackgroundBlur(Blur::uniform(4.0));
    let drop = EffectKind::DropShadow(far());
    let cases: [(&str, &Paint, Vec<EffectKind>); 6] = [
        ("inner shadows", &light, vec![inner.clone(), inner.clone()]),
        ("inner shadows over a drop shadow", &light, vec![drop.clone(), inner.clone(), inner.clone()]),
        ("a fill that blends with a blurred backdrop", &multiply, vec![blur.clone()]),
        ("a fill that blends with a blurred backdrop over a drop shadow", &multiply, vec![drop.clone(), blur.clone()]),
        ("the fill, the backdrop and inner shadows", &multiply, vec![inner.clone(), blur.clone()]),
        ("all of them", &multiply, vec![drop, inner, blur]),
    ];
    for (name, fill, effects) in cases {
        for blend in [BlendMode::PassThrough, BlendMode::Normal] {
            for scale in [1.0, 1.5] {
                let (worst, edge) = off(&dot(blend, fill.clone(), &effects, scale), scale);
                assert!(edge > 60, "{name}: the dot has an edge ({edge} pixels)");
                assert!(worst <= 1.2, "{name} ({blend:?}, {scale}x): an edge pixel is {worst:.1} levels off");
            }
        }
    }
}

/// An image shown smaller averages, in a pixel the outline cuts, only the part of it inside: glass
/// under it, which has the outline cut both at once, changes nothing over a flat backdrop.
#[test]
fn an_image_over_a_blurred_backdrop_keeps_its_edge() {
    let draw = |blurred: bool| {
        let mut img = Pixmap::new(100, 100).unwrap();
        for (i, px) in img.data_mut().as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let v = if i % 100 == 0 { 0 } else { 255 };
            *px = [v, v, v, 255];
        }
        let mut d = Document::new("image edge");
        d.images.insert("columns".into(), figcraft_doc::ImageData::new(std::sync::Arc::new(encode_png(&img).unwrap()), 100, 100));
        let p = d.first_page().unwrap();
        let f = d.create(p, NodeKind::Frame, "Frame", 0.0, 0.0, 64.0, 64.0).unwrap();
        d.get_mut(f).unwrap().fills = vec![Paint::solid(Color::BLACK)];
        let r = d.create(f, NodeKind::Rectangle, "Image", 6.25, 6.0, 51.0, 51.0).unwrap();
        let n = d.get_mut(r).unwrap();
        n.fills = vec![Paint::image("columns", figcraft_color::ImageScaleMode::Fill)];
        if blurred {
            n.effects = vec![Effect { kind: EffectKind::BackgroundBlur(Blur::uniform(4.0)), visible: true }];
        }
        red(&render_node(&d, f, 1.0).unwrap())
    };
    let (plain, blurred) = (draw(false), draw(true));
    assert!(plain[30 * 64 + 6] > 40.0, "the edge pixel shows the image: {}", plain[30 * 64 + 6]);
    let worst = plain.iter().zip(&blurred).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max);
    assert!(worst <= 1.0, "a pixel is {worst} levels off");
}

/// What lies outside a frame's outline sees the backdrop as it is, not the frame's own blur of it,
/// also while the frame's backdrop is kept apart for its shadows.
#[test]
fn a_child_outside_a_blurring_frame_sees_the_backdrop_unblurred() {
    let draw = |shadow: bool| {
        let mut d = Document::new("outside");
        let p = d.first_page().unwrap();
        let f = d.create(p, NodeKind::Frame, "Frame", 0.0, 0.0, 64.0, 64.0).unwrap();
        d.get_mut(f).unwrap().fills = vec![Paint::solid(Color::WHITE)];
        for x in 0..8 {
            let s = d.create(f, NodeKind::Rectangle, "Stripe", f64::from(x) * 8.0, 0.0, 4.0, 64.0).unwrap();
            d.get_mut(s).unwrap().fills = vec![Paint::solid(Color::BLACK)];
        }
        let blur = |r: f64| Effect { kind: EffectKind::BackgroundBlur(Blur::uniform(r)), visible: true };
        let pane = d.create(f, NodeKind::Frame, "Pane", 4.0, 4.0, 24.0, 56.0).unwrap();
        let n = d.get_mut(pane).unwrap();
        (n.clip, n.blend, n.fills) = (false, BlendMode::Normal, vec![Paint { opacity: 0.2, ..Paint::solid(grey(0.5)) }]);
        n.effects = vec![blur(16.0)];
        if shadow {
            n.effects.push(Effect { kind: EffectKind::DropShadow(far()), visible: true });
        }
        let c = d.create(pane, NodeKind::Rectangle, "Outside", 28.0, 8.0, 24.0, 40.0).unwrap();
        d.get_mut(c).unwrap().effects = vec![blur(1.0)];
        d.get_mut(c).unwrap().fills = vec![Paint { opacity: 0.1, ..Paint::solid(Color::BLACK) }];
        red(&render_node(&d, f, 1.0).unwrap())
    };
    let worst = draw(false).iter().zip(&draw(true)).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max);
    assert!(worst <= 2.0, "a pixel is {worst} levels off");
}

/// The system cuts a frame's fills and what it clips together: a dark photo filling a round white
/// frame on a dark page lets none of the white through at the edge, and what only covers half of
/// the frame leaves the other half's edge as it is without it. So too over a fill whose own pixels
/// cast the frame's inner shadow (an image with a hole in it).
#[test]
fn the_system_cuts_what_a_frame_clips_with_its_fills() {
    let mut img = Pixmap::new(40, 40).unwrap();
    img.fill(tiny_skia::Color::WHITE);
    img.data_mut()[(20 * 40 + 10) * 4..][..4].fill(0);
    let holed = std::sync::Arc::new(encode_png(&img).unwrap());
    let draw = |system: bool, child: Option<f64>, image: bool| {
        let mut d = Document::new("contents");
        d.images.insert("holed".into(), figcraft_doc::ImageData::new(holed.clone(), 40, 40));
        let page = d.first_page().unwrap();
        if let NodeKind::Page { system_drawing, background, .. } = &mut d.get_mut(page).unwrap().kind {
            (*system_drawing, *background) = (system, Color::BLACK);
        }
        let f = d.create(page, NodeKind::Frame, "Round", 10.0, 10.0, 40.0, 40.0).unwrap();
        let n = d.get_mut(f).unwrap();
        (n.fills, n.clip, n.corners.radii) = (vec![Paint::solid(Color::WHITE)], true, [20.0; 4]);
        if image {
            n.fills = vec![Paint::image("holed", figcraft_color::ImageScaleMode::Fill)];
            let shade = Shadow { color: Color { a: 0.1, ..Color::BLACK }, offset: (0.0, 2.0), radius: 4.0, ..Shadow::default() };
            n.effects = vec![Effect { kind: EffectKind::InnerShadow(shade), visible: true }];
        }
        if let Some(w) = child {
            let c = d.create(f, NodeKind::Rectangle, "Photo", 0.0, 0.0, w, 40.0).unwrap();
            d.get_mut(c).unwrap().fills = vec![Paint::solid(Color::BLACK)];
        }
        let opts = Options { background: Some(Color::BLACK), ..Default::default() };
        red(&render_view(&d, page, &View { origin: (0.0, 0.0), scale: 1.0, width: 60, height: 60 }, &opts).unwrap())
    };
    for image in [false, true] {
        assert!(draw(false, Some(40.0), image).iter().any(|v| *v > 40.0), "elsewhere each is cut on its own");
        let most = draw(true, Some(40.0), image).into_iter().fold(0.0, f64::max);
        assert!(most < 2.0, "image {image}: {most} shows");
        let (half, bare) = (draw(true, Some(20.0), image), draw(true, None, image));
        for (i, (h, b)) in half.iter().zip(&bare).enumerate() {
            let want = if i % 60 < 30 { 0.0 } else { *b };
            assert!((h - want).abs() < 3.0, "image {image}, ({}, {}): {h}, not {want}", i % 60, i / 60);
        }
    }
}

/// Where a page is drawn as the system draws one, a border on one side of a shape is a band twice
/// its width along the outline, cut by the shape. With an opaque fill there is one cut for both: an
/// inside border ends with the fill, an outside one lies whole under it.
#[test]
fn the_system_cuts_a_border_by_the_shape_it_runs_along() {
    use figcraft_doc::StrokeAlign;
    // The pixels the left edge (at `edge` past pixel 10) and the border by it lie on.
    let draw = |system: bool, align: StrokeAlign, edge: f64, weight: f64, border: Color, fill: Option<Color>| {
        let mut d = Document::new("borders");
        let page = d.first_page().unwrap();
        if let NodeKind::Page { system_drawing, .. } = &mut d.get_mut(page).unwrap().kind {
            *system_drawing = system;
        }
        let r = d.create(page, NodeKind::Rectangle, "Card", 10.0 + edge, 10.0, 30.0, 30.0).unwrap();
        let n = d.get_mut(r).unwrap();
        (n.fills, n.strokes) = (fill.map(Paint::solid).into_iter().collect(), vec![Paint::solid(border)]);
        (n.stroke.weight, n.stroke.align) = (weight, align);
        let opts = Options { background: Some(Color::BLACK), ..Default::default() };
        let px = red(&render_view(&d, page, &View { origin: (0.0, 0.0), scale: 1.0, width: 60, height: 60 }, &opts).unwrap());
        [px[25 * 60 + 9], px[25 * 60 + 10]]
    };
    let near = |got: [f64; 2], want: [f64; 2]| {
        assert!(got.iter().zip(want).all(|(g, w)| (g - w * 255.0).abs() < 2.5), "{got:?}, not {want:?} of 255");
    };
    let half = |c: Color| Color { a: 0.5, ..c };
    // A thin border and no fill: three quarters of the pixel is in the band and in the shape.
    near(draw(false, StrokeAlign::Inside, 0.25, 0.5, Color::WHITE, None), [0.0, 0.5]);
    near(draw(true, StrokeAlign::Inside, 0.25, 0.5, Color::WHITE, None), [0.0, 0.75 * 0.75]);
    near(draw(true, StrokeAlign::Outside, 0.25, 0.5, Color::WHITE, None), [0.25, 0.75 * 0.25]);
    // Black at half strength inside a white card: the pixel the edge halves is half of the darkened
    // white, not half the white with half the black over it.
    near(draw(false, StrokeAlign::Inside, 0.5, 2.0, half(Color::BLACK), Some(Color::WHITE)), [0.0, 0.375]);
    near(draw(true, StrokeAlign::Inside, 0.5, 2.0, half(Color::BLACK), Some(Color::WHITE)), [0.0, 0.25]);
    // White at half strength outside it: whole in that pixel, with half the card over it.
    near(draw(false, StrokeAlign::Outside, 0.5, 2.0, half(Color::WHITE), Some(Color::WHITE)), [0.5, 0.625]);
    near(draw(true, StrokeAlign::Outside, 0.5, 2.0, half(Color::WHITE), Some(Color::WHITE)), [0.5, 0.75]);
}

/// What a border shows is the same as on other pages but along the outline: a line of a network that
/// is no part of its outline, a side the outline lacks, corners by the border's own join or a point's,
/// holes, and all of it where the budget for layers has no room for the cut.
#[test]
fn a_border_the_system_draws_keeps_all_of_itself() {
    use figcraft_doc::{Region, StrokeAlign, StrokeJoin, VectorNetwork, WindingRule};
    use figcraft_geom::{BezPath, Rect, Shape as _};
    let square = |x: f64, side: f64| Rect::new(x, x, x + side, x + side).to_path(0.1);
    let draw = |system: bool, network: &VectorNetwork, fill: bool, join: StrokeJoin, align: StrokeAlign| {
        let mut d = Document::new("borders");
        let page = d.first_page().unwrap();
        if let NodeKind::Page { system_drawing, .. } = &mut d.get_mut(page).unwrap().kind {
            *system_drawing = system;
        }
        let r = d.create(page, NodeKind::Vector { network: network.clone().into() }, "V", 10.0, 10.0, 60.0, 60.0).unwrap();
        let n = d.get_mut(r).unwrap();
        (n.fills, n.strokes) = (if fill { vec![Paint::solid(grey(0.5))] } else { vec![] }, vec![Paint::solid(Color::WHITE)]);
        (n.stroke.weight, n.stroke.align, n.stroke.join) = (4.0, align, join);
        let opts = Options { background: Some(Color::BLACK), ..Default::default() };
        render_view(&d, page, &View { origin: (0.0, 0.0), scale: 1.0, width: 80, height: 80 }, &opts).unwrap()
    };
    let alike = |network: &VectorNetwork, fill: bool, join: StrokeJoin, align: StrokeAlign, what: &str| {
        let [plain, system] = [false, true].map(|s| red(&draw(s, network, fill, join, align)));
        let off = plain.iter().zip(&system).filter(|(a, b)| (*a - *b).abs() > 40.0).count();
        assert_eq!(off, 0, "{what}, fill {fill}, {align:?}");
    };
    let mut with_line = VectorNetwork::from_path(&square(0.0, 40.0));
    let line = VectorNetwork::from_path(&BezPath::from_vec(vec![
        figcraft_geom::kurbo::PathEl::MoveTo((50.0, 0.0).into()),
        figcraft_geom::kurbo::PathEl::LineTo((50.0, 40.0).into()),
    ]));
    let first = with_line.vertices.len();
    with_line.vertices.extend(line.vertices);
    with_line.segments.extend(line.segments.into_iter().map(|s| figcraft_doc::Segment { a: s.a + first, b: s.b + first, ..s }));
    let mut holed = square(0.0, 60.0);
    holed.extend(square(20.0, 20.0));
    let mut holed = VectorNetwork::from_path(&holed);
    holed.regions = vec![Region { loops: vec![(0..4).collect(), (4..8).collect()], winding: WindingRule::EvenOdd, ..Default::default() }];
    let plain = VectorNetwork::from_path(&square(0.0, 40.0));
    let mut open = plain.clone();
    open.segments.pop();
    open.regions[0].loops[0].pop();
    let mut one_round = plain.clone();
    one_round.vertices[0].join = Some(StrokeJoin::Round);
    for fill in [true, false] {
        for align in [StrokeAlign::Inside, StrokeAlign::Outside] {
            alike(&with_line, fill, StrokeJoin::Miter, align, "a line beside the outline");
            alike(&holed, fill, StrokeJoin::Miter, align, "a hole");
            alike(&plain, fill, StrokeJoin::Round, align, "a round join");
            alike(&open, fill, StrokeJoin::Miter, align, "a side taken away");
            alike(&one_round, fill, StrokeJoin::Miter, align, "a round join at one point");
        }
        // Room for one layer of the shape's size, not for the border's in it.
        let room = 40 * 40 * 4 * 4;
        let (tight, _) = crate::layer_budget::within(room, || draw(true, &plain, fill, StrokeJoin::Miter, StrokeAlign::Inside));
        assert_eq!(red(&tight)[30 * 80 + 12], 255.0, "the border without room for its layer, fill {fill}");
    }
}

/// A frame's edge stays exactly as it is where what it clips paints nothing: a hidden child, or
/// one that reaches only half of it. A light inner shadow, cast from an image with a hole in it,
/// leaves more in an edge pixel than the outline covers of it.
#[test]
fn what_a_frame_clips_leaves_the_edge_alone_where_it_paints_nothing() {
    let mut img = Pixmap::new(40, 40).unwrap();
    img.fill(tiny_skia::Color::WHITE);
    img.data_mut()[(20 * 40 + 10) * 4..][..4].fill(0);
    let holed = std::sync::Arc::new(encode_png(&img).unwrap());
    let draw = |child: Option<bool>, back: Color| {
        let mut d = Document::new("hidden");
        d.images.insert("holed".into(), figcraft_doc::ImageData::new(holed.clone(), 40, 40));
        let page = d.first_page().unwrap();
        if let NodeKind::Page { system_drawing, .. } = &mut d.get_mut(page).unwrap().kind {
            *system_drawing = true;
        }
        let f = d.create(page, NodeKind::Frame, "Round", 10.0, 10.0, 40.0, 40.0).unwrap();
        let light = Shadow { color: Color::WHITE, offset: (100.0, 0.0), radius: 0.0, ..Shadow::default() };
        let n = d.get_mut(f).unwrap();
        (n.fills, n.clip, n.corners.radii) = (vec![Paint::image("holed", figcraft_color::ImageScaleMode::Fill)], true, [20.0; 4]);
        n.effects = vec![Effect { kind: EffectKind::InnerShadow(light), visible: true }];
        if let Some(visible) = child {
            let c = d.create(f, NodeKind::Rectangle, "Photo", 0.0, 0.0, 20.0, 40.0).unwrap();
            let n = d.get_mut(c).unwrap();
            (n.fills, n.visible) = (vec![Paint::solid(Color::BLACK)], visible);
        }
        let opts = Options { background: Some(back), ..Default::default() };
        render_view(&d, page, &View { origin: (0.0, 0.0), scale: 1.0, width: 60, height: 60 }, &opts).unwrap()
    };
    for back in [Color::BLACK, Color::TRANSPARENT] {
        let bare = draw(None, back);
        assert_eq!(bare.data(), draw(Some(false), back).data(), "a hidden child");
        let half = draw(Some(true), back);
        let right = |p: &Pixmap| (0..60).flat_map(|y| (30..60).map(move |x| (x, y))).map(|(x, y)| p.pixel(x, y)).collect::<Vec<_>>();
        assert_eq!(right(&bare), right(&half), "the half its child leaves");
    }
}
