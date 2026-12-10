//! The pages list keeps its scroll position when the open page is deleted (#3022).

use egui::{Event, Modifiers, Pos2};
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::json;

use crate::layers_drag_tests::Ui;

/// 60 pages, the first open, with the list wheeled down to its end.
fn scrolled_to_the_end() -> (Ui, Vec<NodeId>) {
    let mut s = Session::new();
    let first = s.page().unwrap();
    for _ in 0..59 {
        s.execute("page.add", &json!({})).unwrap();
    }
    s.execute("page.select", &json!({"id": first})).unwrap();
    let pages = s.doc().unwrap().pages.clone();
    let mut u = Ui::new(s);
    let wheel = Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        source: egui::MouseWheelSource::Unknown,
        delta: egui::vec2(0.0, -400.0),
        phase: egui::TouchPhase::Move,
        modifiers: Modifiers::NONE,
    };
    for _ in 0..10 {
        u.frame(vec![Event::PointerMoved(Pos2::new(150.0, 200.0)), wheel.clone()]);
    }
    settle(&mut u);
    (u, pages)
}

fn settle(u: &mut Ui) {
    for _ in 0..60 {
        u.frame(vec![]);
    }
}

/// The page a click just under the pages header opens: the list's top row.
fn top_row(u: &mut Ui) -> NodeId {
    let p = Pos2::new(150.0, 200.0);
    u.frame(vec![Event::PointerMoved(p)]);
    for pressed in [true, false] {
        u.frame(vec![Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE }]);
    }
    u.app.session.page().unwrap()
}

#[test]
fn deleting_the_open_page_keeps_the_list_where_it_was() {
    let (mut u, pages) = scrolled_to_the_end();
    let gone = pages[pages.len() - 2];
    u.app.session.execute("page.select", &json!({"id": gone})).unwrap();
    settle(&mut u);
    crate::layers::delete_page(&mut u.app, gone);
    settle(&mut u);
    let top = top_row(&mut u);
    let at = pages.iter().position(|p| *p == top).unwrap();
    assert!(at > 30, "the list stayed near its end (top row: page {at})");
}
