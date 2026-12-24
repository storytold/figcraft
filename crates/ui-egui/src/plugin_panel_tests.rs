//! Plugin panels in the UI, driven headless: their controls are drawn with names a screen reader
//! reads, pressing its button calls the plugin back, closing it ends the plugin's session, and an
//! open panel draws no frames while nothing changes.

use base64::Engine as _;
use egui::Pos2;
use figcraft_engine::Session;
use serde_json::{Value, json};

use crate::colorpicker::PickerTarget;
use crate::idle_tests::Harness;
use crate::layers_drag_tests::Ui;

/// A plugin whose first call shows a panel with every kind of control and whose later calls (the
/// panel's events) make a rectangle.
pub(crate) fn panel_module() -> Vec<u8> {
    let spec = json!({"title": "Test panel", "controls": [
        {"type": "note", "label": "Hello from the plugin"},
        {"type": "number", "name": "size", "label": "Size", "value": 10},
        {"type": "boolean", "name": "labels", "label": "Labels"},
        {"type": "list", "name": "palette", "label": "Palette", "options": ["Warm", "Cool"]},
        {"type": "color", "name": "accent", "label": "Accent", "value": "#FF5A5F"},
        {"type": "select", "name": "shape", "label": "Shape", "options": ["Square", "Circle"]},
        {"type": "text", "name": "title", "label": "Title"},
        {"type": "image", "name": "logo", "label": "Brand mark", "data": png(40, 20)},
        {"type": "image", "label": "Broken chart", "data": "bm90IGFuIGltYWdl"},
        {"type": "image", "label": "Too wide", "data": png(5000, 1)},
        {"type": "slider", "name": "opacity", "label": "Opacity", "min": 0, "max": 100, "value": 0},
        {"type": "button", "name": "go", "label": "Go"}
    ]});
    module_showing(&spec)
}

/// A plugin whose first call shows panel `spec` and whose later calls (the panel's events) make a
/// rectangle.
pub(crate) fn module_showing(spec: &Value) -> Vec<u8> {
    module_calling(spec, "shape.rectangle", r#"{"x":0,"y":0,"width":10,"height":10}"#)
}

/// A plugin whose first call shows panel `spec` and whose later calls run `command` with `args`
/// (its parameters, up to 800 bytes).
fn module_calling(spec: &Value, command: &str, args: &str) -> Vec<u8> {
    module_cycling(spec, command, &[args])
}

/// [`module_calling`] whose later calls take each of `args` in turn (800 bytes together at most).
fn module_cycling(spec: &Value, command: &str, args: &[&str]) -> Vec<u8> {
    let spec = spec.to_string();
    // Padded to one length (JSON allows trailing spaces), so call `k` reads slot `k mod n`.
    let len = args.iter().map(|a| a.len()).max().unwrap_or(0);
    let params: String = args.iter().map(|a| format!("{a:len$}")).collect();
    assert!(params.len() <= 800);
    let wat = format!(
        r#"(module
          (import "figcraft" "call" (func $call (param i32 i32 i32 i32) (result i32)))
          (import "figcraft" "ui_show" (func $ui_show (param i32 i32) (result i32)))
          (import "figcraft" "reply_read" (func $reply_read (param i32 i32) (result i32)))
          (import "figcraft" "set_output" (func $set_output (param i32 i32)))
          (memory (export "memory") 1)
          (data (i32.const 1000) "{}") (data (i32.const 100) "{command}") (data (i32.const 200) "{params}")
          (data (i32.const 49152) "event ")
          (func (export "figcraft_run") (param $n i32) (result i32)
            (i32.store (i32.const 0) (i32.add (i32.load (i32.const 0)) (i32.const 1)))
            (if (i32.eq (i32.load (i32.const 0)) (i32.const 1))
              (then (return (call $ui_show (i32.const 1000) (i32.const {})))))
            (drop (call $reply_read (i32.const 49158) (local.get $n)))
            (call $set_output (i32.const 49152) (i32.add (i32.const 6) (local.get $n)))
            (call $call (i32.const 100) (i32.const {})
              (i32.add (i32.const 200) (i32.mul (i32.rem_u (i32.sub (i32.load (i32.const 0)) (i32.const 2)) (i32.const {})) (i32.const {len})))
              (i32.const {len}))))"#,
        spec.replace('"', "\\\""),
        spec.len(),
        command.len(),
        args.len(),
        params = params.replace('"', "\\\""),
    );
    wat::parse_str(&wat).unwrap()
}

/// A PNG of `w` × `h` pixels, base64.
fn png(w: u32, h: u32) -> String {
    let mut out = Vec::new();
    image::RgbaImage::from_pixel(w, h, image::Rgba([255, 90, 95, 255]))
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .unwrap();
    base64::engine::general_purpose::STANDARD.encode(out)
}

/// A session with that plugin's panel open.
fn session() -> Session {
    session_with_api(2)
}

fn session_with_api(api: u32) -> Session {
    let mut s = Session::new();
    open_panel(&mut s, api);
    s
}

fn open_panel(s: &mut Session, api: u32) {
    open_plugin(s, "org.test.panel", api, &panel_module());
}

fn open_plugin(s: &mut Session, id: &str, api: u32, wasm: &[u8]) {
    let manifest = json!({"id": id, "name": "Panel test", "main": "p.wasm", "api": api, "permissions": {"access": "write"}});
    s.execute("plugin.import", &json!({"manifest": manifest, "wasm": base64::engine::general_purpose::STANDARD.encode(wasm)})).unwrap();
    s.execute("plugin.run", &json!({"id": id})).unwrap();
}

fn layers(u: &Ui) -> usize {
    let ds = u.app.session.ds().unwrap();
    ds.doc.node(ds.page).unwrap().children.len()
}

#[test]
fn repainting_a_detached_file_does_not_notify_another_windows_panel() {
    let mut u = Ui::new(session_with_api(16));
    u.ctx.set_embed_viewports(false);
    let win = crate::windows::open(&mut u.app, &u.ctx, None, None, None).unwrap();
    let vp = crate::windows::viewport(win);
    for _ in 0..2 {
        let mut input = egui::RawInput { viewport_id: vp, ..Default::default() };
        input.viewports.insert(vp, egui::ViewportInfo::default());
        let mut out = u.ctx.run_ui(input, |ui| crate::windows::draw(&mut u.app, win, ui));
        out.textures_delta.clear();
        u.frame(vec![]);
    }
    for ds in &u.app.session.docs {
        assert!(ds.doc.node(ds.page).unwrap().children.is_empty());
    }
    u.app.run("shape.rectangle", json!({"x":0,"y":0,"width":10,"height":10})).unwrap();
    u.frame(vec![]);
    assert_eq!(layers(&u), 2, "the owner's real edit still runs the callback");
}

/// One frame of detached window `win`.
pub(crate) fn draw_window(u: &mut Ui, win: u64) {
    let vp = crate::windows::viewport(win);
    let mut input = egui::RawInput { viewport_id: vp, ..Default::default() };
    input.viewports.insert(vp, egui::ViewportInfo::default());
    let mut out = u.ctx.run_ui(input, |ui| crate::windows::draw(&mut u.app, win, ui));
    out.textures_delta.clear();
}

#[test]
fn switching_tabs_in_another_window_keeps_a_callback_switch_quiet() {
    let mut u = Ui::new(Session::new());
    let main = u.app.session.ds().unwrap().uid;
    let index = |u: &Ui, uid| u.app.session.docs.iter().position(|d| d.uid == uid).unwrap();
    let id = u.app.run("branch.create", json!({"name": "Draft"})).unwrap()["id"].clone();
    let draft = u.app.session.ds().unwrap().uid;
    // The main window keeps two tabs of its own.
    let elsewhere: Vec<u64> = (0..2)
        .map(|_| {
            u.app.run("file.new", json!({})).unwrap();
            u.app.session.ds().unwrap().uid
        })
        .collect();
    u.app.run("doc.switch", json!({"index": index(&u, main)})).unwrap();
    // An observer that edits when told, and an opener whose callback opens Draft.
    open_panel(&mut u.app.session, 16);
    let opener = module_calling(&json!({"title": "Opener", "controls": []}), "branch.open", &json!({"id": id}).to_string());
    open_plugin(&mut u.app.session, "org.test.opener", 16, &opener);
    u.ctx.set_embed_viewports(false);
    let win = crate::windows::open(&mut u.app, &u.ctx, None, None, None).unwrap();
    crate::windows::take_tabs(&mut u.app, win, &[main, draft], Some(main));
    u.frame(vec![]);
    u.app.run("doc.switch", json!({"index": index(&u, elsewhere[0])})).unwrap();
    u.frame(vec![]);
    let count = |u: &Ui, uid| u.app.session.docs.iter().find(|d| d.uid == uid).map(|d| d.doc.node(d.page).unwrap().children.len()).unwrap();
    u.app.session.active = index(&u, main);
    u.app.run("shape.rectangle", json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap();
    u.app.session.active = index(&u, elsewhere[0]);
    for _ in 0..3 {
        draw_window(&mut u, win);
    }
    let shown = |u: &Ui| u.app.windows.list.iter().find(|w| w.id == win).and_then(|w| w.active);
    assert_eq!(shown(&u), Some(draft), "the opener opened Draft in its window");
    assert_eq!(count(&u, draft), 0, "the opener's own switch wakes no observer");
    u.frame(vec![]);
    u.app.run("doc.switch", json!({"index": index(&u, elsewhere[1])})).unwrap();
    u.frame(vec![]);
    for _ in 0..2 {
        draw_window(&mut u, win);
    }
    assert_eq!(count(&u, draft), 0, "switching tabs in the main window wakes no observer in Draft's window");
    // The branch menu, from the main window, shows Main in Draft's window and then Draft again:
    // that is your navigation, so Draft is a change for the observer.
    for uid in [main, draft] {
        crate::windows::focus_doc(&mut u.app, &u.ctx.clone(), uid);
        for _ in 0..2 {
            draw_window(&mut u, win);
        }
    }
    assert_eq!(shown(&u), Some(draft));
    assert_ne!(count(&u, draft), 0, "the observer heard about Draft after you came back to it");
}

#[test]
fn a_callback_in_a_detached_window_that_opens_a_new_tab_keeps_it_there() {
    let mut u = Ui::new(Session::new());
    let main = u.app.session.ds().unwrap().uid;
    let id = u.app.run("branch.create", json!({"name": "Draft"})).unwrap()["id"].clone();
    // Draft has no tab until the callback opens it.
    u.app.run("file.close", json!({"force": true})).unwrap();
    assert_eq!(u.app.session.ds().unwrap().uid, main);
    // The main window keeps a tab of its own.
    u.app.run("file.new", json!({})).unwrap();
    let main_index = u.app.session.docs.iter().position(|d| d.uid == main).unwrap();
    u.app.run("doc.switch", json!({"index": main_index})).unwrap();
    let opener = module_calling(&json!({"title": "Opener", "controls": []}), "branch.open", &json!({"id": id}).to_string());
    open_plugin(&mut u.app.session, "org.test.opener", 16, &opener);
    u.ctx.set_embed_viewports(false);
    let win = crate::windows::open(&mut u.app, &u.ctx, None, None, None).unwrap();
    crate::windows::take_tabs(&mut u.app, win, &[main], Some(main));
    u.frame(vec![]);
    let index = u.app.session.docs.iter().position(|d| d.uid == main).unwrap();
    let before: Vec<u64> = u.app.session.docs.iter().map(|d| d.uid).collect();
    u.app.session.active = index;
    u.app.run("shape.rectangle", json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap();
    for _ in 0..3 {
        draw_window(&mut u, win);
    }
    let opened = u.app.session.docs.iter().map(|d| d.uid).find(|uid| !before.contains(uid)).expect("the callback opened Draft");
    assert_eq!(u.app.windows.of(opened), win, "the new tab is the detached window's");
    let shown = u.app.windows.list.iter().find(|w| w.id == win).and_then(|w| w.active);
    assert_eq!(shown, Some(opened), "and it shows there");
}

#[test]
fn switching_tabs_before_dialogs_draw_does_not_notify_the_source_panel() {
    let mut u = Ui::new(session_with_api(16));
    u.ctx.set_embed_viewports(false);
    let win = crate::windows::open(&mut u.app, &u.ctx, None, None, None).unwrap();
    u.frame(vec![]);
    let mut out = u.ctx.run_ui(Default::default(), |ui| {
        if u.app.session.active == 0 {
            u.app.run("doc.nextTab", json!({})).unwrap();
        }
        assert_eq!(u.app.windows.current, 0);
        assert_eq!(u.app.windows.of(u.app.session.ds().unwrap().uid), win);
        crate::plugins_ui::show(&mut u.app, ui.ctx());
    });
    out.textures_delta.clear();
    assert_eq!(layers(&u), 0, "the destination file received no callback edit");
    assert!(u.app.session.plugins.panel("org.test.panel").is_some());
}

#[test]
fn closing_the_opening_tab_ends_its_panel_in_a_detached_window() {
    let mut u = Ui::new(session_with_api(16));
    let opening = u.app.session.ds().unwrap().uid;
    u.ctx.set_embed_viewports(false);
    let win = crate::windows::open(&mut u.app, &u.ctx, None, None, None).unwrap();
    let other = u.app.session.ds().unwrap().uid;
    u.app.run("file.new", json!({})).unwrap();
    crate::windows::take_tabs(&mut u.app, win, &[opening, other], Some(opening));
    crate::windows::as_window(&mut u.app, win, |app| {
        assert_eq!(app.session.ds().unwrap().uid, opening);
        app.run("file.close", json!({})).unwrap();
    })
    .unwrap();
    u.frame(vec![]);
    assert_eq!(u.app.windows.of(other), win);
    assert!(u.app.session.plugins.panel("org.test.panel").is_none());
    assert_eq!(layers(&u), 0);
}

#[test]
fn panels_that_open_different_branches_settle() {
    // Each panel opens its own branch.
    branch_openers_settle(&[&[0], &[1]]);
    // One panel switches to whichever branch it isn't on.
    branch_openers_settle(&[&[0, 1]]);
}

/// Panels whose change callbacks open the branches `cycles` name in turn (by index into One and
/// Two) go idle once they have switched tabs.
fn branch_openers_settle(cycles: &[&[usize]]) {
    let mut u = Ui::new(Session::new());
    let source = u.app.session.ds().unwrap().uid;
    let index = |u: &Ui, uid| u.app.session.docs.iter().position(|d| d.uid == uid).unwrap();
    let (mut branches, mut tabs) = (Vec::new(), Vec::new());
    for name in ["One", "Two"] {
        branches.push(json!({"id": u.app.run("branch.create", json!({"name": name})).unwrap()["id"]}).to_string());
        tabs.push(u.app.session.ds().unwrap().uid);
        u.app.run("doc.switch", json!({"index": index(&u, source)})).unwrap();
    }
    for (k, cycle) in cycles.iter().enumerate() {
        let plugin = format!("org.test.opener{k}");
        let args: Vec<&str> = cycle.iter().map(|&b| branches[b].as_str()).collect();
        open_plugin(&mut u.app.session, &plugin, 16, &module_cycling(&json!({"title": plugin, "controls": []}), "branch.open", &args));
    }
    u.app.run("shape.rectangle", json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap();
    let mut shown = Vec::new();
    for _ in 0..8 {
        u.frame(vec![]);
        shown.push(u.app.session.ds().unwrap().uid);
    }
    assert!(tabs.iter().any(|t| shown.contains(t)), "a callback opened a branch: {shown:?}");
    assert!(figcraft_engine::plugins::pending_panel_events(&u.app.session).is_empty(), "the panels stop switching tabs: {shown:?}");
    let settled = u.app.session.ds().unwrap().uid;
    u.frame(vec![]);
    assert_eq!(u.app.session.ds().unwrap().uid, settled);
}

#[test]
fn a_callback_that_opens_another_windows_tab_keeps_this_windows_tab() {
    let mut u = Ui::new(Session::new());
    let first = u.app.session.ds().unwrap().uid;
    // The source is the main window's second tab.
    u.app.run("file.new", json!({})).unwrap();
    let main = u.app.session.ds().unwrap().uid;
    let id = u.app.run("branch.create", json!({"name": "Draft"})).unwrap()["id"].clone();
    let branch = u.app.session.ds().unwrap().uid;
    u.ctx.set_embed_viewports(false);
    let win = crate::windows::open(&mut u.app, &u.ctx, None, None, None).unwrap();
    let other = u.app.session.ds().unwrap().uid;
    crate::windows::take_tabs(&mut u.app, win, &[branch, other], Some(other));
    let index = |u: &Ui, uid| u.app.session.docs.iter().position(|d| d.uid == uid).unwrap();
    u.app.run("doc.switch", json!({"index": index(&u, main)})).unwrap();
    let opener = module_calling(&json!({"title": "Opener", "controls": []}), "branch.open", &json!({"id": id}).to_string());
    open_plugin(&mut u.app.session, "org.test.opener", 16, &opener);
    open_panel(&mut u.app.session, 16);
    u.app.run("shape.rectangle", json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap();
    let count = |u: &Ui, uid| u.app.session.docs.iter().find(|d| d.uid == uid).map(|d| d.doc.node(d.page).unwrap().children.len()).unwrap();
    let before = count(&u, main);
    let shown = |u: &Ui| u.app.windows.list.iter().find(|w| w.id == win).and_then(|w| w.active);
    let presented = u.app.windows.last_presented(0);
    assert_eq!(presented.map(|(uid, _)| uid), Some(main));
    u.frame(vec![]);
    assert_eq!(shown(&u), Some(branch), "the first callback opened the branch in its window");
    assert_eq!(u.app.session.ds().unwrap().uid, main, "the main window keeps the tab it showed");
    assert_eq!(u.app.windows.last_presented(0), presented, "the main window never stopped showing its tab");
    assert_eq!(count(&u, main), before + 1, "the second panel got its event for its own file");
    // The second panel's edit is a real change for the opener: it answers it once, then stays idle.
    u.app.run("plugin.close", json!({"id": "org.test.panel"})).unwrap();
    for _ in 0..4 {
        u.frame(vec![]);
        assert_eq!(u.app.session.ds().unwrap().uid, main, "the main window keeps its tab");
    }
    assert!(figcraft_engine::plugins::pending_panel_events(&u.app.session).is_empty(), "the opener does not requeue itself");
    assert_eq!(count(&u, first), 0, "the other main-window tab stays untouched");
    assert_eq!(count(&u, branch), 0, "the branch stays untouched");
    assert_eq!(u.app.windows.of(branch), win, "the branch stays in its window");
}

#[test]
fn a_panel_closed_by_an_earlier_callback_in_the_frame_is_not_called() {
    let mut u = Ui::new(Session::new());
    let manifest =
        json!({"id": "org.test.widget", "name": "Widget test", "main": "w.wasm", "api": 16, "widget": true, "permissions": {"access": "write"}});
    let wasm = base64::engine::general_purpose::STANDARD.encode(widget_module());
    u.app.run("plugin.import", json!({"manifest": manifest, "wasm": wasm})).unwrap();
    let widget = u.app.run("widget.insert", json!({"plugin": "org.test.widget", "x": 0, "y": 0})).unwrap()["id"].clone();
    // The first panel's callback deletes the widget whose panel opens after it.
    let deleter = module_calling(&json!({"title": "Deleter", "controls": []}), "edit.delete", &json!({"ids": [widget]}).to_string());
    open_plugin(&mut u.app.session, "org.test.deleter", 16, &deleter);
    u.app.run("widget.click", json!({"id": widget, "target": "open"})).unwrap();
    u.app.run("shape.rectangle", json!({"x": 40, "y": 0, "width": 10, "height": 10})).unwrap();
    assert_eq!(figcraft_engine::plugins::pending_panel_events(&u.app.session), ["org.test.deleter", "org.test.widget"]);
    u.app.ui.toast = None;
    u.frame(vec![]);
    assert!(u.app.session.plugins.panel("org.test.widget").is_none(), "deleting the widget closed its panel");
    assert!(u.app.ui.toast.is_none(), "no error for the closed panel: {:?}", u.app.ui.toast);
}

#[test]
fn a_remote_edit_wakes_the_idle_detached_window_whose_panel_it_concerns() {
    remote_change_in_a_detached_window(false);
}

#[test]
fn a_remote_widget_deletion_closes_its_panel_and_wakes_the_idle_detached_window() {
    remote_change_in_a_detached_window(true);
}

/// A widget plugin (API 16) whose click on `open` shows a panel and whose other calls draw it.
fn widget_module() -> Vec<u8> {
    const INPUT: usize = 100_000;
    let quoted = |v: &str| v.replace('"', "\\\"");
    let look = json!({"root": {"type": "frame", "children": [{"type": "rectangle", "target": "open"}]}}).to_string();
    let spec = json!({"title": "Widget panel", "controls": []}).to_string();
    let needle = r#""target":"open""#;
    let wat = format!(
        r#"(module
          (import "figcraft" "reply_read" (func $reply_read (param i32 i32) (result i32)))
          (import "figcraft" "widget_render" (func $render (param i32 i32) (result i32)))
          (import "figcraft" "ui_show" (func $ui_show (param i32 i32) (result i32)))
          (memory (export "memory") 4)
          (data (i32.const 1000) "{}") (data (i32.const 3000) "{}") (data (i32.const 5000) "{}")
          (func $has (param $p i32) (param $l i32) (param $n i32) (result i32) (local $i i32) (local $j i32)
            (block $no (loop $outer
              (br_if $no (i32.gt_s (i32.add (local.get $i) (local.get $l)) (local.get $n)))
              (local.set $j (i32.const 0))
              (block $miss (loop $inner
                (if (i32.ge_s (local.get $j) (local.get $l)) (then (return (i32.const 1))))
                (br_if $miss (i32.ne (i32.load8_u (i32.add (i32.const {INPUT}) (i32.add (local.get $i) (local.get $j))))
                                     (i32.load8_u (i32.add (local.get $p) (local.get $j)))))
                (local.set $j (i32.add (local.get $j) (i32.const 1)))
                (br $inner)))
              (local.set $i (i32.add (local.get $i) (i32.const 1)))
              (br $outer)))
            (i32.const 0))
          (func (export "figcraft_run") (param $n i32) (result i32)
            (drop (call $reply_read (i32.const {INPUT}) (local.get $n)))
            (if (call $has (i32.const 5000) (i32.const {}) (local.get $n))
              (then (return (call $ui_show (i32.const 3000) (i32.const {})))))
            (call $render (i32.const 1000) (i32.const {}))))"#,
        quoted(&look),
        quoted(&spec),
        quoted(needle),
        needle.len(),
        spec.len(),
        look.len(),
    );
    wat::parse_str(&wat).unwrap()
}

#[test]
fn a_widget_s_panel_shows_only_with_the_widget_s_own_file() {
    let mut u = Ui::new(Session::new());
    let id = "org.test.widget";
    let manifest = json!({"id": id, "name": "Widget test", "main": "w.wasm", "api": 16, "widget": true, "permissions": {"access": "write"}});
    let wasm = base64::engine::general_purpose::STANDARD.encode(widget_module());
    u.app.run("plugin.import", json!({"manifest": manifest, "wasm": wasm})).unwrap();
    let widget = u.app.run("widget.insert", json!({"plugin": id, "x": 0, "y": 0})).unwrap()["id"].clone();
    u.app.run("widget.click", json!({"id": widget, "target": "open"})).unwrap();
    u.ctx.enable_accesskit();
    let shown = |u: &mut Ui| {
        u.frame(vec![]);
        let nodes = u.frame_output(vec![]).platform_output.accesskit_update.unwrap().nodes;
        nodes.into_iter().any(|(_, n)| [n.label(), n.value()].into_iter().flatten().any(|l| l.contains("Widget panel")))
    };
    assert!(shown(&mut u), "the panel shows with its widget");
    // The branch's tab holds a copy of the widget with the same id, in this window.
    u.app.run("branch.create", json!({"name": "Draft"})).unwrap();
    assert!(!shown(&mut u), "the panel hides while the copy's file shows");
    u.app.run("doc.switch", json!({"index": 0})).unwrap();
    assert!(shown(&mut u), "and shows again with the widget's file");
}

/// A collaborator renames a layer (or, with `widget`, deletes the widget whose panel is open) in
/// the file an idle detached window shows: the window is woken to deliver it (or to stop showing
/// the closed panel).
fn remote_change_in_a_detached_window(widget: bool) {
    use figcraft_engine::figcraft_collab::message::{ClientMsg, ServerMsg};
    use figcraft_engine::figcraft_collab::{Client, Limits, Outgoing, Server};
    use figcraft_engine::live::Event;

    let (mut h, rect) = crate::live_tests::Harness::new();
    let id = "org.test.widget";
    let target = if widget {
        let manifest = json!({"id": id, "name": "Widget test", "main": "w.wasm", "api": 16, "widget": true, "permissions": {"access": "write"}});
        let wasm = base64::engine::general_purpose::STANDARD.encode(widget_module());
        h.app.session.execute("plugin.import", &json!({"manifest": manifest, "wasm": wasm})).unwrap();
        let placed = h.app.session.execute("widget.insert", &json!({"plugin": id, "x": 0, "y": 0})).unwrap()["id"].clone();
        serde_json::from_value(placed).unwrap()
    } else {
        rect
    };
    h.joined();
    // Hana stays connected to change the document later.
    let mut server = Server::new(h.app.session.doc().unwrap().clone(), "", Limits::default());
    let ClientMsg::Hello(host) = Client::hello("f", "", "Hana", "") else { panic!("no hello") };
    let (hana_id, outs) = server.join(host).unwrap();
    let Some(Outgoing::To(_, welcome)) = outs.into_iter().next() else { panic!("no welcome") };
    let mut hana = Client::join(welcome).unwrap();
    let ClientMsg::Hello(me) = Client::hello("f", "", "Ada", "") else { panic!("no hello") };
    let (_, outs) = server.join(me).unwrap();
    let w = outs.into_iter().find_map(|o| if let Outgoing::To(_, w @ ServerMsg::Welcome { .. }) = o { Some(w) } else { None }).unwrap();
    h.send(vec![Event::Sync(w)]);
    h.frames(2);
    assert!(h.app.session.live_shared());

    let shared = h.app.session.ds().unwrap().uid;
    if widget {
        h.app.session.execute("widget.click", &json!({"id": target, "target": "open"})).unwrap();
        assert!(h.app.session.plugins.panel(id).is_some());
    } else {
        open_panel(&mut h.app.session, 16);
    }
    h.ctx.set_embed_viewports(false);
    let win = crate::windows::open(&mut h.app, &h.ctx, None, None, None).unwrap();
    let other = h.app.session.ds().unwrap().uid;
    crate::windows::take_tabs(&mut h.app, win, &[shared, other], Some(shared));
    let vp = crate::windows::viewport(win);
    let woken = |out: &egui::FullOutput| out.viewport_output.get(&vp).is_some_and(|v| v.repaint_delay.is_zero());
    h.frames(2);
    assert!(!woken(&h.frame_output(vec![])), "the detached window is idle");

    let mut changed = hana.document().clone();
    if widget {
        changed.remove(target).unwrap();
    } else {
        changed.node_mut(target).unwrap().name = "Renamed".into();
    }
    let batch = hana.edit(&changed).unwrap().unwrap();
    for o in server.receive(hana_id, batch) {
        if let Outgoing::All(m @ ServerMsg::Changes(_)) = o {
            h.send(vec![Event::Sync(m)]);
        }
    }
    assert!(woken(&h.frame_output(vec![])), "the collaborator's edit wakes the window that shows it");
    let ds = h.app.session.docs.iter().find(|d| d.uid == shared).unwrap();
    if widget {
        assert!(ds.doc.node(target).is_none());
        assert!(h.app.session.plugins.panel(id).is_none(), "the panel closed without a callback");
    } else {
        assert_eq!(ds.doc.node(target).unwrap().name, "Renamed");
    }
}

#[test]
fn a_remote_archive_closes_the_branch_panel_before_the_next_frame() {
    use figcraft_engine::figcraft_collab::message::{BranchEvent, BranchStatus, ServerMsg};
    use figcraft_engine::live::Event;

    let (mut h, _) = crate::live_tests::Harness::new();
    h.joined();
    h.sync();
    let branch = h.app.run("branch.create", json!({"name": "Draft"})).unwrap();
    let opening = h.app.session.ds().unwrap().uid;
    open_panel(&mut h.app.session, 16);
    h.ctx.set_embed_viewports(false);
    let win = crate::windows::open(&mut h.app, &h.ctx, None, None, None).unwrap();
    let other = h.app.session.ds().unwrap().uid;
    crate::windows::take_tabs(&mut h.app, win, &[opening, other], Some(opening));

    let archived = BranchEvent::State { id: branch["id"].as_str().unwrap().into(), author: 1, rev: 1, status: BranchStatus::Archived };
    h.send(vec![Event::Sync(ServerMsg::Branch(Box::new(archived)))]);
    h.app.session.live_poll();
    assert!(!h.app.session.docs.iter().any(|d| d.uid == opening));
    assert!(h.app.session.plugins.panel("org.test.panel").is_none());
    h.frames(2);
    assert_eq!(h.app.windows.of(other), win);
}

#[test]
fn editor_changes_call_the_panel_once_after_the_pointer_is_released() {
    let mut u = Ui::new(session_with_api(16));
    u.frame(vec![]);
    let at = Pos2::new(4.0, 4.0);
    u.button(at, true);
    for x in [0, 20, 40] {
        u.app.run("shape.rectangle", json!({"x": x, "y": 0, "width": 10, "height": 10})).unwrap();
        u.frame(vec![]);
    }
    let before = layers(&u);
    assert_eq!(before, 3, "no callbacks during the drag");
    u.button(at, false);
    u.frame(vec![]);
    assert_eq!(layers(&u), before + 1, "one callback after release, including its own edit");
    u.frame(vec![]);
    assert_eq!(layers(&u), before + 1, "the callback's edit does not wake it again");
}

#[test]
fn the_panel_names_its_controls_and_its_button_calls_the_plugin_back() {
    let mut u = Ui::new(session());
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let tree = u.frame_output(vec![]).platform_output.accesskit_update.unwrap().nodes;
    let named = |label: &str| tree.iter().map(|(_, n)| n).find(|n| n.label() == Some(label)).cloned();
    for label in ["Size", "Labels", "Warm", "Cool", "Accent", "Shape", "Title", "Opacity", "Go"] {
        assert!(named(label).is_some(), "no control named {label:?}");
    }
    let go = named("Go").and_then(|n| n.bounds()).unwrap();
    let at = Pos2::new(((go.x0 + go.x1) / 2.0) as f32, ((go.y0 + go.y1) / 2.0) as f32);
    let before = layers(&u);
    u.button(at, true);
    u.button(at, false);
    assert_eq!(layers(&u), before + 1, "Go made the plugin draw a rectangle");
    assert_eq!(u.app.session.ds().unwrap().history.undo.len(), 1);
    assert_eq!(u.app.session.plugins.panels.len(), 1, "the panel stays open");
    // Its close button ends the session.
    u.app.run("plugin.close", json!({"id": "org.test.panel"}));
    u.frame(vec![]);
    assert_eq!(u.app.session.execute("plugin.ui", &json!({})).unwrap(), Value::Null);
}

#[test]
fn plugin_console_announces_errors_and_clears_the_headless_history_by_keyboard() {
    use crate::component_swap_search_tests::key;
    let mut u = Ui::new(Session::new());
    u.ctx.enable_accesskit();
    u.app.run("plugins.console", json!({}));
    u.frame(vec![]);
    let wasm = wat::parse_str(
        r#"(module (import "figcraft" "log" (func $log (param i32 i32)))
        (memory (export "memory") 1) (data (i32.const 0) "Oldest line")
        (func (export "figcraft_run") (param i32) (result i32) (local $i i32)
          (call $log (i32.const 0) (i32.const 11))
          (loop $fill (call $log (i32.const 0) (i32.const 0))
            (br_if $fill (i32.lt_u (local.tee $i (i32.add (local.get $i) (i32.const 1))) (i32.const 254))))
          unreachable))"#,
    )
    .unwrap();
    let id = "org.test.crash";
    let manifest = json!({"id": id, "name": "Crash test", "main": "p.wasm"});
    u.app.session.execute("plugin.import", &json!({"manifest": manifest, "wasm": base64::engine::general_purpose::STANDARD.encode(wasm)})).unwrap();
    assert!(u.app.session.execute("plugin.run", &json!({"id": id})).is_err());
    u.frame(vec![]);
    let tree = u.frame_output(vec![]).platform_output.accesskit_update.unwrap().nodes;
    let live_error = |nodes: &[(egui::accesskit::NodeId, egui::accesskit::Node)]| {
        nodes
            .iter()
            .find(|(_, n)| {
                n.live() == Some(egui::accesskit::Live::Polite) && n.label().is_some_and(|s| s.contains("Crash test") && s.contains("Error"))
            })
            .map(|(id, _)| *id)
    };
    let error_id = live_error(&tree).expect("new error announced");
    let oldest_visible = |nodes: &[(egui::accesskit::NodeId, egui::accesskit::Node)]| {
        let viewport = nodes.iter().find(|(_, n)| n.label() == Some("Plugin log history")).unwrap().1.bounds().unwrap();
        nodes.iter().any(|(_, n)| {
            n.label().into_iter().chain(n.value()).any(|s| s.contains("Oldest line"))
                && n.bounds().is_some_and(|r| r.y0 >= viewport.y0 - 1.0 && r.y1 <= viewport.y1 + 1.0)
        })
    };
    assert!(!oldest_visible(&tree));
    key(&mut u, egui::Key::Home);
    assert!(oldest_visible(&u.frame_output(vec![]).platform_output.accesskit_update.unwrap().nodes));
    key(&mut u, egui::Key::End);
    let one_log = wat::parse_str(
        r#"(module (import "figcraft" "log" (func $log (param i32 i32)))
        (memory (export "memory") 1) (func (export "figcraft_run") (param i32) (result i32)
        (call $log (i32.const 0) (i32.const 0)) (i32.const 0)))"#,
    )
    .unwrap();
    u.app
        .session
        .execute("plugin.import", &json!({"manifest": manifest, "wasm": base64::engine::general_purpose::STANDARD.encode(one_log)}))
        .unwrap();
    u.app.session.execute("plugin.run", &json!({"id": id})).unwrap();
    let tree = u.frame_output(vec![]).platform_output.accesskit_update.unwrap().nodes;
    assert_eq!(live_error(&tree), Some(error_id), "eviction preserves the live node's identity");
    key(&mut u, egui::Key::Tab);
    key(&mut u, egui::Key::Tab);
    key(&mut u, egui::Key::Enter);
    assert_eq!(u.app.session.execute("plugin.console", &json!({})).unwrap()["lines"], json!([]));
}

#[test]
fn scrolling_the_plugin_console_by_keyboard_leaves_the_selected_layer_in_place() {
    use crate::component_swap_search_tests::key;
    let mut s = Session::new();
    let r = s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 40, "height": 30})).unwrap();
    let a = figcraft_doc::NodeId(r["id"].as_u64().unwrap());
    s.execute("select.set", &json!({"ids": [a]})).unwrap();
    let mut u = Ui::new(s);
    let y = |u: &Ui| u.app.session.doc().unwrap().node(a).unwrap().transform.translation().y;
    // Without the console the key nudges the layer.
    let start = y(&u);
    key(&mut u, egui::Key::ArrowDown);
    let nudged = y(&u);
    assert!(nudged > start);
    u.app.run("plugins.console", json!({}));
    u.frame(vec![]);
    assert!(u.ctx.memory(|m| m.has_focus(egui::Id::unique("plugin_console_history"))));
    key(&mut u, egui::Key::ArrowDown);
    key(&mut u, egui::Key::ArrowUp);
    key(&mut u, egui::Key::ArrowDown);
    assert_eq!(y(&u), nudged, "the history took the arrows");
}

#[test]
fn an_open_plugin_panel_draws_no_frames_while_idle() {
    Harness::new(session()).assert_idle("a plugin panel");
}

/// Asserts a plugin colour field's swatch opens the picker on that field, a picked colour
/// reaches the plugin, and a second plugin's panel opens while the first remains (two panels
/// present).
#[test]
fn a_colour_field_opens_the_colour_picker_and_two_panels_show_side_by_side() {
    let mut u = Ui::new(session());
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let nodes = |u: &mut Ui| u.frame_output(vec![]).platform_output.accesskit_update.unwrap().nodes;
    // The swatch beside the accent field (named for that field, not just "Color") opens the
    // colour picker on the plugin field, not on another colour control in the window.
    let swatch = nodes(&mut u).iter().map(|(_, n)| n).find(|n| n.label() == Some("Accent Color")).and_then(|n| n.bounds()).unwrap();
    let at = Pos2::new(((swatch.x0 + swatch.x1) / 2.0) as f32, ((swatch.y0 + swatch.y1) / 2.0) as f32);
    u.button(at, true);
    u.button(at, false);
    let picked = Some(PickerTarget::PluginField { plugin: "org.test.panel".into(), control: "accent".into(), pending: None });
    assert_eq!(u.app.ui.picker, picked);
    u.frame(vec![]);
    assert_eq!(u.app.ui.picker, picked, "the picker shows the field's colour");
    // A colour picked there calls the plugin back with it.
    let before = layers(&u);
    crate::plugins_ui::set_field(&mut u.app, "org.test.panel", "accent", "#00FF00");
    assert_eq!(u.app.session.plugins.panel("org.test.panel").unwrap().values["accent"], "#00FF00");
    assert_eq!(layers(&u), before + 1);
    // A second plugin's panel opens beside the first.
    let other = json!({"id": "org.test.other", "name": "Other", "main": "p.wasm", "api": 2, "permissions": {"access": "write"}});
    let module = base64::engine::general_purpose::STANDARD.encode(panel_module());
    u.app.session.execute("plugin.import", &json!({"manifest": other, "wasm": module})).unwrap();
    u.app.session.execute("plugin.run", &json!({"id": "org.test.other"})).unwrap();
    u.frame(vec![]);
    let accents = nodes(&mut u).iter().filter(|(_, n)| n.label() == Some("Accent")).count();
    assert_eq!((accents, u.app.session.plugins.panels.len()), (2, 2), "both panels are drawn");
}

/// A panel shows its pictures at their size, named for screen readers; one that can't be decoded,
/// or is too large, shows its label instead; in a plugin written before API 10 an image isn't a
/// control `plugin.event` can use, even with a name.
#[test]
fn panel_images_show_named_or_fall_back_to_their_label() {
    let mut u = Ui::new(session());
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let nodes = u.frame_output(vec![]).platform_output.accesskit_update.unwrap().nodes;
    let images: Vec<_> = nodes.iter().map(|(_, n)| n).filter(|n| n.role() == egui::accesskit::Role::Image).collect();
    assert_eq!(images.len(), 1, "only the decodable picture is drawn");
    assert_eq!(images[0].label(), Some("Brand mark"));
    let b = images[0].bounds().unwrap();
    assert_eq!(((b.x1 - b.x0).round(), (b.y1 - b.y0).round()), (40.0, 20.0), "shown at its size");
    let text =
        |label: &str| nodes.iter().any(|(_, n)| n.role() != egui::accesskit::Role::Image && (n.label() == Some(label) || n.value() == Some(label)));
    assert!(text("Broken chart") && text("Too wide"), "a picture that can't be shown shows its label");
    let err = u.app.session.execute("plugin.event", &json!({"id": "org.test.panel", "control": "logo"})).unwrap_err();
    assert!(err.to_string().contains("no control `logo`"), "{err}");
}

/// A slider shows the value it is dragged to as it moves and calls the plugin back once, with
/// that value, when let go.
#[test]
fn a_slider_calls_the_plugin_back_once_when_let_go() {
    let mut u = Ui::new(session());
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let slider = |u: &mut Ui| {
        let nodes = u.frame_output(vec![]).platform_output.accesskit_update.unwrap().nodes;
        nodes.into_iter().map(|(_, n)| n).find(|n| n.role() == egui::accesskit::Role::Slider && n.label() == Some("Opacity")).unwrap()
    };
    let s = slider(&mut u);
    assert_eq!((s.min_numeric_value(), s.max_numeric_value(), s.numeric_value()), (Some(0.0), Some(100.0), Some(0.0)));
    let b = s.bounds().unwrap();
    let y = ((b.y0 + b.y1) / 2.0) as f32;
    let (from, to) = (Pos2::new(b.x0 as f32 + 6.0, y), Pos2::new(((b.x0 + b.x1) / 2.0) as f32, y));
    let before = layers(&u);
    u.drag_to(from, to);
    let live = slider(&mut u).numeric_value().unwrap();
    assert!((live - 50.0).abs() < 2.0, "the knob follows the drag: {live}");
    assert_eq!(layers(&u), before, "no call while dragging");
    u.button(to, false);
    assert_eq!(layers(&u), before + 1, "one call when let go");
    assert_eq!(u.app.session.ds().unwrap().history.undo.len(), 1);
    let value = u.app.session.plugins.panel("org.test.panel").unwrap().values["opacity"].as_f64().unwrap();
    assert!((value - live).abs() < 1e-9, "the plugin got the dragged value: {value}");
}

/// A trackpad or touch tap sends its press and release in one frame: the field it takes the
/// keyboard from commits in the frame the button is clicked, and the plugin gets both, in order.
#[test]
fn a_tap_on_a_button_keeps_what_was_typed_in_a_field() {
    let mut session = session();
    let open = &mut session.plugins.panels[0];
    open.panel.controls.retain(|p| matches!(p.name.as_str(), "size" | "go"));
    open.panel.controls.swap(0, 1);
    open.values.retain(|name, _| name == "size");
    let mut u = Ui::new(session);
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let at = |u: &mut Ui, label: &str| {
        let nodes = u.frame_output(vec![]).platform_output.accesskit_update.unwrap().nodes;
        let b = nodes.into_iter().map(|(_, n)| n).find(|n| n.label() == Some(label)).and_then(|n| n.bounds()).unwrap();
        Pos2::new(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32)
    };
    let size = at(&mut u, "Size");
    u.button(size, true);
    u.button(size, false);
    u.frame(vec![]);
    u.frame(vec![egui::Event::Text("33".into())]);
    let go = at(&mut u, "Go");
    let press = |pressed| egui::Event::PointerButton { pos: go, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    let before = layers(&u);
    u.frame(vec![egui::Event::PointerMoved(go), press(true), press(false)]);
    u.frame(vec![]);
    assert_eq!(u.app.session.plugins.panel("org.test.panel").unwrap().values["size"], 33.0, "the field's value arrived");
    assert_eq!(layers(&u), before + 2, "the field's commit and the button each called the plugin");
    let (message, _) = u.app.ui.toast.as_ref().expect("plugin callback output");
    let event: Value = serde_json::from_str(message.strip_prefix("event ").expect("recorded event")).unwrap();
    assert_eq!(event["event"]["control"], "go");
    assert_eq!(event["values"]["size"], 33.0);
}

/// A session with an API 10 plugin's panel open: a text field, a picture without a name, a named
/// one (pressed like a button), a named one that can't be shown, and a button, at `placement`.
fn pressable_images(placement: &str) -> Session {
    let spec = json!({"title": "Pictures", "placement": placement, "controls": [
        {"type": "text", "name": "caption", "label": "Caption"},
        {"type": "image", "label": "Plain picture", "data": png(30, 30)},
        {"type": "image", "name": "logo", "label": "Brand mark", "data": png(40, 20)},
        {"type": "image", "name": "chart", "label": "Broken chart", "data": "bm90IGFuIGltYWdl"},
        {"type": "button", "name": "go", "label": "Go"}
    ]});
    let manifest = json!({"id": "org.test.pictures", "name": "Pictures", "main": "p.wasm", "api": 10, "permissions": {"access": "write"}});
    let mut s = Session::new();
    let wasm = base64::engine::general_purpose::STANDARD.encode(module_showing(&spec));
    s.execute("plugin.import", &json!({"manifest": manifest, "wasm": wasm})).unwrap();
    s.execute("plugin.run", &json!({"id": "org.test.pictures"})).unwrap();
    s
}

/// The event the plugin was last called back with (its callback shows its input as a toast).
fn last_event(u: &Ui) -> Value {
    let (message, _) = u.app.ui.toast.as_ref().expect("plugin callback output");
    let input: Value = serde_json::from_str(message.strip_prefix("event ").expect("recorded event")).unwrap();
    input["event"].clone()
}

/// The middle of the control named `label` with `role`.
fn centre(u: &mut Ui, label: &str, role: egui::accesskit::Role) -> Pos2 {
    let nodes = u.frame_output(vec![]).platform_output.accesskit_update.unwrap().nodes;
    let b = nodes.into_iter().map(|(_, n)| n).find(|n| n.role() == role && n.label() == Some(label)).and_then(|n| n.bounds()).unwrap();
    Pos2::new(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32)
}

/// With API 10 a named picture is a button, named for screen readers by its label: a click calls
/// the plugin back with its name as the event, as a panel button does; so does one that can't be
/// shown (a click on its label). A picture without a name stays a picture and does nothing.
#[test]
fn a_named_image_calls_the_plugin_back_when_clicked_and_an_unnamed_one_does_nothing() {
    use egui::accesskit::Role;
    let mut u = Ui::new(pressable_images("floating"));
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let logo = centre(&mut u, "Brand mark", Role::Button);
    let before = layers(&u);
    u.button(logo, true);
    u.button(logo, false);
    assert_eq!(layers(&u), before + 1, "the click called the plugin back");
    assert_eq!(last_event(&u), json!({"control": "logo", "value": null}));
    assert_eq!(u.app.session.ds().unwrap().history.undo.len(), 1, "one undo step");
    let chart = centre(&mut u, "Broken chart", Role::Button);
    u.button(chart, true);
    u.button(chart, false);
    assert_eq!(layers(&u), before + 2);
    assert_eq!(last_event(&u)["control"], "chart");
    // The unnamed picture is still a picture, and a click on it calls nothing.
    let plain = centre(&mut u, "Plain picture", Role::Image);
    u.button(plain, true);
    u.button(plain, false);
    u.frame(vec![]);
    assert_eq!(layers(&u), before + 2, "an unnamed picture is inert");
    assert_eq!(u.app.session.plugins.panels.len(), 1, "the panel stays open");
}

/// In a docked panel, which the keyboard reaches with the sidebar (Shift+F6 from the canvas), Tab
/// reaches a named picture and never stops on an unnamed one; Enter and Space press it.
#[test]
fn tab_reaches_a_named_image_and_enter_or_space_presses_it() {
    let press = |u: &mut Ui, key: egui::Key| {
        let event = |pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
        u.frame(vec![event(true), event(false)]);
        u.frame(vec![]);
    };
    let mut u = Ui::new(pressable_images("sidebar"));
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    u.frame(vec![]);
    let shift_f6 = |pressed| egui::Event::Key { key: egui::Key::F6, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::SHIFT };
    u.frame(vec![shift_f6(true), shift_f6(false)]);
    u.frame(vec![]);
    let mut seen = vec![crate::a11y::focused_name(&u.ctx)];
    for _ in 0..200 {
        press(&mut u, egui::Key::Tab);
        let name = crate::a11y::focused_name(&u.ctx);
        if name == "Brand mark" {
            break;
        }
        seen.push(name);
    }
    assert_eq!(crate::a11y::focused_name(&u.ctx), "Brand mark", "Tab didn't reach the picture: {seen:?}");
    assert!(!seen.iter().any(|n| n == "Plain picture"), "an unnamed picture takes no keyboard: {seen:?}");
    let before = layers(&u);
    press(&mut u, egui::Key::Enter);
    assert_eq!(layers(&u), before + 1, "Enter pressed it");
    assert_eq!(last_event(&u)["control"], "logo");
    press(&mut u, egui::Key::Space);
    assert_eq!(layers(&u), before + 2, "Space pressed it");
    assert_eq!(last_event(&u)["control"], "logo");
}

/// `plugin.event` presses a named picture headless with API 10; a picture without a name can't be
/// addressed, and an image is no field (a value sent with it is ignored).
#[test]
fn plugin_event_presses_a_named_image() {
    let mut s = pressable_images("floating");
    let count = |s: &Session| {
        let ds = s.ds().unwrap();
        ds.doc.node(ds.page).unwrap().children.len()
    };
    let before = count(&s);
    s.execute("plugin.event", &json!({"id": "org.test.pictures", "control": "logo", "value": 5})).unwrap();
    assert!(!s.plugins.panel("org.test.pictures").unwrap().values.contains_key("logo"), "an image holds no value");
    assert_eq!(count(&s), before + 1);
    let err = s.execute("plugin.event", &json!({"id": "org.test.pictures", "control": ""})).unwrap_err();
    assert!(err.to_string().contains("control"), "{err}");
}
