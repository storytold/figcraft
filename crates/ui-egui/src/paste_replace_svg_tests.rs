//! Paste to replace with SVG another app copied (#2967): no paste event brings the text, so it's
//! read without holding up the window, and the replace waits for it.

use std::cell::RefCell;
use std::rc::Rc;
use std::task::Poll;

use figcraft_engine::Session;
use serde_json::json;

use crate::{FigApp, Services, TextFuture};

/// A clipboard whose text arrives only once the test hands it over.
struct Slow(Rc<RefCell<Option<String>>>);

impl Services for Slow {
    fn clipboard_read_text(&mut self) -> TextFuture {
        let text = self.0.clone();
        Box::pin(std::future::poll_fn(move |_| text.borrow_mut().take().map_or(Poll::Pending, |t| Poll::Ready(Some(t)))))
    }
}

#[test]
fn svg_from_another_app_replaces_the_selection_once_the_clipboard_answers() {
    let mut s = Session::new();
    let ours = s.execute("shape.ellipse", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap()["id"].clone();
    s.execute("edit.copy", &json!({"ids": [ours]})).unwrap();
    let old = s.execute("shape.rectangle", &json!({"x": 300, "y": 200, "width": 40, "height": 40})).unwrap()["id"].clone();
    s.execute("select.set", &json!({"ids": [old]})).unwrap();
    let clipboard = Rc::new(RefCell::new(None));
    let mut app = FigApp::new(s, Box::new(Slow(clipboard.clone())));
    let ctx = egui::Context::default();

    crate::menus::invoke(&mut app, "edit.pasteReplace");
    app.poll_dialog(&ctx);
    let old = figcraft_engine::params::id_of(&old).unwrap();
    assert!(app.session.doc().unwrap().node(old).is_some(), "waits for the clipboard, without blocking");

    *clipboard.borrow_mut() = Some(r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24"><path d="M0 0H24V24Z"/></svg>"##.into());
    app.poll_dialog(&ctx);
    let doc = app.session.doc().unwrap();
    assert!(doc.node(old).is_none(), "the SVG replaced the layer");
    let new = app.session.selection()[0];
    assert!(!doc.node(new).unwrap().children.is_empty(), "with the SVG's drawing");
}
