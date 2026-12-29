//! The full-window presenter's Options menu closes by itself (#380): Escape or a click outside it
//! only closes the menu, and the presentation and the prototype carry on as they were.

use egui::{Key, pos2};
use serde_json::json;

use crate::present_tab_tests::{click, open_options, presenting};
use crate::present_tests::{Ui, setup};

fn menu_open(u: &Ui) -> bool {
    egui::Popup::is_any_open(&u.ctx)
}

fn current(u: &Ui) -> serde_json::Value {
    u.app.inspect()["presenter"]["current"].clone()
}

#[test]
fn escape_or_a_click_outside_closes_the_options_menu_and_nothing_else() {
    let (mut u, a, ..) = setup();
    u.run("proto.present", json!({"start": a}));
    let stage = pos2(700.0, 500.0);

    open_options(&mut u);
    assert!(menu_open(&u), "the Options menu opens");
    u.key(stage, Key::Escape);
    u.frame(vec![]);
    assert!(!menu_open(&u) && presenting(&u), "Escape closes the menu, not the presentation");

    // While it is open the prototype takes neither keys nor clicks.
    open_options(&mut u);
    u.key(stage, Key::ArrowRight);
    assert_eq!(current(&u), json!(a), "the arrow didn't go to the next frame");
    click(&mut u, stage);
    assert!(!menu_open(&u) && presenting(&u), "a click outside closes the menu");
    assert_eq!(current(&u), json!(a));

    u.key(stage, Key::Escape);
    u.frame(vec![]);
    assert!(!presenting(&u), "with no menu open, Escape ends the presentation");
}
