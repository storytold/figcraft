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

#[test]
fn objects_in_groups_and_frames_read_with_the_board_and_say_when_selected() {
    let mut s = Session::new();
    ex(&mut s, "file.newBoard", json!({"name": "Ideas"}));
    let grouped = id(&ex(&mut s, "board.sticky", json!({"x": 0, "y": 0, "text": "Grouped"})));
    ex(&mut s, "object.group", json!({"ids": [grouped]}));
    let frame = id(&ex(&mut s, "frame.create", json!({"x": 400, "y": 0, "width": 400, "height": 400, "name": "Box"})));
    ex(&mut s, "board.shape", json!({"x": 50, "y": 50, "text": "Framed", "parent": frame}));
    ex(&mut s, "board.sticky", json!({"x": 0, "y": 600, "text": "After"}));
    ex(&mut s, "select.set", json!({"ids": [grouped]}));

    let mut u = Ui::new(s);
    u.ctx.enable_accesskit();
    let t = tree(&mut u);
    let (g, sticky) = named(&t, "Grouped");
    let (f, _) = named(&t, "Framed");
    let (a, _) = named(&t, "After");
    let top = parent_of(&t, *a);
    assert!(parent_of(&t, *g) == top && parent_of(&t, *f) == top, "a group's and a frame's objects read with the board");
    assert_eq!(order(&t, top, &["Grouped", "Framed", "After"]), ["Grouped", "Framed", "After"]);
    let said = sticky.description().unwrap_or_default();
    assert!(said.contains("selected"), "the selection is said, not only flagged: {said:?}");
    assert!(!named(&t, "After").1.description().unwrap_or_default().contains("selected"));
}

#[test]
fn a_tall_object_beside_two_rows_keeps_them_apart() {
    let mut s = Session::new();
    ex(&mut s, "file.newBoard", json!({"name": "Ideas"}));
    ex(&mut s, "board.shape", json!({"x": 0, "y": 0, "width": 100, "height": 1000, "text": "Tall"}));
    ex(&mut s, "board.sticky", json!({"x": 600, "y": 0, "text": "Upper"}));
    // Below "Upper" (a sticky is 200 high), but further left and above the tall shape's middle.
    ex(&mut s, "board.sticky", json!({"x": 300, "y": 400, "text": "Lower"}));

    let mut u = Ui::new(s);
    u.ctx.enable_accesskit();
    let t = tree(&mut u);
    let top = parent_of(&t, named(&t, "Tall").0);
    assert_eq!(order(&t, top, &["Tall", "Upper", "Lower"]), ["Tall", "Upper", "Lower"], "the upper sticky reads before the lower one");
}

#[test]
fn hidden_text_is_not_read() {
    let mut s = Session::new();
    ex(&mut s, "file.newBoard", json!({"name": "Ideas"}));
    let secret = ex(&mut s, "board.sticky", json!({"x": 0, "y": 0, "text": "Secret"}));
    let (sticky, text) = (secret["id"].clone(), secret["text"].clone());
    ex(&mut s, "node.set", json!({"id": text, "props": {"visible": false}}));
    let f = id(&ex(&mut s, "frame.create", json!({"x": 0, "y": 400, "width": 400, "height": 400, "name": "Folded"})));
    ex(&mut s, "object.convertToSection", json!({"ids": [f]}));
    let inside = ex(&mut s, "board.sticky", json!({"x": 40, "y": 440, "text": "Tucked", "parent": f}))["id"].clone();
    ex(&mut s, "board.connector", json!({"from": sticky, "to": inside, "style": "straight"}));
    ex(&mut s, "node.set", json!({"ids": [f], "props": {"sectionContentsHidden": true}}));

    let mut u = Ui::new(s);
    u.ctx.enable_accesskit();
    let t = tree(&mut u);
    let said = |n: &Node| format!("{:?} {:?}", n.label(), n.description());
    assert!(
        !t.iter().filter(|(_, n)| n.role() != Role::TreeItem).any(|(_, n)| said(n).contains("Secret") || said(n).contains("Tucked")),
        "hidden text isn't read"
    );
    assert!(t.iter().any(|(_, n)| n.role() == Role::Note && n.label() == Some("Sticky note")), "a sticky with hidden text is read as a sticky");
}

#[test]
fn a_fanned_stacks_notes_read_in_order() {
    let mut s = Session::new();
    ex(&mut s, "file.newBoard", json!({"name": "Ideas"}));
    let notes: Vec<Value> = ["One", "Two", "Three"]
        .iter()
        .enumerate()
        .map(|(i, t)| ex(&mut s, "board.sticky", json!({"x": 0, "y": i * 400, "text": t}))["id"].clone())
        .collect();
    let k = ex(&mut s, "board.stack", json!({"ids": notes}))["id"].clone();
    ex(&mut s, "board.stackLayout", json!({"id": k, "layout": "fan"}));

    let mut u = Ui::new(s);
    u.ctx.enable_accesskit();
    let t = tree(&mut u);
    let top = parent_of(&t, named(&t, "One").0);
    assert_eq!(order(&t, top, &["One", "Two", "Three"]), ["One", "Two", "Three"], "a stack's notes are read, left to right");
}

#[test]
fn a_locked_containers_objects_say_locked_and_clipped_ones_are_not_read() {
    let mut s = Session::new();
    ex(&mut s, "file.newBoard", json!({"name": "Ideas"}));
    let f = ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 400, "height": 400, "name": "Box"}))["id"].clone();
    ex(&mut s, "board.sticky", json!({"x": 40, "y": 40, "text": "Inside", "parent": f}));
    let out = ex(&mut s, "board.sticky", json!({"x": 40, "y": 40, "text": "Outside", "parent": f}))["id"].clone();
    ex(&mut s, "node.set", json!({"id": out, "props": {"x": 1000, "y": 1000}}));
    ex(&mut s, "board.connector", json!({"from": {"x": 2000, "y": 0}, "to": out, "style": "straight", "label": "Link"}));
    ex(&mut s, "node.set", json!({"ids": [f], "props": {"clip": true, "locked": true}}));

    let mut u = Ui::new(s);
    u.ctx.enable_accesskit();
    let t = tree(&mut u);
    let said = named(&t, "Inside").1.description().unwrap_or_default();
    assert!(said.contains("locked"), "a locked frame's sticky is locked too: {said:?}");
    assert!(!t.iter().any(|(_, n)| n.label() == Some("Outside") && n.role() == Role::Note), "a sticky clipped away isn't read");
    let ends = named(&t, "Link").1.description().unwrap_or_default();
    assert!(!ends.contains("Outside"), "a connector doesn't read a clipped-away end's text: {ends:?}");
}

#[test]
fn level_connectors_read_left_to_right() {
    let mut s = Session::new();
    ex(&mut s, "file.newBoard", json!({"name": "Ideas"}));
    // The right one first, so creation order alone would read it first.
    ex(&mut s, "board.connector", json!({"from": {"x": 600, "y": 100}, "to": {"x": 900, "y": 100}, "style": "straight", "label": "East"}));
    ex(&mut s, "board.connector", json!({"from": {"x": 0, "y": 100}, "to": {"x": 300, "y": 100}, "style": "straight", "label": "West"}));

    let mut u = Ui::new(s);
    u.ctx.enable_accesskit();
    let t = tree(&mut u);
    let top = parent_of(&t, named(&t, "West").0);
    assert_eq!(order(&t, top, &["West", "East"]), ["West", "East"]);
}
