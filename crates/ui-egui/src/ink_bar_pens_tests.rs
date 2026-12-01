//! The ink bar's widths and saved pens (#2641), drawn headless: a width dot sets the stroke
//! weight, the "+" cell saves the ink in hand as a pen, and a pen brings back its tool and ink.

use egui::{Event, Modifiers, PointerButton, Pos2, Rect, pos2};
use figcraft_engine::Session;
use figcraft_engine::ToolId;
use figcraft_engine::board::{MAX_PENS, ink_widths};
use serde_json::json;

use crate::layers_drag_tests::Ui;

fn click(u: &mut Ui, p: Pos2) {
    for pressed in [true, false] {
        u.frame(vec![Event::PointerMoved(p), Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }]);
    }
    u.frame(vec![]);
}

/// The box of the control named `label` in the AccessKit tree, if it shows.
fn bounds(u: &mut Ui, label: &str) -> Option<Rect> {
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let nodes = u.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update").nodes;
    let b = nodes.iter().find(|(_, n)| n.label() == Some(label))?.1.bounds()?;
    Some(Rect::from_min_max(pos2(b.x0 as f32, b.y0 as f32), pos2(b.x1 as f32, b.y1 as f32)))
}

/// The centre of the control named `label`, if it shows.
fn named(u: &mut Ui, label: &str) -> Option<Pos2> {
    bounds(u, label).map(|r| r.center())
}

#[test]
fn the_ink_bar_sets_a_width_and_saves_and_uses_pens() {
    let mut s = Session::new();
    s.execute("file.newBoard", &json!({})).unwrap();
    let mut u = Ui::new(s);
    u.app.run("tool.marker", json!({}));
    u.frame(vec![]);

    let thick = named(&mut u, "Thick").expect("the widths show");
    click(&mut u, thick);
    let weight = ink_widths(ToolId::Marker)[3];
    assert_eq!(u.app.session.tool.board.marker_weight, weight);

    u.app.run("tool.ink", json!({"color": "blue"}));
    let save = named(&mut u, "Save the current ink as a pen").expect("a free slot");
    click(&mut u, save);
    assert_eq!(u.app.session.prefs.ink_pens.len(), 1);

    // Another ink and tool; the pen brings the blue, thick Marker back.
    u.app.run("tool.ink", json!({"color": "red", "weight": 2}));
    u.app.run("tool.highlighter", json!({}));
    u.frame(vec![]);
    let pen = named(&mut u, "Pen 1: Marker").expect("the pen shows in the Highlighter's bar too");
    click(&mut u, pen);
    let tool = &u.app.session.tool;
    assert_eq!((tool.tool, tool.board.marker_weight), (ToolId::Marker, weight));
    assert_eq!(Some(tool.board.marker), u.app.session.prefs.ink_pens.first().map(|p| p.color));

    // Every slot taken: no cell to save another.
    for c in ["green", "violet"] {
        u.app.run("tool.ink", json!({"color": c}));
        u.app.run("tool.pens", json!({"save": true}));
    }
    assert_eq!(u.app.session.prefs.ink_pens.len(), MAX_PENS);
    assert!(named(&mut u, "Save the current ink as a pen").is_none());
}

/// Canvases too narrow for the bar in one row (two rows beside the panels, three on a phone):
/// every control stays whole on the canvas.
#[test]
fn a_narrow_canvas_keeps_every_ink_control_on_it() {
    let mut s = Session::new();
    s.execute("file.newBoard", &json!({})).unwrap();
    let mut u = Ui::new(s);
    u.app.run("tool.marker", json!({}));
    for c in ["red", "green", "violet"] {
        u.app.run("tool.ink", json!({"color": c}));
        u.app.run("tool.pens", json!({"save": true}));
    }
    for w in [800.0, 300.0] {
        u.screen = egui::vec2(w, 900.0);
        u.frame(vec![]);
        for label in ["Pen 1: Marker", "Pen 3: Marker", "Edit colour", "Extra fine", "Extra thick"] {
            let at = bounds(&mut u, label).unwrap_or_else(|| panic!("{label} shows"));
            assert!(u.app.canvas.rect.contains_rect(at), "{label} at {at:?}, off the {w} wide screen's canvas {:?}", u.app.canvas.rect);
        }
    }
}
