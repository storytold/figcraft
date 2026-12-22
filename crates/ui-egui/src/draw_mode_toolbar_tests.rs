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

/// Where the toolbar reaches the Help button's corner, Help moves above the standing tools too, not
/// only above the pill: a click at the top of the Pen or the Pencil picks it, at any window width,
/// mirrored or not.
#[test]
fn help_keeps_clear_of_the_standing_tools() {
    for mirrored in [false, true] {
        for width in (856..=1000).step_by(8) {
            let mut u = Ui::new(Session::new());
            u.app.ui.mirrored = mirrored;
            u.screen = egui::vec2(width as f32, 900.0);
            click(&mut u, "Draw");
            for (label, tool) in [("Pen", ToolId::Pen), ("Pencil", ToolId::Pencil)] {
                let all = all_buttons(&mut u);
                let r = all.iter().find(|(n, _)| n == label).map(|(_, r)| *r).unwrap_or_else(|| panic!("no {label} button"));
                let p = pos2(r.center().x, r.min.y + 2.0);
                u.button(p, true);
                u.button(p, false);
                u.frame(vec![]);
                assert_eq!(u.app.session.tool.tool, tool, "mirrored: {mirrored}, {width} wide: the top of the {label} at {p:?}");
            }
        }
    }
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

/// A standing tool's outline reads against the pill as a control's edge should (3:1), chosen or
/// not, in both themes: its body's fill (the field colour, or the accent on a light pill) doesn't.
#[test]
fn a_standing_tool_outline_reads_against_the_pill_chosen_or_not() {
    let color = |x: egui::Color32| figcraft_color::Color::from_rgba8(x.r(), x.g(), x.b(), 255);
    for t in [crate::theme::Tokens::light(), crate::theme::Tokens::dark()] {
        for active in [false, true] {
            let ratio = color(crate::toolbar::stand_edge(&t, active)).contrast(color(t.panel));
            assert!(ratio >= 3.0, "outline contrast {ratio:.2}:1 (chosen: {active})");
        }
    }
}

/// The colours painted in the Pencil's column above the pill, Draw mode's Pencil chosen.
fn pencil_colours(u: &mut Ui) -> Vec<egui::Color32> {
    let all = all_buttons(u);
    let (_, pencil) = all.into_iter().find(|(l, _)| l == "Pencil").expect("the Pencil shows");
    let out = u.frame_output(vec![]);
    out.shapes
        .iter()
        .filter(|c| {
            let b = c.shape.visual_bounding_rect();
            b.width() <= pencil.width() && b.intersects(pencil)
        })
        .filter_map(|c| match &c.shape {
            egui::Shape::Path(p) => Some(p.fill),
            _ => None,
        })
        .collect()
}

/// The Pencil's lead shows its ink. The automatic ink is black or white by what it draws on, not
/// by the interface's theme, so its lead shows both in either theme; a chosen colour shows itself.
#[test]
fn the_pencils_lead_shows_both_automatic_colours_or_the_chosen_one() {
    let mut u = Ui::new(Session::new());
    click(&mut u, "Draw");
    let black = crate::theme::c32(figcraft_engine::tools::PENCIL_STROKE.0);
    for theme in ["light", "dark"] {
        u.app.session.prefs.theme = theme.into();
        u.frame(vec![]);
        let shown = pencil_colours(&mut u);
        assert!(shown.contains(&black) && shown.contains(&egui::Color32::WHITE), "{theme}: {shown:?}");
    }
    u.app.run("tool.ink", serde_json::json!({"color": "red"}));
    let ink = u.app.session.tool.ink(ToolId::Pencil).and_then(|i| i.color).map(crate::theme::c32).expect("a chosen ink");
    let shown = pencil_colours(&mut u);
    assert!(shown.contains(&ink), "a chosen ink {ink:?}: {shown:?}");
}

/// On a canvas narrower than Draw mode's toolbar, a swipe that starts on a standing tool slides
/// the toolbar as one on any other button does, without picking the tool or drawing.
#[test]
fn a_swipe_starting_on_a_standing_tool_scrolls_a_narrow_toolbar() {
    let mut u = Ui::new(Session::new());
    click(&mut u, "Draw");
    u.screen = egui::vec2(420.0, 900.0);
    u.frame(vec![]);
    u.frame(vec![]);
    assert!(crate::toolbar::bar_width(&u.app) > u.screen.x, "the toolbar overflows the window");
    let pen = find(&mut u, "Pen").expect("the Pen shows").0;
    let to = pen - egui::vec2(80.0, 0.0);
    u.drag_to(pen, to);
    u.button(to, false);
    u.frame(vec![]);
    let after = find(&mut u, "Pen").expect("the Pen still shows").0;
    assert!(after.x < pen.x, "the toolbar slid: Pen at {} before, {} after", pen.x, after.x);
    assert_eq!(u.app.session.tool.tool, ToolId::Pencil, "the swipe picked nothing");
    let layers = u.app.session.doc().unwrap().node(u.app.session.page().unwrap()).unwrap().children.len();
    assert_eq!(layers, 0, "the swipe drew nothing");
}

/// Zoom to selection keeps clear of Draw mode's standing tools, which reach above the pill.
#[test]
fn draw_modes_standing_tools_widen_the_strip_zoom_keeps_clear_of() {
    let mut u = Ui::new(Session::new());
    let inset = |u: &mut Ui| {
        u.frame(vec![]);
        u.app.session.ds().unwrap().view.bottom_inset
    };
    let design = inset(&mut u);
    click(&mut u, "Draw");
    let draw = inset(&mut u);
    assert!(draw > design, "Draw {draw} vs Design {design}");
    // The top of the strip is above the standing tools' tallest point.
    let pen = all_buttons(&mut u).into_iter().find(|(l, _)| l == "Pen").expect("the Pen shows").1;
    assert!(f64::from(u.app.canvas.rect.max.y - pen.min.y) <= draw + 0.5, "Pen top {pen:?} under the strip {draw}");
}

/// The standing tools are painted above the pill, not only reachable there: their pictures are
/// visible (inside their clip) over the pill's top edge, below the ink bar, in both themes.
#[test]
fn draw_modes_standing_tools_are_painted_above_the_pill() {
    let mut u = Ui::new(Session::new());
    click(&mut u, "Draw");
    for (name, theme) in [("light", crate::theme::Tokens::light()), ("dark", crate::theme::Tokens::dark())] {
        u.app.session.prefs.theme = name.into();
        u.frame(vec![]);
        let all = all_buttons(&mut u);
        assert!(crate::theme::Tokens::get(&u.ctx) == theme, "the theme took");
        let get = |l: &str| all.iter().find(|(n, _)| n == l).map(|(_, r)| *r).unwrap_or_else(|| panic!("no {l} button"));
        let (mv, pen, pencil) = (get("Move"), get("Pen"), get("Pencil"));
        // The pill's top: the Move button sits in its middle, 8 below it.
        let top = mv.min.y - 8.0;
        let out = u.frame_output(vec![]);
        for tool in [pen, pencil] {
            // Between the tool's own top (the ink bar ends above it) and the pill's top edge, clear
            // of the pill's shadow, which reaches a few points above that edge.
            let band = egui::Rect::from_min_max(pos2(tool.min.x, tool.min.y + 1.0), pos2(tool.max.x, top - 4.0));
            // The tool's own parts: no wider than its button (the canvas's background is behind it).
            let shown = out.shapes.iter().any(|c| {
                let b = c.shape.visual_bounding_rect();
                b.width() <= tool.width() && b.intersect(c.clip_rect).intersects(band)
            });
            assert!(shown, "nothing visible above the pill at {band:?}");
        }
    }
}
