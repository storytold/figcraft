//! #3926: waiting for a save whose reply came too late keeps to its deadline.

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::backend::Backend;

/// An app that says the save is being written, then stalls on every question after: it answers
/// nothing until the wait it is given (or a long stall) runs out.
struct Stalls {
    asked: usize,
    waits: Vec<Duration>,
}

impl Backend for Stalls {
    fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        self.call_within(method, params, Duration::from_secs(60))
    }
    fn call_within(&mut self, _method: &str, _params: Value, wait: Duration) -> Result<Value, String> {
        self.waits.push(wait);
        self.asked += 1;
        if self.asked == 1 {
            return Ok(json!({"state": "saving"}));
        }
        std::thread::sleep(wait.min(Duration::from_secs(5)));
        Err("timed out".into())
    }
    fn has_ui(&self) -> bool {
        true
    }
    fn describe(&self) -> String {
        "stalls".into()
    }
}

#[test]
fn a_stalled_status_ends_the_wait_at_its_deadline() {
    let mut app = Stalls { asked: 0, waits: Vec::new() };
    let budget = Duration::from_millis(300);
    let since = Instant::now();
    let result = super::finished_save(&mut app, "t", "no reply".into(), Duration::from_millis(50), budget);
    assert!(since.elapsed() < Duration::from_secs(2), "returned within its budget, not after the stall: {:?}", since.elapsed());
    assert!(app.waits.iter().all(|w| *w <= budget), "no question waits past the deadline: {:?}", app.waits);
    let Err(error) = result else { panic!("a save still unknown is not a success: {result:?}") };
    assert!(error.contains("no reply") && error.contains("check the file"), "{error}");
}

/// `screenshot {sheet}` returns the document's frames as an image with the list of them (#3955).
#[test]
fn a_screenshot_sheet_is_an_image_of_every_frame() {
    let mut b = crate::Headless::new();
    for x in [0, 400] {
        b.call("engine.execute", json!({"command": "node.create", "params": {"type": "frame", "x": x, "y": 0, "width": 300, "height": 200}}))
            .unwrap();
    }
    let r = crate::call_tool(&mut b, "screenshot", &json!({"sheet": true}));
    assert_eq!(r.content[0]["type"], "image", "{}", r.first_text());
    let info: Value = serde_json::from_str(r.first_text()).unwrap();
    assert_eq!(info["pages"].as_array().map(Vec::len), Some(2), "{info}");
    assert!(info.get("data").is_none(), "the picture is not sent twice");
    assert!(crate::call_tool(&mut b, "screenshot", &json!({"sheet": 2})).is_error);
    assert!(crate::call_tool(&mut b, "screenshot", &json!({"sheet": true, "maxSize": 80})).is_error, "not silently larger");
}
