//! The presenter's flow picker shows a formatted flow description after the file is reopened: its
//! steps numbered, its text wrapped inside a narrow window, and its link opening through the link
//! notice with its whole address.

use egui::accesskit::{Node, Role};
use egui::{Pos2, pos2, vec2};
use figcraft_engine::Session;
use serde_json::json;

use crate::present_tests::{Ui, id};

fn nodes(u: &mut Ui) -> Vec<Node> {
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    u.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update").nodes.into_iter().map(|(_, n)| n).collect()
}

fn centre(n: &Node) -> Pos2 {
    let b = n.bounds().unwrap();
    pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32)
}

fn click(u: &mut Ui, at: Pos2) {
    u.button(at, true);
    u.button(at, false);
    u.frame(vec![]);
}

#[test]
fn a_formatted_description_reads_and_opens_from_the_picker_after_reopening() {
    let mut s = Session::new();
    let frame = json!({"type": "frame", "name": "A", "x": 0, "y": 0, "width": 393, "height": 852});
    let a = id(&s.execute("node.create", &frame).unwrap());
    s.execute("proto.flow.add", &json!({"start": a})).unwrap();
    let long = "then follow every step below with care, reading each word, before you hand the device back to the person running the session";
    let src = format!("1. Open **Settings** and {long}\n2. Read [the guide](https://example.com/Guide_(beta))");
    s.execute("proto.flow.rename", &json!({"start": a, "description": src, "formatted": true})).unwrap();
    let bytes = figcraft_format::save_bytes(s.doc().unwrap(), None).unwrap();
    let (doc, _) = figcraft_format::load_bytes(&bytes).unwrap();

    let mut u = Ui::new(Session::with_document(doc));
    u.size = vec2(480.0, 720.0);
    u.run("proto.present", json!({"start": a}));
    let all = nodes(&mut u);
    let picker = all.iter().find(|n| n.label().is_some_and(|l| l.starts_with("1. Open Settings and"))).expect("the flow picker");
    click(&mut u, centre(picker));

    let all = nodes(&mut u);
    let has = |text: &str| all.iter().any(|n| n.label().is_some_and(|l| l.trim() == text));
    assert!(has("1.") && has("2.") && has("Settings"), "the steps keep their numbers and the bold word");
    let sentence = all.iter().find(|n| n.label().is_some_and(|l| l.contains("hand the device back"))).expect("the long step");
    assert!(sentence.bounds().unwrap().x1 <= 480.0, "the step wraps inside the window: {:?}", sentence.bounds());
    let link = all.iter().find(|n| n.role() == Role::Link && n.label().is_some_and(|l| l.trim() == "the guide")).expect("the link");
    assert!(link.bounds().unwrap().x1 <= 480.0);

    click(&mut u, centre(link));
    assert_eq!(u.app.inspect()["presenter"]["linkNotice"], "https://example.com/Guide_(beta)");
}
