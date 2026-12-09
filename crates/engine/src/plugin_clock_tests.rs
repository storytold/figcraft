//! From plugin API 7 a run's input carries the time and the user's UTC offset, which the sandbox
//! has no clock to read (#2529); a plugin written for an older API gets the input it always got.

use chrono::TimeZone as _;
use serde_json::{Value, json};

use crate::Session;
use crate::components::tests::ex;
use crate::plugins_tests::{install, manifest};

/// A plugin that hands its input back as its output.
fn echo() -> Vec<u8> {
    wat::parse_str(
        r#"(module
          (import "figcraft" "reply_read" (func $reply_read (param i32 i32) (result i32)))
          (import "figcraft" "set_output" (func $set_output (param i32 i32)))
          (memory (export "memory") 1)
          (func (export "figcraft_run") (param $n i32) (result i32)
            (call $set_output (i32.const 0) (call $reply_read (i32.const 0) (local.get $n)))
            (i32.const 0)))"#,
    )
    .unwrap()
}

fn input_for(api: u32) -> Value {
    let mut s = Session::new();
    let mut m = manifest("org.test.clock", "read", &[]);
    m["api"] = json!(api);
    install(&mut s, m, &echo());
    ex(&mut s, "plugin.run", json!({"id": "org.test.clock"}))["output"].clone()
}

#[test]
fn an_api_7_run_gets_the_time_and_the_users_utc_offset() {
    let before = chrono::Utc::now().timestamp_millis();
    let input = input_for(7);
    let after = chrono::Utc::now().timestamp_millis();
    let now = input["nowMs"].as_i64().expect("nowMs");
    assert!((before..=after).contains(&now), "the time of the run");
    // The offset at that time, so a zone change during the test can't fail it.
    let then = chrono::Local.timestamp_millis_opt(now).single().expect("a local time");
    assert_eq!(input["utcOffsetMin"].as_i64(), Some(i64::from(then.offset().local_minus_utc() / 60)));
}

#[test]
fn an_older_plugin_gets_no_clock() {
    let input = input_for(6);
    assert!(input.get("nowMs").is_none() && input.get("utcOffsetMin").is_none(), "{input}");
}
