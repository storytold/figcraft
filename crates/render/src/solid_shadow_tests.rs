//! Drop shadows cast from the layer's outline, filled solid ([`Shadow::from_outline`]).

use figcraft_color::{Color, Paint};
use figcraft_doc::{Document, Effect, EffectKind, NodeId, NodeKind, Shadow};

use crate::{Pixmap, View, render_node, render_nodes_into};

/// A sharp black shadow cast from the outline, by `offset`, grown by `spread`.
fn shadow(offset: (f64, f64), spread: f64) -> Effect {
    let s = Shadow { color: Color::BLACK, offset, radius: 0.0, spread, from_outline: true, ..Shadow::default() };
    Effect { kind: EffectKind::DropShadow(s), visible: true }
}

/// A 40 × 40 layer of `kind` at (30, 20) with a grey fill at `opacity`.
fn layer(kind: NodeKind, opacity: f32, fx: Vec<Effect>) -> (Document, NodeId) {
    let mut d = Document::new("solid");
    let p = d.first_page().unwrap();
    let n = d.create(p, kind, "L", 30.0, 20.0, 40.0, 40.0).unwrap();
    let node = d.get_mut(n).unwrap();
    (node.fills, node.clip, node.effects) = (vec![Paint::solid(Color::from_hex("787878").unwrap())], false, fx);
    node.fills[0].opacity = opacity;
    (d, n)
}

/// The alpha at each page point of node `id`, drawn alone.
fn alphas<const N: usize>(d: &Document, id: NodeId, at: [(u32, u32); N]) -> [u8; N] {
    let mut pix = Pixmap::new(140, 140).unwrap();
    render_nodes_into(d, &[id], &View { origin: (0.0, 0.0), scale: 1.0, width: 140, height: 140 }, &mut pix);
    at.map(|(x, y)| pix.pixel(x, y).unwrap().alpha())
}

#[test]
fn a_translucent_fill_casts_at_full_strength() {
    for kind in [NodeKind::Rectangle, NodeKind::Frame] {
        for opacity in [0.01, 0.5, 1.0] {
            let (d, n) = layer(kind.clone(), opacity, vec![shadow((0.0, 50.0), 0.0)]);
            assert_eq!(alphas(&d, n, [(50, 69), (50, 90), (50, 110)]), [0, 255, 0], "{kind:?}, a fill at {opacity}");
        }
        // Behind the layer it stays hidden: only the fill shows there.
        let (d, n) = layer(kind.clone(), 0.5, vec![shadow((10.0, 10.0), 0.0)]);
        assert_eq!(alphas(&d, n, [(50, 40), (75, 65)]), [128, 255], "{kind:?}");
    }
}

/// A shape without fill and stroke casts its shadow as if it were filled, and shows all of it, under
/// itself too: design files draw elevation with such a layer below a surface. One whose fill is at 0%
/// casts it too, but hides what lies behind it. A frame that shows nothing has no outline to cast from.
#[test]
fn a_shape_that_paints_nothing_casts_its_shadow() {
    let bare = |kind: NodeKind, fx| {
        let (mut d, n) = layer(kind, 1.0, fx);
        d.get_mut(n).unwrap().fills.clear();
        (d, n)
    };
    let (d, n) = bare(NodeKind::Rectangle, vec![shadow((0.0, 10.0), 0.0)]);
    assert_eq!(alphas(&d, n, [(50, 25), (50, 40), (50, 65), (50, 75)]), [0, 255, 255, 0]);
    let (d, n) = layer(NodeKind::Rectangle, 0.0, vec![shadow((0.0, 10.0), 0.0)]);
    assert_eq!(alphas(&d, n, [(50, 25), (50, 40), (50, 65), (50, 75)]), [0, 0, 255, 0]);
    let (d, n) = bare(NodeKind::Frame, vec![shadow((0.0, 10.0), 0.0)]);
    assert_eq!(alphas(&d, n, [(50, 40), (50, 65)]), [0, 0]);
}

#[test]
fn a_child_outside_its_frame_casts_nothing_for_it() {
    let (mut d, n) = layer(NodeKind::Frame, 1.0, vec![shadow((0.0, 50.0), 0.0)]);
    let c = d.create(n, NodeKind::Rectangle, "C", 30.0, 10.0, 25.0, 15.0).unwrap();
    d.get_mut(c).unwrap().fills = vec![Paint::solid(Color::WHITE)];
    assert_eq!(alphas(&d, n, [(80, 35), (80, 85), (60, 85)]), [255, 0, 255], "the child, below it, below the frame");
}

/// Another shadow of the frame, cast from its pixels, stays behind the child as it does alone.
#[test]
fn a_shadow_from_the_pixels_beside_it_is_hidden_by_them() {
    let at = |marked: bool| {
        let mut other = shadow((6.0, 0.0), 0.0);
        if let EffectKind::DropShadow(s) = &mut other.kind {
            s.from_outline = false;
        }
        let mut fx = vec![other];
        if marked {
            fx.push(shadow((0.0, 60.0), 0.0));
        }
        let (mut d, n) = layer(NodeKind::Frame, 1.0, fx);
        let c = d.create(n, NodeKind::Rectangle, "C", 30.0, 10.0, 25.0, 15.0).unwrap();
        d.get_mut(c).unwrap().fills = vec![Paint::solid(Color::WHITE)];
        d.get_mut(c).unwrap().fills[0].opacity = 0.5;
        alphas(&d, n, [(80, 35), (87, 35), (73, 25)])
    };
    assert_eq!(at(true), at(false));
}

#[test]
fn it_spreads_and_moves_by_fractions_of_a_pixel() {
    for opacity in [0.5, 1.0] {
        let (d, n) = layer(NodeKind::Frame, opacity, vec![shadow((0.0, 0.0), 0.5)]);
        // Half a pixel of a translucent fill's shadow is cut by as much again.
        let half = if opacity < 1.0 { 16 } else { 32 };
        assert_eq!(alphas(&d, n, [(50, 18), (50, 19)]).map(|a| a.div_ceil(4)), [0, half], "spread, a fill at {opacity}");
        let (d, n) = layer(NodeKind::Frame, opacity, vec![shadow((0.5, 50.5), 0.0)]);
        assert_eq!(
            alphas(&d, n, [(50, 70), (50, 71), (30, 90), (70, 90)]).map(|a| a.div_ceil(4)),
            [half, 64, half, half],
            "moved, a fill at {opacity}"
        );
    }
}

/// A hairline ring round a translucent fill, a shadow half a pixel larger than its layer: along a
/// side on a whole pixel it covers half of the next one and is half of itself there. Round an
/// opaque fill it is cast in full.
#[test]
fn a_hairline_ring_is_fainter_round_a_translucent_fill() {
    for (opacity, want) in [(0.01, 64), (0.5, 64), (1.0, 128)] {
        let (d, n) = layer(NodeKind::Frame, opacity, vec![shadow((0.0, 0.0), 0.5)]);
        let [out, near, far] = alphas(&d, n, [(50, 18), (50, 19), (29, 40)]);
        assert!(out == 0 && near.abs_diff(want) <= 2 && near.abs_diff(far) <= 1, "a fill at {opacity}: {out}, {near}, {far}");
        // Where the layer lies, only its fill shows.
        let [inside] = alphas(&d, n, [(50, 20)]);
        assert!(inside.abs_diff((opacity * 255.0).round() as u8) <= 1, "a fill at {opacity}: {inside}");
    }
}

/// What cuts the ring outside is a box round it: along a circle, away from the box's sides, the
/// pixels beside the layer show all of the shadow.
#[test]
fn a_hairline_ring_is_whole_along_a_curve() {
    let ring = |show_behind| {
        let (mut d, n) = layer(NodeKind::Rectangle, 0.01, vec![shadow((0.0, 0.0), 0.5)]);
        let node = d.get_mut(n).unwrap();
        node.corners.radii = [20.0; 4];
        if let EffectKind::DropShadow(s) = &mut node.effects[0].kind {
            s.show_behind = show_behind;
        }
        // Down and right of the circle: the pixels just past it.
        alphas(&d, n, [(66, 52), (65, 53), (63, 55), (62, 56)])
    };
    let (cut, whole) = (ring(false), ring(true));
    assert!(whole.iter().any(|a| (1..200).contains(a)), "{whole:?}");
    assert!(cut.iter().zip(whole).all(|(c, w)| c.abs_diff(w) <= 2), "{cut:?}, {whole:?}");
}

/// The layer's side in the middle of a pixel: outside and inside share it, and a shadow that
/// covers it whole shows on the half outside.
#[test]
fn a_shadow_past_a_side_between_pixels_shows_outside_it() {
    let (mut d, n) = layer(NodeKind::Frame, 0.5, vec![shadow((0.0, 0.0), 3.0)]);
    d.get_mut(n).unwrap().transform = figcraft_geom::Affine::translate((30.0, 20.5));
    // The pixel holds half a shadow and half of the half-opaque fill, one over the other.
    let [above, edge, inside] = alphas(&d, n, [(50, 19), (50, 20), (50, 21)]);
    assert!(above == 255 && edge.abs_diff(160) <= 2 && inside == 128, "{above}, {edge}, {inside}");
}

/// A pixel whose upper left corner the layer covers and whose lower right one its shadow does: the
/// two have nothing in common there, so neither takes from the other.
#[test]
fn a_shadow_and_its_layer_at_opposite_corners_of_a_pixel_both_show() {
    let (mut d, n) = layer(NodeKind::Rectangle, 0.5, vec![shadow((40.0, 40.0), 0.0)]);
    d.get_mut(n).unwrap().transform = figcraft_geom::Affine::translate((30.5, 20.5));
    let [corner, layer_only] = alphas(&d, n, [(70, 60), (70, 20)]);
    assert!(layer_only.abs_diff(32) <= 2 && corner >= layer_only + 24, "{corner}, {layer_only}");
}

/// The points a triangle's corners grow to reach past the spread: none of them is cut off.
#[test]
fn a_translucent_fills_spread_shadow_keeps_its_points() {
    let draw = |show_behind| {
        let (mut d, n) = layer(NodeKind::Polygon { count: 3 }, 0.5, vec![shadow((0.0, 0.0), 8.0)]);
        let node = d.get_mut(n).unwrap();
        node.transform = figcraft_geom::Affine::translate((50.0, 50.0));
        if let EffectKind::DropShadow(s) = &mut node.effects[0].kind {
            s.show_behind = show_behind;
        }
        let mut pix = Pixmap::new(140, 140).unwrap();
        render_nodes_into(&d, &[n], &View { origin: (0.0, 0.0), scale: 1.0, width: 140, height: 140 }, &mut pix);
        pix
    };
    let (cut, whole) = (draw(false), draw(true));
    let alpha = |p: &Pixmap, i: usize| p.pixels()[i].alpha();
    // Above the triangle's box, past the spread.
    assert!((0..140 * 40).any(|i| alpha(&whole, i) > 0));
    assert!((0..140 * 50).all(|i| alpha(&whole, i) == alpha(&cut, i)));
}

/// Measured on the system's graphics: round a translucent fill a blurred shadow ends its radius out,
/// where round an opaque one its tail goes on.
#[test]
fn a_translucent_fills_blurred_shadow_ends_its_radius_out() {
    let past = |opacity| {
        let mut s = shadow((0.0, 0.0), 0.0);
        if let EffectKind::DropShadow(s) = &mut s.kind {
            s.radius = 12.0;
        }
        let (mut d, n) = layer(NodeKind::Rectangle, opacity, vec![s]);
        d.get_mut(n).unwrap().transform = figcraft_geom::Affine::translate((50.0, 50.0));
        alphas(&d, n, [(37, 70), (38, 70)])
    };
    let ([out, _], [tail, _]) = (past(0.5), past(1.0));
    assert!(out == 0 && tail > 0, "{out}, {tail}");
    assert!(past(0.5)[1] > 0, "up to there it shows");
}

/// The fill and an outside stroke shrink as one shape: a square 40 wide with a stroke of 4 casts one 48
/// wide, 42 when shrunk by 3.
#[test]
fn a_stroked_layer_shrinks_as_one_shape() {
    for (kind, marked) in [(NodeKind::Rectangle, true), (NodeKind::Frame, true), (NodeKind::Rectangle, false)] {
        let (mut d, n) = layer(kind.clone(), 1.0, vec![shadow((0.0, 60.0), -3.0)]);
        let node = d.get_mut(n).unwrap();
        if let EffectKind::DropShadow(s) = &mut node.effects[0].kind {
            s.from_outline = marked;
        }
        node.clip = true;
        node.strokes = vec![Paint::solid(Color::WHITE)];
        (node.stroke.weight, node.stroke.align) = (4.0, figcraft_doc::StrokeAlign::Outside);
        let at = alphas(&d, n, [(50, 78), (50, 79), (50, 81), (50, 100), (50, 120), (50, 121), (28, 100), (29, 100), (70, 100), (71, 100)]);
        assert_eq!(at, [0, 255, 255, 255, 255, 0, 0, 255, 255, 0], "{kind:?}, from the outline {marked}");
    }
}

/// An export takes in the spread an unclipped frame's shadow is drawn with.
#[test]
fn an_unclipped_frames_export_takes_in_the_spread() {
    let (d, n) = layer(NodeKind::Frame, 1.0, vec![shadow((0.0, 0.0), 6.0)]);
    let p = render_node(&d, n, 1.0).unwrap();
    assert_eq!((p.width(), p.height()), (52, 52));
}

/// An export makes room for a frame's shadow round the frame, not round its children: theirs are
/// taken in by themselves.
#[test]
fn an_export_grows_by_the_shadow_round_the_frame_alone() {
    let size = |own: bool, child_shadow: bool| {
        let (mut d, n) = layer(NodeKind::Frame, 1.0, if own { vec![shadow((0.0, 20.0), 0.0)] } else { vec![] });
        let c = d.create(n, NodeKind::Rectangle, "C", 30.0, 25.0, 20.0, 10.0).unwrap();
        let c = d.get_mut(c).unwrap();
        c.fills = vec![Paint::solid(Color::WHITE)];
        if child_shadow {
            c.effects = vec![shadow((0.0, 9.0), 0.0)];
        }
        let p = render_node(&d, n, 1.0).unwrap();
        (p.width(), p.height())
    };
    // The child reaches 10 past the right edge, and its shadow 4 past the bottom one.
    assert_eq!([size(false, false), size(false, true)], [(50, 40), (50, 44)]);
    // The frame's shadow reaches 20 below the frame, past the child's.
    assert_eq!([size(true, false), size(true, true)], [(50, 60), (50, 60)]);
}

/// A group has no outline of its own: its pixels cast the shadow, as without the mark.
#[test]
fn a_group_casts_from_its_pixels() {
    let mut d = Document::new("group");
    let p = d.first_page().unwrap();
    let g = d.create(p, NodeKind::Group, "G", 30.0, 20.0, 40.0, 40.0).unwrap();
    let r = d.create(g, NodeKind::Rectangle, "R", 0.0, 0.0, 25.0, 40.0).unwrap();
    d.get_mut(r).unwrap().fills = vec![Paint::solid(Color::WHITE)];
    d.get_mut(g).unwrap().effects = vec![shadow((0.0, 50.0), 0.0)];
    assert_eq!(alphas(&d, g, [(40, 90), (60, 90)]), [255, 0]);
}

/// A colour emoji has no outline to cast from, or one that isn't what it draws: its shadow comes from
/// its pixels. (Skips where the machine has no colour emoji face: no font ships here.)
#[test]
fn a_colour_emoji_casts_from_its_pixels() {
    figcraft_text::scan_system_fonts();
    let face =
        figcraft_text::db().write().unwrap().emoji_fallbacks().into_iter().find(|f| f.has_color()).map(|f| (f.family.clone(), f.style.clone()));
    let Some((family, style)) = face else { return };
    let shadowed = |from_outline| {
        let mut d = Document::new("emoji");
        let p = d.first_page().unwrap();
        let mut t = figcraft_doc::TextData::new("\u{1F600}");
        (t.style.font_family, t.style.font_style, t.style.font_size) = (family.clone(), style.clone(), 40.0);
        let n = d.create(p, NodeKind::Text(t.into()), "T", 10.0, 0.0, 100.0, 60.0).unwrap();
        let s = Shadow { color: Color::BLACK, offset: (0.0, 70.0), radius: 0.0, from_outline, ..Shadow::default() };
        d.get_mut(n).unwrap().effects = vec![Effect { kind: EffectKind::DropShadow(s), visible: true }];
        let mut pix = Pixmap::new(140, 140).unwrap();
        render_nodes_into(&d, &[n], &View { origin: (0.0, 0.0), scale: 1.0, width: 140, height: 140 }, &mut pix);
        pix.pixels()[140 * 70..].iter().map(|p| p.alpha()).collect::<Vec<_>>()
    };
    let marked = shadowed(true);
    assert!(marked.iter().filter(|a| **a == 255).count() > 200, "the emoji's shadow");
    assert!(marked == shadowed(false), "cast from the pixels");
}
