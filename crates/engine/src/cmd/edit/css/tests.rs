//! Original synthetic declarations and image pixels, generated in this test module.
use base64::Engine as _;
use figcraft_color::{Color, PaintKind};
use figcraft_doc::{EffectKind, LayoutMode, MainAlign, NodeKind};
use serde_json::json;

use super::*;

#[test]
fn plain_text_svg_and_code_stay_out_of_the_css_paste_path() {
    for text in [
        "Tea: mint; Coffee: black;",
        "Hello there",
        "<svg><rect width='4'/></svg>",
        "color: this is a note;",
        "a { width: 'oops; }",
        "todo: ask someone about width: 24px;",
        r#"{"width": 40}"#,
    ] {
        assert!(!looks_like_design_css(text), "{text}");
    }
}

#[test]
fn named_boxes_keep_relative_positions_text_styles_and_editable_effects() {
    let css = r#"/* Header */

/* Auto layout */
display: flex;
width: 120px; height: 48px; box-sizing: border-box;
left: 20px; top: 10px;
flex-direction: column; justify-content: space-between;
padding: 2px 6px; gap: 5px;
border: 1px solid #348; border-radius: 4px 8px;
background: linear-gradient(90deg, #235, rgba(20, 30, 40, .5), #f60 80%);
box-shadow: 0 2px 4px rgba(0, 0, 0, .25);

/* Greeting */
position: absolute; left: 30px; top: 70px; width: 100px; height: 18px;
font-family: 'Example Sans'; font-size: 14px; font-weight: 700;
line-height: 18px; /* identical to box height */
color: #234; content: 'Tea; for two';"#;
    let mut s = Session::new();
    let result = s.execute(CMD, &json!({"css":css,"x":90,"y":105})).unwrap();
    let ids = s.selection();
    assert_eq!(ids.len(), 2);
    let d = s.doc().unwrap();
    let a = d.get(ids[0]).unwrap();
    let b = d.get(ids[1]).unwrap();
    assert_eq!(a.name, "Header");
    assert_eq!(b.name, "Greeting");
    assert_eq!(a.width, 120.0);
    assert_eq!(a.corners.radii, [4.0, 8.0, 4.0, 8.0]);
    let l = a.layout.as_ref().unwrap();
    assert_eq!((l.mode, l.main_align, l.padding), (LayoutMode::Vertical, MainAlign::SpaceBetween, [2.0, 6.0, 2.0, 6.0]));
    assert_eq!(figcraft_geom::translation(a.transform).x, 90.0);
    assert_eq!(figcraft_geom::translation(b.transform).x - figcraft_geom::translation(a.transform).x, 10.0);
    assert_eq!(figcraft_geom::translation(b.transform).y - figcraft_geom::translation(a.transform).y, 60.0);
    assert!(matches!(&a.fills[0].kind, PaintKind::Gradient(g) if g.stops.len() == 3 && g.from.0 < g.to.0 && (g.stops[1].position-0.4).abs()<0.001));
    assert!(matches!(&a.effects[0].kind,EffectKind::DropShadow(shadow) if shadow.radius == 4.0));
    assert!(
        matches!(&b.kind,NodeKind::Text(t) if t.characters == "Tea; for two" && t.style.weight() == 700 && t.style.font_family == "Example Sans")
    );
    assert!(result["warnings"].as_array().unwrap().iter().all(|w| !w.as_str().unwrap().contains("unsupported")));
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(ids.iter().all(|&id| !s.doc().unwrap().contains(id)));
}

#[test]
fn unresolved_images_and_unsupported_declarations_are_reported() {
    let mut s = Session::new();
    let result = s.execute(CMD, &json!({"css":".hero { width: 200px; background: url('https://example.invalid/photo.png') center / cover no-repeat; perspective: 80px; }"})).unwrap();
    let warnings = result["warnings"].to_string();
    assert!(warnings.contains("referenced image") && warnings.contains("perspective"));
    assert_eq!(result["missingImages"], json!([".hero"]));
    let d = s.doc().unwrap();
    let node = d.get(s.selection()[0]).unwrap();
    let PaintKind::Image(p) = &node.fills[0].kind else { panic!("missing image paint") };
    assert!(figcraft_format::rest::is_missing_image(&d.images[&p.image]));
}

#[test]
fn embedded_image_keeps_its_pixels_and_background_colour() {
    use image::{DynamicImage, ImageBuffer, ImageFormat, Rgba};
    let mut png = std::io::Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(ImageBuffer::from_pixel(2, 3, Rgba([9, 7, 5, 255]))).write_to(&mut png, ImageFormat::Png).unwrap();
    let bytes = png.into_inner();
    let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
    let css = format!(".badge {{ width: 25px; background-color: #123; background-image: url(\"data:image/png;base64,{b64}\"); }}");
    let mut s = Session::new();
    let result = s.execute(CMD, &json!({"css":css})).unwrap();
    assert!(result["warnings"].as_array().unwrap().is_empty());
    let d = s.doc().unwrap();
    let n = d.get(s.selection()[0]).unwrap();
    assert!(matches!(&n.fills[0].kind,PaintKind::Solid {color} if *color == Color::parse_css("#123").unwrap()));
    let PaintKind::Image(p) = &n.fills[1].kind else { panic!("expected image") };
    assert_eq!(d.images[&p.image].bytes().unwrap().as_slice(), bytes);
}

#[test]
fn property_panel_dimensions_are_editable_and_rotate_about_the_center() {
    let mut s = Session::new();
    let css = "width: 70;\nheight: 30;\nangle: 90 deg;\nopacity: 0.5;";
    let result = s.execute(CMD, &json!({"css":css,"x":50,"y":70,"center":true})).unwrap();
    let d = s.doc().unwrap();
    let n = d.get(s.selection()[0]).unwrap();
    assert_eq!((n.width, n.height, n.opacity), (70.0, 30.0, 0.5));
    let b = d.world_bounds(n.id).unwrap();
    assert!((b.width() - 30.0).abs() < 0.001 && (b.height() - 70.0).abs() < 0.001);
    assert_eq!(b.center(), figcraft_geom::Point::new(50.0, 70.0));
    assert!(result["warnings"].as_array().unwrap().is_empty());
}

#[test]
fn repeated_issues_share_one_report_row_per_kind_and_name_missing_layers() {
    let css: String =
        (0..8).map(|i| format!(".layer-{i} {{ width: 20px; top: calc(50% - 4px/2); background: url(tile.png); order: 1; }}\n")).collect();
    let mut s = Session::new();
    let r = s.execute(CMD, &json!({"css":css})).unwrap();
    assert_eq!(r["missingImages"].as_array().unwrap().len(), 8);
    for issue in ["referenced image", "containing box", "unsupported order"] {
        let rows: Vec<_> = r["warnings"].as_array().unwrap().iter().filter_map(Value::as_str).filter(|w| w.contains(issue)).collect();
        assert_eq!(rows.len(), 1);
        assert!(rows[0].contains("8 layers") && rows[0].contains(".layer-0") && !rows[0].contains(".layer-7"));
    }
}

#[test]
fn styled_box_applies_text_shadow_to_the_glyphs_and_blends_the_box() {
    let mut s = Session::new();
    let css = r#".title { content: 'Lake'; width: 70px; height: 30px; background: white; text-shadow: 1px 2px 3px #123; mix-blend-mode: multiply; isolation: isolate; }"#;
    let r = s.execute(CMD, &json!({"css":css})).unwrap();
    let d = s.doc().unwrap();
    let n = d.get(s.selection()[0]).unwrap();
    assert_eq!(n.blend, BlendMode::Multiply);
    assert!(n.effects.is_empty());
    let child = d.get(n.children[0]).unwrap();
    assert!(matches!(&child.effects[0].kind,EffectKind::DropShadow(shadow) if shadow.offset == (1.0,2.0) && shadow.radius == 3.0));
    assert!(r["warnings"].as_array().unwrap().is_empty());
}

#[test]
fn css_visibility_and_overridden_effects_use_the_final_declarations() {
    for (css, visible) in [
        ("visibility: hidden; display: flex;", false),
        ("display: none; visibility: visible;", false),
        ("visibility: hidden; visibility: visible;", true),
    ] {
        let mut s = Session::new();
        let css = format!("width: 20px; {css} filter: blur(2px); filter: none; box-shadow: 0 2px 4px black; box-shadow: none;");
        let out = s.execute("edit.pasteCss", &json!({"css":css})).unwrap();
        let n = s.doc().unwrap().get(crate::params::id_of(&out["ids"][0]).unwrap()).unwrap();
        assert_eq!(n.visible, visible);
        assert!(n.effects.is_empty());
    }
    assert!(looks_like_design_css("padding: 8px;"));
    assert!(!looks_like_design_css("padding: leave room here;"));
    assert!(!looks_like_design_css(&format!("width: 1px;{}", " ".repeat(blocks::MAX_BYTES))));
}

#[test]
fn pasted_css_preserves_names_text_and_winning_backgrounds() {
    assert!(has_design_css_prefix("WIDTH:20px;"));
    assert!(has_design_css_prefix("width:20px;content:'{';height:10px;"));
    for first in ["text-align:center", "letter-spacing:1px", "gap:8px", "align-items:center", "flex-direction:column"] {
        let css = format!("/* A */\nwidth:20px;\n/* B */\n{first}; width:30px;");
        assert_eq!(blocks::read(&css).unwrap().iter().map(|b| b.name).collect::<Vec<_>>(), ["A", "B"]);
    }
    assert!(looks_like_design_css(".title { content: 'Hello'; }"));
    let blocks = blocks::read("/* A */\nwidth:20px;\n/* B */\ncolor:#123; width:30px;").unwrap();
    assert_eq!(blocks.iter().map(|b| b.name).collect::<Vec<_>>(), ["A", "B"]);
    let mut s = Session::new();
    let r = s.execute(CMD, &json!({"css":"font-size:14px; content:'Hello'; border-radius:50%; line-height:18px; line-height:-1px;"})).unwrap();
    let text = s.doc().unwrap().nodes().find_map(|n| n.kind.text()).unwrap();
    assert_eq!(text.characters, "Hello");
    assert_eq!(text.style.line_height, figcraft_doc::LineHeight::Pixels(18.));
    assert!(!r["warnings"].as_array().unwrap().is_empty());

    let r = s.execute(CMD, &json!({"css":"width:20px; background:#123 url(tile.png) center / cover no-repeat; background-image:none;"})).unwrap();
    assert!(r["warnings"].as_array().unwrap().is_empty());
    let n = s.doc().unwrap().get(s.selection()[0]).unwrap();
    assert_eq!(n.fills, [Paint::solid(css_color("#123").unwrap())]);
    let r = s.execute(CMD, &json!({"css":"width:20px; background:#123 url(tile.png) center / cover no-repeat;"})).unwrap();
    assert_eq!(r["missingImages"].as_array().unwrap().len(), 1);
    let n = s.doc().unwrap().get(s.selection()[0]).unwrap();
    assert_eq!(n.fills.len(), 2);
    assert_eq!(n.fills[0], Paint::solid(css_color("#123").unwrap()));
}

#[test]
fn final_valid_radius_controls_the_shape() {
    let mut s = Session::new();
    for (radii, ellipse) in [("50%;border-radius:0", false), ("50%;border-radius:invalid", true), ("4px;border-radius:50%", true)] {
        s.execute(CMD, &json!({"css":format!("width:20px;height:20px;border-radius:{radii};")})).unwrap();
        assert_eq!(matches!(s.doc().unwrap().get(s.selection()[0]).unwrap().kind, NodeKind::Ellipse { .. }), ellipse);
    }
}

#[test]
fn css_paint_pixel_budget_is_shared_and_reuses_a_previously_decoded_image() {
    let url = |value| {
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(2, 2, image::Rgba([value, 8, 9, 255])).write_to(&mut png, image::ImageFormat::Png).unwrap();
        format!("url(data:image/png;base64,{})", base64::engine::general_purpose::STANDARD.encode(png.into_inner()))
    };
    let first = url(1);
    let mut doc = Document::new("CSS");
    let mut budget = paint::ImageBudget::new(4);
    let mut notes = Vec::new();
    let mut fill = |value: &str, notes: &mut Vec<String>| paint::fills(value, &mut doc, (2., 2.), notes, &mut budget);
    let original = fill(&first, &mut notes);
    assert!(notes.is_empty());
    let other = fill(&url(2), &mut notes);
    assert_eq!(notes, [paint::IMAGE_BUDGET]);
    notes.clear();
    assert_eq!(fill(&first, &mut notes), original);
    assert!(notes.is_empty());
    assert_ne!(other, original);
}

#[test]
fn css_cascade_ignores_invalid_replacements_and_sizes_the_final_flex_box() {
    assert!(has_design_css_prefix("margin:0; width:20px;"));
    assert!(looks_like_design_css(".title { text-align:center;letter-spacing:1px; }"));
    let css = "display:flex; flex-direction:column; gap:3px 9px; flex-direction:row; width:20px;height:20px;box-sizing:border-box;padding:15px;border:1px solid black; visibility:hidden;visibility:bogus; background-color:#123;background-color:bogus;filter:blur(2px);filter:blur(-1px);";
    let mut s = Session::new();
    let r = s.execute(CMD, &json!({"css":css})).unwrap();
    let n = s.doc().unwrap().get(s.selection()[0]).unwrap();
    let layout = n.layout.as_ref().unwrap();
    assert_eq!((layout.gap, layout.cross_gap), (9., 3.));
    assert_eq!((n.width, n.height), (32., 32.));
    assert!(!n.visible);
    assert_eq!(n.fills, [Paint::solid(css_color("#123").unwrap())]);
    assert_eq!(n.effects.len(), 1);
    assert_eq!(r["warnings"].as_array().unwrap().len(), 3);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn embedded_heic_uses_the_coded_area_and_keeps_the_cropped_picture() {
    use craft_heif::testdata::{Prop, Spec, build};
    let mut spec = Spec::new(64, 64, &|_, _| [120, 128, 128]);
    spec.props.push(Prop::Clap(8, 8, 0, 0));
    let bytes = build(&spec);
    let mut pixels = 64 * 64 - 1;
    assert!(super::super::design_images::validate_raster(&bytes, &mut pixels).is_err());
    let mut pixels = 64 * 64;
    super::super::design_images::validate_raster(&bytes, &mut pixels).unwrap();
    assert_eq!(pixels, 0);
    let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
    let css = format!("width:25px; background-image:url(data:image/heic;base64,{b64});");
    let mut s = Session::new();
    let result = s.execute(CMD, &json!({"css":css})).unwrap();
    assert!(result["warnings"].as_array().unwrap().is_empty(), "{result}");
    let doc = s.doc().unwrap();
    let PaintKind::Image(p) = &doc.get(s.selection()[0]).unwrap().fills[0].kind else { panic!("expected image") };
    let image = &doc.images[&p.image];
    assert_eq!((image.width, image.height), (8, 8));
    assert_eq!(image.bytes().unwrap().as_slice(), bytes);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn heic_bitstream_can_exceed_the_declared_picture() {
    use craft_heif::testdata::{Spec, build};
    let mut bytes = build(&Spec::new(32, 32, &|_, _| [120, 128, 128]));
    // The item only displays the first 24 rows of a 32-row coded picture.
    let tag = bytes.windows(4).position(|s| s == b"ispe").unwrap();
    bytes[tag + 12..tag + 16].copy_from_slice(&24u32.to_be_bytes());
    let (_, width, height) = figcraft_format::prepare_image(bytes.clone()).unwrap();
    assert_eq!((width, height), (32, 24));
    let mut pixels = 32 * 32 - 1;
    assert!(super::super::design_images::validate_raster(&bytes, &mut pixels).is_err());
    let mut pixels = 2 * 32 * 32;
    super::super::design_images::validate_raster(&bytes, &mut pixels).unwrap();
    assert_eq!(pixels, 32 * 32);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn heic_bitstream_budget_covers_the_assembled_grid() {
    use craft_heif::testdata::{Spec, build};
    let mut bytes = build(&Spec::new(64, 64, &|_, _| [120, 128, 128]));
    // Leave the four tiles and the grid payload intact. Only the primary
    // item's declared height changes, so checking each tile alone would pass.
    let tag = bytes.windows(4).rposition(|s| s == b"ispe").unwrap();
    bytes[tag + 12..tag + 16].copy_from_slice(&48u32.to_be_bytes());
    let (_, width, height) = figcraft_format::prepare_image(bytes.clone()).unwrap();
    assert_eq!((width, height), (64, 48));
    let mut pixels = 64 * 64 - 1;
    assert_eq!(figcraft_format::charge_raster_pixels(&bytes, &mut pixels), Ok(None));
    let mut pixels = 64 * 64;
    super::super::design_images::validate_raster(&bytes, &mut pixels).unwrap();
    assert_eq!(pixels, 0);
}
