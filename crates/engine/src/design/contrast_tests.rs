//! `inspect.contrast`: the ratio of a layer's fill against what is behind it, and the level it needs.

use figcraft_doc::NodeId;
use serde_json::{Value, json};

use super::contrast::{large_text, needed};
use crate::Session;
use crate::params::id_of;

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap()
}

fn id(v: &Value) -> NodeId {
    id_of(&v["id"]).unwrap()
}

/// A 300×200 frame filled with `fill`.
fn frame(s: &mut Session, fill: &str) -> NodeId {
    id(&ex(s, "node.create", json!({"type": "frame", "x": 0, "y": 0, "width": 300, "height": 200, "props": {"fill": fill}})))
}

fn contrast(s: &mut Session, node: NodeId) -> Value {
    ex(s, "inspect.contrast", json!({"id": node}))
}

#[test]
fn grey_text_on_a_white_frame_fails_normal_text_and_passes_large() {
    let mut s = Session::new();
    let f = frame(&mut s, "#FFFFFF");
    let t = id(&ex(&mut s, "text.create", json!({"text": "Grey", "x": 20, "y": 20, "parent": f, "props": {"fontSize": 16, "fill": "#777777"}})));
    let r = contrast(&mut s, t);
    let ratio = r["ratio"].as_f64().unwrap();
    assert!(ratio > 4.4 && ratio < 4.5, "#777 on white is just under 4.5:1: {r}");
    assert_eq!((r["backdrop"].as_str(), r["text"].as_str(), r["passes"]["AA"].as_bool()), (Some("#FFFFFF"), Some("normal"), Some(false)), "{r}");
    ex(&mut s, "node.set", json!({"id": t, "props": {"fontSize": 24}}));
    let r = contrast(&mut s, t);
    assert_eq!((r["text"].as_str(), r["passes"]["AA"].as_bool(), r["passes"]["AAA"].as_bool()), (Some("large"), Some(true), Some(false)), "{r}");
}

#[test]
fn black_on_white_is_the_full_range_and_shapes_need_three_to_one() {
    let mut s = Session::new();
    let f = frame(&mut s, "#FFFFFF");
    let rect = id(&ex(
        &mut s,
        "node.create",
        json!({"type": "rectangle", "parent": f, "x": 10, "y": 10, "width": 20, "height": 20, "props": {"fill": "#000000"}}),
    ));
    let r = contrast(&mut s, rect);
    assert!((r["ratio"].as_f64().unwrap() - 21.0).abs() < 0.01, "{r}");
    assert!(r["text"].is_null() && r["needed"]["AA"] == r["needed"]["AAA"], "a shape needs the same ratio at both levels: {r}");
}

#[test]
fn a_translucent_fill_is_composited_over_its_backdrop() {
    let mut s = Session::new();
    let f = frame(&mut s, "#000000");
    let rect = id(&ex(
        &mut s,
        "node.create",
        json!({"type": "rectangle", "parent": f, "x": 10, "y": 10, "width": 20, "height": 20, "props": {"fill": "#FFFFFF"}}),
    ));
    let opaque = contrast(&mut s, rect)["ratio"].as_f64().unwrap();
    ex(&mut s, "node.set", json!({"id": rect, "props": {"opacity": 0.5}}));
    let r = contrast(&mut s, rect);
    let half = r["ratio"].as_f64().unwrap();
    assert!(half > 1.0 && half < opaque, "half-transparent white on black reads as grey: {r}");
    assert_ne!(r["color"].as_str(), Some("#FFFFFF"), "{r}");
}

#[test]
fn no_number_without_a_solid_backdrop() {
    let mut s = Session::new();
    let f = frame(&mut s, "#FFFFFF");
    ex(&mut s, "node.set", json!({"id": f, "fills": [{"type": "linearGradient", "stops": ["#ff0000", "#0000ff"]}]}));
    let t = id(&ex(&mut s, "text.create", json!({"text": "On a gradient", "x": 20, "y": 20, "parent": f, "props": {"fill": "#000000"}})));
    assert!(s.execute("inspect.contrast", &json!({"id": t})).is_err(), "a gradient behind the text has no single ratio");
}

#[test]
fn large_text_is_by_size_or_bold_weight() {
    assert!(large_text(24.0, 400) && large_text(18.66, 700));
    assert!(!large_text(18.0, 700) && !large_text(23.0, 400));
    assert!(needed(Some(false), false) < needed(Some(false), true), "AAA asks more of text");
    assert!(needed(Some(true), false) < needed(Some(false), false), "large text needs less");
    assert_eq!(needed(None, false), needed(None, true));
}

#[test]
fn a_text_range_is_read_at_its_character_and_mixed_colours_have_no_single_ratio() {
    let mut s = Session::new();
    let f = frame(&mut s, "#FFFFFF");
    let t = id(&ex(&mut s, "text.create", json!({"text": "Grey", "x": 20, "y": 20, "parent": f, "props": {"fontSize": 16, "fill": "#777777"}})));
    ex(&mut s, "text.style", json!({"id": t, "start": 0, "end": 2, "textFills": ["#000000"]}));
    let black = ex(&mut s, "inspect.contrast", json!({"id": t, "at": 0}))["ratio"].as_f64().unwrap();
    let grey = ex(&mut s, "inspect.contrast", json!({"id": t, "at": 3}))["ratio"].as_f64().unwrap();
    assert!(black > grey, "each range is read in its own colour: {black} vs {grey}");
    assert!(s.execute("inspect.contrast", &json!({"id": t})).is_err(), "the whole layer has no single colour");
}

#[test]
fn a_probe_reads_as_the_layer_does_and_keeps_the_fills_over_the_edited_one() {
    use figcraft_color::Color;
    let mut s = Session::new();
    let f = frame(&mut s, "#FFFFFF");
    let t = id(&ex(&mut s, "text.create", json!({"text": "Grey", "x": 20, "y": 20, "parent": f, "props": {"fontSize": 16, "fill": "#777777"}})));
    let doc = s.doc().unwrap();
    let layer = super::contrast::of_layer(doc, t, None).unwrap();
    let probe = super::contrast::probe(doc, t, None, Some(0)).unwrap();
    let grey = Color::from_hex("#777777").unwrap();
    assert!((probe.contrast(grey).ratio - layer.ratio).abs() < 1e-4, "the fill as it is reads as the layer does");
    assert!(probe.contrast(Color::BLACK).ratio > layer.ratio, "a darker fill on white has more contrast");
    // An opaque fill over the edited one hides it: no colour of it changes the ratio.
    ex(&mut s, "node.set", json!({"id": t, "fills": ["#777777", "#000000"]}));
    let probe = super::contrast::probe(s.doc().unwrap(), t, None, Some(0)).unwrap();
    assert_eq!(probe.contrast(Color::WHITE).ratio, probe.contrast(Color::BLACK).ratio);
    assert!(probe.level_lines(0.0, 1.0, 4.5, 24).is_empty(), "nothing to draw when the fill can't change the ratio");
    // A hidden edited fill has nothing to try.
    ex(&mut s, "node.set", json!({"id": t, "fills": [{"type": "solid", "color": "#777777", "visible": false}]}));
    assert!(super::contrast::probe(s.doc().unwrap(), t, None, Some(0)).is_none());
}

#[test]
fn a_text_ranges_probe_needs_its_paint_visible_and_blending_normally() {
    let mut s = Session::new();
    let f = frame(&mut s, "#FFFFFF");
    let t = id(&ex(&mut s, "text.create", json!({"text": "Grey", "x": 20, "y": 20, "parent": f, "props": {"fontSize": 16, "fill": "#777777"}})));
    let range = |s: &Session| super::contrast::probe(s.doc().unwrap(), t, Some(0), None);
    assert!(range(&s).is_some(), "a plain solid range can be tried");
    // The range's picker keeps its paint's visibility and blend mode: no line can be told then.
    ex(&mut s, "text.style", json!({"id": t, "start": 0, "end": 4, "textFills": [{"type": "solid", "color": "#777777", "visible": false}]}));
    assert!(range(&s).is_none(), "a hidden range paint");
    ex(&mut s, "text.style", json!({"id": t, "start": 0, "end": 4, "textFills": [{"type": "solid", "color": "#777777", "blend": "multiply"}]}));
    assert!(range(&s).is_none(), "a range paint that blends");
}

#[test]
fn level_lines_part_the_passing_colours_from_the_failing_ones() {
    use figcraft_color::Hsb;
    let mut s = Session::new();
    let f = frame(&mut s, "#808080");
    let rect = id(&ex(
        &mut s,
        "node.create",
        json!({"type": "rectangle", "parent": f, "x": 10, "y": 10, "width": 20, "height": 20, "props": {"fill": "#FF0000"}}),
    ));
    let probe = super::contrast::probe(s.doc().unwrap(), rect, None, Some(0)).unwrap();
    let needed = 3.0;
    let lines = probe.level_lines(210.0, 1.0, needed, 24);
    assert!(!lines.is_empty(), "on mid grey, dark colours pass and the middle fails");
    for line in &lines {
        assert!(line.windows(2).all(|w| w[0].0 < w[1].0), "a line runs from less to more saturation");
        for &(sat, b) in line {
            let ratio = |b: f32| probe.contrast(Hsb { h: 210.0, s: sat, b: b.clamp(0.0, 1.0) }.to_color()).ratio;
            let (below, above) = (ratio(b - 0.02), ratio(b + 0.02));
            assert!((below >= needed) != (above >= needed), "({sat}, {b}) is where a colour stops or starts passing: {below} vs {above}");
        }
    }
    // At 1:1 every colour passes: no line.
    assert!(probe.level_lines(210.0, 1.0, 1.0, 24).is_empty());
}

#[test]
fn a_category_picked_by_hand_sets_the_ratio_needed() {
    let mut s = Session::new();
    let f = frame(&mut s, "#FFFFFF");
    let t = id(&ex(&mut s, "text.create", json!({"text": "Grey", "x": 20, "y": 20, "parent": f, "props": {"fontSize": 16, "fill": "#777777"}})));
    let auto = contrast(&mut s, t);
    assert_eq!((auto["category"].as_str(), auto["passes"]["AA"].as_bool()), (Some("normal"), Some(false)), "{auto}");
    let graphics = ex(&mut s, "inspect.contrast", json!({"id": t, "category": "graphics"}));
    assert!(graphics["needed"]["AA"].as_f64() < auto["needed"]["AA"].as_f64(), "graphics need less than normal text: {graphics}");
    assert_eq!(graphics["passes"]["AA"].as_bool(), Some(true), "{graphics}");
    assert!(s.execute("inspect.contrast", &json!({"id": t, "category": "huge"})).is_err(), "an unknown category is refused");
}

#[test]
fn the_nearest_passing_colour_passes_and_no_passing_step_is_nearer() {
    nearest_fix_passes_and_no_step_is_nearer("#FFFFFF", "#4A90E2");
    // Dark colours: rounding to hex moves a step's saturation the most there.
    nearest_fix_passes_and_no_step_is_nearer("#757575", "#50372D");
}

/// Normal text in `text` on `backdrop` fails AA; its nearest fix passes once set, and no step of
/// the colour area that passes, as hex rounds it and the picker then shows it, is nearer.
fn nearest_fix_passes_and_no_step_is_nearer(backdrop: &str, text: &str) {
    use figcraft_color::{Color, Hsb};
    let mut s = Session::new();
    let f = frame(&mut s, backdrop);
    let t = id(&ex(&mut s, "text.create", json!({"text": "Hi", "x": 20, "y": 20, "parent": f, "props": {"fontSize": 16, "fill": text}})));
    let r = contrast(&mut s, t);
    assert_eq!(r["passes"]["AA"].as_bool(), Some(false), "{r}");
    let hex = r["nearest"]["AA"].as_str().unwrap().to_string();
    ex(&mut s, "node.set", json!({"id": t, "props": {"fill": hex}}));
    assert_eq!(contrast(&mut s, t)["passes"]["AA"].as_bool(), Some(true), "{hex} passes once set");
    let from = Hsb::from_color(Color::from_hex(text).unwrap());
    let probe = super::contrast::probe(s.doc().unwrap(), t, None, None).unwrap();
    let far = |c: Color| {
        let c = Hsb::from_color(c);
        (c.s - from.s).powi(2) + (c.b - from.b).powi(2)
    };
    let fixed = far(Color::from_hex(&hex).unwrap());
    for i in 0..=100u8 {
        for k in 0..=100u8 {
            let step = Hsb { h: from.h, s: f32::from(i) / 100.0, b: f32::from(k) / 100.0 };
            let [r, g, b, _] = step.to_color().to_rgba8();
            let c = Color::from_rgba8(r, g, b, 255);
            if probe.contrast(c).ratio >= 4.5 {
                assert!(far(c) >= fixed - 1e-6, "{} passes and is nearer {text} than {hex}", c.to_css_hex());
            }
        }
    }
}

#[test]
fn a_nearest_colour_just_over_the_threshold_still_passes_once_rounded_to_hex() {
    use figcraft_color::{Color, Hsb};
    let mut s = Session::new();
    let f = frame(&mut s, "#FFFFFF");
    let rect = id(&ex(
        &mut s,
        "node.create",
        json!({"type": "rectangle", "parent": f, "x": 10, "y": 10, "width": 20, "height": 20, "props": {"fill": "#777777"}}),
    ));
    let probe = super::contrast::probe(s.doc().unwrap(), rect, None, Some(0)).unwrap();
    // Grey at 0.465 passes 4.5:1 on white, but rounds to #777777, which doesn't.
    let from = Hsb { h: 0.0, s: 0.0, b: 0.465 };
    assert!(probe.contrast(from.to_color()).ratio >= 4.5 && probe.contrast(Color::from_hex("#777777").unwrap()).ratio < 4.5);
    let fixed = probe.nearest_passing(from, 1.0, 4.5).unwrap();
    let [r, g, b, _] = fixed.to_rgba8();
    assert_eq!(fixed, Color::from_rgba8(r, g, b, 255), "an 8-bit colour");
    assert!(probe.contrast(fixed).ratio >= 4.5, "{fixed:?} passes as hex keeps it");
}

#[test]
fn the_nearest_colour_of_one_fill_keeps_the_fills_over_it() {
    let mut s = Session::new();
    let f = frame(&mut s, "#FFFFFF");
    let t = id(&ex(&mut s, "text.create", json!({"text": "Hi", "x": 20, "y": 20, "parent": f, "props": {"fontSize": 16, "fill": "#000000"}})));
    // Dark grey under a faint white fill reads as mid grey on white: it fails.
    let over = json!({"type": "solid", "color": "#FFFFFF", "opacity": 0.3});
    ex(&mut s, "node.set", json!({"id": t, "fills": ["#555555", over]}));
    let r = ex(&mut s, "inspect.contrast", json!({"id": t, "fill": 0}));
    assert_eq!(r["passes"]["AA"].as_bool(), Some(false), "{r}");
    let hex = r["nearest"]["AA"].as_str().unwrap().to_string();
    ex(&mut s, "node.set", json!({"id": t, "fills": [hex, over]}));
    assert_eq!(contrast(&mut s, t)["passes"]["AA"].as_bool(), Some(true), "{hex} under the faint white fill passes");
    assert!(s.execute("inspect.contrast", &json!({"id": t, "fill": "top"})).is_err(), "a fill that isn't an index is refused");
}

#[test]
fn no_nearest_colour_when_none_of_its_hue_passes() {
    let mut s = Session::new();
    let f = frame(&mut s, "#808080");
    let t = id(&ex(&mut s, "text.create", json!({"text": "Hi", "x": 20, "y": 20, "parent": f, "props": {"fontSize": 16, "fill": "#777777"}})));
    let r = contrast(&mut s, t);
    assert!(r["nearest"]["AA"].is_string() && r["nearest"]["AAA"].is_null(), "black reaches 4.5:1 on mid grey, nothing reaches 7:1: {r}");
}
