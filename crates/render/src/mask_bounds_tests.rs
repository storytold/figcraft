//! Mask groups draw only over the pixels they can paint, and nested isolated layers share one
//! memory budget (#1061). Each scene renders the same with a mask's pixmaps cut to its area as with
//! the whole view (how masks drew before).

use figcraft_color::{Color, Paint};
use figcraft_doc::{Document, Effect, EffectKind, MaskType, NodeId, NodeKind, Shadow};
use figcraft_geom::Affine;
use tiny_skia::Pixmap;

use crate::draw::WHOLE_MASK_AREA;
use crate::layer_budget::{BUDGET, within};
use crate::{Options, View, render_view_single};

const ELLIPSE: NodeKind = NodeKind::Ellipse { start: 0.0, sweep: std::f64::consts::TAU, inner: 0.0 };

fn shape(d: &mut Document, parent: NodeId, kind: NodeKind, (x, y, w, h): (f64, f64, f64, f64), hex: &str) -> NodeId {
    let id = d.create(parent, kind, "Shape", x, y, w, h).unwrap();
    d.get_mut(id).unwrap().fills = vec![Paint::solid(Color::from_hex(hex).unwrap())];
    id
}

/// A group under `parent` whose first layer, `mask`, masks the rest.
fn mask_group(d: &mut Document, parent: NodeId, kind: NodeKind, rect: (f64, f64, f64, f64), mask_type: MaskType) -> (NodeId, NodeId) {
    let g = d.create(parent, NodeKind::Group, "Mask group", 0.0, 0.0, 1.0, 1.0).unwrap();
    let m = shape(d, g, kind, rect, "808080");
    let n = d.get_mut(m).unwrap();
    n.is_mask = true;
    n.mask_type = mask_type;
    (g, m)
}

fn turn(d: &mut Document, id: NodeId, degrees: f64) {
    let n = d.get_mut(id).unwrap();
    let (cx, cy) = (n.width / 2.0, n.height / 2.0);
    n.transform = n.transform * Affine::translate((cx, cy)) * Affine::rotate(degrees.to_radians()) * Affine::translate((-cx, -cy));
}

/// Nested masks (alpha, luminance, vector, a mask with opacity), rotated masks and content,
/// content with opacity, a drop shadow and a background blur, and a mask group running off the
/// right and bottom of an 800 × 600 view.
fn scene() -> (Document, NodeId) {
    let mut d = Document::new("masks");
    let p = d.first_page().unwrap();
    shape(&mut d, p, NodeKind::Rectangle, (0.0, 0.0, 800.0, 600.0), "EEEEEE");
    let (g1, _) = mask_group(&mut d, p, ELLIPSE, (100.0, 80.0, 320.0, 220.0), MaskType::Alpha);
    let c1 = shape(&mut d, g1, NodeKind::Rectangle, (60.0, 50.0, 400.0, 300.0), "E03030");
    let n = d.get_mut(c1).unwrap();
    n.opacity = 0.6;
    n.effects = vec![Effect {
        kind: EffectKind::DropShadow(Shadow { color: Color::BLACK, offset: (8.0, 12.0), radius: 10.0, ..Shadow::default() }),
        visible: true,
    }];
    let c2 = shape(&mut d, g1, NodeKind::Rectangle, (150.0, 120.0, 160.0, 90.0), "2040E0");
    turn(&mut d, c2, 30.0);
    let pane = shape(&mut d, g1, NodeKind::Rectangle, (120.0, 100.0, 140.0, 80.0), "FFFFFF33");
    d.get_mut(pane).unwrap().effects = vec![Effect { kind: EffectKind::BackgroundBlur(figcraft_doc::Blur::uniform(6.0)), visible: true }];
    // Nested: a turned luminance mask inside the first group.
    let (g2, m2) = mask_group(&mut d, g1, NodeKind::Rectangle, (200.0, 140.0, 150.0, 110.0), MaskType::Luminance);
    turn(&mut d, m2, 20.0);
    let c3 = shape(&mut d, g2, ELLIPSE, (180.0, 120.0, 200.0, 160.0), "20C060");
    d.get_mut(c3).unwrap().opacity = 0.8;
    // A vector mask with opacity running off the view.
    let (g3, m3) = mask_group(&mut d, p, NodeKind::Star { count: 5, inner_ratio: 0.5 }, (640.0, 420.0, 300.0, 300.0), MaskType::Vector);
    d.get_mut(m3).unwrap().opacity = 0.5;
    let c4 = shape(&mut d, g3, NodeKind::Rectangle, (560.0, 380.0, 500.0, 400.0), "F0A020");
    turn(&mut d, c4, -15.0);
    // An alpha mask with opacity: its own layer.
    let (g4, m4) = mask_group(&mut d, p, NodeKind::Rectangle, (20.0, 420.0, 200.0, 150.0), MaskType::Alpha);
    d.get_mut(m4).unwrap().opacity = 0.4;
    shape(&mut d, g4, ELLIPSE, (0.0, 400.0, 260.0, 190.0), "8020C0");
    (d, p)
}

fn render(d: &Document, page: NodeId, view: &View, whole: bool) -> Pixmap {
    WHOLE_MASK_AREA.with(|c| c.set(whole));
    let pix = render_view_single(d, page, view, &Options { background: Some(Color::WHITE), ..Default::default() });
    WHOLE_MASK_AREA.with(|c| c.set(false));
    pix.unwrap()
}

#[test]
fn masks_cut_to_their_area_draw_the_same() {
    let (d, page) = scene();
    let views = [
        View { origin: (0.0, 0.0), scale: 1.0, width: 800, height: 600 },
        // Fractional origin and zoom: the area's edges fall between pixels.
        View { origin: (-37.3, 12.6), scale: 1.7, width: 900, height: 700 },
        View { origin: (300.0, 200.0), scale: 0.45, width: 320, height: 240 },
        // Only part of each group in view.
        View { origin: (250.0, 250.0), scale: 2.0, width: 500, height: 400 },
    ];
    for v in &views {
        let (before, after) = (render(&d, page, v, true), render(&d, page, v, false));
        let differ = before.data().chunks(4).zip(after.data().chunks(4)).filter(|(a, b)| a != b).count();
        assert_eq!(differ, 0, "{v:?}: {differ} pixels differ");
        let colours: std::collections::BTreeSet<&[u8]> = after.data().chunks(4).collect();
        assert!(colours.len() > 3, "{v:?}: the masks show their content");
    }
}

#[test]
fn a_small_mask_holds_a_small_area() {
    let mut d = Document::new("small mask");
    let p = d.first_page().unwrap();
    let (g, _) = mask_group(&mut d, p, ELLIPSE, (100.0, 100.0, 40.0, 40.0), MaskType::Alpha);
    shape(&mut d, g, NodeKind::Rectangle, (90.0, 90.0, 60.0, 60.0), "E03030");
    let v = View { origin: (0.0, 0.0), scale: 1.0, width: 3000, height: 2000 };
    let (before, whole) = within(BUDGET, || render(&d, p, &v, true));
    let (after, cut) = within(BUDGET, || render(&d, p, &v, false));
    assert_eq!(before.data(), after.data());
    // Four 3000 × 2000 pixmaps before (96 MB), four 62 × 62 now (61.5 kB).
    assert_eq!(whole, 4 * 4 * 3000 * 2000);
    assert_eq!(cut, 4 * 4 * 62 * 62, "the mask's 40 × 40 plus its content, rounded out and a pixel round");
}

#[test]
fn a_deep_nest_of_isolated_layers_stays_within_the_budget() {
    let mut d = Document::new("deep");
    let p = d.first_page().unwrap();
    let mut parent = p;
    // 64 levels, each a full-view group at half opacity or a mask group, every one isolating.
    for i in 0..64 {
        parent = if i % 2 == 0 {
            let g = d.create(parent, NodeKind::Group, "Group", 0.0, 0.0, 1.0, 1.0).unwrap();
            d.get_mut(g).unwrap().opacity = 0.5;
            g
        } else {
            mask_group(&mut d, parent, NodeKind::Rectangle, (0.0, 0.0, 1000.0, 1000.0), MaskType::Alpha).0
        };
        shape(&mut d, parent, NodeKind::Rectangle, (0.0, 0.0, 1000.0, 1000.0), "2040E0");
    }
    let v = View { origin: (0.0, 0.0), scale: 1.0, width: 500, height: 500 };
    // Unbounded, the nest holds all its levels at once.
    let (_, all) = within(u64::MAX, || render(&d, p, &v, false));
    assert_eq!(all, 32 * 4 * 500 * 500 * 5, "32 groups of one layer, 32 mask groups of four");
    let limit = 16 << 20;
    let (pix, peak) = within(limit, || render(&d, p, &v, false));
    assert!(peak <= limit, "held {peak} bytes at once");
    // The outer levels still draw (the innermost, past the budget, are left out).
    assert_ne!(&pix.data()[..4], &[255, 255, 255, 255]);
}

#[test]
fn masks_nested_inside_masks_stop_at_the_nesting_limit() {
    // A mask's content is drawn straight from `mask_pixels`, not through `draw_layer`, so a mask
    // group inside a mask group inside… used to recurse past the limit and down the stack.
    let mut d = Document::new("deep masks");
    let p = d.first_page().unwrap();
    let mut parent = p;
    for _ in 0..2000 {
        let g = d.create(parent, NodeKind::Group, "Masking group", 0.0, 0.0, 1.0, 1.0).unwrap();
        let n = d.get_mut(g).unwrap();
        n.is_mask = true;
        n.mask_type = MaskType::Alpha;
        parent = g;
    }
    shape(&mut d, parent, NodeKind::Rectangle, (0.0, 0.0, 100.0, 100.0), "2040E0");
    shape(&mut d, p, NodeKind::Rectangle, (0.0, 0.0, 100.0, 100.0), "E04020");
    let v = View { origin: (0.0, 0.0), scale: 1.0, width: 50, height: 50 };
    let pix = render(&d, p, &v, false);
    assert_eq!(pix.width(), 50);
}

/// Red over the whole of a 200 × 100 page, masked by a blurred rectangle. Returns the mask too.
fn blurred_mask(rect: (f64, f64, f64, f64), radius: f64) -> (Document, NodeId, NodeId) {
    let mut d = Document::new("blurred mask");
    let page = d.first_page().unwrap();
    let (g, m) = mask_group(&mut d, page, NodeKind::Rectangle, rect, MaskType::Alpha);
    d.get_mut(m).unwrap().effects = vec![Effect { kind: EffectKind::LayerBlur(figcraft_doc::Blur::uniform(radius)), visible: true }];
    shape(&mut d, g, NodeKind::Rectangle, (0.0, 0.0, 200.0, 100.0), "FF0000");
    (d, page, m)
}

const PAGE: View = View { origin: (0.0, 0.0), scale: 1.0, width: 200, height: 100 };

/// A mask masks by what the layer looks like, its blur with it: soft where that is, inside and past its box.
#[test]
fn a_blurred_mask_fades_what_it_masks() {
    let shown = |radius: f64, whole: bool| {
        let (d, page, _) = blurred_mask((40.0, 20.0, 80.0, 60.0), radius);
        let p = render(&d, page, &PAGE, whole);
        [30, 39, 42, 80].map(|x| p.pixel(x, 50).unwrap().green())
    };
    let sharp = shown(0.0, false);
    assert!(sharp[0] == sharp[1] && sharp[1] > sharp[2] && sharp[2] == sharp[3], "{sharp:?}");
    let soft = shown(12.0, false);
    assert!(sharp[0] > soft[0] && soft[0] > soft[1] && soft[1] > soft[2] && soft[2] > soft[3], "{soft:?}");
    assert_eq!(soft[3], sharp[3], "whole well inside");
    assert_eq!(soft, shown(12.0, true));
}

/// It does so too while it is selected with outlines on, or an editor draws it.
#[test]
fn a_blurred_mask_masks_the_same_while_it_is_worked_on() {
    let (d, page, m) = blurred_mask((40.0, 20.0, 80.0, 60.0), 12.0);
    let shown = |options: Options| render_view_single(&d, page, &PAGE, &Options { background: Some(Color::WHITE), ..options }).unwrap();
    let plain = shown(Options::default());
    assert!(shown(Options { outlined: vec![m], ..Default::default() }).data() == plain.data(), "outlined");
    assert!(shown(Options { skip: vec![m], ..Default::default() }).data() == plain.data(), "edited");
}

/// The layer a blurred mask is drawn in is counted once: one larger than the view fits where a sharp one does, but for the
/// little that its blur reaches past that.
#[test]
fn a_blurred_mask_holds_its_layer_once() {
    let (d, page, _) = blurred_mask((-50.0, -50.0, 300.0, 200.0), 4.0);
    let four = 4 * 4 * u64::from(PAGE.width) * u64::from(PAGE.height);
    let (pix, held) = within(four, || render(&d, page, &PAGE, false));
    assert!(held <= four, "{held} of {four}");
    assert_eq!(pix.pixel(100, 50).unwrap().green(), 0);
}

/// Red masked by a translucent rectangle (20% white) that has `effect`, over a green rectangle that lies under the right
/// half of it only, nothing else on the page. In a group, the rectangle is the one layer of a group that masks.
fn backdrop_mask(effect: Option<EffectKind>, in_group: bool) -> (Document, NodeId) {
    let mut d = Document::new("backdrop mask");
    let page = d.first_page().unwrap();
    shape(&mut d, page, NodeKind::Rectangle, (100.0, 0.0, 100.0, 100.0), "00FF00");
    let rect = (40.0, 20.0, 120.0, 60.0);
    let (g, m) = mask_group(&mut d, page, if in_group { NodeKind::Group } else { NodeKind::Rectangle }, rect, MaskType::Alpha);
    let pane = if in_group { shape(&mut d, m, NodeKind::Rectangle, (0.0, 0.0, 120.0, 60.0), "FFFFFF33") } else { m };
    let n = d.get_mut(pane).unwrap();
    n.fills = vec![Paint::solid(Color::from_hex("FFFFFF33").unwrap())];
    n.effects = effect.into_iter().map(|kind| Effect { kind, visible: true }).collect();
    shape(&mut d, g, NodeKind::Rectangle, (0.0, 0.0, 200.0, 100.0), "FF0000");
    (d, page)
}

/// A mask's background blur or glass is part of what it looks like: where something lies under the mask, it masks as an
/// opaque layer does, and where nothing does, by its fill alone (#4406).
#[test]
fn a_mask_masks_by_its_backdrop_effects_too() {
    let blur = || EffectKind::BackgroundBlur(figcraft_doc::Blur::uniform(4.0));
    for in_group in [false, true] {
        let drawn = |effect: Option<EffectKind>, whole: bool| {
            let (d, page) = backdrop_mask(effect, in_group);
            WHOLE_MASK_AREA.with(|c| c.set(whole));
            let pix = render_view_single(&d, page, &PAGE, &Options { background: Some(Color::TRANSPARENT), ..Default::default() }).unwrap();
            WHOLE_MASK_AREA.with(|c| c.set(false));
            [20, 60, 140, 180].map(|x| {
                let p = pix.pixel(x, 50).unwrap();
                [p.red(), p.green(), p.alpha()]
            })
        };
        let (out, red, faint) = ([0, 0, 0], [255, 0, 255], [51, 0, 51]);
        assert_eq!(drawn(None, false), [out, faint, [51, 204, 255], [0, 255, 255]], "no effect, in a group: {in_group}");
        for (name, effect) in [("blur", blur()), ("glass", EffectKind::Glass(figcraft_doc::Glass::default()))] {
            let [a, b, c, d] = drawn(Some(effect.clone()), false);
            assert_eq!([a, c, d], [out, red, [0, 255, 255]], "{name}, in a group: {in_group}");
            if name == "blur" {
                assert_eq!(b, faint, "nothing under it, in a group: {in_group}");
            }
            assert_eq!(drawn(Some(effect), true), [a, b, c, d], "{name}, whole view, in a group: {in_group}");
        }
    }
}

/// A mask cut by the view's edge masks there as it does further in: its blur reads nothing past that edge, which would
/// fade what it masks along the sides of the window and of an exported frame (#4406).
#[test]
fn a_mask_with_a_background_blur_doesnt_fade_at_the_views_edge() {
    let (view, blur) =
        (View { origin: (110.0, 30.0), scale: 1.0, width: 40, height: 40 }, EffectKind::BackgroundBlur(figcraft_doc::Blur::uniform(12.0)));
    for in_group in [false, true] {
        let (d, page) = backdrop_mask(Some(blur.clone()), in_group);
        let pix = render_view_single(&d, page, &view, &Options { background: Some(Color::TRANSPARENT), ..Default::default() }).unwrap();
        for (x, y) in [(20, 20), (0, 20), (39, 20), (20, 0), (20, 39), (0, 0), (39, 39)] {
            let p = pix.pixel(x, y).unwrap();
            assert_eq!([p.red(), p.green(), p.alpha()], [255, 0, 255], "({x}, {y}), in a group: {in_group}");
        }
    }
    // A frame exported as it lies on its page, its edge across the mask.
    let (mut d, page) = backdrop_mask(Some(blur), false);
    let layers = d.node(page).unwrap().children.clone();
    let f = d.create(page, NodeKind::Frame, "Frame", 0.0, 0.0, 150.0, 100.0).unwrap();
    d.get_mut(f).unwrap().clip = true;
    for l in layers {
        d.reparent(l, f, None).unwrap();
    }
    let pix = crate::render_area_over(&d, &[f], &[f], figcraft_geom::Rect::new(0.0, 0.0, 150.0, 100.0), 1.0).unwrap();
    for x in [135, 149] {
        let p = pix.pixel(x, 50).unwrap();
        assert_eq!([p.red(), p.green(), p.alpha()], [255, 0, 255], "x = {x}, exported");
    }
}

/// Showing a mask doesn't change what it masks with: its background blur doesn't read its own shown copy (#4406).
#[test]
fn a_shown_mask_doesnt_blur_its_own_copy() {
    let mut d = Document::new("shown mask");
    let page = d.first_page().unwrap();
    let (g, m) = mask_group(&mut d, page, NodeKind::Rectangle, (20.0, 20.0, 160.0, 160.0), MaskType::Alpha);
    let n = d.get_mut(m).unwrap();
    n.fills = vec![Paint::solid(Color { a: 0.2, ..Color::WHITE })];
    n.effects = vec![Effect { kind: EffectKind::BackgroundBlur(figcraft_doc::Blur::uniform(12.0)), visible: true }];
    n.show_mask = true;
    shape(&mut d, g, NodeKind::Rectangle, (0.0, 0.0, 200.0, 200.0), "000000");
    let view = View { origin: (0.0, 0.0), scale: 1.0, width: 200, height: 200 };
    let pix = render_view_single(&d, page, &view, &Options { background: Some(Color::TRANSPARENT), ..Default::default() }).unwrap();
    // The 20% white copy, then black through a 20% mask: 0.2 + 0.2 * 0.8 of alpha, and 0.2 * 0.8 of white.
    let p = pix.pixel(100, 100).unwrap();
    assert!(p.alpha().abs_diff(92) <= 2 && p.red().abs_diff(41) <= 2, "{p:?}");
}
