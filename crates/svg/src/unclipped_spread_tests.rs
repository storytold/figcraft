//! A frame that doesn't clip its content exports its drop shadows without their spread, as the
//! renderer draws them (#2777); one that clips keeps it.

use figcraft_color::{Color, Paint};
use figcraft_doc::{Document, Effect, EffectKind, NodeKind, Shadow};

use crate::{SvgOptions, export_svg};

/// A white frame with a child inside, clipping its content or not, casting a drop shadow grown by
/// `spread`, as SVG.
fn svg(clip: bool, spread: f64) -> String {
    let mut d = Document::new("spread");
    let p = d.first_page().unwrap();
    let f = d.create(p, NodeKind::Frame, "F", 0.0, 0.0, 160.0, 120.0).unwrap();
    let c = d.create(f, NodeKind::Rectangle, "C", 40.0, 30.0, 40.0, 40.0).unwrap();
    d.get_mut(c).unwrap().fills = vec![Paint::solid(Color::BLACK)];
    let s = Shadow { color: Color::BLACK, offset: (0.0, 4.0), radius: 0.0, spread, ..Shadow::default() };
    let n = d.get_mut(f).unwrap();
    (n.fills, n.clip, n.effects) = (vec![Paint::solid(Color::WHITE)], clip, vec![Effect { kind: EffectKind::DropShadow(s), visible: true }]);
    export_svg(&d, &[f], &SvgOptions::default()).unwrap()
}

#[test]
fn an_unclipped_frame_exports_its_shadow_without_the_spread() {
    assert_eq!(svg(false, 6.0), svg(false, 0.0));
    assert_ne!(svg(true, 6.0), svg(true, 0.0), "a frame that clips keeps the spread");
}
