//! AOD twin: duplicates the selected active dial frame (the host puts the
//! copy next to the original), deletes the copies of every immediate layer
//! not named `time_*` or `date_*`, and renames the copy `S*_ACTIVE` ->
//! `S*_AOD` (appending `_AOD` when the name has no `_ACTIVE` suffix) — as
//! one undo step, because the host wraps the whole run and rolls it back
//! on any failure. Kept layers arrive copies unchanged: greying them down
//! for the always-on display is the designer's next step in the canvas.
//!
//! Only immediate children are classified: a kept-prefixed group keeps its
//! whole subtree, any other child (group or leaf) is deleted with its
//! subtree in the copy. See the README for the naming rule.

use figcraft_plugin_sdk::{Input, Result, Value, call, entry, json, notify};

/// Layer name prefixes the twin keeps (the dial's always-shown time/date).
const KEEP_PREFIXES: [&str; 2] = ["time_", "date_"];

/// Whether a layer named `name` survives into the twin.
fn is_kept(name: &str) -> bool {
    KEEP_PREFIXES.iter().any(|p| name.starts_with(p))
}

/// The twin's frame name for an active frame called `name`: `_ACTIVE` swaps
/// to `_AOD`, anything else gains `_AOD`. `None` when already an AOD name
/// or empty — twinning a twin (or nothing) is refused, not stacked.
fn twin_name(name: &str) -> Option<String> {
    if name.is_empty() || name.ends_with("_AOD") {
        return None;
    }
    match name.strip_suffix("_ACTIVE") {
        Some(base) if !base.is_empty() => Some(format!("{base}_AOD")),
        _ => Some(format!("{name}_AOD")),
    }
}

/// One immediate child of the selected frame, as the plan needs it.
struct Child {
    id: u64,
    keep: bool,
}

/// What the run will do, read from the selected frame before anything is
/// duplicated.
struct Plan {
    frame_id: u64,
    twin: String,
    children: Vec<Child>,
}

fn plan_from(frame: &Value) -> Result<Plan> {
    let ty = frame["type"].as_str().unwrap_or_default();
    if ty != "FRAME" {
        return Err("select the active dial frame first".into());
    }
    let frame_id = frame["id"].as_u64().ok_or("the selected frame has no id")?;
    let name = frame["name"].as_str().unwrap_or_default().to_string();
    let twin = twin_name(&name).ok_or("the selected frame is already an AOD twin (or unnamed)")?;
    let mut children = Vec::new();
    if let Some(kids) = frame["children"].as_array() {
        for kid in kids {
            let Some(id) = kid["id"].as_u64() else {
                return Err("a layer of the selected frame has no id".into());
            };
            children.push(Child { id, keep: is_kept(kid["name"].as_str().unwrap_or_default()) });
        }
    }
    Ok(Plan { frame_id, twin, children })
}

/// The copy of `orig` in a duplicate `map` (JSON object keys are strings).
fn mapped(map: &Value, orig: u64) -> Option<u64> {
    map.get(orig.to_string())?.as_u64()
}

/// The whole run against any host callable (the SDK `call` in production, a
/// recording fake in tests): duplicate, verify the copy by rereading it,
/// delete the non-kept copies, rename the copy. Any error propagates and
/// the host rolls the run back as one undo step.
fn execute<F: FnMut(&str, &Value) -> Result<Value>>(host: &mut F, frame: &Value) -> Result<Value> {
    let plan = plan_from(frame)?;
    let dup = host("edit.duplicate", &json!({"ids": [plan.frame_id], "map": true}))?;
    let map = dup.get("map").ok_or("duplicate returned no id map")?;
    let copy_id = mapped(map, plan.frame_id)
        .or_else(|| dup["ids"].as_array().and_then(|ids| ids.first()).and_then(Value::as_u64))
        .ok_or("duplicate returned no copy id")?;
    // Every planned child must have a copy before anything is deleted.
    let mut expected: Vec<u64> = Vec::new();
    let mut delete: Vec<u64> = Vec::new();
    for child in &plan.children {
        let copy = mapped(map, child.id).ok_or("duplicate map is missing a layer of the frame")?;
        expected.push(copy);
        if !child.keep {
            delete.push(copy);
        }
    }
    // Verify the copy is the frame the duplicate made (its children are
    // exactly the mapped copies) before mutating it.
    let copy_node = host("node.get", &json!({"id": copy_id, "fields": ["id", "name", "type", "guid"]}))?;
    let mut actual: Vec<u64> =
        copy_node["children"].as_array().map(|kids| kids.iter().filter_map(|k| k["id"].as_u64()).collect()).unwrap_or_default();
    let mut want = expected.clone();
    actual.sort_unstable();
    want.sort_unstable();
    if actual != want {
        return Err("the duplicated frame did not come back as expected — refusing to change it".into());
    }
    let kept = plan.children.iter().filter(|c| c.keep).count();
    let removed = delete.len();
    if !delete.is_empty() {
        host("edit.delete", &json!({"ids": delete}))?;
    }
    host("object.rename", &json!({"ids": [copy_id], "name": plan.twin}))?;
    Ok(json!({"twin": copy_id, "kept": kept, "removed": removed}))
}

fn run(input: Input) -> Result<Value> {
    let Some(&id) = input.selection.first() else {
        return Err("Select the active dial frame first".into());
    };
    // The plan needs the frame's immediate children with names and tokens:
    // depth 1 (the default) lists them carrying just these fields.
    let frame = call("node.get", &json!({"id": id, "fields": ["id", "name", "type", "guid"]}))?;
    let out = execute(&mut |c, p| call(c, p), &frame)?;
    notify(&format!("Made AOD twin ({} kept, {} removed)", out["kept"].as_u64().unwrap_or(0), out["removed"].as_u64().unwrap_or(0)));
    Ok(out)
}

entry!(run);

#[cfg(test)]
mod tests {
    use super::*;
    use figcraft_plugin_sdk::json;

    /// The active frame as `node.get` reports it: `bg_`/`comp_`/`label_`
    /// layers go, `time_`/`date_` stay.
    fn frame_node() -> Value {
        json!({
            "id": 9, "name": "S01_ACTIVE", "type": "FRAME", "guid": "g-frame",
            "children": [
                {"id": 10, "name": "bg_dial", "guid": "g-bg"},
                {"id": 11, "name": "time_h", "guid": "g-time"},
                {"id": 12, "name": "date_d", "guid": "g-date"},
                {"id": 13, "name": "comp_grp", "guid": "g-comp"},
            ]
        })
    }

    /// The copy frame: id 99 with children 100..=103 (the map's values).
    fn copy_node() -> Value {
        json!({
            "id": 99, "name": "S01_ACTIVE copy", "type": "FRAME", "guid": "g-copy",
            "children": [
                {"id": 100, "name": "bg_dial", "guid": "g-copy-bg"},
                {"id": 101, "name": "time_h", "guid": "g-copy-time"},
                {"id": 102, "name": "date_d", "guid": "g-copy-date"},
                {"id": 103, "name": "comp_grp", "guid": "g-copy-comp"},
            ]
        })
    }

    fn dup_result() -> Value {
        json!({"ids": [99], "map": {"9": 99, "10": 100, "11": 101, "12": 102, "13": 103}})
    }

    /// A fake host scripting `dup`/`copy` replies and recording every call.
    fn run_with<F: FnMut(&str, &Value) -> Result<Value>>(host: &mut F, frame: &Value) -> (Vec<(String, Value)>, Result<Value>) {
        let mut calls: Vec<(String, Value)> = Vec::new();
        let out = execute(
            &mut |cmd: &str, params: &Value| {
                calls.push((cmd.to_string(), params.clone()));
                host(cmd, params)
            },
            frame,
        );
        (calls, out)
    }

    fn commands(calls: &[(String, Value)]) -> Vec<String> {
        calls.iter().map(|(c, _)| c.clone()).collect()
    }

    #[test]
    fn twins_active_frame_keeping_only_time_and_date() {
        let mut host = |cmd: &str, _params: &Value| match cmd {
            "edit.duplicate" => Ok(dup_result()),
            "node.get" => Ok(copy_node()),
            _ => Ok(json!({})),
        };
        let (calls, out) = run_with(&mut host, &frame_node());
        let out = out.expect("the twin succeeds");
        assert_eq!(out["twin"].as_u64(), Some(99));
        assert_eq!(out["kept"].as_u64(), Some(2), "time_h and date_d stay");
        assert_eq!(out["removed"].as_u64(), Some(2), "bg_dial and comp_grp copies are deleted");
        assert_eq!(commands(&calls), ["edit.duplicate", "node.get", "edit.delete", "object.rename"]);
        let delete = calls.iter().find(|call| call.0 == "edit.delete").expect("a delete call").1.clone();
        assert_eq!(delete["ids"], json!([100, 103]), "only the non-kept copies are deleted");
        let rename = calls.iter().find(|call| call.0 == "object.rename").expect("a rename call").1.clone();
        assert_eq!(rename["ids"], json!([99]));
        assert_eq!(rename["name"], json!("S01_AOD"));
    }

    #[test]
    fn appends_aod_suffix_without_an_active_suffix() {
        assert_eq!(twin_name("Dial").as_deref(), Some("Dial_AOD"));
        assert_eq!(twin_name("S01_ACTIVE").as_deref(), Some("S01_AOD"));
        assert_eq!(twin_name("S01_AOD"), None, "already a twin");
        assert_eq!(twin_name(""), None, "unnamed");
        assert_eq!(twin_name("_ACTIVE").as_deref(), Some("_ACTIVE_AOD"), "a bare suffix is a name, not the pattern");
    }

    #[test]
    fn already_aod_or_non_frame_refuses_without_calls() {
        let mut host = |_cmd: &str, _params: &Value| Ok(json!({}));
        let mut aod = frame_node();
        aod["name"] = json!("S01_AOD");
        let (calls, out) = run_with(&mut host, &aod);
        assert!(out.is_err(), "twinning a twin refuses");
        assert!(calls.is_empty(), "nothing was called");

        let mut rect = frame_node();
        rect["type"] = json!("RECTANGLE");
        let (calls, out) = run_with(&mut host, &rect);
        assert!(out.is_err(), "a non-frame refuses");
        assert!(calls.is_empty());
    }

    #[test]
    fn a_missing_map_entry_refuses_before_any_mutation() {
        let mut host = |cmd: &str, _params: &Value| match cmd {
            "edit.duplicate" => Ok(json!({"ids": [99], "map": {"9": 99, "10": 100, "11": 101, "12": 102}})),
            _ => Ok(json!({})),
        };
        let (calls, out) = run_with(&mut host, &frame_node());
        assert!(out.is_err(), "an incomplete map refuses");
        assert_eq!(commands(&calls), ["edit.duplicate"], "no verify, delete or rename happened");
    }

    #[test]
    fn a_mismatched_copy_refuses_before_delete_and_rename() {
        let mut host = |cmd: &str, _params: &Value| match cmd {
            "edit.duplicate" => Ok(dup_result()),
            "node.get" => Ok(json!({"id": 99, "name": "other", "type": "FRAME", "children": [{"id": 100}]})),
            _ => Ok(json!({})),
        };
        let (calls, out) = run_with(&mut host, &frame_node());
        assert!(out.is_err(), "a copy that is not the mapped duplicate refuses");
        assert_eq!(commands(&calls), ["edit.duplicate", "node.get"], "nothing was mutated");
    }

    #[test]
    fn a_frame_without_children_still_twins() {
        let frame = json!({"id": 9, "name": "S02_ACTIVE", "type": "FRAME", "guid": "g", "children": []});
        let mut host = |cmd: &str, _params: &Value| match cmd {
            "edit.duplicate" => Ok(json!({"ids": [99], "map": {"9": 99}})),
            "node.get" => Ok(json!({"id": 99, "name": "S02_ACTIVE copy", "type": "FRAME", "guid": "g2", "children": []})),
            _ => Ok(json!({})),
        };
        let (calls, out) = run_with(&mut host, &frame);
        let out = out.expect("an empty frame twins");
        assert_eq!(out["kept"].as_u64(), Some(0));
        assert_eq!(out["removed"].as_u64(), Some(0));
        assert_eq!(commands(&calls), ["edit.duplicate", "node.get", "object.rename"], "no delete call for an empty frame");
    }
}
