//! Dragging a glass pane (#2853): it moves as a sprite with the outline every frame, the canvas
//! renders nothing while it moves, and the sprite's texture catches up with where it is, rendered
//! again over what lies under it there.

use std::time::Duration;

use egui::{Event, vec2};
use figcraft_engine::Session;
use serde_json::json;

use crate::canvas_drag_tests::{drag_frames, settle};
use crate::layers_drag_tests::Ui;

#[test]
fn a_dragged_glass_pane_is_rendered_again_where_it_is_without_a_canvas_render() {
    let mut s = Session::new();
    let id = |v: serde_json::Value| figcraft_engine::params::id_of(&v["id"]).unwrap();
    for (i, fill) in ["#e03030", "#2040e0", "#20c060", "#f0c830"].iter().enumerate() {
        s.execute("shape.rectangle", &json!({"x": 60 * i, "y": 0, "width": 60, "height": 400, "props": {"fill": fill}})).unwrap();
    }
    let pane = id(s.execute("shape.rectangle", &json!({"x": 40, "y": 100, "width": 160, "height": 100})).unwrap());
    s.execute("node.set", &json!({"ids": [pane], "effects": [{"type": "glass"}]})).unwrap();
    s.execute("select.set", &json!({"ids": [pane]})).unwrap();
    let mut u = Ui::new(s);
    settle(&mut u);
    let p = u.app.to_screen(120.0, 150.0);
    u.button(p, true);
    drag_frames(&mut u, p, 4);
    assert_eq!(u.app.canvas.submitted_skip(), Some(&[pane][..]), "the base render leaves the pane out");
    settle(&mut u);
    let base = u.app.canvas.submitted_skip().map(<[_]>::to_vec);
    let moved = |u: &Ui| crate::selection_cache::moved(u.app.session.ds().unwrap()).expect("a plain move").1;
    // Held still, the texture catches up with where the pane is (a few seconds at most).
    let caught_up = |u: &mut Ui| {
        for _ in 0..300 {
            u.frame(vec![]);
            if u.app.canvas.sprite_shown_shift(&u.app) == Some(moved(u)) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    };
    assert!(caught_up(&mut u), "the texture shows the pane where it is");
    let first = moved(&u);
    u.frame(vec![Event::PointerMoved(p + vec2(70.0, 20.0))]);
    assert_ne!(moved(&u), first, "the pane moved on");
    assert!(caught_up(&mut u), "and the texture follows it");
    assert_eq!(u.app.canvas.submitted_skip().map(<[_]>::to_vec), base, "no canvas render for a move");
    assert!(!u.app.worker.as_ref().is_some_and(|w| w.in_flight()), "nothing for the worker to render");
    u.button(p + vec2(70.0, 20.0), false);
}
