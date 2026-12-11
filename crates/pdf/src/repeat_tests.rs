//! A repeated group's copies in the PDF: rendered back, the page has the PNG export's pixels.

use figcraft_color::{Color, Paint};
use figcraft_doc::{Document, NodeKind, Repeat, RepeatKind};

use crate::plus_darker_tests::pdf_vs_png;

#[test]
fn a_repeated_group_draws_its_copies_as_the_png_does() {
    let mut d = Document::new("pdf repeat");
    let p = d.first_page().unwrap();
    let f = d.create(p, NodeKind::Frame, "Frame", 0.0, 0.0, 240.0, 240.0).unwrap();
    d.get_mut(f).unwrap().fills = vec![Paint::solid(Color::from_hex("FFFFFF").unwrap())];
    let g = d.create(f, NodeKind::Group, "G", 110.0, 20.0, 20.0, 40.0).unwrap();
    let petal = d.create(g, NodeKind::Rectangle, "Petal", 0.0, 0.0, 20.0, 40.0).unwrap();
    d.get_mut(petal).unwrap().fills = vec![Paint::solid(Color::from_hex("E03030").unwrap())];
    let (plain, png) = pdf_vs_png(&d, f);
    assert!(plain <= 3, "{plain}");
    // Across the circle from the group, in the PNG's pixels.
    let k = crate::PdfOptions::default().raster_scale;
    let across = ((120.0 * k) as u32, (200.0 * k) as u32);
    let blank = png.at(across.0, across.1);

    d.get_mut(g).unwrap().repeat = Some(Box::new(Repeat { kind: RepeatKind::Radial, count: 8, offset: 80.0 }));
    let (diff, png) = pdf_vs_png(&d, f);
    assert!(diff <= 3, "{diff}");
    assert_ne!(png.at(across.0, across.1), blank, "the copy across the circle is drawn");
}

#[test]
fn copies_with_effects_drawn_as_images_land_where_the_png_draws_them() {
    use figcraft_doc::{Blur, Effect, EffectKind, Noise, Shadow};
    for (what, effect) in [
        ("layer blur", EffectKind::LayerBlur(Blur::uniform(4.0))),
        ("drop shadow", EffectKind::DropShadow(Shadow { offset: (4.0, 6.0), radius: 4.0, ..Shadow::default() })),
        // Grain falls by the layer: each copy keeps the grain the repeat draws. (A turned layer's
        // texture scatters a little differently in the PDF than in the PNG, repeated or not.)
        ("noise", EffectKind::Noise(Noise { size: 2.0, density: 0.5, ..Noise::default() })),
    ] {
        let mut d = Document::new("pdf repeat effects");
        let p = d.first_page().unwrap();
        let f = d.create(p, NodeKind::Frame, "Frame", 0.0, 0.0, 240.0, 240.0).unwrap();
        d.get_mut(f).unwrap().fills = vec![Paint::solid(Color::from_hex("FFFFFF").unwrap())];
        let g = d.create(f, NodeKind::Group, "G", 105.0, 20.0, 30.0, 40.0).unwrap();
        let petal = d.create(g, NodeKind::Rectangle, "Petal", 0.0, 0.0, 30.0, 40.0).unwrap();
        let n = d.get_mut(petal).unwrap();
        n.fills = vec![Paint::solid(Color::from_hex("E03030").unwrap())];
        n.effects = vec![Effect { kind: effect, visible: true }];
        d.get_mut(g).unwrap().repeat = Some(Box::new(Repeat { kind: RepeatKind::Radial, count: 6, offset: 80.0 }));
        let (diff, _) = pdf_vs_png(&d, f);
        assert!(diff <= 3, "{what}: {diff}");
    }
}
