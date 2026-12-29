//! The navigation bar hiding itself (`view.autoHideNavBar`, #2785), driven through egui headless:
//! the canvas takes the bar's width and the choice is kept in the preferences; the pointer at the
//! window's edge brings the bar out over the layers panel without moving the canvas, and it goes
//! once the pointer leaves it; the main menu it opened and the keyboard on one of its controls keep
//! it out.

use std::sync::{Arc, Mutex};

use egui::accesskit::{Action, ActionRequest, Role, Toggled, TreeId};
use egui::{Event, Key, Pos2, pos2};
use figcraft_engine::{Prefs, Session};
use serde_json::json;

use crate::layers_drag_tests::Ui;
use crate::panel_width_tests::control;
use crate::{LeftTab, Services, layers};

const WINDOW_W: f32 = 1440.0;
const COMMAND: &str = "view.autoHideNavBar";

/// The auto-hide preference each time the preferences were kept.
type Kept = Arc<Mutex<Vec<bool>>>;

struct Keeps(Kept);
impl Services for Keeps {
    fn save_prefs(&mut self, prefs: &Prefs) {
        self.0.lock().unwrap().push(prefs.nav_bar_auto_hide);
    }
}

fn session(auto_hide: bool) -> Session {
    let mut s = Session::new();
    s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 300, "height": 200})).unwrap();
    s.prefs.nav_bar_auto_hide = auto_hide;
    s
}

fn ui_with(s: Session, mirrored: bool) -> Ui {
    let mut u = Ui::new(s);
    u.app.ui.mirrored = mirrored;
    u.frame(vec![]);
    u
}

fn ui(auto_hide: bool) -> Ui {
    ui_with(session(auto_hide), false)
}

/// The canvas's left and right x.
fn canvas(u: &Ui) -> (f32, f32) {
    (u.app.canvas.rect.min.x, u.app.canvas.rect.max.x)
}

/// Move the pointer to `p` (a frame for the move and one after, as egui's areas settle).
fn point(u: &mut Ui, p: Pos2) {
    u.frame(vec![Event::PointerMoved(p)]);
    u.frame(vec![]);
}

fn click(u: &mut Ui, p: Pos2) {
    u.button(p, true);
    u.button(p, false);
    u.frame(vec![]);
}

fn out(u: &Ui) -> bool {
    u.app.ui.nav_bar_out
}

#[test]
fn hiding_the_bar_widens_the_canvas_and_is_kept() {
    let kept = Kept::default();
    let mut u = ui(false);
    u.app.services = Box::new(Keeps(kept.clone()));
    let shown = canvas(&u);
    assert_eq!(figcraft_engine::cmd::view::checked(&u.app.session, COMMAND), Some(false), "the View menu item is unchecked");
    u.app.run(COMMAND, json!({}));
    u.frame(vec![]);
    let hidden = canvas(&u);
    assert!(hidden.0 < shown.0 && hidden.1 == shown.1, "the canvas takes the bar's width: {shown:?} → {hidden:?}");
    assert_eq!(shown.0 - hidden.0, layers::RAIL_WIDTH);
    assert_eq!(figcraft_engine::cmd::view::checked(&u.app.session, COMMAND), Some(true), "the View menu item is checked");
    assert_eq!(kept.lock().unwrap().last(), Some(&true), "kept at once");
    assert_eq!(u.app.inspect()["navBar"], json!({"autoHide": true, "out": false}));
    // The kept preference comes back at the next start; an older settings file shows the bar.
    let saved = serde_json::to_value(&u.app.session.prefs).unwrap();
    let mut s = session(false);
    s.prefs = serde_json::from_value(saved.clone()).unwrap();
    assert_eq!(canvas(&ui_with(s, false)), hidden, "hidden again after a restart");
    let mut old = saved;
    old.as_object_mut().unwrap().remove("nav_bar_auto_hide");
    assert!(!serde_json::from_value::<Prefs>(old).unwrap().nav_bar_auto_hide);
    // `on` sets it either way; toggling again shows the bar.
    u.app.run(COMMAND, json!({"on": true}));
    u.frame(vec![]);
    assert_eq!(canvas(&u), hidden);
    u.app.run(COMMAND, json!({}));
    u.frame(vec![]);
    assert_eq!(canvas(&u), shown, "the bar is back beside the layers panel");
}

#[test]
fn the_window_edge_brings_the_bar_out_over_the_layers_panel() {
    let mut u = ui(true);
    let before = canvas(&u);
    let left_panel = before.0;
    assert!(control(&mut u, Role::Tab, "Assets").is_none(), "hidden");
    // Pressed (a layer row dragged to the edge): it stays away.
    u.button(pos2(left_panel - 40.0, 400.0), true);
    u.frame(vec![Event::PointerMoved(pos2(1.0, 400.0))]);
    assert!(!out(&u), "a drag reaching the edge doesn't bring it out");
    u.button(pos2(1.0, 400.0), false);
    // At the edge it comes out over the layers panel: the canvas stays where it was.
    point(&mut u, pos2(1.0, 400.0));
    assert!(out(&u));
    assert_eq!(canvas(&u), before, "over the panels, not pushing them");
    let assets = control(&mut u, Role::Tab, "Assets").expect("the bar's Assets tab shows");
    assert!(assets.x < layers::RAIL_WIDTH, "at the window's edge: {assets:?}");
    // Its controls work, and it stays while the pointer is on it.
    click(&mut u, assets);
    assert_eq!(u.app.ui.left_tab, LeftTab::Assets);
    assert!(out(&u));
    // Off the bar (over the layers panel) it goes.
    point(&mut u, pos2(layers::RAIL_WIDTH + 20.0, 400.0));
    assert!(!out(&u));
    assert!(control(&mut u, Role::Tab, "Assets").is_none());
    // The pointer leaving the window at the edge takes it too.
    point(&mut u, pos2(1.0, 400.0));
    assert!(out(&u));
    u.frame(vec![Event::PointerGone]);
    assert!(!out(&u));
}

/// The bar's Preferences button opens and closes them, and a window too short for it under the tabs
/// leaves it out rather than drawing it over them.
#[test]
fn preferences_open_from_the_bottom_of_the_bar() {
    let mut u = ui(false);
    let at = control(&mut u, Role::Button, "Preferences").expect("the bar's Preferences button");
    let last = control(&mut u, Role::Button, "Variables").expect("the bar's Variables button");
    assert!(at.x < layers::RAIL_WIDTH && at.y > last.y, "on the bar, under the tabs: {at:?}");
    click(&mut u, at);
    assert!(u.app.ui.preferences);
    u.app.ui.preferences = false;
    u.screen.y = last.y + 40.0;
    u.frame(vec![]);
    assert!(control(&mut u, Role::Button, "Preferences").is_none(), "no room under the tabs");
}

/// The state the Preferences button tells assistive technology.
fn preferences_pressed(u: &mut Ui) -> Option<Toggled> {
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let nodes = u.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update").nodes;
    let (_, n) = nodes.iter().find(|(_, n)| n.role() == Role::Button && n.label() == Some("Preferences")).expect("the Preferences button");
    n.toggled()
}

#[test]
fn the_preferences_button_tells_whether_they_are_open() {
    let mut u = ui(false);
    assert_eq!(preferences_pressed(&mut u), Some(Toggled::False));
    let at = control(&mut u, Role::Button, "Preferences").unwrap();
    click(&mut u, at);
    assert_eq!(preferences_pressed(&mut u), Some(Toggled::True));
    // Dismissed from the window itself, not by the button.
    u.frame(vec![Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }]);
    u.frame(vec![]);
    assert!(!u.app.ui.preferences, "Escape closes Preferences");
    assert_eq!(preferences_pressed(&mut u), Some(Toggled::False));
}

/// A wide Design panel in a small window pushes the toolbar over the rail: Preferences stay clear
/// of it and take their click, with the bar docked or out on its own, on either side.
#[test]
fn preferences_stay_clear_of_a_toolbar_over_the_rail() {
    for (auto_hide, mirrored) in [(false, false), (false, true), (true, false)] {
        let case = format!("auto-hide {auto_hide}, mirrored {mirrored}");
        let mut u = ui_with(session(auto_hide), mirrored);
        u.screen = egui::vec2(800.0, 700.0);
        u.app.ui.left_collapsed = true;
        u.app.ui.right_width = 500.0;
        u.frame(vec![]);
        if auto_hide {
            point(&mut u, pos2(1.0, 300.0));
        }
        let at = control(&mut u, Role::Button, "Preferences").unwrap_or_else(|| panic!("{case}: the button shows"));
        let kind = crate::toolbar::kind(&u.app);
        let bar = crate::toolbar::covered(kind, &u.app, &u.ctx, u.app.canvas.rect);
        assert!(bar.x_range().contains(at.x), "{case}: the toolbar reaches over the rail: {bar:?} {at:?}");
        assert!(at.y < bar.min.y, "{case}: above the toolbar: {bar:?} {at:?}");
        point(&mut u, at);
        click(&mut u, at);
        assert!(u.app.ui.preferences, "{case}: the click opens Preferences");
    }
}

#[test]
fn a_mirrored_window_brings_it_out_at_the_right_edge() {
    let mut u = ui_with(session(true), true);
    point(&mut u, pos2(1.0, 400.0));
    assert!(!out(&u), "the left edge is the Design panel's");
    point(&mut u, pos2(WINDOW_W - 1.0, 400.0));
    assert!(out(&u));
    let assets = control(&mut u, Role::Tab, "Assets").expect("the bar's Assets tab shows");
    assert!(assets.x > WINDOW_W - layers::RAIL_WIDTH, "at the right edge: {assets:?}");
}

#[test]
fn the_main_menu_and_the_keyboard_keep_it_out() {
    let mut u = ui(true);
    point(&mut u, pos2(1.0, 400.0));
    let menu = control(&mut u, Role::Button, "Main menu").expect("the bar's main menu button");
    click(&mut u, menu);
    assert!(u.app.ui.main_menu);
    // Away from the bar while its menu is open: it stays, so the menu has its button.
    point(&mut u, pos2(900.0, 800.0));
    assert!(out(&u), "the open main menu keeps it out");
    u.frame(vec![Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }]);
    u.frame(vec![]);
    assert!(!u.app.ui.main_menu);
    point(&mut u, pos2(900.0, 810.0));
    assert!(!out(&u), "and goes with it");
    // A screen reader or the keyboard on one of its controls keeps it out too, away from the pointer.
    point(&mut u, pos2(1.0, 400.0));
    u.ctx.enable_accesskit();
    let out_tree = u.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update");
    let (target, _) = out_tree.nodes.iter().find(|(_, n)| n.role() == Role::Tab && n.label() == Some("File")).expect("the File tab");
    u.frame(vec![Event::AccessKitActionRequest(ActionRequest {
        action: Action::Focus,
        target_tree: TreeId::ROOT,
        target_node: *target,
        data: None,
    })]);
    point(&mut u, pos2(900.0, 800.0));
    assert!(out(&u), "a control of it has the keyboard");
    // Once the keyboard leaves it (a click on the canvas), it goes.
    click(&mut u, pos2(900.0, 500.0));
    u.frame(vec![]);
    assert!(!out(&u));
}

#[test]
fn hide_ui_and_minimize_take_the_bar_and_its_edge() {
    let mut u = ui(true);
    u.app.run("view.toggleUi", json!({"on": true}));
    point(&mut u, pos2(1.0, 400.0));
    assert!(!out(&u), "nothing comes out with the interface hidden");
    u.app.run("view.toggleUi", json!({"on": false}));
    point(&mut u, pos2(1.0, 401.0));
    assert!(out(&u));
    u.app.run("view.minimize", json!({"on": true}));
    u.frame(vec![]);
    assert!(!out(&u), "minimizing takes it away");
}
