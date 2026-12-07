//! The toolbar's Draw mode (#1749): the drawing tools each get their own button right after Move,
//! picking one keeps the toolbar in Draw mode, and Design puts the usual groups back.

use egui::accesskit::{Node, Role, Toggled};
use egui::{Pos2, pos2};
use figcraft_engine::Session;
use figcraft_engine::tools::ToolId;

use crate::RightTab;
use crate::layers_drag_tests::Ui;

/// The toolbar's buttons: label, middle, and whether it reads on.
fn buttons(u: &mut Ui) -> Vec<(String, Pos2, bool)> {
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let out = u.frame_output(vec![]);
    let nodes = out.platform_output.accesskit_update.expect("an AccessKit update").nodes;
    // The pill sits 12 above the canvas's bottom edge and is 48 tall.
    let pill = u.app.canvas.rect.max.y - 70.0;
    let on = |n: &Node| n.toggled() == Some(Toggled::True);
    nodes
        .iter()
        .map(|(_, n)| n)
        .filter(|n| n.role() == Role::Button)
        .filter_map(|n| {
            let b = n.bounds()?;
            let mid = pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32);
            (mid.y > pill).then(|| (n.label().unwrap_or_default().to_string(), mid, on(n)))
        })
        .collect()
}

/// The first button named `label`.
fn find(u: &mut Ui, label: &str) -> Option<(Pos2, bool)> {
    buttons(u).into_iter().find(|(l, _, _)| l == label).map(|(_, p, on)| (p, on))
}

fn on(u: &mut Ui, label: &str) -> bool {
    find(u, label).unwrap_or_else(|| panic!("no {label} button")).1
}

fn click(u: &mut Ui, label: &str) {
    let (p, _) = find(u, label).unwrap_or_else(|| panic!("no {label} button"));
    u.button(p, true);
    u.button(p, false);
    u.frame(vec![]);
}

/// How many toolbar buttons are named for a drawing tool.
fn drawing_buttons(u: &mut Ui) -> usize {
    buttons(u).iter().filter(|(l, _, _)| l == "Pen" || l == "Pencil").count()
}

#[test]
fn draw_mode_gives_each_drawing_tool_its_own_button_and_keeps_to_it() {
    let mut u = Ui::new(Session::new());
    assert!(drawing_buttons(&mut u) <= 1, "Design: the drawing tools share one button");
    click(&mut u, "Draw");
    assert_eq!(u.app.session.tool.tool, ToolId::Pencil);
    assert_eq!(drawing_buttons(&mut u), 2, "Draw: the Pen and the Pencil side by side");
    // They sit right after Move, the Pen before the Pencil.
    let x = |u: &mut Ui, l: &str| find(u, l).map(|(p, _)| p.x).unwrap();
    let (mv, pen, pencil, text) = (x(&mut u, "Move"), x(&mut u, "Pen"), x(&mut u, "Pencil"), x(&mut u, "Text"));
    assert!(mv < pen && pen < pencil && pencil < text, "{mv} {pen} {pencil} {text}");
    // Picking the Pen keeps Draw mode, and the Pen reads on.
    click(&mut u, "Pen");
    assert_eq!(u.app.session.tool.tool, ToolId::Pen);
    assert!(on(&mut u, "Draw"), "Draw is still the mode");
    assert!(on(&mut u, "Pen") && !on(&mut u, "Pencil"));
    assert_eq!(drawing_buttons(&mut u), 2);
    // Design puts the usual groups back.
    click(&mut u, "Design");
    assert!(!u.app.ui.draw_mode);
    assert_eq!(u.app.ui.right_tab, RightTab::Design);
    assert!(drawing_buttons(&mut u) <= 1);
    assert!(!on(&mut u, "Draw"));
}

/// Every button on screen: label and bounds.
fn all_buttons(u: &mut Ui) -> Vec<(String, egui::Rect)> {
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let out = u.frame_output(vec![]);
    let nodes = out.platform_output.accesskit_update.expect("an AccessKit update").nodes;
    nodes
        .iter()
        .map(|(_, n)| n)
        .filter(|n| n.role() == Role::Button)
        .filter_map(|n| {
            let b = n.bounds()?;
            Some((
                n.label().unwrap_or_default().to_string(),
                egui::Rect::from_min_max(pos2(b.x0 as f32, b.y0 as f32), pos2(b.x1 as f32, b.y1 as f32)),
            ))
        })
        .collect()
}

/// Draw mode's Pen and Pencil stand above the pill, a click on the part above it picks them, and
/// the Pencil's ink bar sits clear of them.
#[test]
fn draw_mode_drawing_tools_stand_above_the_pill_and_the_ink_bar_clears_them() {
    let mut u = Ui::new(Session::new());
    click(&mut u, "Draw");
    let all = all_buttons(&mut u);
    let get = |l: &str| all.iter().find(|(n, _)| n == l).map(|(_, r)| *r).unwrap_or_else(|| panic!("no {l} button"));
    let (mv, pen, pencil) = (get("Move"), get("Pen"), get("Pencil"));
    assert!(pen.min.y < mv.min.y && pencil.min.y < mv.min.y, "move {mv:?} pen {pen:?} pencil {pencil:?}");
    // The ink bar's controls (the Pencil is the tool) are all above the standing tools.
    let ink = get("Fine");
    assert!(ink.max.y <= pencil.min.y, "ink bar {ink:?} over the pencil {pencil:?}");
    // A click above the pill's buttons, on the standing Pen, picks it and keeps Draw mode.
    let p = pos2(pen.center().x, (pen.min.y + mv.min.y) / 2.0);
    u.button(p, true);
    u.button(p, false);
    u.frame(vec![]);
    assert_eq!(u.app.session.tool.tool, ToolId::Pen);
    assert!(on(&mut u, "Draw"));
}

#[test]
fn the_pencil_chosen_in_design_mode_stays_in_design_mode() {
    let mut u = Ui::new(Session::new());
    u.app.run("tool.set", serde_json::json!({"tool": "pencil"}));
    assert!(!on(&mut u, "Draw"));
    assert!(drawing_buttons(&mut u) <= 1);
    // Leaving Design for Prototype leaves Draw mode too.
    click(&mut u, "Draw");
    click(&mut u, "Prototype");
    assert!(!u.app.ui.draw_mode);
}
