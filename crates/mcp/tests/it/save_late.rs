//! #3926: a save whose reply comes too late is waited for, and its outcome returned.

use figcraft_mcp::{Backend, call_tool};
use serde_json::{Value, json};

/// An app whose `file.save` answers late: `save.status` reports `statuses` in turn (the last
/// repeats), or nothing when there are none (an app without it).
struct LateSave {
    statuses: Vec<Value>,
    asked: usize,
}

const LATE: &str = "timeout: no reply in 60s";

impl Backend for LateSave {
    fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        match method {
            "save.status" if !self.statuses.is_empty() => {
                let status = self.statuses[self.asked.min(self.statuses.len() - 1)].clone();
                self.asked += 1;
                Ok(status)
            }
            "engine.execute" if params["command"] == "file.save" => Err(LATE.into()),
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

fn status(started: u64, finished: u64, last: Value) -> Value {
    json!({"saving": started > finished, "started": started, "finished": finished, "last": last})
}

fn save(statuses: Vec<Value>) -> (bool, String) {
    let result = call_tool(&mut LateSave { statuses, asked: 0 }, "save_file", &json!({}));
    (result.is_error, result.first_text().to_string())
}

#[test]
fn a_save_still_being_written_is_waited_for() {
    let earlier = json!({"ok": true, "result": {"path": "earlier.figcraft"}});
    let (failed, text) = save(vec![
        status(4, 4, earlier.clone()),
        status(5, 4, earlier),
        status(5, 5, json!({"ok": true, "result": {"path": "big.figcraft", "bytes": 300}})),
    ]);
    assert!(!failed, "{text}");
    assert!(text.contains("big.figcraft"), "its own outcome, not the earlier save's: {text}");
}

#[test]
fn a_save_that_failed_while_being_written_says_why() {
    let (failed, text) = save(vec![status(0, 0, Value::Null), status(1, 1, json!({"ok": false, "error": "disk full"}))]);
    assert!(failed && text.contains("disk full"), "{text}");
}

#[test]
fn a_save_that_never_started_keeps_its_own_error() {
    let (failed, text) = save(vec![status(2, 2, Value::Null)]);
    assert!(failed && text.contains(LATE), "{text}");
    let (failed, text) = save(Vec::new());
    assert!(failed && text.contains(LATE), "an app that can't say: {text}");
}
