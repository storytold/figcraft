//! Redraw layers while dragging turned off (#1569): a move shows the layers where they were and
//! asks for no render while it lasts; only the selection outline follows the pointer, and the
//! layers are drawn at their new place once the drag ends.

use std::sync::Arc;

use egui::{Key, Modifiers, vec2};
use figcraft_engine::Session;
use serde_json::json;

use crate::canvas_drag_tests::{drag_frames, frame_with_child, settle};
use crate::layers_drag_tests::Ui;
use crate::shortcut_keys_tests::{cmd, press};

#[test]
fn with_redraw_off_a_move_keeps_the_image_of_where_the_layers_were_until_it_ends() {
    let (mut u, _f, p) = frame_with_child(false);
    u.app.run("pref.liveDrag", json!({"on": false}));
    u.button(p, true);
    drag_frames(&mut u, p, 4);
    let ds = u.app.session.ds().unwrap();
    let (base, (dx, dy)) = crate::selection_cache::moved(ds).expect("a plain move");
    assert!(dx > 0.0 && dy > 0.0, "the outline follows the pointer");
    assert!(!Arc::ptr_eq(&base, &ds.doc), "the document moved the layer");
    assert_eq!(u.app.canvas.submitted_doc(), Some(Arc::as_ptr(&base) as usize), "the canvas shows where the layers were");
    assert_eq!(u.app.canvas.submitted_skip(), Some(&[][..]), "nothing is left out of it");
    assert!(u.app.canvas.sprite_rect(&u.app).is_none(), "no sprite moves the layers either");
    // Later moves ask the worker for nothing.
    settle(&mut u);
    for k in 5..9 {
        u.frame(vec![egui::Event::PointerMoved(p + vec2(k as f32 * 7.0, k as f32 * 3.0))]);
        assert!(!u.app.worker.as_ref().is_some_and(|w| w.in_flight()), "no render for a move");
    }
    u.button(p + vec2(56.0, 24.0), false);
    u.frame(vec![]);
    let doc = u.app.session.ds().unwrap().doc.clone();
    assert!(!Arc::ptr_eq(&doc, &base), "the move is kept");
    assert_eq!(u.app.canvas.submitted_doc(), Some(Arc::as_ptr(&doc) as usize), "the layers are drawn at their new place");
}

#[test]
fn shift_cmd_d_turns_redrawing_while_dragging_off_and_on_and_says_which() {
    let mut u = Ui::new(Session::new());
    let toast = |u: &Ui| u.app.ui.toast.as_ref().map(|t| t.0.clone()).unwrap_or_default();
    assert!(u.app.session.prefs.live_drag, "on by default");
    press(&mut u, Key::D, cmd() | Modifiers::SHIFT);
    assert!(!u.app.session.prefs.live_drag);
    assert!(toast(&u).contains("off"), "{}", toast(&u));
    press(&mut u, Key::D, cmd() | Modifiers::SHIFT);
    assert!(u.app.session.prefs.live_drag);
    assert!(toast(&u).ends_with("on"), "{}", toast(&u));
}
