//! The colour picker's contrast row (#2779), drawn headless: the ratio of the edited fill against
//! what is behind its layer, a pass or fail mark for AA or AAA, and nothing made up when there is
//! no single colour behind.

use egui::accesskit::Node;
use egui::pos2;
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::json;

use crate::colorpicker::PickerTarget;
use crate::layers_drag_tests::Ui;

fn id(v: serde_json::Value) -> NodeId {
    NodeId(v["id"].as_u64().unwrap())
}

/// Grey (#777) text in a white frame, or one filled with `frame_fills`, selected, with the
/// picker open on `target` (the text's fill when `None`).
fn picker_on_grey_text(frame_fills: Option<serde_json::Value>, target: Option<fn(NodeId) -> PickerTarget>) -> Ui {
    let mut s = Session::new();
    let f =
        id(s.execute("node.create", &json!({"type": "frame", "x": 0, "y": 0, "width": 300, "height": 200, "props": {"fill": "#FFFFFF"}})).unwrap());
    if let Some(fills) = frame_fills {
        s.execute("node.set", &json!({"id": f, "fills": fills})).unwrap();
    }
    let t = id(s
        .execute(
            "text.create",
            &json!({"text": "Grey", "x": 20, "y": 20, "parent": f, "props": {"fontSize": 16, "fill": "#777777", "stroke": "#000000"}}),
        )
        .unwrap());
    s.execute("select.set", &json!({"ids": [t]})).unwrap();
    let mut u = Ui::new(s);
    u.app.ui.picker = Some(target.map_or(PickerTarget::Paint { fills: true, index: 0, ids: vec![t] }, |f| f(t)));
    u
}

fn nodes(u: &mut Ui) -> Vec<Node> {
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    u.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update").nodes.into_iter().map(|(_, n)| n).collect()
}

fn contrast_names(u: &mut Ui) -> Vec<String> {
    nodes(u).iter().filter_map(|n| n.label().filter(|l| l.starts_with("Contrast")).map(str::to_string)).collect()
}

#[test]
fn grey_text_fails_aa_and_the_level_switches_to_aaa() {
    let mut u = picker_on_grey_text(None, None);
    assert_eq!(contrast_names(&mut u), ["Contrast 4.4:1, fails AA"], "#777 on white is just short of 4.5:1");
    let all = nodes(&mut u);
    let aaa = all.iter().find(|n| n.label() == Some("AAA")).expect("the AAA choice");
    let b = aaa.bounds().unwrap();
    let at = pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32);
    u.button(at, true);
    u.button(at, false);
    u.frame(vec![]);
    assert_eq!(contrast_names(&mut u), ["Contrast 4.4:1, fails AAA"]);
    assert!(u.app.session.prefs.contrast_aaa, "the level is kept in the preferences");
}

#[test]
fn no_ratio_over_a_gradient_and_no_row_for_a_stroke() {
    let gradient = json!([{"type": "linearGradient", "stops": ["#ff0000", "#0000ff"]}]);
    let mut u = picker_on_grey_text(Some(gradient), None);
    assert_eq!(contrast_names(&mut u), ["Contrast: no solid color behind"], "a gradient behind has no single ratio");
    let mut u = picker_on_grey_text(None, Some(|t| PickerTarget::Paint { fills: false, index: 0, ids: vec![t] }));
    assert!(contrast_names(&mut u).is_empty(), "a stroke's picker has no contrast row");
}
