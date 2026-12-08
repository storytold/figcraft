//! On a dark interface the canvas draws sections' preset colours in dark tones (#2837).

use std::sync::Arc;

use figcraft_color::{Color, Paint};
use figcraft_doc::{Document, NodeId, NodeKind};

use crate::{Options, Retained, View, Work};

/// A page with a white section at (0, 0) and a custom-blue one at (200, 0), both 100 x 100.
fn sections() -> (Arc<Document>, NodeId) {
    let mut d = Document::new("x");
    let page = d.pages[0];
    for (x, fill) in [(0.0, Color::WHITE), (200.0, Color::from_rgb8_const(0x12, 0x80, 0xFF))] {
        let id = d.create(page, NodeKind::Section { contents_hidden: false }, "S", x, 0.0, 100.0, 100.0).unwrap();
        d.node_mut(id).unwrap().fills = vec![Paint::solid(fill)];
    }
    (Arc::new(d), page)
}

/// The brightness (sum of the channels) at page point (x, y) of a render at `scale`.
fn brightness(r: &mut Retained, doc: &Arc<Document>, page: NodeId, scale: f64, dark: bool, at: (f64, f64)) -> (u32, Work) {
    let view = View { origin: (0.0, 0.0), scale, width: (320.0 * scale).ceil() as u32, height: (120.0 * scale).ceil() as u32 };
    let opts = Options { lod: true, dark_sections: dark, ..Default::default() };
    let (view, pix, work) = r.render(doc, page, &view, &opts).unwrap();
    let p = pix.pixel(((at.0 - view.origin.0) * view.scale) as u32, ((at.1 - view.origin.1) * view.scale) as u32).unwrap();
    (u32::from(p.red()) + u32::from(p.green()) + u32::from(p.blue()), work)
}

#[test]
fn a_dark_interface_draws_preset_sections_dark_and_redraws_when_it_changes() {
    let (doc, page) = sections();
    // At 1x the sections are drawn; at 2% they are approximated (splatted).
    for scale in [1.0, 0.02] {
        let mut r = Retained::default();
        let (white, _) = brightness(&mut r, &doc, page, scale, false, (50.0, 50.0));
        let (toned, work) = brightness(&mut r, &doc, page, scale, true, (50.0, 50.0));
        assert!(toned * 2 < white, "the white section darkens at {scale}x ({white} -> {toned})");
        assert_ne!(work, Work::Reused, "the theme change redraws the kept image");
        let (back, _) = brightness(&mut r, &doc, page, scale, false, (50.0, 50.0));
        assert_eq!(back, white, "and back at {scale}x");
        let custom = |r: &mut Retained, dark| brightness(r, &doc, page, scale, dark, (250.0, 50.0)).0;
        assert_eq!(custom(&mut r, true), custom(&mut r, false), "a custom colour stays as it is at {scale}x");
    }
    // Exports and the stored colour are untouched.
    assert_eq!(doc.node(doc.node(page).unwrap().children[0]).unwrap().fills[0].solid_color(), Some(Color::WHITE));
}
