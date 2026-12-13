//! Effects SVG filters can't match, embedded as renders: noise grains over the vector layer,
//! texture and progressive layer blur whole, background blur from what lies beneath; inner shadows
//! over the fills and under the strokes. Every export stays valid SVG and is deterministic.

use figcraft_color::{BlendMode, Color, Paint};
use figcraft_doc::{Blur, BlurType, Document, Effect, EffectKind, NodeId, NodeKind, Noise, Shader, Shadow, StrokeAlign, Texture};

use super::*;

const FILL: &str = "#3366CC";
const STROKE: &str = "#00FF00";

fn layer(effects: Vec<EffectKind>) -> (Document, NodeId) {
    let mut d = Document::new("svg raster fx");
    let p = d.first_page().unwrap();
    let n = d.create(p, NodeKind::Rectangle, "S", 10.0, 10.0, 100.0, 80.0).unwrap();
    let node = d.get_mut(n).unwrap();
    node.fills = vec![Paint::solid(Color::from_hex(FILL).unwrap())];
    node.effects = effects.into_iter().map(|kind| Effect { kind, visible: true }).collect();
    (d, n)
}

/// Export and check the result parses as SVG.
fn export(d: &Document, ids: &[NodeId]) -> String {
    let svg = export_svg(d, ids, &SvgOptions::default()).unwrap();
    let mut d2 = Document::new("back");
    let p2 = d2.first_page().unwrap();
    import_svg(&mut d2, svg.as_bytes(), p2, 0.0, 0.0, "Imported").unwrap();
    svg
}

fn progressive() -> Blur {
    Blur { radius: 12.0, blur_type: BlurType::Progressive, ..Blur::default() }
}

#[test]
fn noise_is_a_crisp_grain_image_over_the_vector_layer() {
    let (d, n) = layer(vec![EffectKind::Noise(Noise { density: 0.6, blend: BlendMode::Multiply, ..Noise::default() })]);
    let svg = export(&d, &[n]);
    assert!(svg.contains(&format!("fill=\"{FILL}\"")), "the layer stays vector: {svg}");
    assert_eq!(svg.matches("<image").count(), 1, "{svg}");
    assert!(svg.contains("style=\"image-rendering:pixelated;mix-blend-mode:multiply\""), "{svg}");
    assert!(svg.contains("isolation:isolate"), "grains blend with the layer only: {svg}");
    // Two pixels a grain: the image is twice the layer's size.
    assert!(svg.contains("width=\"200\" height=\"160\""), "{svg}");
    // The grains are the layer's own (stable across exports).
    assert_eq!(svg, export(&d, &[n]));
}

#[test]
fn texture_and_progressive_layer_blur_embed_the_layer_whole() {
    for kind in [EffectKind::Texture(Texture { radius: 3.0, ..Texture::default() }), EffectKind::LayerBlur(progressive())] {
        let (d, n) = layer(vec![kind.clone()]);
        let svg = export(&d, &[n]);
        assert!(!svg.contains("<path"), "{kind:?}: {svg}");
        assert!(!svg.contains("feGaussianBlur"), "{kind:?}: {svg}");
        assert_eq!(svg.matches("<image").count(), 1, "{kind:?}: {svg}");
        assert_eq!(svg, export(&d, &[n]), "deterministic");
    }
    // Noise over a uniform blur depends on their order: whole too. A uniform blur alone stays a filter.
    let (d, n) = layer(vec![EffectKind::LayerBlur(Blur::uniform(6.0)), EffectKind::Noise(Noise::default())]);
    assert!(!export(&d, &[n]).contains("<path"));
    let (d, n) = layer(vec![EffectKind::LayerBlur(Blur::uniform(6.0))]);
    let svg = export(&d, &[n]);
    assert!(svg.contains("<feGaussianBlur in=\"SourceGraphic\" stdDeviation=\"3\"") && !svg.contains("<image"), "{svg}");
}

#[test]
fn clipboard_svg_keeps_a_hidden_raster_layer_named_with_its_pixels() {
    let (mut doc, id) = layer(vec![EffectKind::Texture(Texture { radius: 3.0, ..Default::default() })]);
    let node = doc.get_mut(id).unwrap();
    node.name = "Texture / 雪".into();
    let opts = SvgOptions { bounds: Some(Rect::new(0.0, 0.0, 130.0, 100.0)), clipboard_name: Some(node.name.clone()), ..Default::default() };
    let visible = export_svg(&doc, &[id], &opts).unwrap();
    doc.get_mut(id).unwrap().visible = false;
    let hidden = export_svg(&doc, &[id], &opts).unwrap();
    assert!(hidden.contains("data-name=\"Texture / 雪\" display=\"none\""));
    assert!(hidden.contains("data:image/png;base64,"));
    assert_eq!(hidden.replace(" display=\"none\"", ""), visible, "showing the hidden group restores the same rendered image");
    let file = export_svg(&doc, &[id], &SvgOptions { bounds: opts.bounds, ..Default::default() }).unwrap();
    assert!(!file.contains("<image") && !file.contains("data-name"));
}

#[test]
fn a_hidden_clipboard_layer_retains_its_visible_grain_pixels() {
    let (mut doc, id) = layer(vec![EffectKind::Noise(Noise { density: 0.6, ..Noise::default() })]);
    let opts = SvgOptions { bounds: Some(Rect::new(0., 0., 130., 100.)), clipboard_name: Some("Grain".into()), ..Default::default() };
    let visible = export_svg(&doc, &[id], &opts).unwrap();
    doc.get_mut(id).unwrap().visible = false;
    let hidden = export_svg(&doc, &[id], &opts).unwrap();
    assert!(visible.contains("data:image/png;base64,"));
    assert_eq!(hidden.replace(" display=\"none\"", ""), visible);
}

#[test]
fn a_shader_embeds_the_layer_whole_as_the_renderer_draws_it() {
    let red_to_blue = Shader { color: Color::from_hex("FF0000").unwrap(), secondary: Color::from_hex("0000FF").unwrap(), ..Shader::default() };
    let (mut d, n) = layer(vec![EffectKind::Shader(red_to_blue.clone())]);
    // Half transparent: the image keeps the layer's coverage.
    d.get_mut(n).unwrap().fills = vec![Paint::solid(Color::from_hex("3366CC80").unwrap())];
    let svg = export(&d, &[n]);
    assert!(!svg.contains("<path"), "{svg}");
    assert_eq!(svg.matches("<image").count(), 1, "{svg}");
    assert_eq!(svg, export(&d, &[n]), "deterministic");
    // The embedded image holds the renderer's pixels for the layer.
    let b64 = svg.split("data:image/png;base64,").nth(1).and_then(|s| s.split('"').next()).unwrap();
    let img = Pixmap::decode_png(&base64::engine::general_purpose::STANDARD.decode(b64).unwrap()).unwrap();
    let view = figcraft_render::raster_bounds(&d, n).and_then(|b| raster_view(b, RASTER_SCALE)).unwrap();
    let want = figcraft_render::render_alone(&d, n, &view, Alone::WithEffects, false).unwrap();
    assert_eq!((img.width(), img.height()), (want.width(), want.height()));
    let worst = img.data().iter().zip(want.data()).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
    assert!(worst <= 2, "{worst}");
    // Still half transparent in the middle, and recoloured from the fill.
    let mid = ((img.height() / 2 * img.width() + img.width() / 2) * 4) as usize;
    let px = &img.data()[mid..mid + 4];
    assert!((126..=130).contains(&px[3]), "{px:?}");
    assert!(px[1] < px[0].max(px[2]), "the pattern's red or blue, not the fill's: {px:?}");
    // The same pattern written as code embeds the same image; code that can't be drawn leaves
    // the layer as vectors.
    let code = |source: &str| {
        let s = Shader { pattern: figcraft_doc::ShaderPattern::Code, source: source.into(), ..red_to_blue.clone() };
        vec![figcraft_doc::Effect { kind: EffectKind::Shader(s), visible: true }]
    };
    d.get_mut(n).unwrap().effects = code("0.5 + 0.5 * sin(tau * x)");
    assert_eq!(export(&d, &[n]), svg);
    d.get_mut(n).unwrap().effects = code("0.5 + ");
    let plain = export(&d, &[n]);
    assert!(plain.contains("<path") && !plain.contains("<image"), "{plain}");
}

#[test]
fn a_pattern_source_with_code_that_cant_be_drawn_stays_vector() {
    use figcraft_color::{PaintKind, PatternPaint};
    let mut d = Document::new("svg pattern");
    let page = d.first_page().unwrap();
    let sources = d.add_page("Sources");
    let src = d.create(sources, NodeKind::Rectangle, "Cell", 0.0, 0.0, 20.0, 20.0).unwrap();
    d.get_mut(src).unwrap().fills = vec![Paint::solid(Color::from_hex(FILL).unwrap())];
    let r = d.create(page, NodeKind::Rectangle, "R", 0.0, 0.0, 100.0, 100.0).unwrap();
    d.get_mut(r).unwrap().fills = vec![Paint { kind: PaintKind::Pattern(PatternPaint::new(src.0)), ..Paint::solid(Color::WHITE) }];
    let plain = export(&d, &[r]);
    assert!(plain.contains(FILL) && !plain.contains("<image"), "{plain}");
    let broken = Shader { pattern: figcraft_doc::ShaderPattern::Code, source: "0.5 + ".into(), ..Shader::default() };
    d.get_mut(src).unwrap().effects = vec![Effect { kind: EffectKind::Shader(broken), visible: true }];
    assert_eq!(export(&d, &[r]), plain);
}

#[test]
fn a_shader_over_a_backdrop_effect_is_one_image_with_the_backdrop_in_it() {
    // On the canvas the shader recolours the blur or glass in its layer: the export draws them
    // together, not the backdrop apart under a shaded layer.
    for back in [EffectKind::BackgroundBlur(Blur::uniform(8.0)), EffectKind::Glass(figcraft_doc::Glass::default())] {
        let (mut d, under) = layer(vec![]);
        let p = d.first_page().unwrap();
        let pane = d.create(p, NodeKind::Rectangle, "Pane", 40.0, 30.0, 100.0, 60.0).unwrap();
        let n = d.get_mut(pane).unwrap();
        n.fills = vec![Paint::solid(Color::from_hex("FFFFFF40").unwrap())];
        n.effects = [back.clone(), EffectKind::Shader(Shader::default())].into_iter().map(|kind| Effect { kind, visible: true }).collect();
        let svg = export(&d, &[under, pane]);
        assert_eq!(svg.matches("<image").count(), 1, "{back:?}: {svg}");
        let b64 = svg.split("data:image/png;base64,").nth(1).and_then(|s| s.split('"').next()).unwrap();
        let img = Pixmap::decode_png(&base64::engine::general_purpose::STANDARD.decode(b64).unwrap()).unwrap();
        let view = figcraft_render::raster_bounds(&d, pane).and_then(|b| raster_view(b, RASTER_SCALE)).unwrap();
        let want = backdrop::render_with_backdrop(&d, &[under, pane], pane, &view, None, false).unwrap();
        assert_eq!((img.width(), img.height()), (want.width(), want.height()));
        let worst = img.data().iter().zip(want.data()).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
        assert!(worst <= 2, "{back:?}: {worst}");
    }
}

#[test]
fn background_blur_is_drawn_from_what_lies_beneath() {
    for b in [Blur::uniform(10.0), progressive()] {
        let (mut d, under) = layer(vec![]);
        let p = d.first_page().unwrap();
        let pane = d.create(p, NodeKind::Rectangle, "Pane", 40.0, 30.0, 100.0, 60.0).unwrap();
        let n = d.get_mut(pane).unwrap();
        n.fills = vec![Paint::solid(Color::from_hex("FFFFFF40").unwrap())];
        n.effects = vec![Effect { kind: EffectKind::BackgroundBlur(b.clone()), visible: true }];
        let svg = export(&d, &[under, pane]);
        let img = svg.find("<image").unwrap_or_else(|| panic!("{b:?}: {svg}"));
        // Under the pane's own fill.
        let fill = svg.find("fill=\"#FFFFFF\"").unwrap();
        assert!(img < fill, "{svg}");
        // Exported alone, nothing lies beneath: no image.
        assert!(!export(&d, &[pane]).contains("<image"));
    }
}

#[test]
fn inner_shadows_go_over_fills_and_under_strokes() {
    let shadow = Shadow { color: Color::from_hex("FF0000").unwrap(), offset: (0.0, 0.0), radius: 8.0, spread: 4.0, ..Shadow::default() };
    let (mut d, n) = layer(vec![EffectKind::InnerShadow(shadow)]);
    let node = d.get_mut(n).unwrap();
    node.strokes = vec![Paint::solid(Color::from_hex(STROKE).unwrap())];
    node.stroke.weight = 10.0;
    node.stroke.align = StrokeAlign::Inside;
    let svg = export(&d, &[n]);
    let fill = svg.find(&format!("fill=\"{FILL}\"")).unwrap();
    let shadow = svg.find("<g clip-path=").unwrap();
    // A simplified stroke (an inside stroke on a box is a stroke attribute).
    let stroke = svg.find(&format!("stroke=\"{STROKE}\"")).unwrap();
    assert!(fill < shadow && shadow < stroke, "{svg}");
}

#[test]
fn hostile_raster_effects_still_export() {
    for v in [f64::NAN, f64::INFINITY, -1e12, 1e12] {
        let (d, n) = layer(vec![
            EffectKind::Noise(Noise { size: v, density: v, ..Noise::default() }),
            EffectKind::BackgroundBlur(Blur { radius: v, start_radius: v, start: (v, v), ..progressive() }),
        ]);
        assert!(export_svg(&d, &[n], &SvgOptions::default()).is_some());
        let (d, n) = layer(vec![
            EffectKind::Texture(Texture { radius: v, size: v, ..Texture::default() }),
            EffectKind::LayerBlur(Blur { radius: v, end: (v, 0.0), ..progressive() }),
        ]);
        assert!(export_svg(&d, &[n], &SvgOptions::default()).is_some());
    }
}

#[test]
fn clipboard_crops_each_image_into_its_own_named_layer_under_one_frame_clip() {
    use figcraft_color::{ImageScaleMode, PaintKind};
    use figcraft_doc::ImageData;

    let mut doc = Document::new("Cropped artwork");
    let page = doc.first_page().unwrap();
    let frame = doc.create(page, NodeKind::Frame, "Panel", 0., 0., 48., 16.).unwrap();
    doc.get_mut(frame).unwrap().clip = true;
    let mut strip = Pixmap::new(32, 8).unwrap();
    for (i, pixel) in strip.data_mut().chunks_exact_mut(4).enumerate() {
        pixel.copy_from_slice(if i % 32 < 16 { &[255, 0, 0, 255] } else { &[0, 190, 0, 255] });
    }
    let key = "clipboard-two-colour-strip";
    doc.images.insert(key.into(), ImageData::new(figcraft_render::encode_png(&strip).unwrap().into(), 32, 8));
    for (i, name) in ["Left sample", "Right sample"].iter().enumerate() {
        let id = doc.create(frame, NodeKind::Rectangle, name, i as f64 * 24., 0., 24., 16.).unwrap();
        let mut paint = Paint::image(key, ImageScaleMode::Crop);
        if let PaintKind::Image(img) = &mut paint.kind {
            img.crop = Some([0.5, 0., 0., 1., i as f64 * 0.5, 0.]);
        }
        doc.get_mut(id).unwrap().fills = vec![paint];
    }
    let opts = SvgOptions { clipboard_name: Some("Panel".into()), ..Default::default() };
    let svg = export_svg(&doc, &[frame], &opts).unwrap();
    assert_eq!(svg.matches("clip-path=\"").count(), 1);
    assert!(!svg.contains("<pattern"));
    let centre = |name: &str| {
        let group = svg.split_once(&format!("data-name=\"{name}\"")).unwrap().1.split("</g>").next().unwrap();
        let encoded = group.split_once("data:image/png;base64,").unwrap().1.split('"').next().unwrap();
        let image = Pixmap::decode_png(&base64::engine::general_purpose::STANDARD.decode(encoded).unwrap()).unwrap();
        image.pixel(image.width() / 2, image.height() / 2).unwrap()
    };
    assert_eq!(centre("Left sample").red(), 255);
    assert_eq!(centre("Right sample").green(), 190);
}

#[test]
fn cropped_frame_background_excludes_its_editable_children() {
    use figcraft_color::{ImageScaleMode, PaintKind};
    use figcraft_doc::{ImageData, TextData};
    figcraft_text::scan_system_fonts();
    let mut doc = Document::new("Clipboard test");
    let page = doc.first_page().unwrap();
    let frame = doc.create(page, NodeKind::Frame, "Ticket", 20., 30., 80., 40.).unwrap();
    let mut strip = Pixmap::new(32, 8).unwrap();
    for (i, pixel) in strip.data_mut().chunks_exact_mut(4).enumerate() {
        pixel.copy_from_slice(if i % 32 < 16 { &[250, 0, 0, 255] } else { &[0, 170, 0, 255] });
    }
    let key = "frame-background-strip";
    doc.images.insert(key.into(), ImageData::new(figcraft_render::encode_png(&strip).unwrap().into(), 32, 8));
    let mut fill = Paint::image(key, ImageScaleMode::Crop);
    if let PaintKind::Image(img) = &mut fill.kind {
        img.crop = Some([0.5, 0., 0., 1., 0.5, 0.]);
    }
    doc.get_mut(frame).unwrap().fills = vec![fill];
    let badge = doc.create(frame, NodeKind::Rectangle, "Badge", 25., 5., 30., 30.).unwrap();
    doc.get_mut(badge).unwrap().fills = vec![Paint::solid(Color::WHITE)];
    let label = doc.create(frame, NodeKind::Text(TextData::new("Edit me").into()), "1 / Label", 1., 1., 76., 36.).unwrap();
    doc.get_mut(label).unwrap().fills = vec![Paint::solid(Color::BLACK)];
    let opts = SvgOptions { clipboard_name: Some("Ticket".into()), outline_text: false, include_ids: true, ..Default::default() };
    let svg = export_svg(&doc, &[frame], &opts).unwrap();
    assert_eq!(svg.matches("<image").count(), 1);
    assert!(!svg.contains("<pattern"));
    let encoded = svg.split_once("data:image/png;base64,").unwrap().1.split('"').next().unwrap();
    let pixels = Pixmap::decode_png(&base64::engine::general_purpose::STANDARD.decode(encoded).unwrap()).unwrap();
    let centre = pixels.pixel(pixels.width() / 2, pixels.height() / 2).unwrap();
    assert_eq!((centre.red(), centre.green()), (0, 170), "the white child was not flattened into the crop");
    assert!(svg.contains("<text") && svg.contains("Edit me"));
    assert!(svg.contains("id=\"_x31__x20__x2F__x20_Label\""));
    let mut reopened = Document::new("Received");
    let page = reopened.first_page().unwrap();
    import_svg(&mut reopened, svg.as_bytes(), page, 0., 0., "Ticket").unwrap();
    if figcraft_text::fontdb::find_face("Inter", "Regular").is_some() {
        assert!(reopened.nodes().any(|n| matches!(&n.kind, NodeKind::Text(t) if t.characters == "Edit me")));
        assert!(reopened.nodes().any(|n| n.name == "1 / Label"));
    }
    assert!(reopened.nodes().any(|n| n.name == "Badge"));
    assert_eq!(reopened.images.len(), 1);
    doc.get_mut(label).unwrap().strokes = vec![Paint::solid(Color::WHITE)];
    assert!(!export_svg(&doc, &[frame], &opts).unwrap().contains("<text"));
}

fn image_frame() -> (Document, NodeId) {
    let mut doc = Document::new("Frame");
    let src = doc.create(doc.first_page().unwrap(), NodeKind::Frame, "Photo", 100., 100., 20., 20.).unwrap();
    let mut strip = Pixmap::new(20, 20).unwrap();
    for pixel in strip.data_mut().chunks_exact_mut(4) {
        pixel.copy_from_slice(&[0, 255, 255, 255]);
    }
    doc.images.insert("cyan".into(), figcraft_doc::ImageData::new(figcraft_render::encode_png(&strip).unwrap().into(), 20, 20));
    doc.get_mut(src).unwrap().fills = vec![Paint::image("cyan", figcraft_color::ImageScaleMode::Fill)];
    let child = doc.create(src, NodeKind::Rectangle, "Badge", 0., 0., 5., 5.).unwrap();
    doc.get_mut(child).unwrap().fills = vec![Paint::solid(Color::BLACK)];
    (doc, src)
}

#[test]
fn clipboard_pass_through_background_keeps_its_blend_mode() {
    use figcraft_color::BlendMode;
    let (mut doc, src) = image_frame();
    let n = doc.get_mut(src).unwrap();
    n.blend = BlendMode::PassThrough;
    n.fills[0].blend = BlendMode::Multiply;
    let opts = SvgOptions { clipboard_name: Some("Frame".into()), ..Default::default() };
    let svg = export_svg(&doc, &[src], &opts).unwrap();
    assert!(svg.contains("mix-blend-mode:multiply") && svg.contains("data-name=\"Badge\""));
}

#[test]
fn clipboard_pattern_places_frame_images_in_tile_coordinates() {
    use figcraft_color::PatternPaint;
    let (mut doc, src) = image_frame();
    let dst = doc.create(doc.first_page().unwrap(), NodeKind::Rectangle, "Pattern", 0., 0., 80., 80.).unwrap();
    doc.get_mut(dst).unwrap().fills = vec![Paint { kind: PaintKind::Pattern(PatternPaint::new(src.0)), ..Paint::solid(Color::WHITE) }];
    let opts = SvgOptions { clipboard_name: Some("Pattern".into()), ..Default::default() };
    let svg = export_svg(&doc, &[dst], &opts).unwrap();
    let tile = svg.split_once("<pattern ").unwrap().1.split_once("</pattern>").unwrap().0;
    let image = tile.split_once("<image ").unwrap().1;
    assert!(!image.contains("transform="));
    let encoded = image.split_once("data:image/png;base64,").unwrap().1.split('"').next().unwrap();
    let pixels = Pixmap::decode_png(&base64::engine::general_purpose::STANDARD.decode(encoded).unwrap()).unwrap();
    let p = pixels.pixel(pixels.width() / 2, pixels.height() / 2).unwrap();
    assert_eq!((p.red(), p.green(), p.blue()), (0, 255, 255));
    let badge = pixels.pixel(2, 2).unwrap();
    assert_eq!((badge.green(), badge.alpha()), (0, 255));
}
