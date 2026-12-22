//! Pasting a list on a mind map: with a node selected, or while typing in one, every line of a
//! pasted list becomes a topic (tab-indented lines too, which would otherwise make a table); one
//! line pastes as before.

use egui::Event;
use figcraft_doc::{BoardItem, Document, NodeId, NodeKind};
use figcraft_engine::Session;
use serde_json::json;

use crate::layers_drag_tests::Ui;
use crate::{FigApp, NoServices};

/// A board with a mind map on it: the session, the first node and its first child.
fn mind_map() -> (Session, NodeId, NodeId) {
    let mut s = Session::new();
    s.execute("file.newBoard", &json!({})).unwrap();
    let out = s.execute("board.mindMap", &json!({"x": 0, "y": 0})).unwrap();
    let id = |v: &serde_json::Value| NodeId(v.as_u64().unwrap());
    (s, id(&out["id"]), id(&out["children"][0]["id"]))
}

fn shape(s: &Session, node: NodeId) -> Vec<(String, usize)> {
    figcraft_engine::board::mind_outline(s.doc().unwrap(), node).into_iter().map(|r| (r.text, r.depth)).collect()
}

fn owned(v: &[(&str, usize)]) -> Vec<(String, usize)> {
    v.iter().map(|(t, d)| ((*t).to_string(), *d)).collect()
}

fn count(doc: &Document, is: impl Fn(&figcraft_doc::Node) -> bool) -> usize {
    doc.ids().filter(|i| doc.node(*i).is_some_and(&is)).count()
}

#[test]
fn a_list_pasted_on_a_selected_node_becomes_its_topics() {
    let (mut s, root, c0) = mind_map();
    s.execute("select.set", &json!({"ids": [c0]})).unwrap();
    let mut app = FigApp::new(s, Box::new(NoServices));
    crate::menus::paste(&mut app, Some("One\n\tOne a\nTwo\n"), None);
    let rows = shape(&app.session, root);
    assert_eq!(rows[..5], owned(&[("Topic", 0), ("Idea 1", 1), ("One", 2), ("One a", 3), ("Two", 2)])[..]);
    assert!(count(app.session.doc().unwrap(), |n| n.board == Some(BoardItem::Table)) == 0, "no table");
    assert_eq!(app.session.selection().len(), 3, "the new topics are selected");
}

#[test]
fn one_line_or_no_mind_map_node_pastes_as_before() {
    let (mut s, root, c0) = mind_map();
    s.execute("select.set", &json!({"ids": [c0]})).unwrap();
    let mut app = FigApp::new(s, Box::new(NoServices));
    let texts = |app: &FigApp| count(app.session.doc().unwrap(), |n| matches!(n.kind, NodeKind::Text(_)));
    let (before, rows) = (texts(&app), shape(&app.session, root));
    crate::menus::paste(&mut app, Some("Just one line\n"), None);
    assert_eq!((texts(&app), shape(&app.session, root)), (before + 1, rows.clone()), "a text layer, no topic");
    // Nothing selected: a list stays a text layer.
    app.session.execute("select.set", &json!({"ids": []})).unwrap();
    crate::menus::paste(&mut app, Some("first idea\nsecond idea"), None);
    assert_eq!((texts(&app), shape(&app.session, root)), (before + 2, rows));
}

#[test]
fn a_list_pasted_while_typing_in_a_node_goes_on_after_it() {
    let (mut s, root, c0) = mind_map();
    figcraft_engine::board::edit_text(&mut s, c0).unwrap();
    let mut u = Ui::new(s);
    u.frame(vec![Event::Paste("- Next\n- After that".into())]);
    let rows = shape(&u.app.session, root);
    assert_eq!(rows[..4], owned(&[("Topic", 0), ("Idea 1", 1), ("Next", 1), ("After that", 1)])[..]);
    // One line types into the node (over its text, which starting to type in it selects).
    let rows = shape(&u.app.session, root);
    let next = figcraft_engine::board::mind_outline(u.app.session.doc().unwrap(), root)[2].id;
    figcraft_engine::board::edit_text(&mut u.app.session, next).unwrap();
    u.frame(vec![Event::Paste("Renamed".into())]);
    let after = shape(&u.app.session, root);
    assert_eq!((after.len(), after[2].0.as_str()), (rows.len(), "Renamed"), "{after:?}");
}
