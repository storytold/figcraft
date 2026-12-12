//! A board's objects in the screen-reader tree: named by their text, sections as regions holding
//! their objects, in reading order, and kept up to date as the board changes.

use egui::accesskit::{Node, NodeId as AkId, Role};
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::{Value, json};

use crate::layers_drag_tests::Ui;

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"))
}

fn id(v: &Value) -> NodeId {
    NodeId(v["id"].as_u64().unwrap())
}

fn tree(u: &mut Ui) -> Vec<(AkId, Node)> {
    u.frame(vec![]);
    u.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update").nodes
}

/// The board object named `label` (not its row in the layers panel).
fn named<'a>(tree: &'a [(AkId, Node)], label: &str) -> &'a (AkId, Node) {
    tree.iter().find(|(_, n)| n.label() == Some(label) && n.role() != Role::TreeItem).unwrap_or_else(|| panic!("{label:?} is on the canvas"))
}

/// The labels of `parent`'s children that are in `of`, in the tree's order.
fn order(tree: &[(AkId, Node)], parent: AkId, of: &[&str]) -> Vec<String> {
    let (_, p) = tree.iter().find(|(id, _)| *id == parent).expect("the parent");
    p.children().iter().filter_map(|c| tree.iter().find(|(id, _)| id == c)?.1.label().filter(|l| of.contains(l)).map(String::from)).collect()
}

fn parent_of(tree: &[(AkId, Node)], child: AkId) -> AkId {
    tree.iter().find(|(_, n)| n.children().contains(&child)).map(|(id, _)| *id).expect("a parent")
}

#[test]
fn a_boards_objects_read_in_order_within_their_sections_and_follow_edits() {
    let mut s = Session::new();
    ex(&mut s, "file.newBoard", json!({"name": "Ideas"}));
    let f = id(&ex(&mut s, "frame.create", json!({"x": 0, "y": -50, "width": 800, "height": 400, "name": "Plan"})));
    ex(&mut s, "object.convertToSection", json!({"ids": [f]}));
    // In the section: "Second" sits right of "First", a little higher.
    let second = id(&ex(&mut s, "board.sticky", json!({"x": 400, "y": 40, "text": "Second", "parent": f})));
    ex(&mut s, "board.sticky", json!({"x": 40, "y": 60, "text": "First", "parent": f}));
    // Outside it: a sticky to its right, then a shape and a code block below, and a connector.
    let right = ex(&mut s, "board.sticky", json!({"x": 1200, "y": 0, "text": "Right"}))["id"].clone();
    let below = ex(&mut s, "board.shape", json!({"x": 0, "y": 700, "shape": "diamond", "text": "Below"}))["id"].clone();
    ex(&mut s, "board.codeBlock", json!({"x": 600, "y": 700, "text": "let x = 1;"}));
    ex(&mut s, "board.connector", json!({"from": right, "to": below, "style": "straight"}));
    ex(&mut s, "select.set", json!({"ids": [below]}));

    let mut u = Ui::new(s);
    u.ctx.enable_accesskit();
    let t = tree(&mut u);
    let (section, region) = named(&t, "Plan");
    assert_eq!(region.role(), Role::Region, "a section is a region");
    assert_eq!(order(&t, *section, &["First", "Second", "Right"]), ["First", "Second"], "the section holds its stickies, left to right");
    let top = parent_of(&t, *section);
    assert_eq!(
        order(&t, top, &["Plan", "Right", "Below", "let x = 1;"]),
        ["Plan", "Right", "Below", "let x = 1;"],
        "rows top to bottom, each left to right"
    );

    let (_, shape) = named(&t, "Below");
    assert_eq!(shape.is_selected(), Some(true), "the selected shape says so");
    assert_eq!(named(&t, "Right").1.is_selected(), Some(false));
    assert_eq!(named(&t, "Right").1.role(), Role::Note);
    assert_eq!(named(&t, "let x = 1;").1.role(), Role::Code);
    let connector = t.iter().find(|(_, n)| n.role_description() == Some("Connector")).expect("the connector is read");
    let ends = connector.1.description().unwrap_or_default();
    assert!(ends.contains("Right") && ends.contains("Below"), "a connector says what it joins: {ends:?}");

    // Edits show in the next tree: new text, and a sticky moved ahead of the other.
    let text = figcraft_engine::board::text_of(u.app.session.doc().unwrap(), second).unwrap();
    u.app.run("text.set", json!({"id": text, "text": "Moved"})).unwrap();
    u.app.run("node.set", json!({"id": second, "props": {"x": 0, "y": 0}})).unwrap();
    let t = tree(&mut u);
    let (section, _) = named(&t, "Plan");
    assert!(!t.iter().any(|(_, n)| n.label() == Some("Second") && n.role() == Role::Note), "the old text is gone");
    assert_eq!(order(&t, *section, &["First", "Moved"]), ["Moved", "First"], "the moved sticky now reads first");
}
