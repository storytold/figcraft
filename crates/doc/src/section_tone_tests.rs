//! Sections take dark tones of their preset colours on a dark interface (#2837).

use crate::{Document, Node, NodeKind, SECTION_COLORS, section_dark_tone};
use figcraft_color::{Color, Paint};

fn luminance(c: Color) -> f32 {
    0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b
}

#[test]
fn every_preset_has_a_darker_tone_and_custom_colours_have_none() {
    for (light, dark) in SECTION_COLORS {
        let tone = section_dark_tone(light).expect("a preset has a dark tone");
        assert_eq!(tone, dark);
        assert!(luminance(tone) < luminance(light) / 2.0, "{} darkens", light.to_hex());
        assert!(section_dark_tone(dark).is_none(), "a dark tone is not toned again");
        assert_eq!(section_dark_tone(light.with_alpha(0.5)).map(|c| c.a), Some(0.5), "the alpha is kept");
    }
    assert!(section_dark_tone(Color::from_rgb8_const(0x12, 0x80, 0xFF)).is_none());
}

#[test]
fn a_new_section_draws_dark_and_other_layers_as_they_are() {
    let mut d = Document::new("x");
    let page = d.pages[0];
    let frame = d.create(page, NodeKind::Frame, "F", 0.0, 0.0, 10.0, 10.0).unwrap();
    let section = Node::new_section(frame, "S", 200.0, 100.0);
    let dark = section.section_in_dark().expect("a new section has preset colours");
    let solid = |p: &[Paint]| p.first().and_then(Paint::solid_color).unwrap();
    assert!(luminance(solid(&dark.fills)) < luminance(solid(&section.fills)), "the fill darkens");
    assert!(luminance(solid(&dark.strokes)) < luminance(solid(&section.strokes)), "the border darkens");
    // A custom colour, and any other kind of layer, are drawn as they are.
    let mut custom = section.clone();
    custom.fills = vec![Paint::solid(Color::from_rgb8_const(0x12, 0x80, 0xFF))];
    custom.strokes.clear();
    assert!(custom.section_in_dark().is_none());
    assert!(d.node(frame).unwrap().section_in_dark().is_none());
}
