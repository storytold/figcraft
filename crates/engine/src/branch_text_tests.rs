//! Branch review and merge of a text layer changed on both sides, through the branch commands:
//! only the styled run both sides edited is a conflict, resolved by its key.

use figcraft_doc::{Document, NodeId, NodeKind, TextData};
use serde_json::{Value, json};

use crate::Session;

fn ok(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"))
}

fn text(s: &Session, id: NodeId) -> TextData {
    let NodeKind::Text(t) = &s.doc().unwrap().node(id).unwrap().kind else { panic!("not text") };
    (**t).clone()
}

/// The size of char `i` of text `id`.
fn size(s: &Session, id: NodeId, i: usize) -> f64 {
    text(s, id).style_at(i).font_size
}

#[test]
fn only_the_run_both_sides_restyled_conflicts() {
    for (pick, middle) in [("branch", 30.0), ("main", 50.0)] {
        // "Hello brave world" with "brave" larger: three runs.
        let mut s = Session::with_document(Document::new("Text"));
        let t = ok(&mut s, "text.create", json!({"text": "Hello brave world", "x": 0, "y": 0, "props": {"fontSize": 12}}));
        let t = NodeId(t["id"].as_u64().unwrap());
        ok(&mut s, "text.style", json!({"id": t, "start": 6, "end": 11, "fontSize": 40}));
        let id = ok(&mut s, "branch.create", json!({"name": "Sizes"}))["id"].as_str().unwrap().to_string();
        // The branch resizes the first and middle runs, main the middle and last.
        ok(&mut s, "text.style", json!({"id": t, "start": 0, "end": 5, "fontSize": 20}));
        ok(&mut s, "text.style", json!({"id": t, "start": 6, "end": 11, "fontSize": 30}));
        ok(&mut s, "doc.switch", json!({"index": 0}));
        ok(&mut s, "text.style", json!({"id": t, "start": 6, "end": 11, "fontSize": 50}));
        ok(&mut s, "text.style", json!({"id": t, "start": 12, "end": 17, "fontSize": 60}));
        let review = ok(&mut s, "branch.review", json!({"id": id}));
        let conflicts = review["conflicts"].as_array().unwrap();
        let key = format!("{t}/kind.run_2");
        assert_eq!(conflicts.len(), 1, "{review}");
        assert_eq!(conflicts[0]["key"], key.as_str());
        assert_eq!((&conflicts[0]["property"], &conflicts[0]["branch"]), (&json!("text run 2"), &json!("restyled")));
        let err = s.execute("branch.merge", &json!({"id": id})).unwrap_err().to_string();
        assert!(err.contains(&key), "{err}");
        ok(&mut s, "branch.merge", json!({"id": id, "resolutions": {&key: pick}}));
        assert_eq!(text(&s, t).characters, "Hello brave world");
        assert_eq!([size(&s, t, 0), size(&s, t, 7), size(&s, t, 13)], [20.0, middle, 60.0], "{pick} wins the middle run");
    }
}
