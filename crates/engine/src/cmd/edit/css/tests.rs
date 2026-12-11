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
