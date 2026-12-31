//! Layer ids in params: naming something that isn't a layer is a mistake, and says so, rather than
//! quietly meaning "none".
//!
//! `node.create`'s `parent` was `id(p, "parent").unwrap_or(page)`, so any value that isn't an id —
//! a `{"$step": n}` nothing had resolved, a name, a negative number — became "no parent" and the
//! layer landed on the page while the call reported success. The same shape sat on `image.place`
//! and `instance.create`'s parents, on `index`, and on the `ids` of every command that targets
//! layers (an entry that wasn't an id was dropped and the rest ran).

use crate::params::id_of;
use crate::{EngineError, Session};
use figcraft_doc::*;
use serde_json::{Value, json};

/// The page's children, by name (bottom first).
fn top(s: &Session) -> Vec<String> {
    let doc = s.doc().unwrap();
    let page = s.page().unwrap();
    doc.node(page).unwrap().children.iter().filter_map(|c| doc.node(*c).map(|n| n.name.clone())).collect()
}

/// The message of a failure, or `None` when the call went through.
fn failed(r: std::result::Result<Value, EngineError>) -> Option<String> {
    match r {
        Ok(_) => None,
        Err(e) => Some(e.to_string()),
    }
}

fn rect(parent: Value) -> Value {
    json!({"type": "rectangle", "name": "child", "parent": parent, "x": 0, "y": 0, "width": 10, "height": 10})
}

fn card(s: &mut Session) -> NodeId {
    let v = s.execute("node.create", &json!({"type": "frame", "name": "Card", "x": 0, "y": 0, "width": 100, "height": 100})).unwrap();
    id_of(&v["id"]).unwrap()
}

#[test]
fn a_parent_that_is_not_an_id_is_refused_rather_than_becoming_the_page() {
    let mut s = Session::new();
    let card = card(&mut s);
    for parent in [json!({"$step": 0}), json!("Card"), json!(-1), json!(true)] {
        let msg = failed(s.execute("node.create", &rect(parent.clone()))).unwrap_or_else(|| panic!("{parent} must be refused"));
        assert!(msg.contains("`parent` must be a node id"), "{parent}: {msg}");
    }
    assert_eq!(top(&s), ["Card"], "nothing landed on the page");
    let doc = s.doc().unwrap();
    assert!(doc.node(card).unwrap().children.is_empty(), "nor inside the frame");
}

/// Guessed references (#3971): the error says how a step really uses an earlier result.
#[test]
fn a_guessed_step_reference_is_told_to_use_as_and_ref() {
    let mut s = Session::new();
    let card = card(&mut s);
    for guess in ["$0", "$0.id", "$prev"] {
        for (command, params) in [
            ("node.create", rect(json!(guess))),
            ("node.set", json!({"ids": [guess], "props": {"name": "x"}})),
            ("node.set", json!({"ids": guess, "props": {"name": "x"}})),
            ("node.set", json!({"id": guess, "props": {"name": "x"}})),
            ("instance.create", json!({"component": guess})),
            // These read an id they can't parse as left out.
            ("edit.paste", json!({"parent": guess})),
            ("inspect.code", json!({"id": card, "mobile": guess})),
            ("design.audit", json!({"ids": guess})),
            ("edit.paste", json!({"targets": [guess]})),
            // Their neighbours' `id` is not a layer's, theirs is.
            ("motion.clip", json!({"id": guess, "kind": "Scale"})),
            ("library.applyStyle", json!({"library": "l", "style": "s", "id": guess})),
            ("library.bindVariable", json!({"library": "l", "variable": "v", "field": "width", "id": guess})),
            ("library.setVariableMode", json!({"library": "l", "collection": "c", "mode": "m", "id": guess})),
        ] {
            let msg = failed(s.execute(command, &params)).unwrap_or_else(|| panic!("{command} {guess} must be refused"));
            assert!(msg.contains(guess) && msg.contains(r#""as""#) && msg.contains(r#"{"$ref": "name"}"#), "{command}: {msg}");
        }
    }
    assert_eq!(top(&s), ["Card"], "a refused paste adds nothing");
    // The form suggested for a list runs.
    for (command, key) in [("node.set", "ids"), ("design.audit", "ids")] {
        let msg = failed(s.execute(command, &json!({key: "$0"}))).unwrap_or_else(|| panic!("{command} must be refused"));
        assert!(msg.contains(r#"[{"$ref": "name"}]"#), "{msg}");
        let mut params = json!({key: [{"$ref": "name"}]});
        if command == "node.set" {
            params["props"] = json!({"name": "Card"});
        }
        let steps = json!([{"command": "select.none", "as": "other"}, {"command": "node.create", "as": "name", "params": rect(json!(null))}, {"command": command, "params": params}]);
        s.execute("command.batch", &json!({"commands": steps})).unwrap();
        s.execute("edit.undo", &json!({})).unwrap();
    }
    // A named step's layer gets the clip.
    let steps = json!([{"command": "node.create", "as": "name", "params": rect(json!(null))}, {"command": "motion.clip", "params": {"id": {"$ref": "name"}, "kind": "Scale"}}]);
    let out = s.execute("command.batch", &json!({"commands": steps})).unwrap();
    let doc = s.doc().unwrap();
    let clipped: Vec<_> = doc.nodes().filter(|n| !n.motion.clips.is_empty()).map(|n| n.id.0).collect();
    assert_eq!(clipped.len(), 1, "{out}");
    s.execute("edit.undo", &json!({})).unwrap();
    // Another wrong value is not taken for a reference.
    let msg = failed(s.execute("node.create", &rect(json!("Card")))).unwrap_or_else(|| panic!("a name must be refused"));
    assert!(!msg.contains("$ref"), "{msg}");
    assert!(s.doc().unwrap().node(card).unwrap().children.is_empty());
}

/// Layer ids under other names, where a command would fall back to the selection.
#[test]
fn a_guessed_reference_under_another_name_changes_nothing() {
    let mut s = Session::new();
    let card = card(&mut s);
    s.execute("select.set", &json!({"ids": [card]})).unwrap();
    let styles = s.execute("style.list", &json!({})).unwrap();
    for (command, params) in [
        ("style.create", json!({"type": "paint", "name": "Brand", "from": "$prev"})),
        ("text.onPath", json!({"text": "$0"})),
        ("text.onPath", json!({"path": "$0"})),
        ("library.setStickers", json!({"pages": ["$0"], "stickers": true})),
    ] {
        let msg = failed(s.execute(command, &params)).unwrap_or_else(|| panic!("{command} must be refused"));
        assert!(msg.contains(r#"{"$ref": "name"}"#), "{command} {params}: {msg}");
    }
    assert_eq!(s.execute("style.list", &json!({})).unwrap(), styles);
    assert_eq!(s.selection(), [card]);
}

/// Ids inside other params, and the forms the hint suggests for them.
#[test]
fn a_guessed_reference_inside_a_param_is_told_how_to_refer() {
    let mut s = Session::new();
    let card = card(&mut s);
    let slot = |id: Value| json!([{"id": id, "fills": true, "index": 0, "range": null}]);
    let navigate = |dest: Value| json!({"type": "navigate", "dest": dest});
    let comments = s.execute("comment.list", &json!({})).unwrap();
    for (command, params) in [
        ("comment.add", json!({"x": 10, "y": 10, "text": "Hi", "anchor": "$0"})),
        ("comment.move", json!({"id": 1, "x": 10, "y": 10, "anchor": "$0"})),
        ("collab.embedCode", json!({"target": "frame", "id": "$prev"})),
        ("collab.embedCode", json!({"target": "prototype", "id": "$prev"})),
        ("proto.interaction.add", json!({"id": card, "action": navigate(json!("$0"))})),
        ("proto.interaction.add", json!({"id": card, "actions": [navigate(json!("$prev"))]})),
        ("selection.setPaint", json!({"targets": slot(json!("$0")), "paint": "#ff0000"})),
        ("object.renameFromContent", json!({"names": {"$prev": "Title"}})),
    ] {
        let msg = failed(s.execute(command, &params)).unwrap_or_else(|| panic!("{command} must be refused"));
        assert!(msg.contains(r#""$ref": "name""#), "{command} {params}: {msg}");
    }
    assert_eq!(s.execute("comment.list", &json!({})).unwrap(), comments);
    s.execute("comment.add", &json!({"x": 10, "y": 10, "text": "Hi", "anchor": true})).unwrap();

    let frame = json!({"type": "frame", "x": 200, "y": 0, "width": 100, "height": 100});
    let named = json!({"$ref": "next"});
    let steps = json!([
        {"command": "node.create", "as": "next", "params": frame},
        {"command": "proto.interaction.add", "params": {"id": card, "action": navigate(named.clone())}},
        {"command": "selection.setPaint", "params": {"targets": slot(named.clone()), "paint": "#ff0000"}},
        {"command": "object.renameFromContent", "params": {"names": [{"id": named, "name": "Title"}]}},
    ]);
    s.execute("command.batch", &json!({"commands": steps})).unwrap();
}

/// Only layer ids get the hint: a name may start with `$`, and paint targets are not bare ids.
#[test]
fn a_dollar_string_that_is_no_layer_id_is_left_to_its_command() {
    let mut s = Session::new();
    s.execute("annotation.addCategory", &json!({"name": "$Revenue"})).unwrap();
    s.execute("annotation.editCategory", &json!({"id": "$Revenue", "name": "Revenue"})).unwrap();
    let msg = failed(s.execute("selection.setPaint", &json!({"targets": "$0", "paint": "#ff0000"}))).unwrap_or_else(|| panic!("must be refused"));
    assert!(msg.contains("paint slots") && !msg.contains("$ref"), "{msg}");
}

#[test]
fn leaving_the_parent_out_or_null_still_means_the_page() {
    let mut s = Session::new();
    let card = card(&mut s);
    for parent in [None, Some(json!(null))] {
        let mut p = rect(json!(0));
        match parent {
            None => _ = p.as_object_mut().unwrap().remove("parent"),
            Some(v) => p["parent"] = v,
        }
        s.execute("node.create", &p).unwrap();
    }
    assert_eq!(top(&s), ["Card", "child", "child"]);
    let doc = s.doc().unwrap();
    assert!(doc.node(card).unwrap().children.is_empty());
}

#[test]
fn a_parent_id_that_names_nothing_is_still_reported() {
    let mut s = Session::new();
    card(&mut s);
    let msg = failed(s.execute("node.create", &rect(json!(99999)))).unwrap_or_else(|| panic!("a missing layer must fail"));
    assert!(msg.contains("no such node 99999"), "{msg}");
}

#[test]
fn an_index_that_is_not_a_whole_non_negative_number_is_refused() {
    let mut s = Session::new();
    let card = card(&mut s);
    // (A boolean is a number to `f64_of` — `true` reads as 1 — as for `x`, `width` and every
    // other number, so it is deliberately not in this list.)
    for index in [json!("last"), json!(1.5), json!(-1), json!(-0.5), json!(1e12)] {
        let mut p = rect(json!(card));
        p["index"] = index.clone();
        let msg = failed(s.execute("node.create", &p)).unwrap_or_else(|| panic!("index {index} must be refused"));
        assert!(msg.contains("`index`"), "{index}: {msg}");
    }
    let doc = s.doc().unwrap();
    assert!(doc.node(card).unwrap().children.is_empty(), "nothing was inserted");
}

#[test]
fn a_whole_index_still_inserts_where_it_says() {
    let mut s = Session::new();
    let card = card(&mut s);
    for name in ["a", "b"] {
        s.execute("node.create", &json!({"type": "rectangle", "name": name, "parent": card, "x": 0, "y": 0, "width": 10, "height": 10})).unwrap();
    }
    s.execute("node.create", &json!({"type": "rectangle", "name": "mid", "parent": card, "index": 1, "x": 0, "y": 0, "width": 10, "height": 10}))
        .unwrap();
    let doc = s.doc().unwrap();
    let names: Vec<&str> = doc.node(card).unwrap().children.iter().filter_map(|c| doc.node(*c).map(|n| n.name.as_str())).collect();
    assert_eq!(names, ["a", "mid", "b"]);
}

#[test]
fn ids_entries_that_are_not_ids_are_refused_instead_of_being_dropped() {
    let mut s = Session::new();
    let card = card(&mut s);
    // The junk used to be dropped and the rest applied, so `["nope", card]` renamed the frame.
    for ids in [json!(["nope"]), json!(["nope", card]), json!([{"$step": 0}, card]), json!([null])] {
        let msg =
            failed(s.execute("node.set", &json!({"ids": ids, "props": {"name": "renamed"}}))).unwrap_or_else(|| panic!("{ids} must be refused"));
        assert!(msg.contains("`ids`"), "{ids}: {msg}");
    }
    let doc = s.doc().unwrap();
    assert_eq!(doc.node(card).unwrap().name, "Card", "nothing was renamed");
}

#[test]
fn an_ids_that_is_not_an_array_is_refused_but_null_means_the_selection() {
    let mut s = Session::new();
    let card = card(&mut s);
    let msg =
        failed(s.execute("node.set", &json!({"ids": "nope", "props": {"name": "renamed"}}))).unwrap_or_else(|| panic!("a non-array ids must fail"));
    assert!(msg.contains("`ids` must be an array"), "{msg}");
    // An explicit null says the same as leaving it out: the selection.
    s.execute("select.set", &json!({"ids": [card]})).unwrap();
    s.execute("node.set", &json!({"ids": null, "props": {"name": "Selected"}})).unwrap();
    assert_eq!(s.doc().unwrap().node(card).unwrap().name, "Selected");
}

#[test]
fn a_single_id_that_is_not_an_id_is_refused() {
    let mut s = Session::new();
    card(&mut s);
    let msg =
        failed(s.execute("node.set", &json!({"id": {"$step": 0}, "props": {"name": "renamed"}}))).unwrap_or_else(|| panic!("a bad id must fail"));
    assert!(msg.contains("`id` must be a node id"), "{msg}");
}

#[test]
fn an_image_and_an_instance_parent_are_checked_the_same_way() {
    let mut s = Session::new();
    card(&mut s);
    let img = failed(s.execute("image.place", &json!({"data": "aGk=", "parent": {"$step": 0}})));
    assert!(img.unwrap_or_default().contains("`parent` must be a node id"), "image.place");
    let inst = failed(s.execute("instance.create", &json!({"component": 99999, "parent": {"$step": 0}})));
    assert!(inst.is_some(), "instance.create refuses both a bad component and a bad parent");
}

#[test]
fn a_huge_bad_value_is_cut_short_in_the_error() {
    let mut s = Session::new();
    card(&mut s);
    let junk = "é".repeat(10_000);
    let msg = failed(s.execute("node.set", &json!({"ids": junk, "props": {"name": "renamed"}}))).unwrap_or_else(|| panic!("must fail"));
    assert!(msg.contains("`ids` must be an array") && msg.ends_with("…)"), "{msg}");
    assert!(msg.chars().count() < 200, "{} chars", msg.chars().count());
}
