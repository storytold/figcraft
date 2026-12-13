//! The window that only presents (the browser build's `#present=` entry): the file opens straight
//! into the presenter at the frame asked for, nothing leaves the presenter or changes the file, and
//! when there is nothing to present the window says why.

use egui::{Event, Key, Modifiers, Pos2, pos2};
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::{Value, json};

use crate::present_tests::{Ui, id};

const MIDDLE: Pos2 = pos2(720.0, 450.0);

/// A file with frames A and B, side by side.
fn two_frames() -> (Vec<u8>, NodeId, NodeId) {
    let mut s = Session::new();
    let mut frame = |name: &str, x: f64| {
        id(&s.execute("node.create", &json!({"type": "frame", "name": name, "x": x, "y": 0, "width": 200, "height": 200})).unwrap())
    };
    let (a, b) = (frame("A", 0.0), frame("B", 300.0));
    s.execute("select.set", &json!({"ids": []})).unwrap();
    (figcraft_engine::cmd::file::file_bytes(s.ds().unwrap()).unwrap(), a, b)
}

/// A window that only presents the file whose contents arrive as `contents`, from frame `start`.
fn viewer(contents: Result<Vec<u8>, String>, start: Option<&str>) -> Ui {
    let mut u = Ui::new(Session::empty());
    crate::view_only::open(&mut u.app, "Proto.figcraft", Box::pin(std::future::ready(contents)), start.map(str::to_string));
    u.frames(8, Vec::new);
    u
}

fn current(u: &Ui) -> Value {
    u.app.inspect()["presenter"]["current"].clone()
}

fn note(u: &Ui) -> String {
    u.app.inspect()["viewOnly"]["note"].as_str().unwrap_or_default().to_string()
}

/// The labels on screen.
fn labels(u: &mut Ui) -> Vec<String> {
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let update = u.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update");
    update.nodes.into_iter().filter_map(|(_, n)| n.label().map(str::to_string)).collect()
}

fn press(u: &mut Ui, key: Key, modifiers: Modifiers) {
    let k = |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
    u.frame(vec![Event::PointerMoved(MIDDLE), k(true), k(false)]);
}

#[test]
fn the_file_opens_straight_into_the_presenter_and_stays_there() {
    let (bytes, _, b) = two_frames();
    let start = b.0.to_string();
    let mut u = viewer(Ok(bytes), Some(&start));
    assert_eq!(current(&u), json!(b), "at the frame the address names");
    assert!(note(&u).is_empty());
    let shown = labels(&mut u);
    assert!(shown.iter().any(|l| l.starts_with("Inspect")) && shown.iter().any(|l| l == "Next frame"), "the player's bars: {shown:?}");
    assert!(!shown.iter().any(|l| l.starts_with("Show comments")), "no comments: {shown:?}");
    assert!(!shown.iter().any(|l| l.starts_with("No device")), "no device choice: {shown:?}");
    press(&mut u, Key::Escape, Modifiers::NONE);
    press(&mut u, Key::W, Modifiers::COMMAND);
    assert_eq!(current(&u), json!(b), "Escape and Cmd/Ctrl+W don't leave the presenter");
    for modifiers in [Modifiers::NONE, Modifiers::SHIFT] {
        press(&mut u, Key::C, modifiers);
    }
    assert_eq!(u.app.inspect()["presentOptions"]["comments"], json!(false), "C and Shift+C don't start commenting");
    assert!(!u.app.session.ds().unwrap().is_dirty(), "nothing changed the file");
}

#[test]
fn a_frame_the_file_lacks_starts_where_present_starts() {
    let (bytes, a, _) = two_frames();
    for start in ["999999", "not-a-frame"] {
        let u = viewer(Ok(bytes.clone()), Some(start));
        assert_eq!(current(&u), json!(a), "{start}");
        assert!(u.app.ui.last_error.as_deref().is_some_and(|e| e.contains(start)), "the user is told: {:?}", u.app.ui.last_error);
    }
}

#[test]
fn without_a_file_or_a_frame_the_window_says_why() {
    let u = viewer(Err("Couldn't download Proto.figcraft: 404 Not Found".into()), None);
    assert!(u.app.ui.present.is_none());
    assert!(note(&u).contains("Proto.figcraft"), "{}", note(&u));
    assert_eq!(u.app.ui.last_error.as_deref(), Some("Couldn't download Proto.figcraft: 404 Not Found"), "the reason shows too");

    let empty = figcraft_engine::cmd::file::file_bytes(Session::new().ds().unwrap()).unwrap();
    let u = viewer(Ok(empty), None);
    assert!(u.app.ui.present.is_none());
    assert!(!note(&u).is_empty(), "a file with no frame has nothing to present");
}
