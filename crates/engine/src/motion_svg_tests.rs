//! `motion.export {format: "svg"}`: the timeline as SMIL animation in the layer's SVG export.

use base64::Engine as _;
use figcraft_color::{Color, Gradient, GradientKind, Paint, PaintKind};
use figcraft_doc::anim::motion::{AnimProperty, AnimValue, Ease};
use figcraft_doc::{Blur, BlurType, Effect, EffectKind, NodeId, NodeKind, Noise};
use figcraft_geom::Vec2;
use serde_json::{Value, json};

use crate::Session;
use crate::params::id_of;

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    match s.execute(cmd, &p) {
        Ok(v) => v,
        Err(e) => panic!("{cmd} {p}: {e}"),
    }
}

fn rect(s: &mut Session, x: f64, y: f64) -> NodeId {
    id_of(&ex(s, "shape.rectangle", json!({"x": x, "y": y, "width": 40, "height": 20}))["id"]).expect("id")
}

fn key(s: &mut Session, id: NodeId, property: &str, time: u32, value: AnimValue) {
    ex(s, "motion.keyframe", json!({"ids": [id.0], "property": property, "time": time, "value": value}));
}

fn ease(s: &mut Session, id: NodeId, property: &str, time: u32, ease: Ease) {
    ex(s, "motion.keyframeEase", json!({"node": id.0, "property": property, "time": time, "ease": ease}));
}

fn decode(v: &Value) -> String {
    let data = base64::engine::general_purpose::STANDARD.decode(v["data"].as_str().expect("data")).expect("base64");
    String::from_utf8(data).expect("utf-8")
}

/// The animated export of `id` and its warnings.
fn animated(s: &mut Session, id: NodeId) -> (String, Vec<String>) {
    let out = ex(s, "motion.export", json!({"node": id.0, "format": "svg"}));
    let warnings = out["warnings"].as_array().expect("warnings").iter().map(|w| w.as_str().unwrap_or_default().to_string()).collect();
    (decode(&out), warnings)
}

/// `xml`'s elements, the animation ones left out, as one comparable string. Elements only SMIL
/// shows (hidden, with a `<set>` that shows them) count as animation.
fn without_animation(xml: &str) -> String {
    fn walk(n: roxmltree::Node, out: &mut String) {
        if n.is_element() {
            let name = n.tag_name().name();
            let playback_only = n.attribute("display") == Some("none") && n.children().any(|c| c.tag_name().name() == "set");
            if name.starts_with("animate") || name == "set" || playback_only {
                return;
            }
            let mut attrs: Vec<String> = n.attributes().map(|a| format!("{}={}", a.name(), a.value())).collect();
            attrs.sort();
            out.push_str(&format!("<{name} {}>", attrs.join(" ")));
            n.children().for_each(|c| walk(c, out));
            out.push_str(&format!("</{name}>"));
        } else if let Some(t) = n.text().filter(|t| !t.trim().is_empty()) {
            out.push_str(t);
        }
    }
    let doc = roxmltree::Document::parse(xml).expect("the export parses as XML");
    let mut out = String::new();
    walk(doc.root_element(), &mut out);
    out
}

fn animations<'a>(doc: &'a roxmltree::Document, name: &str) -> Vec<roxmltree::Node<'a, 'a>> {
    doc.descendants().filter(|n| n.tag_name().name() == name).collect()
}

/// The keyframes as they start are the layer as it is, so its plain export is the first frame.
fn assert_still_the_static_export(s: &mut Session, id: NodeId, svg: &str) {
    let plain = decode(&ex(s, "file.export", json!({"ids": [id.0], "format": "svg"})));
    assert_eq!(without_animation(svg), without_animation(&plain), "with the animation taken out, the drawing is the static export");
}

#[test]
fn a_moving_fading_rectangle_takes_one_translation_and_one_fade() {
    let mut s = Session::new();
    let r = rect(&mut s, 10.0, 20.0);
    key(&mut s, r, "Position", 0, AnimValue::Vec2(Vec2::new(10.0, 20.0)));
    key(&mut s, r, "Position", 1000, AnimValue::Vec2(Vec2::new(110.0, 20.0)));
    ease(&mut s, r, "Position", 0, Ease::EaseInOut);
    key(&mut s, r, "Opacity", 0, AnimValue::Scalar(1.0));
    key(&mut s, r, "Opacity", 1000, AnimValue::Scalar(0.25));

    let (svg, warnings) = animated(&mut s, r);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("leave the picture"), "exported alone, the layer moves out of its own area: {warnings:?}");
    let doc = roxmltree::Document::parse(&svg).expect("parses as XML");
    let (moves, fades) = (animations(&doc, "animateTransform"), animations(&doc, "animate"));
    assert_eq!((moves.len(), fades.len()), (1, 1), "{svg}");
    let (m, f) = (moves[0], fades[0]);
    for a in [m, f] {
        assert_eq!(a.attribute("dur"), Some("2000ms"), "the timeline's duration");
        assert_eq!(a.attribute("keyTimes"), Some("0;0.5;1"), "the keyframes, then the rest of the timeline");
        assert_eq!(a.attribute("fill"), Some("freeze"), "a timeline that doesn't loop holds its last frame");
        assert_eq!(a.parent().and_then(|p| p.attribute("opacity")), None, "on the layer's group, which starts opaque");
    }
    assert_eq!(m.attribute("type"), Some("translate"));
    assert_eq!(m.attribute("values"), Some("0 0;100 0;100 0"), "the move from the start");
    assert_eq!(m.attribute("calcMode"), Some("spline"));
    assert_eq!(m.attribute("keySplines"), Some("0.42 0 0.58 1;0 0 1 1"), "the ease in and out, then still");
    assert_eq!(f.attribute("attributeName"), Some("opacity"));
    assert_eq!(f.attribute("values"), Some("1;0.25;0.25"));
    assert_eq!(f.attribute("calcMode"), None, "linear");
    assert_still_the_static_export(&mut s, r, &svg);
}

#[test]
fn a_turn_a_spring_and_a_loop() {
    let mut s = Session::new();
    let page = s.page().expect("page");
    ex(&mut s, "motion.timeline", json!({"page": page.0, "duration": 1000, "fps": 30, "loop": true}));
    let r = rect(&mut s, 0.0, 0.0);
    key(&mut s, r, "Rotation", 0, AnimValue::Scalar(0.0));
    key(&mut s, r, "Rotation", 1000, AnimValue::Scalar(360.0));
    key(&mut s, r, "Opacity", 0, AnimValue::Scalar(0.0));
    key(&mut s, r, "Opacity", 500, AnimValue::Scalar(1.0));
    ease(&mut s, r, "Opacity", 0, Ease::SpringBouncy);

    let (svg, _) = animated(&mut s, r);
    let doc = roxmltree::Document::parse(&svg).expect("parses as XML");
    let all: Vec<_> = animations(&doc, "animateTransform").into_iter().chain(animations(&doc, "animate")).collect();
    assert!(all.iter().all(|a| a.attribute("repeatCount") == Some("indefinite") && a.attribute("fill").is_none()), "a looping timeline repeats");
    let turn = animations(&doc, "animateTransform").into_iter().find(|a| a.attribute("type") == Some("rotate")).expect("a rotation");
    let last = turn.attribute("values").and_then(|v| v.split(';').next_back()).and_then(|v| v.parse::<f64>().ok()).expect("angle");
    assert_eq!(last.abs(), 360.0, "a full turn, not a standstill: {svg}");
    assert_eq!(turn.attribute("keyTimes"), Some("0;1"), "one linear stretch");
    // About its centre: the move there and back around the turn are constant.
    let moves: Vec<_> = animations(&doc, "animateTransform").into_iter().filter(|a| a.attribute("type") == Some("translate")).collect();
    assert_eq!(moves.len(), 2);
    assert!(moves[0].attribute("values").is_some_and(|v| v.split(';').all(|p| p == "20 10")), "{:?}", moves[0].attribute("values"));
    assert_eq!(moves[1].attribute("to"), Some("-20 -10"));

    let fade = animations(&doc, "animate").into_iter().find(|a| a.attribute("attributeName") == Some("opacity")).expect("a fade");
    let steps = fade.attribute("keyTimes").map_or(0, |k| k.split(';').count());
    assert!(steps > 10, "the spring sampled into linear steps: {steps}");
    assert_eq!(fade.attribute("calcMode"), None, "the steps are linear");
}

#[test]
fn width_corner_radius_and_fill_animate_the_rectangles_own_path() {
    let mut s = Session::new();
    let r = rect(&mut s, 0.0, 0.0);
    let n = s.doc_mut().expect("doc").node_mut(r).expect("rect");
    n.fills = vec![Paint::solid(Color::new(1.0, 0.0, 0.0, 1.0))];
    n.corners.radii = [4.0; 4];
    key(&mut s, r, "Width", 0, AnimValue::Scalar(40.0));
    key(&mut s, r, "Width", 1000, AnimValue::Scalar(80.0));
    key(&mut s, r, "Corner radius", 0, AnimValue::Scalar(4.0));
    key(&mut s, r, "Corner radius", 1000, AnimValue::Scalar(8.0));
    key(&mut s, r, "Fill", 0, AnimValue::Color(Color::new(1.0, 0.0, 0.0, 1.0)));
    key(&mut s, r, "Fill", 1000, AnimValue::Color(Color::new(0.0, 0.0, 1.0, 1.0)));

    let (svg, warnings) = animated(&mut s, r);
    assert!(warnings.is_empty(), "{warnings:?}");
    let doc = roxmltree::Document::parse(&svg).expect("parses as XML");
    let by_attr = |name: &str| animations(&doc, "animate").into_iter().find(|a| a.attribute("attributeName") == Some(name));
    let outline = by_attr("d").expect("the outline animates");
    let fill = by_attr("fill").expect("the fill animates");
    for a in [outline, fill] {
        assert_eq!(a.parent().map(|p| p.tag_name().name()), Some("path"), "on the rectangle's own path");
    }
    let values: Vec<&str> = outline.attribute("values").expect("values").split(';').collect();
    assert_ne!(values.first(), values.last(), "the outline at the end is another");
    assert_eq!(outline.attribute("keyTimes"), Some("0;0.5;1"), "width and radius keyed together grow in one linear stretch");
    let last = fill.attribute("values").and_then(|v| v.split(';').next_back()).map(str::to_ascii_lowercase);
    assert_eq!(last.as_deref(), Some("#0000ff"));
    assert!(animations(&doc, "animateTransform").is_empty(), "a box growing from its corner doesn't move");
    assert_still_the_static_export(&mut s, r, &svg);
}

#[test]
fn a_layer_in_a_clipping_frame_moves_inside_the_clip() {
    let mut s = Session::new();
    let frame = id_of(&ex(&mut s, "node.create", json!({"type": "frame", "x": 0, "y": 0, "width": 100, "height": 100}))["id"]).expect("frame");
    let doc = s.doc_mut().expect("doc");
    doc.node_mut(frame).expect("frame").clip = true;
    let r = doc.create(frame, NodeKind::Rectangle, "Card", 10.0, 10.0, 30.0, 30.0).expect("rect");
    doc.node_mut(r).expect("rect").fills = vec![Paint::solid(Color::BLACK)];
    key(&mut s, r, "Position", 0, AnimValue::Vec2(Vec2::new(10.0, 10.0)));
    key(&mut s, r, "Position", 1000, AnimValue::Vec2(Vec2::new(90.0, 10.0)));

    let (svg, warnings) = animated(&mut s, frame);
    assert!(warnings.is_empty(), "{warnings:?}");
    let doc = roxmltree::Document::parse(&svg).expect("parses as XML");
    let moves = animations(&doc, "animateTransform");
    assert_eq!(moves.len(), 1, "{svg}");
    let on = moves[0].parent().expect("parent");
    assert_eq!(on.tag_name().name(), "path", "the frame's clip on the group stays where it is");
    assert!(on.ancestors().any(|a| a.attribute("clip-path").is_some()));
    assert_still_the_static_export(&mut s, frame, &svg);
}

#[test]
fn text_and_gradient_tracks_are_left_out_with_a_warning() {
    let mut s = Session::new();
    let text = id_of(&ex(&mut s, "text.create", json!({"text": "Hi", "x": 0, "y": 0, "props": {"fontSize": 12}}))["id"]).expect("text");
    ex(&mut s, "motion.keyframe", json!({"ids": [text.0], "property": "Font size", "time": 0}));
    key(&mut s, text, "Font size", 1000, AnimValue::Scalar(30.0));
    key(&mut s, text, "Opacity", 0, AnimValue::Scalar(1.0));
    key(&mut s, text, "Opacity", 1000, AnimValue::Scalar(0.0));
    let r = rect(&mut s, 0.0, 40.0);
    let n = s.doc_mut().expect("doc").node_mut(r).expect("rect");
    n.fills = vec![Paint { kind: PaintKind::Gradient(Gradient::default_for(GradientKind::Linear, Color::BLACK)), ..Paint::solid(Color::BLACK) }];
    n.motion.ensure_track(AnimProperty::GradientStopColor(0)).set_key(0, AnimValue::Color(Color::BLACK), None);
    n.motion.ensure_track(AnimProperty::GradientStopColor(0)).set_key(1000, AnimValue::Color(Color::WHITE), None);

    let out = ex(&mut s, "motion.export", json!({"format": "svg"}));
    let warnings: Vec<&str> = out["warnings"].as_array().expect("warnings").iter().filter_map(Value::as_str).collect();
    assert!(warnings.iter().any(|w| w.contains("Font size")), "{warnings:?}");
    assert!(warnings.iter().any(|w| w.contains("Stop 1 color")), "{warnings:?}");
    assert_eq!(out["animated"], 1, "the text still fades");
    let svg = decode(&out);
    assert!(roxmltree::Document::parse(&svg).is_ok());
    assert!(!svg.contains("attributeName=\"font-size\""));
}

#[test]
fn a_corner_radius_growing_from_zero_interpolates() {
    let mut s = Session::new();
    let r = rect(&mut s, 0.0, 0.0);
    key(&mut s, r, "Corner radius", 0, AnimValue::Scalar(0.0));
    key(&mut s, r, "Corner radius", 1000, AnimValue::Scalar(8.0));

    let (svg, warnings) = animated(&mut s, r);
    assert!(warnings.is_empty(), "{warnings:?}");
    let doc = roxmltree::Document::parse(&svg).expect("parses as XML");
    let outline = animations(&doc, "animate").into_iter().find(|a| a.attribute("attributeName") == Some("d")).expect("the outline animates");
    let values: Vec<&str> = outline.attribute("values").expect("values").split(';').collect();
    let commands = |d: &str| d.chars().filter(char::is_ascii_alphabetic).collect::<String>();
    assert!(values.iter().all(|v| commands(v) == commands(values[0])), "every outline has the same commands, so SMIL interpolates: {values:?}");
    assert_ne!(values.first(), values.last());
    assert_still_the_static_export(&mut s, r, &svg);
}

/// A rectangle the exporter embeds whole as an image (a progressive blur), at `opacity`.
fn embedded(s: &mut Session, opacity: f32) -> NodeId {
    let r = rect(s, 0.0, 0.0);
    let n = s.doc_mut().expect("doc").node_mut(r).expect("rect");
    n.fills = vec![Paint::solid(Color::BLACK)];
    n.opacity = opacity;
    n.effects =
        vec![Effect { kind: EffectKind::LayerBlur(Blur { radius: 6.0, blur_type: BlurType::Progressive, ..Blur::default() }), visible: true }];
    r
}

#[test]
fn a_layer_drawn_as_an_image_fades_above_its_start_opacity() {
    let mut s = Session::new();
    let r = embedded(&mut s, 0.5);
    key(&mut s, r, "Opacity", 0, AnimValue::Scalar(0.5));
    key(&mut s, r, "Opacity", 1000, AnimValue::Scalar(1.0));

    let (svg, warnings) = animated(&mut s, r);
    assert!(!warnings.iter().any(|w| w.contains("no higher")), "{warnings:?}");
    let doc = roxmltree::Document::parse(&svg).expect("parses as XML");
    let fade = animations(&doc, "animate").into_iter().find(|a| a.attribute("attributeName") == Some("opacity")).expect("a fade");
    assert_eq!(fade.attribute("values"), Some("0.5;1;1"), "the group's opacity, the image swapped for an opaque one");
    let swap = animations(&doc, "set").into_iter().find(|a| a.attribute("attributeName") == Some("href")).expect("the opaque render");
    assert_eq!(swap.parent().map(|p| p.tag_name().name()), Some("image"));
    assert_still_the_static_export(&mut s, r, &svg);
}

#[test]
fn a_layer_drawn_as_an_image_fades_in_from_nothing_as_its_image() {
    let mut s = Session::new();
    let r = embedded(&mut s, 0.0);
    key(&mut s, r, "Opacity", 0, AnimValue::Scalar(0.0));
    key(&mut s, r, "Opacity", 1000, AnimValue::Scalar(1.0));

    let (svg, warnings) = animated(&mut s, r);
    assert!(warnings.iter().all(|w| w.contains("image")), "{warnings:?}");
    let doc = roxmltree::Document::parse(&svg).expect("parses as XML");
    let fade = animations(&doc, "animate").into_iter().find(|a| a.attribute("attributeName") == Some("opacity")).expect("a fade");
    assert_eq!(fade.attribute("values"), Some("0;1;1"));
    let group = fade.parent().expect("the layer's group");
    // Transparent at the start, the exporter draws it as vectors: those hide while it plays, and
    // the opaque render, with its effect, shows in their place.
    let shown = |n: &roxmltree::Node, to: &str| n.children().any(|c| c.tag_name().name() == "set" && c.attribute("to") == Some(to));
    let image = group.children().find(|c| c.tag_name().name() == "image").expect("the opaque render");
    assert!(image.attribute("href").is_some_and(|h| h.starts_with("data:image/png")));
    assert_eq!(image.attribute("display"), Some("none"), "hidden where SMIL is ignored");
    assert!(shown(&image, "inline"));
    let vectors: Vec<_> = group
        .children()
        .filter(|c| c.is_element() && !c.tag_name().name().starts_with("animate") && !matches!(c.tag_name().name(), "image" | "set"))
        .collect();
    assert!(!vectors.is_empty() && vectors.iter().all(|v| shown(v, "none")), "the stand-in vectors hide");
    // The blur the group draws the vectors with doesn't blur the render again.
    let filtered = image.ancestors().filter(|a| a.attribute("filter").is_some()).collect::<Vec<_>>();
    assert!(
        !filtered.is_empty()
            && filtered.iter().all(|a| a.children().any(|c| c.attribute("attributeName") == Some("filter") && c.attribute("to") == Some("none"))),
        "{svg}"
    );
    assert_still_the_static_export(&mut s, r, &svg);
}

#[test]
fn a_layer_with_noise_fading_in_from_nothing_keeps_its_vectors_and_grain() {
    let mut s = Session::new();
    let r = rect(&mut s, 0.0, 0.0);
    let n = s.doc_mut().expect("doc").node_mut(r).expect("rect");
    n.fills = vec![Paint::solid(Color::BLACK)];
    n.opacity = 0.0;
    n.effects = vec![Effect { kind: EffectKind::Noise(Noise { density: 0.6, ..Noise::default() }), visible: true }];
    key(&mut s, r, "Opacity", 0, AnimValue::Scalar(0.0));
    key(&mut s, r, "Opacity", 1000, AnimValue::Scalar(1.0));

    let (svg, _) = animated(&mut s, r);
    let doc = roxmltree::Document::parse(&svg).expect("parses as XML");
    assert!(animations(&doc, "animate").iter().any(|a| a.attribute("attributeName") == Some("opacity")), "{svg}");
    let hidden = doc.descendants().any(|e| e.tag_name().name() == "set" && e.attribute("to") == Some("none"));
    assert!(!hidden, "the fill stays drawn under the grain: {svg}");
    let fill = doc.descendants().position(|e| e.attribute("fill") == Some("#000000")).expect("the fill");
    // The grain, shown while it plays (or already drawn), over the fill.
    let grain = doc
        .descendants()
        .position(|e| {
            e.tag_name().name() == "image" && (e.attribute("display").is_none() || e.children().any(|c| c.attribute("to") == Some("inline")))
        })
        .expect("the grain plays");
    assert!(grain > fill, "{svg}");
    assert_still_the_static_export(&mut s, r, &svg);
}

#[test]
fn a_whole_image_fading_in_inside_a_clipping_frame_moves_with_its_layer() {
    let mut s = Session::new();
    let frame = id_of(&ex(&mut s, "node.create", json!({"type": "frame", "x": 0, "y": 0, "width": 100, "height": 100}))["id"]).expect("frame");
    let r = embedded(&mut s, 0.0);
    let doc = s.doc_mut().expect("doc");
    doc.node_mut(frame).expect("frame").clip = true;
    doc.reparent(r, frame, None).expect("into the frame");
    key(&mut s, r, "Opacity", 0, AnimValue::Scalar(0.0));
    key(&mut s, r, "Opacity", 1000, AnimValue::Scalar(1.0));
    key(&mut s, r, "Position", 0, AnimValue::Vec2(Vec2::new(0.0, 0.0)));
    key(&mut s, r, "Position", 1000, AnimValue::Vec2(Vec2::new(60.0, 0.0)));

    let (svg, warnings) = animated(&mut s, frame);
    assert!(!warnings.iter().any(|w| w.contains("clip")), "{warnings:?}");
    let doc = roxmltree::Document::parse(&svg).expect("parses as XML");
    let image = doc.descendants().find(|e| e.tag_name().name() == "image" && e.attribute("display") == Some("none")).expect("the whole render");
    assert!(image.children().any(|c| c.tag_name().name() == "animateTransform"), "it moves with the layer: {svg}");
    assert_still_the_static_export(&mut s, frame, &svg);
}

#[test]
fn a_whole_image_fading_in_says_its_size_is_left_out() {
    let mut s = Session::new();
    let r = embedded(&mut s, 0.0);
    key(&mut s, r, "Opacity", 0, AnimValue::Scalar(0.0));
    key(&mut s, r, "Opacity", 1000, AnimValue::Scalar(1.0));
    key(&mut s, r, "Width", 0, AnimValue::Scalar(40.0));
    key(&mut s, r, "Width", 1000, AnimValue::Scalar(80.0));

    let (svg, warnings) = animated(&mut s, r);
    assert!(warnings.iter().any(|w| w.contains("size") && w.contains("drawn as an image")), "{warnings:?}");
    let doc = roxmltree::Document::parse(&svg).expect("parses as XML");
    assert!(!animations(&doc, "animate").iter().any(|a| a.attribute("attributeName") == Some("d")), "{svg}");
}

#[test]
fn a_layer_inside_a_group_drawn_as_an_image_says_its_animation_is_left_out() {
    let mut s = Session::new();
    let frame = id_of(&ex(&mut s, "node.create", json!({"type": "frame", "x": 0, "y": 0, "width": 100, "height": 100}))["id"]).expect("frame");
    let doc = s.doc_mut().expect("doc");
    doc.node_mut(frame).expect("frame").effects =
        vec![Effect { kind: EffectKind::LayerBlur(Blur { radius: 6.0, blur_type: BlurType::Progressive, ..Blur::default() }), visible: true }];
    let r = doc.create(frame, NodeKind::Rectangle, "Card", 10.0, 10.0, 30.0, 30.0).expect("rect");
    doc.node_mut(r).expect("rect").fills = vec![Paint::solid(Color::BLACK)];
    key(&mut s, r, "Opacity", 0, AnimValue::Scalar(1.0));
    key(&mut s, r, "Opacity", 1000, AnimValue::Scalar(0.0));

    let (svg, warnings) = animated(&mut s, frame);
    assert!(warnings.iter().any(|w| w.starts_with("Card:") && w.contains("as one image")), "{warnings:?}");
    assert!(!svg.contains("<animate"));
}

#[test]
fn a_boolean_operand_says_its_shape_draws_it_not_an_image() {
    let mut s = Session::new();
    let (a, b) = (rect(&mut s, 0.0, 0.0), rect(&mut s, 20.0, 0.0));
    key(&mut s, a, "Opacity", 0, AnimValue::Scalar(1.0));
    key(&mut s, a, "Opacity", 1000, AnimValue::Scalar(0.0));
    let union = id_of(&ex(&mut s, "bool.union", json!({"ids": [a.0, b.0]}))["id"]).expect("union");

    let (_, warnings) = animated(&mut s, union);
    let operand: Vec<&String> = warnings.iter().filter(|w| w.contains("left out")).collect();
    assert_eq!(operand.len(), 1, "{warnings:?}");
    assert!(operand[0].contains("as part of its shape") && !operand[0].contains("image"), "{warnings:?}");
}

#[test]
fn an_export_of_the_area_animates_every_layer_it_draws() {
    let mut s = Session::new();
    let a = rect(&mut s, 0.0, 0.0);
    let b = rect(&mut s, 200.0, 0.0);
    key(&mut s, b, "Opacity", 0, AnimValue::Scalar(1.0));
    key(&mut s, b, "Opacity", 1000, AnimValue::Scalar(0.0));
    let out = ex(&mut s, "motion.export", json!({"node": a.0, "format": "svg", "contentsOnly": false}));
    assert_eq!(out["animated"], 1, "with contents only off, the other layers drawn are animated too");
    assert!(decode(&out).contains("attributeName=\"opacity\""));
}

#[test]
fn an_unknown_format_is_refused_and_a_page_without_animation_is_its_plain_export() {
    let mut s = Session::new();
    let r = rect(&mut s, 0.0, 0.0);
    assert!(s.execute("motion.export", &json!({"node": r.0, "format": "gif"})).is_err());
    assert!(s.execute("motion.export", &json!({"node": r.0})).is_err());
    assert!(s.execute("motion.export", &json!({"page": r.0, "format": "svg"})).is_err(), "not a page");
    let (svg, warnings) = animated(&mut s, r);
    assert!(warnings.is_empty());
    assert!(!svg.contains("<animate"));
    assert_still_the_static_export(&mut s, r, &svg);
}
