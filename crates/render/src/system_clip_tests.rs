//! What a clipping frame's edge does to the layers inside it, on a page drawn as the system draws
//! ([`Document::system_drawing`]).

use figcraft_color::{Color, Paint};
use figcraft_doc::{Blur, Document, Effect, EffectKind, NodeId, NodeKind};

use crate::{Options, View, render_view};

/// The coverage of a pixel that the left side of a frame without fills crosses in the middle, with
/// `fill` in the frame.
fn at_the_side(system: bool, fill: impl Fn(&mut Document, NodeId)) -> f64 {
    let mut d = Document::new("clip");
    let page = d.first_page().unwrap();
    if let NodeKind::Page { system_drawing, .. } = &mut d.get_mut(page).unwrap().kind {
        *system_drawing = system;
    }
    let frame = d.create(page, NodeKind::Frame, "Frame", 4.5, 4.0, 20.0, 16.0).unwrap();
    let n = d.get_mut(frame).unwrap();
    (n.fills, n.clip) = (vec![], true);
    fill(&mut d, frame);
    let opts = Options { background: Some(Color::TRANSPARENT), lod: false, ..Default::default() };
    let pix = render_view(&d, page, &View { origin: (0.0, 0.0), scale: 1.0, width: 32, height: 24 }, &opts).unwrap();
    f64::from(pix.pixel(4, 12).unwrap().alpha()) / 255.0
}

/// A black box in `parent` that reaches past it on every side.
fn black(d: &mut Document, parent: NodeId) -> NodeId {
    let id = d.create(parent, NodeKind::Rectangle, "Box", -8.0, -8.0, 48.0, 48.0).unwrap();
    d.get_mut(id).unwrap().fills = vec![Paint::solid(Color::BLACK)];
    id
}

/// The edge takes its share of each layer on its own: after two that cover all of a pixel it lets
/// half through, a quarter of what was there is left. On other pages the frame's contents are cut once.
#[test]
fn each_layer_in_a_clip_is_cut_on_its_own() {
    let two = |d: &mut Document, f| {
        black(d, f);
        black(d, f);
    };
    for (system, want) in [(true, 0.75), (false, 0.5)] {
        let got = at_the_side(system, two);
        assert!((got - want).abs() < 0.01, "{system}: {got}, not {want}");
    }
}

/// A frame inside a frame, each with its side on the same half of a pixel: both edges cut what is in
/// the inner one, and each layer there on its own.
#[test]
fn clips_in_clips_cut_each_layer_too() {
    let nested = |d: &mut Document, f| {
        let inner = d.create(f, NodeKind::Frame, "Inner", 0.0, 0.0, 20.0, 16.0).unwrap();
        let n = d.get_mut(inner).unwrap();
        (n.fills, n.clip) = (vec![], true);
        black(d, inner);
        black(d, inner);
    };
    let got = at_the_side(true, nested);
    // A quarter of each.
    assert!((got - 0.4375).abs() < 0.01, "{got}");
}

/// A layer with a blur of its own is one step: its fills aren't cut before the blur takes them in.
#[test]
fn a_blurred_layer_in_a_clip_is_cut_once() {
    let blurred = |d: &mut Document, f| {
        let id = black(d, f);
        let n = d.get_mut(id).unwrap();
        n.fills.push(Paint::solid(Color::BLACK));
        n.effects = vec![Effect { kind: EffectKind::LayerBlur(Blur::uniform(1.0)), visible: true }];
    };
    let got = at_the_side(true, blurred);
    assert!((got - 0.5).abs() < 0.01, "{got}");
}

/// A group's inner shadow is cast from its layers and drawn over them: the edge cuts both together.
#[test]
fn a_group_with_an_inner_shadow_in_a_clip_is_cut_once() {
    let shaded = |d: &mut Document, f| {
        let g = d.create(f, NodeKind::Group, "Group", 0.0, 0.0, 1.0, 1.0).unwrap();
        black(d, g);
        let s = figcraft_doc::Shadow { color: Color::BLACK, offset: (200.0, 0.0), radius: 0.0, ..Default::default() };
        d.get_mut(g).unwrap().effects = vec![Effect { kind: EffectKind::InnerShadow(s), visible: true }];
    };
    let got = at_the_side(true, shaded);
    assert!((got - 0.5).abs() < 0.01, "{got}");
}
