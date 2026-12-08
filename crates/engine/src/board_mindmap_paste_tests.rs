//! Several topics from one pasted list (`board.mindMapPaste`): a topic per non-empty line, nested
//! by indent, list markers dropped, added in order as children of the selected node or siblings
//! after the node being typed in, as one undo step; one line pastes as text.

use serde_json::json;

use crate::Session;
use crate::board::{MIND_MAX_PASTED, mind_outline, pasted_topics};
use crate::board_mindmap_tests::map;
use crate::board_tests::board;
use figcraft_doc::NodeId;

fn topics(text: &str) -> Vec<(usize, String)> {
    let (topics, more) = pasted_topics(text).expect("a list");
    assert!(!more, "nothing left out");
    topics
}

fn owned(v: &[(&str, usize)]) -> Vec<(String, usize)> {
    v.iter().map(|(t, d)| ((*t).to_string(), *d)).collect()
}

/// The map of `node` as (text, depth) pairs, depth first in its order.
fn shape(s: &Session, node: NodeId) -> Vec<(String, usize)> {
    mind_outline(s.doc().unwrap(), node).into_iter().map(|r| (r.text, r.depth)).collect()
}

fn flat(v: &[&str]) -> Vec<(usize, String)> {
    v.iter().map(|t| (0, (*t).to_string())).collect()
}

#[test]
fn a_flat_list_reads_a_topic_a_line_without_its_markers() {
    assert_eq!(topics("Alpha\nBeta\nGamma"), flat(&["Alpha", "Beta", "Gamma"]));
    assert_eq!(topics("- Alpha\n* Beta\n• Gamma\n"), flat(&["Alpha", "Beta", "Gamma"]), "bullets");
    assert_eq!(topics("1. Alpha\n2) Beta\n10.\tGamma"), flat(&["Alpha", "Beta", "Gamma"]), "numbers");
    assert_eq!(topics("Alpha\r\n\r\n   \r\nBeta\rGamma\n-\n"), flat(&["Alpha", "Beta", "Gamma"]), "blank lines and bare markers");
    assert_eq!(
        topics("-5 degrees\n*bold*\n2024.12 report\n1234. long"),
        flat(&["-5 degrees", "*bold*", "2024.12 report", "1234. long"]),
        "no marker"
    );
}

#[test]
fn an_indented_list_nests_under_the_line_above() {
    let want = vec![(0, "A".to_string()), (1, "A1".into()), (2, "A1a".into()), (1, "A2".into()), (0, "B".into()), (1, "B1".into())];
    assert_eq!(topics("A\n\tA1\n\t\tA1a\n\tA2\nB\n\tB1"), want, "tabs");
    assert_eq!(topics("- A\n  - A1\n    - A1a\n  - A2\n- B\n  - B1"), want, "two spaces");
    // A line further in than the one above is one level deeper, whatever its indent; one less far
    // in goes back to the line above it as far in.
    assert_eq!(topics("A\n\t\t\tdeep\n\tback\nB"), vec![(0, "A".into()), (1, "deep".into()), (1, "back".into()), (0, "B".into())]);
    // The whole list indented is still a flat list, and one space is no step.
    assert_eq!(topics("\tA\n\tB"), flat(&["A", "B"]));
    assert_eq!(topics("A\n B"), flat(&["A", "B"]));
}

#[test]
fn one_line_is_no_list() {
    for text in ["", "Alpha", "Alpha\n", "\n\n- Alpha\n\n", "   ", "-\n*\n"] {
        assert_eq!(pasted_topics(text), None, "{text:?}");
    }
}

#[test]
fn a_long_list_keeps_its_first_topics() {
    let text = (0..MIND_MAX_PASTED + 30).map(|i| format!("Topic {i}")).collect::<Vec<_>>().join("\n");
    let (topics, more) = pasted_topics(&text).unwrap();
    assert!(more);
    assert_eq!(topics.len(), MIND_MAX_PASTED);
    assert_eq!(topics.last().map(|t| t.1.as_str()), Some(format!("Topic {}", MIND_MAX_PASTED - 1).as_str()));
}

#[test]
fn a_flat_list_pasted_on_a_selected_node_becomes_its_last_children_in_one_step() {
    let mut s = board();
    let (root, [c0, ..], _) = map(&mut s);
    s.execute("select.set", &json!({"ids": [c0]})).unwrap();
    let depth = s.undo_depth().0;
    let r = s.execute("board.mindMapPaste", &json!({"text": "- One\n- Two\n- Three\n"})).unwrap();
    assert_eq!(s.undo_depth().0, depth + 1, "one undo step");
    assert_eq!(r["more"], json!(false));
    let made: Vec<NodeId> = r["ids"].as_array().unwrap().iter().map(|v| crate::params::id_of(v).unwrap()).collect();
    assert_eq!(made.len(), 3);
    assert_eq!(s.selection(), made, "the new topics are selected");
    let want = owned(&[("Topic", 0), ("Idea 1", 1), ("One", 2), ("Two", 2), ("Three", 2), ("Idea 2", 1), ("Idea 3", 1)]);
    assert_eq!(shape(&s, root), want);
    // On a node that already has children they go after them.
    s.execute("select.set", &json!({"ids": [root]})).unwrap();
    s.execute("board.mindMapPaste", &json!({"text": "Four\nFive"})).unwrap();
    let rows = shape(&s, root);
    assert_eq!(rows[rows.len() - 2..], owned(&[("Four", 1), ("Five", 1)])[..]);
    s.undo().unwrap();
    assert_eq!(shape(&s, root), want);
    s.undo().unwrap();
    assert_eq!(shape(&s, root), owned(&[("Topic", 0), ("Idea 1", 1), ("Idea 2", 1), ("Idea 3", 1)]), "one undo takes the whole paste away");
}

#[test]
fn an_indented_list_pasted_on_a_node_keeps_its_tree() {
    let mut s = board();
    let (root, [_, _, c2], _) = map(&mut s);
    s.execute("select.set", &json!({"ids": [c2]})).unwrap();
    let depth = s.undo_depth().0;
    s.execute("board.mindMapPaste", &json!({"text": "A\n\tA1\n\t\tA1a\n\tA2\nB\n  B1"})).unwrap();
    assert_eq!(s.undo_depth().0, depth + 1, "one undo step");
    let want = owned(&[("Topic", 0), ("Idea 1", 1), ("Idea 2", 1), ("Idea 3", 1), ("A", 2), ("A1", 3), ("A1a", 4), ("A2", 3), ("B", 2), ("B1", 3)]);
    assert_eq!(shape(&s, root), want);
    // In an org chart too.
    s.undo().unwrap();
    s.execute("board.mindMapLayout", &json!({"id": root, "layout": "down"})).unwrap();
    s.execute("board.mindMapPaste", &json!({"id": c2, "text": "A\n\tA1\n\t\tA1a\n\tA2\nB\n  B1"})).unwrap();
    assert_eq!(shape(&s, root), want);
}

#[test]
fn a_list_pasted_while_typing_goes_on_after_the_node() {
    let mut s = board();
    let (root, [c0, ..], _) = map(&mut s);
    crate::board::edit_text(&mut s, c0).unwrap();
    s.execute("board.mindMapPaste", &json!({"text": "One\n\tOne a\nTwo"})).unwrap();
    assert!(s.ds().unwrap().text_edit.is_none(), "the typing ends");
    let want = owned(&[("Topic", 0), ("Idea 1", 1), ("One", 1), ("One a", 2), ("Two", 1), ("Idea 2", 1), ("Idea 3", 1)]);
    assert_eq!(shape(&s, root), want);
    // In the first node, which has no siblings, it becomes its children.
    crate::board::edit_text(&mut s, root).unwrap();
    s.execute("board.mindMapPaste", &json!({"text": "Last\nVery last"})).unwrap();
    let rows = shape(&s, root);
    assert_eq!(rows[rows.len() - 2..], owned(&[("Last", 1), ("Very last", 1)])[..]);
    // Asked for, a selected node takes the list as siblings too.
    s.execute("board.mindMapPaste", &json!({"id": c0, "relation": "sibling", "text": "X\nY"})).unwrap();
    assert_eq!(shape(&s, root)[1..5], owned(&[("Idea 1", 1), ("X", 1), ("Y", 1), ("One", 1)])[..]);
}

#[test]
fn a_one_line_paste_or_a_wrong_target_adds_nothing() {
    let mut s = board();
    let (root, [c0, ..], [line, ..]) = map(&mut s);
    s.execute("select.set", &json!({"ids": [c0]})).unwrap();
    let (count, depth) = (s.doc().unwrap().ids().count(), s.undo_depth().0);
    let refused = [
        json!({"text": "Just one line"}),
        json!({"text": "\n- Just one line\n\n"}),
        json!({}),
        json!({"text": "A\nB", "relation": "parent"}),
        json!({"id": root, "text": "A\nB", "relation": "sibling"}),
        json!({"id": line, "text": "A\nB"}),
        json!({"id": 999_999, "text": "A\nB"}),
    ];
    for p in refused {
        assert!(s.execute("board.mindMapPaste", &p).is_err(), "{p}");
    }
    assert_eq!((s.doc().unwrap().ids().count(), s.undo_depth().0), (count, depth));
    // Nothing selected: nothing to paste onto.
    s.execute("select.set", &json!({"ids": []})).unwrap();
    assert!(s.execute("board.mindMapPaste", &json!({"text": "A\nB"})).is_err());
    // A one-line paste still types into the node being edited.
    crate::board::edit_text(&mut s, c0).unwrap();
    crate::textedit::insert(&mut s, " more").unwrap();
    assert!(shape(&s, root).iter().any(|(t, _)| t.ends_with(" more")));
}

#[test]
fn junk_never_panics() {
    let parts = ["\t", "\n", "\r", "  ", " ", "-", "*", "•", "1.", "99)", "a", "é", "漢", "\u{2028}"];
    let mut seed = 11u64;
    for _ in 0..2000 {
        let mut text = String::new();
        for _ in 0..(seed % 24) {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            text.push_str(parts[(seed >> 33) as usize % parts.len()]);
        }
        if let Some((topics, _)) = pasted_topics(&text) {
            assert!(topics.len() >= 2 && topics[0].0 == 0);
            assert!(topics.windows(2).all(|w| w[1].0 <= w[0].0 + 1), "{text:?}");
            assert!(topics.iter().all(|t| !t.1.trim().is_empty()));
        }
        seed = seed.wrapping_add(1);
    }
}

#[test]
fn a_list_pasted_on_a_two_sided_maps_first_node_comes_last_in_order() {
    // Both sides from three children: two on the right and one on the left; then as many on each
    // side; then fewer on the right.
    for more_left in 0..3 {
        let mut s = board();
        let (root, _, _) = map(&mut s);
        s.execute("board.mindMapLayout", &json!({"id": root, "layout": "both"})).unwrap();
        for i in 0..more_left {
            s.execute("board.mindMapAdd", &json!({"id": root, "side": "left", "text": format!("Left {i}")})).unwrap();
        }
        let before = shape(&s, root);
        s.execute("select.set", &json!({"ids": [root]})).unwrap();
        s.execute("board.mindMapPaste", &json!({"text": "A\n\tA1\nB\nC\nD"})).unwrap();
        let rows = shape(&s, root);
        assert_eq!(rows[..before.len()], before[..], "the map's own topics keep their order ({more_left} more on the left)");
        assert_eq!(rows[before.len()..], owned(&[("A", 1), ("A1", 2), ("B", 1), ("C", 1), ("D", 1)])[..], "{rows:?}");
    }
}

#[test]
fn a_line_longer_than_a_topic_holds_is_refused() {
    let mut s = board();
    let (_, [c0, _, _], _) = map(&mut s);
    let (count, depth) = (s.doc().unwrap().ids().count(), s.undo_depth().0);
    let long = "x".repeat(501);
    let err = s.execute("board.mindMapPaste", &json!({"id": c0, "text": format!("Short\n{long}")})).unwrap_err().to_string();
    assert!(err.contains("topic 2") && err.contains("500"), "{err}");
    assert_eq!((s.doc().unwrap().ids().count(), s.undo_depth().0), (count, depth), "nothing added, nothing cut short");
    // As long as a topic holds is fine.
    let r = s.execute("board.mindMapPaste", &json!({"id": c0, "text": format!("Short\n{}", "x".repeat(500))})).unwrap();
    assert_eq!(r["ids"].as_array().map(Vec::len), Some(2));
}

#[test]
fn a_list_nesting_deeper_than_a_map_is_laid_out_is_refused() {
    let mut s = board();
    let (root, [c0, _, _], _) = map(&mut s);
    let (count, depth) = (s.doc().unwrap().ids().count(), s.undo_depth().0);
    let deep = |levels: usize| (0..levels).map(|i| format!("{}T{i}", "\t".repeat(i))).collect::<Vec<_>>().join("\n");
    // Under the first node's child (depth 1), topics land at depths 2 to 65: one too many.
    let err = s.execute("board.mindMapPaste", &json!({"id": c0, "text": deep(64)})).unwrap_err().to_string();
    assert!(err.contains("too deep"), "{err}");
    assert_eq!((s.doc().unwrap().ids().count(), s.undo_depth().0), (count, depth), "nothing added");
    // As siblings of that child they land at depths 1 to 64: the deepest the layout goes.
    s.execute("board.mindMapPaste", &json!({"id": c0, "relation": "sibling", "text": deep(64)})).unwrap();
    assert_eq!(shape(&s, root).iter().map(|r| r.1).max(), Some(figcraft_doc::MIND_MAX_DEPTH));
}
