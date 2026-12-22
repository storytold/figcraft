//! Original generated transparent sprites and their expected pixel placements.

use base64::Engine as _;
use craft_svg::tree::Limits;
use figcraft_doc::Document;
use figcraft_render::{Pixmap, encode_png, render_node};

use super::{import_svg_with_notes, import_within};

fn png(pix: &Pixmap) -> String {
    base64::engine::general_purpose::STANDARD.encode(encode_png(pix).unwrap())
}

#[test]
fn sprite_crops_render_visible_samples_after_twenty_four_megapixels_of_other_images() {
    // Two distinct, fully transparent background images consume the old aggregate allowance.
    let back = png(&Pixmap::new(3000, 4000).unwrap());
    let front = png(&Pixmap::new(4000, 3000).unwrap());
    let mut sprite = Pixmap::new(2172, 724).unwrap();
    for y in 300..336 {
        let row = &mut sprite.data_mut()[y * 2172 * 4..(y + 1) * 2172 * 4];
        for pixel in row[800 * 4..1300 * 4].chunks_exact_mut(4) {
            pixel.copy_from_slice(&[25, 155, 70, 255]);
        }
    }
    let sprite = png(&sprite);
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="600" height="150">
      <defs><image id="sprite" width="2172" height="724" href="data:image/png;base64,{sprite}"/>
      <pattern id="p" width="1" height="1" patternContentUnits="objectBoundingBox"><use href="#sprite" transform="matrix(.00055 0 0 .00556 0 -1.57)"/></pattern>
      <pattern id="q" width="1" height="1" patternContentUnits="objectBoundingBox"><use href="#sprite" transform="matrix(.00057 0 0 .00556 -.246 -1.57)"/></pattern></defs>
      <image width="1" height="1" href="data:image/png;base64,{back}"/><image width="1" height="1" href="data:image/png;base64,{front}"/>
      <rect id="strip" x="5" y="10" width="580" height="58" fill="url(#p)"/>
      <rect id="shifted" x="15" y="80" width="580" height="58" fill="url(#q)"/></svg>"##
    );
    let mut doc = Document::new("strips");
    let page = doc.first_page().unwrap();
    let result = import_svg_with_notes(&mut doc, svg.as_bytes(), page, 0.0, 0.0, "panel").unwrap();
    assert!(result.notes.is_empty(), "{:?}", result.notes);
    for (name, x) in [("strip", 351), ("shifted", 221)] {
        let id = doc.nodes().find(|n| n.name == name).unwrap().id;
        let pix = render_node(&doc, id, 1.0).unwrap();
        let ink = pix.pixel(x, 12).unwrap();
        assert_eq!([ink.red(), ink.green(), ink.blue(), ink.alpha()], [25, 155, 70, 255], "{name} samples the patch on the transparent sprite");
        assert_eq!(pix.pixel(x, 40).unwrap().alpha(), 0, "{name} stays transparent below the patch");
    }
}

#[test]
fn repeated_encoded_rasters_share_validation_and_the_next_distinct_over_budget_image_is_reported() {
    let blue = png(&Pixmap::new(32, 24).unwrap());
    let other = png(&Pixmap::new(31, 24).unwrap());
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="24">
      <image id="first" width="32" height="24" href="data:image/png;base64,{blue}"/>
      <image id="again" x="32" width="32" height="24" href="data:image/png;base64,{blue}"/>
      <image id="extra" x="64" width="31" height="24" href="data:image/png;base64,{other}"/></svg>"#
    );
    let mut doc = Document::new("budget");
    let page = doc.first_page().unwrap();
    let result =
        import_within(&mut doc, svg.as_bytes(), page, 0.0, 0.0, "sample", Limits { embedded_raster_pixels: 32 * 24, ..Limits::default() }).unwrap();
    assert!(doc.nodes().any(|n| n.name == "again"), "a second element with identical encoded pixels is retained");
    assert!(!doc.nodes().any(|n| n.name == "extra"));
    assert!(result.notes.iter().any(|n| n.starts_with("1 embedded raster") && n.contains("budget")), "{:?}", result.notes);
}
