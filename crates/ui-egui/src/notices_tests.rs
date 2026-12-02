//! The tab bar's notifications (#2946), drawn headless: the bell names its unread count and opens
//! the list, a message's Copy puts its text on the clipboard, closing marks them read and Clear
//! all empties the list; the control channel does the same.

use egui::{Event, Modifiers, PointerButton, Pos2};
use figcraft_engine::Session;
use serde_json::json;

use crate::layers_drag_tests::Ui;
use crate::plugins_browse_tests::{centre, click, named};

fn at(u: &mut Ui, label: &str) -> Pos2 {
    centre(named(u, label).first().unwrap_or_else(|| panic!("{label} shows")))
}

#[test]
fn the_bell_lists_missed_messages_copies_one_and_clears_them() {
    let mut u = Ui::new(Session::new());
    u.app.run("file.new", json!({}));
    u.ctx.enable_accesskit();
    u.app.toast("First thing");
    u.app.toast("Second thing");
    u.frame(vec![]);

    let bell = at(&mut u, "Notifications, 2 unread");
    click(&mut u, bell);
    assert!(u.app.ui.notices.is_open());

    let copy = at(&mut u, "Copy");
    u.frame(vec![
        Event::PointerMoved(copy),
        Event::PointerButton { pos: copy, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE },
    ]);
    let up = Event::PointerButton { pos: copy, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE };
    let out = u.frame_output(vec![up]);
    assert!(
        out.platform_output.commands.contains(&egui::OutputCommand::CopyText("Second thing".into())),
        "the newest message's Copy copies its text"
    );

    // The bell again closes the list, and what it showed is read.
    click(&mut u, bell);
    assert!(!u.app.ui.notices.is_open());
    assert_eq!(u.app.ui.notices.unread(), 0);
    assert!(!named(&mut u, "Notifications").is_empty(), "with nothing unread the bell is named plainly");

    click(&mut u, bell);
    let clear = at(&mut u, "Clear all");
    click(&mut u, clear);
    assert_eq!(u.app.ui.notices.inspect()["items"], json!([]));
}

#[test]
fn the_control_channel_opens_closes_and_clears_the_list() {
    let mut u = Ui::new(Session::new());
    u.app.toast("Saved");
    let ctx = u.ctx.clone();
    let mut set = |u: &mut Ui, v| crate::control::handle(&mut u.app, &ctx, "ui.set", &json!({"notices": v}));
    let open = set(&mut u, json!(true)).unwrap();
    assert_eq!(open["notices"]["open"], json!(true));
    assert_eq!(open["notices"]["items"][0]["text"], json!("Saved"));
    let closed = set(&mut u, json!(false)).unwrap();
    assert_eq!(closed["notices"]["unread"], json!(0), "closing marks them read");
    assert!(set(&mut u, json!(3)).is_err(), "anything else is refused");
    let cleared = set(&mut u, json!("clear")).unwrap();
    assert_eq!(cleared["notices"]["items"], json!([]));
}
