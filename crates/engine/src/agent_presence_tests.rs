//! An attached AI agent's presence (#1416): its commands set it, on what they edited or selected;
//! it goes a short while after its last command; the user's commands never make one. Following it
//! (#3148) shows where it works until it goes or the user takes the view back.

use std::time::Duration;

use figcraft_doc::NodeId;
use serde_json::{Value, json};

use crate::Session;
use crate::agent::LINGER;

fn id(v: &Value) -> NodeId {
    NodeId(v["id"].as_u64().unwrap())
}

fn rect(s: &mut Session, agent: Option<&str>, x: i32) -> NodeId {
    id(&s.execute_as(agent, "shape.rectangle", &json!({"x": x, "y": 0, "width": 40, "height": 40})).unwrap())
}

#[test]
fn an_agents_edit_shows_it_on_the_layers_it_changed() {
    let mut s = Session::new();
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 300, "height": 200})).unwrap());
    let r = id(&s.execute_as(Some("Claude"), "shape.rectangle", &json!({"parent": f, "x": 10, "y": 10, "width": 40, "height": 40})).unwrap());
    let p = s.agent_presence.clone().expect("the agent is at work");
    assert_eq!(p.name, "Claude (agent)");
    assert_eq!(p.doc, s.ds().unwrap().uid);
    assert_eq!(p.layers, vec![r], "the new layer, not the frame whose children changed with it");
    assert_eq!(s.agent, None, "the command ran as the agent only");
}

#[test]
fn an_agents_selection_shows_it_there_and_a_look_keeps_it() {
    let mut s = Session::new();
    let (a, b) = (rect(&mut s, None, 0), rect(&mut s, None, 100));
    s.execute_as(Some(""), "select.set", &json!({"ids": [a, b]})).unwrap();
    let p = s.agent_presence.clone().unwrap();
    assert_eq!((p.name.as_str(), p.layers.clone()), ("AI agent", vec![a, b]));
    // A command that changes nothing keeps where it works and when it was last seen moves on.
    s.execute_as(Some(""), "view.zoomFit", &json!({})).unwrap();
    let again = s.agent_presence.clone().unwrap();
    assert_eq!(again.layers, vec![a, b]);
    assert!(again.at >= p.at);
    // So does a failed one.
    assert!(s.execute_as(Some(""), "node.set", &json!({"ids": [999_999], "props": {}})).is_err());
    assert_eq!(s.agent_presence.as_ref().unwrap().layers, vec![a, b]);
}

#[test]
fn the_presence_goes_a_short_while_after_the_last_command() {
    let mut s = Session::new();
    rect(&mut s, Some("Claude"), 0);
    let at = s.agent_presence.as_ref().unwrap().at;
    assert!(s.agent_presence_at(at).is_some());
    assert!(s.agent_presence_at(at + LINGER - Duration::from_millis(1)).is_some());
    assert_eq!(s.agent_presence.as_ref().unwrap().left(at + Duration::from_secs(2)), LINGER - Duration::from_secs(2));
    assert!(s.agent_presence_at(at + LINGER).is_none(), "gone after the linger");
}

#[test]
fn the_users_commands_never_make_one() {
    let mut s = Session::new();
    let a = rect(&mut s, None, 0);
    s.execute("select.set", &json!({"ids": [a]})).unwrap();
    s.execute("node.set", &json!({"ids": [a], "props": {"x": 50}})).unwrap();
    assert!(s.agent_presence.is_none());
    // An agent's name on one file: the user's later edits elsewhere don't move it.
    rect(&mut s, Some("Claude"), 200);
    let before = s.agent_presence.clone();
    s.execute("node.set", &json!({"ids": [a], "props": {"x": 80}})).unwrap();
    assert_eq!(s.agent_presence, before);
}

#[test]
fn another_file_starts_afresh() {
    let mut s = Session::new();
    let a = rect(&mut s, Some("Claude"), 0);
    assert_eq!(s.agent_presence.as_ref().unwrap().layers, vec![a]);
    s.execute("file.new", &json!({})).unwrap();
    s.execute_as(Some("Claude"), "view.zoomFit", &json!({})).unwrap();
    let p = s.agent_presence.clone().unwrap();
    assert_eq!(p.doc, s.ds().unwrap().uid);
    assert!(p.layers.is_empty(), "the old file's layers don't follow it");
}

/// Whether layer `n` lies wholly in the active document's view.
fn in_view(s: &Session, n: NodeId) -> bool {
    let ds = s.ds().unwrap();
    let b = ds.doc.bounds_of(&[n]).unwrap();
    let (x0, y0) = ds.view.origin();
    let z = ds.view.zoom;
    b.x0 >= x0 && b.y0 >= y0 && b.x1 <= x0 + ds.view.vw / z && b.y1 <= y0 + ds.view.vh / z
}

fn view(s: &Session) -> (NodeId, f64, f64, f64) {
    let ds = s.ds().unwrap();
    (ds.page, ds.view.cx, ds.view.cy, ds.view.zoom)
}

#[test]
fn following_the_agent_needs_one_at_work_here() {
    let mut s = Session::new();
    assert!(s.execute("agent.follow", &json!({"on": true})).is_err(), "no agent");
    rect(&mut s, Some("Claude"), 0);
    assert!(s.execute("agent.follow", &json!({"on": "maybe"})).is_err());
    let r = s.execute("agent.follow", &json!({})).unwrap();
    assert_eq!((r["following"].as_bool(), r["agent"].as_str()), (Some(true), Some("Claude (agent)")));
    assert_eq!(s.execute("agent.follow", &json!({})).unwrap()["following"], false, "a toggle");
    assert!(!s.agent_following());
    // Another file in front: its agent isn't at work there.
    s.execute("file.new", &json!({})).unwrap();
    assert!(s.execute("agent.follow", &json!({"on": true})).is_err());
}

#[test]
fn following_brings_the_agents_layers_into_view_and_holds_still_when_they_are() {
    let mut s = Session::new();
    let far = rect(&mut s, Some("Claude"), 20_000);
    assert!(!in_view(&s, far));
    s.execute("agent.follow", &json!({"on": true})).unwrap();
    assert!(in_view(&s, far), "starting to follow shows what it works on");
    // Its next layer, far away again: the view goes there.
    let next = rect(&mut s, Some("Claude"), -20_000);
    assert!(in_view(&s, next));
    // A layer already in view leaves the view where it is.
    let at = view(&s);
    s.execute_as(Some("Claude"), "node.set", &json!({"ids": [next], "props": {"name": "Card"}})).unwrap();
    assert_eq!(view(&s), at);
    assert!(s.agent_following());
}

#[test]
fn following_goes_to_the_page_the_agent_works_on() {
    let mut s = Session::new();
    let first = s.ds().unwrap().page;
    s.execute("page.add", &json!({"name": "Other"})).unwrap();
    let other = rect(&mut s, None, 9_000);
    s.execute("view.prevPage", &json!({})).unwrap();
    rect(&mut s, Some("Claude"), 0);
    s.execute("agent.follow", &json!({"on": true})).unwrap();
    assert_eq!(s.ds().unwrap().page, first);
    s.execute_as(Some("Claude"), "node.set", &json!({"ids": [other], "props": {"y": 40}})).unwrap();
    assert_ne!(s.ds().unwrap().page, first, "its page");
    assert!(in_view(&s, other));
}

#[test]
fn moving_the_view_escape_or_the_agent_leaving_stop_following() {
    let mut s = Session::new();
    rect(&mut s, Some("Claude"), 0);
    s.execute("agent.follow", &json!({"on": true})).unwrap();
    // The user moves the view: the agent's next edit doesn't take it back.
    s.execute("view.pan", &json!({"dx": 1, "dy": 0})).unwrap();
    let at = view(&s);
    let far = rect(&mut s, Some("Claude"), 30_000);
    assert!(!s.agent_following());
    assert_eq!(view(&s), at);
    assert!(!in_view(&s, far));
    // Escape.
    s.execute("agent.follow", &json!({"on": true})).unwrap();
    s.escape().unwrap();
    assert!(!s.agent_following());
    // The agent's avatar goes.
    s.execute("agent.follow", &json!({"on": true})).unwrap();
    let gone = s.agent_presence.as_ref().unwrap().at + LINGER;
    assert!(!s.agent_follow_check(gone - Duration::from_millis(1)), "a pause keeps following");
    assert!(s.agent_follow_check(gone));
    assert!(!s.agent_following());
}

#[test]
fn following_never_takes_the_agent_back_to_a_page_it_left() {
    let mut s = Session::new();
    let first = s.ds().unwrap().page;
    let other = id(&s.execute("page.add", &json!({"name": "Other"})).unwrap());
    s.execute("view.prevPage", &json!({})).unwrap();
    let a = &json!({"x": 0, "y": 0, "width": 40, "height": 40, "select": false});
    s.execute_as(Some("Claude"), "shape.rectangle", a).unwrap();
    s.execute("agent.follow", &json!({"on": true})).unwrap();
    // It goes to the other page without selecting anything there: its old layer is stale.
    s.execute_as(Some("Claude"), "view.nextPage", &json!({})).unwrap();
    assert_eq!(s.ds().unwrap().page, other, "the page it went to");
    assert!(s.agent_presence.as_ref().unwrap().layers.is_empty());
    let next = id(&s.execute_as(Some("Claude"), "shape.rectangle", a).unwrap());
    assert_eq!(s.ds().unwrap().doc.page_of(next), Some(other), "its next layer lands where it went");
    assert_eq!(s.ds().unwrap().page, other);
    assert_ne!(other, first);
    assert!(s.agent_following());
}

/// Following an agent to another page ends the text being edited there and then: the typing stays,
/// and no gesture is left open to hold auto-save or later edits. The agent's edit, made by itself
/// or in a batch, and the typing are steps of their own, each undone and redone on its page (#3925).
#[test]
fn following_an_agent_away_ends_the_text_being_edited() {
    for batch in [false, true] {
        let mut s = Session::new();
        let other = id(&s.execute("page.add", &json!({"name": "Other"})).unwrap());
        let r = rect(&mut s, None, 0);
        s.execute("view.prevPage", &json!({})).unwrap();
        let t = id(&s.execute("text.create", &json!({"text": "Hello", "x": 0, "y": 0})).unwrap());
        s.execute_as(Some("Claude"), "shape.rectangle", &json!({"x": 200, "y": 0, "width": 40, "height": 40, "select": false})).unwrap();
        s.execute("agent.follow", &json!({"on": true})).unwrap();
        crate::textedit::begin(&mut s, t, Some(5), false).unwrap();
        crate::textedit::insert(&mut s, "!").unwrap();
        let rename = json!({"id": r, "props": {"name": "Agent's"}});
        if batch {
            s.execute_as(Some("Claude"), "command.batch", &json!({"commands": [{"command": "node.set", "params": rename}]})).unwrap();
        } else {
            s.execute_as(Some("Claude"), "node.set", &rename).unwrap();
        }
        let ds = s.ds().unwrap();
        assert_eq!(ds.page, other, "{batch}: followed there");
        assert!(ds.text_edit.is_none() && ds.interaction.is_none(), "{batch}: editing ended with its page");
        let text = |s: &Session| s.doc().unwrap().node(t).and_then(|n| n.kind.text().map(|d| d.characters.clone()));
        let name = |s: &Session| s.doc().unwrap().node(r).unwrap().name.clone();
        assert_eq!(text(&s).as_deref(), Some("Hello!"));
        s.execute("edit.undo", &json!({})).unwrap();
        assert_ne!(name(&s), "Agent's", "{batch}: the agent's edit is taken back");
        assert_eq!(text(&s).as_deref(), Some("Hello!"), "{batch}: the typing stays");
        s.execute("edit.redo", &json!({})).unwrap();
        assert_eq!(name(&s), "Agent's", "{batch}: and made again");
        s.execute("view.prevPage", &json!({})).unwrap();
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(text(&s).as_deref(), Some("Hello"), "{batch}: the typing is taken back");
        assert_eq!(name(&s), "Agent's", "{batch}: the agent's edit stays");
        s.execute("edit.redo", &json!({})).unwrap();
        assert_eq!((text(&s).as_deref(), name(&s).as_str()), (Some("Hello!"), "Agent's"), "{batch}: the typing is made again");
    }
}

#[test]
fn a_batch_that_edits_then_goes_to_another_page_is_followed_there() {
    let mut s = Session::new();
    let other = id(&s.execute("page.add", &json!({"name": "Other"})).unwrap());
    s.execute("view.prevPage", &json!({})).unwrap();
    let left = s.ds().unwrap().page;
    let a = json!({"x": 0, "y": 0, "width": 40, "height": 40, "select": false});
    s.execute_as(Some("Claude"), "shape.rectangle", &a).unwrap();
    s.execute("agent.follow", &json!({"on": true})).unwrap();
    // One batch: a layer on this page, then the other page.
    let batch = json!({"commands": [
        {"command": "shape.rectangle", "params": a},
        {"command": "view.nextPage", "params": {}},
    ]});
    s.execute_as(Some("Claude"), "command.batch", &batch).unwrap();
    assert_eq!(s.ds().unwrap().page, other, "the page the batch went to, not the one it left");
    let next = id(&s.execute_as(Some("Claude"), "shape.rectangle", &a).unwrap());
    assert_eq!(s.ds().unwrap().doc.page_of(next), Some(other));
    assert_ne!(other, left);
    assert!(s.agent_following());
}

#[test]
fn following_finds_the_agent_on_the_page_it_went_to_with_no_layers_there() {
    let mut s = Session::new();
    let other = id(&s.execute("page.add", &json!({"name": "Other"})).unwrap());
    s.execute("view.prevPage", &json!({})).unwrap();
    let first = s.ds().unwrap().page;
    let a = json!({"x": 0, "y": 0, "width": 40, "height": 40, "select": false});
    s.execute_as(Some("Claude"), "shape.rectangle", &a).unwrap();
    s.execute_as(Some("Claude"), "view.nextPage", &json!({})).unwrap();
    assert!(s.agent_presence.as_ref().unwrap().layers.is_empty());
    // The user goes back, then follows: the view goes to the agent's page.
    s.execute("view.prevPage", &json!({})).unwrap();
    assert_eq!(s.ds().unwrap().page, first);
    s.execute("agent.follow", &json!({"on": true})).unwrap();
    assert_eq!(s.ds().unwrap().page, other);
    assert!(s.agent_following());
}

#[test]
fn another_agent_at_work_ends_following_the_first() {
    let mut s = Session::new();
    rect(&mut s, Some("Claude"), 0);
    s.execute("agent.follow", &json!({"on": true})).unwrap();
    let at = view(&s);
    let far = rect(&mut s, Some("Gemini"), 30_000);
    assert!(!s.agent_following(), "the follow was Claude's");
    assert_eq!(view(&s), at, "the other agent's layer doesn't move the view");
    assert!(!in_view(&s, far));
}

#[test]
fn choosing_another_file_ends_following_and_a_routed_request_does_not() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let followed = s.ds().unwrap().uid;
    rect(&mut s, Some("Claude"), 0);
    s.execute("agent.follow", &json!({"on": true})).unwrap();
    // A request naming the first file runs there for a moment: no choice of tab.
    let first = s.docs[0].uid;
    let f = s.bring_forward(&json!(first)).unwrap();
    s.execute("view.get", &json!({})).unwrap();
    s.put_back(f);
    assert!(!s.agent_follow_check(web_time::Instant::now()));
    assert_eq!(s.agent_follow_doc(), Some(followed));
    // Switching tabs ends it.
    s.execute("doc.switch", &json!({"index": 0})).unwrap();
    assert!(s.agent_follow_check(web_time::Instant::now()));
    assert!(!s.agent_following());
}
