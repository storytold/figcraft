use egui::accesskit::{Node, Role};
use egui::{Key, Pos2, pos2};
use figcraft_doc::proto::PrototypeSettings;
use serde_json::{Value, json};

use crate::present_tests::{Ui, id, setup};

const FILE_TAB: Pos2 = pos2(100.0, 20.0);

pub(crate) fn click(u: &mut Ui, at: Pos2) {
    u.button(at, true);
    u.button(at, false);
    u.frame(vec![]);
}

fn tabs(u: &Ui) -> Value {
    u.app.inspect()["presentTabs"].clone()
}

pub(crate) fn presenting(u: &Ui) -> bool {
    u.app.inspect()["presenting"] == json!(true)
}

fn nodes(u: &mut Ui) -> Vec<Node> {
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    u.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update").nodes.into_iter().map(|(_, n)| n).collect()
}

fn centre(n: &Node) -> Pos2 {
    let b = n.bounds().unwrap();
    pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32)
}

fn click_label(u: &mut Ui, label: &str) {
    let all = nodes(u);
    let n = all.iter().find(|n| n.label().is_some_and(|l| l.trim() == label)).unwrap_or_else(|| panic!("no {label:?} on screen"));
    click(u, centre(n));
}

/// The presenter bar's Options button: it has no label, and sits right of Show comments.
pub(crate) fn open_options(u: &mut Ui) {
    let all = nodes(u);
    let comments = all.iter().find(|n| n.label() == Some("Show comments (Shift+C)")).unwrap().bounds().unwrap();
    let options = all
        .iter()
        .filter(|n| n.role() == Role::Unknown && n.label().is_none())
        .filter(|n| n.bounds().is_some_and(|b| b.y0 == comments.y0 && b.x0 > comments.x1))
        .min_by(|a, b| a.bounds().unwrap().x0.total_cmp(&b.bounds().unwrap().x0))
        .expect("the Options button");
    click(u, centre(options));
}

fn front_settings(u: &Ui) -> PrototypeSettings {
    let page = u.app.session.page().unwrap();
    crate::present::page_settings(u.app.session.doc().unwrap(), page)
}

/// The middle of presentation tab `k` and of its close button, after `files` file tabs named
/// "Untitled".
fn present_tab(u: &Ui, files: usize, k: usize) -> (Pos2, Pos2) {
    let width = |chars: usize, lo: f32, hi: f32| (12.0 * 0.6 * chars as f32 + 64.0).clamp(lo, hi);
    let mut x = 52.0 + files as f32 * width("Untitled".len(), 120.0, 220.0);
    let names: Vec<String> = tabs(u).as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap().to_string()).collect();
    for n in names.iter().take(k) {
        x += width(n.chars().count(), 140.0, 260.0);
    }
    let w = width(names[k].chars().count(), 140.0, 260.0);
    (pos2(x + w / 2.0, 20.0), pos2(x + w - 16.0, 20.0))
}

#[test]
fn the_tab_is_named_after_the_file_and_page_and_its_x_closes_it() {
    let (mut u, a, ..) = setup();
    u.run("proto.present", json!({"start": a}));
    assert!(presenting(&u));
    assert_eq!(tabs(&u), json!([{"name": "Untitled - Page 1", "active": true}]));
    click(&mut u, FILE_TAB);
    assert!(!presenting(&u));
    assert_eq!(tabs(&u)[0]["active"], false);
    let (tab, close) = present_tab(&u, 1, 0);
    click(&mut u, tab);
    assert!(presenting(&u));
    click(&mut u, close);
    assert_eq!((presenting(&u), tabs(&u)), (false, json!([])));
    assert!(!u.app.ui.home, "back to its file");
}

#[test]
fn the_frame_overview_jumps_in_reading_order_and_keeps_history() {
    let (mut u, a, b, _) = setup();
    let c = id(&u.run("node.create", json!({"type":"frame","name":"C","x":1000,"y":0,"width":200,"height":200})));
    u.run("proto.present", json!({"start":a}));
    click_label(&mut u, "Frame overview");
    let all = nodes(&mut u);
    let tile = |name| all.iter().find(|n| n.role() == Role::Button && n.label() == Some(name)).unwrap();
    assert_eq!(tile("1. A").toggled(), Some(egui::accesskit::Toggled::True));
    assert!(centre(tile("1. A")).x < centre(tile("2. B")).x);
    click(&mut u, centre(tile("3. C")));
    assert_eq!(u.app.inspect()["presenter"]["current"], json!(c));
    assert_eq!(u.app.inspect()["presenter"]["history"], json!([a]));
    click_label(&mut u, "Frame overview");
    u.key(Pos2::ZERO, Key::Escape);
    assert!(presenting(&u) && !egui::Popup::is_any_open(&u.ctx));
    assert_eq!(u.app.inspect()["presenter"]["current"], json!(c));
    click_label(&mut u, "Frame overview");
    u.frames(2, Vec::new);
    assert_eq!(crate::a11y::focused_name(&u.ctx), "3. C");
    u.key(Pos2::ZERO, Key::ArrowLeft);
    u.frames(2, Vec::new);
    assert_eq!(crate::a11y::focused_name(&u.ctx), "2. B");
    u.key(Pos2::ZERO, Key::Enter);
    u.frame(vec![]);
    let state = &u.app.inspect()["presenter"];
    assert_eq!(state["current"], json!(b));
    assert_eq!(state["history"], json!([a, c]));
    assert_eq!(state["start"], json!(a));
}

#[test]
fn the_frame_overview_pages_and_reopens_on_the_chosen_frame() {
    let (mut u, a, _, _) = setup();
    let mut last = a;
    for i in 3..=9 {
        last = id(&u.run("node.create", json!({"type":"frame","name":format!("Screen {i}"),"x":i*500,"y":0,"width":200,"height":200})));
    }
    u.run("proto.present", json!({"start":a}));
    click_label(&mut u, "Frame overview");
    assert!(!nodes(&mut u).iter().any(|n| n.label() == Some("9. Screen 9")));
    click_label(&mut u, "Next frames");
    click_label(&mut u, "9. Screen 9");
    assert_eq!(u.app.inspect()["presenter"]["current"], json!(last));
    click_label(&mut u, "Frame overview");
    click_label(&mut u, "9. Screen 9");
    assert_eq!(u.app.inspect()["presenter"]["history"], json!([a]), "choosing the current frame should only dismiss the grid");
}

#[test]
fn play_again_shows_the_tab_as_it_was_and_another_page_opens_a_new_one() {
    let (mut u, a, b, _) = setup();
    u.run("proto.present", json!({"start": a}));
    u.key(pos2(720.0, 470.0), Key::ArrowRight);
    click(&mut u, FILE_TAB);
    u.run("proto.present", json!({"start": a}));
    assert_eq!(tabs(&u).as_array().unwrap().len(), 1, "same page: the same tab");
    assert_eq!(u.app.inspect()["presenter"]["current"], json!(b), "it shows the prototype as it was");
    u.run("proto.present", json!({"start": b}));
    assert_eq!(tabs(&u).as_array().unwrap().len(), 1);
    assert_eq!(u.app.inspect()["presenter"]["history"], json!([]), "another start frame starts again");

    click(&mut u, FILE_TAB);
    let page = id(&u.run("page.add", json!({"name": "Second"})));
    u.run("page.select", json!({"id": page}));
    let c = id(&u.run("node.create", json!({"type": "frame", "name": "C", "x": 0, "y": 0, "width": 200, "height": 200})));
    u.run("proto.present", json!({"start": c}));
    assert_eq!(tabs(&u), json!([{"name": "Untitled - Page 1", "active": false}, {"name": "Untitled - Second", "active": true}]));
    let (first, _) = present_tab(&u, 1, 0);
    click(&mut u, first);
    assert_eq!(tabs(&u), json!([{"name": "Untitled - Page 1", "active": true}, {"name": "Untitled - Second", "active": false}]));
    assert_eq!(u.app.inspect()["presenter"]["current"], json!(b));
}

#[test]
fn the_presentation_plays_on_when_its_file_closes() {
    let (mut u, a, b, _) = setup();
    let hot = id(&u.run("node.create", json!({"type": "rectangle", "parent": a, "x": 0, "y": 0, "width": 393, "height": 80})));
    u.run("proto.interaction.add", json!({"id": hot, "dest": b}));
    u.run("proto.present", json!({"start": a}));
    click(&mut u, FILE_TAB);
    u.run("file.close", json!({"index": 0, "force": true}));
    assert_eq!(tabs(&u), json!([{"name": "Untitled - Page 1", "active": false}]));
    let (tab, _) = present_tab(&u, 0, 0);
    click(&mut u, tab);
    assert!(presenting(&u));
    let spot = u.app.inspect()["presenter"]["hotspots"][0]["rect"].clone();
    let r: Vec<f32> = spot.as_array().unwrap().iter().map(|v| v.as_f64().unwrap() as f32).collect();
    click(&mut u, pos2((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0));
    u.frames(60, Vec::new);
    assert_eq!(u.app.inspect()["presenter"]["current"], json!(b), "the prototype still plays");
    u.key(pos2(700.0, 500.0), Key::Escape);
    assert_eq!(tabs(&u), json!([]));
    assert!(u.app.ui.home, "no file to go back to: Home");
}

#[test]
fn a_tab_whose_file_closed_leaves_the_file_in_front_alone() {
    let (mut u, a, ..) = setup();
    u.run("proto.present", json!({"start": a}));
    click(&mut u, FILE_TAB);
    u.run("file.new", json!({}));
    u.run("file.close", json!({"index": 0, "force": true}));
    let (tab, _) = present_tab(&u, 1, 0);
    click(&mut u, tab);
    u.frames(5, Vec::new);
    assert!(presenting(&u));
    assert!(!crate::tabs::present_owner_active(&u.app));
    assert_eq!(u.app.inspect()["presenter"]["current"], json!(a), "it keeps playing its own copy");
    let before = front_settings(&u);
    click_label(&mut u, "iPhone 16");
    click_label(&mut u, "iPhone 17  402×874");
    assert!(presenting(&u));
    for size in ["Fixed size", "Responsive"] {
        open_options(&mut u);
        click_label(&mut u, size);
    }
    assert_eq!(front_settings(&u), before, "picking a device or Responsive leaves the file in front alone");
    assert!(!u.app.session.ds().unwrap().is_dirty());
}

#[test]
fn a_saved_file_opened_again_gets_its_tab_back() {
    let (mut u, a, ..) = setup();
    let dir = std::env::temp_dir().join(format!("figcraft-present-tab-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("Proto.figcraft").to_string_lossy().to_string();
    u.run("file.saveAs", json!({"path": path}));
    u.run("proto.present", json!({"start": a}));
    click(&mut u, FILE_TAB);
    u.run("file.close", json!({"index": 0}));
    u.run("file.open", json!({"path": path}));
    u.run("proto.present", json!({"start": a}));
    // Saved as Proto.figcraft: the file's title follows its name.
    assert_eq!(tabs(&u), json!([{"name": "Proto - Page 1", "active": true}]));
    u.key(pos2(700.0, 500.0), Key::Escape);
    assert!(!u.app.ui.home, "back to its file");
    assert_eq!(tabs(&u), json!([]));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn renaming_the_file_or_the_page_renames_the_tab() {
    let (mut u, a, ..) = setup();
    u.run("proto.present", json!({"start": a}));
    click(&mut u, FILE_TAB);
    u.run("file.rename", json!({"name": "Playground"}));
    u.run("page.rename", json!({"name": "Calendar"}));
    u.frame(vec![]);
    assert_eq!(tabs(&u), json!([{"name": "Playground - Calendar", "active": false}]));
    u.run("file.close", json!({"index": 0, "force": true}));
    u.frame(vec![]);
    assert_eq!(tabs(&u)[0]["name"], "Playground - Calendar", "the names stay when the file closes");
}

#[test]
fn cmd_w_closes_the_presentation_tab_and_leaves_its_file_open() {
    let (mut u, a, ..) = setup();
    u.run("proto.present", json!({"start": a}));
    let k = |pressed| egui::Event::Key { key: Key::W, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::COMMAND };
    u.frame(vec![egui::Event::PointerMoved(pos2(700.0, 500.0)), k(true), k(false)]);
    assert_eq!((presenting(&u), tabs(&u)), (false, json!([])));
    assert_eq!(u.app.session.docs.len(), 1, "the file stays open");
    assert!(!u.app.ui.home, "back to its file");
}

/// The middle of the Design panel's field named `name`.
fn field(u: &mut Ui, name: &str) -> Pos2 {
    let all = nodes(u);
    let n = all.iter().find(|n| n.role() == Role::SpinButton && n.label() == Some(name)).unwrap_or_else(|| panic!("no field {name:?}"));
    centre(n)
}

fn arrow_up(u: &mut Ui) {
    let k = |pressed| egui::Event::Key { key: Key::ArrowUp, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
    u.frame(vec![k(true), k(false)]);
    u.frame(vec![]);
}

#[test]
fn a_field_keeps_the_keyboard_over_a_look_at_the_presentation() {
    let (mut u, a, _, card) = setup();
    let width = |u: &Ui| u.app.session.doc().unwrap().world_bounds(card).unwrap().width();
    u.run("proto.present", json!({"start": a}));
    click(&mut u, FILE_TAB);
    let p = field(&mut u, "Width");
    click(&mut u, p);
    arrow_up(&mut u);
    let stepped = width(&u);
    let (tab, _) = present_tab(&u, 1, 0);
    click(&mut u, tab);
    assert!(presenting(&u));
    click(&mut u, FILE_TAB);
    assert!(!presenting(&u));
    u.frames(3, Vec::new);
    assert!(u.ctx.text_edit_focused(), "the field has the keyboard again");
    arrow_up(&mut u);
    assert!(width(&u) > stepped, "the arrows go on stepping the field");

    // A click on the canvas still ends the edit, and the presentation does not bring the field back.
    click(&mut u, pos2(700.0, 600.0));
    assert!(!u.ctx.text_edit_focused());
    click(&mut u, tab);
    click(&mut u, FILE_TAB);
    u.frames(3, Vec::new);
    assert!(!u.ctx.text_edit_focused(), "nothing had the keyboard when the presentation came to the front");
}

#[test]
fn the_padding_field_steps_on_after_a_look_at_the_presentation() {
    // #3108: padding adjusted with the arrows, a look at the presentation, then more arrows.
    let (mut u, a, ..) = setup();
    u.run("node.set", json!({"id": a, "props": {"layout": "horizontal", "padding": 10}}));
    u.run("select.set", json!({"ids": [a]}));
    let left = |u: &Ui| u.app.session.doc().unwrap().node(a).unwrap().layout.clone().unwrap().padding[3];
    u.run("proto.present", json!({"start": a}));
    click(&mut u, FILE_TAB);
    let p = field(&mut u, "Horizontal padding");
    click(&mut u, p);
    arrow_up(&mut u);
    let stepped = left(&u);
    assert!(stepped > 10.0);
    let (tab, _) = present_tab(&u, 1, 0);
    click(&mut u, tab);
    assert!(presenting(&u));
    click(&mut u, FILE_TAB);
    u.frames(3, Vec::new);
    arrow_up(&mut u);
    assert!(left(&u) > stepped, "the arrows go on stepping the padding");
}

#[test]
fn a_field_keeps_the_keyboard_over_a_presentation_picked_from_the_overflow_menu() {
    let (mut u, a, ..) = setup();
    u.run("proto.present", json!({"start": a}));
    click(&mut u, FILE_TAB);
    let mut last = None;
    for k in 0..8 {
        let page = id(&u.run("page.add", json!({"name": format!("P{k}")})));
        u.run("page.select", json!({"id": page}));
        let f = id(&u.run("node.create", json!({"type": "frame", "x": 0, "y": 0, "width": 200, "height": 200})));
        u.run("proto.present", json!({"start": f}));
        click(&mut u, FILE_TAB);
        last = Some(f);
    }
    let f = last.unwrap();
    u.run("select.set", json!({"ids": [f]}));
    let width = |u: &Ui| u.app.session.doc().unwrap().world_bounds(f).unwrap().width();
    let p = field(&mut u, "Width");
    click(&mut u, p);
    arrow_up(&mut u);
    let stepped = width(&u);
    // The first presentation's tab is on the strip too; its entry is the one in the menu below it.
    click_label(&mut u, "Open presentations");
    let all = nodes(&mut u);
    let entry = all
        .iter()
        .filter(|n| n.label().is_some_and(|l| l.trim() == "Untitled - Page 1"))
        .find(|n| n.bounds().is_some_and(|b| b.y0 > 40.0))
        .expect("the presentation in the menu");
    click(&mut u, centre(entry));
    assert!(presenting(&u));
    click(&mut u, FILE_TAB);
    u.frames(3, Vec::new);
    assert!(u.ctx.text_edit_focused(), "the field has the keyboard again");
    arrow_up(&mut u);
    assert!(width(&u) > stepped, "the arrows go on stepping the field");
}

#[test]
fn a_field_hidden_on_the_way_back_or_for_another_selection_stays_closed() {
    let (mut u, a, b, _) = setup();
    u.run("proto.present", json!({"start": a}));
    click(&mut u, FILE_TAB);
    let (tab, _) = present_tab(&u, 1, 0);
    let p = field(&mut u, "Width");
    click(&mut u, p);
    arrow_up(&mut u);
    // The panels are hidden as the design comes back: the field isn't there to take the keyboard,
    // and when the panels show again it stays closed.
    click(&mut u, tab);
    u.run("view.toggleUi", json!({"on": true}));
    click(&mut u, FILE_TAB);
    u.frames(3, Vec::new);
    u.run("view.toggleUi", json!({"on": false}));
    let editing = |u: &Ui| u.ctx.data(|d| d.get_temp::<String>(egui::Id::unique("lay_w").with("editing")));
    assert_eq!(editing(&u), None, "the Width field shown again does not open");
    u.frames(3, Vec::new);
    assert!(!u.ctx.text_edit_focused(), "the field shown again later does not take the keyboard");

    // Another selection on the way back: its Width field doesn't open either.
    let p = field(&mut u, "Width");
    click(&mut u, p);
    arrow_up(&mut u);
    click(&mut u, tab);
    u.run("select.set", json!({"ids": [b]}));
    click(&mut u, FILE_TAB);
    u.frames(3, Vec::new);
    assert!(!u.ctx.text_edit_focused(), "the field edited the card, not this selection");
    assert_eq!(u.app.session.selection(), vec![b]);
}
