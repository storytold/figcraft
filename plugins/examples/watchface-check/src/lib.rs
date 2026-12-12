//! Watchface check: read-only dial geometry audit for the selected frame(s) — or,
//! with no selection, every `S*_ACTIVE` frame on the current page. It reports
//! (never fixes): the 466×466 size, AOD twin presence, layers reaching past the
//! r219 bezel-safe radius from the dial centre (fail) or the r205 content
//! boundary (warn), and `hand_*`/`idx_*` presence. The rules mirror the local
//! production audit (`audit_layout.py`); see this plugin's README for the limits
//! of deriving them from `absoluteBounds` alone.

use figcraft_plugin_sdk::{Input, Result, Value, call, entry, json, log, notify};
use std::collections::HashSet;

/// Layers examined in one run, at most (the other examples' limit).
const MAX_LAYERS: usize = 10_000;

/// The dial size every shipped face is authored at.
const DIAL_SIZE: f64 = 466.0;
/// Bezel-safe radius from the dial centre: past it is a fail.
const DIAL_R: f64 = 219.0;
/// Content boundary: past it (but within `DIAL_R`) is a warning.
const DIAL_CONTENT_R: f64 = 205.0;

/// A layer's local box as `node.get` reports it (`absoluteBounds`): (x, y, width,
/// height) in page coordinates of the transformed local box.
type Bounds = (f64, f64, f64, f64);

/// One engine command call, as a function: the real host call in production, a
/// fake in tests.
type EngineCall = fn(&str, &Value) -> Result<Value>;

/// One light `node.get` as discovery reads it: (name, type, local bounds, child
/// ids, visible).
type LightRead = (String, String, Option<Bounds>, Vec<u64>, bool);

/// One frame's finished report: (frame, its checks, twin present).
type FrameReport = (RootInfo, Vec<Check>, bool);

/// One frame discovered for the check, before its layers are walked.
struct RootInfo {
    id: u64,
    name: String,
    bounds: Option<Bounds>,
    kids: Vec<u64>,
    visible: bool,
}

/// One walked layer, bounds already frame-relative.
struct LayerInfo {
    name: String,
    ty: String,
    bounds: Option<Bounds>,
    visible: bool,
}

/// One reported check outcome for a frame.
struct Check {
    id: &'static str,
    status: &'static str,
    detail: String,
}

fn engine_call(command: &str, params: &Value) -> Result<Value> {
    call(command, params)
}

/// The local bounds in a `node.get` reply (`absoluteBounds`), when present in
/// full (pages report none).
fn bounds_of(node: &Value) -> Option<Bounds> {
    let bounds = &node["absoluteBounds"];
    match (bounds["x"].as_f64(), bounds["y"].as_f64(), bounds["width"].as_f64(), bounds["height"].as_f64()) {
        (Some(x), Some(y), w, h) => Some((x, y, w?, h?)),
        _ => None,
    }
}

/// A light targeted read (name, type, local bounds, visibility, child ids — no
/// paint fields), so wide frames cannot inflate the discovery reply.
fn read_light(engine: EngineCall, id: u64) -> Result<LightRead> {
    let node = engine("node.get", &json!({"id": id, "fields": ["name", "type", "absoluteBounds", "visible"]}))?;
    let kids: Vec<u64> = node["children"].as_array().map(|a| a.iter().filter_map(|c| c["id"].as_u64()).collect()).unwrap_or_default();
    Ok((
        node["name"].as_str().unwrap_or_default().to_string(),
        node["type"].as_str().unwrap_or_default().to_string(),
        bounds_of(&node),
        kids,
        node["visible"].as_bool().unwrap_or(true),
    ))
}

/// The frame variant and twin-frame name implied by a dial frame's name:
/// `S01_ACTIVE` <-> `S01_AOD`; anything else is `other` with no expected twin.
fn variant_of(name: &str) -> (&'static str, Option<String>) {
    if let Some(base) = name.strip_suffix("_ACTIVE") {
        ("active", Some(format!("{base}_AOD")))
    } else if let Some(base) = name.strip_suffix("_AOD") {
        ("aod", Some(format!("{base}_ACTIVE")))
    } else {
        ("other", None)
    }
}

/// Whether a page-scan candidate name is a dial frame name (`S<something>_ACTIVE`
/// — AOD twins are discovered through their active partner's name, and a lone
/// `_AOD` frame with no active partner is reported on its own scan pass below).
fn is_dial_frame_name(name: &str) -> bool {
    let base = name.strip_suffix("_ACTIVE").or_else(|| name.strip_suffix("_AOD"));
    base.is_some_and(|base| base.len() > 1 && base.starts_with('S'))
}

/// Discovers the frames to check: the selected FRAMEs (any name — the user
/// picked them; non-FRAME selections are counted and skipped), or — with no
/// selection — every `S*_ACTIVE`/`S*_AOD` FRAME on the current page via a
/// FRAME-filtered `node.find` (type filter applies before the limit, so
/// unrelated layers cannot crowd dial frames out; a reported `total` beyond
/// what came back flags the discovery itself truncated).
fn discover_roots(engine: EngineCall, selection: &[u64]) -> Result<(Vec<RootInfo>, bool, usize)> {
    if !selection.is_empty() {
        let mut roots = Vec::new();
        let mut skipped_non_frame = 0;
        for &id in selection {
            let (name, ty, bounds, kids, visible) = read_light(engine, id)?;
            if ty == "FRAME" {
                roots.push(RootInfo { id, name, bounds, kids, visible });
            } else {
                skipped_non_frame += 1;
            }
        }
        return Ok((roots, false, skipped_non_frame));
    }
    let found = engine("node.find", &json!({"type": "FRAME", "limit": MAX_LAYERS}))?;
    let ids: Vec<u64> = found["ids"].as_array().map(|a| a.iter().filter_map(Value::as_u64).collect()).unwrap_or_default();
    let discovery_truncated = found["total"].as_u64().is_some_and(|total| total > ids.len() as u64);
    let mut roots = Vec::new();
    for id in ids {
        let (name, ty, bounds, kids, visible) = read_light(engine, id)?;
        if ty == "FRAME" && is_dial_frame_name(&name) {
            roots.push(RootInfo { id, name, bounds, kids, visible });
        }
    }
    Ok((roots, discovery_truncated, 0))
}

/// Walks one frame's layers depth-first with targeted light reads, until the
/// run-wide layer budget fills (`truncated`), returning whether the walk
/// *completed* (`inside` off, or a budget cut, is not an examined frame).
/// Visibility is effective visibility: a layer under a hidden ancestor paints
/// nothing (the renderer stops at hidden parents), so it carries the AND of
/// the whole chain — overflow checks skip it, presence checks still see it.
fn collect_layers(engine: EngineCall, root: &RootInfo, inside: bool, budget: &mut usize, truncated: &mut bool) -> Result<(Vec<LayerInfo>, bool)> {
    let mut layers = Vec::new();
    if !inside {
        return Ok((layers, false));
    }
    let mut seen: HashSet<u64> = HashSet::from([root.id]);
    let mut stack: Vec<(u64, bool)> = root.kids.iter().rev().map(|&id| (id, root.visible)).collect();
    let mut complete = true;
    while let Some((id, parent_visible)) = stack.pop() {
        if !seen.insert(id) {
            continue;
        }
        if *budget == 0 {
            *truncated = true;
            complete = false;
            break;
        }
        *budget -= 1;
        let (name, ty, bounds, kids, visible) = read_light(engine, id)?;
        let effective_visible = parent_visible && visible;
        let rel = match (root.bounds, bounds) {
            (Some((fx, fy, _, _)), Some((x, y, w, h))) => Some((x - fx, y - fy, w, h)),
            _ => None,
        };
        layers.push(LayerInfo { name, ty, bounds: rel, visible: effective_visible });
        stack.extend(kids.iter().rev().map(|&kid| (kid, effective_visible)));
    }
    Ok((layers, complete))
}

/// The farthest corner radius of a frame-relative box from the dial centre —
/// the audit's overflow metric over the (possibly rotated) box's corners.
fn corner_reach(bounds: Bounds, centre: (f64, f64)) -> f64 {
    let (x, y, w, h) = bounds;
    [(x, y), (x + w, y), (x, y + h), (x + w, y + h)].iter().map(|&(px, py)| (px - centre.0).hypot(py - centre.1)).fold(0.0, f64::max)
}

/// Whether a name belongs to dial furniture that reaches past r205 by design
/// (ticks, batons, tracks, hands) — reported aggregated, not per element.
fn is_furniture(name: &str) -> bool {
    name.starts_with("mtick_") || name.starts_with("idx_") || name.starts_with("h24_tick_") || name.starts_with("hand_") || name.contains("track")
}

/// Names joined for a check detail, capped so one log line stays one line.
fn name_list(names: &[String]) -> String {
    let shown: Vec<&str> = names.iter().take(8).map(String::as_str).collect();
    let mut text = shown.join(", ");
    if names.len() > shown.len() {
        text.push_str(&format!(" (+{} more)", names.len() - shown.len()));
    }
    text
}

/// The checks for one frame: size, AOD twin, dial overflow (fail/warn bands),
/// hand presence, baton presence. Layer-dependent checks are `skipped` (not
/// pass/fail) when the frame's layers were not examined — children off, or the
/// walk cut short by the layer budget: partial never reads as success.
fn frame_checks(root: &RootInfo, layers: &[LayerInfo], twin_present: bool, variant: &str, examined: bool) -> Vec<Check> {
    let mut checks = Vec::new();
    let size_ok = matches!(root.bounds, Some((_, _, w, h)) if w == DIAL_SIZE && h == DIAL_SIZE);
    checks.push(if size_ok {
        Check { id: "size", status: "pass", detail: format!("{} is 466x466", root.name) }
    } else {
        let detail = match root.bounds {
            Some((_, _, w, h)) => format!("{} is {w}x{h}, not 466x466", root.name),
            None => format!("{} has no readable bounds", root.name),
        };
        Check { id: "size", status: "warn", detail }
    });
    if variant != "other" {
        checks.push(if twin_present {
            Check { id: "aod-twin", status: "pass", detail: format!("{} has its AOD twin", root.name) }
        } else {
            Check {
                id: "aod-twin",
                status: "warn",
                detail: format!("{} has no {} twin among the discovered frames", root.name, if variant == "active" { "_AOD" } else { "_ACTIVE" }),
            }
        });
    }
    let centre = root.bounds.map(|(_, _, w, h)| (w / 2.0, h / 2.0));
    let mut fails: Vec<String> = Vec::new();
    let mut warns: Vec<String> = Vec::new();
    let mut furniture: Vec<(f64, String)> = Vec::new();
    if let Some(centre) = centre {
        for layer in layers {
            if !layer.visible || layer.name.starts_with("bg_") {
                continue;
            }
            let Some(bounds) = layer.bounds else { continue };
            let reach = corner_reach(bounds, centre);
            if layer.ty == "TEXT" {
                if reach > DIAL_CONTENT_R + 16.0 {
                    warns.push(format!("{} r={reach:.1}", layer.name));
                }
                continue;
            }
            if layer.name.starts_with("prog_") || layer.name.contains("_prog") || layer.name.contains("_arc") {
                continue;
            }
            if reach > DIAL_R {
                fails.push(format!("{} r={reach:.1}", layer.name));
            } else if reach > DIAL_CONTENT_R {
                if is_furniture(&layer.name) {
                    furniture.push((reach, layer.name.clone()));
                } else {
                    warns.push(format!("{} r={reach:.1}", layer.name));
                }
            }
        }
    }
    checks.push(if !examined {
        Check { id: "overflow-fail", status: "skipped", detail: "not examined (children off or layer cap reached)".to_string() }
    } else if fails.is_empty() {
        Check { id: "overflow-fail", status: "pass", detail: format!("no element past r{DIAL_R:.0}") }
    } else {
        let names: Vec<String> = fails.clone();
        Check { id: "overflow-fail", status: "fail", detail: format!("{} element(s) past r{DIAL_R:.0}: {}", fails.len(), name_list(&names)) }
    });
    if let Some((max_reach, max_name)) = furniture.iter().max_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal)) {
        warns.push(format!("dial furniture past r{DIAL_CONTENT_R:.0}: {} element(s) (max r={max_reach:.1}: {max_name})", furniture.len()));
    }
    checks.push(if !examined {
        Check { id: "overflow-warn", status: "skipped", detail: "not examined (children off or layer cap reached)".to_string() }
    } else if warns.is_empty() {
        Check { id: "overflow-warn", status: "pass", detail: format!("nothing past r{DIAL_CONTENT_R:.0}") }
    } else {
        Check { id: "overflow-warn", status: "warn", detail: name_list(&warns) }
    });
    let has_hand = layers.iter().any(|l| l.name.starts_with("hand_"));
    checks.push(if !examined {
        Check { id: "hands", status: "skipped", detail: "not examined (children off or layer cap reached)".to_string() }
    } else if has_hand {
        Check { id: "hands", status: "pass", detail: "hand_* layers present".to_string() }
    } else {
        Check { id: "hands", status: "warn", detail: "no hand_* layer found".to_string() }
    });
    let has_idx = layers.iter().any(|l| l.name.starts_with("idx_"));
    checks.push(if !examined {
        Check { id: "batons", status: "skipped", detail: "not examined (children off or layer cap reached)".to_string() }
    } else if has_idx {
        Check { id: "batons", status: "pass", detail: "idx_* layers present".to_string() }
    } else {
        Check { id: "batons", status: "warn", detail: "no idx_* layer found".to_string() }
    });
    checks
}

fn collect(engine: EngineCall, selection: &[u64], inside: bool) -> Result<(Vec<FrameReport>, bool, usize)> {
    let (roots, mut truncated, skipped_non_frame) = discover_roots(engine, selection)?;
    if roots.is_empty() {
        return Err(if truncated {
            "No dial frame found within the capped discovery scan — dial frames may exist past the limit; select a frame directly".into()
        } else {
            "No dial frame selected or found on this page — select a dial frame, or use S*_ACTIVE frames".into()
        });
    }
    let names: HashSet<&str> = roots.iter().map(|root| root.name.as_str()).collect();
    let mut budget = MAX_LAYERS;
    let mut frames = Vec::new();
    for root in &roots {
        let (variant, twin) = variant_of(&root.name);
        let twin_present = twin.as_deref().is_some_and(|t| names.contains(t));
        let (layers, examined) = collect_layers(engine, root, inside, &mut budget, &mut truncated)?;
        let checks = frame_checks(root, &layers, twin_present, variant, examined);
        frames.push((root.clone(), checks, twin_present));
    }
    Ok((frames, truncated, skipped_non_frame))
}

impl Clone for RootInfo {
    fn clone(&self) -> Self {
        RootInfo { id: self.id, name: self.name.clone(), bounds: self.bounds, kids: self.kids.clone(), visible: self.visible }
    }
}

/// Detail log lines must stay under the sandbox log caps (1,000 lines, 8 KiB per
/// line, 1 MiB total — breaching any aborts the run before notify/result): emit
/// at most this many check lines, then one disclosure line naming how many were
/// omitted. The full detail always survives in the result JSON.
const MAX_CHECK_LOG_LINES: usize = 900;
/// Per-line byte cap for log output (sandbox limit is 8 KiB/line).
const MAX_LOG_LINE_BYTES: usize = 8000;
/// Cumulative log-byte budget for detail lines (sandbox total is 1 MiB; the
/// disclosure line gets the reserved tail below).
const MAX_LOG_TOTAL_BYTES: usize = 512 * 1024;
const LOG_DISCLOSURE_RESERVE: usize = 128;

/// Truncates one log line to `max` bytes at a UTF-8 character boundary, with an
/// ellipsis when cut. Frame names may be truncated *in the log only* — the
/// result JSON always carries the full name.
fn truncate_log_line(line: &str, max: usize) -> String {
    if line.len() <= max {
        return line.to_string();
    }
    let cut = line.floor_char_boundary(max.saturating_sub(3));
    format!("{}…", &line[..cut])
}

/// Builds the per-check log lines for a run, capped in count *and* bytes:
/// detail lines first, then the partial-manifest line, then (when anything was
/// omitted) one disclosure line — at most `MAX_CHECK_LOG_LINES + 1` lines and
/// at most `MAX_LOG_TOTAL_BYTES` bytes in total.
fn check_log_lines(frames: &[FrameReport], truncated: bool) -> Vec<String> {
    let mut lines = Vec::new();
    let mut omitted = 0usize;
    let mut bytes = 0usize;
    let push = |line: String, lines: &mut Vec<String>, omitted: &mut usize, bytes: &mut usize| {
        let line = truncate_log_line(&line, MAX_LOG_LINE_BYTES);
        if lines.len() < MAX_CHECK_LOG_LINES && *bytes + line.len() <= MAX_LOG_TOTAL_BYTES - LOG_DISCLOSURE_RESERVE {
            *bytes += line.len();
            lines.push(line);
        } else {
            *omitted += 1;
        }
    };
    for (root, checks, _) in frames {
        for check in checks {
            push(format!("watchface-check: {} {} [{}] {}", root.name, check.id, check.status, check.detail), &mut lines, &mut omitted, &mut bytes);
        }
    }
    if truncated {
        push(
            "watchface-check: partial — discovery or layer cap reached; results may be incomplete".to_string(),
            &mut lines,
            &mut omitted,
            &mut bytes,
        );
    }
    if omitted > 0 {
        lines.push(format!("watchface-check: …and {omitted} more check line(s) not logged (full detail in the result JSON)"));
    }
    lines
}

fn run_with(engine: EngineCall, selection: &[u64], inside: bool) -> Result<Value> {
    let (frames, truncated, skipped_non_frame) = collect(engine, selection, inside)?;
    let mut fails = 0usize;
    let mut warns = 0usize;
    let mut frame_values = Vec::new();
    for line in check_log_lines(&frames, truncated) {
        log(&line);
    }
    for (root, checks, twin_present) in &frames {
        for check in checks {
            match check.status {
                "fail" => fails += 1,
                "warn" => warns += 1,
                _ => {}
            }
        }
        frame_values.push(json!({
            "name": root.name,
            "width": root.bounds.map(|b| b.2),
            "height": root.bounds.map(|b| b.3),
            "variant": variant_of(&root.name).0,
            "aodTwin": twin_present,
            "checks": checks.iter().map(|c| json!({"id": c.id, "status": c.status, "detail": c.detail})).collect::<Vec<_>>(),
        }));
    }
    let partial_note = if truncated { " — partial: discovery or layer cap reached" } else { "" };
    let skipped_note = if skipped_non_frame > 0 { format!(" ({skipped_non_frame} non-frame selection(s) skipped)") } else { String::new() };
    notify(&format!("Watchface check: {} frame(s), {} fail(s), {} warning(s){partial_note}{skipped_note}", frames.len(), fails, warns));
    Ok(json!({
        "frames": frame_values,
        "fails": fails,
        "warnings": warns,
        "truncated": truncated,
        "skippedNonFrame": skipped_non_frame,
    }))
}

fn run(input: Input) -> Result<Value> {
    let inside = input.bool("children").unwrap_or(true);
    run_with(engine_call, &input.selection, inside)
}

entry!(run);

#[cfg(test)]
mod tests {
    use super::EngineCall;
    use figcraft_plugin_sdk::{Result, Value};
    use std::collections::HashMap;
    use std::sync::Mutex;

    /// Serializes the tests: they share the one fake document.
    static TEST_LOCK: Mutex<()> = Mutex::new(());

    fn test_lock() -> std::sync::MutexGuard<'static, ()> {
        match TEST_LOCK.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    type FakeNode = (String, String, (f64, f64, f64, f64));

    static FAKE_NODES: std::sync::LazyLock<Mutex<HashMap<u64, FakeNode>>> = std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));
    static FAKE_KIDS: std::sync::LazyLock<Mutex<HashMap<u64, Vec<u64>>>> = std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));
    /// Extra `node.get` reply fields per layer (visibility fixtures), merged
    /// into that layer's reply object.
    static FAKE_EXTRAS: std::sync::LazyLock<Mutex<HashMap<u64, Value>>> = std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));

    fn fake_seed(mode: u8) {
        let mut nodes: HashMap<u64, FakeNode> = HashMap::new();
        let mut kids: HashMap<u64, Vec<u64>> = HashMap::new();
        let mut extras: HashMap<u64, Value> = HashMap::new();
        nodes.insert(77, ("Watch A".to_string(), "PAGE".to_string(), (0.0, 0.0, 0.0, 0.0)));
        // Frame-local coordinates below are absolute already offset by the frame
        // origin (100,200): frame 60 at (100,200,466,466), centre (333,433).
        match mode {
            1 => {
                // Overflow: one rect parked in the corner (rel 0,0,30,30).
                nodes.insert(60, ("S01_ACTIVE".to_string(), "FRAME".to_string(), (100.0, 200.0, 466.0, 466.0)));
                nodes.insert(70, ("S01_AOD".to_string(), "FRAME".to_string(), (700.0, 200.0, 466.0, 466.0)));
                nodes.insert(61, ("comp_steps".to_string(), "RECTANGLE".to_string(), (100.0, 200.0, 30.0, 30.0)));
                nodes.insert(62, ("hand_hour".to_string(), "RECTANGLE".to_string(), (320.0, 280.0, 10.0, 120.0)));
                nodes.insert(63, ("idx_12".to_string(), "RECTANGLE".to_string(), (328.0, 220.0, 10.0, 20.0)));
                kids.insert(77, vec![60, 70]);
                kids.insert(60, vec![61, 62, 63]);
            }
            2 => {
                // Hidden group 70 holding a corner rect that would overflow if shown.
                nodes.insert(60, ("S01_ACTIVE".to_string(), "FRAME".to_string(), (100.0, 200.0, 466.0, 466.0)));
                nodes.insert(70, ("cluster".to_string(), "GROUP".to_string(), (110.0, 210.0, 50.0, 50.0)));
                nodes.insert(71, ("comp_steps".to_string(), "RECTANGLE".to_string(), (100.0, 200.0, 30.0, 30.0)));
                nodes.insert(62, ("hand_hour".to_string(), "RECTANGLE".to_string(), (320.0, 280.0, 10.0, 120.0)));
                kids.insert(77, vec![60]);
                kids.insert(60, vec![70, 62]);
                kids.insert(70, vec![71]);
                extras.insert(70, figcraft_plugin_sdk::json!({"visible": false}));
            }
            3 => {
                // 200 sibling dial frames (log-cap fixture): ids 1000..1200.
                for id in 1000..1200u64 {
                    nodes.insert(id, (format!("S{}_ACTIVE", id - 999), "FRAME".to_string(), (0.0, 0.0, 466.0, 466.0)));
                }
                kids.insert(77, (1000..1200).collect());
            }
            _ => {
                // Clean dial: bg (exempt), hands, a baton near the rim, text.
                nodes.insert(60, ("S01_ACTIVE".to_string(), "FRAME".to_string(), (100.0, 200.0, 466.0, 466.0)));
                nodes.insert(70, ("S01_AOD".to_string(), "FRAME".to_string(), (700.0, 200.0, 466.0, 466.0)));
                nodes.insert(61, ("bg_dial".to_string(), "FRAME".to_string(), (108.0, 208.0, 450.0, 451.0)));
                nodes.insert(62, ("hand_hour".to_string(), "RECTANGLE".to_string(), (320.0, 280.0, 10.0, 120.0)));
                nodes.insert(63, ("hand_minute".to_string(), "RECTANGLE".to_string(), (326.0, 240.0, 8.0, 160.0)));
                nodes.insert(64, ("idx_12".to_string(), "RECTANGLE".to_string(), (328.0, 220.0, 10.0, 20.0)));
                nodes.insert(65, ("time_hr".to_string(), "TEXT".to_string(), (300.0, 500.0, 60.0, 20.0)));
                kids.insert(77, vec![60, 70]);
                kids.insert(60, vec![61, 62, 63, 64, 65]);
            }
        }
        if let Ok(mut guard) = FAKE_NODES.lock() {
            *guard = nodes
        }
        if let Ok(mut guard) = FAKE_KIDS.lock() {
            *guard = kids
        }
        if let Ok(mut guard) = FAKE_EXTRAS.lock() {
            *guard = extras
        }
    }

    fn fake_engine(command: &str, params: &Value) -> Result<Value> {
        match command {
            "node.find" => {
                let kids = FAKE_KIDS.lock().map(|g| g.clone()).unwrap_or_default();
                let nodes = FAKE_NODES.lock().map(|g| g.clone()).unwrap_or_default();
                let type_filter = params.get("type").and_then(Value::as_str).map(|s| s.to_lowercase());
                let mut found = Vec::new();
                let mut stack: Vec<u64> = kids.get(&77).cloned().unwrap_or_default().into_iter().rev().collect();
                let mut seen = std::collections::HashSet::new();
                while let Some(id) = stack.pop() {
                    if !seen.insert(id) {
                        continue;
                    }
                    if let Some(grandkids) = kids.get(&id) {
                        stack.extend(grandkids.iter().rev().copied());
                    }
                    let type_ok = type_filter.as_ref().is_none_or(|want| nodes.get(&id).is_some_and(|(_, ty, _)| ty.to_lowercase() == *want));
                    if type_ok {
                        found.push(id);
                    }
                }
                let limit = params.get("limit").and_then(Value::as_u64).unwrap_or(100) as usize;
                Ok(figcraft_plugin_sdk::json!({"ids": found.iter().take(limit).collect::<Vec<_>>(), "total": found.len()}))
            }
            "node.get" => {
                let id = params["id"].as_u64().unwrap_or_default();
                let found = FAKE_NODES.lock().map(|g| g.get(&id).cloned()).unwrap_or_default();
                let kids = FAKE_KIDS.lock().map(|g| g.get(&id).cloned().unwrap_or_default()).unwrap_or_default();
                match found {
                    Some((name, ty, (x, y, w, h))) => {
                        let mut reply = figcraft_plugin_sdk::json!({
                            "id": id, "name": name, "type": ty, "visible": true,
                            "absoluteBounds": {"x": x, "y": y, "width": w, "height": h},
                            "children": kids.iter().map(|k| figcraft_plugin_sdk::json!({"id": k})).collect::<Vec<_>>(),
                        });
                        if let Ok(guard) = FAKE_EXTRAS.lock()
                            && let Some(extra) = guard.get(&id).and_then(Value::as_object)
                        {
                            for (key, value) in extra {
                                reply[key] = value.clone();
                            }
                        }
                        Ok(reply)
                    }
                    None => Ok(Value::Null),
                }
            }
            _ => Err("unexpected command".into()),
        }
    }

    fn run_fake(engine: EngineCall, selection: &[u64], inside: bool) -> Value {
        super::run_with(engine, selection, inside).expect("the fake run should answer")
    }

    fn check<'a>(frame: &'a Value, id: &str) -> &'a Value {
        frame["checks"].as_array().expect("checks array").iter().find(|c| c["id"] == id).expect("check present")
    }

    #[test]
    fn a_clean_dial_passes_with_its_twin() {
        let _guard = test_lock();
        fake_seed(0);
        let result = run_fake(fake_engine, &[60, 70], true);
        assert_eq!(result["frames"].as_array().map(Vec::len), Some(2));
        let frame = &result["frames"][0];
        assert_eq!(check(frame, "size")["status"], "pass");
        assert_eq!(check(frame, "aod-twin")["status"], "pass");
        assert_eq!(check(frame, "overflow-fail")["status"], "pass", "bg corners are exempt, the rest sit inside r219");
        assert_eq!(check(frame, "hands")["status"], "pass");
        assert_eq!(check(frame, "batons")["status"], "pass");
        assert_eq!(result["fails"].as_u64(), Some(0));
    }

    #[test]
    fn a_corner_layer_fails_the_overflow_check() {
        let _guard = test_lock();
        fake_seed(1);
        let result = run_fake(fake_engine, &[60], true);
        let frame = &result["frames"][0];
        let overflow = check(frame, "overflow-fail");
        assert_eq!(overflow["status"], "fail");
        assert!(overflow["detail"].as_str().expect("detail").contains("comp_steps"), "the corner layer is named: {}", overflow["detail"]);
        assert_eq!(result["fails"].as_u64(), Some(1));
    }

    #[test]
    fn a_missing_aod_twin_warns() {
        let _guard = test_lock();
        fake_seed(0);
        let result = run_fake(fake_engine, &[60], true);
        let frame = &result["frames"][0];
        assert_eq!(frame["variant"], "active");
        assert_eq!(check(frame, "aod-twin")["status"], "warn", "selecting only the active frame discovers no twin");
        assert!(result["warnings"].as_u64().unwrap_or(0) >= 1);
    }

    #[test]
    fn a_hidden_group_suppresses_its_child_overflow() {
        let _guard = test_lock();
        fake_seed(2);
        let result = run_fake(fake_engine, &[60], true);
        let frame = &result["frames"][0];
        assert_eq!(check(frame, "overflow-fail")["status"], "pass", "the corner rect paints nothing under a hidden group");
    }

    #[test]
    fn children_off_marks_layer_checks_skipped_not_missing() {
        let _guard = test_lock();
        fake_seed(0);
        let result = run_fake(fake_engine, &[60, 70], false);
        let frame = &result["frames"][0];
        assert_eq!(check(frame, "size")["status"], "pass", "size still examined");
        assert_eq!(check(frame, "aod-twin")["status"], "pass", "twin still examined");
        for id in ["overflow-fail", "overflow-warn", "hands", "batons"] {
            assert_eq!(check(frame, id)["status"], "skipped", "{id} must not pass/miss on unexamined layers");
        }
        assert_eq!(result["fails"].as_u64(), Some(0));
        assert_eq!(result["warnings"].as_u64(), Some(0));
    }

    #[test]
    fn many_frames_stay_under_the_log_cap_with_full_result() {
        let _guard = test_lock();
        fake_seed(3);
        let selection: Vec<u64> = (1000..1200).collect();
        let result = run_fake(fake_engine, &selection, true);
        assert_eq!(result["frames"].as_array().map(Vec::len), Some(200), "result JSON keeps every frame and check");
        let lines = super::check_log_lines(
            &result["frames"]
                .as_array()
                .expect("frames array")
                .iter()
                .map(|f| {
                    (
                        super::RootInfo { id: 0, name: f["name"].as_str().expect("name").to_string(), bounds: None, kids: Vec::new(), visible: true },
                        f["checks"]
                            .as_array()
                            .expect("checks array")
                            .iter()
                            .map(|c| super::Check {
                                id: match c["id"].as_str() {
                                    Some("size") => "size",
                                    Some("aod-twin") => "aod-twin",
                                    Some("overflow-fail") => "overflow-fail",
                                    Some("overflow-warn") => "overflow-warn",
                                    Some("hands") => "hands",
                                    _ => "batons",
                                },
                                status: match c["status"].as_str() {
                                    Some("fail") => "fail",
                                    Some("warn") => "warn",
                                    Some("skipped") => "skipped",
                                    _ => "pass",
                                },
                                detail: c["detail"].as_str().expect("detail").to_string(),
                            })
                            .collect(),
                        false,
                    )
                })
                .collect::<Vec<_>>(),
            false,
        );
        assert!(lines.len() <= 901, "log lines capped under the sandbox limit: {}", lines.len());
        assert!(lines.iter().map(String::len).sum::<usize>() <= super::MAX_LOG_TOTAL_BYTES, "log bytes capped under the sandbox total");
        assert!(lines.last().expect("disclosure line").contains("not logged"), "omitted detail is disclosed: {}", lines.last().expect("last line"));
    }

    #[test]
    fn a_four_thousand_character_frame_name_stays_under_every_log_cap() {
        let long_name = "N".repeat(4096);
        let frames = vec![(
            super::RootInfo { id: 1, name: long_name.clone(), bounds: None, kids: Vec::new(), visible: true },
            vec![super::Check { id: "size", status: "warn", detail: format!("{long_name} is 1x2, not 466x466") }],
            false,
        )];
        let lines = super::check_log_lines(&frames, false);
        assert_eq!(lines.len(), 1);
        assert!(lines[0].len() <= super::MAX_LOG_LINE_BYTES, "one line, {} bytes", lines[0].len());
        assert!(lines[0].ends_with('…'), "truncated with ellipsis");
    }
}
