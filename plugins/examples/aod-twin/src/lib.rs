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

/// The twin's frame name for an active frame called `name`: the dial
/// pattern `S*_ACTIVE` (an `S`, at least one more character, `_ACTIVE`)
/// swaps to `S*_AOD`; any other name gains `_AOD`. `None` when already an
/// AOD name or empty — twinning a twin (or nothing) is refused, not stacked.
fn twin_name(name: &str) -> Option<String> {
    if name.is_empty() || name.ends_with("_AOD") {
        return None;
    }
    if let Some(base) = name.strip_suffix("_ACTIVE")
        && base.len() > 1
        && base.starts_with('S')
    {
        return Some(format!("{base}_AOD"));
    }
    Some(format!("{name}_AOD"))
}

/// One immediate child of the selected frame, as the plan needs it.
struct Child {
    id: u64,
    keep: bool,
    /// Text layers keep their auto resize modes: the restore must not
    /// write explicit dimensions onto them (the host would fix their size).
    is_text: bool,
    /// A text layer whose width or height sizing is `fill`: pinning it
    /// absolute during pruning would resize it (and fixing its size
    /// would break its mode), so an auto-layout twin refuses it upfront.
    text_fill_sizing: bool,
    /// The child's local transform origin (its `x`/`y` in the frame) and
    /// local size (its `width`/`height` fields), when reported: restored
    /// onto the kept copy after pruning. Page-bounds corners are NOT used
    /// for this — under rotation they are not the local origin, and a
    /// Fill-width layer's size changes as siblings are pinned/deleted.
    rel: Option<(f64, f64)>,
    size: Option<(f64, f64)>,
}

/// What the run will do, read from the selected frame before anything is
/// duplicated.
struct Plan {
    frame_id: u64,
    twin: String,
    /// The frame's page bounds (x, y, width, height): the twin is placed
    /// explicitly beside the source (width + the default 100 gap, never
    /// the duplicate-replay offset) and verified there after duplication.
    bounds: (f64, f64, f64, f64),
    /// The frame's local (unrotated) size from its width/height fields:
    /// the size freeze must use these, not page bounds (a rotated frame's
    /// bounds are larger than the frame itself).
    local: (f64, f64),
    /// Whether the frame auto-layouts its children: deleting siblings in
    /// the copy would reflow the kept layers, so they are first marked
    /// absolute (their transforms then survive the delete).
    auto_layout: bool,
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
    let b = frame.get("absoluteBounds").ok_or("the selected frame has no usable bounds")?;
    let bounds = (
        b["x"].as_f64().ok_or("the selected frame has no usable bounds")?,
        b["y"].as_f64().ok_or("the selected frame has no usable bounds")?,
        b["width"].as_f64().filter(|w| w.is_finite() && *w > 0.0).ok_or("the selected frame has no usable width")?,
        b["height"].as_f64().filter(|h| h.is_finite() && *h > 0.0).ok_or("the selected frame has no usable height")?,
    );
    if !bounds.0.is_finite() || !bounds.1.is_finite() {
        return Err("the selected frame has no usable bounds".into());
    }
    let local = (
        frame["width"].as_f64().filter(|w| w.is_finite() && *w > 0.0).ok_or("the selected frame has no usable width")?,
        frame["height"].as_f64().filter(|h| h.is_finite() && *h > 0.0).ok_or("the selected frame has no usable height")?,
    );
    let mode = frame["layout"]["mode"].as_str().unwrap_or_default();
    let auto_layout = !mode.is_empty() && mode != "none";
    let mut children = Vec::new();
    if let Some(kids) = frame["children"].as_array() {
        for kid in kids {
            let Some(id) = kid["id"].as_u64() else {
                return Err("a layer of the selected frame has no id".into());
            };
            let rel = match (kid["x"].as_f64(), kid["y"].as_f64()) {
                (Some(x), Some(y)) if x.is_finite() && y.is_finite() => Some((x, y)),
                _ => None,
            };
            // Zero is a real local dimension (line layers have height 0
            // with a visible stroke): only missing/non-finite is absent.
            let size = match (kid["width"].as_f64(), kid["height"].as_f64()) {
                (Some(w), Some(h)) if w.is_finite() && h.is_finite() && w >= 0.0 && h >= 0.0 => Some((w, h)),
                _ => None,
            };
            let is_text = kid["type"].as_str() == Some("TEXT");
            let text_fill_sizing = is_text
                && ["horizontal", "vertical"].iter().any(|axis| kid["sizing"][*axis].as_str().is_some_and(|s| s.eq_ignore_ascii_case("fill")));
            children.push(Child { id, keep: is_kept(kid["name"].as_str().unwrap_or_default()), is_text, text_fill_sizing, rel, size });
        }
    }
    if auto_layout && children.iter().any(|c| c.keep && c.text_fill_sizing) {
        return Err(
            "a kept time/date text layer is fill-sized: twinning this auto-layout frame would resize it — set it to a fixed or hug size first".into(),
        );
    }
    Ok(Plan { frame_id, twin, bounds, local, auto_layout, children })
}

/// Page bounds (x, y, width, height) of a node read, when usable.
fn page_bounds(node: &Value) -> Option<(f64, f64, f64, f64)> {
    let b = node.get("absoluteBounds")?;
    let (x, y, w, h) = (b["x"].as_f64()?, b["y"].as_f64()?, b["width"].as_f64()?, b["height"].as_f64()?);
    ([x, y, w, h].iter().all(|v| v.is_finite()) && w > 0.0 && h > 0.0).then_some((x, y, w, h))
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
    // Explicit dx/dy (never the replayed last-duplicate offset/rotation):
    // the twin always lands beside the source, top-level or nested alike.
    let dup = host("edit.duplicate", &json!({"ids": [plan.frame_id], "dx": plan.bounds.2 + 100.0, "dy": 0.0, "map": true}))?;
    let map = dup.get("map").ok_or("duplicate returned no id map")?;
    let copy_id = mapped(map, plan.frame_id).ok_or("duplicate map is missing the frame itself")?;
    // The reply's own id list must agree with the map: a map pointing at
    // the original (or any other frame) would let the verification below
    // pass on the wrong frame and rename/delete from the source.
    let returned = dup["ids"].as_array().and_then(|ids| ids.first()).and_then(Value::as_u64);
    if returned != Some(copy_id) {
        return Err("duplicate reply identifies a different copy — refusing to change anything".into());
    }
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
    // exactly the mapped copies) before mutating it: a null or id-less
    // read, or any id mismatch, refuses untouched.
    let copy_node = host("node.get", &json!({"id": copy_id, "fields": ["id", "name", "type", "width", "height", "absoluteBounds", "guid"]}))?;
    if copy_node.is_null() || copy_node["id"].as_u64() != Some(copy_id) || copy_node["type"].as_str() != Some("FRAME") {
        return Err("the duplicated frame did not come back as expected — refusing to change it".into());
    }
    // Placement: the copy must actually sit beside the source. A dial
    // nested in an auto-layout parent gets flow-normalized instead of
    // honouring dx (as does a rotated parent's offset in page space):
    // refuse here, before any delete/rename (the host rolls the
    // duplicate itself back with the rest of the run).
    let (cx, cy) = (
        copy_node["absoluteBounds"]["x"].as_f64().ok_or("the duplicated frame came back without bounds")?,
        copy_node["absoluteBounds"]["y"].as_f64().ok_or("the duplicated frame came back without bounds")?,
    );
    if (cx - (plan.bounds.0 + plan.bounds.2 + 100.0)).abs() > 1.0 || (cy - plan.bounds.1).abs() > 1.0 {
        return Err("the twin did not land beside the source frame — refusing to change it".into());
    }
    let mut actual: Vec<u64> = Vec::new();
    match copy_node.get("children") {
        None => {}
        Some(Value::Array(kids)) => {
            for kid in kids {
                actual.push(kid["id"].as_u64().ok_or("the duplicated frame came back with an unreadable layer")?);
            }
        }
        Some(_) => return Err("the duplicated frame came back with unreadable children".into()),
    }
    let mut want = expected.clone();
    actual.sort_unstable();
    want.sort_unstable();
    if actual != want {
        return Err("the duplicated frame did not come back as expected — refusing to change it".into());
    }
    // The source must not have moved either: inserting the copy into a
    // centered auto-layout parent can reflow the original itself, and a
    // copy-only check would happily commit a twin that shoved its source.
    let source_node = host("node.get", &json!({"id": plan.frame_id, "fields": ["id", "type", "absoluteBounds"]}))?;
    let (x, y, width, height) = page_bounds(&source_node).ok_or("the source frame came back without bounds")?;
    let moved = (x - plan.bounds.0).abs() > 1.0
        || (y - plan.bounds.1).abs() > 1.0
        || (width - plan.bounds.2).abs() > 1.0
        || (height - plan.bounds.3).abs() > 1.0;
    if source_node["id"].as_u64() != Some(plan.frame_id) || moved {
        return Err("the source frame moved while its twin was being made — refusing to change anything".into());
    }
    // In an auto-layout frame, deleting the non-kept copies would reflow
    // the kept ones — and pinning them first reflows too (each pin removes
    // one layer from the flow and recenters/shifts the rest). So: freeze
    // the twin's size first at the source's *local* dimensions (a hug-sized
    // copy would shrink as layers leave; page bounds would resize a
    // rotated frame), pin kept copies in reverse stacking order to limit
    // intermediate drift, delete, then restore each kept copy's exact
    // frame-relative position from the source plan.
    if plan.auto_layout {
        // Every kept copy needs a recorded local position (and, unless it
        // is text keeping its resize modes, size) to restore; refuse
        // before touching anything if one is missing.
        for child in &plan.children {
            if child.keep && (child.rel.is_none() || (!child.is_text && child.size.is_none())) {
                return Err("a kept layer has no recorded position/size to restore — refusing".into());
            }
        }
        host(
            "node.set",
            &json!({"ids": [copy_id], "props": {"sizingH": "fixed", "sizingV": "fixed", "width": plan.local.0, "height": plan.local.1}}),
        )?;
        // Freezing can reflow the parent (a grid recenters the resized
        // twin; the source can shift too): re-verify both placements
        // after the freeze, before pinning or deleting anything.
        let copy2 = host("node.get", &json!({"id": copy_id, "fields": ["id", "type", "absoluteBounds"]}))?;
        let twin_ok = copy2["id"].as_u64() == Some(copy_id)
            && copy2["type"].as_str() == Some("FRAME")
            && page_bounds(&copy2)
                .is_some_and(|(x, y, _, _)| (x - (plan.bounds.0 + plan.bounds.2 + 100.0)).abs() <= 1.0 && (y - plan.bounds.1).abs() <= 1.0);
        if !twin_ok {
            return Err("the twin moved when its size froze — refusing to change anything".into());
        }
        let source2 = host("node.get", &json!({"id": plan.frame_id, "fields": ["id", "type", "absoluteBounds"]}))?;
        let source_ok = source2["id"].as_u64() == Some(plan.frame_id)
            && page_bounds(&source2).is_some_and(|(x, y, w, h)| {
                (x - plan.bounds.0).abs() <= 1.0
                    && (y - plan.bounds.1).abs() <= 1.0
                    && (w - plan.bounds.2).abs() <= 1.0
                    && (h - plan.bounds.3).abs() <= 1.0
            });
        if !source_ok {
            return Err("the source frame moved when the twin froze — refusing to change anything".into());
        }
        for (child, copy) in plan.children.iter().zip(&expected).rev() {
            if child.keep {
                host("node.set", &json!({"ids": [*copy], "props": {"absolute": true}}))?;
            }
        }
    }
    let kept = plan.children.iter().filter(|c| c.keep).count();
    let removed = delete.len();
    if !delete.is_empty() {
        host("edit.delete", &json!({"ids": delete}))?;
    }
    if plan.auto_layout {
        for (child, copy) in plan.children.iter().zip(&expected) {
            if child.keep {
                let (rx, ry) = child.rel.ok_or("a kept layer has no recorded position to restore")?;
                // Text keeps its resize modes: restoring explicit
                // dimensions would fix an auto-sized label's size.
                let props = if child.is_text {
                    json!({"absolute": true, "x": rx, "y": ry})
                } else {
                    let (sw, sh) = child.size.ok_or("a kept layer has no recorded size to restore")?;
                    json!({"absolute": true, "x": rx, "y": ry, "width": sw, "height": sh})
                };
                host("node.set", &json!({"ids": [*copy], "props": props}))?;
            }
        }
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
    let frame = call(
        "node.get",
        &json!({"id": id, "fields": ["id", "name", "type", "width", "height", "x", "y", "absoluteBounds", "guid", "layout", "sizing"]}),
    )?;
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
            "id": 9, "name": "S01_ACTIVE", "type": "FRAME", "width": 466, "height": 466,
            "absoluteBounds": {"x": 0, "y": 0, "width": 466, "height": 466}, "guid": "g-frame",
            "children": [
                {"id": 10, "name": "bg_dial", "guid": "g-bg", "x": 0, "y": 0, "width": 466, "height": 466, "absoluteBounds": {"x": 0, "y": 0, "width": 466, "height": 466}},
                {"id": 11, "name": "time_h", "guid": "g-time", "x": 100, "y": 50, "width": 80, "height": 20, "absoluteBounds": {"x": 100, "y": 50, "width": 80, "height": 20}},
                {"id": 12, "name": "date_d", "guid": "g-date", "x": 100, "y": 380, "width": 80, "height": 20, "absoluteBounds": {"x": 100, "y": 380, "width": 80, "height": 20}},
                {"id": 13, "name": "comp_grp", "guid": "g-comp", "x": 0, "y": 20, "width": 50, "height": 426, "absoluteBounds": {"x": 0, "y": 20, "width": 50, "height": 426}},
            ]
        })
    }

    /// The copy frame: id 99 with children 100..=103 (the map's values).
    fn copy_node() -> Value {
        json!({
            "id": 99, "name": "S01_ACTIVE copy", "type": "FRAME", "width": 466, "height": 466,
            "absoluteBounds": {"x": 566, "y": 0, "width": 466, "height": 466}, "guid": "g-copy",
            "children": [
                {"id": 100, "name": "bg_dial", "guid": "g-copy-bg"},
                {"id": 101, "name": "time_h", "guid": "g-copy-time"},
                {"id": 102, "name": "date_d", "guid": "g-copy-date"},
                {"id": 103, "name": "comp_grp", "guid": "g-copy-comp"},
            ]
        })
    }

    /// The source frame reread after duplication (unmoved).
    fn source_node() -> Value {
        json!({"id": 9, "type": "FRAME", "absoluteBounds": {"x": 0, "y": 0, "width": 466, "height": 466}})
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
        let mut host = |cmd: &str, params: &Value| match cmd {
            "edit.duplicate" => Ok(dup_result()),
            "node.get" => Ok(if params["id"] == 99 { copy_node() } else { source_node() }),
            _ => Ok(json!({})),
        };
        let (calls, out) = run_with(&mut host, &frame_node());
        let out = out.expect("the twin succeeds");
        assert_eq!(out["twin"].as_u64(), Some(99));
        assert_eq!(out["kept"].as_u64(), Some(2), "time_h and date_d stay");
        assert_eq!(out["removed"].as_u64(), Some(2), "bg_dial and comp_grp copies are deleted");
        assert_eq!(commands(&calls), ["edit.duplicate", "node.get", "node.get", "edit.delete", "object.rename"]);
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
        assert_eq!(twin_name("SX_ACTIVE").as_deref(), Some("SX_AOD"), "S plus one character is the dial pattern");
        assert_eq!(twin_name("Dial_ACTIVE").as_deref(), Some("Dial_ACTIVE_AOD"), "outside S*_ACTIVE the suffix appends");
        assert_eq!(twin_name("S_ACTIVE").as_deref(), Some("S_ACTIVE_AOD"), "a bare S is not the pattern");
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
        let frame = json!({"id": 9, "name": "S02_ACTIVE", "type": "FRAME", "width": 466, "height": 466, "absoluteBounds": {"x": 0, "y": 0, "width": 466, "height": 466}, "guid": "g", "children": []});
        let mut host = |cmd: &str, params: &Value| match cmd {
            "edit.duplicate" => Ok(json!({"ids": [99], "map": {"9": 99}})),
            "node.get" => Ok(if params["id"] == 99 {
                json!({"id": 99, "name": "S02_ACTIVE copy", "type": "FRAME", "width": 466, "height": 466, "absoluteBounds": {"x": 566, "y": 0, "width": 466, "height": 466}, "guid": "g2", "children": []})
            } else {
                source_node()
            }),
            _ => Ok(json!({})),
        };
        let (calls, out) = run_with(&mut host, &frame);
        let out = out.expect("an empty frame twins");
        assert_eq!(out["kept"].as_u64(), Some(0));
        assert_eq!(out["removed"].as_u64(), Some(0));
        assert_eq!(commands(&calls), ["edit.duplicate", "node.get", "node.get", "object.rename"], "no delete call for an empty frame");
    }

    #[test]
    fn a_missing_root_map_entry_refuses_even_with_ids_present() {
        let mut host = |cmd: &str, _params: &Value| match cmd {
            "edit.duplicate" => Ok(json!({"ids": [99], "map": {"10": 100, "11": 101, "12": 102, "13": 103}})),
            _ => Ok(json!({})),
        };
        let (calls, out) = run_with(&mut host, &frame_node());
        assert!(out.is_err(), "no ids[0] fallback: the map must name the copy");
        assert_eq!(commands(&calls), ["edit.duplicate"]);
    }

    #[test]
    fn a_null_copy_read_refuses() {
        let mut host = |cmd: &str, _params: &Value| match cmd {
            "edit.duplicate" => Ok(dup_result()),
            "node.get" => Ok(Value::Null),
            _ => Ok(json!({})),
        };
        let (calls, out) = run_with(&mut host, &frame_node());
        assert!(out.is_err(), "a null copy read is not an empty frame");
        assert_eq!(commands(&calls), ["edit.duplicate", "node.get"]);
    }

    #[test]
    fn a_copy_child_without_id_refuses() {
        let mut host = |cmd: &str, _params: &Value| match cmd {
            "edit.duplicate" => Ok(dup_result()),
            "node.get" => Ok(json!({"id": 99, "name": "copy", "type": "FRAME", "children": [{"name": "mystery"}]})),
            _ => Ok(json!({})),
        };
        let (calls, out) = run_with(&mut host, &frame_node());
        assert!(out.is_err(), "an id-less child refuses, never discarded");
        assert_eq!(commands(&calls), ["edit.duplicate", "node.get"]);
    }

    #[test]
    fn a_duplicate_reply_naming_the_wrong_frame_refuses() {
        // ids says the copy is 77 but the map points at the original (9):
        // rereading 9 would pass the child checks and rename the source.
        let mut host = |cmd: &str, _params: &Value| match cmd {
            "edit.duplicate" => Ok(json!({"ids": [77], "map": {"9": 9, "10": 10, "11": 11, "12": 12, "13": 13}})),
            _ => Ok(json!({})),
        };
        let (calls, out) = run_with(&mut host, &frame_node());
        assert!(out.is_err(), "map/ids disagreement refuses");
        assert_eq!(commands(&calls), ["edit.duplicate"]);
    }

    #[test]
    fn a_non_array_children_read_refuses() {
        let mut host = |cmd: &str, _params: &Value| match cmd {
            "edit.duplicate" => Ok(dup_result()),
            "node.get" => Ok(
                json!({"id": 99, "name": "copy", "type": "FRAME", "absoluteBounds": {"x": 566, "y": 0, "width": 466, "height": 466}, "children": "nope"}),
            ),
            _ => Ok(json!({})),
        };
        let (calls, out) = run_with(&mut host, &frame_node());
        assert!(out.is_err(), "a non-array children value is not an empty frame");
        assert_eq!(commands(&calls), ["edit.duplicate", "node.get"]);
    }

    #[test]
    fn a_misplaced_copy_refuses_before_delete_and_rename() {
        // Copy landed on top of the source (e.g. flow-normalized in an
        // auto-layout parent): refuse before touching it.
        let mut host = |cmd: &str, _params: &Value| match cmd {
            "edit.duplicate" => Ok(dup_result()),
            "node.get" => Ok(
                json!({"id": 99, "name": "copy", "type": "FRAME", "absoluteBounds": {"x": 0, "y": 0, "width": 466, "height": 466}, "children": []}),
            ),
            _ => Ok(json!({})),
        };
        let (calls, out) = run_with(&mut host, &frame_node());
        assert!(out.is_err(), "a copy not beside the source refuses");
        assert_eq!(commands(&calls), ["edit.duplicate", "node.get"]);
    }

    #[test]
    fn auto_layout_kept_copies_are_marked_absolute_before_delete() {
        let mut frame = frame_node();
        frame["layout"] = json!({"mode": "horizontal", "gap": 10});
        let mut host = |cmd: &str, params: &Value| match cmd {
            "edit.duplicate" => Ok(dup_result()),
            "node.get" => Ok(if params["id"] == 99 { copy_node() } else { source_node() }),
            _ => Ok(json!({})),
        };
        let (calls, out) = run_with(&mut host, &frame);
        let out = out.expect("an auto-layout frame still twins");
        assert_eq!(out["kept"].as_u64(), Some(2));
        assert_eq!(
            commands(&calls),
            [
                "edit.duplicate",
                "node.get",
                "node.get",
                "node.set",
                "node.get",
                "node.get",
                "node.set",
                "node.set",
                "edit.delete",
                "node.set",
                "node.set",
                "object.rename"
            ],
            "verify, freeze, re-verify both placements, pin, delete, restore positions"
        );
        let freeze = &calls[3].1;
        assert_eq!(freeze["ids"], json!([99]), "the freeze targets the twin frame");
        assert_eq!(freeze["props"]["sizingH"], json!("fixed"));
        assert_eq!(freeze["props"]["width"], json!(466.0));
        let sets: Vec<&Value> = calls.iter().filter(|(c, _)| c == "node.set").map(|(_, p)| p).collect();
        let pinned: Vec<u64> = sets[1..3].iter().map(|p| p["ids"][0].as_u64().expect("pinned id")).collect();
        assert_eq!(pinned, [102, 101], "kept copies pinned in reverse stacking order (date before time)");
        let restored: Vec<(u64, f64, f64, f64, f64)> = sets[3..]
            .iter()
            .map(|p| {
                (
                    p["ids"][0].as_u64().expect("restored id"),
                    p["props"]["x"].as_f64().expect("restored x"),
                    p["props"]["y"].as_f64().expect("restored y"),
                    p["props"]["width"].as_f64().expect("restored width"),
                    p["props"]["height"].as_f64().expect("restored height"),
                )
            })
            .collect();
        assert_eq!(
            restored,
            [(101, 100.0, 50.0, 80.0, 20.0), (102, 100.0, 380.0, 80.0, 20.0)],
            "kept copies restored to their source-local spots and sizes after the delete"
        );
        let dup = &calls[0].1;
        assert_eq!(dup["dx"], json!(566.0), "explicit beside-the-source offset (466 + 100), never a replayed move");
        assert_eq!(dup["dy"], json!(0.0));
    }

    #[test]
    fn a_source_moved_by_duplication_refuses() {
        // Inserting the copy into a centered auto-layout parent reflows
        // the original (767 -> 201) while the copy still lands at the
        // saved x + 566: the copy-only placement check passes, so the
        // source must be reread and compared before anything commits.
        let mut host = |cmd: &str, params: &Value| match cmd {
            "edit.duplicate" => Ok(dup_result()),
            "node.get" => Ok(if params["id"] == 99 {
                copy_node()
            } else {
                json!({"id": 9, "type": "FRAME", "absoluteBounds": {"x": 201, "y": 0, "width": 466, "height": 466}})
            }),
            _ => Ok(json!({})),
        };
        let (calls, out) = run_with(&mut host, &frame_node());
        assert!(out.is_err(), "a moved source refuses (the rollback restores it)");
        assert_eq!(commands(&calls), ["edit.duplicate", "node.get", "node.get"], "no delete or rename happened");
    }

    #[test]
    fn unreadable_source_bounds_refuse_before_pruning() {
        let mut source = source_node();
        source["absoluteBounds"]["x"] = Value::Null;
        let mut host = |cmd: &str, params: &Value| match cmd {
            "edit.duplicate" => Ok(dup_result()),
            "node.get" => Ok(if params["id"] == 99 { copy_node() } else { source.clone() }),
            _ => Ok(json!({})),
        };
        let (calls, out) = run_with(&mut host, &frame_node());
        assert!(out.is_err(), "unreadable source bounds must refuse, got {:?}", commands(&calls));
        assert_eq!(commands(&calls), ["edit.duplicate", "node.get", "node.get"]);
    }

    #[test]
    fn a_rotated_frame_freeze_uses_local_size() {
        // A 466x466 frame rotated 45deg reports 659x659 page bounds; the
        // size freeze must pass the local 466, not the bounds.
        let mut frame = frame_node();
        frame["absoluteBounds"] = json!({"x": -96, "y": -96, "width": 659, "height": 659});
        frame["layout"] = json!({"mode": "horizontal", "gap": 10});
        let mut host = |cmd: &str, params: &Value| match cmd {
            "edit.duplicate" => Ok(dup_result()),
            "node.get" => Ok(if params["id"] == 99 {
                let mut copy = copy_node();
                copy["absoluteBounds"] = json!({"x": 663, "y": -96, "width": 659, "height": 659});
                copy
            } else {
                json!({"id": 9, "type": "FRAME", "absoluteBounds": {"x": -96, "y": -96, "width": 659, "height": 659}})
            }),
            _ => Ok(json!({})),
        };
        let (calls, out) = run_with(&mut host, &frame);
        let out = out.expect("a rotated dial twins");
        assert_eq!(out["twin"].as_u64(), Some(99));
        let freeze = calls.iter().find(|(c, p)| c == "node.set" && p["ids"] == json!([99])).expect("freeze call").1.clone();
        assert_eq!(freeze["props"]["width"], json!(466.0), "local width, not the 659 bounds");
        assert_eq!(freeze["props"]["height"], json!(466.0));
        let restores: Vec<&Value> = calls.iter().filter(|(c, p)| c == "node.set" && p["props"].get("x").is_some()).map(|(_, p)| p).collect();
        assert_eq!(restores.len(), 2, "both kept copies restored");
        assert_eq!(restores[0]["props"]["x"], json!(100.0), "local x from the source read, not a bounds-corner offset");
        assert_eq!(restores[0]["props"]["y"], json!(50.0));
        assert_eq!(restores[1]["props"]["x"], json!(100.0));
        assert_eq!(restores[1]["props"]["y"], json!(380.0));
    }

    #[test]
    fn a_freeze_reflow_refuses_before_delete() {
        // Freezing the twin (Fill -> fixed 466) recenters it in its grid
        // cell (566 -> 583): the post-freeze placement recheck refuses
        // before pinning, deleting or renaming anything.
        let mut frame = frame_node();
        frame["layout"] = json!({"mode": "horizontal", "gap": 10});
        let mut copy_reads = 0usize;
        let mut host = |cmd: &str, params: &Value| match cmd {
            "edit.duplicate" => Ok(dup_result()),
            "node.get" => {
                if params["id"] == 99 {
                    copy_reads += 1;
                    let mut copy = copy_node();
                    if copy_reads > 1 {
                        copy["absoluteBounds"] = json!({"x": 583, "y": 0, "width": 466, "height": 466});
                    }
                    Ok(copy)
                } else {
                    Ok(source_node())
                }
            }
            _ => Ok(json!({})),
        };
        let (calls, out) = run_with(&mut host, &frame);
        assert!(out.is_err(), "a twin moved by the freeze refuses");
        assert_eq!(
            commands(&calls),
            ["edit.duplicate", "node.get", "node.get", "node.set", "node.get"],
            "refusal right after the freeze, before pins or deletes"
        );
    }

    #[test]
    fn text_kept_copies_restore_position_without_dimensions() {
        let mut frame = frame_node();
        frame["layout"] = json!({"mode": "horizontal", "gap": 10});
        frame["children"][1]["type"] = json!("TEXT");
        let mut host = |cmd: &str, params: &Value| match cmd {
            "edit.duplicate" => Ok(dup_result()),
            "node.get" => Ok(if params["id"] == 99 { copy_node() } else { source_node() }),
            _ => Ok(json!({})),
        };
        let (calls, out) = run_with(&mut host, &frame);
        let out = out.expect("an auto-layout frame with a text layer twins");
        assert_eq!(out["kept"].as_u64(), Some(2));
        let restores: Vec<&Value> = calls.iter().filter(|(c, p)| c == "node.set" && p["props"].get("x").is_some()).map(|(_, p)| p).collect();
        assert_eq!(restores.len(), 2);
        let text_restore = restores.iter().find(|p| p["ids"] == json!([101])).expect("text restore");
        assert!(
            text_restore["props"].get("width").is_none() && text_restore["props"].get("height").is_none(),
            "text keeps its resize modes: no explicit dimensions"
        );
        assert_eq!(text_restore["props"]["x"], json!(100.0));
        let rect_restore = restores.iter().find(|p| p["ids"] == json!([102])).expect("rect restore");
        assert_eq!(rect_restore["props"]["width"], json!(80.0), "non-text restore still writes its size");
    }

    #[test]
    fn a_zero_height_line_layer_keeps_and_restores() {
        let mut frame = frame_node();
        frame["layout"] = json!({"mode": "horizontal", "gap": 10});
        frame["children"]
            .as_array_mut()
            .expect("children")
            .push(json!({"id": 14, "name": "time_separator", "type": "RECTANGLE", "x": 100, "y": 200, "width": 80, "height": 0, "absoluteBounds": {"x": 100, "y": 200, "width": 80, "height": 0}}));
        let mut host = |cmd: &str, params: &Value| match cmd {
            "edit.duplicate" => Ok(json!({"ids": [99], "map": {"9": 99, "10": 100, "11": 101, "12": 102, "13": 103, "14": 104}})),
            "node.get" => Ok(if params["id"] == 99 {
                let mut copy = copy_node();
                copy["children"].as_array_mut().expect("kids").push(json!({"id": 104}));
                copy
            } else {
                source_node()
            }),
            _ => Ok(json!({})),
        };
        let (calls, out) = run_with(&mut host, &frame);
        let out = out.expect("a zero-height kept line does not roll the twin back");
        assert_eq!(out["kept"].as_u64(), Some(3));
        let line_restore =
            calls.iter().find(|(c, p)| c == "node.set" && p["ids"] == json!([104]) && p["props"].get("x").is_some()).expect("line restore").1.clone();
        assert_eq!(line_restore["props"]["height"], json!(0.0), "the line keeps its zero height");
        assert_eq!(line_restore["props"]["y"], json!(200.0));
    }

    #[test]
    fn a_fill_sized_kept_text_layer_refuses_in_auto_layout() {
        // Two fill-width texts at 233px each: pinning the second expands
        // the first to full width, and writing dimensions back would fix
        // their resize modes. Refuse before any host call instead.
        let mut frame = frame_node();
        frame["layout"] = json!({"mode": "horizontal", "gap": 0});
        frame["children"][1]["type"] = json!("TEXT");
        frame["children"][1]["sizing"] = json!({"horizontal": "fill", "vertical": "hug"});
        frame["children"][2]["type"] = json!("TEXT");
        frame["children"][2]["sizing"] = json!({"horizontal": "fill", "vertical": "hug"});
        let mut host = |_cmd: &str, _params: &Value| Ok(json!({}));
        let (calls, out) = run_with(&mut host, &frame);
        assert!(out.is_err(), "fill-sized kept text refuses");
        assert!(calls.is_empty(), "refused before duplication");
    }
}
