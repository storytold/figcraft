//! Plugin panels and settings (ABI v2): a panel round trip with state kept between callbacks and
//! one undo step per callback that edits, settings that persist and are capped, junk panels and
//! values refused, a callback that runs out of fuel rolled back, closing ends the session. Test
//! plugins are WAT that do step `k` on their `k`-th call and output their input.

use serde_json::{Value, json};

use crate::components::tests::ex;
use crate::plugins_tests::{install, layer_count, lit, manifest, rect, undo_len};
use crate::{EngineError, Session};

/// Lays out a test plugin's strings and builds its module.
#[derive(Default)]
struct Wat {
    data: String,
    at: usize,
}

/// Where a refusal is copied to, and where the input is kept.
const REFUSAL: usize = 180_000;
const INPUT: usize = 200_000;

impl Wat {
    /// `text` in the module's memory: (address, length).
    fn s(&mut self, text: &str) -> (usize, usize) {
        let a = 1000 + self.at;
        self.data += &format!("(data (i32.const {a}) \"{}\")\n", lit(text));
        self.at += text.len();
        (a, text.len())
    }

    /// Output the reply (a refusal) and stop.
    fn refused() -> String {
        format!("(call $set_output (i32.const {REFUSAL}) (call $reply_read (i32.const {REFUSAL}) (i32.const 20000))) (return (i32.const 0))")
    }

    fn show(&mut self, spec: &Value) -> String {
        let (a, l) = self.s(&spec.to_string());
        format!("(if (call $ui_show (i32.const {a}) (i32.const {l})) (then {}))", Self::refused())
    }

    fn call(&mut self, cmd: &str, params: &Value) -> String {
        let ((a, l), (b, m)) = (self.s(cmd), self.s(&params.to_string()));
        format!(
            "(if (call $call (i32.const {a}) (i32.const {l}) (i32.const {b}) (i32.const {m})) (then {} ))",
            Self::refused().replace("(i32.const 0))", "(i32.const 1))")
        )
    }

    /// Set `key` to `json`; a refusal is the output.
    fn set(&mut self, key: &str, json: &str) -> String {
        let ((a, l), (b, m)) = (self.s(key), self.s(json));
        format!("(if (call $setting_set (i32.const {a}) (i32.const {l}) (i32.const {b}) (i32.const {m})) (then {}))", Self::refused())
    }

    /// When `key` is set, output its value and stop.
    fn get(&mut self, key: &str) -> String {
        let (a, l) = self.s(key);
        format!("(if (i32.eqz (call $setting_get (i32.const {a}) (i32.const {l}))) (then {}))", Self::refused())
    }

    fn build(self, steps: &[String]) -> Vec<u8> {
        let body: String =
            steps.iter().enumerate().map(|(i, s)| format!("(if (i32.eq (local.get $k) (i32.const {})) (then {s}))\n", i + 1)).collect();
        let wat = format!(
            r#"(module
              (import "figcraft" "call" (func $call (param i32 i32 i32 i32) (result i32)))
              (import "figcraft" "reply_read" (func $reply_read (param i32 i32) (result i32)))
              (import "figcraft" "set_output" (func $set_output (param i32 i32)))
              (import "figcraft" "ui_show" (func $ui_show (param i32 i32) (result i32)))
              (import "figcraft" "ui_close" (func $ui_close))
              (import "figcraft" "setting_get" (func $setting_get (param i32 i32) (result i32)))
              (import "figcraft" "setting_set" (func $setting_set (param i32 i32 i32 i32) (result i32)))
              (memory (export "memory") 4)
              {}
              (func (export "figcraft_run") (param $n i32) (result i32) (local $k i32)
                (drop (call $reply_read (i32.const {INPUT}) (local.get $n)))
                (i32.store (i32.const 0) (i32.add (i32.load (i32.const 0)) (i32.const 1)))
                (local.set $k (i32.load (i32.const 0)))
                {body}
                (call $set_output (i32.const {INPUT}) (local.get $n))
                (i32.const 0)))"#,
            self.data
        );
        wat::parse_str(&wat).unwrap_or_else(|e| panic!("{e}\n{wat}"))
    }
}

fn v2(id: &str) -> Value {
    let mut m = manifest(id, "write", &[]);
    m["api"] = json!(2);
    m
}

fn panel(title: &str) -> Value {
    json!({"title": title, "controls": [
        {"type": "note", "label": "Pick a size"},
        {"type": "number", "name": "n", "label": "Size", "value": 10, "min": 1, "max": 100},
        {"type": "list", "name": "palette", "options": ["Warm", "Cool"]},
        {"type": "color", "name": "accent", "value": "#FF5A5F"},
        {"type": "button", "name": "go", "label": "Go"}
    ]})
}

fn ui(s: &mut Session) -> Value {
    ex(s, "plugin.ui", json!({}))
}

fn event_err(s: &mut Session, p: Value) -> String {
    match s.execute("plugin.event", &p) {
        Ok(v) => panic!("accepted {p}: {v}"),
        Err(e) => {
            assert!(!matches!(e, EngineError::Internal { .. }), "{e}");
            e.to_string()
        }
    }
}

#[test]
fn editor_changes_coalesce_per_panel_and_require_api_16() {
    let mut s = Session::new();
    for (id, api) in [("old", 15), ("current", 16)] {
        let mut m = v2(id);
        m["api"] = json!(api);
        let mut w = Wat::default();
        let show = w.show(&panel("Watching"));
        install(&mut s, m, &w.build(&[show]));
        ex(&mut s, "plugin.run", json!({"id": id}));
    }
    let drain = json!({"id": "current", "changes": true});
    assert!(ex(&mut s, "plugin.event", drain.clone()).is_null());
    let first = rect(&mut s, 0.0);
    let second = rect(&mut s, 20.0);
    s.set_selection(vec![second]);
    assert_eq!(crate::plugins::pending_panel_events(&s), ["current"]);
    let out = ex(&mut s, "plugin.event", drain.clone());
    assert_eq!(out["output"]["event"]["changes"], json!(["selection", "document"]));
    assert_eq!(out["output"]["selection"], json!([second]));
    assert!(ex(&mut s, "plugin.event", drain.clone()).is_null());
    s.set_selection(vec![first]);
    assert_eq!(ex(&mut s, "plugin.event", drain.clone())["output"]["event"]["changes"], json!(["selection"]));
    ex(&mut s, "page.add", json!({"name": "Next"}));
    let out = ex(&mut s, "plugin.event", drain.clone());
    assert_eq!(out["output"]["event"]["changes"], json!(["selection", "page", "document"]));
    ex(&mut s, "page.select", json!({"index": 0}));
    assert_eq!(ex(&mut s, "plugin.event", drain.clone())["output"]["event"]["changes"], json!(["page"]));
    ex(&mut s, "page.rename", json!({"name": "Renamed"}));
    assert_eq!(ex(&mut s, "plugin.event", drain)["output"]["event"]["changes"], json!(["document"]));
    assert!(event_err(&mut s, json!({"id": "old", "changes": true})).contains("API 16"));
    assert!(crate::plugins::pending_panel_events(&s).is_empty());
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn native_saves_notify_only_watching_panels_in_the_saved_tab() {
    let mut s = Session::new();
    let dir = std::env::temp_dir().join(format!("figcraft-panel-save-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("private.figcraft");
    ex(&mut s, "file.saveAs", json!({"path": path}));
    for (id, opt_in) in [("listener", true), ("writer", true), ("ordinary", false)] {
        let mut m = v2(id);
        m["api"] = json!(16);
        let mut w = Wat::default();
        let mut spec = panel("Watching");
        if opt_in {
            spec["notifyOnSave"] = json!(true);
        }
        let mut steps = vec![w.show(&spec)];
        if id == "writer" {
            steps.push(w.call("shape.rectangle", &json!({"width": 10, "height": 10})));
        }
        install(&mut s, m, &w.build(&steps));
        ex(&mut s, "plugin.run", json!({"id": id}));
    }
    let pending = crate::plugins::pending_panel_events;
    let drain = json!({"id": "listener", "changes": true});
    assert!(s.execute("file.saveAs", &json!({"path": dir.join("absent").join("fail.figcraft")})).is_err());
    assert!(pending(&s).is_empty());
    ex(&mut s, "file.save", json!({}));
    ex(&mut s, "file.save", json!({}));
    assert_eq!(pending(&s), ["listener", "writer"]);
    let out = ex(&mut s, "plugin.event", drain.clone());
    assert_eq!(out["output"]["event"], json!({"changes": ["saved"]}));
    assert!(ex(&mut s, "plugin.event", drain.clone()).is_null());
    assert!(event_err(&mut s, json!({"id": "writer", "changes": true})).contains("may only read"));
    assert!(pending(&s).is_empty());

    let saved = crate::cmd::file::PreparedNativeSave::prepare(&mut s, &json!({})).unwrap().unwrap().write().unwrap();
    ex(&mut s, "file.new", json!({}));
    saved.commit(&mut s);
    let saw_save = |v: &Value| v["output"]["event"]["changes"].as_array().unwrap().contains(&json!("saved"));
    assert!(!saw_save(&ex(&mut s, "plugin.event", drain.clone())));
    ex(&mut s, "doc.switch", json!({"index": 0}));
    assert!(saw_save(&ex(&mut s, "plugin.event", drain)));
    std::fs::remove_dir_all(dir).unwrap();
}

/// Edit on the first `edits` callbacks, then refresh the displayed panel.
fn watch(s: &mut Session, id: &str, edits: usize) {
    let mut m = manifest(id, if edits > 0 { "write" } else { "read" }, &[]);
    m["api"] = json!(16);
    let mut w = Wat::default();
    let show = w.show(&panel("Watching"));
    let mut steps = vec![show];
    for i in 0..4 {
        steps.push(if i < edits {
            w.call("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10}))
        } else {
            w.show(&panel(&format!("Refresh {i}")))
        });
    }
    install(s, m, &w.build(&steps));
    ex(s, "plugin.run", json!({"id": id}));
}

#[test]
fn writing_panels_settle_and_history_keeps_observers_informed() {
    let mut s = Session::new();
    for (id, edits) in [("first", 1), ("observer", 0), ("second", 4)] {
        watch(&mut s, id, edits);
    }
    rect(&mut s, 15.0);
    let notify = |s: &mut Session, id: &str| ex(s, "plugin.event", json!({"id": id, "changes": true}));
    for id in crate::plugins::pending_panel_events(&s) {
        notify(&mut s, &id);
    }
    assert_eq!(layer_count(&s), 3);
    assert_eq!(crate::plugins::pending_panel_events(&s), ["observer"]);
    notify(&mut s, "observer");
    assert!(crate::plugins::pending_panel_events(&s).is_empty());
    ex(&mut s, "edit.undo", json!({}));
    assert_eq!(notify(&mut s, "first")["panel"]["title"], "Refresh 1");
    assert!(event_err(&mut s, json!({"id": "second", "changes": true})).contains("may only read"));
    notify(&mut s, "observer");
    assert_eq!(layer_count(&s), 2);
    assert!(s.redo().unwrap());
    assert_eq!(layer_count(&s), 3);
    assert_eq!(notify(&mut s, "first")["panel"]["title"], "Refresh 2");
    assert!(event_err(&mut s, json!({"id": "second", "changes": true})).contains("may only read"));
    rect(&mut s, 30.0);
    assert_eq!(crate::plugins::pending_panel_events(&s), ["first", "observer", "second"]);
}

#[test]
fn a_first_history_notification_cannot_replace_the_redo_step() {
    let mut s = Session::new();
    let survivor = rect(&mut s, 0.0);
    s.set_selection(Vec::new());
    rect(&mut s, 1.0);
    ex(&mut s, "file.new", json!({}));
    watch(&mut s, "writer", 4);
    watch(&mut s, "observer", 0);
    ex(&mut s, "doc.switch", json!({"index": 0}));
    for (command, count) in [("edit.undo", 1), ("edit.redo", 2)] {
        ex(&mut s, command, json!({}));
        if command == "edit.redo" {
            ex(&mut s, "doc.switch", json!({"index": 1}));
            rect(&mut s, 0.0);
            ex(&mut s, "plugin.event", json!({"id": "writer", "changes": true}));
            assert_eq!(layer_count(&s), 2, "a local change in the other tab is still writable");
            ex(&mut s, "doc.switch", json!({"index": 0}));
        }
        s.set_selection(vec![survivor]);
        assert!(event_err(&mut s, json!({"id": "writer", "changes": true})).contains("may only read"));
        let seen = ex(&mut s, "plugin.event", json!({"id": "observer", "changes": true}));
        assert!(seen["output"]["event"]["changes"].as_array().unwrap().contains(&json!("document")));
        assert_eq!(layer_count(&s), count);
        assert!(crate::plugins::pending_panel_events(&s).is_empty());
    }
}

#[test]
fn live_confirmations_and_peer_notifications_settle() {
    let mut room = crate::collab_live_tests::Room::new(figcraft_doc::Document::new("Shared"), 2, 35);
    let shared = room.s(1).active;
    ex(room.s(1), "file.new", json!({}));
    for peer in 0..2 {
        watch(room.s(peer), "writer", if peer == 0 { 1 } else { 4 });
        watch(room.s(peer), "observer", 0);
    }
    let notify = |s: &mut Session, id: &str| ex(s, "plugin.event", json!({"id": id, "changes": true}));
    for author in 0..2 {
        let other = 1 - author;
        let layer = rect(room.s(author), 10.0);
        notify(room.s(author), "writer");
        notify(room.s(author), "observer");
        room.settle();
        assert!(crate::plugins::pending_panel_events(room.s(author)).is_empty(), "acknowledging the local edit is silent");
        if author == 0 {
            ex(room.s(other), "doc.switch", json!({"index": shared}));
        }
        room.s(other).set_selection(vec![layer]);
        if author == 0 {
            assert!(event_err(room.s(other), json!({"id": "writer", "changes": true})).contains("may only read"));
        } else {
            assert_eq!(notify(room.s(other), "writer")["panel"]["title"], "Refresh 1");
        }
        let seen = notify(room.s(other), "observer");
        assert!(seen["output"]["event"]["changes"].as_array().unwrap().contains(&json!("document")));
        room.settle();
        room.check();
        for peer in 0..2 {
            assert!(crate::plugins::pending_panel_events(room.s(peer)).is_empty());
            assert_eq!(layer_count(room.s(peer)), 2 * (author + 1));
        }
    }
}

#[test]
fn rolling_back_a_tab_close_keeps_its_open_panel() {
    let mut s = Session::new();
    watch(&mut s, "observer", 0);
    let result = s.grouped("Close tab", |s| {
        s.execute("file.close", &json!({}))?;
        Err::<(), _>(EngineError::Other("rollback".into()))
    });
    assert!(matches!(result, Err(EngineError::Other(reason)) if reason == "rollback"));
    rect(&mut s, 0.0);
    let seen = ex(&mut s, "plugin.event", json!({"id": "observer", "changes": true}));
    assert_eq!(seen["panel"]["title"], "Refresh 0");
}

#[test]
fn rolling_back_a_new_tab_closes_the_panel_opened_in_it() {
    let mut s = Session::new();
    let result = s.grouped("Open tab", |s| {
        s.execute("file.new", &json!({}))?;
        watch(s, "observer", 0);
        Err::<(), _>(EngineError::Other("rollback".into()))
    });
    assert!(result.is_err());
    assert_eq!(s.docs.len(), 1);
    assert!(s.plugins.panel("observer").is_none());
}

#[test]
fn a_history_callback_cannot_archive_a_branch() {
    let mut s = Session::new();
    let branch = ex(&mut s, "branch.create", json!({"name": "Draft"}));
    ex(&mut s, "doc.switch", json!({"index": 0}));
    rect(&mut s, 0.0);
    let mut m = v2("writer");
    m["api"] = json!(16);
    let mut w = Wat::default();
    let show = w.show(&panel("Watching"));
    let archive = w.call("branch.archive", &json!({"id": branch["id"]}));
    install(&mut s, m, &w.build(&[show, archive]));
    ex(&mut s, "plugin.run", json!({"id": "writer"}));
    ex(&mut s, "edit.undo", json!({}));
    assert!(event_err(&mut s, json!({"id": "writer", "changes": true})).contains("changes the file's branches"));
    assert_eq!(ex(&mut s, "branch.list", json!({}))[0]["state"], "active");
    assert_eq!(s.docs.len(), 2);
    assert!(s.redo().unwrap());
}

#[test]
fn explicit_notifications_leave_previews_open() {
    let mut s = Session::new();
    watch(&mut s, "observer", 0);
    rect(&mut s, 1.0);
    let notify = json!({"id": "observer", "changes": true});
    let ds = s.ds_mut().unwrap();
    ds.text_preview = Some(ds.doc.clone());
    assert!(ex(&mut s, "plugin.event", notify.clone()).is_null());
    let ds = s.ds_mut().unwrap();
    assert!(ds.text_preview.take().is_some());
    ds.start_preview("v", "Earlier", 0, ds.doc.clone());
    assert!(ex(&mut s, "plugin.event", notify.clone()).is_null());
    assert!(s.ds_mut().unwrap().end_preview());
    assert!(!ex(&mut s, "plugin.event", notify).is_null());
}

#[test]
fn a_rejected_widget_redraw_consumes_the_notification() {
    use crate::live::{Access, Event, Role, VIEW_ONLY};
    use crate::live_tests::{info, push, serve_as, session};
    use crate::widgets_tests::W;

    let (mut s, script) = session();
    let mut w = W::default();
    let clicked = w.has(r#""target":"open""#);
    let show = w.show(&panel("Watching"));
    let render = w.render(&json!({"root": {"type": "frame", "children": [{"type": "rectangle", "target": "open"}]}}));
    let wasm = w.build(&format!("(if {clicked} (then {show} (return (i32.const 0)))) {render}"));
    let mut m = manifest("dial", "read", &[]);
    m["api"] = json!(16);
    m["widget"] = json!(true);
    install(&mut s, m, &wasm);
    let widget = ex(&mut s, "widget.insert", json!({"plugin": "dial", "x": 0, "y": 0}))["id"].clone();
    let (_server, id, welcome) = serve_as(s.doc().unwrap(), Access::View);
    ex(&mut s, "collab.join", json!({"link": "figcraft://join?host=a:1&file=f&token=t"}));
    let mut me = info(Role::Guest, id);
    me.access = Access::View;
    push(&script, vec![Event::Welcome { info: me, peers: vec![] }, welcome]);
    s.live_poll();
    ex(&mut s, "widget.click", json!({"id": widget, "target": "open"}));
    ex(&mut s, "select.set", json!({"ids": [widget]}));
    let notify = json!({"id": "dial", "changes": true});
    // A batch holds live sync until its commands have been validated. The widget redraw
    // succeeds inside the callback, then plugin.event rejects the edit to the shared document.
    let err = s.grouped("Panel event", |s| s.execute("plugin.event", &notify)).unwrap_err();
    assert!(matches!(err, EngineError::Disabled(ref cmd, ref reason) if cmd == "plugin.event" && reason == VIEW_ONLY), "{err}");
    assert!(crate::plugins::pending_panel_events(&s).is_empty());
    assert!(ex(&mut s, "plugin.event", notify).is_null());
}

#[test]
fn a_widget_change_callback_cannot_redraw_the_copy_in_a_branch() {
    use crate::widgets_tests::W;

    let module = |branch: &Value| {
        let mut w = W::default();
        let clicked = w.has(r#""target":"open""#);
        let changed = w.has(r#""changes""#);
        let show = w.show(&panel("Watching"));
        let open = w.call("branch.open", &json!({"id": branch}));
        let two = json!({"root": {"type": "frame", "children": [{"type": "rectangle", "target": "open"}, {"type": "rectangle"}]}});
        let redraw = w.render(&two);
        let render = w.render(&json!({"root": {"type": "frame", "children": [{"type": "rectangle", "target": "open"}]}}));
        w.build(&format!("(if {clicked} (then {show} (return (i32.const 0)))) (if {changed} (then {open} {redraw} (return (i32.const 0)))) {render}"))
    };
    let mut s = Session::new();
    let mut m = manifest("dial", "write", &[]);
    m["api"] = json!(16);
    m["widget"] = json!(true);
    install(&mut s, m.clone(), &module(&Value::Null));
    let widget = ex(&mut s, "widget.insert", json!({"plugin": "dial", "x": 0, "y": 0}))["id"].clone();
    let source = s.ds().unwrap().uid;
    // The branch holds a copy of the widget, with the same id.
    let branch = ex(&mut s, "branch.create", json!({"name": "Draft"}))["id"].clone();
    let draft = s.ds().unwrap().uid;
    let index = s.docs.iter().position(|d| d.uid == source).unwrap();
    ex(&mut s, "doc.switch", json!({"index": index}));
    install(&mut s, m, &module(&branch));
    ex(&mut s, "widget.click", json!({"id": widget, "target": "open"}));
    let children = |s: &Session, uid| {
        let ds = s.docs.iter().find(|d| d.uid == uid).unwrap();
        ds.doc.node(serde_json::from_value(widget.clone()).unwrap()).unwrap().children.len()
    };
    let before = children(&s, draft);
    rect(&mut s, 30.0);
    // Refused before it switches: even a switch there and back would let it edit the branch.
    let out = ex(&mut s, "plugin.event", json!({"id": "dial", "changes": true}));
    assert!(out["output"].to_string().contains("switches tabs"), "{out}");
    assert_eq!(children(&s, draft), before, "the branch's copy of the widget is untouched");
    assert_eq!(s.ds().unwrap().uid, source, "the switch was rolled back");
    assert!(s.plugins.panel("dial").is_some(), "the panel stays open");
}

#[test]
fn a_history_notification_cannot_schedule_a_widget_timer() {
    use crate::widgets_tests::W;

    let mut s = Session::new();
    let mut w = W::default();
    let clicked = w.has(r#""target":"open""#);
    let changed = w.has(r#""changes""#);
    let show = w.show(&panel("Watching"));
    let timer = w.timer(&json!({"name": "later", "afterMs": 60_000.0}));
    let render = w.render(&json!({"root": {"type": "frame", "children": [{"type": "rectangle", "target": "open"}]}}));
    let wasm = w.build(&format!("(if {clicked} (then {show} (return (i32.const 0)))) (if {changed} (then {timer} (return (i32.const 0)))) {render}"));
    let mut m = manifest("dial", "write", &[]);
    m["api"] = json!(16);
    m["widget"] = json!(true);
    install(&mut s, m, &wasm);
    let widget = ex(&mut s, "widget.insert", json!({"plugin": "dial", "x": 0, "y": 0}))["id"].clone();
    ex(&mut s, "widget.click", json!({"id": widget, "target": "open"}));
    let notify = json!({"id": "dial", "changes": true});
    rect(&mut s, 30.0);
    ex(&mut s, "plugin.event", notify.clone());
    assert_eq!(s.plugins.timers.len(), 1, "a local change may schedule a timer");
    s.plugins.timers.clear();
    ex(&mut s, "edit.undo", json!({}));
    assert!(event_err(&mut s, notify).contains("read-only"));
    assert!(s.plugins.timers.is_empty(), "an undo notification schedules no deferred edit");
}

#[test]
fn a_collaborator_deleting_the_widget_closes_its_panel_without_a_callback() {
    use crate::live::{Event, Role};
    use crate::live_tests::{info, push, serve, session};
    use crate::widgets_tests::W;
    use figcraft_collab::message::{ClientMsg, ServerMsg};
    use figcraft_collab::{Client, NoRecompute, Outgoing};

    let (mut s, script) = session();
    let mut w = W::default();
    let clicked = w.has(r#""target":"open""#);
    let show = w.show(&panel("Watching"));
    let render = w.render(&json!({"root": {"type": "frame", "children": [{"type": "rectangle", "target": "open"}]}}));
    let wasm = w.build(&format!("(if {clicked} (then {show} (return (i32.const 0)))) {render}"));
    let mut m = manifest("dial", "write", &[]);
    m["api"] = json!(16);
    m["widget"] = json!(true);
    install(&mut s, m, &wasm);
    let widget = ex(&mut s, "widget.insert", json!({"plugin": "dial", "x": 0, "y": 0}))["id"].clone();
    let (mut server, id, welcome) = serve(s.doc().unwrap());
    ex(&mut s, "collab.join", json!({"link": "figcraft://join?host=a:1&file=f&token=t"}));
    push(&script, vec![Event::Welcome { info: info(Role::Guest, id), peers: vec![] }, welcome]);
    s.live_poll();
    ex(&mut s, "widget.click", json!({"id": widget, "target": "open"}));
    assert!(s.plugins.panel("dial").is_some());

    let ClientMsg::Hello(h) = Client::hello("f", "", "Bo", "") else { panic!() };
    let (bo_id, outs) = server.join(h).unwrap();
    let Some(Outgoing::To(_, welcome)) = outs.into_iter().next() else { panic!() };
    let mut bo = Client::join(welcome).unwrap();
    let mut d = bo.document().clone();
    d.remove(serde_json::from_value(widget).unwrap()).unwrap();
    let batch = bo.edit(&d).unwrap().unwrap();
    for o in server.receive(bo_id, batch) {
        if let Outgoing::All(m @ ServerMsg::Changes(_)) = o {
            bo.receive(m.clone(), &NoRecompute).unwrap();
            push(&script, vec![Event::Sync(m)]);
        }
    }
    s.live_poll();
    assert!(s.plugins.panel("dial").is_none(), "the panel closed as the deletion arrived");
    assert!(crate::plugins::pending_panel_events(&s).is_empty(), "nothing is left to call back");
}

#[test]
fn visiting_a_tab_a_callback_opened_tells_observers_again() {
    let mut s = Session::new();
    let switch = |s: &mut Session, uid| {
        let index = s.docs.iter().position(|d| d.uid == uid).unwrap();
        ex(s, "doc.switch", json!({"index": index}));
    };
    let main = s.ds().unwrap().uid;
    // Two tabs of another window.
    let elsewhere: Vec<u64> = (0..2)
        .map(|_| {
            ex(&mut s, "file.new", json!({}));
            s.ds().unwrap().uid
        })
        .collect();
    switch(&mut s, main);
    let branch = ex(&mut s, "branch.create", json!({"name": "Draft"}))["id"].clone();
    let draft = s.ds().unwrap().uid;
    let shape = rect(&mut s, 0.0);
    switch(&mut s, main);
    watch(&mut s, "observer", 0);
    let mut w = Wat::default();
    let steps = [w.show(&panel("Opener")), w.call("branch.open", &json!({"id": branch}))];
    let mut m = manifest("opener", "write", &[]);
    m["api"] = json!(16);
    install(&mut s, m, &w.build(&steps));
    ex(&mut s, "plugin.run", json!({"id": "opener"}));
    rect(&mut s, 30.0);
    let notify = |s: &mut Session, id: &str| ex(s, "plugin.event", json!({"id": id, "changes": true}));
    notify(&mut s, "observer");
    notify(&mut s, "opener");
    assert_eq!(s.ds().unwrap().uid, draft, "the callback opened the branch");
    assert!(crate::plugins::pending_panel_events(&s).is_empty(), "its own switch wakes no observer");
    // The other window draws (its tab is the session's while it does) and switches its tabs.
    let index = |s: &Session, uid| s.docs.iter().position(|d| d.uid == uid).unwrap();
    s.active = index(&s, elsewhere[0]);
    switch(&mut s, elsewhere[1]);
    s.active = index(&s, draft);
    assert!(crate::plugins::pending_panel_events(&s).is_empty(), "navigating in another window wakes no observer");
    switch(&mut s, main);
    switch(&mut s, draft);
    assert!(crate::plugins::pending_panel_events(&s).contains(&"observer".to_string()), "a visit is a change");
    assert_eq!(notify(&mut s, "observer")["output"]["selection"], json!([shape]), "the observer sees the branch's selection");
}

#[test]
fn a_panel_button_leaving_a_callback_opened_tab_ends_its_suppression() {
    let mut s = Session::new();
    let switch = |s: &mut Session, uid| {
        let index = s.docs.iter().position(|d| d.uid == uid).unwrap();
        ex(s, "doc.switch", json!({"index": index}));
    };
    let main = s.ds().unwrap().uid;
    let mut branches = Vec::new();
    for name in ["A", "B"] {
        let id = ex(&mut s, "branch.create", json!({"name": name}))["id"].clone();
        branches.push((id, s.ds().unwrap().uid));
        switch(&mut s, main);
    }
    let [(a_id, a), (b_id, b)] = [branches[0].clone(), branches[1].clone()];
    switch(&mut s, a);
    watch(&mut s, "observer", 0);
    // Its change callback opens B; its button goes back to A.
    let mut w = Wat::default();
    let steps = [w.show(&panel("Opener")), w.call("branch.open", &json!({"id": b_id})), w.call("branch.open", &json!({"id": a_id}))];
    let mut m = manifest("opener", "write", &[]);
    m["api"] = json!(16);
    install(&mut s, m, &w.build(&steps));
    ex(&mut s, "plugin.run", json!({"id": "opener"}));
    rect(&mut s, 30.0);
    ex(&mut s, "plugin.event", json!({"id": "observer", "changes": true}));
    ex(&mut s, "plugin.event", json!({"id": "opener", "changes": true}));
    assert_eq!(s.ds().unwrap().uid, b, "the change callback opened B");
    assert!(crate::plugins::pending_panel_events(&s).is_empty());
    ex(&mut s, "plugin.event", json!({"id": "opener", "control": "go"}));
    assert_eq!(s.ds().unwrap().uid, a, "the button went back to A");
    switch(&mut s, b);
    assert!(crate::plugins::pending_panel_events(&s).contains(&"observer".to_string()), "visiting B again is a change");
}

#[test]
fn deleting_a_widget_closes_the_panel_it_opened() {
    use crate::widgets_tests::W;

    let mut s = Session::new();
    let mut w = W::default();
    let clicked = w.has(r#""target":"open""#);
    let show = w.show(&panel("Watching"));
    let render = w.render(&json!({"root": {"type": "frame", "children": [{"type": "rectangle", "target": "open"}]}}));
    let wasm = w.build(&format!("(if {clicked} (then {show} (return (i32.const 0)))) {render}"));
    let mut m = manifest("dial", "write", &[]);
    m["api"] = json!(16);
    m["widget"] = json!(true);
    install(&mut s, m, &wasm);
    let widget = ex(&mut s, "widget.insert", json!({"plugin": "dial", "x": 0, "y": 0}))["id"].clone();
    ex(&mut s, "widget.click", json!({"id": widget, "target": "open"}));
    assert!(s.plugins.panel("dial").is_some());
    ex(&mut s, "edit.delete", json!({"ids": [widget]}));
    assert!(s.plugins.panel("dial").is_none(), "the widget's panel closed with it");
    rect(&mut s, 30.0);
    assert!(crate::plugins::pending_panel_events(&s).is_empty(), "later changes call no panel");
}

/// Install widget plugin `dial` (API 16, may edit): a click opens branch `opens` (if any) and then
/// its panel, a panel callback whose input has `when` calls `then` (if any), anything else draws it.
fn dial(s: &mut Session, opens: Option<&Value>, when: &str, then: Option<(&str, Value)>) {
    let mut w = crate::widgets_tests::W::default();
    let clicked = w.has(r#""target":"open""#);
    let open = opens.map(|id| w.call("branch.open", &json!({"id": id}))).unwrap_or_default();
    let called = w.has(when);
    let then = then.map(|(command, params)| w.call(command, &params)).unwrap_or_default();
    let show = w.show(&panel("Watching"));
    let render = w.render(&json!({"root": {"type": "frame", "children": [{"type": "rectangle", "target": "open"}]}}));
    let wasm =
        w.build(&format!("(if {clicked} (then {open} {show} (return (i32.const 0)))) (if {called} (then {then} (return (i32.const 0)))) {render}"));
    let mut m = manifest("dial", "write", &[]);
    m["api"] = json!(16);
    m["widget"] = json!(true);
    install(s, m, &wasm);
}

#[test]
fn a_widget_change_callback_cannot_create_a_branch() {
    let mut s = Session::new();
    dial(&mut s, None, r#""changes""#, Some(("branch.create", json!({"name": "Draft"}))));
    let widget = ex(&mut s, "widget.insert", json!({"plugin": "dial", "x": 0, "y": 0}))["id"].clone();
    ex(&mut s, "widget.click", json!({"id": widget, "target": "open"}));
    rect(&mut s, 30.0);
    let out = ex(&mut s, "plugin.event", json!({"id": "dial", "changes": true}));
    assert!(out["output"].to_string().contains("changes the file's branches"), "{out}");
    assert_eq!(ex(&mut s, "branch.list", json!({})), json!([]), "no branch was made");
}

#[test]
fn a_widget_panel_stays_open_while_an_earlier_version_shows() {
    let mut s = Session::new();
    let earlier = s.ds().unwrap().doc.clone();
    dial(&mut s, None, r#""control""#, None);
    let widget = ex(&mut s, "widget.insert", json!({"plugin": "dial", "x": 0, "y": 0}))["id"].clone();
    ex(&mut s, "widget.click", json!({"id": widget, "target": "open"}));
    s.ds_mut().unwrap().start_preview("v", "Earlier", 0, earlier);
    ui(&mut s);
    assert!(s.plugins.panel("dial").is_some(), "the version shown has no widget, the file still does");
    assert!(s.ds_mut().unwrap().end_preview());
    ui(&mut s);
    assert!(s.plugins.panel("dial").is_some());
}

#[test]
fn a_widget_click_that_opens_a_branch_keeps_its_panel_in_the_widget_s_file() {
    let mut s = Session::new();
    dial(&mut s, None, r#""control""#, None);
    let widget = ex(&mut s, "widget.insert", json!({"plugin": "dial", "x": 0, "y": 0}))["id"].clone();
    let source = s.ds().unwrap().uid;
    let branch = ex(&mut s, "branch.create", json!({"name": "Draft"}))["id"].clone();
    let index = s.docs.iter().position(|d| d.uid == source).unwrap();
    ex(&mut s, "doc.switch", json!({"index": index}));
    dial(&mut s, Some(&branch), r#""control""#, None);
    ex(&mut s, "widget.click", json!({"id": widget, "target": "open"}));
    assert_ne!(s.ds().unwrap().uid, source, "the click opened the branch");
    assert_eq!(s.plugins.panel("dial").unwrap().opening_file, Some(source));
    // The branch holds a copy of the widget with the same id: its buttons wait for the widget's file.
    let go = json!({"id": "dial", "control": "go"});
    assert!(event_err(&mut s, go.clone()).contains("another tab"));
    ex(&mut s, "doc.switch", json!({"index": index}));
    ex(&mut s, "plugin.event", go);
}

#[test]
fn a_batch_reports_the_panel_its_callback_closed() {
    let mut s = Session::new();
    dial(&mut s, None, r#""control""#, None);
    let widget = ex(&mut s, "widget.insert", json!({"plugin": "dial", "x": 0, "y": 0}))["id"].clone();
    dial(&mut s, None, r#""control""#, Some(("edit.delete", json!({"ids": [widget]}))));
    ex(&mut s, "widget.click", json!({"id": widget, "target": "open"}));
    let step = json!({"command": "plugin.event", "params": {"id": "dial", "control": "go"}});
    let out = ex(&mut s, "command.batch", json!({"commands": [step]}));
    assert!(s.plugins.panel("dial").is_none());
    assert!(out[0]["panel"].is_null(), "{out}");
}

#[test]
fn a_script_s_results_report_the_panel_its_callback_closed() {
    let mut s = Session::new();
    dial(&mut s, None, r#""control""#, None);
    let widget = ex(&mut s, "widget.insert", json!({"plugin": "dial", "x": 0, "y": 0}))["id"].clone();
    dial(&mut s, None, r#""control""#, Some(("edit.delete", json!({"ids": [widget]}))));
    ex(&mut s, "widget.click", json!({"id": widget, "target": "open"}));
    // As the command-line script runner does: its own group, step by step.
    let step = crate::BatchStep { command: "plugin.event".into(), params: json!({"id": "dial", "control": "go"}), name: None };
    let mut scope = crate::BatchScope::new(std::slice::from_ref(&step)).unwrap();
    s.grouped("Script", |s| s.batch_step(&mut scope, &step.command, &step.params)).unwrap();
    assert!(s.plugins.panel("dial").is_none());
    assert!(!scope.results()[0]["panel"].is_null(), "while the script ran, the step's panel was open");
    assert_eq!(s.batch_results(scope)[0].get("panel"), Some(&Value::Null), "the script's end closed it");
}

#[test]
fn a_script_s_results_are_settled_without_copying_them() {
    let s = Session::new();
    let mut scope = crate::BatchScope::default();
    scope.push(json!({"data": "x".repeat(4096)}));
    let data = |v: &Value| v["data"].as_str().unwrap().as_ptr();
    let held = data(&scope.results()[0]);
    assert_eq!(data(&s.batch_results(scope)[0]), held, "the result is the one the script made, not a copy");
}

#[test]
fn each_batch_step_reports_the_panel_as_it_left_it() {
    let mut s = Session::new();
    watch(&mut s, "observer", 0);
    // Each callback redraws the panel with a title of its own.
    let set = |n: u32| json!({"command": "plugin.event", "params": {"id": "observer", "control": "n", "value": n}});
    let out = ex(&mut s, "command.batch", json!({"commands": [set(5), set(7)]}));
    assert_eq!(out[0]["panel"]["title"], "Refresh 0", "{out}");
    assert_eq!(out[1]["panel"]["title"], "Refresh 1", "{out}");
}

/// Save a library file with a Chip component at `path`, link it to `s`'s file and place a Chip:
/// the instance's id.
fn chip_from_a_library(s: &mut Session, path: &str) -> Value {
    let mut lib = Session::new();
    let chip = ex(&mut lib, "frame.create", json!({"x": 0, "y": 0, "width": 40, "height": 20, "name": "Chip"}))["id"].clone();
    ex(&mut lib, "component.create", json!({"ids": [chip]}));
    let library = ex(&mut lib, "library.publish", json!({"description": "Kit"}))["id"].clone();
    ex(&mut lib, "file.saveAs", json!({"path": path}));
    ex(s, "library.add", json!({"path": path}));
    ex(s, "library.place", json!({"library": library, "component": "Chip", "x": 0, "y": 100}))["id"].clone()
}

#[test]
fn a_widget_change_callback_cannot_return_to_an_instance_in_another_tab() {
    let path = std::env::temp_dir().join(format!("figcraft-panel-return-{}.figcraft", std::process::id())).to_string_lossy().into_owned();
    let mut s = Session::new();
    let placed = chip_from_a_library(&mut s, &path);
    let source = s.ds().unwrap().uid;
    // A widget in the library's file, whose change callback goes back to the instance.
    ex(&mut s, "file.open", json!({"path": path}));
    let library_tab = s.ds().unwrap().uid;
    dial(&mut s, None, r#""changes""#, Some(("component.returnToInstance", json!({}))));
    let widget = ex(&mut s, "widget.insert", json!({"plugin": "dial", "x": 300, "y": 0}))["id"].clone();
    ex(&mut s, "widget.click", json!({"id": widget, "target": "open"}));
    // You go from the instance to its main, which leaves the way back.
    let index = s.docs.iter().position(|d| d.uid == source).unwrap();
    ex(&mut s, "doc.switch", json!({"index": index}));
    let main = ex(&mut s, "component.goToMain", json!({"id": placed}))["id"].clone();
    let _ = std::fs::remove_file(&path);
    let view = |s: &Session| format!("{:?}", s.docs.iter().find(|d| d.uid == source).unwrap().view);
    let before = view(&s);
    // Renaming the main changes the file but keeps it selected, so the way back stays.
    ex(&mut s, "node.set", json!({"id": main, "props": {"name": "Chip 2"}}));
    let out = ex(&mut s, "plugin.event", json!({"id": "dial", "changes": true}));
    assert!(out["output"].to_string().contains("would switch tabs"), "{out}");
    assert_eq!(s.ds().unwrap().uid, library_tab);
    assert_eq!(s.return_to_instance_target(), Some(source), "the way back is still there");
    assert_eq!(view(&s), before, "the instance's tab didn't move");
}

#[test]
fn a_widget_change_callback_cannot_visit_a_library_and_come_back() {
    use crate::widgets_tests::W;

    let path = std::env::temp_dir().join(format!("figcraft-panel-visit-{}.figcraft", std::process::id())).to_string_lossy().into_owned();
    let mut s = Session::new();
    let placed = chip_from_a_library(&mut s, &path);
    // The change callback goes to the chip's main in the library's file, draws there and comes back.
    let mut w = W::default();
    let clicked = w.has(r#""target":"open""#);
    let changed = w.has(r#""changes""#);
    let show = w.show(&panel("Watching"));
    let visit = w.call("component.goToMain", &json!({"id": placed}));
    let draw = w.call("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10}));
    let back = w.call("component.returnToInstance", &json!({}));
    let render = w.render(&json!({"root": {"type": "frame", "children": [{"type": "rectangle", "target": "open"}]}}));
    let wasm = w.build(&format!(
        "(if {clicked} (then {show} (return (i32.const 0)))) (if {changed} (then {visit} {draw} {back} (return (i32.const 0)))) {render}"
    ));
    let mut m = manifest("dial", "write", &[]);
    m["api"] = json!(16);
    m["widget"] = json!(true);
    install(&mut s, m, &wasm);
    let widget = ex(&mut s, "widget.insert", json!({"plugin": "dial", "x": 0, "y": 0}))["id"].clone();
    ex(&mut s, "widget.click", json!({"id": widget, "target": "open"}));
    let source = s.ds().unwrap().uid;
    let tabs = s.docs.len();
    rect(&mut s, 30.0);
    let out = ex(&mut s, "plugin.event", json!({"id": "dial", "changes": true}));
    assert!(out["output"].to_string().contains("would switch tabs"), "{out}");
    assert_eq!((s.ds().unwrap().uid, s.docs.len()), (source, tabs), "no library tab was opened");
    // With the library already open in a tab, refused before it comes to the front or moves.
    ex(&mut s, "file.open", json!({"path": path}));
    let library_tab = s.ds().unwrap().uid;
    let index = s.docs.iter().position(|d| d.uid == source).unwrap();
    ex(&mut s, "doc.switch", json!({"index": index}));
    let seen = |s: &Session| {
        let tab = s.docs.iter().find(|d| d.uid == library_tab).unwrap();
        format!("{:?} {:?} {:?} {:?}", tab.view, tab.selection, tab.page, s.prefs.recent_files)
    };
    let before = seen(&s);
    rect(&mut s, 40.0);
    let out = ex(&mut s, "plugin.event", json!({"id": "dial", "changes": true}));
    let _ = std::fs::remove_file(&path);
    assert!(out["output"].to_string().contains("would switch tabs"), "{out}");
    assert_eq!(s.ds().unwrap().uid, source);
    assert_eq!(seen(&s), before, "the library's tab and the recent files are untouched");
}

#[test]
fn a_history_notification_cannot_visit_an_open_library() {
    let path = std::env::temp_dir().join(format!("figcraft-panel-undo-visit-{}.figcraft", std::process::id())).to_string_lossy().into_owned();
    let mut s = Session::new();
    let placed = chip_from_a_library(&mut s, &path);
    ex(&mut s, "file.open", json!({"path": path}));
    let library_tab = s.ds().unwrap().uid;
    ex(&mut s, "doc.switch", json!({"index": 0}));
    let source = s.ds().unwrap().uid;
    // A panel (no widget) that redraws on its first change and goes to the chip's main on the next.
    let mut m = v2("visitor");
    m["api"] = json!(16);
    let mut w = Wat::default();
    let show = w.show(&panel("Watching"));
    let refresh = w.show(&panel("Refresh"));
    let visit = w.call("component.goToMain", &json!({"id": placed}));
    install(&mut s, m, &w.build(&[show, refresh, visit]));
    ex(&mut s, "plugin.run", json!({"id": "visitor"}));
    rect(&mut s, 40.0);
    ex(&mut s, "plugin.event", json!({"id": "visitor", "changes": true}));
    let seen = |s: &Session| {
        let tab = s.docs.iter().find(|d| d.uid == library_tab).unwrap();
        format!("{:?} {:?} {:?} {:?}", tab.view, tab.selection, tab.page, s.prefs.recent_files)
    };
    let before = seen(&s);
    ex(&mut s, "edit.undo", json!({}));
    let out = s.execute("plugin.event", &json!({"id": "visitor", "changes": true}));
    let _ = std::fs::remove_file(&path);
    assert!(format!("{out:?}").contains("would switch tabs"), "{out:?}");
    assert_eq!(s.ds().unwrap().uid, source);
    assert_eq!(seen(&s), before, "the library's tab and the recent files are untouched");
}

#[test]
fn a_callback_that_deletes_its_widget_reports_its_panel_closed() {
    let mut s = Session::new();
    dial(&mut s, None, r#""control""#, None);
    let widget = ex(&mut s, "widget.insert", json!({"plugin": "dial", "x": 0, "y": 0}))["id"].clone();
    dial(&mut s, None, r#""control""#, Some(("edit.delete", json!({"ids": [widget]}))));
    ex(&mut s, "widget.click", json!({"id": widget, "target": "open"}));
    let out = ex(&mut s, "plugin.event", json!({"id": "dial", "control": "go"}));
    assert!(s.plugins.panel("dial").is_none());
    assert!(out["panel"].is_null(), "{out}");
}

#[test]
fn an_undo_in_a_failed_batch_leaves_callbacks_writable() {
    let mut s = Session::new();
    watch(&mut s, "writer", 4);
    rect(&mut s, 0.0);
    ex(&mut s, "plugin.event", json!({"id": "writer", "changes": true}));
    let result = s.grouped("Undo then fail", |s| {
        s.execute("edit.undo", &json!({}))?;
        Err::<(), _>(EngineError::Other("rollback".into()))
    });
    assert!(result.is_err());
    let layers = layer_count(&s);
    rect(&mut s, 5.0);
    ex(&mut s, "plugin.event", json!({"id": "writer", "changes": true}));
    assert_eq!(layer_count(&s), layers + 2, "the callback after the rolled-back undo could edit");
}

#[test]
fn a_panel_reopened_in_a_failed_batch_after_an_undo_stays_writable() {
    let mut s = Session::new();
    watch(&mut s, "writer", 4);
    rect(&mut s, 0.0);
    ex(&mut s, "plugin.event", json!({"id": "writer", "changes": true}));
    ex(&mut s, "edit.undo", json!({}));
    // The undo is pending for the old panel; the new one opens after it.
    let result = s.grouped("Reopen, fail", |s| {
        s.execute("plugin.run", &json!({"id": "writer"}))?;
        Err::<(), _>(EngineError::Other("rollback".into()))
    });
    assert!(result.is_err());
    let layers = layer_count(&s);
    rect(&mut s, 5.0);
    ex(&mut s, "plugin.event", json!({"id": "writer", "changes": true}));
    assert_eq!(layer_count(&s), layers + 2, "the new panel never saw the undo, so its callback could edit");
}

#[test]
fn a_panel_opened_in_a_failed_batch_before_an_undo_stays_writable() {
    let mut s = Session::new();
    rect(&mut s, 0.0);
    let result = s.grouped("Open, undo, fail", |s| {
        watch(s, "writer", 4);
        s.execute("edit.undo", &json!({}))?;
        Err::<(), _>(EngineError::Other("rollback".into()))
    });
    assert!(result.is_err());
    assert!(s.plugins.panel("writer").is_some(), "the panel's tab is still open");
    let layers = layer_count(&s);
    rect(&mut s, 5.0);
    ex(&mut s, "plugin.event", json!({"id": "writer", "changes": true}));
    assert_eq!(layer_count(&s), layers + 2, "the undo never happened, so the callback could edit");
}

#[test]
fn undoing_a_widget_s_insertion_closes_its_panel() {
    let mut s = Session::new();
    dial(&mut s, None, r#""control""#, None);
    let widget = ex(&mut s, "widget.insert", json!({"plugin": "dial", "x": 0, "y": 0}))["id"].clone();
    ex(&mut s, "widget.click", json!({"id": widget, "target": "open"}));
    let id = serde_json::from_value(widget).unwrap();
    while s.ds().unwrap().doc.node(id).is_some() {
        assert!(s.undo().unwrap());
    }
    assert!(s.plugins.panel("dial").is_none());
}

#[test]
fn a_batch_refuses_a_live_undo_and_keeps_the_widget_s_panel() {
    use crate::live::{Event, Role};
    use crate::live_tests::{info, push, serve, session};

    let (mut s, script) = session();
    let (_server, id, welcome) = serve(s.doc().unwrap());
    ex(&mut s, "collab.join", json!({"link": "figcraft://join?host=a:1&file=f&token=t"}));
    push(&script, vec![Event::Welcome { info: info(Role::Guest, id), peers: vec![] }, welcome]);
    s.live_poll();
    dial(&mut s, None, r#""control""#, None);
    let widget = ex(&mut s, "widget.insert", json!({"plugin": "dial", "x": 0, "y": 0}))["id"].clone();
    ex(&mut s, "widget.click", json!({"id": widget, "target": "open"}));
    let node = serde_json::from_value(widget).unwrap();
    // Collaborators would get a live undo at once, so a batch that fails later can't take it back.
    let result = s.grouped("Undo then fail", |s| {
        s.execute("edit.undo", &json!({}))?;
        Err::<(), _>(EngineError::Other("rollback".into()))
    });
    assert!(matches!(result, Err(EngineError::Disabled(ref id, _)) if id == "edit.undo"), "{result:?}");
    assert!(s.doc().unwrap().node(node).is_some());
    assert!(s.plugins.panel("dial").is_some(), "the refused undo closed no panel");
    ex(&mut s, "edit.undo", json!({}));
    assert!(s.doc().unwrap().node(node).is_none(), "an undo of its own still works");
    assert!(s.plugins.panel("dial").is_none());
}

#[test]
fn a_panel_round_trip_keeps_state_and_edits_are_one_undo_step_per_callback() {
    let mut s = Session::new();
    let mut w = Wat::default();
    let steps = [
        w.show(&panel("Sizes")),
        String::new(),
        format!(
            "{} {}",
            w.call("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})),
            w.show(&json!({"title": "Done", "controls": [{"type": "number", "name": "n"}]}))
        ),
        "(call $ui_close)".into(),
    ];
    install(&mut s, v2("org.test.panel"), &w.build(&steps));
    let out = ex(&mut s, "plugin.run", json!({"id": "org.test.panel"}));
    assert_eq!(out["output"]["api"], 2);
    assert_eq!(out["panel"]["title"], "Sizes");
    assert_eq!(out["panel"]["values"], json!({"n": 10.0, "palette": "Warm", "accent": "#FF5A5F"}));
    assert_eq!(ui(&mut s), out["panel"]);
    assert_eq!(undo_len(&s), 0);
    // A changed value calls back with the event and every value; nothing edited, no undo step.
    let out = ex(&mut s, "plugin.event", json!({"id": "org.test.panel", "control": "n", "value": "250"}));
    assert_eq!(out["output"]["event"], json!({"control": "n", "value": 100.0}), "coerced like a parameter");
    assert_eq!(out["output"]["values"]["n"], 100.0);
    assert_eq!(out["output"]["command"], "run");
    assert_eq!(undo_len(&s), 0);
    // The third call (the module remembers it is the third) edits and updates the panel.
    let layers = layer_count(&s);
    let out = ex(&mut s, "plugin.event", json!({"id": "org.test.panel", "control": "go"}));
    assert_eq!(out["output"]["event"], json!({"control": "go", "value": null}));
    assert_eq!(layer_count(&s), layers + 1);
    assert_eq!(undo_len(&s), 1, "one undo step for the callback");
    assert_eq!(s.ds().unwrap().history.undo.last().unwrap().label, "Plugin org.test.panel");
    assert_eq!(out["panel"]["title"], "Done");
    assert_eq!(out["panel"]["values"], json!({"n": 100.0}), "a value entered before the update is kept");
    ex(&mut s, "edit.undo", json!({}));
    assert_eq!(layer_count(&s), layers);
    // The fourth closes it.
    let out = ex(&mut s, "plugin.event", json!({"id": "org.test.panel", "control": "n", "value": 5}));
    assert_eq!(out["panel"], Value::Null);
    assert_eq!(ui(&mut s), Value::Null);
    assert!(event_err(&mut s, json!({"id": "org.test.panel", "control": "go"})).contains("no panel open"));
}

#[test]
fn v1_plugins_get_the_input_they_always_got() {
    let mut s = Session::new();
    let w = Wat::default();
    let wasm = w.build(&[]);
    install(&mut s, manifest("org.test.v1", "read", &[]), &wasm);
    let out = ex(&mut s, "plugin.run", json!({"id": "org.test.v1"}));
    assert_eq!(out["output"], json!({"api": 1, "command": "run", "params": {}, "selection": []}));
    assert_eq!(out["panel"], Value::Null);
}

#[test]
fn settings_persist_across_runs_per_plugin_and_are_capped() {
    let mut s = Session::new();
    let mut w = Wat::default();
    let steps = [format!("{} {}", w.get("palette"), w.set("palette", r#"{"name": "Ocean"}"#))];
    let wasm = w.build(&steps);
    install(&mut s, v2("org.test.a"), &wasm);
    install(&mut s, v2("org.test.b"), &wasm);
    assert!(std::mem::take(&mut s.plugins.unsaved), "installing asks the app to save the preferences at once");
    assert_eq!(ex(&mut s, "plugin.run", json!({"id": "org.test.a"}))["output"]["command"], "run", "nothing stored yet: it stores");
    assert!(std::mem::take(&mut s.plugins.unsaved), "a changed setting is saved at once too");
    assert_eq!(ex(&mut s, "plugin.run", json!({"id": "org.test.a"}))["output"], json!({"name": "Ocean"}), "the next run reads it back");
    assert!(!s.plugins.unsaved, "storing the same value again changes nothing");
    assert_eq!(ex(&mut s, "plugin.run", json!({"id": "org.test.b"}))["output"]["command"], "run", "plugins don't see each other's settings");
    // Saved with the preferences and read back.
    let saved = serde_json::to_value(&s.prefs).unwrap();
    assert_eq!(saved["plugin_settings"]["org.test.a"]["palette"], json!({"name": "Ocean"}));
    let back: crate::Prefs = serde_json::from_value(saved).unwrap();
    assert_eq!(back.plugin_settings, s.prefs.plugin_settings);
    // Removing a plugin forgets its settings.
    ex(&mut s, "plugin.remove", json!({"id": "org.test.b"}));
    assert!(!s.prefs.plugin_settings.contains_key("org.test.b"));
    assert!(s.plugins.unsaved);

    // 64 KB per plugin; keys and values are checked.
    let big = format!("\"{}\"", "x".repeat(30_000));
    let mut w = Wat::default();
    let steps = [format!("{} {} {}", w.set("one", &big), w.set("two", &big), w.set("three", &big))];
    install(&mut s, v2("org.test.hoard"), &w.build(&steps));
    let out = ex(&mut s, "plugin.run", json!({"id": "org.test.hoard"}));
    assert!(out["output"].as_str().unwrap_or_default().contains("limited to 64 KB"), "{out}");
    assert_eq!(s.prefs.plugin_settings["org.test.hoard"].len(), 2);
    for (key, value) in [("bad\nkey", "1"), ("", "1"), ("k", "not json"), ("k", &"[".repeat(1000))] {
        let mut w = Wat::default();
        let steps = [w.set(key, value)];
        install(&mut s, v2("org.test.junk"), &w.build(&steps));
        let out = ex(&mut s, "plugin.run", json!({"id": "org.test.junk"}));
        assert!(out["output"].is_string(), "{key:?} = {value}: {out}");
        assert!(!s.prefs.plugin_settings.contains_key("org.test.junk"), "{key:?}");
    }
}

#[test]
fn junk_panels_and_values_are_refused() {
    let mut s = Session::new();
    // A spec over the size cap, deep junk and unknown kinds are refused to the plugin; no panel.
    let huge = json!({"controls": [{"type": "note", "label": "x".repeat(70_000)}]});
    let deep: Value = serde_json::from_str(&format!("{}1{}", "[".repeat(100), "]".repeat(100))).unwrap();
    for spec in [
        huge,
        json!({"controls": [{"type": "number", "name": "n", "value": deep}], "title": 5}),
        json!({"controls": [{"type": "iframe", "name": "x"}]}),
    ] {
        let mut w = Wat::default();
        let steps = [w.show(&spec)];
        install(&mut s, v2("org.test.junk"), &w.build(&steps));
        let out = ex(&mut s, "plugin.run", json!({"id": "org.test.junk"}));
        assert!(out["output"].as_str().unwrap_or_default().contains("panel"), "{out}");
        assert_eq!(ui(&mut s), Value::Null);
    }
    // Junk events never reach the plugin.
    let mut w = Wat::default();
    let steps = [w.show(&panel("P"))];
    install(&mut s, v2("org.test.p"), &w.build(&steps));
    ex(&mut s, "plugin.run", json!({"id": "org.test.p"}));
    let before = ui(&mut s);
    for bad in [
        json!({"id": "org.test.p", "control": "n", "value": "many"}),
        json!({"id": "org.test.p", "control": "n"}),
        json!({"id": "org.test.p", "control": "palette", "value": "Neon"}),
        json!({"id": "org.test.p", "control": "accent", "value": "#12345"}),
        json!({"id": "org.test.p", "control": "accent", "value": {"r": 1}}),
        json!({"id": "org.test.p", "control": "", "value": 1}),
        json!({"id": "org.test.p", "control": "nope"}),
        json!({"id": "org.test.other", "control": "go"}),
        json!({"id": "org.test.p"}),
        json!({"control": "go"}),
        json!(null),
        json!([1]),
    ] {
        event_err(&mut s, bad);
    }
    assert_eq!(ui(&mut s), before, "the panel is as it was");
    for cmd in ["plugin.ui", "plugin.close"] {
        for j in [json!(null), json!([1]), json!({"id": 5})] {
            if let Err(EngineError::Internal { msg, .. }) = s.execute(cmd, &j) {
                panic!("{cmd} panicked on {j}: {msg}");
            }
        }
    }
}

#[test]
fn a_callback_out_of_fuel_rolls_back_and_closes_the_panel() {
    let mut s = Session::new();
    let mut w = Wat::default();
    let edit = w.call("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10}));
    let steps = [w.show(&panel("P")), format!("{edit} (return (i32.const 1))"), format!("{edit} (loop $l (br $l))")];
    install(&mut s, v2("org.test.loop"), &w.build(&steps));
    // The run's lower budget holds for its callbacks too.
    ex(&mut s, "plugin.run", json!({"id": "org.test.loop", "fuel": 2_000_000}));
    let (layers, undo) = (layer_count(&s), undo_len(&s));
    // A plugin that returns an error is rolled back and keeps its panel.
    event_err(&mut s, json!({"id": "org.test.loop", "control": "go"}));
    assert_eq!((layer_count(&s), undo_len(&s)), (layers, undo));
    assert_ne!(ui(&mut s), Value::Null);
    // One that runs out of fuel is rolled back and loses it.
    let e = event_err(&mut s, json!({"id": "org.test.loop", "control": "go"}));
    assert!(e.contains("instruction budget"), "{e}");
    assert_eq!((layer_count(&s), undo_len(&s)), (layers, undo));
    assert_eq!(ui(&mut s), Value::Null);
}

#[test]
fn closing_or_removing_ends_the_session_and_panels_open_side_by_side() {
    let mut s = Session::new();
    rect(&mut s, 0.0);
    let mut w = Wat::default();
    let steps = [w.show(&panel("P"))];
    let wasm = w.build(&steps);
    install(&mut s, v2("org.test.a"), &wasm);
    install(&mut s, v2("org.test.b"), &wasm);
    ex(&mut s, "plugin.run", json!({"id": "org.test.a"}));
    assert_eq!(ex(&mut s, "plugin.close", json!({"id": "org.test.b"}))["closed"], false, "only its own");
    assert_eq!(ex(&mut s, "plugin.close", json!({"id": "org.test.a"}))["closed"], true);
    assert_eq!(ui(&mut s), Value::Null);
    assert!(event_err(&mut s, json!({"id": "org.test.a", "control": "go"})).contains("no panel open"));
    // Two plugins' panels are open side by side (a plugin's own run replaces its panel);
    // removing a plugin closes its panel only.
    ex(&mut s, "plugin.run", json!({"id": "org.test.a"}));
    ex(&mut s, "plugin.run", json!({"id": "org.test.b"}));
    ex(&mut s, "plugin.run", json!({"id": "org.test.a"}));
    assert_eq!(s.plugins.panels.len(), 2);
    assert_eq!(ui(&mut s)["plugin"], "org.test.a", "without an id: the one opened last");
    assert_eq!(ex(&mut s, "plugin.ui", json!({"id": "org.test.b"}))["plugin"], "org.test.b");
    ex(&mut s, "plugin.event", json!({"id": "org.test.b", "control": "n", "value": 7}));
    assert_eq!(ex(&mut s, "plugin.ui", json!({"id": "org.test.b"}))["values"]["n"], 7.0, "the event reached b's panel");
    assert_eq!(ui(&mut s)["plugin"], "org.test.a", "and b's panel kept its place");
    ex(&mut s, "plugin.remove", json!({"id": "org.test.b"}));
    assert_eq!(ex(&mut s, "plugin.ui", json!({"id": "org.test.b"})), Value::Null);
    assert_eq!(ui(&mut s)["plugin"], "org.test.a");
    ex(&mut s, "plugin.close", json!({"id": "org.test.a"}));
    assert_eq!(ui(&mut s), Value::Null);
}
