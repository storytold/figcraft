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
    let screen = egui::Rect::from_min_size(pos2(0.0, 80.0), vec2(1440.0, 820.0));
    let frame_min = screen.center() - vec2(200.0, 150.0);
    let pin = frame_min + vec2(100.0, 100.0) + vec2(14.0, -14.0);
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
    let screen = egui::Rect::from_min_size(pos2(0.0, 80.0), vec2(1440.0, 820.0));
    (u, f, other, screen.center() - vec2(200.0, 150.0))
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
    let screen = egui::Rect::from_min_size(pos2(0.0, 80.0), vec2(1440.0, 820.0));
    let frame_min = screen.center() - vec2(200.0, 150.0);
    click(&mut u, frame_min + vec2(250.0, 90.0));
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
