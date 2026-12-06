//! When a frame keeps its texture: an edit that leaves the frame as it was keeps it, and one that
//! changes what the frame shows, or a container it sits in, does not.

use figcraft_doc::NodeId;
use serde_json::json;

use super::actions::same_picture;

fn node(v: &serde_json::Value) -> NodeId {
    NodeId(v["id"].as_u64().unwrap())
}

#[test]
fn a_frame_draws_the_same_until_what_it_shows_changes() {
    let mut s = figcraft_engine::Session::new();
    let a = node(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 100, "height": 100})).unwrap());
    let b = node(&s.execute("frame.create", &json!({"x": 200, "y": 0, "width": 100, "height": 100})).unwrap());
    let before = s.doc().unwrap().clone();
    assert!(same_picture(&before, &before.clone(), a));
    s.execute("shape.rectangle", &json!({"x": 220, "y": 20, "width": 10, "height": 10, "parent": b.0})).unwrap();
    let after = s.doc().unwrap().clone();
    assert!(same_picture(&before, &after, a), "another frame changed");
    assert!(!same_picture(&before, &after, b), "a layer was added to it");
    s.execute("node.set", &json!({"id": a.0, "props": {"opacity": 0.5}})).unwrap();
    assert!(!same_picture(&after, s.doc().unwrap(), a), "the frame itself changed");
    // A variable mode set on the page changes what the frame shows.
    s.execute("variable.createCollection", &json!({"name": "Theme", "modes": ["Light", "Dark"]})).unwrap();
    s.execute("variable.create", &json!({"collection": "Theme", "name": "bg", "type": "color", "values": {"Light": "#FFFFFF", "Dark": "#000000"}}))
        .unwrap();
    let light = s.doc().unwrap().clone();
    let page = s.ds().unwrap().page;
    s.execute("variable.setMode", &json!({"ids": [page.0], "collection": "Theme", "mode": "Dark"})).unwrap();
    assert!(!same_picture(&light, s.doc().unwrap(), a), "the page's mode changed");
}

#[test]
fn a_section_that_turns_or_fades_changes_the_frames_in_it() {
    let mut s = figcraft_engine::Session::new();
    let section = node(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 300, "height": 300})).unwrap());
    let inside = node(&s.execute("frame.create", &json!({"x": 20, "y": 20, "width": 100, "height": 100, "parent": section.0})).unwrap());
    let other = node(&s.execute("frame.create", &json!({"x": 400, "y": 0, "width": 100, "height": 100})).unwrap());
    let before = s.doc().unwrap().clone();
    s.execute("node.set", &json!({"id": other.0, "props": {"opacity": 0.5}})).unwrap();
    assert!(same_picture(&before, s.doc().unwrap(), inside), "a frame beside it changed");
    let kept = s.doc().unwrap().clone();
    s.execute("node.set", &json!({"id": section.0, "props": {"rotation": 30}})).unwrap();
    assert!(!same_picture(&kept, s.doc().unwrap(), inside), "the section turned: the frame in it is drawn turned");
    let turned = s.doc().unwrap().clone();
    s.execute("node.set", &json!({"id": section.0, "props": {"opacity": 0.5}})).unwrap();
    assert!(!same_picture(&turned, s.doc().unwrap(), inside), "the section faded: the frame in it fades too");
}

#[test]
fn a_frame_filled_with_a_pattern_is_drawn_again_when_its_source_changes() {
    let mut s = figcraft_engine::Session::new();
    let tile = node(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 20, "height": 20})).unwrap());
    let a = node(&s.execute("frame.create", &json!({"x": 200, "y": 0, "width": 100, "height": 100})).unwrap());
    s.execute("fill.pattern", &json!({"ids": [a.0], "source": tile.0})).unwrap();
    let before = s.doc().unwrap().clone();
    s.execute("node.set", &json!({"id": tile.0, "props": {"opacity": 0.5}})).unwrap();
    assert!(!same_picture(&before, s.doc().unwrap(), a), "the pattern's source changed: the frame shows it");
}
