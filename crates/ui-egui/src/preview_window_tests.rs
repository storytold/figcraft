//! The preview pane in an OS window of its own (#1592): its pop-out button sits next to Close
//! where the app can open another window, the same prototype keeps playing in it, and a
//! one-window build keeps the pane over the canvas.

use egui::{Event, pos2};
use serde_json::json;

use crate::present_tab_tests::{click, presenting};
use crate::present_tests::{Ui, setup};

fn windowed(u: &Ui) -> bool {
    u.app.inspect()["previewWindow"] == json!(true)
}

/// Click the second button from the right of the pane's bar (24 wide, 6 from the edge, 2 apart),
/// the pointer over it first.
fn click_second_button(u: &mut Ui) {
    let r = u.pane();
    let at = pos2(r.max.x - 6.0 - 24.0 - 2.0 - 12.0, r.min.y + 18.0);
    u.frame(vec![Event::PointerMoved(at)]);
    click(u, at);
}

#[test]
fn the_pane_pops_out_and_back_where_the_app_has_windows() {
    let (mut u, a, _, _) = setup();
    u.ctx.set_embed_viewports(false);
    u.run("proto.preview", json!({}));
    assert!(!windowed(&u));
    click_second_button(&mut u);
    assert!(windowed(&u), "the pop-out button sits next to Close");
    assert!(!presenting(&u));
    assert_eq!(u.preview()["current"], json!(a), "the same prototype keeps playing");
    u.frames(2, Vec::new);
    assert!(windowed(&u) && u.app.ui.preview.is_some());
    // Back over the canvas through the control channel, then straight into a window by command.
    crate::control::handle(&mut u.app, &u.ctx, "ui.set", &json!({"previewWindow": false})).unwrap();
    assert!(!windowed(&u));
    u.run("proto.preview", json!({"window": true}));
    assert!(windowed(&u));
    u.run("proto.closePreview", json!({}));
    assert!(crate::control::handle(&mut u.app, &u.ctx, "ui.set", &json!({"previewWindow": true})).is_err(), "no preview is open");
}

#[test]
fn a_one_window_build_has_no_pop_out_button() {
    let (mut u, _, _, _) = setup();
    u.run("proto.preview", json!({}));
    click_second_button(&mut u);
    assert!(presenting(&u), "the second button is Present: no pop-out button before it");
    assert!(!windowed(&u));
}
