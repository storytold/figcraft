//! Paste to replace with SVG another app copied (#2967): no paste event brings the text, so it's
//! read without holding up the window, and the replace waits for it.

use std::cell::RefCell;
use std::rc::Rc;
use std::task::Poll;

use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::json;

use crate::{FigApp, Services, TextFuture};

/// What the clipboard answers once the test hands it over: `Err` for a read that failed.
type Answer = Rc<RefCell<Option<Result<Option<String>, ()>>>>;

struct Slow(Answer);

impl Services for Slow {
    fn clipboard_read_text(&mut self) -> TextFuture {
        let answer = self.0.clone();
        Box::pin(std::future::poll_fn(move |_| answer.borrow_mut().take().map_or(Poll::Pending, Poll::Ready)))
    }
}

const SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24"><path d="M0 0H24V24Z"/></svg>"##;

/// Our copied ellipse, then two rectangles with the first selected and Paste to replace asked.
fn asked() -> (FigApp, Answer, NodeId, NodeId) {
    let mut s = Session::new();
    let id = |s: &mut Session, cmd: &str, x: i32| {
        figcraft_engine::params::id_of(&s.execute(cmd, &json!({"x": x, "y": 0, "width": 40, "height": 40})).unwrap()["id"]).unwrap()
    };
    let ours = id(&mut s, "shape.ellipse", 0);
    s.execute("edit.copy", &json!({"ids": [ours]})).unwrap();
    let (chosen, other) = (id(&mut s, "shape.rectangle", 300), id(&mut s, "shape.rectangle", 600));
    s.set_selection(vec![chosen]);
    let answer = Answer::default();
    let mut app = FigApp::new(s, Box::new(Slow(answer.clone())));
    crate::menus::invoke(&mut app, "edit.pasteReplace");
    app.poll_dialog(&egui::Context::default());
    (app, answer, chosen, other)
}

#[test]
fn svg_from_another_app_replaces_the_layer_chosen_once_the_clipboard_answers() {
    let (mut app, answer, chosen, other) = asked();
    assert!(app.session.doc().unwrap().node(chosen).is_some(), "waits for the clipboard, without blocking");
    // Another layer selected while the clipboard is read: the one chosen is still the one replaced.
    app.session.set_selection(vec![other]);
    *answer.borrow_mut() = Some(Ok(Some(SVG.into())));
    app.poll_dialog(&egui::Context::default());
    let doc = app.session.doc().unwrap();
    assert!(doc.node(chosen).is_none(), "the SVG replaced the layer chosen");
    assert!(doc.node(other).is_some(), "and not the one selected since");
    let new = app.session.selection()[0];
    assert!(!doc.node(new).unwrap().children.is_empty(), "with the SVG's drawing");
}

#[test]
fn a_clipboard_that_cant_be_read_replaces_nothing_and_says_so() {
    let (mut app, answer, chosen, _) = asked();
    *answer.borrow_mut() = Some(Err(()));
    app.poll_dialog(&egui::Context::default());
    assert!(app.session.doc().unwrap().node(chosen).is_some(), "not replaced with our older copy");
    assert!(app.ui.toast.is_some(), "the user is told");
}

#[test]
fn what_the_svg_import_left_out_is_reported_after_the_replace() {
    // A rotated repeating pattern can't be placed: the import notes it, and the replace shows the note.
    let pattern = r#"<pattern id="p" patternUnits="userSpaceOnUse" width="10" height="10" patternTransform="rotate(30)">"#;
    let open = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">"#;
    let svg = format!(r##"{open}<defs>{pattern}<rect width="5" height="5"/></pattern></defs><rect width="100" height="100" fill="url(#p)"/></svg>"##);
    let (mut app, answer, chosen, _) = asked();
    assert!(app.ui.import_report.is_none());
    *answer.borrow_mut() = Some(Ok(Some(svg)));
    app.poll_dialog(&egui::Context::default());
    assert!(app.session.doc().unwrap().node(chosen).is_none(), "the SVG replaced the layer");
    assert!(app.ui.import_report.is_some(), "the omitted fill is reported");
}
