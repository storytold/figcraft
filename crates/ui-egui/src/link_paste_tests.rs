//! Pasting a web address (#2205): on a board it makes a link card at once (centred in the view, or
//! with Paste here its top-left at the point), and without the network a note says why there is no
//! preview; in a design file it stays a text layer. The bar over one card opens its page and reads its
//! preview again.

use std::sync::{Arc, Mutex};

use figcraft_doc::{BoardItem, Document, NodeId, NodeKind};
use figcraft_engine::Session;
use serde_json::json;

use crate::{FigApp, Services};

const URL: &str = "https://example.com/board-ideas";

/// Records every URL the app asks the platform to open.
#[derive(Default, Clone)]
struct Opened(Arc<Mutex<Vec<String>>>);

impl Services for Opened {
    fn open_url(&mut self, url: &str) {
        self.0.lock().unwrap().push(url.to_string());
    }
}

fn app(board: bool, services: Opened) -> FigApp {
    let mut s = Session::new();
    if board {
        s.execute("file.newBoard", &json!({})).unwrap();
    }
    FigApp::new(s, Box::new(services))
}

fn cards(doc: &Document) -> Vec<NodeId> {
    doc.ids().filter(|i| doc.node(*i).is_some_and(|n| matches!(n.board, Some(BoardItem::Link { .. })))).collect()
}

#[test]
fn a_web_address_pastes_as_a_link_card_on_a_board() {
    let mut app = app(true, Opened::default());
    crate::menus::paste(&mut app, Some(&format!("  {URL}\n")), None);
    let doc = app.session.doc().unwrap();
    let [card] = cards(doc)[..] else { panic!("one link card") };
    assert!(matches!(&doc.node(card).unwrap().board, Some(BoardItem::Link { url, .. }) if url == URL));
    assert_eq!(app.session.selection(), vec![card]);
    let view = app.session.ds().unwrap().view.clone();
    assert!((doc.world_bounds(card).unwrap().center().x - view.cx).abs() < 1.0, "centred in the view");
    // No network here: the card stays, and the note says why it has no preview.
    let note = app.ui.toast.as_ref().map(|(m, _)| m.clone()).unwrap_or_default();
    assert!(note.contains(figcraft_engine::live::NO_WEB), "{note}");

    crate::menus::paste(&mut app, Some(URL), Some((500.0, 700.0)));
    let doc = app.session.doc().unwrap();
    let placed = cards(doc).into_iter().find(|c| *c != card).expect("a second card");
    let b = doc.world_bounds(placed).unwrap();
    assert_eq!((b.x0, b.y0), (500.0, 700.0));
}

#[test]
fn a_web_address_stays_text_in_a_design_file_and_with_words_around_it() {
    let mut design = app(false, Opened::default());
    crate::menus::paste(&mut design, Some(URL), None);
    assert!(cards(design.session.doc().unwrap()).is_empty());
    let mut board = app(true, Opened::default());
    crate::menus::paste(&mut board, Some(&format!("see {URL}")), None);
    let doc = board.session.doc().unwrap();
    assert!(cards(doc).is_empty());
    assert!(doc.nodes().any(|n| matches!(&n.kind, NodeKind::Text(t) if t.characters.contains(URL))));
}

#[test]
fn the_bar_over_one_card_opens_its_page() {
    let mut s = Session::new();
    s.execute("file.newBoard", &json!({})).unwrap();
    s.execute("board.link", &json!({"url": URL, "x": 100, "y": 100})).unwrap();
    let opened = Opened::default();
    let mut u = crate::layers_drag_tests::Ui::new(s);
    u.app.services = Box::new(opened.clone());
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let tree = u.frame_output(vec![]).platform_output.accesskit_update.unwrap().nodes;
    let button = tree.into_iter().map(|(_, n)| n).find(|n| n.label() == Some("Open link")).expect("an Open link button");
    let b = button.bounds().unwrap();
    let at = egui::Pos2::new(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32);
    u.button(at, true);
    u.button(at, false);
    u.frame(vec![]);
    assert_eq!(*opened.0.lock().unwrap(), [URL]);
}

#[test]
fn the_bar_over_one_card_refreshes_its_preview() {
    let mut s = Session::new();
    s.execute("file.newBoard", &json!({})).unwrap();
    s.execute("board.link", &json!({"url": URL, "x": 100, "y": 100})).unwrap();
    let [card] = cards(s.doc().unwrap())[..] else { panic!("one link card") };
    let before = s.doc().unwrap().node(card).unwrap().clone();
    let mut u = crate::layers_drag_tests::Ui::new(s);
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let tree = u.frame_output(vec![]).platform_output.accesskit_update.unwrap().nodes;
    let button = tree.into_iter().map(|(_, n)| n).find(|n| n.label() == Some("Refresh preview")).expect("a Refresh preview button");
    let b = button.bounds().unwrap();
    let at = egui::Pos2::new(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32);
    u.button(at, true);
    u.button(at, false);
    u.frame(vec![]);
    // It read the page again: with no network here the note says why, and the card is as it was.
    let note = u.app.ui.toast.as_ref().map(|(m, _)| m.clone()).unwrap_or_default();
    assert!(note.contains(figcraft_engine::live::NO_WEB), "{note}");
    assert_eq!(u.app.session.doc().unwrap().node(card), Some(&before));
}
