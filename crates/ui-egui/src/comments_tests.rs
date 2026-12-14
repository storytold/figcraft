//! Comments in the UI, driven headless through egui (the harness is `present_tests`'): crowded
//! pins cluster and zoom apart, your pins drag onto another frame, Shift+C hides the pins, the
//! arrows step through threads, `@` offers names, Escape closes, the presenter shows the presented
//! frame's comments; and the helpers on their own.

use std::sync::{Arc, Mutex};

use egui::{Event, Key, Modifiers, Pos2, pos2, vec2};
use figcraft_engine::Session;
use serde_json::{Value, json};

use crate::comments::{cluster, insert_mention, mention_matches, mention_query, start_draft};
use crate::present_tests::{Ui, id};
use crate::{FigApp, Services};

fn add(s: &mut Session, x: f64, y: f64, text: &str, author: &str) -> u64 {
    s.execute("comment.add", &json!({"x": x, "y": y, "text": text, "author": author, "anchor": true})).unwrap()["id"].as_u64().unwrap()
}

/// The middle of the pin whose spot is page point (`x`, `y`).
fn pin_at(u: &Ui, x: f64, y: f64) -> Pos2 {
    u.app.to_screen(x, y) + vec2(14.0, -14.0)
}

fn click(u: &mut Ui, p: Pos2) {
    u.button(p, true);
    u.button(p, false);
    u.frame(vec![]);
}

/// Click the pin whose spot is page point (`x`, `y`).
fn click_pin(u: &mut Ui, x: f64, y: f64) {
    let p = pin_at(u, x, y);
    click(u, p);
}

fn key(u: &mut Ui, key: Key, modifiers: Modifiers) {
    let k = |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
    u.frame(vec![k(true), k(false)]);
    u.frame(vec![]);
}

fn comments(u: &Ui) -> Value {
    u.app.inspect()["comments"].clone()
}

#[test]
fn switching_from_comment_to_move_closes_the_unposted_composer() {
    let mut u = Ui::new(Session::new());
    u.app.run("tool.set", json!({"tool": "comment"}));
    start_draft(&mut u.app, 100.0, 80.0);
    assert!(comments(&u)["draft"].is_array());

    u.app.run("tool.set", json!({"tool": "move"}));
    u.frame(vec![]);
    assert!(comments(&u)["draft"].is_null());
}

#[test]
fn control_channel_tool_switch_closes_the_unposted_composer() {
    let mut u = Ui::new(Session::new());
    u.app.run("tool.set", json!({"tool": "comment"}));
    start_draft(&mut u.app, 100.0, 80.0);
    assert!(comments(&u)["draft"].is_array());

    let invalid = json!({"command": "tool.set", "params": {"tool": "not-a-tool"}});
    assert!(crate::control::handle(&mut u.app, &egui::Context::default(), "engine.execute", &invalid).is_err());
    assert!(comments(&u)["draft"].is_array());

    crate::control::handle(&mut u.app, &egui::Context::default(), "engine.execute", &json!({"command": "tool.set", "params": {"tool": "move"}}))
        .unwrap();
    u.frame(vec![]);
    assert!(comments(&u)["draft"].is_null());
}

#[test]
fn a_control_call_for_an_agent_signs_its_comment_and_the_ui_keeps_yours() {
    let mut u = Ui::new(Session::new());
    let run = |u: &mut Ui, p: Value| crate::control::handle(&mut u.app, &egui::Context::default(), "engine.execute", &p).unwrap();
    let c = run(&mut u, json!({"command": "comment.add", "params": {"x": 10, "y": 10, "text": "Bigger please"}}))["id"].clone();
    run(&mut u, json!({"command": "comment.reply", "agent": "Claude", "params": {"id": c, "text": "Done"}}));
    u.app.run("comment.reply", json!({"id": c, "text": "Thanks"}));
    let doc = u.app.session.doc().unwrap();
    let t = doc.comment(c.as_u64().unwrap()).unwrap();
    let who: Vec<(&str, bool)> = t.messages().map(|m| (m.author.as_str(), m.agent)).collect();
    assert_eq!(who, [("You", false), ("Claude (agent)", true), ("You", false)]);
    assert_eq!(u.app.session.agent, None);
}

#[test]
fn mention_helpers() {
    // The `@query` before the cursor.
    assert_eq!(mention_query("Hi @Sa", 6), Some((3, 6)));
    assert_eq!(mention_query("@", 1), Some((0, 1)));
    assert_eq!(mention_query("Hi @Sam Lee", 11), Some((3, 11)));
    assert_eq!(mention_query("Hi @Sam ", 8), None, "a space ends it");
    assert_eq!(mention_query("mail@x", 6), None, "inside a word");
    assert_eq!(mention_query("@Sa\nx", 5), None, "on another line");
    assert_eq!(mention_query("é @Sa", 4), Some((3, 5)), "byte range, char cursor");
    assert_eq!(mention_query("Hi @Sa", 99), Some((3, 6)), "a cursor past the end");
    let people: Vec<String> = ["Ada Lovelace", "Sam", "Sam Lee", "You"].iter().map(|s| s.to_string()).collect();
    assert_eq!(mention_matches(&people, "sa", "You"), vec!["Sam", "Sam Lee"]);
    assert_eq!(mention_matches(&people, "love", "You"), vec!["Ada Lovelace"], "a later word");
    assert_eq!(mention_matches(&people, "", "You").len(), 3, "everyone but you");
    // Inserting replaces the query and leaves the cursor after a space.
    let mut t = String::from("Hi @Sa, ok");
    let at = insert_mention(&mut t, (3, 6), "Sam Lee");
    assert_eq!(t, "Hi @Sam Lee , ok");
    assert_eq!(at, 12);
    let mut t = String::from("é");
    assert_eq!(insert_mention(&mut t, (1, 2), "X"), 1, "not on a char boundary: unchanged");
    assert_eq!(insert_mention(&mut t, (5, 9), "X"), 1, "out of range: unchanged");
    assert_eq!(t, "é");
}

#[test]
fn clusters_group_nearby_points() {
    let pts = [pos2(0.0, 0.0), pos2(10.0, 0.0), pos2(100.0, 0.0), pos2(5.0, 12.0), pos2(300.0, 300.0)];
    assert_eq!(cluster(&pts, 24.0), vec![vec![0, 1, 3], vec![2], vec![4]]);
    assert!(cluster(&[], 24.0).is_empty());
    assert_eq!(cluster(&pts, 0.0).len(), 5);
}

#[test]
fn crowded_pins_cluster_and_a_click_zooms_them_apart() {
    let mut s = Session::new();
    s.execute("node.create", &json!({"type": "frame", "x": 0, "y": 0, "width": 400, "height": 400})).unwrap();
    for (i, x) in [100.0, 104.0, 108.0].into_iter().enumerate() {
        add(&mut s, x, 100.0, &format!("Note {i}"), "Sam");
    }
    let mut u = Ui::new(s);
    u.run("view.set", json!({"zoom": 1, "cx": 100, "cy": 100}));
    // Three pins a few points apart: one cluster.
    let zoom = u.app.session.ds().unwrap().view.zoom;
    let spot = pin_at(&u, 104.0, 100.0);
    click(&mut u, spot);
    let after = u.app.session.ds().unwrap().view.zoom;
    assert!(after >= zoom * 2.0, "{zoom} -> {after}");
    assert_eq!(comments(&u)["open"], Value::Null, "a cluster click opens no thread");
    // Zoomed in, they stand apart: a click opens one.
    u.run("view.set", json!({"zoom": 8, "cx": 104, "cy": 100}));
    click_pin(&mut u, 108.0, 100.0);
    assert_eq!(comments(&u)["open"], 3);
}

#[test]
fn your_pins_drag_onto_another_frame() {
    let mut s = Session::new();
    s.execute("node.create", &json!({"type": "frame", "x": 0, "y": 0, "width": 200, "height": 200})).unwrap();
    let b = id(&s.execute("node.create", &json!({"type": "frame", "x": 300, "y": 0, "width": 200, "height": 200})).unwrap());
    let mine = add(&mut s, 50.0, 50.0, "Mine", "You");
    let theirs = add(&mut s, 50.0, 150.0, "Theirs", "Sam");
    let mut u = Ui::new(s);
    u.run("view.set", json!({"zoom": 1, "cx": 250, "cy": 100}));
    let drag = |u: &mut Ui, from: Pos2, to: Pos2| {
        u.button(from, true);
        for k in 1..=4 {
            let p = from + (to - from) * (k as f32 / 4.0);
            u.frame(vec![Event::PointerMoved(p)]);
        }
        u.button(to, false);
        u.frame(vec![]);
    };
    let (from, to) = (pin_at(&u, 50.0, 50.0), pin_at(&u, 350.0, 60.0));
    drag(&mut u, from, to);
    let c = u.app.session.doc().unwrap().comment(mine).unwrap().clone();
    assert_eq!(c.anchor, Some(b));
    let (x, y) = c.position(u.app.session.doc().unwrap());
    assert!((x - 350.0).abs() < 0.01 && (y - 60.0).abs() < 0.01, "{x}, {y}");
    // Someone else's pin doesn't move: the press opens it instead.
    let (from, to) = (pin_at(&u, 50.0, 150.0), pin_at(&u, 350.0, 160.0));
    drag(&mut u, from, to);
    assert_eq!(u.app.session.doc().unwrap().comment(theirs).unwrap().position(u.app.session.doc().unwrap()), (50.0, 150.0));
    assert_eq!(comments(&u)["open"], theirs);
}

#[test]
fn a_comment_tool_drag_posts_an_area_comment_and_a_click_a_point_one() {
    let mut s = Session::new();
    let f = id(&s.execute("node.create", &json!({"type": "frame", "x": 0, "y": 0, "width": 400, "height": 300})).unwrap());
    let mut u = Ui::new(s);
    u.run("view.set", json!({"zoom": 1, "cx": 200, "cy": 150}));
    u.app.run("tool.set", json!({"tool": "comment"}));
    let (from, to) = (u.app.to_screen(40.0, 30.0), u.app.to_screen(160.0, 110.0));
    u.button(from, true);
    for k in 1..=4 {
        u.frame(vec![Event::PointerMoved(from + (to - from) * (k as f32 / 4.0))]);
    }
    assert!(u.app.session.tool.overlay.comment_area.is_some(), "the region shows while dragging");
    u.button(to, false);
    u.frame(vec![]);
    let area = comments(&u)["draftArea"].clone();
    assert!(area[0].as_f64().unwrap() > 0.0 && area[1].as_f64().unwrap() > 0.0, "the draft is about a region: {area}");
    u.frame(vec![Event::Text("Tighten this group".into())]);
    key(&mut u, Key::Enter, Modifiers::NONE);
    let doc = u.app.session.doc().unwrap();
    let c = doc.comments.last().expect("posted").clone();
    assert_eq!(c.anchor, Some(f));
    let b = c.area_bounds(doc).expect("an area comment");
    assert!(b.x0 < 45.0 && b.y0 < 35.0 && b.x1 > 155.0 && b.y1 > 105.0, "the region dragged: {b:?}");
    assert_eq!(comments(&u)["open"], c.id, "its thread opens");
    // A click is a comment on a point, as before.
    key(&mut u, Key::Escape, Modifiers::NONE);
    let p = u.app.to_screen(300.0, 200.0);
    click(&mut u, p);
    assert!(comments(&u)["draft"].is_array() && comments(&u)["draftArea"].is_null());
}

#[test]
fn hovering_a_panel_row_shows_its_area_when_its_pin_is_in_a_cluster() {
    let mut s = Session::new();
    // Two area comments whose pins sit a few points apart: they draw as one cluster.
    let area = |s: &mut Session, x: f64, text: &str| {
        s.execute("comment.add", &json!({"x": x, "y": 100, "width": 120, "height": 80, "text": text})).unwrap()["id"].as_u64().unwrap()
    };
    let a = area(&mut s, 100.0, "First");
    area(&mut s, 104.0, "Second");
    let mut u = Ui::new(s);
    u.run("view.set", json!({"zoom": 1, "cx": 150, "cy": 150}));
    u.app.run("tool.set", json!({"tool": "comment"}));
    u.frame(vec![]);
    assert!(crate::comments::shown_areas(&u.app, None).is_empty(), "no region shows unasked");
    u.app.ui.comments.panel_hover = Some(a);
    let shown = crate::comments::shown_areas(&u.app, None);
    assert_eq!(shown.len(), 1, "the hovered row's region shows: {shown:?}");
    let first = shown[0][0];
    assert!(first.distance(u.app.to_screen(100.0, 100.0)) < 0.5 && shown[0][2].distance(u.app.to_screen(220.0, 180.0)) < 0.5, "{shown:?}");
}

#[test]
fn a_panel_rows_region_goes_when_the_panel_is_hidden() {
    let mut s = Session::new();
    let a = s.execute("comment.add", &json!({"x": 100, "y": 100, "width": 120, "height": 80, "text": "Area"})).unwrap()["id"].as_u64().unwrap();
    let mut u = Ui::new(s);
    u.run("view.set", json!({"zoom": 1, "cx": 150, "cy": 150}));
    u.app.run("tool.set", json!({"tool": "comment"}));
    u.app.ui.comments.panel_hover = Some(a);
    // The interface hidden (the Comment tool still on), no panel row is under the pointer.
    u.app.run("view.toggleUi", json!({"on": true}));
    u.frame(vec![]);
    assert_eq!(u.app.ui.comments.panel_hover, None);
    assert!(crate::comments::shown_areas(&u.app, None).is_empty());
}

#[test]
fn shift_c_hides_the_pins_and_escape_closes_a_thread() {
    let mut s = Session::new();
    let c = add(&mut s, 100.0, 100.0, "Hello", "Sam");
    let mut u = Ui::new(s);
    u.run("view.set", json!({"zoom": 1, "cx": 100, "cy": 100}));
    assert!(u.app.session.ds().unwrap().view.comments);
    key(&mut u, Key::C, Modifiers::SHIFT);
    assert!(!u.app.session.ds().unwrap().view.comments);
    // Hidden pins don't take clicks.
    click_pin(&mut u, 100.0, 100.0);
    assert_eq!(comments(&u)["open"], Value::Null);
    key(&mut u, Key::C, Modifiers::SHIFT);
    click_pin(&mut u, 100.0, 100.0);
    assert_eq!(comments(&u)["open"], c);
    // Opening it read it.
    assert!(!u.app.session.doc().unwrap().comment(c).unwrap().is_unread("You"));
    key(&mut u, Key::Escape, Modifiers::NONE);
    assert_eq!(comments(&u)["open"], Value::Null);
}

#[test]
fn arrows_step_through_the_threads_with_the_comment_tool() {
    let mut s = Session::new();
    let a = add(&mut s, 0.0, 0.0, "First", "Sam");
    let b = add(&mut s, 900.0, 900.0, "Second", "Sam");
    if let Some(c) = s.doc_mut().unwrap().comment_mut(a) {
        c.first.created += 10;
    }
    let mut u = Ui::new(s);
    u.run("tool.comment", json!({}));
    // Newest first: `a`, then `b`; the view follows.
    key(&mut u, Key::ArrowDown, Modifiers::NONE);
    assert_eq!(comments(&u)["open"], a);
    key(&mut u, Key::ArrowDown, Modifiers::NONE);
    assert_eq!(comments(&u)["open"], b);
    let v = &u.app.session.ds().unwrap().view;
    assert_eq!((v.cx, v.cy), (900.0, 900.0));
    key(&mut u, Key::ArrowUp, Modifiers::NONE);
    assert_eq!(comments(&u)["open"], a);
    // Typing a reply keeps the arrows in the field.
    u.frame(vec![Event::Text("x".into())]);
    key(&mut u, Key::ArrowDown, Modifiers::NONE);
    assert_eq!(comments(&u)["open"], a);
}

#[test]
fn typing_at_offers_names_and_enter_inserts_one() {
    let mut s = Session::new();
    let c = add(&mut s, 100.0, 100.0, "Who can check?", "Sam Lee");
    s.execute("comment.reply", &json!({"id": c, "text": "Me", "author": "Ada"})).unwrap();
    let mut u = Ui::new(s);
    u.run("view.set", json!({"zoom": 1, "cx": 100, "cy": 100}));
    u.run("comment.open", json!({"id": c, "view": "keep"}));
    u.frames(2, Vec::new);
    u.frame(vec![Event::Text("Thanks @sa".into())]);
    u.frame(vec![]);
    assert_eq!(comments(&u)["mentions"], json!(["Sam Lee"]));
    key(&mut u, Key::Enter, Modifiers::NONE);
    assert_eq!(u.app.ui.comments.reply, "Thanks @Sam Lee ");
    assert_eq!(comments(&u)["mentions"], json!([]));
    // Enter now posts the reply, the mention included.
    u.frame(vec![Event::Text("!".into())]);
    key(&mut u, Key::Enter, Modifiers::NONE);
    let doc = u.app.session.doc().unwrap();
    assert_eq!(doc.comment(c).unwrap().replies.last().unwrap().text, "Thanks @Sam Lee !");
    assert!(doc.comment(c).unwrap().involves("Sam Lee"));
    assert!(u.app.ui.comments.reply.is_empty());
}

#[test]
fn tab_inserts_the_picked_name_and_keeps_the_field_only_while_the_picker_is_open() {
    let mut s = Session::new();
    let c = add(&mut s, 100.0, 100.0, "Who can check?", "Sam Lee");
    s.execute("comment.reply", &json!({"id": c, "text": "Me", "author": "Ada"})).unwrap();
    let mut u = Ui::new(s);
    u.run("view.set", json!({"zoom": 1, "cx": 100, "cy": 100}));
    u.run("comment.open", json!({"id": c, "view": "keep"}));
    u.frames(2, Vec::new);
    u.frame(vec![Event::Text("Thanks @sa".into())]);
    u.frame(vec![]);
    assert_eq!(comments(&u)["mentions"], json!(["Sam Lee"]));
    let field = u.ctx.memory(|m| m.focused()).expect("the reply field has the keyboard");
    key(&mut u, Key::Tab, Modifiers::NONE);
    assert_eq!(u.app.ui.comments.reply, "Thanks @Sam Lee ");
    assert_eq!(u.ctx.memory(|m| m.focused()), Some(field), "the field keeps the keyboard");
    // The picker is closed: Tab moves on.
    key(&mut u, Key::Tab, Modifiers::NONE);
    assert_ne!(u.ctx.memory(|m| m.focused()), Some(field), "Tab leaves the field");
}

#[test]
fn the_presenter_shows_the_frames_comments() {
    let mut s = Session::new();
    let f = id(&s.execute("node.create", &json!({"type": "frame", "x": 0, "y": 0, "width": 400, "height": 300})).unwrap());
    let other = id(&s.execute("node.create", &json!({"type": "frame", "x": 600, "y": 0, "width": 400, "height": 300})).unwrap());
    let c = add(&mut s, 100.0, 100.0, "On the frame", "Sam");
    add(&mut s, 700.0, 100.0, "Elsewhere", "Sam");
    let mut u = Ui::new(s);
    u.run("proto.present", json!({"start": f}));
    assert!(u.app.ui.present.is_some());
    // Off by default; Shift+C shows them.
    assert_eq!(u.app.inspect()["presenter"]["comments"], false);
    key(&mut u, Key::C, Modifiers::SHIFT);
    assert_eq!(u.app.inspect()["presenter"]["comments"], true);
    // The frame is presented at 100% (Fit never scales up), centred under the bar.
    let pin = presented_min() + vec2(100.0, 100.0) + vec2(14.0, -14.0);
    click(&mut u, pin);
    assert_eq!(comments(&u)["open"], c);
    assert!(u.app.ui.present.is_some(), "the click didn't reach the prototype or close it");
    // Escape closes the thread first, then the presenter.
    key(&mut u, Key::Escape, Modifiers::NONE);
    assert_eq!(comments(&u)["open"], Value::Null);
    assert!(u.app.ui.present.is_some());
    let _ = other;
}

/// A presenter on a 400 x 300 frame (at page 50, 40) with a second frame, the comment mode on.
/// Returns the harness, the frame, the other frame and the presented frame's top-left on screen.
fn present_comment_mode() -> (Ui, figcraft_doc::NodeId, figcraft_doc::NodeId, Pos2) {
    let mut s = Session::new();
    let f = id(&s.execute("node.create", &json!({"type": "frame", "x": 50, "y": 40, "width": 400, "height": 300})).unwrap());
    let other = id(&s.execute("node.create", &json!({"type": "frame", "x": 700, "y": 0, "width": 400, "height": 300})).unwrap());
    let mut u = Ui::new(s);
    u.run("proto.present", json!({"start": f}));
    key(&mut u, Key::C, Modifiers::NONE);
    assert_eq!(u.app.inspect()["presenter"]["comments"], true);
    (u, f, other, presented_min())
}

/// The top-left of a presented 400 x 300 frame at 100% in the comment mode: centred under the bar
/// in the room the comments sidebar leaves.
fn presented_min() -> Pos2 {
    let player = egui::Rect::from_min_max(pos2(0.0, 80.0), pos2(1440.0 - crate::present::COMMENTS_W, 900.0));
    player.center() - vec2(200.0, 150.0)
}

/// A thread's row in the comments sidebar (or panel), if it is listed.
fn row(u: &Ui, thread: u64) -> Option<egui::Rect> {
    u.ctx.read_response(crate::comments::row_id(thread)).map(|r| r.rect)
}

/// Screens A (navigating to B), B (opening overlay O, which navigates to D), D and E (not in the
/// flow), each with a comment; A presented in the comment mode.
fn present_flow() -> (Ui, [figcraft_doc::NodeId; 5], [u64; 4]) {
    let mut s = Session::new();
    let frame =
        |s: &mut Session, x: f64| id(&s.execute("node.create", &json!({"type": "frame", "x": x, "y": 0, "width": 400, "height": 300})).unwrap());
    let a = frame(&mut s, 0.0);
    let b = frame(&mut s, 600.0);
    let o = frame(&mut s, 1200.0);
    let d = frame(&mut s, 1800.0);
    let e = frame(&mut s, 2400.0);
    let link = |s: &mut Session, from: figcraft_doc::NodeId, action: Value| {
        s.execute("proto.interaction.add", &json!({"id": from, "trigger": {"type": "onClick"}, "action": action})).unwrap();
    };
    link(&mut s, a, json!({"type": "navigate", "dest": b}));
    link(&mut s, b, json!({"type": "openOverlay", "dest": o}));
    link(&mut s, o, json!({"type": "navigate", "dest": d}));
    let ca = add(&mut s, 100.0, 100.0, "On A", "Sam");
    let cb = add(&mut s, 700.0, 100.0, "On B", "Sam");
    let cd = add(&mut s, 1900.0, 100.0, "On D", "Sam");
    let ce = add(&mut s, 2500.0, 100.0, "On E", "Sam");
    let mut u = Ui::new(s);
    u.run("proto.present", json!({"start": a}));
    key(&mut u, Key::C, Modifiers::NONE);
    (u, [a, b, o, d, e], [ca, cb, cd, ce])
}

/// Start (navigating through its layers to a section, to a layer inside Target and opening Both as
/// an overlay), the section (frames S1 then S2 in reading order), Target with a layer in it, and
/// Both (which S1 navigates to). Returns the session and [start, s1, s2, target, both].
fn flow_with_section() -> (Session, [figcraft_doc::NodeId; 5]) {
    let mut s = Session::new();
    let ex = |s: &mut Session, c: &str, p: Value| id(&s.execute(c, &p).unwrap());
    let start = ex(&mut s, "node.create", json!({"type": "frame", "x": 0, "y": 0, "width": 400, "height": 300}));
    let sec = ex(&mut s, "node.create", json!({"type": "section", "x": 0, "y": 600, "width": 1000, "height": 400}));
    let s1 = ex(&mut s, "frame.create", json!({"x": 20, "y": 60, "width": 300, "height": 200, "parent": sec}));
    let s2 = ex(&mut s, "frame.create", json!({"x": 400, "y": 60, "width": 300, "height": 200, "parent": sec}));
    let target = ex(&mut s, "node.create", json!({"type": "frame", "x": 1200, "y": 0, "width": 400, "height": 300}));
    let inner = ex(&mut s, "node.create", json!({"type": "rectangle", "parent": target, "x": 10, "y": 10, "width": 50, "height": 50}));
    let both = ex(&mut s, "node.create", json!({"type": "frame", "x": 1800, "y": 0, "width": 400, "height": 300}));
    let link = |s: &mut Session, from: figcraft_doc::NodeId, action: Value| {
        s.execute("proto.interaction.add", &json!({"id": from, "trigger": {"type": "onClick"}, "action": action})).unwrap();
    };
    for (k, action) in
        [json!({"type": "navigate", "dest": sec}), json!({"type": "navigate", "dest": inner}), json!({"type": "openOverlay", "dest": both})]
            .into_iter()
            .enumerate()
    {
        let x = 10 + 60 * k;
        let hit = ex(&mut s, "node.create", json!({"type": "rectangle", "parent": start, "x": x, "y": 10, "width": 50, "height": 50}));
        link(&mut s, hit, action);
    }
    link(&mut s, s1, json!({"type": "navigate", "dest": both}));
    (s, [start, s1, s2, target, both])
}

#[test]
fn the_flows_screens_are_the_frames_the_player_would_show() {
    let (s, [start, s1, s2, target, both]) = flow_with_section();
    let screens = crate::present::flow_frames(s.doc().unwrap(), start);
    assert_eq!(screens, vec![start, s1, target, both], "a section is its first frame, a layer its frame, an overlay a screen once navigated to");
    assert!(!screens.contains(&s2));
}

#[test]
fn a_thread_on_a_frame_inside_a_section_is_listed_and_picked_in_the_presenter() {
    let (mut s, [start, s1, ..]) = flow_with_section();
    let b = s.doc().unwrap().world_bounds(s1).unwrap();
    let c = add(&mut s, b.x0 + 100.0, b.y0 + 80.0, "In the section", "Sam");
    {
        // Its row names the frame it is on in the presenter; the editor's names the section.
        let doc = s.doc().unwrap();
        let thread = doc.comment(c).unwrap();
        let name = |id| doc.node(id).map(|n| n.name.clone());
        let section = doc.node(s1).unwrap().parent.unwrap();
        assert_ne!(name(s1), name(section));
        assert_eq!(crate::comments::row_frame_name(doc, thread, true), name(s1));
        assert_eq!(crate::comments::row_frame_name(doc, thread, false), name(section));
    }
    let mut u = Ui::new(s);
    u.run("proto.present", json!({"start": start}));
    key(&mut u, Key::C, Modifiers::NONE);
    let r = row(&u, c).expect("the thread on a frame in a section is listed");
    click(&mut u, r.center());
    u.frames(2, Vec::new);
    assert_eq!(u.app.inspect()["presenter"]["current"], json!(s1), "picking it shows its frame, not the section");
    assert_eq!(comments(&u)["open"], c, "and opens it there");
}

#[test]
fn an_unanchored_thread_on_overlapping_frames_in_a_section_is_on_the_top_one() {
    let mut s = Session::new();
    let ex = |s: &mut Session, c: &str, p: Value| id(&s.execute(c, &p).unwrap());
    let sec = ex(&mut s, "node.create", json!({"type": "section", "x": 0, "y": 0, "width": 1000, "height": 600}));
    // Below, though later in reading order; the frame above starts higher up.
    let below = ex(&mut s, "frame.create", json!({"x": 20, "y": 80, "width": 400, "height": 300, "parent": sec}));
    let above = ex(&mut s, "frame.create", json!({"x": 20, "y": 60, "width": 400, "height": 300, "parent": sec}));
    let at = s.doc().unwrap().world_bounds(below).unwrap();
    let c =
        s.execute("comment.add", &json!({"x": at.x0 + 50.0, "y": at.y0 + 50.0, "text": "Overlap", "anchor": false})).unwrap()["id"].as_u64().unwrap();
    let doc = s.doc().unwrap();
    let thread = doc.comment(c).unwrap();
    assert!(thread.anchor.is_none());
    assert_eq!(crate::comments::screen_of(doc, thread), Some(above));
}

#[test]
fn side_panels_dock_while_the_prototype_keeps_its_room_and_float_in_a_small_window() {
    use crate::present::{COMMENTS_W, side_layout};
    let roomy = side_layout(1440.0, true, true);
    assert!(!roomy.overlay && roomy.comments == COMMENTS_W && roomy.inspect > 0.0, "room to spare: both docked at their widths");
    let mid = side_layout(800.0, true, true);
    assert!(!mid.overlay && mid.comments < COMMENTS_W && mid.inspect > 0.0, "shrunk alike beside the prototype");
    for total in [360.0, 400.0] {
        let s = side_layout(total, true, true);
        assert!(s.overlay && s.comments > 0.0 && s.inspect == 0.0, "{total}: only the comments, floating");
        assert!(s.comments <= total / 2.0, "{total}: the prototype keeps at least half the width");
        let i = side_layout(total, false, true);
        assert!(i.overlay && i.inspect > 0.0 && i.comments == 0.0, "{total}: Inspect alone floats too");
    }
}

/// A button on the presenter's bar, by the start of its accessible name.
fn bar_button(u: &mut Ui, name: &str) -> egui::Rect {
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let out = u.frame_output(vec![]);
    let nodes = out.platform_output.accesskit_update.expect("an AccessKit update").nodes;
    let b = nodes
        .iter()
        .filter_map(|(_, n)| Some((n.label()?, n.bounds()?)))
        // The presenter's bar, under the window's title bar.
        .find(|(l, b)| l.starts_with(name) && b.y0 >= 40.0 && b.y1 <= 80.0)
        .map(|(_, b)| b)
        .unwrap_or_else(|| panic!("no {name} button on the bar"));
    egui::Rect::from_min_max(pos2(b.x0 as f32, b.y0 as f32), pos2(b.x1 as f32, b.y1 as f32))
}

#[test]
fn the_smallest_presentation_window_keeps_the_bar_the_prototype_and_the_composer_usable() {
    small_window_presenter(300.0, 200.0);
}

#[test]
fn a_portrait_phone_screen_stays_in_view_beside_the_sidebar_in_the_smallest_window() {
    small_window_presenter(390.0, 844.0);
}

/// A `w` x `h` frame presented in the smallest window (360 x 360): the bar, the sidebar beside the
/// whole frame, a comment posted on it, and the panels taking each other's place.
fn small_window_presenter(w: f64, h: f64) {
    let mut s = Session::new();
    let f = id(&s.execute("node.create", &json!({"type": "frame", "x": 0, "y": 0, "width": w, "height": h})).unwrap());
    let next = id(&s.execute("node.create", &json!({"type": "frame", "x": w + 300.0, "y": 0, "width": 300, "height": 200})).unwrap());
    // A hotspot over the whole frame shows where the frame is drawn.
    let hit = id(&s.execute("node.create", &json!({"type": "rectangle", "parent": f, "x": 0, "y": 0, "width": w, "height": h})).unwrap());
    s.execute("proto.interaction.add", &json!({"id": hit, "trigger": {"type": "onClick"}, "action": {"type": "navigate", "dest": next}})).unwrap();
    let c = add(&mut s, w / 2.0, h / 2.0, "Already here", "Sam");
    let mut u = Ui::new(s);
    u.size = vec2(360.0, 360.0);
    u.run("proto.present", json!({"start": f}));
    u.frames(2, Vec::new);
    // Every button of the bar is inside the window, none on top of another.
    let names = ["Close", "Restart", "Options", "Show comments", "Inspect"];
    let buttons: Vec<egui::Rect> = names.iter().map(|n| bar_button(&mut u, n)).collect();
    for (b, n) in buttons.iter().zip(names) {
        assert!(b.min.x >= 0.0 && b.max.x <= 360.0, "{n} is inside the window: {b:?}");
    }
    for (i, a) in buttons.iter().enumerate() {
        assert!(buttons[i + 1..].iter().all(|b| !a.intersects(b.shrink(0.5))), "{} overlaps another button", names[i]);
    }
    // The bar's Comments button opens the sidebar under the bar; the prototype is fitted beside it.
    click(&mut u, buttons[3].center());
    assert_eq!(u.app.inspect()["presenter"]["comments"], true);
    u.frames(2, Vec::new);
    let r = row(&u, c).expect("the thread is listed");
    assert!(r.min.x > 0.0 && r.max.x <= 360.0, "its row is in the window: {r:?}");
    let frame = &u.app.inspect()["presenter"]["hotspots"][0]["rect"];
    let frame = egui::Rect::from_min_max(
        pos2(frame[0].as_f64().unwrap() as f32, frame[1].as_f64().unwrap() as f32),
        pos2(frame[2].as_f64().unwrap() as f32, frame[3].as_f64().unwrap() as f32),
    );
    assert!(frame.min.x >= 0.0 && frame.max.x <= r.min.x && frame.max.y <= 360.0, "the whole frame is in view beside the sidebar: {frame:?} {r:?}");
    assert!(frame.width() >= 60.0 && frame.height() >= 60.0, "and big enough to comment on: {frame:?}");
    // A click on it (off the thread's pin) starts a comment; typing and Enter post it on the frame.
    click(&mut u, frame.min + frame.size() * 0.25);
    assert!(comments(&u)["draft"].is_array(), "the click opens a draft");
    u.frame(vec![Event::Text("Small window".into())]);
    key(&mut u, Key::Enter, Modifiers::NONE);
    assert_eq!(comment_count(&u), 2, "the comment posted");
    assert_eq!(u.app.session.doc().unwrap().comments[1].first.text, "Small window");
    assert_eq!(u.app.inspect()["presenter"]["current"], json!(f), "the click went to the composer, not the hotspot");
    // With no thread open (Escape closes one), C closes the sidebar.
    if !comments(&u)["open"].is_null() {
        key(&mut u, Key::Escape, Modifiers::NONE);
    }
    assert!(u.app.ui.present.is_some());
    key(&mut u, Key::C, Modifiers::NONE);
    assert_eq!(u.app.inspect()["presenter"]["comments"], false);
    u.frame(vec![]);
    assert!(row(&u, c).is_none(), "the sidebar is gone");
    // Only one panel fits: Inspect and the comments take each other's place.
    let inspect = bar_button(&mut u, "Inspect");
    click(&mut u, inspect.center());
    assert_eq!(u.app.inspect()["presenter"]["inspect"], true);
    key(&mut u, Key::C, Modifiers::NONE);
    u.frame(vec![]);
    assert_eq!(u.app.inspect()["presenter"]["comments"], true);
    assert_eq!(u.app.inspect()["presenter"]["inspect"], false, "the comments took Inspect's place");
    let inspect = bar_button(&mut u, "Inspect");
    click(&mut u, inspect.center());
    assert_eq!(u.app.inspect()["presenter"]["inspect"], true);
    assert_eq!(u.app.inspect()["presenter"]["comments"], false, "and Inspect theirs");
    click(&mut u, inspect.center());
    assert_eq!(u.app.inspect()["presenter"]["inspect"], false, "closed again");
}

#[test]
fn the_presenters_search_finds_a_thread_by_the_name_of_its_frame_inside_a_section() {
    let (mut s, [start, s1, ..]) = flow_with_section();
    s.execute("node.set", &json!({"id": s1, "props": {"name": "Checkout"}})).unwrap();
    let b = s.doc().unwrap().world_bounds(s1).unwrap();
    let c = add(&mut s, b.x0 + 100.0, b.y0 + 80.0, "In the section", "Sam");
    let section = s.doc().unwrap().node(s1).unwrap().parent.unwrap();
    let section_name = s.doc().unwrap().node(section).unwrap().name.clone();
    let mut u = Ui::new(s);
    u.run("proto.present", json!({"start": start}));
    key(&mut u, Key::C, Modifiers::NONE);
    u.app.ui.comments.search = "checkout".into();
    u.frames(2, Vec::new);
    assert!(row(&u, c).is_some(), "the screen's name finds it");
    u.app.ui.comments.search = "no such screen".into();
    u.frames(2, Vec::new);
    assert!(row(&u, c).is_none(), "other text doesn't");
    // The editor's list still matches the section's name.
    let doc = u.app.session.doc().unwrap();
    let q = figcraft_engine::cmd::comment::Query { text: &section_name, ..Default::default() };
    assert_eq!(figcraft_engine::cmd::comment::query(doc, &q, "Me", None).len(), 1);
}

#[test]
fn a_pin_by_the_players_edge_takes_no_clicks_from_the_sidebar() {
    let mut s = Session::new();
    let side = 1440.0 - crate::present::COMMENTS_W;
    // As wide as the room the sidebar leaves: at 100% it runs from the player's left edge to the sidebar.
    let f = id(&s.execute("node.create", &json!({"type": "frame", "x": 0, "y": 0, "width": side, "height": 300})).unwrap());
    let c = add(&mut s, f64::from(side) - 10.0, 100.0, "By the edge", "Sam");
    let mut u = Ui::new(s);
    u.run("proto.present", json!({"start": f}));
    u.run("proto.presentOptions", json!({"scale": "actual"}));
    key(&mut u, Key::C, Modifiers::NONE);
    // The frame is centred down the player (80 to 900): its top is at 340, the pin's middle 14 above y = 100.
    let y = 340.0 + 100.0 - 14.0;
    click(&mut u, pos2(side + 10.0, y));
    assert_eq!(comments(&u)["open"], Value::Null, "the click on the sidebar didn't reach the pin");
    click(&mut u, pos2(side - 4.0, y));
    assert_eq!(comments(&u)["open"], c, "the pin's part in the player still opens it");
    // A comment started by the edge: its draft pin is cut there too, off the sidebar.
    key(&mut u, Key::Escape, Modifiers::NONE);
    let at = pos2(side - 8.0, 340.0 + 200.0);
    click(&mut u, at);
    assert!(comments(&u)["draft"].is_array(), "the click starts a draft");
    let out = u.frame_output(vec![]);
    // The pin's bubble, its corner at the spot (its colour still fades in as the pin appears).
    let pin = out
        .shapes
        .iter()
        .find(|s| matches!(&s.shape, egui::Shape::Rect(r) if (r.rect.min - pos2(at.x, at.y - 28.0)).length() < 1.5 && (r.rect.width() - 28.0).abs() < 0.5))
        .expect("the draft pin is drawn");
    assert!(pin.clip_rect.max.x <= side + 0.5, "clipped at the player's edge: {:?}", pin.clip_rect);
}

#[test]
fn the_flows_screens_are_the_ones_its_navigations_reach() {
    let (u, [a, b, _, d, _], _) = present_flow();
    let doc = u.app.session.doc().unwrap();
    assert_eq!(crate::present::flow_frames(doc, a), vec![a, b, d], "an overlay isn't a screen, but where it leads is");
    assert_eq!(crate::present::flow_frames(doc, d), vec![d]);
}

#[test]
fn the_presenters_comment_mode_lists_the_flows_threads_in_a_sidebar() {
    let (mut u, _, [ca, cb, cd, ce]) = present_flow();
    let side = 1440.0 - crate::present::COMMENTS_W;
    for c in [ca, cb, cd] {
        let r = row(&u, c).unwrap_or_else(|| panic!("thread {c} is listed"));
        assert!(r.min.x >= side - 1.0, "beside the prototype: {r:?}");
    }
    assert!(row(&u, ce).is_none(), "a thread off the flow isn't listed");
    // The comment key closes it with the mode.
    key(&mut u, Key::C, Modifiers::NONE);
    assert_eq!(u.app.inspect()["presenter"]["comments"], false);
    // A response is read from the last two passes: let the one the key came in go by.
    u.frame(vec![]);
    assert!(row(&u, ca).is_none(), "the sidebar closed");
    key(&mut u, Key::C, Modifiers::NONE);
    assert!(row(&u, ca).is_some(), "and opens again");
}

#[test]
fn a_thread_picked_in_the_presenters_sidebar_on_another_screen_goes_there() {
    let (mut u, [a, _, _, d, _], [ca, _, cd, _]) = present_flow();
    let r = row(&u, cd).unwrap();
    click(&mut u, r.center());
    u.frames(2, Vec::new);
    assert_eq!(u.app.inspect()["presenter"]["current"], json!(d), "the prototype went to the thread's screen");
    assert_eq!(comments(&u)["open"], cd, "and shows the thread");
    assert!(comments(&u)["draft"].is_null(), "the click on the sidebar placed no comment");
    // Replying works as in the editor.
    u.frame(vec![Event::Text("On it".into())]);
    key(&mut u, Key::Enter, Modifiers::NONE);
    let doc = u.app.session.doc().unwrap();
    let c = doc.comment(cd).unwrap();
    assert_eq!(c.replies.len(), 1, "the reply posted");
    assert_eq!(c.replies[0].text, "On it");
    // So does resolving: the thread's Resolve button.
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let out = u.frame_output(vec![]);
    let nodes = out.platform_output.accesskit_update.expect("an AccessKit update").nodes;
    let b = nodes.iter().find(|(_, n)| n.label() == Some("Resolve")).and_then(|(_, n)| n.bounds()).expect("a Resolve button");
    click(&mut u, pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32));
    assert!(u.app.session.doc().unwrap().comment(cd).unwrap().resolved, "the thread resolved");
    u.frame(vec![]);
    assert!(row(&u, cd).is_none(), "and leaves the list of open threads");
    // A thread on the screen shown stays on it; one back on the first screen goes back there.
    let r = row(&u, ca).unwrap();
    click(&mut u, r.center());
    u.frames(2, Vec::new);
    assert_eq!(u.app.inspect()["presenter"]["current"], json!(a));
    assert_eq!(comments(&u)["open"], ca);
}

#[test]
fn a_click_on_the_presenters_sidebar_does_not_reach_the_prototype() {
    let (mut u, [a, ..], _) = present_flow();
    // Empty room at the bottom of the sidebar, level with the presented frame.
    click(&mut u, pos2(1440.0 - crate::present::COMMENTS_W / 2.0, 880.0));
    u.frames(10, Vec::new);
    assert_eq!(u.app.inspect()["presenter"]["current"], json!(a));
    assert!(comments(&u)["draft"].is_null());
    assert_eq!(comments(&u)["open"], Value::Null);
}

/// The area-comment regions a frame painted (closed paths with the region's wash), as points.
fn painted_areas(out: &egui::FullOutput) -> Vec<Vec<Pos2>> {
    let wash = crate::theme::ACCENT.gamma_multiply(0.08);
    out.shapes
        .iter()
        .filter_map(|c| match &c.shape {
            egui::Shape::Path(p) if p.closed && p.fill == wash => Some(p.points.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn the_presenter_shows_an_area_comments_region_on_hover_and_while_open() {
    let (mut u, _, _, frame_min) = present_comment_mode();
    // The frame is at (50, 40) on the page: a region from (100, 80), 120 by 60, inside it.
    u.app.run("comment.add", json!({"x": 100, "y": 80, "width": 120, "height": 60, "text": "This block", "anchor": true}));
    let corner = frame_min + vec2(50.0, 40.0);
    let near = |a: &[Pos2], p: Pos2| a.iter().any(|q| q.distance(p) < 1.5);
    let out = u.frame_output(vec![Event::PointerMoved(frame_min + vec2(300.0, 250.0))]);
    assert!(painted_areas(&out).is_empty(), "no region shows unasked");
    // Over its pin, its region shows where it is on the presented frame.
    let out = u.frame_output(vec![Event::PointerMoved(corner + vec2(14.0, -14.0))]);
    let shown = painted_areas(&out);
    assert_eq!(shown.len(), 1, "{shown:?}");
    assert!(near(&shown[0], corner) && near(&shown[0], corner + vec2(120.0, 60.0)), "{shown:?}");
    // Opened, it stays while the pointer is elsewhere.
    click(&mut u, corner + vec2(14.0, -14.0));
    let out = u.frame_output(vec![Event::PointerMoved(frame_min + vec2(300.0, 250.0))]);
    assert_eq!(painted_areas(&out).len(), 1, "the open thread's region shows");
}

fn comment_count(u: &Ui) -> usize {
    u.app.session.doc().unwrap().comments.len()
}

#[test]
fn a_click_in_the_presenters_comment_mode_adds_a_comment_on_the_frame() {
    let (mut u, f, _, frame_min) = present_comment_mode();
    click(&mut u, frame_min + vec2(120.0, 90.0));
    assert!(comments(&u)["draft"].is_array(), "the click opens a draft");
    u.frame(vec![Event::Text("hello".into())]);
    key(&mut u, Key::Enter, Modifiers::NONE);
    assert_eq!(comment_count(&u), 1);
    let doc = u.app.session.doc().unwrap();
    let c = &doc.comments[0];
    assert_eq!(c.first.text, "hello");
    assert_eq!(c.anchor, Some(f));
    assert!((c.x - 120.0).abs() <= 1.0 && (c.y - 90.0).abs() <= 1.0, "frame-relative spot {},{}", c.x, c.y);
    assert_eq!(u.app.inspect()["presenter"]["comments"], true, "the mode stays on");
    assert!(u.app.ui.present.is_some());
}

#[test]
fn a_click_on_the_presenters_draft_pin_keeps_the_typed_draft() {
    let (mut u, _, _, frame_min) = present_comment_mode();
    let at = frame_min + vec2(120.0, 90.0);
    click(&mut u, at);
    u.frame(vec![Event::Text("typed".into())]);
    // The pin's body sits above and right of the point it marks.
    click(&mut u, at + vec2(6.0, -6.0));
    let draft = u.app.ui.comments.draft.clone();
    assert_eq!(draft.as_ref().map(|d| d.2.as_str()), Some("typed"), "the draft stays open with its text: {draft:?}");
}

#[test]
fn a_click_off_the_frame_in_the_presenters_comment_mode_adds_no_draft() {
    let (mut u, _, _, frame_min) = present_comment_mode();
    click(&mut u, frame_min + vec2(-60.0, 90.0));
    assert!(comments(&u)["draft"].is_null());
    assert_eq!(comment_count(&u), 0);
    assert_eq!(u.app.inspect()["presenter"]["comments"], true);
}

#[test]
fn escape_closes_the_presenters_draft_then_the_mode() {
    let (mut u, _, _, frame_min) = present_comment_mode();
    click(&mut u, frame_min + vec2(120.0, 90.0));
    u.frame(vec![Event::Text("draft".into())]);
    key(&mut u, Key::Escape, Modifiers::NONE);
    assert!(comments(&u)["draft"].is_null(), "Escape closes the draft");
    assert_eq!(comment_count(&u), 0, "and adds no comment");
    assert_eq!(u.app.inspect()["presenter"]["comments"], true);
    assert!(u.app.ui.present.is_some());
    key(&mut u, Key::Escape, Modifiers::NONE);
    assert_eq!(u.app.inspect()["presenter"]["comments"], false, "Escape with no draft turns the mode off");
    assert!(u.app.ui.present.is_some(), "and keeps the presentation open");
    key(&mut u, Key::Escape, Modifiers::NONE);
    assert!(u.app.ui.present.is_none(), "with the mode off Escape still ends the presentation");
}

#[test]
fn a_click_in_the_presenters_comment_mode_does_not_navigate() {
    let (mut u, f, other, frame_min) = present_comment_mode();
    u.run("proto.interaction.add", json!({"id": f, "trigger": {"type": "onClick"}, "action": {"type": "navigate", "dest": other}}));
    u.frames(2, Vec::new);
    click(&mut u, frame_min + vec2(120.0, 90.0));
    u.frames(30, Vec::new);
    assert_eq!(u.app.inspect()["presenter"]["current"], json!(f), "the click placed a comment, it didn't follow the link");
    assert!(comments(&u)["draft"].is_array());
}

#[test]
fn typing_c_into_the_presenters_draft_keeps_the_mode_on() {
    let (mut u, _, _, frame_min) = present_comment_mode();
    click(&mut u, frame_min + vec2(120.0, 90.0));
    u.frame(vec![Event::Text("c".into())]);
    key(&mut u, Key::C, Modifiers::NONE);
    assert_eq!(u.app.inspect()["presenter"]["comments"], true);
    assert!(comments(&u)["draft"].is_array());
}

#[test]
fn a_comment_posted_in_the_overlap_anchors_to_the_presented_frame() {
    let mut s = Session::new();
    let a = id(&s.execute("node.create", &json!({"type": "frame", "x": 50, "y": 40, "width": 400, "height": 300})).unwrap());
    // Stacked after `a` and overlapping its right part.
    s.execute("node.create", &json!({"type": "frame", "x": 250, "y": 40, "width": 400, "height": 300})).unwrap();
    let mut u = Ui::new(s);
    u.run("proto.present", json!({"start": a}));
    key(&mut u, Key::C, Modifiers::NONE);
    click(&mut u, presented_min() + vec2(250.0, 90.0));
    u.frame(vec![Event::Text("overlap".into())]);
    key(&mut u, Key::Enter, Modifiers::NONE);
    assert_eq!(comment_count(&u), 1);
    let c = u.app.session.doc().unwrap().comments[0].clone();
    assert_eq!(c.anchor, Some(a), "the comment is on the presented frame, not the one stacked over it");
    assert_eq!(comments(&u)["open"], c.id, "its pin shows in the presenter");
}

#[test]
fn a_draft_that_fails_to_post_keeps_its_text() {
    let (mut h, _) = crate::live_tests::Harness::new();
    // A view-only link: the session refuses every edit, a comment too.
    crate::live_server_tests::joined(&mut h, figcraft_engine::live::Access::View);
    h.frames(2);
    start_draft(&mut h.app, 150.0, 150.0);
    h.frame(vec![]);
    h.frame(vec![Event::Text("hello".into())]);
    let k = |pressed| Event::Key { key: Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
    h.frame(vec![k(true), k(false)]);
    h.frames(2);
    assert!(h.app.session.doc().unwrap().comments.is_empty(), "the session refused the comment");
    let draft = h.app.ui.comments.draft.clone();
    assert_eq!(draft.as_ref().map(|d| d.2.as_str()), Some("hello"), "the draft and its text stay: {draft:?}");
}

#[test]
fn a_press_held_into_the_presenters_comment_mode_does_not_navigate_on_release() {
    let mut s = Session::new();
    let f = id(&s.execute("node.create", &json!({"type": "frame", "x": 50, "y": 40, "width": 400, "height": 300})).unwrap());
    let other = id(&s.execute("node.create", &json!({"type": "frame", "x": 700, "y": 0, "width": 400, "height": 300})).unwrap());
    let mut u = Ui::new(s);
    u.run("proto.interaction.add", json!({"id": f, "trigger": {"type": "onClick"}, "action": {"type": "navigate", "dest": other}}));
    u.run("proto.present", json!({"start": f}));
    u.frames(2, Vec::new);
    let screen = egui::Rect::from_min_size(pos2(0.0, 80.0), vec2(1440.0, 820.0));
    let at = screen.center() - vec2(200.0, 150.0) + vec2(120.0, 90.0);
    u.button(at, true);
    key(&mut u, Key::C, Modifiers::NONE);
    assert_eq!(u.app.inspect()["presenter"]["comments"], true);
    u.button(at, false);
    u.frames(30, Vec::new);
    assert_eq!(u.app.inspect()["presenter"]["current"], json!(f), "the press began before comment mode, so its release is no click");
}

#[derive(Clone, Default)]
struct Clip(Arc<Mutex<Option<String>>>);

impl Services for Clip {
    fn clipboard_set_text(&mut self, s: &str) {
        *self.0.lock().unwrap() = Some(s.to_string());
    }
}

#[test]
fn copy_for_ai_writes_the_panel_list_and_one_thread() {
    let clip = Clip::default();
    let mut app = FigApp::new(Session::new(), Box::new(clip.clone()));
    let a = app.session.execute("comment.add", &json!({"x": 10, "y": 10, "text": "First fix", "author": "You"})).unwrap()["id"].as_u64().unwrap();
    let b = app.session.execute("comment.add", &json!({"x": 20, "y": 20, "text": "Second fix", "author": "You"})).unwrap()["id"].as_u64().unwrap();
    crate::comments::copy_for_ai(&mut app, None);
    let text = clip.0.lock().unwrap().clone().expect("the panel list is copied");
    assert!(text.contains("First fix") && text.contains("Second fix"));
    assert!(text.contains("comment.reply") && text.contains("comment.resolve"));
    // One thread copies only itself.
    clip.0.lock().unwrap().take();
    crate::comments::copy_for_ai(&mut app, Some(b));
    let text = clip.0.lock().unwrap().clone().expect("one thread is copied");
    assert!(text.contains("Second fix") && !text.contains("First fix"));
    // No open comments: nothing is copied.
    app.session.execute("comment.resolve", &json!({"id": a})).unwrap();
    app.session.execute("comment.resolve", &json!({"id": b})).unwrap();
    clip.0.lock().unwrap().take();
    crate::comments::copy_for_ai(&mut app, None);
    assert!(clip.0.lock().unwrap().is_none());
}

#[test]
fn copy_for_ai_skips_resolved_threads_in_the_panel_list() {
    let clip = Clip::default();
    let mut app = FigApp::new(Session::new(), Box::new(clip.clone()));
    let a = app.session.execute("comment.add", &json!({"x": 10, "y": 10, "text": "Old resolved", "author": "You"})).unwrap()["id"].as_u64().unwrap();
    app.session.execute("comment.add", &json!({"x": 20, "y": 20, "text": "Still open", "author": "You"})).unwrap();
    app.session.execute("comment.resolve", &json!({"id": a})).unwrap();
    crate::comments::copy_for_ai(&mut app, None);
    let text = clip.0.lock().unwrap().clone().expect("the open thread is copied");
    assert!(text.contains("Still open"), "{text}");
    assert!(!text.contains("Old resolved"), "{text}");
    assert!(text.contains("comment.reply") && text.contains("comment.resolve"), "{text}");
}

/// A small PNG.
fn png() -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(12, 8, image::Rgba([40, 120, 200, 255]));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

/// Bounds of the accessible control with `role` and `label`.
fn control(u: &mut Ui, role: egui::accesskit::Role, label: &str) -> Option<egui::Rect> {
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let nodes = u.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update").nodes;
    let b = nodes.iter().map(|(_, n)| n).find(|n| n.role() == role && n.label() == Some(label))?.bounds()?;
    Some(egui::Rect::from_min_max(pos2(b.x0 as f32, b.y0 as f32), pos2(b.x1 as f32, b.y1 as f32)))
}

/// Drop `files` (name, bytes) with the pointer at `at`.
fn drop_files(u: &mut Ui, at: Pos2, files: &[(&str, Vec<u8>)]) {
    drop_files_with(u, at, files, Vec::new());
}

/// [`drop_files`] with `events` in the same frame.
fn drop_files_with(u: &mut Ui, at: Pos2, files: &[(&str, Vec<u8>)], events: Vec<Event>) {
    use crate::devmode_tail_tests::DroppedBytes;
    let dropped = files.iter().map(|(n, b)| Arc::new(DroppedBytes(std::path::PathBuf::from(n), b.clone())) as egui::DroppedFileHandle).collect();
    u.time += 1.0 / 60.0;
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, u.size)),
        time: Some(u.time),
        events: [vec![Event::PointerMoved(at)], events].concat(),
        dropped_files: dropped,
        ..Default::default()
    };
    let app = &mut u.app;
    app.before_input(&u.ctx);
    let mut out = u.ctx.run_ui(input, |ui| app.ui(ui));
    out.textures_delta.clear();
    u.frame(vec![]);
}

#[test]
fn an_image_dropped_on_the_composer_goes_with_the_comment_and_a_damaged_one_is_refused() {
    let mut u = Ui::new(Session::new());
    u.run("view.set", json!({"zoom": 1, "cx": 100, "cy": 100}));
    u.app.run("tool.set", json!({"tool": "comment"}));
    start_draft(&mut u.app, 100.0, 80.0);
    u.frame(vec![]);
    let composer = u.ctx.memory(|m| m.area_rect(egui::Id::unique("comment_draft"))).expect("the draft's composer");
    let good = png();
    let nodes = u.app.session.doc().unwrap().nodes().count();
    drop_files(&mut u, composer.center(), &[("idea.png", good.clone()), ("broken.png", good[..good.len() - 12].to_vec())]);
    assert_eq!(u.app.session.doc().unwrap().nodes().count(), nodes, "the drop belongs to the comment composer");
    assert_eq!(comments(&u)["pending"], json!(["idea.png"]), "the damaged file is left out");
    // Images alone post.
    key(&mut u, Key::Enter, Modifiers::NONE);
    let c = u.app.session.doc().unwrap().comments.last().expect("posted").clone();
    assert_eq!(c.first.attachments.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["idea.png"]);
    assert_eq!((comments(&u)["open"].as_u64(), comments(&u)["pending"].clone()), (Some(c.id), json!([])));
}

#[test]
fn images_waiting_in_a_composer_stay_with_their_file_when_the_tab_changes() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"name": "Other"})).unwrap();
    let theirs = add(&mut s, 100.0, 100.0, "Other file", "Sam");
    s.execute("doc.switch", &json!({"index": 0})).unwrap();
    let mine = add(&mut s, 100.0, 100.0, "This file", "Sam");
    let mut u = Ui::new(s);
    u.run("view.set", json!({"zoom": 1, "cx": 100, "cy": 100}));
    let count = |u: &Ui| u.app.session.docs.iter().map(|d| d.doc.comments.len()).collect::<Vec<_>>();
    let before = count(&u);
    // A draft with an image, then the other tab: the draft and its image are put away.
    start_draft(&mut u.app, 150.0, 150.0);
    u.frame(vec![]);
    let composer = u.ctx.memory(|m| m.area_rect(egui::Id::unique("comment_draft"))).expect("the draft's composer");
    drop_files(&mut u, composer.center(), &[("idea.png", png())]);
    assert_eq!(comments(&u)["pending"], json!(["idea.png"]));
    u.run("doc.switch", json!({"index": 1}));
    u.frame(vec![]);
    key(&mut u, Key::Enter, Modifiers::NONE);
    assert_eq!((comments(&u)["draft"].clone(), comments(&u)["pending"].clone()), (Value::Null, json!([])));
    assert_eq!(count(&u), before, "nothing was posted to either file");
    // A reply with an image, then the other tab, even where a thread there has the same id.
    u.run("doc.switch", json!({"index": 0}));
    u.app.ui.comments.show(mine);
    u.frames(2, Vec::new);
    let composer = u.ctx.memory(|m| m.area_rect(egui::Id::unique("comment_thread"))).expect("the thread's composer");
    drop_files(&mut u, composer.center(), &[("idea.png", png())]);
    assert_eq!(comments(&u)["pending"], json!(["idea.png"]));
    u.run("doc.switch", json!({"index": 1}));
    u.app.ui.comments.show(theirs);
    u.frames(2, Vec::new);
    key(&mut u, Key::Enter, Modifiers::NONE);
    assert_eq!(comments(&u)["pending"], json!([]));
    assert!(u.app.session.docs.iter().all(|d| d.doc.comments.iter().all(|c| c.replies.is_empty())), "no reply went anywhere");
}

/// A file pick that comes back only once `.0` is set.
struct Slow(Arc<std::sync::atomic::AtomicBool>);

impl Services for Slow {
    fn pick_open_contents(&mut self, _: &str, _: &[&str]) -> Option<crate::services::ContentsFuture> {
        let done = self.0.clone();
        Some(Box::pin(std::future::poll_fn(move |_| {
            if done.load(std::sync::atomic::Ordering::SeqCst) {
                std::task::Poll::Ready(Some(Ok(("late.png".into(), png()))))
            } else {
                std::task::Poll::Pending
            }
        })))
    }
}

#[test]
fn a_reply_waits_for_an_image_still_being_picked() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let mut s = Session::new();
    let id = add(&mut s, 100.0, 100.0, "Review", "Sam");
    let released = Arc::new(AtomicBool::new(false));
    let mut u = Ui::new(s);
    u.app.services = Box::new(Slow(released.clone()));
    u.run("view.set", json!({"zoom": 1, "cx": 100, "cy": 100}));
    u.app.ui.comments.show(id);
    u.frames(2, Vec::new);
    let button = control(&mut u, egui::accesskit::Role::Button, "Attach image or GIF").expect("reply attachment button");
    click(&mut u, button.center());
    // Enter while the image is still on its way: the reply waits, and says why.
    writing_reply(&mut u, id, "Looks good");
    key(&mut u, Key::Enter, Modifiers::NONE);
    let replies = |u: &Ui| u.app.session.doc().unwrap().comment(id).unwrap().replies.clone();
    assert!(replies(&u).is_empty(), "not posted yet");
    assert_eq!(u.app.ui.comments.reply, "Looks good", "the text is kept");
    // A fresh AccessKit tree (once on, an update holds only what changed).
    u.ctx.disable_accesskit();
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let nodes = u.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update").nodes;
    assert!(nodes.iter().any(|(_, n)| n.label() == Some("Loading image…")), "the composer says it is loading");
    // Once it has come, the reply goes with it.
    released.store(true, Ordering::SeqCst);
    u.frames(3, Vec::new);
    assert_eq!(comments(&u)["pending"], json!(["late.png"]));
    writing_reply(&mut u, id, "Looks good");
    key(&mut u, Key::Enter, Modifiers::NONE);
    assert_eq!(replies(&u).iter().map(|r| (r.text.as_str(), r.attachments.len())).collect::<Vec<_>>(), [("Looks good", 1)]);
}

#[test]
fn an_image_dropped_with_the_key_that_posts_the_presenters_draft_stays_with_its_text() {
    let (mut u, _, _, frame_min) = present_comment_mode();
    click(&mut u, frame_min + vec2(120.0, 90.0));
    u.frame(vec![Event::Text("With a picture".into())]);
    let composer = u.ctx.memory(|m| m.area_rect(egui::Id::unique("comment_draft"))).expect("the draft's composer");
    let enter = |pressed| Event::Key { key: Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
    drop_files_with(&mut u, composer.center(), &[("idea.png", png())], vec![enter(true), enter(false)]);
    u.frames(2, Vec::new);
    assert_eq!(comment_count(&u), 0, "the draft waits for the image");
    let draft = u.app.ui.comments.draft.clone();
    assert_eq!(draft.as_ref().map(|d| d.2.as_str()), Some("With a picture"), "and keeps its text: {draft:?}");
    assert_eq!(comments(&u)["pending"], json!(["idea.png"]));
    key(&mut u, Key::Enter, Modifiers::NONE);
    let doc = u.app.session.doc().unwrap();
    let posted = doc.comments.iter().map(|c| (c.first.text.as_str(), c.first.attachments.len())).collect::<Vec<_>>();
    assert_eq!(posted, [("With a picture", 1)]);
}

#[test]
fn a_finished_image_pick_leaves_the_composer_out_of_a_later_dialog() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let mut s = Session::new();
    let id = add(&mut s, 100.0, 100.0, "Review", "Sam");
    let released = Arc::new(AtomicBool::new(false));
    let mut u = Ui::new(s);
    u.app.services = Box::new(Slow(released.clone()));
    u.run("view.set", json!({"zoom": 1, "cx": 100, "cy": 100}));
    u.app.ui.comments.show(id);
    u.frames(2, Vec::new);
    let button = control(&mut u, egui::accesskit::Role::Button, "Attach image or GIF").expect("reply attachment button");
    click(&mut u, button.center());
    released.store(true, Ordering::SeqCst);
    u.frames(3, Vec::new);
    assert_eq!(comments(&u)["pending"], json!(["late.png"]));
    // Another dialog, opened for something else, is still open when the reply is sent.
    released.store(false, Ordering::SeqCst);
    u.app.pick_file("Open", &["fig"], false, |_, _| {});
    writing_reply(&mut u, id, "Looks good");
    key(&mut u, Key::Enter, Modifiers::NONE);
    let replies = u.app.session.doc().unwrap().comment(id).unwrap().replies.clone();
    assert_eq!(replies.iter().map(|r| (r.text.as_str(), r.attachments.len())).collect::<Vec<_>>(), [("Looks good", 1)]);
}

#[test]
fn a_drop_while_another_image_is_being_read_says_so() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let mut s = Session::new();
    let id = add(&mut s, 100.0, 100.0, "Review", "Sam");
    let released = Arc::new(AtomicBool::new(false));
    let mut u = Ui::new(s);
    u.app.services = Box::new(Slow(released.clone()));
    u.run("view.set", json!({"zoom": 1, "cx": 100, "cy": 100}));
    u.app.ui.comments.show(id);
    u.frames(2, Vec::new);
    let button = control(&mut u, egui::accesskit::Role::Button, "Attach image or GIF").expect("reply attachment button");
    click(&mut u, button.center());
    let composer = u.ctx.memory(|m| m.area_rect(egui::Id::unique("comment_thread"))).expect("the thread's composer");
    let nodes = u.app.session.doc().unwrap().nodes().count();
    u.app.ui.toast = None;
    drop_files(&mut u, composer.center(), &[("second.png", png())]);
    assert!(u.app.ui.toast.is_some(), "the drop isn't lost without a word");
    assert_eq!(u.app.session.doc().unwrap().nodes().count(), nodes, "nor placed on the canvas");
    released.store(true, Ordering::SeqCst);
    u.frames(3, Vec::new);
    assert_eq!(comments(&u)["pending"], json!(["late.png"]), "the first read still arrives");
}

#[test]
fn an_image_read_that_finishes_after_a_tab_change_stays_out_of_a_thread_with_the_same_id() {
    use std::sync::atomic::AtomicBool;
    let mut s = Session::new();
    let id = add(&mut s, 100.0, 100.0, "This file", "Sam");
    // The other file has a thread with the same id.
    let mut twin = s.doc().unwrap().comment(id).unwrap().clone();
    s.execute("file.new", &json!({"name": "Other"})).unwrap();
    (twin.page, twin.anchor, twin.x, twin.y) = (s.page().unwrap(), None, 100.0, 100.0);
    s.ds_mut().unwrap().doc_mut().comments.push(twin);
    s.execute("doc.switch", &json!({"index": 0})).unwrap();
    let released = Arc::new(AtomicBool::new(false));
    let mut u = Ui::new(s);
    u.app.services = Box::new(Slow(released.clone()));
    u.run("view.set", json!({"zoom": 1, "cx": 100, "cy": 100}));
    u.app.ui.comments.show(id);
    u.frames(2, Vec::new);
    let button = control(&mut u, egui::accesskit::Role::Button, "Attach image or GIF").expect("reply attachment button");
    click(&mut u, button.center());
    // The other file's thread with the same id is open when the read finishes.
    u.run("doc.switch", json!({"index": 1}));
    u.frame(vec![]);
    u.app.ui.comments.show(id);
    u.frames(2, Vec::new);
    released.store(true, std::sync::atomic::Ordering::SeqCst);
    u.frames(3, Vec::new);
    assert_eq!(u.app.session.ds().unwrap().doc.name, "Other");
    assert_eq!((comments(&u)["open"].as_u64(), comments(&u)["pending"].clone()), (Some(id), json!([])));
}

#[test]
fn picking_an_image_adds_it_to_the_draft() {
    struct Files;
    impl Services for Files {
        fn pick_open_contents(&mut self, _: &str, _: &[&str]) -> Option<crate::services::ContentsFuture> {
            Some(Box::pin(std::future::ready(Some(Ok(("picked.png".into(), png()))))))
        }
    }
    let mut u = Ui::new(Session::new());
    u.app.services = Box::new(Files);
    u.run("view.set", json!({"zoom": 1, "cx": 100, "cy": 100}));
    u.app.run("tool.set", json!({"tool": "comment"}));
    start_draft(&mut u.app, 100.0, 80.0);
    let button = control(&mut u, egui::accesskit::Role::Button, "Attach image or GIF").expect("composer attachment button");
    click(&mut u, button.center());
    u.frame(vec![]);
    assert_eq!(comments(&u)["pending"], json!(["picked.png"]));
}

#[test]
fn pasting_clipboard_pixels_attaches_them_to_a_reply() {
    struct BitmapClipboard;
    impl Services for BitmapClipboard {
        fn clipboard_get_image(&mut self) -> Option<(u32, u32, Vec<u8>)> {
            Some((1, 1, vec![40, 120, 200, 255]))
        }
    }
    let pastes: [(Box<dyn Services>, Event); 2] = [
        (Box::new(BitmapClipboard), Event::Paste(String::new())),
        (Box::new(crate::NoServices), Event::PasteImage(Arc::new(egui::ColorImage::filled([1, 1], egui::Color32::RED)))),
    ];
    for (clipboard, event) in pastes {
        let mut s = Session::new();
        let id = add(&mut s, 100.0, 100.0, "Review", "Sam");
        let mut u = Ui::new(s);
        u.app.services = clipboard;
        u.run("view.set", json!({"zoom": 1, "cx": 100, "cy": 100}));
        u.app.ui.comments.show(id);
        u.frames(2, Vec::new);
        u.frame(vec![event]);
        key(&mut u, Key::Enter, Modifiers::NONE);
        let c = u.app.session.doc().unwrap().comment(id).unwrap();
        assert_eq!(c.replies.len(), 1);
        assert_eq!(c.replies[0].attachments.len(), 1);
    }
}

#[test]
fn a_desktop_paste_that_comes_with_the_key_that_sends_the_reply_goes_with_it() {
    let mut s = Session::new();
    let id = add(&mut s, 100.0, 100.0, "Review", "Sam");
    let mut u = Ui::new(s);
    u.run("view.set", json!({"zoom": 1, "cx": 100, "cy": 100}));
    u.app.ui.comments.show(id);
    u.frames(2, Vec::new);
    writing_reply(&mut u, id, "With it");
    let enter = |pressed| Event::Key { key: Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
    let pixels = Event::PasteImage(Arc::new(egui::ColorImage::filled([1, 1], egui::Color32::RED)));
    u.frame(vec![pixels, enter(true), enter(false)]);
    u.frame(vec![]);
    let c = u.app.session.doc().unwrap().comment(id).unwrap();
    assert_eq!(c.replies.iter().map(|r| (r.text.as_str(), r.attachments.len())).collect::<Vec<_>>(), [("With it", 1)]);
    assert_eq!(comments(&u)["pending"], json!([]));
}

/// A thread open with its reply field focused and `text` typed in it.
fn writing_reply(u: &mut Ui, id: u64, text: &str) {
    u.app.ui.comments.reply = text.into();
    u.ctx.memory_mut(|m| m.request_focus(egui::Id::unique(("comment_reply", id))));
    u.frame(vec![]);
}

/// A browser paste of a file of `size` bytes into the composer with the keyboard.
fn browser_paste(u: &mut Ui, size: u64) -> crate::comments::CommentPaste {
    u.app.image_paste_started("pasted.png", size as f64).expect("pasted into a composer").expect("room for it")
}

#[test]
fn a_browser_paste_goes_only_to_the_composer_it_was_pasted_in() {
    let mut s = Session::new();
    let id = add(&mut s, 100.0, 100.0, "Review", "Sam");
    let mut u = Ui::new(s);
    u.run("view.set", json!({"zoom": 1, "cx": 100, "cy": 100}));
    u.app.ui.comments.show(id);
    u.frames(2, Vec::new);
    let replies = |u: &Ui| u.app.session.doc().unwrap().comment(id).unwrap().replies.clone();
    // Read in time for the key that sends the reply (both before the same frame): it goes with it.
    writing_reply(&mut u, id, "With it");
    let size = png().len() as u64;
    let paste = browser_paste(&mut u, size);
    u.app.comment_paste_arrived(paste, Ok(png()));
    key(&mut u, Key::Enter, Modifiers::NONE);
    assert_eq!(replies(&u).last().map(|r| r.attachments.len()), Some(1), "posted with the image");
    // Enter before the image has come: the reply waits for it, then goes with it.
    writing_reply(&mut u, id, "Waited");
    let waited = browser_paste(&mut u, size);
    key(&mut u, Key::Enter, Modifiers::NONE);
    assert_eq!((replies(&u).len(), u.app.ui.comments.reply.as_str()), (1, "Waited"), "not posted yet, the text kept");
    u.app.comment_paste_arrived(waited, Ok(png()));
    key(&mut u, Key::Enter, Modifiers::NONE);
    assert_eq!(replies(&u).last().map(|r| (r.text.as_str(), r.attachments.len())), Some(("Waited", 1)));
    // Two reads at once, the first for a composer that closed meanwhile: only the second is the new one's.
    writing_reply(&mut u, id, "");
    let first = browser_paste(&mut u, size);
    u.app.ui.comments.close();
    u.app.ui.comments.show(id);
    u.frame(vec![]);
    writing_reply(&mut u, id, "Next");
    let second = browser_paste(&mut u, size);
    u.app.comment_paste_arrived(first, Ok(png()));
    u.frame(vec![]);
    assert_eq!(comments(&u)["pending"], json!([]), "the first image isn't the next reply's");
    u.app.comment_paste_arrived(second, Ok(png()));
    u.frame(vec![]);
    assert_eq!(comments(&u)["pending"], json!([""]), "the second is");
    // A read that ends after the composer closed goes nowhere: not to the canvas either.
    let late = browser_paste(&mut u, size);
    u.app.ui.comments.close();
    let nodes = u.app.session.doc().unwrap().nodes().count();
    u.app.comment_paste_arrived(late, Ok(png()));
    u.frames(2, Vec::new);
    assert_eq!((comments(&u)["pending"].clone(), u.app.session.doc().unwrap().nodes().count()), (json!([]), nodes));
    // A new comment waits the same way.
    let threads = u.app.session.doc().unwrap().comments.len();
    start_draft(&mut u.app, 150.0, 150.0);
    u.ctx.memory_mut(|m| m.request_focus(egui::Id::unique("comment_draft_text")));
    u.frame(vec![]);
    let pasted = browser_paste(&mut u, size);
    key(&mut u, Key::Enter, Modifiers::NONE);
    assert_eq!(u.app.session.doc().unwrap().comments.len(), threads, "not posted yet");
    u.app.comment_paste_arrived(pasted, Ok(png()));
    key(&mut u, Key::Enter, Modifiers::NONE);
    let doc = u.app.session.doc().unwrap();
    assert_eq!((doc.comments.len(), doc.comments.last().map(|c| c.first.attachments.len())), (threads + 1, Some(1)));
}

#[test]
fn a_browser_paste_has_only_the_room_its_message_has_left() {
    use figcraft_doc::Attachment;
    let mut s = Session::new();
    let id = add(&mut s, 100.0, 100.0, "Review", "Sam");
    let mut u = Ui::new(s);
    u.run("view.set", json!({"zoom": 1, "cx": 100, "cy": 100}));
    u.app.ui.comments.show(id);
    u.frames(2, Vec::new);
    writing_reply(&mut u, id, "");
    // An image already with the message takes its room.
    let small = png().len() as u64;
    let paste = browser_paste(&mut u, small);
    u.app.comment_paste_arrived(paste, Ok(png()));
    u.frame(vec![]);
    let over = |u: &mut Ui, size: u64| matches!(u.app.image_paste_started("big.png", size as f64), Some(Err(_)));
    assert!(over(&mut u, Attachment::MAX_BYTES - small + 1), "refused before it is read");
    // Two pastes still being read: together they are more than the room, so the second is refused.
    let half = (Attachment::MAX_BYTES - small) / 2 + 1;
    let reading = browser_paste(&mut u, half);
    assert!(over(&mut u, half), "the first read holds its size");
    // Once that read ends (here: it couldn't be read), its room is free again.
    u.app.comment_paste_arrived(reading, Err("unreadable".into()));
    let again = browser_paste(&mut u, half);
    u.app.comment_paste_arrived(again, Err("unreadable".into()));
    // Not pasted in a composer: an ordinary paste.
    u.app.ui.comments.close();
    u.frame(vec![]);
    assert!(u.app.image_paste_started("pasted.png", small as f64).is_none());
}

#[test]
fn the_attachment_picker_asks_for_no_more_than_the_message_has_room_for() {
    struct Budget(Arc<Mutex<Vec<u64>>>);
    impl Services for Budget {
        fn pick_open_contents_at_most(&mut self, _: &str, _: &[&str], max: u64) -> Option<crate::services::ContentsFuture> {
            self.0.lock().unwrap().push(max);
            Some(Box::pin(std::future::ready(Some(Ok(("picked.png".into(), png()))))))
        }
    }
    let asked = Arc::new(Mutex::new(Vec::new()));
    let mut u = Ui::new(Session::new());
    u.app.services = Box::new(Budget(asked.clone()));
    u.run("view.set", json!({"zoom": 1, "cx": 100, "cy": 100}));
    u.app.run("tool.set", json!({"tool": "comment"}));
    start_draft(&mut u.app, 100.0, 80.0);
    for _ in 0..2 {
        let button = control(&mut u, egui::accesskit::Role::Button, "Attach image or GIF").expect("composer attachment button");
        click(&mut u, button.center());
        u.frame(vec![]);
    }
    let asked = asked.lock().unwrap().clone();
    assert_eq!(asked.len(), 2);
    assert!(asked[0] <= figcraft_doc::Attachment::MAX_BYTES && asked[1] < asked[0], "less room once an image is attached: {asked:?}");
    // A browser refuses a file over that before reading it.
    assert!(crate::browser_fits("big.png", (asked[1] + 1) as f64, asked[1]).is_err());
    assert!(crate::browser_fits("small.png", asked[1] as f64, asked[1]).is_ok());
}

#[test]
fn clearing_the_caption_keeps_the_attached_image() {
    use base64::Engine as _;
    let mut u = Ui::new(Session::new());
    u.run("view.set", json!({"zoom": 1, "cx": 100, "cy": 100}));
    let data = base64::engine::general_purpose::STANDARD.encode(png());
    let id = u.run("comment.add", json!({"x": 100, "y": 100, "text": "Caption", "attachments": [{"data": data}]}))["id"].as_u64().unwrap();
    u.app.ui.comments.show(id);
    u.app.ui.comments.editing = Some((id, 0, String::new()));
    u.frames(2, Vec::new);
    u.ctx.memory_mut(|m| m.request_focus(egui::Id::unique(("comment_edit", id, 0usize))));
    key(&mut u, Key::Enter, Modifiers::NONE);
    let message = &u.app.session.doc().unwrap().comment(id).unwrap().first;
    assert!(message.text.is_empty());
    assert_eq!(message.attachments.len(), 1);
}

#[test]
fn comment_gif_playback_fits_each_texture_to_the_viewer_and_backend() {
    let mut bytes = Vec::new();
    {
        let mut encoder = image::codecs::gif::GifEncoder::new(&mut bytes);
        for shade in [60, 200] {
            let pixels = image::RgbaImage::from_pixel(1536, 6, image::Rgba([shade, 0, 0, 255]));
            encoder.encode_frame(image::Frame::from_parts(pixels, 0, 0, image::Delay::from_numer_denom_ms(100, 1))).unwrap();
        }
    }
    let key = figcraft_format::image_hash(&bytes);
    let data = figcraft_doc::ImageData::new(Arc::new(bytes), 1536, 6);
    let ctx = egui::Context::default();
    let input = egui::RawInput { max_texture_side: Some(1024), ..Default::default() };
    let mut output = ctx.run_ui(input, |ui| {
        for (frame, now) in [(0, 0.0), (1, 0.15)] {
            for (side, expected) in [(1400.0, [1024, 4]), (512.0, [512, 2])] {
                let texture = crate::comments::picture(ui.ctx(), &key, Some(&data), Default::default(), side, (frame, now)).unwrap();
                assert_eq!(texture.size(), expected);
            }
        }
    });
    output.textures_delta.clear();
}

#[test]
fn a_threads_image_opens_larger_and_escape_closes_it_before_the_thread() {
    use base64::Engine as _;
    let mut s = Session::new();
    let data = base64::engine::general_purpose::STANDARD.encode(png());
    let attachments = json!([{"data": data, "name": "idea.png"}]);
    let c = s.execute("comment.add", &json!({"x": 100, "y": 100, "text": "Like this?", "author": "Sam", "attachments": attachments})).unwrap()["id"]
        .as_u64()
        .unwrap();
    let image = s.doc().unwrap().comment(c).unwrap().first.attachments[0].image.clone();
    let mut u = Ui::new(s);
    u.run("view.set", json!({"zoom": 1, "cx": 100, "cy": 100}));
    click_pin(&mut u, 100.0, 100.0);
    assert_eq!(comments(&u)["open"], c);
    let thumb = control(&mut u, egui::accesskit::Role::Button, "Open image idea.png").expect("the thumbnail shows in the thread");
    click(&mut u, thumb.center());
    assert_eq!(comments(&u)["viewing"], image);
    let viewer = control(&mut u, egui::accesskit::Role::Image, "Attached image idea.png").expect("the image is accessible in the viewer");
    assert!(viewer.width() > thumb.width() && viewer.height() > thumb.height());
    key(&mut u, Key::Escape, Modifiers::NONE);
    assert_eq!((comments(&u)["viewing"].clone(), comments(&u)["open"].as_u64()), (Value::Null, Some(c)));
    key(&mut u, Key::Escape, Modifiers::NONE);
    assert_eq!(comments(&u)["open"], Value::Null);
}
