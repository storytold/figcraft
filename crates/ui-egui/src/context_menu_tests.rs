//! The right-click menu on a layer: the copy commands sit in a Copy as submenu under Paste to
//! replace; "Copy link to selection" puts `figcraft://node/<id>` on the clipboard and says so, and
//! with nothing selected the command copies nothing.

use std::sync::{Arc, Mutex};

use egui::Pos2;
use figcraft_engine::Session;
use serde_json::json;

use crate::layers_drag_tests::Ui;
use crate::live_tests::{flat, has_text, text_center};
use crate::present_tests::id;

/// A clipboard that keeps what was copied where the test can read it.
struct Copied(Arc<Mutex<Vec<String>>>);

impl crate::Services for Copied {
    fn clipboard_set_text(&mut self, s: &str) {
        if let Ok(mut copied) = self.0.lock() {
            copied.push(s.to_string());
        }
    }
}

#[test]
fn the_context_menu_groups_the_copy_commands_under_copy_as() {
    let mut s = Session::new();
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 300, "height": 200, "name": "หน้าแรก"})).unwrap());
    let copied = Arc::new(Mutex::new(Vec::new()));
    let mut u = Ui::new(s);
    u.app.services = Box::new(Copied(copied.clone()));
    u.frame(vec![]);
    u.app.ui.context_menu = Some((Pos2::new(700.0, 300.0), vec![f]));
    u.frame(vec![]);
    let shapes = flat(&u.frame_output(vec![]).shapes);
    // A row under Paste to replace; the items are in its submenu, not in the menu itself.
    let y = |s: &str| text_center(&shapes, s).y;
    assert!(y("Paste to replace") < y("Copy as") && y("Copy as") < y("Bring to front"), "Copy as sits under Paste to replace");
    for item in ["Copy as CSS", "Copy as SVG", "Copy as PNG", "Copy link to selection"] {
        assert!(!has_text(&shapes, item), "{item} is inside the submenu");
    }
    let at = text_center(&shapes, "Copy as");
    u.button(at, true);
    u.button(at, false);
    let shapes = flat(&u.frame_output(vec![]).shapes);
    for item in ["Copy as CSS", "Copy as SVG", "Copy as PNG", "Copy link to selection"] {
        assert!(has_text(&shapes, item), "{item} is in the submenu");
    }
    let at = text_center(&shapes, "Copy link to selection");
    u.button(at, true);
    u.button(at, false);
    assert_eq!(*copied.lock().unwrap(), vec![format!("figcraft://node/{}", f.0)], "the link to the frame");
    assert_eq!(u.app.ui.toast.as_ref().map(|t| t.0.as_str()), Some("Link copied"));
    assert!(u.app.ui.context_menu.is_none(), "the menu closes");
}

/// Right-click the frame `f`, open Copy as and find `item`: where it is and whether it says it is
/// disabled (in the AccessKit tree).
fn copy_as_item(u: &mut Ui, f: figcraft_doc::NodeId, item: &str) -> (Pos2, bool) {
    // A menu left open by the last call closes first, so this one starts with its submenu shut.
    u.app.ui.context_menu = None;
    u.frame(vec![]);
    u.app.ui.context_menu = Some((Pos2::new(700.0, 300.0), vec![f]));
    u.frame(vec![]);
    let at = text_center(&flat(&u.frame_output(vec![]).shapes), "Copy as");
    u.button(at, true);
    u.button(at, false);
    u.ctx.enable_accesskit();
    let out = u.frame_output(vec![]);
    let nodes = out.platform_output.accesskit_update.expect("an AccessKit update").nodes;
    let disabled = nodes.iter().find(|(_, n)| n.label().is_some_and(|l| l.starts_with(item))).expect(item).1.is_disabled();
    (text_center(&flat(&out.shapes), item), disabled)
}

/// Right-click the frame `f`, open Copy as and click `item`.
fn click_copy_as(u: &mut Ui, f: figcraft_doc::NodeId, item: &str) {
    let (at, _) = copy_as_item(u, f, item);
    u.button(at, true);
    u.button(at, false);
}

#[test]
fn copy_as_swiftui_and_compose_copy_the_frames_code_and_wait_for_a_selection() {
    let mut s = Session::new();
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 300, "height": 200, "name": "Card"})).unwrap());
    s.execute("select.set", &json!({"ids": [f]})).unwrap();
    let code = |s: &mut Session, language: &str| {
        s.execute("inspect.code", &json!({"id": f, "language": language})).unwrap()["code"].as_str().unwrap_or_default().to_string()
    };
    let want = [code(&mut s, "swiftui"), code(&mut s, "compose")];
    let copied = Arc::new(Mutex::new(Vec::new()));
    let mut u = Ui::new(s);
    u.app.services = Box::new(Copied(copied.clone()));
    u.frame(vec![]);
    for item in ["Copy as SwiftUI", "Copy as Compose"] {
        assert!(!copy_as_item(&mut u, f, item).1, "{item} is enabled for a selected frame");
    }
    click_copy_as(&mut u, f, "Copy as SwiftUI");
    click_copy_as(&mut u, f, "Copy as Compose");
    assert_eq!(*copied.lock().unwrap(), want, "each entry copies the frame's code in its language");
    // The selection goes while the menu is open (a collaborator deleted it, say): the entries are off.
    u.app.session.execute("select.none", &json!({})).unwrap();
    for item in ["Copy as SwiftUI", "Copy as Compose"] {
        assert!(copy_as_item(&mut u, f, item).1, "{item} is disabled with nothing selected");
        click_copy_as(&mut u, f, item);
        assert_eq!(copied.lock().unwrap().len(), 2, "{item} copies nothing");
        assert!(u.app.ui.context_menu.is_some(), "a click on disabled {item} leaves the menu open");
    }
}

#[test]
fn restoring_the_thumbnail_from_the_cover_frames_canvas_menu() {
    use figcraft_engine::cmd::file::{file_bytes, load_bytes, thumbnail};

    let mut s = Session::new();
    s.execute("frame.create", &json!({"width": 200, "height": 50})).unwrap();
    let first_page = thumbnail(s.doc().unwrap()).unwrap();
    s.execute("page.add", &json!({})).unwrap();
    s.execute("frame.create", &json!({"x": -120, "y": 0, "width": 60, "height": 60})).unwrap();
    let cover = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 60, "height": 60, "name": "Cover"})).unwrap());
    s.execute("object.setThumbnail", &json!({"id": cover})).unwrap();
    let chosen = thumbnail(s.doc().unwrap()).unwrap();
    assert_ne!(chosen, first_page);
    let mut u = Ui::new(s);
    let label = "Restore default thumbnail";
    let open_menu = |u: &mut Ui, x| {
        let at = u.app.to_screen(x, 30.0);
        crate::canvas::open_context_menu(&mut u.app, at, false);
        u.frame(vec![]);
        flat(&u.frame_output(vec![]).shapes)
    };
    assert!(!has_text(&open_menu(&mut u, -90.0), label), "another frame cannot restore the cover");
    let restore = |u: &mut Ui| {
        let at = text_center(&open_menu(u, 30.0), label);
        u.button(at, true);
        u.button(at, false);
        assert!(u.app.ui.context_menu.is_none());
        assert_eq!(thumbnail(u.app.session.doc().unwrap()).unwrap(), first_page);
    };
    restore(&mut u);
    assert!(!has_text(&open_menu(&mut u, 30.0), label));
    u.app.ui.context_menu = None;
    u.frame(vec![]);
    u.app.session.undo().unwrap();
    assert_eq!(thumbnail(u.app.session.doc().unwrap()).unwrap(), chosen);
    restore(&mut u);
    let bytes = file_bytes(u.app.session.ds().unwrap()).unwrap();
    assert_eq!(figcraft_format::thumbnail::thumbnail_png(std::io::Cursor::new(&bytes)).unwrap(), first_page);
    let (reopened, _) = load_bytes(&bytes, "cover.figcraft").unwrap();
    assert_eq!(reopened.get(cover).unwrap().name, "Cover");
}

#[test]
fn the_context_menu_offers_go_to_main_for_an_instance() {
    // Right-clicking an instance reaches its main component: the menu offers "Go to main
    // component" instead of "Create component" (which is for plain layers).
    let mut s = Session::new();
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 100, "height": 60, "name": "Button"})).unwrap());
    let comp = id(&s.execute("component.create", &json!({"ids": [f]})).unwrap());
    let inst = id(&s.execute("instance.create", &json!({"component": comp, "x": 0, "y": 200})).unwrap());
    let mut u = Ui::new(s);
    u.frame(vec![]);
    u.app.ui.context_menu = Some((Pos2::new(700.0, 300.0), vec![inst]));
    u.frame(vec![]);
    let shapes = flat(&u.frame_output(vec![]).shapes);
    assert!(has_text(&shapes, "Go to main component"), "an instance's menu reaches its main");
    assert!(!has_text(&shapes, "Create component"), "not offered for an instance");
}

/// A component named `name` from a new frame at (`x`, `y`) in `parent` (the page when none).
fn component(s: &mut Session, name: &str, x: i32, y: i32, parent: Option<figcraft_doc::NodeId>) -> figcraft_doc::NodeId {
    let mut p = json!({"x": x, "y": y, "width": 24, "height": 24, "name": name});
    if let Some(parent) = parent {
        p["parent"] = json!(parent);
    }
    let f = id(&s.execute("frame.create", &p).unwrap());
    id(&s.execute("component.create", &json!({"ids": [f]})).unwrap())
}

/// Right-click `inst`, open its Swap instance submenu and return the menu rows' names and where
/// they are (from the AccessKit tree), right of where the menu opened (not the Layers panel).
fn swap_rows(u: &mut Ui, inst: figcraft_doc::NodeId) -> Vec<(String, Pos2)> {
    use crate::component_swap_default_tests::{centre, click, tree};
    u.app.ui.context_menu = None;
    u.frame(vec![]);
    u.app.ui.context_menu = Some((Pos2::new(700.0, 300.0), vec![inst]));
    u.frame(vec![]);
    let at = text_center(&flat(&u.frame_output(vec![]).shapes), "Swap instance");
    click(u, at);
    u.ctx.enable_accesskit();
    let rows = tree(u).into_iter().filter(|n| n.role() == egui::accesskit::Role::MenuItem && n.bounds().is_some());
    rows.filter_map(|n| Some((n.label()?.to_string(), centre(&n)))).filter(|r| r.1.x > 700.0).collect()
}

#[test]
fn an_instances_context_menu_swaps_to_a_component_in_its_mains_frame() {
    let mut s = Session::new();
    let icons = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 200, "height": 60, "name": "Icons"})).unwrap());
    let arrow = component(&mut s, "Arrow", 10, 10, Some(icons));
    let check = component(&mut s, "Check", 50, 10, Some(icons));
    // A group between the frame and the icon doesn't keep it apart.
    s.execute("object.group", &json!({"ids": [check]})).unwrap();
    component(&mut s, "Toggle", 400, 0, None);
    // Mains sharing only a section aren't related by it.
    let sec = id(&s.execute("node.create", &json!({"type": "section", "x": 0, "y": 600, "width": 400, "height": 200, "name": "Controls"})).unwrap());
    let slider = component(&mut s, "Slider", 20, 650, Some(sec));
    component(&mut s, "Switch", 100, 650, Some(sec));
    let inst = id(&s.execute("instance.create", &json!({"component": arrow, "x": 0, "y": 200})).unwrap());
    let in_section = id(&s.execute("instance.create", &json!({"component": slider, "x": 0, "y": 300})).unwrap());
    let mut u = Ui::new(s);
    u.frame(vec![]);
    u.app.ui.context_menu = Some((Pos2::new(700.0, 300.0), vec![in_section]));
    u.frame(vec![]);
    let shapes = flat(&u.frame_output(vec![]).shapes);
    assert!(has_text(&shapes, "Go to main component") && !has_text(&shapes, "Swap instance"), "a shared section relates nothing");
    let rows = swap_rows(&mut u, inst);
    let row = |name: &str| rows.iter().find(|r| r.0 == name).map(|r| r.1);
    assert!(row("Toggle").is_none(), "a component elsewhere on the page isn't related");
    assert!(row("Arrow").is_none(), "nor is the instance's own main");
    let steps = u.app.session.ds().unwrap().history.undo.len();
    crate::component_swap_default_tests::click(&mut u, row("Check").expect("the other icon in the frame is offered"));
    let main = |u: &Ui| match u.app.session.doc().unwrap().node(inst).unwrap().kind {
        figcraft_doc::NodeKind::Instance { component, .. } => Some(component),
        _ => None,
    };
    assert_eq!(main(&u), Some(check), "the instance swaps to it");
    assert!(u.app.ui.context_menu.is_none(), "the menu closes");
    assert_eq!(u.app.session.ds().unwrap().history.undo.len(), steps + 1, "in one undo step");
    u.app.session.undo().unwrap();
    assert_eq!(main(&u), Some(arrow), "undo swaps it back");
}

#[test]
fn an_instances_context_menu_leaves_out_mains_that_would_contain_themselves() {
    let mut s = Session::new();
    let icons = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 200, "height": 60, "name": "Icons"})).unwrap());
    let arrow = component(&mut s, "Arrow", 10, 10, Some(icons));
    let badge = component(&mut s, "Badge", 50, 10, Some(icons));
    let check = component(&mut s, "Check", 90, 10, Some(icons));
    let star = component(&mut s, "Star", 130, 10, Some(icons));
    // Star's default would also close a loop, but the existing Accent value takes precedence.
    s.execute("component.addProperty", &json!({"id": arrow, "name": "Accent", "type": "instanceSwap", "default": check})).unwrap();
    s.execute("component.addProperty", &json!({"id": star, "name": "Accent", "type": "instanceSwap", "default": badge})).unwrap();
    // Badge shows an Arrow: swapping that Arrow to Badge would put Badge inside itself.
    let nested = id(&s.execute("instance.create", &json!({"component": arrow, "x": 0, "y": 0, "parent": badge})).unwrap());
    let mut u = Ui::new(s);
    assert!(swap_rows(&mut u, nested).iter().any(|r| r.0 == "Check"));
    u.app.session.execute("component.addProperty", &json!({"id": check, "name": "Icon", "type": "instanceSwap", "default": badge})).unwrap();
    let rows = swap_rows(&mut u, nested);
    let row = |name: &str| rows.iter().find(|r| r.0 == name).map(|r| r.1);
    assert!(row("Badge").is_none(), "the main holding the instance isn't offered");
    assert!(row("Check").is_none(), "its default swap property would show Badge inside Badge");
    let steps = u.app.session.ds().unwrap().history.undo.len();
    crate::component_swap_default_tests::click(&mut u, row("Star").expect("another icon in the frame is offered"));
    let main = match u.app.session.doc().unwrap().node(nested).unwrap().kind {
        figcraft_doc::NodeKind::Instance { component, .. } => Some(component),
        _ => None,
    };
    assert_eq!(main, Some(star), "the instance swaps to it");
    assert_eq!(u.app.session.ds().unwrap().history.undo.len(), steps + 1, "in one undo step");
}

#[test]
fn inspect_refuses_a_canvas_menu_swap() {
    let mut s = Session::new();
    let arrow = component(&mut s, "Icons/Arrow", 0, 0, None);
    component(&mut s, "Icons/Check", 50, 0, None);
    let inst = id(&s.execute("instance.create", &json!({"component": arrow, "x": 0, "y": 200})).unwrap());
    let mut u = Ui::new(s);
    u.app.ui.right_tab = crate::RightTab::Inspect;
    let rows = swap_rows(&mut u, inst);
    let steps = u.app.session.ds().unwrap().history.undo.len();
    let (_, at) = rows.iter().find(|r| r.0 == "Icons/Check").unwrap();
    crate::component_swap_default_tests::click(&mut u, *at);
    assert!(u.app.ui.context_menu.is_none());
    assert!(
        matches!(u.app.session.doc().unwrap().node(inst).unwrap().kind, figcraft_doc::NodeKind::Instance { component, .. } if component == arrow)
    );
    assert_eq!(u.app.session.ds().unwrap().history.undo.len(), steps);
}

#[test]
fn an_instances_context_menu_relates_components_by_name_path() {
    let mut s = Session::new();
    // Each name segment is trimmed, as the Assets panel files them.
    let plus = component(&mut s, "UI / Glyph/Plus", 0, 0, None);
    component(&mut s, "UI/Glyph/Minus", 50, 0, None);
    component(&mut s, "UI/Buttons/Ok", 150, 0, None);
    component(&mut s, "Button", 100, 0, None);
    let inst = id(&s.execute("instance.create", &json!({"component": plus, "x": 0, "y": 200})).unwrap());
    let lone = component(&mut s, "Lone", 0, 400, None);
    let alone = id(&s.execute("instance.create", &json!({"component": lone, "x": 100, "y": 400})).unwrap());
    let mut u = Ui::new(s);
    u.frame(vec![]);
    let rows = swap_rows(&mut u, inst);
    assert!(rows.iter().any(|r| r.0 == "UI/Glyph/Minus"), "a component under the same name path is offered");
    assert!(!rows.iter().any(|r| r.0 == "UI/Buttons/Ok"), "one in another folder of the path isn't");
    assert!(!rows.iter().any(|r| r.0 == "Button"), "nor one loose on the page");
    // An instance with no related component has no Swap instance submenu.
    u.app.ui.context_menu = Some((Pos2::new(700.0, 300.0), vec![alone]));
    u.frame(vec![]);
    let shapes = flat(&u.frame_output(vec![]).shapes);
    assert!(has_text(&shapes, "Go to main component") && !has_text(&shapes, "Swap instance"));
}

#[test]
fn return_to_instance_shows_after_go_to_main_and_goes_back() {
    // After Go to main component a button above the toolbar goes back to the instance; it is
    // gone once something else is selected.
    let mut s = Session::new();
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 100, "height": 60, "name": "Button"})).unwrap());
    let comp = id(&s.execute("component.create", &json!({"ids": [f]})).unwrap());
    let inst = id(&s.execute("instance.create", &json!({"component": comp, "x": 0, "y": 400})).unwrap());
    let mut u = Ui::new(s);
    u.frame(vec![]);
    assert!(!has_text(&flat(&u.frame_output(vec![]).shapes), "Return to instance"), "not before Go to main component");
    u.app.run("component.goToMain", json!({"id": inst}));
    u.frame(vec![]);
    let shapes = flat(&u.frame_output(vec![]).shapes);
    let at = text_center(&shapes, "Return to instance");
    u.button(at, true);
    u.button(at, false);
    assert_eq!(u.app.session.ds().unwrap().selection, vec![inst], "the instance is selected again");
    u.frame(vec![]);
    assert!(!has_text(&flat(&u.frame_output(vec![]).shapes), "Return to instance"), "gone once used");

    u.app.run("component.goToMain", json!({"id": inst}));
    u.app.run("select.set", json!({"ids": [inst]}));
    u.frame(vec![]);
    assert!(!has_text(&flat(&u.frame_output(vec![]).shapes), "Return to instance"), "gone once something else is selected");

    // Going Home and back to the file, the main still selected, doesn't bring it back.
    u.app.run("component.goToMain", json!({"id": inst}));
    u.frame(vec![]);
    assert!(has_text(&flat(&u.frame_output(vec![]).shapes), "Return to instance"));
    u.app.ui.home = true;
    u.frame(vec![]);
    u.app.ui.home = false;
    u.frame(vec![]);
    assert_eq!(u.app.session.ds().unwrap().selection, vec![comp], "the main is still selected");
    assert!(!has_text(&flat(&u.frame_output(vec![]).shapes), "Return to instance"), "gone once Home was shown");
}

#[test]
fn the_context_menu_leaves_out_create_component_for_a_component_or_set() {
    // A component, component set or variant has nothing to create (#892); a plain layer still does.
    let mut s = Session::new();
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 100, "height": 60, "name": "Button"})).unwrap());
    let comp = id(&s.execute("component.create", &json!({"ids": [f]})).unwrap());
    let a = id(&s.execute("frame.create", &json!({"x": 0, "y": 200, "width": 100, "height": 60, "name": "A"})).unwrap());
    let b = id(&s.execute("frame.create", &json!({"x": 150, "y": 200, "width": 100, "height": 60, "name": "B"})).unwrap());
    let set = id(&s.execute("component.createSet", &json!({"ids": [a, b]})).unwrap());
    let variant = s.doc().unwrap().node(set).unwrap().children[0];
    let plain = id(&s.execute("frame.create", &json!({"x": 0, "y": 400, "width": 100, "height": 60, "name": "Plain"})).unwrap());
    let mut u = Ui::new(s);
    u.frame(vec![]);
    for (what, pick, offered) in [("component", comp, false), ("set", set, false), ("variant", variant, false), ("plain frame", plain, true)] {
        u.app.ui.context_menu = Some((Pos2::new(700.0, 300.0), vec![pick]));
        u.frame(vec![]);
        let shapes = flat(&u.frame_output(vec![]).shapes);
        assert!(has_text(&shapes, "Copy"), "{what}: the menu is open");
        assert_eq!(has_text(&shapes, "Create component"), offered, "{what}");
        u.app.ui.context_menu = None;
        u.frame(vec![]);
    }
}

/// Press Cmd/Ctrl+L on the canvas.
fn cmd_l(u: &mut Ui) {
    let held = egui::Modifiers { command: true, mac_cmd: cfg!(target_os = "macos"), ctrl: !cfg!(target_os = "macos"), ..egui::Modifiers::NONE };
    let l = |pressed| egui::Event::Key { key: egui::Key::L, physical_key: Some(egui::Key::L), pressed, repeat: false, modifiers: held };
    u.frame_with(vec![l(true), l(false)], held);
}

/// With nothing selected, Cmd/Ctrl+L copies the link of the page shown (#2507), not of a layer.
#[test]
fn cmd_l_with_nothing_selected_copies_the_pages_link() {
    let mut s = Session::new();
    let frame = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 300, "height": 200})).unwrap());
    s.execute("select.none", &json!({})).unwrap();
    let page = s.page().unwrap();
    let copied = Arc::new(Mutex::new(Vec::new()));
    let mut u = Ui::new(s);
    u.app.services = Box::new(Copied(copied.clone()));
    u.frame(vec![]);
    cmd_l(&mut u);
    assert_ne!(page, frame);
    assert_eq!(*copied.lock().unwrap(), [format!("figcraft://node/{}", page.0)]);
    assert_eq!(u.app.ui.toast.as_ref().map(|t| t.0.as_str()), Some("Link copied"));
}

/// With a section selected, a right-click on either frame inside it links that frame, not the
/// section that was selected before.
#[test]
fn copying_a_link_on_a_frame_inside_a_selected_section_links_that_frame() {
    let mut s = Session::new();
    let sec = id(&s.execute("node.create", &json!({"type": "section", "x": 0, "y": 0, "width": 800, "height": 400, "name": "Flow"})).unwrap());
    let a = id(&s.execute("frame.create", &json!({"x": 20, "y": 60, "width": 300, "height": 200, "name": "main", "parent": sec})).unwrap());
    let b = id(&s.execute("frame.create", &json!({"x": 400, "y": 60, "width": 300, "height": 200, "name": "dropdown", "parent": sec})).unwrap());
    s.set_selection(vec![sec]);
    let copied = Arc::new(Mutex::new(Vec::new()));
    let mut u = Ui::new(s);
    u.app.services = Box::new(Copied(copied.clone()));
    u.frame(vec![]);
    for (frame, x) in [(a, 170.0), (b, 550.0)] {
        let at = u.app.to_screen(x, 160.0);
        crate::canvas::open_context_menu(&mut u.app, at, false);
        crate::menus::invoke(&mut u.app, "edit.copyLink");
        let last = copied.lock().unwrap().last().cloned();
        assert_eq!(last, Some(format!("figcraft://node/{}", frame.0)), "the frame at x={x}");
    }
}

/// A frame inside a section has its label above it, inside the section: a right-click there picks
/// the frame whose label it is, not the section behind the label.
#[test]
fn copying_a_link_from_a_frames_name_label_links_that_frame() {
    let mut s = Session::new();
    let sec = id(&s.execute("node.create", &json!({"type": "section", "x": 0, "y": 0, "width": 800, "height": 400, "name": "Flow"})).unwrap());
    let a = id(&s.execute("frame.create", &json!({"x": 20, "y": 80, "width": 300, "height": 200, "name": "main", "parent": sec})).unwrap());
    s.set_selection(vec![sec]);
    let copied = Arc::new(Mutex::new(Vec::new()));
    let mut u = Ui::new(s);
    u.app.services = Box::new(Copied(copied.clone()));
    u.frame(vec![]);
    let quad = u.app.session.tool.labels.iter().find(|(i, _)| *i == a).map(|(_, q)| *q).expect("the frame has a label");
    let (cx, cy) = (quad.iter().map(|p| p.x).sum::<f64>() / 4.0, quad.iter().map(|p| p.y).sum::<f64>() / 4.0);
    let at = u.app.to_screen(cx, cy);
    crate::canvas::open_context_menu(&mut u.app, at, false);
    assert_eq!(u.app.session.selection(), vec![a], "the label's frame is selected");
    crate::menus::invoke(&mut u.app, "edit.copyLink");
    assert_eq!(copied.lock().unwrap().last().cloned(), Some(format!("figcraft://node/{}", a.0)));
}

/// Two overlapping rectangles, the upper one locked; the menu opens on the overlap with nothing
/// selected. Returns the app's UI and the ids (lower, locked).
fn overlap_ui() -> (Ui, figcraft_doc::NodeId, figcraft_doc::NodeId) {
    let mut s = Session::new();
    let lower = id(&s.execute("shape.rectangle", &json!({"x": 100, "y": 100, "width": 80, "height": 80, "name": "Lower"})).unwrap());
    let upper = id(&s.execute("shape.rectangle", &json!({"x": 120, "y": 120, "width": 80, "height": 80, "name": "Upper"})).unwrap());
    s.execute("object.toggleLock", &json!({"ids": [upper], "locked": true})).unwrap();
    let mut u = Ui::new(s);
    u.frame(vec![]);
    (u, lower, upper)
}

/// Measured in Figma's web app, 2026-11-10 (Lock and unlock layers: locked layers are listed in Select layer).
#[test]
fn select_layer_marks_locked_layers_with_a_padlock_and_picks_them() {
    let (mut u, lower, upper) = overlap_ui();
    let at = u.app.to_screen(150.0, 150.0);
    crate::canvas::open_context_menu(&mut u.app, at, false);
    u.app.session.set_selection(vec![]);
    crate::menus::open_select_layer(&u.ctx, true);
    u.frame(vec![]);
    let shapes = flat(&u.frame_output(vec![]).shapes);
    // The Layers panel lists the same names; the menu's rows are the right-most copies.
    let menu_row = |name: &str| {
        let (_, pos, size) = crate::live_tests::texts(&shapes)
            .into_iter()
            .filter(|(t, _, _)| t == name)
            .max_by(|a, b| a.1.x.total_cmp(&b.1.x))
            .unwrap_or_else(|| panic!("no row {name:?}"));
        (pos, size)
    };
    let (lower_at, upper_at) = (menu_row("Lower"), menu_row("Upper"));
    assert!(lower_at.0.x > 300.0 && upper_at.0.x > 300.0, "both layers are listed in the menu");
    let in_leading = |(pos, size): (Pos2, egui::Vec2)| {
        let c = pos + size / 2.0;
        shapes
            .iter()
            .filter(|s| !matches!(s, egui::Shape::Text(_)))
            .filter(|s| {
                let r = s.visual_bounding_rect();
                r.is_positive()
                    && (r.center().y - c.y).abs() < 8.0
                    && r.max.x < c.x - size.x / 2.0 - 4.0
                    && r.min.x > c.x - size.x / 2.0 - 40.0
                    && r.width() < 20.0
            })
            .count()
    };
    assert!(in_leading(upper_at) > 0, "the locked row has a padlock in its leading column");
    assert_eq!(in_leading(lower_at), 0, "the other row has nothing there");
    let p = upper_at.0 + upper_at.1 / 2.0;
    for pressed in [true, false] {
        u.frame(vec![
            egui::Event::PointerMoved(p),
            egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE },
        ]);
    }
    assert_eq!(u.app.session.selection(), vec![upper], "picking the locked row selects it");
    let _ = lower;
}

/// The padlock is only paint: the locked row says "locked" to assistive technology too.
#[test]
fn select_layer_locked_row_is_described_as_locked() {
    let (mut u, _, _) = overlap_ui();
    let at = u.app.to_screen(150.0, 150.0);
    crate::canvas::open_context_menu(&mut u.app, at, false);
    u.app.session.set_selection(vec![]);
    crate::menus::open_select_layer(&u.ctx, true);
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let nodes: Vec<egui::accesskit::Node> =
        u.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update").nodes.into_iter().map(|(_, n)| n).collect();
    let row = |name: &str| {
        nodes
            .iter()
            .find(|n| n.role() == egui::accesskit::Role::MenuItem && n.label() == Some(name))
            .unwrap_or_else(|| panic!("no menu row {name:?}"))
    };
    assert!(row("Upper").description().is_some_and(|d| d.contains("locked")), "the locked row says locked");
    assert!(!row("Lower").description().is_some_and(|d| d.contains("locked")), "the other row doesn't");
}

/// Measured on a single locked layer only (Figma's web app, 2026-11-10): the least certain rule.
#[test]
fn select_layer_needs_more_than_one_layer_under_the_pointer() {
    let (mut u, _, _) = overlap_ui();
    let one = u.app.to_screen(105.0, 105.0);
    crate::canvas::open_context_menu(&mut u.app, one, false);
    u.frame(vec![]);
    let shapes = flat(&u.frame_output(vec![]).shapes);
    assert!(!has_text(&shapes, "Select layer"), "one layer under the pointer: no Select layer");
    let two = u.app.to_screen(150.0, 150.0);
    crate::canvas::open_context_menu(&mut u.app, two, false);
    u.frame(vec![]);
    let shapes = flat(&u.frame_output(vec![]).shapes);
    assert!(has_text(&shapes, "Select layer"), "two layers: it shows");
}

#[test]
fn cmd_l_copies_the_link_of_the_selected_frame() {
    let mut s = Session::new();
    let frame = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 300, "height": 200, "name": "specs"})).unwrap());
    s.set_selection(vec![frame]);
    let copied = Arc::new(Mutex::new(Vec::new()));
    let mut u = Ui::new(s);
    u.app.services = Box::new(Copied(copied.clone()));
    u.frame(vec![]);
    cmd_l(&mut u);
    assert_eq!(copied.lock().unwrap().last().cloned(), Some(format!("figcraft://node/{}", frame.0)));
}

#[test]
fn the_inspect_header_copies_the_selected_layers_link() {
    use crate::component_swap_default_tests::{centre, click, tree};
    let mut s = Session::new();
    let frame = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 300, "height": 200, "name": "specs"})).unwrap());
    let rect = id(&s.execute("shape.rectangle", &json!({"x": 20, "y": 20, "width": 80, "height": 40, "parent": frame})).unwrap());
    s.set_selection(vec![rect]);
    let copied = Arc::new(Mutex::new(Vec::new()));
    let mut u = Ui::new(s);
    u.app.services = Box::new(Copied(copied.clone()));
    u.app.ui.right_tab = crate::RightTab::Inspect;
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let button = tree(&mut u)
        .into_iter()
        .find(|n| n.role() == egui::accesskit::Role::Button && n.label() == Some("Copy link to selection"))
        .expect("a Copy link button in the Inspect header");
    click(&mut u, centre(&button));
    // The selected layer's link, not its parent's; the same text every agent id parameter takes.
    assert_eq!(*copied.lock().unwrap(), vec![rect.link()]);
    assert_eq!(rect.link().parse::<figcraft_doc::NodeId>(), Ok(rect));
    assert_eq!(u.app.ui.toast.as_ref().map(|t| t.0.as_str()), Some("Link copied"));
}

#[test]
fn context_paste_keeps_the_copied_offset_on_a_frame_background_and_its_child() {
    for over_child in [false, true] {
        let mut s = Session::new();
        let mut frame = |x| id(&s.execute("frame.create", &json!({"x":x,"y":0,"width":200,"height":200})).unwrap());
        let (from, to) = (frame(-240), frame(0));
        let source = id(&s.execute("shape.rectangle", &json!({"parent":from,"x":25,"y":35,"width":20,"height":20})).unwrap());
        s.execute("shape.rectangle", &json!({"parent":to,"x":80,"y":80,"width":40,"height":40})).unwrap();
        s.set_selection(vec![source]);
        s.execute("edit.copy", &json!({})).unwrap();
        let mut u = Ui::new(s);
        u.app.control_synthetic = true;
        u.frame(vec![]);
        let at = u.app.to_screen(if over_child { 100.0 } else { 150.0 }, 100.0);
        crate::canvas::open_context_menu(&mut u.app, at, false);
        u.frame(vec![]);
        let shapes = flat(&u.frame_output(vec![]).shapes);
        assert!(has_text(&shapes, "Paste here") && has_text(&shapes, "Paste"));
        let paste = text_center(&shapes, "Paste");
        u.button(paste, true);
        u.button(paste, false);
        let s = &u.app.session;
        let doc = s.doc().unwrap();
        let pasted = s.selection()[0];
        assert_ne!(pasted, source);
        assert_eq!(doc.node(pasted).unwrap().parent, Some(to));
        let offset = |id, parent| doc.world_bounds(id).unwrap().origin() - doc.world_bounds(parent).unwrap().origin();
        assert_eq!(offset(pasted, to), offset(source, from));
    }
}
