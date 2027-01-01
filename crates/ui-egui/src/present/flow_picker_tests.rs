//! The presenter's flow picker after the file is reopened: a formatted flow description keeps its
//! numbered steps, wraps inside a narrow window and opens its link through the link notice with
//! its whole address; one saved without formatting shows exactly as written, and stays plain when
//! the Prototype panel edits it until the author turns formatting on.

use egui::accesskit::{Node, Role};
use egui::{Event, Pos2, pos2, vec2};
use figcraft_doc::proto::Flow;
use figcraft_doc::{NodeId, NodeKind};
use figcraft_engine::Session;
use serde_json::{Value, json};

use crate::present_tests::{Ui, id};

fn nodes(u: &mut Ui) -> Vec<Node> {
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    u.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update").nodes.into_iter().map(|(_, n)| n).collect()
}

/// What a node reads as: a text label's text is its value; a button's or link's name its label.
fn text(n: &Node) -> Option<&str> {
    n.value().or(n.label())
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

/// A file with one flow whose description is set by `rename`, saved, reopened and presented in a
/// narrow window with the flow picker open (`picker` starts the picker's name).
fn reopened_with_picker_open(rename: Value, picker: &str) -> (Ui, NodeId) {
    let mut s = Session::new();
    let frame = json!({"type": "frame", "name": "A", "x": 0, "y": 0, "width": 393, "height": 852});
    let a = id(&s.execute("node.create", &frame).unwrap());
    s.execute("proto.flow.add", &json!({"start": a})).unwrap();
    let mut rename = rename;
    rename["start"] = json!(a);
    s.execute("proto.flow.rename", &rename).unwrap();
    let bytes = figcraft_format::save_bytes(s.doc().unwrap(), None).unwrap();
    let (doc, _) = figcraft_format::load_bytes(&bytes).unwrap();

    let mut u = Ui::new(Session::with_document(doc));
    u.size = vec2(480.0, 720.0);
    u.run("proto.present", json!({"start": a}));
    let all = nodes(&mut u);
    let button = all.iter().find(|n| n.label().is_some_and(|l| l.starts_with(picker))).expect("the flow picker");
    click(&mut u, centre(button));
    (u, a)
}

#[test]
fn a_formatted_description_reads_and_opens_from_the_picker_after_reopening() {
    let long = "then follow every step below with care, reading each word, before you hand the device back to the person running the session";
    let src = format!("1. Open **Settings** and {long}\n2. Read [the guide](https://example.com/Guide_(beta) \"Participant guide\")");
    let (mut u, _) = reopened_with_picker_open(json!({"description": src, "formatted": true}), "1. Open Settings and");

    let all = nodes(&mut u);
    let has = |want: &str| all.iter().any(|n| text(n).is_some_and(|l| l.trim() == want));
    assert!(has("1.") && has("2.") && has("Settings"), "the steps keep their numbers and the bold word");
    assert!(!all.iter().any(|n| text(n).is_some_and(|l| l.contains("Participant guide"))), "the link's title shows nowhere");
    let sentence =
        all.iter().find(|n| n.role() == Role::Label && text(n).is_some_and(|l| l.contains("hand the device back"))).expect("the long step");
    let bold = all.iter().find(|n| n.role() == Role::Label && text(n).is_some_and(|l| l.trim() == "Settings")).expect("the bold word");
    let (sb, bb) = (sentence.bounds().unwrap(), bold.bounds().unwrap());
    assert!((sb.y0 - bb.y0).abs() < 2.0, "the run after the bold word continues on the same row: bold={bb:?}, next={sb:?}");
    assert!(sb.y1 > bb.y1, "the long run wraps onto following rows: bold={bb:?}, next={sb:?}");
    assert!(sb.x1 <= 480.0, "the step wraps inside the window: {sb:?}");
    let link = all.iter().find(|n| n.role() == Role::Link && text(n).is_some_and(|l| l.trim() == "the guide")).expect("the link");
    assert!(link.bounds().unwrap().x1 <= 480.0);

    click(&mut u, centre(link));
    assert_eq!(u.app.inspect()["presenter"]["linkNotice"], "https://example.com/Guide_(beta)");
}

#[test]
fn a_description_saved_without_formatting_shows_as_written_after_reopening() {
    let src = "# Checkout\n\nPay with *any* card: [x](https://example.com)";
    // As a file from before descriptions could be formatted holds it.
    let (mut u, a) = reopened_with_picker_open(json!({"description": src, "formatted": false}), "# Checkout");

    let all = nodes(&mut u);
    assert!(all.iter().any(|n| text(n) == Some(src)), "the picker shows the text as written, blank line and marks kept");
    assert!(!all.iter().any(|n| n.role() == Role::Link && text(n).is_some_and(|l| l.trim() == "x")), "nothing in it is a link");

    // The Prototype panel's summary and its hover read the same text.
    let f = flow(&u, a);
    assert!(!f.formatted);
    assert_eq!(crate::present::flow_description_plain(&f, " "), src);
}

/// The flow starting at `start`, as the open file holds it.
fn flow(u: &Ui, start: NodeId) -> Flow {
    let doc = u.app.session.doc().unwrap();
    let page = u.app.session.page().unwrap();
    let Some(NodeKind::Page { flows, .. }) = doc.node(page).map(|n| &n.kind) else { panic!("a page") };
    flows.iter().find(|f| f.start == start).unwrap().clone()
}

#[test]
fn editing_a_plain_description_in_the_panel_keeps_it_plain_until_formatting_is_turned_on() {
    let src = "# Checkout\n\nPay with *any* card";
    let mut s = Session::new();
    let frame = json!({"type": "frame", "name": "A", "x": 0, "y": 0, "width": 393, "height": 852});
    let a = id(&s.execute("node.create", &frame).unwrap());
    s.execute("proto.flow.add", &json!({"start": a})).unwrap();
    s.execute("proto.flow.rename", &json!({"start": a, "description": src, "formatted": false})).unwrap();
    s.execute("select.set", &json!({"ids": [a]})).unwrap();
    let mut u = Ui::new(s);
    u.app.ui.right_tab = crate::RightTab::Prototype;
    u.frames(3, Vec::new);

    // A routine edit in the description field: type a word, then leave the field.
    let field = egui::Id::unique(("flow_desc", a)).with("te");
    u.ctx.memory_mut(|m| m.request_focus(field));
    u.frame(vec![]);
    u.frame(vec![Event::Text(" now ".into())]);
    u.ctx.memory_mut(|m| m.surrender_focus(field));
    u.frames(2, Vec::new);
    let f = flow(&u, a);
    assert!(f.description != src && f.description.contains(src), "the edit was saved: {:?}", f.description);
    assert!(!f.formatted, "the edit keeps the description plain");

    // The author turns formatting on in the panel.
    let all = nodes(&mut u);
    let check = all.iter().find(|n| n.role() == Role::CheckBox && n.label() == Some("Format description")).expect("the Format description box");
    click(&mut u, centre(check));
    assert!(flow(&u, a).formatted);
}
