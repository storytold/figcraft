//! #3926: a save whose reply comes too late is waited for, and its own outcome returned.

use figcraft_mcp::{Backend, call_tool};
use serde_json::{Value, json};

/// An app whose `file.save` fails with `error`. `save.status` reports `ours` in turn (the last
/// repeats; `{"fails": …}` fails the status call itself) for the ticket that save carried, and how
/// another client's save ended for any other ticket; an app without `save.status` when `ours` is
/// empty.
struct LateSave {
    error: &'static str,
    ours: Vec<Value>,
    asked: usize,
    ticket: Option<String>,
}

/// The app's answer to a save it went on writing after its reply was due.
const LATE: &str = "the app is still running this request after 60 s: it will take effect when it finishes, but its reply is lost. Check the document before retrying";

impl Backend for LateSave {
    fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        match method {
            "save.status" if !self.ours.is_empty() => {
                if params["ticket"].as_str() != self.ticket.as_deref() {
                    return Ok(json!({"state": "done", "ok": true, "result": {"path": "other.figcraft"}}));
                }
                let status = self.ours[self.asked.min(self.ours.len() - 1)].clone();
                self.asked += 1;
                match status["fails"].as_str() {
                    Some(error) => Err(error.into()),
                    None => Ok(status),
                }
            }
            "engine.execute" if params["command"] == "file.save" => {
                self.ticket = params["ticket"].as_str().map(str::to_string);
                Err(self.error.into())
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

/// `save_file` against an app whose save fails with `error`: whether the tool failed, its text, and
/// how many times it asked how the save stands.
fn save_failing(error: &'static str, ours: Vec<Value>) -> (bool, String, usize) {
    let mut app = LateSave { error, ours, asked: 0, ticket: None };
    let result = call_tool(&mut app, "save_file", &json!({}));
    assert!(app.ticket.is_some(), "the save carries a ticket");
    (result.is_error, result.first_text().to_string(), app.asked)
}

fn save(ours: Vec<Value>) -> (bool, String) {
    let (failed, text, _) = save_failing(LATE, ours);
    (failed, text)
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

#[test]
fn a_status_the_app_could_not_give_at_first_is_asked_again() {
    let (failed, text) =
        save(vec![json!({"fails": "control request queue is full"}), json!({"state": "done", "ok": true, "result": {"path": "big.figcraft"}})]);
    assert!(!failed && text.contains("big.figcraft"), "{text}");
}

#[test]
fn a_settled_failure_is_returned_without_asking() {
    // The status would say the save is being written, for good: asking would wait out the deadline.
    for settled in [
        "timed out after 60 s before the app started this request (it was busy, or its window isn't drawing): it was not applied",
        "path is outside the automation roots",
    ] {
        let (failed, text, asked) = save_failing(settled, vec![json!({"state": "saving"})]);
        assert!(failed && text.contains(settled), "{text}");
        assert_eq!(asked, 0, "{settled}");
    }
}
