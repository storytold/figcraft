//! #3926: a save whose reply comes too late is waited for, and its own outcome returned.

use figcraft_mcp::{Backend, call_tool};
use serde_json::{Value, json};

/// An app whose `file.save` answers late. `save.status` reports `ours` in turn (the last repeats)
/// for the ticket that save carried, and how another client's save ended for any other ticket; an
/// app without `save.status` when `ours` is empty.
struct LateSave {
    ours: Vec<Value>,
    asked: usize,
    ticket: Option<String>,
}

const LATE: &str = "timeout: no reply in 60s";

impl Backend for LateSave {
    fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        match method {
            "save.status" if !self.ours.is_empty() => {
                if params["ticket"].as_str() != self.ticket.as_deref() {
                    return Ok(json!({"state": "done", "ok": true, "result": {"path": "other.figcraft"}}));
                }
                let status = self.ours[self.asked.min(self.ours.len() - 1)].clone();
                self.asked += 1;
                Ok(status)
            }
            "engine.execute" if params["command"] == "file.save" => {
                self.ticket = params["ticket"].as_str().map(str::to_string);
                Err(LATE.into())
            }
            other => Err(format!("unknown method `{other}`")),
        }
    }
    fn has_ui(&self) -> bool {
        true
    }
    fn describe(&self) -> String {
        "late save".into()
    }
}

fn save(ours: Vec<Value>) -> (bool, String) {
    let mut app = LateSave { ours, asked: 0, ticket: None };
    let result = call_tool(&mut app, "save_file", &json!({}));
    assert!(app.ticket.is_some(), "the save carries a ticket");
    (result.is_error, result.first_text().to_string())
}

#[test]
fn a_save_still_being_written_is_waited_for() {
    let (failed, text) =
        save(vec![json!({"state": "saving"}), json!({"state": "done", "ok": true, "result": {"path": "big.figcraft", "bytes": 300}})]);
    assert!(!failed, "{text}");
    assert!(text.contains("big.figcraft"), "its own outcome, not another client's save: {text}");
}

#[test]
fn a_save_that_failed_while_being_written_says_why() {
    let (failed, text) = save(vec![json!({"state": "saving"}), json!({"state": "done", "ok": false, "error": "disk full"})]);
    assert!(failed && text.contains("disk full"), "{text}");
}

#[test]
fn a_save_that_never_started_keeps_its_own_error() {
    // Another client's save finished meanwhile; this one expired in the queue.
    let (failed, text) = save(vec![json!({"state": "unknown"})]);
    assert!(failed && text.contains(LATE) && !text.contains("other.figcraft"), "{text}");
    let (failed, text) = save(Vec::new());
    assert!(failed && text.contains(LATE), "an app that can't say: {text}");
}
