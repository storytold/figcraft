//! The Design panel's Markdown section (gap 31): placing a document puts the keyboard in its source
//! field, and what is typed there becomes the document's source and its layers.

use egui::{Event, pos2};
use figcraft_engine::{PointerEvent, PointerKind, Session};
use serde_json::json;

use crate::board_ui_tests::click;
use crate::layers_drag_tests::Ui;
use crate::markdown_panel::field_id;

#[test]
fn a_placed_document_takes_its_source_from_the_field() {
    let mut u = Ui::new(Session::new());
    u.app.run("tool.set", json!({"tool": "document"})).unwrap();
    for kind in [PointerKind::Down, PointerKind::Up] {
        u.app.session.pointer(&PointerEvent::at(kind, 300.0, 200.0, 1.0)).unwrap();
    }
    // As the canvas does after passing on its pointer events.
    u.app.handle_ui_requests();
    u.frame(vec![]);
    u.frame(vec![]);
    let [d] = u.app.session.selection()[..] else { panic!("the document is selected") };
    let editor = field_id(d).with("te");
    assert!(u.ctx.memory(|m| m.has_focus(editor)), "the source field takes the keyboard");
    u.frame(vec![Event::Text("# Rules\n\n- Short\n- Clear".into())]);
    // A click away on the canvas leaves the field, which writes the source.
    click(&mut u, pos2(900.0, 800.0));
    assert!(!u.ctx.memory(|m| m.has_focus(editor)));
    let doc = u.app.session.doc().unwrap();
    let n = doc.node(d).unwrap();
    assert_eq!(n.markdown.as_deref().map(String::as_str), Some("# Rules\n\n- Short\n- Clear"));
    assert_eq!(n.children.len(), 2, "a heading and a list");
}

#[test]
fn asking_for_the_source_opens_a_hidden_or_narrow_windows_panel() {
    for narrow in [false, true] {
        let mut u = Ui::new(Session::new());
        if narrow {
            u.screen = egui::vec2(600.0, 900.0);
        } else {
            u.app.run("view.toggleUi", json!({"on": true}));
        }
        u.frame(vec![]);
        let made = u.app.run("node.create", json!({"type": "document", "markdown": "# Notes"})).unwrap();
        let d = figcraft_engine::params::id_of(&made["id"]).unwrap();
        u.app.run("select.set", json!({"ids": [d]}));
        u.app.session.request_ui("document.editSource", json!({"id": d}));
        u.app.handle_ui_requests();
        u.frame(vec![]);
        u.frame(vec![]);
        assert!(u.ctx.memory(|m| m.has_focus(field_id(d).with("te"))), "narrow {narrow}: the source field is shown and takes the keyboard");
    }
}

#[test]
fn placing_a_document_reopens_the_sidebar_for_typing() {
    let mut u = Ui::new(Session::new());
    u.frame(vec![]);
    u.app.run("view.rightSidebar", json!({})).unwrap();
    u.frame(vec![]);
    assert!(u.app.ui.right_panel_rect.is_none());
    u.app.run("tool.set", json!({"tool": "document"})).unwrap();
    let at = pos2(490.0, 300.0);
    u.button(at, true);
    u.frame(vec![]);
    u.button(at, false);
    u.frame(vec![]);
    let d = u.app.session.selection()[0];
    assert!(u.ctx.memory(|m| m.has_focus(field_id(d).with("te"))));
    u.frame(vec![Event::Text("# Notes".into())]);
    click(&mut u, pos2(900.0, 800.0));
    assert_eq!(u.app.session.doc().unwrap().node(d).unwrap().markdown.as_deref().map(String::as_str), Some("# Notes"));
}
