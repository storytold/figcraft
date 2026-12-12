//! Dial slices: writes the handoff slice manifest (`MANIFEST.json`, through the
//! host's own Save dialog) for the selected dial frame(s) — or, with no selection,
//! for every `S*_ACTIVE` / `S*_AOD` frame on the current page.
//!
//! The manifest is the production pipeline's Step-4 bridge (one record per slice:
//! intended `A100_xxx` file -> layer -> Theme Studio role -> frame-relative
//! *local* bounds, plus center offsets and, for hands, a pivot candidate). The
//! host exposes no tight/export bounds to plugins, so placements here are the
//! layer's local box — a tight-crop PNG can sit a stroke/shadow margin away
//! (see the README). It exports no PNGs and renames nothing: the PNG slices
//! themselves are exported from FigCraft by hand, following this manifest.

use figcraft_plugin_sdk::{Input, Result, Value, call, entry, json, notify, save_file};
use std::collections::HashSet;

/// Layers listed in one manifest, at most (the other examples' limit).
const MAX_LAYERS: usize = 10_000;

/// A layer's local box as `node.get` reports it (`absoluteBounds`): (x, y, width,
/// height) in page coordinates of the transformed local box — frame-relative
/// positions are plain differences, but this is *not* the tight painted/export
/// area (outside strokes and shadows paint beyond it), so a tight-crop PNG can
/// sit a stroke/shadow margin away from these numbers.
type Bounds = (f64, f64, f64, f64);

/// One `node.get` as this plugin reads it: (name, type, local bounds, child ids).
type NodeRead = (String, String, Option<Bounds>, Vec<u64>);

/// One engine command call, as a function: the real host call in production, a
/// fake in tests.
type EngineCall = fn(&str, &Value) -> Result<Value>;

/// The host Save dialog, as a function (real `save_file` in production, a capture
/// in tests).
type SaveCall = fn(&str, &str, &[u8]) -> Result<()>;

/// One frame discovered for the manifest, before its layers are walked.
struct RootInfo {
    id: u64,
    name: String,
    bounds: Option<Bounds>,
    kids: Vec<u64>,
}

/// One listed layer, local bounds already frame-relative.
struct LayerData {
    name: String,
    ty: String,
    bounds: Option<Bounds>,
}

/// One manifest frame entry.
struct FrameData {
    name: String,
    width: Option<f64>,
    height: Option<f64>,
    variant: &'static str,
    aod_twin: bool,
    layers: Vec<LayerData>,
}

fn engine_call(command: &str, params: &Value) -> Result<Value> {
    call(command, params)
}

fn save_with(name: &str, mime: &str, data: &[u8]) -> Result<()> {
    save_file(name, mime, data)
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

/// One targeted read: name, type and local bounds ride along in a single
/// `node.get`, whose children ids (always serialized at this depth) drive the
/// walk — no single devouring read of a whole frame.
fn read_node(engine: EngineCall, id: u64) -> Result<NodeRead> {
    let node = engine("node.get", &json!({"id": id, "fields": ["name", "type", "absoluteBounds"]}))?;
    let kids: Vec<u64> = node["children"].as_array().map(|a| a.iter().filter_map(|c| c["id"].as_u64()).collect()).unwrap_or_default();
    Ok((node["name"].as_str().unwrap_or_default().to_string(), node["type"].as_str().unwrap_or_default().to_string(), bounds_of(&node), kids))
}

/// The pipeline role of a layer name, by the team's naming-convention prefix
/// (`bg_/time_/date_/comp_/hand_/aod_/label_`); anything else is unclassified —
/// listed, never silently dropped.
fn role_of(name: &str) -> &'static str {
    match name.split('_').next() {
        Some("bg") => "background",
        Some("time") => "time",
        Some("date") => "date",
        Some("comp") => "complication",
        Some("hand") => "hand",
        Some("aod") => "aod",
        Some("label") => "label",
        _ => "unclassified",
    }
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
/// or `S<something>_AOD`).
fn is_dial_frame_name(name: &str) -> bool {
    let base = name.strip_suffix("_ACTIVE").or_else(|| name.strip_suffix("_AOD"));
    base.is_some_and(|base| base.len() > 1 && base.starts_with('S'))
}

/// A layer name as a slice-file stem: alphanumerics, `-` and `_` kept, everything
/// else folded to `_` (never empty).
fn file_stem(name: &str) -> String {
    let stem: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
    let stem = stem.trim_matches('_');
    if stem.is_empty() { "layer".to_string() } else { stem.to_string() }
}

/// Discovers the frames the manifest covers: the selected FRAMEs (any name —
/// the user picked them), or — with no selection — every `S*_ACTIVE`/`S*_AOD`
/// FRAME on the current page (one bounded `node.find` plus a targeted read per
/// candidate). The find is type-filtered *before* its limit (`type: "FRAME"`),
/// so unrelated layers cannot crowd dial frames out of the returned ids; when
/// the reported `total` still exceeds what came back, discovery itself
/// overflowed — flagged so the manifest never claims completeness it did not
/// earn. Non-FRAME selections are counted in the third return value and never
/// become frames (a lone hand rectangle would otherwise mint a sliceless frame
/// entry and silently consume slice numbers in a mixed selection).
fn discover_roots(engine: EngineCall, selection: &[u64]) -> Result<(Vec<RootInfo>, bool, usize)> {
    if !selection.is_empty() {
        let mut roots = Vec::new();
        let mut skipped_non_frame = 0;
        for &id in selection {
            let (name, ty, bounds, kids) = read_node(engine, id)?;
            if ty == "FRAME" {
                roots.push(RootInfo { id, name, bounds, kids });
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
        let (name, ty, bounds, kids) = read_node(engine, id)?;
        if ty == "FRAME" && is_dial_frame_name(&name) {
            roots.push(RootInfo { id, name, bounds, kids });
        }
    }
    Ok((roots, discovery_truncated, 0))
}

/// Walks one frame's layers depth-first (targeted read per layer), frame-relative
/// bounds, until the run-wide layer budget fills (`truncated`).
fn collect_layers(
    engine: EngineCall,
    root: &RootInfo,
    root_id: u64,
    inside: bool,
    budget: &mut usize,
    truncated: &mut bool,
) -> Result<Vec<LayerData>> {
    let mut layers = Vec::new();
    if !inside {
        return Ok(layers);
    }
    let mut seen: HashSet<u64> = HashSet::from([root_id]);
    let mut stack: Vec<u64> = root.kids.iter().rev().copied().collect();
    while let Some(id) = stack.pop() {
        if !seen.insert(id) {
            continue;
        }
        if *budget == 0 {
            *truncated = true;
            break;
        }
        *budget -= 1;
        let (name, ty, bounds, kids) = read_node(engine, id)?;
        let rel = match (root.bounds, bounds) {
            (Some((fx, fy, _, _)), Some((x, y, w, h))) => Some((x - fx, y - fy, w, h)),
            _ => None,
        };
        layers.push(LayerData { name, ty, bounds: rel });
        stack.extend(kids.iter().rev().copied());
    }
    Ok(layers)
}

/// Builds the frames (with layers) the manifest lists, whether the walk or the
/// discovery truncated, and how many selected non-FRAMEs were skipped.
fn collect(engine: EngineCall, selection: &[u64], inside: bool) -> Result<(Vec<FrameData>, bool, usize)> {
    let (roots, mut truncated, skipped_non_frame) = discover_roots(engine, selection)?;
    if roots.is_empty() {
        return Err("No dial frame selected or found on this page — select a dial frame, or use S*_ACTIVE/S*_AOD frames".into());
    }
    let names: HashSet<&str> = roots.iter().map(|root| root.name.as_str()).collect();
    let mut budget = MAX_LAYERS;
    let mut frames = Vec::new();
    for root in &roots {
        let root_id = root.id;
        let (variant, twin) = variant_of(&root.name);
        let aod_twin = twin.is_some_and(|twin| names.contains(twin.as_str()));
        let layers = collect_layers(engine, root, root_id, inside, &mut budget, &mut truncated)?;
        frames.push(FrameData {
            name: root.name.clone(),
            width: root.bounds.map(|b| b.2),
            height: root.bounds.map(|b| b.3),
            variant,
            aod_twin,
            layers,
        });
    }
    Ok((frames, truncated, skipped_non_frame))
}

/// The manifest as JSON — the schema is documented in this plugin's README.
fn manifest_json(frames: &[FrameData], truncated: bool) -> Value {
    let mut sequence = 0u32;
    let frame_values: Vec<Value> = frames
        .iter()
        .map(|frame| {
            let layers: Vec<Value> = frame
                .layers
                .iter()
                .map(|layer| {
                    sequence += 1;
                    let file = format!("A100_{sequence:03}_{}.png", file_stem(&layer.name));
                    let bounds = layer.bounds.map(|(x, y, w, h)| json!({"x": x, "y": y, "width": w, "height": h}));
                    let offset = match (layer.bounds, frame.width, frame.height) {
                        (Some((x, y, w, h)), Some(fw), Some(fh)) => {
                            json!({"dx": x + w / 2.0 - fw / 2.0, "dy": y + h / 2.0 - fh / 2.0})
                        }
                        _ => Value::Null,
                    };
                    let pivot = match layer.bounds {
                        Some((x, y, w, h)) if role_of(&layer.name) == "hand" => json!({"x": x + w / 2.0, "y": y + h / 2.0}),
                        _ => Value::Null,
                    };
                    json!({
                        "file": file,
                        "layer": layer.name,
                        "type": layer.ty,
                        "role": role_of(&layer.name),
                        "localBounds": bounds,
                        "offsetFromCenter": offset,
                        "pivotCandidate": pivot,
                    })
                })
                .collect();
            json!({
                "name": frame.name,
                "width": frame.width,
                "height": frame.height,
                "variant": frame.variant,
                "aodTwin": frame.aod_twin,
                "layers": layers,
            })
        })
        .collect();
    json!({
        "plugin": "dial-slices",
        "truncated": truncated,
        "frames": frame_values,
    })
}

fn run_with(engine: EngineCall, save: SaveCall, selection: &[u64], inside: bool) -> Result<Value> {
    let (frames, truncated, skipped_non_frame) = collect(engine, selection, inside)?;
    let total: usize = frames.iter().map(|frame| frame.layers.len()).sum();
    let text = manifest_json(&frames, truncated).to_string();
    save("MANIFEST.json", "application/json", text.as_bytes())?;
    let skipped_note = if skipped_non_frame > 0 { format!(" ({skipped_non_frame} non-frame selection(s) skipped)") } else { String::new() };
    notify(&format!("Exporting slice manifest for {} frame(s), {} layer(s){skipped_note}", frames.len(), total));
    Ok(json!({"frames": frames.len(), "layers": total, "truncated": truncated, "skippedNonFrame": skipped_non_frame}))
}

fn run(input: Input) -> Result<Value> {
    let inside = input.bool("children").unwrap_or(true);
    run_with(engine_call, save_with, &input.selection, inside)
}

entry!(run);

#[cfg(test)]
mod tests {
    use super::{EngineCall, SaveCall};
    use figcraft_plugin_sdk::{Result, Value};

    /// Serializes the tests: they share the one fake document and saved capture.
    static TEST_LOCK: Mutex<()> = Mutex::new(());

    fn test_lock() -> std::sync::MutexGuard<'static, ()> {
        match TEST_LOCK.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }
    use std::collections::HashMap;
    use std::sync::Mutex;

    type FakeNode = (String, String, (f64, f64, f64, f64));

    static FAKE_NODES: std::sync::LazyLock<Mutex<HashMap<u64, FakeNode>>> = std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));
    static FAKE_KIDS: std::sync::LazyLock<Mutex<HashMap<u64, Vec<u64>>>> = std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));
    static SAVED: Mutex<Option<(String, String, Vec<u8>)>> = Mutex::new(None);

    fn fake_seed(mode: u8) {
        let mut nodes: HashMap<u64, FakeNode> = HashMap::new();
        let mut kids: HashMap<u64, Vec<u64>> = HashMap::new();
        nodes.insert(77, ("Watch A".to_string(), "PAGE".to_string(), (0.0, 0.0, 0.0, 0.0)));
        match mode {
            1 => {
                // Page scan: an ACTIVE frame, its AOD twin, a non-dial frame and a
                // dial-named rectangle that is not a frame.
                nodes.insert(60, ("S01_ACTIVE".to_string(), "FRAME".to_string(), (100.0, 200.0, 466.0, 466.0)));
                nodes.insert(70, ("S01_AOD".to_string(), "FRAME".to_string(), (700.0, 200.0, 466.0, 466.0)));
                nodes.insert(80, ("Card".to_string(), "FRAME".to_string(), (1300.0, 200.0, 300.0, 300.0)));
                nodes.insert(90, ("S99_ACTIVE".to_string(), "RECTANGLE".to_string(), (1700.0, 200.0, 466.0, 466.0)));
                nodes.insert(61, ("bg_dial".to_string(), "FRAME".to_string(), (108.0, 208.0, 450.0, 451.0)));
                nodes.insert(71, ("aod_mark".to_string(), "RECTANGLE".to_string(), (708.0, 208.0, 100.0, 20.0)));
                kids.insert(77, vec![60, 70, 80, 90]);
                kids.insert(60, vec![61]);
                kids.insert(70, vec![71]);
            }
            2 => {
                // 10,050 unrelated rectangles before the AOD twin: an unfiltered
                // find would cap out below S01_AOD; the FRAME filter must not.
                nodes.insert(60, ("S01_ACTIVE".to_string(), "FRAME".to_string(), (100.0, 200.0, 466.0, 466.0)));
                nodes.insert(70, ("S01_AOD".to_string(), "FRAME".to_string(), (700.0, 200.0, 466.0, 466.0)));
                nodes.insert(61, ("bg_dial".to_string(), "FRAME".to_string(), (108.0, 208.0, 450.0, 451.0)));
                nodes.insert(71, ("aod_mark".to_string(), "RECTANGLE".to_string(), (708.0, 208.0, 100.0, 20.0)));
                let mut top: Vec<u64> = vec![60];
                for id in 1000..11050u64 {
                    nodes.insert(id, (format!("filler_{id}"), "RECTANGLE".to_string(), (0.0, 0.0, 10.0, 10.0)));
                    top.push(id);
                }
                top.push(70);
                kids.insert(77, top);
                kids.insert(60, vec![61]);
                kids.insert(70, vec![71]);
            }
            3 => {
                // Discovery overflow: 10,001 non-dial FRAMEs after S01_ACTIVE —
                // the FRAME-filtered total (10,002) exceeds the returned limit.
                nodes.insert(60, ("S01_ACTIVE".to_string(), "FRAME".to_string(), (100.0, 200.0, 466.0, 466.0)));
                nodes.insert(61, ("bg_dial".to_string(), "FRAME".to_string(), (108.0, 208.0, 450.0, 451.0)));
                let mut top: Vec<u64> = vec![60];
                for id in 30000..40001u64 {
                    nodes.insert(id, (format!("Card_{id}"), "FRAME".to_string(), (0.0, 0.0, 10.0, 10.0)));
                    top.push(id);
                }
                kids.insert(77, top);
                kids.insert(60, vec![61]);
            }
            4 => {
                // Mode 0 plus a stray GROUP (90) holding a rectangle (91), for
                // mixed-selection tests.
                nodes.insert(60, ("S01_ACTIVE".to_string(), "FRAME".to_string(), (100.0, 200.0, 466.0, 466.0)));
                nodes.insert(61, ("bg_dial".to_string(), "FRAME".to_string(), (108.0, 208.0, 450.0, 451.0)));
                nodes.insert(62, ("hand_hour".to_string(), "RECTANGLE".to_string(), (320.0, 180.0, 10.0, 120.0)));
                nodes.insert(63, ("comp_steps".to_string(), "TEXT".to_string(), (300.0, 350.0, 80.0, 20.0)));
                nodes.insert(64, ("scanline".to_string(), "RECTANGLE".to_string(), (100.0, 200.0, 466.0, 2.0)));
                nodes.insert(90, ("misc_group".to_string(), "GROUP".to_string(), (0.0, 0.0, 50.0, 50.0)));
                nodes.insert(91, ("stray_rect".to_string(), "RECTANGLE".to_string(), (0.0, 0.0, 10.0, 10.0)));
                kids.insert(77, vec![60, 90]);
                kids.insert(60, vec![61, 62, 63, 64]);
                kids.insert(90, vec![91]);
            }
            _ => {
                // The selected dial frame (mode 0).
                nodes.insert(60, ("S01_ACTIVE".to_string(), "FRAME".to_string(), (100.0, 200.0, 466.0, 466.0)));
                nodes.insert(61, ("bg_dial".to_string(), "FRAME".to_string(), (108.0, 208.0, 450.0, 451.0)));
                nodes.insert(62, ("hand_hour".to_string(), "RECTANGLE".to_string(), (320.0, 180.0, 10.0, 120.0)));
                nodes.insert(63, ("comp_steps".to_string(), "TEXT".to_string(), (300.0, 350.0, 80.0, 20.0)));
                nodes.insert(64, ("scanline".to_string(), "RECTANGLE".to_string(), (100.0, 200.0, 466.0, 2.0)));
                kids.insert(77, vec![60]);
                kids.insert(60, vec![61, 62, 63, 64]);
            }
        }
        if let Ok(mut guard) = FAKE_NODES.lock() {
            *guard = nodes
        }
        if let Ok(mut guard) = FAKE_KIDS.lock() {
            *guard = kids
        }
        if let Ok(mut guard) = SAVED.lock() {
            *guard = None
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
                let nodes = FAKE_NODES.lock().map(|g| g.clone()).unwrap_or_default();
                let kids = FAKE_KIDS.lock().map(|g| g.get(&id).cloned().unwrap_or_default()).unwrap_or_default();
                match nodes.get(&id) {
                    Some((name, ty, (x, y, w, h))) => Ok(figcraft_plugin_sdk::json!({
                        "id": id, "name": name, "type": ty,
                        "absoluteBounds": {"x": x, "y": y, "width": w, "height": h},
                        "children": kids.iter().map(|k| figcraft_plugin_sdk::json!({"id": k})).collect::<Vec<_>>(),
                    })),
                    None => Ok(Value::Null),
                }
            }
            _ => Err("unexpected command".into()),
        }
    }

    fn fake_save(name: &str, mime: &str, data: &[u8]) -> Result<()> {
        if let Ok(mut guard) = SAVED.lock() {
            *guard = Some((name.to_string(), mime.to_string(), data.to_vec()));
        }
        Ok(())
    }

    fn run_fake(engine: EngineCall, save: SaveCall, selection: &[u64], inside: bool) -> Value {
        super::run_with(engine, save, selection, inside).expect("the fake run should answer")
    }

    fn saved_json() -> Value {
        let saved = SAVED.lock().expect("saved lock").clone().expect("the run saved the manifest");
        assert_eq!(saved.0, "MANIFEST.json");
        assert_eq!(saved.1, "application/json");
        String::from_utf8(saved.2).expect("the manifest is UTF-8").parse().expect("the manifest is valid JSON")
    }

    #[test]
    fn a_selected_dial_frame_writes_its_slice_manifest() {
        let _guard = test_lock();
        fake_seed(0);
        let result = run_fake(fake_engine, fake_save, &[60], true);
        assert_eq!(result["frames"].as_u64(), Some(1));
        assert_eq!(result["layers"].as_u64(), Some(4));
        let manifest = saved_json();
        let frame = &manifest["frames"][0];
        assert_eq!(frame["name"], "S01_ACTIVE");
        assert_eq!(frame["width"], 466.0);
        assert_eq!(frame["height"], 466.0);
        assert_eq!(frame["variant"], "active");
        assert_eq!(frame["aodTwin"], false, "the twin was not selected, so it is not discovered");
        let layers = frame["layers"].as_array().expect("layers array");
        assert_eq!(layers.len(), 4);
        assert_eq!(layers[0]["file"], "A100_001_bg_dial.png");
        assert_eq!(layers[0]["role"], "background");
        assert_eq!(layers[0]["localBounds"]["x"], 8.0, "local bounds are frame-relative");
        assert_eq!(layers[0]["localBounds"]["y"], 8.0);
        assert!(layers[0].get("bounds").is_none(), "the tight-crop claim is not made: local box only");
        assert_eq!(layers[0]["pivotCandidate"], Value::Null);
        assert_eq!(layers[1]["file"], "A100_002_hand_hour.png");
        assert_eq!(layers[1]["role"], "hand");
        assert_eq!(layers[1]["pivotCandidate"]["x"], 225.0, "pivot candidate = bounds centre, frame-relative");
        assert_eq!(layers[1]["pivotCandidate"]["y"], 40.0);
        assert_eq!(layers[1]["offsetFromCenter"]["dx"], -8.0);
        assert_eq!(layers[2]["role"], "complication");
        assert_eq!(layers[3]["role"], "unclassified", "unprefixed layers are listed, not dropped");
    }

    #[test]
    fn an_empty_selection_scans_the_page_for_dial_frames() {
        let _guard = test_lock();
        fake_seed(1);
        let result = run_fake(fake_engine, fake_save, &[], true);
        assert_eq!(result["frames"].as_u64(), Some(2), "only S*_ACTIVE/S*_AOD FRAMEs");
        let manifest = saved_json();
        let frames = manifest["frames"].as_array().expect("frames array");
        assert_eq!(frames[0]["name"], "S01_ACTIVE");
        assert_eq!(frames[0]["aodTwin"], true);
        assert_eq!(frames[1]["name"], "S01_AOD");
        assert_eq!(frames[1]["variant"], "aod");
        assert_eq!(frames[1]["aodTwin"], true);
        assert_eq!(frames[1]["layers"][0]["role"], "aod");
        assert_eq!(frames[1]["layers"][0]["file"], "A100_002_aod_mark.png", "the sequence continues across frames");
    }

    #[test]
    fn a_frame_filtered_scan_sees_the_twin_behind_ten_thousand_rectangles() {
        let _guard = test_lock();
        fake_seed(2);
        let result = run_fake(fake_engine, fake_save, &[], true);
        assert_eq!(result["frames"].as_u64(), Some(2), "both dial frames discovered past the rectangles");
        assert_eq!(result["truncated"].as_bool(), Some(false));
        let manifest = saved_json();
        assert_eq!(manifest["truncated"], false);
        assert_eq!(manifest["frames"][0]["aodTwin"], true);
        assert_eq!(manifest["frames"][1]["name"], "S01_AOD");
    }

    #[test]
    fn a_discovery_overflow_marks_the_manifest_truncated() {
        let _guard = test_lock();
        fake_seed(3);
        let result = run_fake(fake_engine, fake_save, &[], true);
        assert_eq!(result["frames"].as_u64(), Some(1), "only the dial frame is listed");
        assert_eq!(result["truncated"].as_bool(), Some(true), "the find total exceeded the returned ids");
        assert_eq!(saved_json()["truncated"], true);
    }

    #[test]
    fn without_children_the_frame_lists_no_layers() {
        let _guard = test_lock();
        fake_seed(0);
        let result = run_fake(fake_engine, fake_save, &[60], false);
        assert_eq!(result["layers"].as_u64(), Some(0));
        assert_eq!(saved_json()["frames"][0]["layers"].as_array().map(Vec::len), Some(0));
    }

    #[test]
    fn a_lone_rectangle_selection_mints_no_frame() {
        let _guard = test_lock();
        fake_seed(0);
        let Err(error) = super::run_with(fake_engine, fake_save, &[62], true) else {
            panic!("a lone rectangle selection should be refused, not framed");
        };
        assert!(error.contains("No dial frame"), "{error}");
        assert!(SAVED.lock().expect("saved lock").is_none(), "no manifest was written");
    }

    #[test]
    fn a_mixed_selection_processes_only_the_frame() {
        let _guard = test_lock();
        fake_seed(4);
        let result = run_fake(fake_engine, fake_save, &[60, 90, 62], true);
        assert_eq!(result["frames"].as_u64(), Some(1), "only the FRAME is a dial frame");
        assert_eq!(result["layers"].as_u64(), Some(4));
        assert_eq!(result["skippedNonFrame"].as_u64(), Some(2), "group + hand rectangle reported as skipped");
        let manifest = saved_json();
        let layers = manifest["frames"][0]["layers"].as_array().expect("layers array");
        assert_eq!(layers[0]["file"], "A100_001_bg_dial.png", "numbering starts at the frame's own layers");
        assert_eq!(layers[3]["file"], "A100_004_scanline.png", "skipped selections consumed no slice numbers");
    }
}
