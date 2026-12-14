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

#[test]
fn pasting_a_whole_mention_keeps_it_one_and_a_part_of_one_is_plain_text() {
    let mut s = board();
    let (_, from) = sticky(&mut s, "");
    s.execute("board.mention", &json!({"id": from, "name": "Ada"})).unwrap();
    let copy = |s: &mut Session, a: usize, b: usize| {
        textedit::begin(s, from, Some(a), false).unwrap();
        textedit::set_caret(s, b, true).unwrap();
        let rich = textedit::selected_rich_text(s).unwrap();
        textedit::end(s).unwrap();
        rich
    };
    let paste = |s: &mut Session, rich: &textedit::RichText| {
        let (_, t) = sticky(s, "");
        textedit::begin(s, t, Some(0), false).unwrap();
        textedit::insert_rich(s, rich).unwrap();
        textedit::insert(s, "!").unwrap();
        textedit::end(s).unwrap();
        t
    };
    // The whole mention, alone in an empty sticky: still a mention, and what is typed after it isn't.
    let whole = copy(&mut s, 0, 4);
    let t = paste(&mut s, &whole);
    let td = text(&s, t);
    assert_eq!((td.characters.as_str(), td.mentions()), ("@Ada!", vec![(0..4, "Ada")]));
    assert_eq!(td.style_at(4), &td.style, "the ! is plain");
    assert!(td.style.mention.is_none(), "the mention is a run, not the text's own style");
    // A part of it is plain text.
    let part = copy(&mut s, 0, 3);
    let t = paste(&mut s, &part);
    let td = text(&s, t);
    assert_eq!((td.characters.as_str(), td.mentions().len()), ("@Ad!", 0));
    assert!(td.style_at(0).weight() == td.style.weight(), "with no mention's look");
}

#[test]
fn two_mentions_of_one_name_side_by_side_stay_two() {
    let mut s = board();
    let (note, t) = sticky(&mut s, "");
    s.execute("board.mention", &json!({"id": note, "name": "Ada"})).unwrap();
    s.execute("board.mention", &json!({"id": note, "name": "Ada"})).unwrap();
    textedit::begin(&mut s, t, Some(5), false).unwrap();
    textedit::key(&mut s, "Backspace", false, false, false).unwrap();
    let td = text(&s, t);
    assert_eq!((td.characters.as_str(), td.mentions()), ("@Ada@Ada", vec![(0..4, "Ada"), (4..8, "Ada")]));
}

#[test]
fn a_mention_edited_away_keeps_the_rest_of_its_formatting() {
    let mut td = TextData::new("@Ada");
    let plain = td.style.clone();
    td.mark_mention(0, 4, "Ada", |st| {
        st.fills = Some(vec![figcraft_color::Paint::solid(figcraft_color::Color::BLACK)]);
        st.set_font_style("Bold");
    });
    td.restyle(1, 3, |st| st.font_size = 40.0);
    td.replace_range(2, 3, "x");
    assert_eq!((td.characters.as_str(), td.mentions().len()), ("@Axa", 0));
    let (a, b) = (td.style_at(0), td.style_at(1));
    assert_eq!((&a.fills, &a.font_style, a.font_size), (&plain.fills, &plain.font_style, plain.font_size), "the look went");
    assert_eq!((&b.fills, &b.font_style, b.font_size), (&plain.fills, &plain.font_style, 40.0), "the size set on part of it stays");
}

#[test]
fn italic_set_on_part_of_a_mention_stays_when_it_is_edited_away() {
    let mut s = board();
    let (note, t) = sticky(&mut s, "");
    s.execute("board.mention", &json!({"id": note, "name": "Ada"})).unwrap();
    textedit::begin(&mut s, t, Some(1), false).unwrap();
    textedit::set_caret(&mut s, 3, true).unwrap();
    s.execute("text.italic", &json!({})).unwrap();
    assert!(text(&s, t).style_at(1).italic());
    textedit::set_caret(&mut s, 3, false).unwrap();
    textedit::key(&mut s, "Backspace", false, false, false).unwrap();
    let td = text(&s, t);
    assert_eq!((td.characters.as_str(), td.mentions().len()), ("@Aa", 0));
    assert!(!td.style_at(0).italic(), "the @ wasn't made italic");
    assert!(td.style_at(1).italic(), "the italic set on part of the mention stays");
}

#[test]
fn a_layer_fill_set_after_a_mention_stays_when_it_is_edited_away() {
    let mut s = board();
    let (note, t) = sticky(&mut s, "");
    s.execute("board.mention", &json!({"id": note, "name": "Ada"})).unwrap();
    let red = Some(vec![figcraft_color::Paint::solid(figcraft_color::Color::from_rgb8_const(255, 0, 0))]);
    s.doc_mut().unwrap().get_mut(t).unwrap().kind.text_mut().unwrap().restyle(1, 3, |st| st.fills = red.clone());
    s.execute("fill.add", &json!({"ids": [t], "color": "#00FF00", "replace": true})).unwrap();
    textedit::begin(&mut s, t, Some(3), false).unwrap();
    textedit::key(&mut s, "Backspace", false, false, false).unwrap();
    let td = text(&s, t);
    assert_eq!((td.characters.as_str(), td.mentions().len()), ("@Aa", 0));
    assert_ne!(td.style_at(1).fills, red, "the red the layer fill replaced doesn't come back");
}

#[test]
fn a_linked_text_style_changed_under_a_mention_shows_when_it_is_edited_away() {
    let mut td = TextData::new("@Ada and");
    let old = td.style.as_text_style();
    td.restyle(0, 8, |st| st.style_id = Some("S".into()));
    td.mark_mention(0, 4, "Ada", |st| st.set_font_style("Bold"));
    let mut new = old.clone();
    new.set_font_style("Italic");
    td.update_text_style("S", Some(&old), &new);
    assert!(td.style_at(6).italic(), "the text beside it follows the style");
    td.replace_range(2, 3, "x");
    assert_eq!(td.mentions().len(), 0);
    assert!(td.style_at(1).italic(), "the edited-away mention follows the style too");
}

#[test]
fn replacing_a_mentions_at_after_formatted_text_leaves_no_mention() {
    let mut td = TextData::new("Hi @Ada");
    td.restyle(0, 3, |st| st.font_size = 30.0);
    td.mark_mention(3, 7, "Ada", |st| st.set_font_style("Bold"));
    // The `@` alone replaced: the run before it grows over what is typed in its place.
    td.replace_range(3, 4, "x");
    assert_eq!((td.characters.as_str(), td.mentions().len()), ("Hi xAda", 0));
    assert!(td.runs.iter().all(|r| r.style.mention.is_none()) && td.style.mention.is_none(), "{:?}", td.runs);
}

#[test]
fn a_widgets_field_takes_no_mention_and_names_it_cant_take_arent_offered() {
    let (mut s, w) = crate::board_widgets_tests::board_with_note();
    let field = node(&s, w).children[0];
    // Named outright, and while it is being typed in.
    assert!(s.execute("board.mention", &json!({"id": field, "name": "Ada"})).is_err());
    textedit::begin(&mut s, field, Some(0), false).unwrap();
    textedit::insert(&mut s, "@").unwrap();
    assert!(s.execute("board.mention", &json!({"name": "Ada"})).is_err());
    assert_eq!(text(&s, field).mentions().len(), 0);
    textedit::end(&mut s).unwrap();

    // A comment author's name longer than a mention takes, or with a control char, isn't offered.
    let long = "L".repeat(81);
    for author in [long.as_str(), "Tab\tName", "Bo"] {
        s.execute("comment.add", &json!({"x": 0, "y": -300, "text": "Hi", "author": author})).unwrap();
    }
    let people = s.execute("board.people", &json!({})).unwrap()["people"].clone();
    assert_eq!(people, json!(["Bo"]));
}

#[test]
fn the_mention_command_right_after_a_mention_leaves_it_and_adds_another() {
    let mut s = board();
    let (_, t) = sticky(&mut s, "");
    textedit::begin(&mut s, t, Some(0), false).unwrap();
    s.execute("board.mention", &json!({"name": "Ada"})).unwrap();
    textedit::set_caret(&mut s, 4, false).unwrap();
    s.execute("board.mention", &json!({"name": "Bo"})).unwrap();
    let td = text(&s, t);
    assert_eq!(names(&td), ["Ada", "Bo"], "the first mention was not taken for an @ being typed");
    assert!(td.characters.starts_with("@Ada"));
}

#[test]
fn a_connectors_label_being_typed_in_takes_the_mention_and_a_lone_at_stays() {
    let mut s = board();
    let a = id(&s.execute("board.shape", &json!({"shape": "rectangle", "x": 0, "y": 0})).unwrap(), "id");
    let b = id(&s.execute("board.shape", &json!({"shape": "rectangle", "x": 400, "y": 0})).unwrap(), "id");
    let c = id(&s.execute("board.connector", &json!({"from": a, "to": b, "label": "for "})).unwrap(), "id");
    let label = crate::board::label_of(s.doc().unwrap(), c).and_then(|l| text_of(s.doc().unwrap(), l)).unwrap();
    textedit::begin(&mut s, label, Some(4), false).unwrap();
    textedit::insert(&mut s, "@an").unwrap();
    s.execute("board.mention", &json!({"id": c, "name": "Ann"})).unwrap();
    textedit::end(&mut s).unwrap();
    assert_eq!(text(&s, label).characters, "for @Ann ", "in place of the @ typed, not at the end");

    let (note, t) = sticky(&mut s, "@");
    s.execute("board.mention", &json!({"id": note, "name": "Bo"})).unwrap();
    assert_eq!(text(&s, t).characters, "@ @Bo", "the @ the sticky held stays");
}
