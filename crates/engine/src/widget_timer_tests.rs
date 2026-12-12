//! Widget timers (plugin API 13): a widget callback asks to be called back once after a delay; the
//! call back runs in a fresh sandbox like a click, redraws the widget and is one undo step. Timers
//! stop with their widget, their file or their plugin, wait in read-only files and (unless they ask
//! not to) during a presentation, and are capped per widget, with a shortest delay.

use serde_json::{Value, json};

use crate::Session;
use crate::components::tests::{ex, idv};
use crate::plugins_tests::{install, undo_len};
use crate::widgets_tests::{W, err, state};
use figcraft_doc::NodeId;
use figcraft_plugin::widget::{MAX_TIMERS, MIN_TIMER_MS};

const ID: &str = "org.test.ticker";
/// Long enough never to come due during a test.
const LATER: f64 = 600_000.0;

/// The widget with `state`, its parts clickable as `targets`.
fn look(state: Value, targets: &[&str]) -> Value {
    let children: Vec<Value> = targets.iter().map(|t| json!({"type": "rectangle", "target": t, "width": 10, "height": 10})).collect();
    json!({"state": state, "root": {"type": "frame", "name": "Ticker", "layout": "horizontal", "children": children}})
}

/// The test widget: inserted, it asks for `tick` after the shortest delay. Its tick redraws it
/// (`ticks: 1`) and asks for `again`; its parts ask for more timers (`show` and `soon` for one
/// that fires while presenting, `soon` after the shortest delay).
fn ticker() -> Vec<u8> {
    let mut w = W::default();
    let targets = ["slow", "seven", "many", "fast", "show", "soon"];
    let on = |w: &mut W, needle: &str, then: String| format!("(if {} (then {then} (return (i32.const 0))))", w.has(needle));
    let named = |w: &mut W, n: usize| (1..=n).map(|i| w.timer(&json!({"name": format!("t{i}"), "afterMs": LATER}))).collect::<String>();
    let tick = format!("{} {}", w.render(&look(json!({"ticks": 1}), &targets)), w.timer(&json!({"name": "again", "afterMs": LATER})));
    let body = [
        on(&mut w, r#""timer":"tick""#, tick),
        {
            let shown = w.render(&look(json!({"shown": true}), &targets));
            on(&mut w, r#""timer":"show""#, shown)
        },
        {
            let slow = w.timer(&json!({"name": "tick", "afterMs": LATER}));
            on(&mut w, r#""target":"slow""#, slow)
        },
        {
            let seven = named(&mut w, MAX_TIMERS - 1);
            on(&mut w, r#""target":"seven""#, seven)
        },
        {
            let many = named(&mut w, MAX_TIMERS);
            on(&mut w, r#""target":"many""#, many)
        },
        {
            let fast = w.timer(&json!({"afterMs": MIN_TIMER_MS / 10.0}));
            on(&mut w, r#""target":"fast""#, fast)
        },
        {
            let show = w.timer(&json!({"name": "show", "afterMs": LATER, "whilePresenting": true}));
            on(&mut w, r#""target":"show""#, show)
        },
        {
            let soon = w.timer(&json!({"name": "show", "afterMs": MIN_TIMER_MS, "whilePresenting": true}));
            on(&mut w, r#""target":"soon""#, soon)
        },
        w.render(&look(json!({"ticks": 0}), &targets)),
        w.timer(&json!({"name": "tick", "afterMs": MIN_TIMER_MS})),
    ]
    .concat();
    w.build(&body)
}

fn manifest(api: u32) -> Value {
    json!({"id": ID, "name": "Ticker", "version": "1.0.0", "main": "w.wasm", "api": api, "widget": true, "permissions": {"access": "read"}})
}

fn session() -> Session {
    let mut s = Session::new();
    install(&mut s, manifest(13), &ticker());
    s
}

fn insert(s: &mut Session) -> NodeId {
    idv(&ex(s, "widget.insert", json!({"plugin": ID, "x": 0, "y": 0})))
}

/// The names of widget `w`'s pending timers, as `widget.list` reports them.
fn timers(s: &mut Session, w: NodeId) -> Vec<String> {
    let list = ex(s, "widget.list", json!({}));
    let widget = list["widgets"].as_array().unwrap().iter().find(|x| x["id"] == json!(w)).cloned().unwrap_or(Value::Null);
    let mut names: Vec<String> = widget["timers"].as_array().into_iter().flatten().map(|t| t["timer"].as_str().unwrap().to_string()).collect();
    names.sort();
    names
}

fn fire(s: &mut Session, p: Value) -> Value {
    ex(s, "widget.fireTimers", p)
}

fn fired(r: &Value) -> Vec<String> {
    r["fired"].as_array().unwrap().iter().map(|f| f["timer"].as_str().unwrap().to_string()).collect()
}

#[test]
fn a_timer_is_scheduled_by_a_callback_and_fires_once_as_one_undo_step() {
    let mut s = session();
    let w = insert(&mut s);
    assert_eq!(timers(&mut s, w), ["tick"]);
    // Asked again by name, it is replaced, not added; not due yet, it doesn't fire.
    ex(&mut s, "widget.click", json!({"id": w, "target": "slow"}));
    assert_eq!(timers(&mut s, w), ["tick"]);
    let r = fire(&mut s, json!({}));
    assert!(fired(&r).is_empty() && r["pending"][0]["dueInMs"].as_u64().unwrap() > 1000, "{r}");
    // `all` fires it now: the plugin is called back with the timer, redraws the widget in one
    // undo step and asks for its next timer; the one that fired is gone.
    let steps = undo_len(&s);
    let r = fire(&mut s, json!({"all": true}));
    assert_eq!(fired(&r), ["tick"]);
    assert_eq!(r["fired"][0]["output"]["widget"]["event"], json!({"timer": "tick"}));
    assert_eq!(state(&mut s, w), json!({"ticks": 1}));
    assert_eq!(undo_len(&s), steps + 1);
    assert_eq!(timers(&mut s, w), ["again"]);
    ex(&mut s, "edit.undo", json!({}));
    assert_eq!(state(&mut s, w), json!({"ticks": 0}), "the tick is undone as one step");
}

#[test]
fn the_app_fires_due_timers_and_waits_for_the_others() {
    let mut s = session();
    let w = insert(&mut s);
    let uid = s.ds().unwrap().uid;
    // A slow machine may already be past the shortest delay here; otherwise the tick waits.
    let (mut fired, mut wait) = s.widget_timers_tick(&[]);
    if fired.is_empty() {
        assert!(wait.is_some_and(|d| d.as_secs_f64() * 1000.0 <= MIN_TIMER_MS), "the tick is waiting: {wait:?}");
        std::thread::sleep(std::time::Duration::from_secs_f64(MIN_TIMER_MS / 1000.0 * 1.5));
        (fired, wait) = s.widget_timers_tick(&[]);
    }
    assert_eq!(fired, [uid], "the due timer fired, in its file");
    assert_eq!(state(&mut s, w), json!({"ticks": 1}));
    assert!(wait.is_some_and(|d| d.as_secs_f64() > 60.0), "next: `again`, much later: {wait:?}");
    assert!(s.widget_timers_tick(&[]).0.is_empty(), "nothing else is due");
}

#[test]
fn a_file_with_a_prototype_playing_holds_its_timers_and_the_others_dont() {
    let mut s = session();
    let w1 = insert(&mut s);
    let one = s.ds().unwrap().uid;
    ex(&mut s, "file.new", json!({}));
    let w2 = insert(&mut s);
    let two = s.ds().unwrap().uid;
    std::thread::sleep(std::time::Duration::from_secs_f64(MIN_TIMER_MS / 1000.0 * 1.5));
    // File one plays a prototype (in some window): its `tick` waits, and wakes nothing.
    let (fired, wait) = s.widget_timers_tick(&[one]);
    assert_eq!(fired, [two]);
    assert!(wait.is_some_and(|d| d.as_secs_f64() > 60.0), "only `again` of file two is waited for: {wait:?}");
    assert_eq!(state(&mut s, w2), json!({"ticks": 1}));
    ex(&mut s, "doc.switch", json!({"index": 0}));
    assert_eq!(state(&mut s, w1), json!({"ticks": 0}));
    // Once it no longer plays, its timer fires.
    assert_eq!(s.widget_timers_tick(&[]).0, [one]);
    assert_eq!(state(&mut s, w1), json!({"ticks": 1}));
}

#[test]
fn a_file_behind_another_fires_its_timers_and_stays_behind() {
    let mut s = session();
    let w = insert(&mut s);
    ex(&mut s, "file.new", json!({}));
    let front = s.ds().unwrap().uid;
    std::thread::sleep(std::time::Duration::from_secs_f64(MIN_TIMER_MS / 1000.0 * 1.5));
    assert_eq!(s.widget_timers_tick(&[]).0.len(), 1, "the file behind fired its timer");
    assert_eq!(s.ds().unwrap().uid, front, "the file in front stays in front");
    ex(&mut s, "doc.switch", json!({"index": 0}));
    assert_eq!(state(&mut s, w), json!({"ticks": 1}));
}

#[test]
fn timers_stop_with_their_widget_file_or_plugin() {
    let mut s = session();
    let w = insert(&mut s);
    ex(&mut s, "edit.delete", json!({"ids": [w]}));
    assert!(s.plugins.timers.is_empty(), "deleting the widget cancels its timers");
    ex(&mut s, "edit.undo", json!({}));
    assert!(timers(&mut s, w).is_empty() && fired(&fire(&mut s, json!({"all": true}))).is_empty(), "undoing the delete doesn't bring them back");

    insert(&mut s);
    ex(&mut s, "plugin.remove", json!({"id": ID}));
    assert!(s.plugins.timers.is_empty(), "removing the plugin cancels its timers");

    install(&mut s, manifest(13), &ticker());
    insert(&mut s);
    ex(&mut s, "file.new", json!({}));
    let w2 = insert(&mut s);
    assert_eq!(s.plugins.timers.len(), 2);
    ex(&mut s, "file.close", json!({"index": 0, "force": true}));
    assert_eq!(s.plugins.timers.len(), 1, "closing a file cancels its timers only");
    assert_eq!(timers(&mut s, w2), ["tick"]);
}

#[test]
fn timers_are_capped_per_widget_and_have_a_shortest_delay() {
    let mut s = session();
    let w = insert(&mut s);
    let steps = undo_len(&s);
    // `tick` and eight more would be nine: the click fails and rolls back.
    let e = err(&mut s, "widget.click", json!({"id": w, "target": "many"}));
    assert!(e.contains(&format!("at most {MAX_TIMERS} timers")), "{e}");
    assert_eq!((timers(&mut s, w), undo_len(&s)), (vec!["tick".to_string()], steps));
    // Up to the cap is fine; one more name is not.
    ex(&mut s, "widget.click", json!({"id": w, "target": "seven"}));
    assert_eq!(timers(&mut s, w).len(), MAX_TIMERS);
    let e = err(&mut s, "widget.click", json!({"id": w, "target": "show"}));
    assert!(e.contains(&format!("at most {MAX_TIMERS} timers")), "{e}");
    // Another widget has a cap of its own.
    let other = insert(&mut s);
    assert_eq!(timers(&mut s, other), ["tick"]);
    let e = err(&mut s, "widget.click", json!({"id": other, "target": "fast"}));
    assert!(e.contains("afterMs"), "shorter than the shortest delay: {e}");
}

#[test]
fn timers_need_api_13() {
    let mut s = Session::new();
    install(&mut s, manifest(12), &ticker());
    let e = err(&mut s, "widget.insert", json!({"plugin": ID}));
    assert!(e.contains("API 13"), "{e}");
}

#[test]
fn timers_wait_in_read_only_files_and_while_presenting_unless_asked() {
    let mut s = session();
    let w = insert(&mut s);
    ex(&mut s, "widget.click", json!({"id": w, "target": "show"}));
    // While presenting, only the timer that asked to fires.
    let r = fire(&mut s, json!({"all": true, "presenting": true}));
    assert_eq!(fired(&r), ["show"]);
    assert_eq!(state(&mut s, w), json!({"shown": true}));
    assert_eq!(timers(&mut s, w), ["tick"]);
    // Dev Mode only inspects: the file holds its timers until it edits again.
    s.tool.dev_mode = true;
    let r = fire(&mut s, json!({"all": true}));
    assert!(fired(&r).is_empty() && r["held"].is_string(), "{r}");
    assert_eq!(s.widget_timers_tick(&[]).1, None, "a held file wakes nothing");
    s.tool.dev_mode = false;
    assert_eq!(fired(&fire(&mut s, json!({"all": true}))), ["tick"]);
}

/// `commands` and then a command that fails, as one batch: it is rolled back.
fn failed_batch(s: &mut Session, commands: Value) {
    let mut list = commands.as_array().unwrap().clone();
    list.push(json!({"command": "node.set", "params": {"id": 999_999, "props": {"name": "must fail"}}}));
    assert!(s.execute("command.batch", &json!({"commands": list})).is_err());
}

#[test]
fn a_failed_batch_puts_its_timers_back_as_they_were() {
    let mut s = session();
    let w = insert(&mut s);
    // A delete rolled back brings back the timers it cancelled.
    failed_batch(&mut s, json!([{"command": "edit.delete", "params": {"ids": [w]}}]));
    assert_eq!(timers(&mut s, w), ["tick"]);
    // A timer fired in it is pending again, its edit undone.
    failed_batch(&mut s, json!([{"command": "widget.fireTimers", "params": {"all": true}}]));
    assert_eq!((state(&mut s, w), timers(&mut s, w)), (json!({"ticks": 0}), vec!["tick".to_string()]));
    // A timer asked for in it goes with it.
    failed_batch(&mut s, json!([{"command": "widget.click", "params": {"id": w, "target": "show"}}]));
    assert_eq!(timers(&mut s, w), ["tick"]);
    // A user's undo never brings back a cancelled timer (`timers_stop_with_their_widget_file_or_plugin`),
    // and a removed plugin's timers stay gone even when the batch that removed it fails, as the
    // removal stays.
    failed_batch(&mut s, json!([{"command": "plugin.remove", "params": {"id": ID}}]));
    assert!(s.plugins.timers.is_empty());
}

#[test]
fn a_prototypes_timers_end_with_the_plugin_install_that_asked_for_them() {
    use crate::widgets::{CopyTimers, click_on, fire_on};
    let mut s = session();
    let w = insert(&mut s);
    let ticks = |d: &figcraft_doc::Document| d.node(w).and_then(|n| n.plugin_data.get("figcraft.widget.state").cloned());
    let wait = || std::thread::sleep(std::time::Duration::from_secs_f64(MIN_TIMER_MS / 1000.0 * 1.5));
    let mut t = CopyTimers::default();
    // Removed and installed again under the same id before it is due: it never calls back.
    let shown = s.doc().unwrap().clone();
    let (copy, _) = click_on(&mut s, shown, w, "soon", &mut t).unwrap();
    assert_eq!(t.len(), 1);
    ex(&mut s, "plugin.remove", json!({"id": ID}));
    install(&mut s, manifest(13), &ticker());
    wait();
    let (copy, fired) = fire_on(&mut s, copy, &mut t).unwrap();
    assert!(fired.is_empty() && t.is_empty(), "{fired:?}");
    assert_eq!(ticks(&copy).as_deref(), Some(r#"{"ticks":0}"#));
    // Replaced in place: the same.
    let (copy, _) = click_on(&mut s, copy, w, "soon", &mut t).unwrap();
    assert_eq!(t.len(), 1);
    install(&mut s, manifest(13), &ticker());
    wait();
    let (copy, fired) = fire_on(&mut s, copy, &mut t).unwrap();
    assert!(fired.is_empty() && t.is_empty(), "{fired:?}");
    // One asked for by the install now in place fires.
    let (copy, _) = click_on(&mut s, copy, w, "soon", &mut t).unwrap();
    wait();
    let (copy, fired) = fire_on(&mut s, copy, &mut t).unwrap();
    assert_eq!(fired.len(), 1);
    assert_eq!(ticks(&copy).as_deref(), Some(r#"{"shown":true}"#));
}

#[test]
fn a_prototypes_copy_keeps_its_own_timers_that_fire_while_presenting() {
    use crate::widgets::{CopyTimers, click_on, fire_on};
    let mut s = session();
    let w = insert(&mut s);
    let mut t = CopyTimers::default();
    // A click on the copy asking for a timer that doesn't fire while presenting keeps none; one
    // that does is kept for the copy, not the file.
    let shown = s.doc().unwrap().clone();
    let (copy, _) = click_on(&mut s, shown, w, "slow", &mut t).unwrap();
    assert!(t.is_empty());
    let (copy, _) = click_on(&mut s, copy, w, "soon", &mut t).unwrap();
    assert_eq!(t.len(), 1);
    assert!(t.next().is_some_and(|d| d.as_secs_f64() * 1000.0 <= MIN_TIMER_MS));
    assert_eq!(timers(&mut s, w), ["tick"], "the file's timers are its own");
    // Due, it fires on the copy only: the copy is redrawn, the file and its history aren't.
    std::thread::sleep(std::time::Duration::from_secs_f64(MIN_TIMER_MS / 1000.0 * 1.5));
    assert!(t.due());
    let steps = undo_len(&s);
    let (copy, fired) = fire_on(&mut s, copy, &mut t).unwrap();
    assert_eq!(fired.iter().map(|f| f["timer"].clone()).collect::<Vec<_>>(), [json!("show")]);
    let copy_state = copy.node(w).and_then(|n| n.plugin_data.get("figcraft.widget.state").cloned());
    assert_eq!(copy_state.as_deref(), Some(r#"{"shown":true}"#));
    assert!(t.is_empty() && t.next().is_none());
    assert_eq!((state(&mut s, w), undo_len(&s)), (json!({"ticks": 0}), steps));
    assert_eq!(timers(&mut s, w), ["tick"]);
}
