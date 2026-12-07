//! Refusals carry stable keys the UI translates by ([`EngineError::refusal`]); their text, which
//! the CLI, MCP and the control channel return, stays English.

use std::collections::BTreeSet;

use serde_json::json;

use crate::{EngineError, MESSAGES, Session};

#[test]
fn message_keys_and_texts_are_unique() {
    let keys: BTreeSet<_> = MESSAGES.iter().map(|(k, _)| *k).collect();
    let texts: BTreeSet<_> = MESSAGES.iter().map(|(_, t)| *t).collect();
    assert_eq!(keys.len(), MESSAGES.len(), "a key names one message");
    assert_eq!(texts.len(), MESSAGES.len(), "a text reads back as one key");
    assert!(MESSAGES.iter().all(|(k, t)| !k.is_empty() && !t.is_empty() && !k.contains(' ')));
}

#[test]
fn a_refusal_names_its_key_and_keeps_its_english_text() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let e = s.execute("board.sticky", &json!({"x": 0, "y": 0})).unwrap_err();
    let r = e.refusal().expect("a board command on a design file is a known refusal");
    assert_eq!((r.command, r.step, r.key, r.english), ("board.sticky", None, "board.needsBoard", crate::board::NEEDS_BOARD));
    assert_eq!(e.to_string(), format!("command `board.sticky` is not available right now: {}", crate::board::NEEDS_BOARD));
}

#[test]
fn a_refusal_in_a_batch_step_names_the_step() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let batch = json!({"commands": [
        {"command": "shape.rectangle", "params": {"x": 0, "y": 0, "width": 10, "height": 10}},
        {"command": "board.sticky", "params": {"x": 0, "y": 0}}
    ]});
    let e = s.execute("command.batch", &batch).unwrap_err();
    let r = e.refusal().expect("the step's refusal is recognised");
    assert_eq!((r.step, r.key), (Some(1), "board.needsBoard"));
    assert!(e.to_string().contains(&format!("step 1: {}", crate::board::NEEDS_BOARD)), "{e}");
}

#[test]
fn other_errors_are_no_known_refusal() {
    for e in [
        EngineError::Disabled("x.y".into(), "something else".into()),
        EngineError::Disabled("x.y".into(), "step two: something else".into()),
        EngineError::Other(crate::board::NEEDS_BOARD.into()),
        EngineError::NoDocument,
    ] {
        assert!(e.refusal().is_none(), "{e}");
    }
}
