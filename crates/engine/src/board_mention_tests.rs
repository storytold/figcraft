//! @mentions in board text (gap 24): `board.mention` while typing after an `@` or on an object,
//! the mention as a styled run that saves, undoes and syncs, typing beside one or inside one,
//! `board.mentions` listing them and `board.people` offering the names.

use figcraft_doc::{NodeId, NodeKind, TextData};
use serde_json::{Value, json};

use crate::board::text_of;
use crate::board_tests::{board, id, node};
use crate::collab_live_tests::Room;
use crate::{EngineError, Session, textedit};

fn text(s: &Session, t: NodeId) -> TextData {
    match node(s, t).kind {
        NodeKind::Text(td) => (*td).clone(),
        other => panic!("not text: {other:?}"),
    }
}

fn names(td: &TextData) -> Vec<String> {
    td.mentions().into_iter().map(|(_, n)| n.to_string()).collect()
}

/// A sticky saying `note`, and its text layer.
fn sticky(s: &mut Session, note: &str) -> (NodeId, NodeId) {
    let out = s.execute("board.sticky", &json!({"x": 0, "y": 0, "text": note})).unwrap();
    (id(&out, "id"), id(&out, "text"))
}

fn listed(s: &mut Session, p: Value) -> Vec<Value> {
    s.execute("board.mentions", &p).unwrap()["mentions"].as_array().unwrap().clone()
}

#[test]
fn a_mention_typed_in_a_sticky_saves_undoes_syncs_and_is_listed() {
    let mut s = board();
    let (note, t) = sticky(&mut s, "Ask ");
    textedit::begin(&mut s, t, Some(4), false).unwrap();
    textedit::insert(&mut s, "@ad").unwrap();
    let out = s.execute("board.mention", &json!({"name": "Ada Lovelace"})).unwrap();
    assert_eq!((id(&out, "id"), id(&out, "text")), (note, t));
    let caret = s.ds().unwrap().text_edit.as_ref().unwrap().caret;
    textedit::end(&mut s).unwrap();

    let td = text(&s, t);
    assert_eq!(td.characters, "Ask @Ada Lovelace ", "the @query became the name, a space after it");
    assert_eq!(caret, td.char_count(), "typing goes on after the space");
    let [(r, name)] = <[_; 1]>::try_from(td.mentions()).unwrap();
    assert_eq!((r, name), (4..17, "Ada Lovelace"));
    let (plain, mention) = (td.style_at(0), td.style_at(4));
    assert_ne!(mention.fills, plain.fills, "a mention shows in a colour of its own");
    assert!(mention.weight() > plain.weight(), "and bolder than the text around it");
    assert_eq!(td.style_at(17), plain, "the space after it is plain");

    let l = listed(&mut s, json!({}));
    assert_eq!(l, vec![json!({"id": note, "text": t, "page": s.ds().unwrap().page, "name": "Ada Lovelace", "start": 4, "end": 17})]);

    // Saved and read back.
    let saved = figcraft_format::to_json(s.doc().unwrap()).unwrap().to_string();
    let (back, _) = figcraft_format::from_json(&saved).unwrap();
    assert_eq!(back.node(t).and_then(|n| n.kind.text()).map(names), Some(vec!["Ada Lovelace".to_string()]));

    // The edit with its mention is one undo step.
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!((text(&s, t).characters.as_str(), names(&text(&s, t)).len()), ("Ask ", 0));

    // In a live session the other person's copy has the mention, and lists it.
    let mut room = Room::new(s.doc().unwrap().clone(), 2, 5);
    room.s(0).execute("board.mention", &json!({"id": note, "name": "@Grace"})).unwrap();
    room.settle();
    room.check();
    let theirs = room.s(1).doc().unwrap().node(t).and_then(|n| n.kind.text()).cloned().unwrap();
    assert_eq!((theirs.characters.as_str(), names(&theirs)), ("Ask @Grace", vec!["Grace".to_string()]));
    let l = listed(room.s(1), json!({"page": "all"}));
    assert_eq!((l.len(), &l[0]["name"], &l[0]["id"]), (1, &json!("Grace"), &json!(note)));
}

#[test]
fn typing_beside_a_mention_stays_plain_and_editing_inside_one_makes_it_plain_text() {
    let mut s = board();
    let (note, t) = sticky(&mut s, "");
    s.execute("board.mention", &json!({"id": note, "name": "Bo"})).unwrap();
    assert_eq!(text(&s, t).characters, "@Bo");
    let plain = text(&s, t).style.clone();

    // Before it and right after it, what is typed isn't part of it.
    textedit::begin(&mut s, t, Some(3), false).unwrap();
    textedit::insert(&mut s, "!").unwrap();
    textedit::set_caret(&mut s, 0, false).unwrap();
    textedit::insert(&mut s, "Hi ").unwrap();
    let td = text(&s, t);
    assert_eq!((td.characters.as_str(), td.mentions()), ("Hi @Bo!", vec![(3..6, "Bo")]));
    assert_eq!((td.style_at(0), td.style_at(6)), (&plain, &plain));

    // A letter typed inside, or one deleted from it, and it is plain text again.
    textedit::set_caret(&mut s, 5, false).unwrap();
    textedit::insert(&mut s, "b").unwrap();
    let td = text(&s, t);
    assert_eq!((td.characters.as_str(), td.mentions().len(), td.runs.len()), ("Hi @Bbo!", 0, 0));
    textedit::end(&mut s).unwrap();

    s.execute("board.mention", &json!({"id": note, "name": "Cy"})).unwrap();
    let end = text(&s, t).char_count();
    textedit::begin(&mut s, t, Some(end), false).unwrap();
    textedit::key(&mut s, "Backspace", false, false, false).unwrap();
    assert_eq!(text(&s, t).mentions().len(), 0);
}

#[test]
fn connectors_labels_shapes_and_text_take_mentions_code_blocks_do_not() {
    let mut s = board();
    let a = id(&s.execute("board.shape", &json!({"shape": "rectangle", "x": 0, "y": 0, "text": "Owner"})).unwrap(), "id");
    let b = id(&s.execute("board.shape", &json!({"shape": "ellipse", "x": 400, "y": 0})).unwrap(), "id");
    let c = id(&s.execute("board.connector", &json!({"from": a, "to": b})).unwrap(), "id");
    // A connector without a label gets one holding the mention.
    s.execute("board.mention", &json!({"id": c, "name": "Ann"})).unwrap();
    s.execute("board.mention", &json!({"id": a, "name": "Ben"})).unwrap();
    let words = id(&s.execute("text.create", &json!({"x": 0, "y": 300, "text": "cc"})).unwrap(), "id");
    s.execute("board.mention", &json!({"id": words, "name": "Cat"})).unwrap();
    let shape_text = text_of(s.doc().unwrap(), a).unwrap();
    assert_eq!(text(&s, shape_text).characters, "Owner @Ben");
    let mut got: Vec<(Value, Value)> = listed(&mut s, json!({})).into_iter().map(|m| (m["id"].clone(), m["name"].clone())).collect();
    got.sort_by_key(|(_, n)| n.to_string());
    assert_eq!(got, vec![(json!(c), json!("Ann")), (json!(a), json!("Ben")), (json!(words), json!("Cat"))]);

    let block = id(&s.execute("board.codeBlock", &json!({"x": 0, "y": 600})).unwrap(), "id");
    assert!(s.execute("board.mention", &json!({"id": block, "name": "Dee"})).is_err(), "code is typed as it is");
    for bad in
        [json!({"name": ""}), json!({"name": "@ "}), json!({"name": "a\nb", "id": a}), json!({"name": "x".repeat(81), "id": a}), json!({"id": a})]
    {
        assert!(s.execute("board.mention", &bad).is_err(), "{bad}");
    }
    assert!(s.execute("board.mentions", &json!({"page": 12345})).is_err());

    // Not on design files.
    let mut d = Session::new();
    for (cmd, p) in [("board.mention", json!({"name": "Ann"})), ("board.mentions", json!({})), ("board.people", json!({}))] {
        assert!(matches!(d.execute(cmd, &p), Err(EngineError::Disabled(..))), "{cmd}");
    }
}

#[test]
fn the_people_offered_are_those_in_comments_and_the_names_already_mentioned() {
    let mut s = board();
    s.execute("comment.add", &json!({"x": 0, "y": 0, "text": "Hi @Zed", "author": "Ada"})).unwrap();
    let (note, _) = sticky(&mut s, "");
    s.execute("board.mention", &json!({"id": note, "name": "Bo"})).unwrap();
    s.execute("board.mention", &json!({"id": note, "name": "ADA"})).unwrap();
    let people = s.execute("board.people", &json!({})).unwrap();
    let names: Vec<&str> = people["people"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    for who in ["Ada", "Zed", "Bo"] {
        assert!(names.contains(&who), "{who} in {names:?}");
    }
    assert!(!names.contains(&"ADA"), "once each in any case: {names:?}");
}
