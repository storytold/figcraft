//! Go to main component names its shortcut wherever it is offered: in the tooltip of the icon
//! button beside the main component dropdown, in the instance's ••• menu and in the right-click
//! menu (#3158). Drawn headless.

use egui::accesskit::{Node, Role};
use egui::{Event, PointerButton, Pos2, Rect, pos2};
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::json;

use crate::layers_drag_tests::Ui;
use crate::live_tests::{flat, has_text};
use crate::present_tests::id;

/// A component and one selected instance of it, headless.
fn instance() -> (Ui, NodeId) {
    let mut s = Session::new();
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 100, "height": 60, "name": "Button"})).unwrap());
    let comp = id(&s.execute("component.create", &json!({"ids": [f]})).unwrap());
    let inst = id(&s.execute("instance.create", &json!({"component": comp, "x": 0, "y": 200})).unwrap());
    s.execute("select.set", &json!({"ids": [inst]})).unwrap();
    let mut u = Ui::new(s);
    u.frame(vec![]);
    (u, inst)
}

fn nodes(u: &mut Ui) -> Vec<Node> {
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    u.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update").nodes.into_iter().map(|(_, n)| n).collect()
}

fn center(n: &Node) -> Pos2 {
    let b = n.bounds().unwrap();
    Rect::from_min_max(pos2(b.x0 as f32, b.y0 as f32), pos2(b.x1 as f32, b.y1 as f32)).center()
}

fn click(u: &mut Ui, at: Pos2) {
    for pressed in [true, false] {
        u.frame(vec![
            Event::PointerMoved(at),
            Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Default::default() },
        ]);
    }
    for _ in 0..5 {
        u.frame(vec![]);
    }
}

/// The shortcut as this platform writes it.
fn keys() -> String {
    let spec = crate::shortcuts::shortcut("component.goToMain").expect("Go to main component has a shortcut");
    crate::toolbar::pretty_shortcut(spec)
}

fn go_to_main_item(all: &[Node]) -> &Node {
    all.iter().find(|n| n.role() == Role::MenuItem && n.label() == Some("Go to main component")).expect("a Go to main component menu item")
}

#[test]
fn the_icon_buttons_tooltip_names_the_shortcut() {
    let (mut u, _) = instance();
    let all = nodes(&mut u);
    // A button is named by its tooltip; the tooltip's key becomes the button's keyboard shortcut.
    let button = all.iter().find(|n| n.role() == Role::Button && n.label() == Some("Go to main component")).expect("the Go to main component button");
    assert_eq!(button.keyboard_shortcut(), Some(keys().as_str()), "the tooltip names the key");
    assert_eq!(crate::shortcuts::tip("Go to main component", "component.goToMain"), format!("Go to main component  {}", keys()));
}

#[test]
fn the_more_actions_menu_shows_the_shortcut() {
    let (mut u, _) = instance();
    let all = nodes(&mut u);
    let more = all.iter().find(|n| n.role() == Role::Button && n.label() == Some("More instance actions")).expect("the ••• button");
    click(&mut u, center(more));
    let all = nodes(&mut u);
    assert_eq!(go_to_main_item(&all).keyboard_shortcut(), Some(keys().as_str()));
    let shapes = flat(&u.frame_output(vec![]).shapes);
    assert!(has_text(&shapes, &keys()), "the key is painted beside the entry");
}

#[test]
fn the_context_menu_shows_the_shortcut() {
    let (mut u, inst) = instance();
    u.app.ui.context_menu = Some((Pos2::new(700.0, 300.0), vec![inst]));
    let all = nodes(&mut u);
    assert_eq!(go_to_main_item(&all).keyboard_shortcut(), Some(keys().as_str()));
    let shapes = flat(&u.frame_output(vec![]).shapes);
    assert!(has_text(&shapes, &keys()), "the key is painted beside the entry");
}
