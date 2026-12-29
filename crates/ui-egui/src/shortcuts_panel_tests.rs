//! The Keyboard shortcuts panel (#543): no title bar over its tabs; Close sits at the end of the tab
//! row and closes it. It opens at the bottom of the window, a drag on its background moves it, and
//! it never leaves the window.

use egui::{Rect, pos2, vec2};
use figcraft_engine::Session;

use crate::layers_drag_tests::Ui;
use crate::missing_fonts_tests::click_button;
use crate::shortcuts_panel::area_id;

#[test]
fn close_at_the_end_of_the_tab_row_closes_the_panel() {
    let mut u = Ui::new(Session::new());
    u.app.ui.shortcuts_panel = true;
    click_button(&mut u, "Close");
    assert!(!u.app.ui.shortcuts_panel, "Close shuts the panel");
}

fn opened() -> Ui {
    opened_in(vec2(1440.0, 900.0))
}

/// The panel open in a window `screen` big.
fn opened_in(screen: egui::Vec2) -> Ui {
    let mut u = Ui::new(Session::new());
    u.screen = screen;
    u.frame(vec![]);
    u.app.ui.shortcuts_panel = true;
    for _ in 0..3 {
        u.frame(vec![]);
    }
    u
}

fn panel(u: &Ui) -> Rect {
    u.ctx.memory(|m| m.area_rect(area_id())).expect("the panel is shown")
}

/// A point on the panel's own background: its margin above the tab row.
fn background(r: Rect) -> egui::Pos2 {
    r.min + vec2(r.width() / 2.0, 4.0)
}

#[test]
fn opens_at_the_bottom_of_the_window() {
    let u = opened();
    let r = panel(&u);
    let screen = Rect::from_min_size(egui::Pos2::ZERO, u.screen);
    assert!(screen.contains_rect(r), "{r:?} inside {screen:?}");
    assert!(r.center().y > screen.center().y, "{r:?} sits in the lower half");
    assert!(r.height() < screen.height() / 2.0, "{r:?} leaves most of the canvas in view");
}

#[test]
fn dragging_the_background_moves_the_panel() {
    let mut u = opened();
    let before = panel(&u);
    let from = background(before);
    let to = from + vec2(-200.0, -300.0);
    u.drag_to(from, to);
    u.button(to, false);
    u.frame(vec![]);
    let after = panel(&u);
    assert!(after.min.y < before.min.y - 100.0, "moved up: {before:?} -> {after:?}");
    assert!(after.min.x < before.min.x - 100.0, "moved left: {before:?} -> {after:?}");
    assert!(u.app.ui.shortcuts_panel, "a drag doesn't close it");
    // It stays where it was put.
    u.frame(vec![]);
    assert_eq!(panel(&u), after);
}

/// Where the control named `label` is drawn, from the accessibility tree.
fn control(u: &mut Ui, label: &str) -> Rect {
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let update = u.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update");
    let node = update.nodes.iter().map(|(_, n)| n).find(|n| n.label() == Some(label)).unwrap_or_else(|| panic!("no {label:?}"));
    let b = node.bounds().expect("bounds");
    Rect::from_min_max(pos2(b.x0 as f32, b.y0 as f32), pos2(b.x1 as f32, b.y1 as f32))
}

#[test]
fn in_a_small_window_the_panel_and_its_controls_stay_inside_it() {
    for size in [vec2(800.0, 600.0), vec2(480.0, 640.0), vec2(360.0, 640.0)] {
        let mut u = opened_in(size);
        let screen = Rect::from_min_size(egui::Pos2::ZERO, size).expand(0.5);
        let r = panel(&u);
        assert!(screen.contains_rect(r), "{size:?}: panel {r:?} inside the window");
        for label in ["Close", "Reset all"] {
            let c = control(&mut u, label);
            assert!(r.expand(0.5).contains_rect(c), "{size:?}: {label} {c:?} inside the panel {r:?}");
        }
        click_button(&mut u, "Close");
        assert!(!u.app.ui.shortcuts_panel, "{size:?}: Close still works");
    }
}

#[test]
fn a_drag_past_the_edge_keeps_the_panel_inside_the_window() {
    let mut u = opened();
    let screen = Rect::from_min_size(egui::Pos2::ZERO, u.screen);
    for to in [pos2(-2000.0, -2000.0), pos2(4000.0, 4000.0)] {
        let from = background(panel(&u));
        u.drag_to(from, to);
        u.button(to, false);
        u.frame(vec![]);
        let r = panel(&u);
        assert!(screen.expand(0.5).contains_rect(r), "{r:?} inside {screen:?} after a drag to {to:?}");
    }
}
