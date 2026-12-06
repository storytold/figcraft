//! The eraser bar (#2641), drawn headless: while the Eraser is the tool, a bar above the toolbar
//! offers the stroke and point erasers, and for the point eraser its three sizes.

use egui::{Event, Id, LayerId, Modifiers, Order, PointerButton, Pos2, Rect};
use figcraft_engine::Session;
use figcraft_engine::board::{ERASER_SIZES, EraserMode};
use serde_json::json;

use crate::canvas::ink_bar::eraser_cell;
use crate::layers_drag_tests::Ui;

fn click(u: &mut Ui, p: Pos2) {
    for pressed in [true, false] {
        u.frame(vec![Event::PointerMoved(p), Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }]);
    }
    u.frame(vec![]);
}

/// Where the eraser bar shows, if it does.
fn eraser_bar(u: &Ui) -> Option<Rect> {
    let layer = LayerId::new(Order::Middle, Id::unique("eraser_bar"));
    u.ctx.memory(|m| m.areas().visible_last_frame(&layer)).then(|| u.ctx.memory(|m| m.area_rect(layer.id))).flatten()
}

#[test]
fn the_eraser_bar_picks_the_mode_and_the_point_erasers_size() {
    let mut s = Session::new();
    s.execute("file.newBoard", &json!({})).unwrap();
    let mut u = Ui::new(s);
    u.frame(vec![]);
    assert!(eraser_bar(&u).is_none(), "not with the Move tool");
    u.app.run("tool.eraser", json!({}));
    u.frame(vec![]);
    u.frame(vec![]);
    let stroke_bar = eraser_bar(&u).expect("the bar shows with the Eraser");
    assert!(stroke_bar.max.y < crate::toolbar::pill_rect(u.app.canvas.rect, crate::toolbar::bar_width(&u.app)).min.y, "above the toolbar");
    // The point eraser: the sizes join the bar.
    click(&mut u, eraser_cell(stroke_bar, 1).center());
    u.frame(vec![]);
    assert_eq!(u.app.session.tool.board.eraser, EraserMode::Point);
    let point_bar = eraser_bar(&u).expect("the bar");
    assert!(point_bar.width() > stroke_bar.width(), "wider with the sizes");
    click(&mut u, eraser_cell(point_bar, 4).center());
    assert_eq!(u.app.session.tool.board.eraser_size, ERASER_SIZES[2].1, "the large size");
    assert_eq!(u.app.session.ink_tip(figcraft_geom::Point::ZERO, 1.0).map(|t| t.1), Some(2.0 * ERASER_SIZES[2].1), "the tip as wide as it reaches");
    // Back to the stroke eraser.
    let point_bar = eraser_bar(&u).expect("the bar");
    click(&mut u, eraser_cell(point_bar, 0).center());
    assert_eq!(u.app.session.tool.board.eraser, EraserMode::Stroke);
    u.app.run("tool.set", json!({"tool": "move"}));
    u.frame(vec![]);
    u.frame(vec![]);
    assert!(eraser_bar(&u).is_none(), "gone with another tool");
}
