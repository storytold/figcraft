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

/// Leave room for `A100_10000_` and `.png` in a 255-byte filename component.
const MAX_SLICE_STEM_BYTES: usize = 240;

/// A layer's local box as `node.get` reports it (`absoluteBounds`): (x, y, width,
/// height) in page coordinates of the transformed local box — frame-relative
/// positions are plain differences, but this is *not* the tight painted/export
/// area (outside strokes and shadows paint beyond it), so a tight-crop PNG can
/// sit a stroke/shadow margin away from these numbers.
type Bounds = (f64, f64, f64, f64);

/// One `node.get` as this plugin reads it: (name, type, local bounds, child ids,
/// stroke weight, stroke align, effects, stroke sides, clip, visible, is-mask,
/// show-mask, draws-nothing, paint-unknown, stroke-visible).
type NodeRead =
    (String, String, Option<Bounds>, Vec<u64>, Option<f64>, Option<String>, Value, Value, Option<bool>, bool, bool, bool, bool, bool, bool);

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
    tight: Option<Bounds>,
    placement_reliable: bool,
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

/// Whether this engine type draws per-side stroke widths — the doc model's
/// `has_independent_corners` (crates/doc/src/node.rs): corner-radius kinds
/// minus polygon/star/vector/boolean-op, i.e. rectangle, frame, component,
/// component set, instance **and section**. One rule for both the
/// stroke-visibility predicate and the per-side growth in the estimate.
fn corner_supported(ty: &str) -> bool {
    matches!(ty, "RECTANGLE" | "FRAME" | "COMPONENT" | "COMPONENT_SET" | "INSTANCE" | "SECTION")
}

/// A light read for discovery/root nodes: name, type, local bounds and child
/// ids only — no paint fields, so a wide frame's many immediate children cannot
/// inflate this reply with per-child paint detail (each child is re-read
/// targetedly, with its own paint inputs, when the walk reaches it).
fn read_light(engine: EngineCall, id: u64) -> Result<(String, String, Option<Bounds>, Vec<u64>)> {
    let node = engine("node.get", &json!({"id": id, "fields": ["name", "type", "absoluteBounds"]}))?;
    let kids: Vec<u64> = node["children"].as_array().map(|a| a.iter().filter_map(|c| c["id"].as_u64()).collect()).unwrap_or_default();
    Ok((node["name"].as_str().unwrap_or_default().to_string(), node["type"].as_str().unwrap_or_default().to_string(), bounds_of(&node), kids))
}

/// One targeted read: name, type, local bounds and the stroke/effect inputs of
/// the tight-estimate ride along in a single `node.get`, whose children ids
/// (always serialized at this depth) drive the walk — no single devouring read
/// of a whole frame. (A very wide container's own read still serializes its
/// immediate children's requested fields at depth 1; root discovery avoids
/// that via `read_light`, and the README documents the residual limit.)
fn read_node(engine: EngineCall, id: u64) -> Result<NodeRead> {
    let node = engine(
        "node.get",
        &json!({"id": id, "fields": ["name", "type", "absoluteBounds", "strokeWeight", "strokeAlign", "effects", "strokeSides", "clip", "visible", "fills", "strokes", "isMask", "showMask"]}),
    )?;
    let kids: Vec<u64> = node["children"].as_array().map(|a| a.iter().filter_map(|c| c["id"].as_u64()).collect()).unwrap_or_default();
    // Approximation of the doc model's `draws_nothing` from plugin-readable
    // fields: no children, no visible fill/stroke paint, no showing effect.
    // (Region/text-run style fills are not separately exposed; the `fills`
    // field is the node's own paint list.)
    let paints = |key: &str| node[key].as_array().is_some_and(|a| a.iter().any(|p| p["visible"].as_bool() != Some(false)));
    let stroke_weight = node["strokeWeight"].as_f64().filter(|w| w.is_finite());
    let sides_positive = node["strokeSides"].as_array().is_some_and(|a| a.iter().any(|v| v.as_f64().is_some_and(|w| w > 0.0)));
    let effects_show = node["effects"].as_array().is_some_and(|a| a.iter().any(|e| e["visible"].as_bool() != Some(false)));
    // Region-/run-painted kinds can paint without any node-level fill paint
    // (the host serializes only the node's own paints into `fills`): their
    // paint cannot be ruled out from plugin-readable fields, so they are never
    // classified paintless — they stay in unions, flagged unreliable.
    let paint_unknown = matches!(node["type"].as_str(), Some("VECTOR" | "TEXT" | "BOOLEAN_OPERATION")) && !paints("fills");
    // The exporter's stroke condition (`has_visible_stroke`): any visible
    // stroke paint *and* a positive weight (per-side weights count only on
    // cornered kinds). All-hidden stroke paints draw no outline at all. The
    // paintless classification below uses this same narrowed rule — a
    // paintless ellipse with recorded side widths is still paintless, exactly
    // as the exporter skips it.
    let ty = node["type"].as_str().unwrap_or_default();
    let rect_like = corner_supported(ty);
    let stroke_visible = paints("strokes") && (stroke_weight.is_some_and(|w| w > 0.0) || (rect_like && sides_positive));
    let draws_nothing = kids.is_empty() && !paint_unknown && !paints("fills") && !stroke_visible && !effects_show;
    Ok((
        node["name"].as_str().unwrap_or_default().to_string(),
        node["type"].as_str().unwrap_or_default().to_string(),
        bounds_of(&node),
        kids,
        stroke_weight,
        node["strokeAlign"].as_str().map(|s| s.to_string()),
        node["effects"].clone(),
        node["strokeSides"].clone(),
        node["clip"].as_bool(),
        node["visible"].as_bool().unwrap_or(true),
        node["isMask"].as_bool().unwrap_or(false),
        node["showMask"].as_bool().unwrap_or(false),
        draws_nothing,
        paint_unknown,
        stroke_visible,
    ))
}

/// The tight-crop estimate, mirroring the exporter's own framing
/// (`Node::grow_by_export_effects` in crates/doc, applied by
/// `figcraft_render::export_bounds`): the local box grown by the stroke's
/// outside reach (full weight outside, half at centre, none inside), then by
/// the combined layer-blur/texture reach (blurs add in quadrature at
/// 1.5×radius each, texture by its radius when unclipped), then unioned with
/// each visible drop shadow translated by its offset and grown by
/// 1.0×radius + spread (plus the spread-miter term for shapes whose spread
/// does not grow the box exactly). The host exposes no painted/export bounds
/// field to plugins, so this is still an estimate: sharp mitered stroke
/// corners, width profiles and unknown effect kinds can paint past it — the
/// reliability flag reports the last of those (`false` when a visible effect
/// could not be accounted for). Inner shadows paint inside and never grow.
fn tight_estimate(
    local: Bounds,
    ty: &str,
    stroke_weight: Option<f64>,
    stroke_align: Option<&str>,
    sides: &Value,
    clip: Option<bool>,
    effects: &Value,
    stroke_visible: bool,
) -> (Bounds, bool) {
    let inflate = |b: Bounds, g: f64| (b.0 - g, b.1 - g, b.2 + 2.0 * g, b.3 + 2.0 * g);
    let union = |a: Bounds, b: Bounds| {
        let x0 = a.0.min(b.0);
        let y0 = a.1.min(b.1);
        let x1 = (a.0 + a.2).max(b.0 + b.2);
        let y1 = (a.1 + a.3).max(b.1 + b.3);
        (x0, y0, x1 - x0, y1 - y0)
    };
    let reach = |r: f64| if r.is_finite() { r.clamp(0.0, 1e100) } else { 0.0 };
    let mut reliable = true;
    let w = stroke_weight.map_or(0.0, |w| w.max(0.0));
    let stroke_grow = if !stroke_visible {
        // Exporter draws no stroke outline when every stroke paint is hidden.
        0.0
    } else {
        match stroke_align {
            Some("outside") => w,
            Some("center") => w / 2.0,
            Some("inside") | None => 0.0,
            Some(_) => {
                reliable = false;
                w
            }
        }
    };
    // Per-side stroke widths (`strokeSides`: [top, right, bottom, left], drawn
    // only on cornered kinds) grow each side by its own outside share — the
    // exporter's per-side border geometry (geometry.rs `hits_side_strokes`).
    // Malformed sides cannot be accounted for: flag unreliable, keep uniform.
    let rect_like = corner_supported(ty);
    let parsed_sides: Option<[f64; 4]> = if sides.is_null() {
        None
    } else {
        match sides.as_array() {
            Some(pair) if pair.len() == 4 => match (pair[0].as_f64(), pair[1].as_f64(), pair[2].as_f64(), pair[3].as_f64()) {
                (Some(t), Some(r), Some(b), Some(l)) if [t, r, b, l].iter().all(|v| v.is_finite()) => {
                    Some([t.max(0.0), r.max(0.0), b.max(0.0), l.max(0.0)])
                }
                _ => {
                    reliable = false;
                    None
                }
            },
            _ => {
                reliable = false;
                None
            }
        }
    };
    let base = match parsed_sides {
        Some([t, r, b, l]) if rect_like && stroke_visible => {
            let out = match stroke_align {
                Some("outside") => 1.0,
                Some("center") => 0.5,
                Some("inside") | None => 0.0,
                Some(_) => {
                    reliable = false;
                    1.0
                }
            };
            (local.0 - l * out, local.1 - t * out, local.2 + (l + r) * out, local.3 + (t + b) * out)
        }
        _ => inflate(local, stroke_grow),
    };
    // First pass: combined layer-blur/texture reach and the shadow list, so
    // shadows are cast from the blurred layer exactly as the exporter does.
    let mut blur_sq = 0.0;
    let mut texture = 0.0;
    let mut shadows: Vec<(f64, f64, f64, f64)> = Vec::new();
    if let Some(list) = effects.as_array() {
        for effect in list {
            if effect["visible"].as_bool() == Some(false) {
                continue;
            }
            match effect["type"].as_str() {
                Some("dropShadow") => {
                    let offset = match &effect["offset"] {
                        Value::Array(pair) if pair.len() == 2 => pair[0].as_f64().zip(pair[1].as_f64()),
                        other => other["x"].as_f64().zip(other["y"].as_f64()),
                    };
                    match (offset, effect["radius"].as_f64()) {
                        (Some((dx, dy)), Some(radius)) if dx.is_finite() && dy.is_finite() && radius.is_finite() => {
                            // The exporter drops spread on unclipped frame-likes
                            // (`shadows_spread`: !(frame_like && !clip)); clipped
                            // frames and all plain layers keep it.
                            let frame_like = matches!(ty, "FRAME" | "COMPONENT" | "COMPONENT_SET" | "INSTANCE");
                            let raw_spread = effect["spread"].as_f64().unwrap_or(0.0);
                            if frame_like && clip.is_none() && raw_spread > 0.0 {
                                reliable = false;
                            }
                            let spread = if frame_like && clip != Some(true) { 0.0 } else { raw_spread };
                            shadows.push((dx, dy, radius, spread));
                        }
                        _ => reliable = false,
                    }
                }
                Some("layerBlur") => {
                    let radius = effect["radius"].as_f64().filter(|r| r.is_finite());
                    let max_radius = match radius {
                        Some(radius) => {
                            if effect["blurType"].as_str() == Some("progressive") {
                                radius.max(effect["startRadius"].as_f64().unwrap_or(0.0))
                            } else {
                                radius
                            }
                        }
                        None => {
                            reliable = false;
                            0.0
                        }
                    };
                    blur_sq += reach(max_radius.abs() * 1.5).powi(2);
                }
                Some("texture") => {
                    if effect["clipToShape"].as_bool() != Some(true) {
                        match effect["radius"].as_f64().filter(|r| r.is_finite()) {
                            Some(radius) => texture += reach(radius.abs()),
                            None => reliable = false,
                        }
                    }
                }
                Some("innerShadow" | "backgroundBlur" | "noise" | "glass" | "shader") => {}
                _ => reliable = false,
            }
        }
    } else if !effects.is_null() {
        reliable = false;
    }
    let layer_reach = blur_sq.sqrt() + texture;
    let moved = if layer_reach > 0.0 { inflate(base, layer_reach) } else { base };
    let exact_spread = matches!(ty, "RECTANGLE" | "FRAME" | "ELLIPSE");
    let miter = if exact_spread { 0.0 } else { shadows.iter().map(|s| s.3.max(0.0) * 3.0).fold(0.0, f64::max) };
    let mut rect = moved;
    for (dx, dy, radius, spread) in shadows {
        let g = radius.abs() * 1.0 + spread.max(0.0) + miter;
        let grown = inflate(moved, g);
        rect = union(rect, (grown.0 + dx, grown.1 + dy, grown.2, grown.3));
    }
    (rect, reliable)
}

/// The pipeline role of a layer name, by the team's naming-convention prefix
/// (`bg_/time_/date_/comp_/hand_/aod_/label_`); anything else is unclassified —
/// listed, never silently dropped.
fn role_of(name: &str) -> &'static str {
    // The documented prefixes carry their underscore: a bare `hand`/`bg` is not
    // the `hand_`/`bg_` role (and earns no pivot candidate).
    if name.starts_with("bg_") {
        "background"
    } else if name.starts_with("time_") {
        "time"
    } else if name.starts_with("date_") {
        "date"
    } else if name.starts_with("comp_") {
        "complication"
    } else if name.starts_with("hand_") {
        "hand"
    } else if name.starts_with("aod_") {
        "aod"
    } else if name.starts_with("label_") {
        "label"
    } else {
        "unclassified"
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
    // Sanitizing above leaves only ASCII, so every byte offset is a character boundary.
    let stem = &stem[..stem.len().min(MAX_SLICE_STEM_BYTES)];
    let stem = stem.trim_end_matches('_');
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
            let (name, ty, bounds, kids) = read_light(engine, id)?;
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
        let (name, ty, bounds, kids) = read_light(engine, id)?;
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
    // (id, parent layer index) — the container union below is built bottom-up
    // from the visible children's tight estimates, like the exporter's
    // painted-bounds walk over a container's shown children.
    let mut stack: Vec<(u64, Option<usize>)> = root.kids.iter().rev().map(|&id| (id, None)).collect();
    let mut parents_pos: Vec<Option<usize>> = Vec::new();
    let mut visibles: Vec<bool> = Vec::new();
    let mut own_effects: Vec<Value> = Vec::new();
    let mut own_clips: Vec<Option<bool>> = Vec::new();
    let mut is_masks: Vec<bool> = Vec::new();
    let mut show_masks: Vec<bool> = Vec::new();
    let mut draws_nothings: Vec<bool> = Vec::new();
    // Containers whose subtree the budget cut short: their remaining stack
    // entries' parents (plus the popped-at-cut node's parent). Completeness
    // propagates upward from these in the bottom-up pass.
    let mut incomplete: HashSet<usize> = HashSet::new();
    while let Some((id, parent_pos)) = stack.pop() {
        if !seen.insert(id) {
            continue;
        }
        if *budget == 0 {
            *truncated = true;
            if let Some(parent) = parent_pos {
                incomplete.insert(parent);
            }
            for &(_, remaining_parent) in &stack {
                if let Some(parent) = remaining_parent {
                    incomplete.insert(parent);
                }
            }
            break;
        }
        *budget -= 1;
        let (
            name,
            ty,
            bounds,
            kids,
            stroke_weight,
            stroke_align,
            effects,
            sides,
            clip,
            visible,
            is_mask,
            show_mask,
            draws_nothing,
            paint_unknown,
            stroke_visible,
        ) = read_node(engine, id)?;
        let rel = match (root.bounds, bounds) {
            (Some((fx, fy, _, _)), Some((x, y, w, h))) => Some((x - fx, y - fy, w, h)),
            _ => None,
        };
        let (tight, placement_reliable) = match rel {
            Some(local) => {
                let (tight, reliable) = tight_estimate(local, &ty, stroke_weight, stroke_align.as_deref(), &sides, clip, &effects, stroke_visible);
                (Some(tight), reliable && !paint_unknown)
            }
            None => (None, false),
        };
        let index = layers.len();
        parents_pos.push(parent_pos);
        visibles.push(visible);
        own_effects.push(effects);
        own_clips.push(clip);
        is_masks.push(is_mask);
        show_masks.push(show_mask);
        draws_nothings.push(draws_nothing);
        layers.push(LayerData { name, ty, bounds: rel, tight, placement_reliable });
        stack.extend(kids.iter().rev().map(|&kid| (kid, Some(index))));
    }
    // Parent -> children index, built once (O(n) bottom-up instead of an O(n²)
    // full-list scan per container).
    let mut children_of: std::collections::HashMap<usize, Vec<usize>> = std::collections::HashMap::new();
    for (j, parent) in parents_pos.iter().enumerate() {
        if let Some(parent) = parent {
            children_of.entry(*parent).or_default().push(j);
        }
    }
    // Bottom-up container union, mirroring the exporter's painted-bounds walk:
    // masked runs (a visible mask plus the siblings above it up to the next
    // mask) contribute only within the mask's tight area — the mask itself
    // contributes only when shown — invisible and paintless children paint
    // nothing, a clipping frame keeps only its own area, a group is covered by
    // its grown children alone. Any unreliable contributor (child, growth, or
    // an incomplete subtree) makes the container unreliable.
    let union = |a: Bounds, b: Bounds| {
        let x0 = a.0.min(b.0);
        let y0 = a.1.min(b.1);
        let x1 = (a.0 + a.2).max(b.0 + b.2);
        let y1 = (a.1 + a.3).max(b.1 + b.3);
        (x0, y0, x1 - x0, y1 - y0)
    };
    let intersect = |a: Bounds, b: Bounds| {
        let x0 = a.0.max(b.0);
        let y0 = a.1.max(b.1);
        let x1 = (a.0 + a.2).min(b.0 + b.2);
        let y1 = (a.1 + a.3).min(b.1 + b.3);
        (x1 > x0 && y1 > y0).then_some((x0, y0, x1 - x0, y1 - y0))
    };
    let mut complete: Vec<bool> = vec![true; layers.len()];
    for i in (0..layers.len()).rev() {
        let kid_idxs: &[usize] = children_of.get(&i).map_or(&[], Vec::as_slice);
        complete[i] = !incomplete.contains(&i) && kid_idxs.iter().all(|&j| complete[j]);
        // Completeness applies before every early exit below (empty union,
        // clipped frame): a cut-short container is unreliable even when the
        // children that did arrive contribute nothing visible.
        if !complete[i] {
            layers[i].placement_reliable = false;
        }
        if kid_idxs.is_empty() {
            continue;
        }
        let frame_like = matches!(layers[i].ty.as_str(), "FRAME" | "COMPONENT" | "COMPONENT_SET" | "INSTANCE");
        if frame_like && own_clips[i] == Some(true) {
            continue;
        }
        // Masked runs over the visible, painting children in paint order, the
        // way the exporter does it: each run's painted bounds are unioned
        // first and intersected with the mask's tight area once at run end
        // (intersecting per child shifts the crop whenever a run sibling lies
        // partly outside the mask). A run ends at the next mask, visible or
        // not; a shown mask contributes itself and its run contributes nothing.
        let mut kids_union: Option<Bounds> = None;
        let mut run_union: Option<Bounds> = None;
        let mut mask_rect: Option<Bounds> = None;
        let mut mask_shown = false;
        let mut mask_reliable = true;
        let mut contributors_reliable = true;
        let flush = |kids_union: &mut Option<Bounds>, run_union: Option<Bounds>, mask_rect: Option<Bounds>, mask_shown: bool| {
            if mask_shown {
                return;
            }
            if let (Some(run), Some(mask_bounds)) = (run_union, mask_rect) {
                if let Some(clipped) = intersect(run, mask_bounds) {
                    *kids_union = Some(kids_union.map_or(clipped, |u| union(u, clipped)));
                }
            } else if let Some(run) = run_union {
                *kids_union = Some(kids_union.map_or(run, |u| union(u, run)));
            }
        };
        for &j in kid_idxs {
            if is_masks[j] {
                flush(&mut kids_union, run_union.take(), mask_rect.take(), mask_shown);
                if !visibles[j] {
                    // An invisible mask still ends the run (exporter
                    // paint_runs: a run reaches up to the next mask, visible
                    // or not) — the following siblings are unmasked again.
                    mask_shown = false;
                    continue;
                }
                // A new run starts at each visible mask; the mask itself joins
                // the union only when shown. Non-rectangular mask geometry is
                // not a rectangle intersection — flag it (the rect estimate
                // still stands as an approximation).
                mask_shown = show_masks[j];
                mask_rect = layers[j].tight;
                // The mask's own reliability propagates: a container consumed
                // as a mask (e.g. an unclipped frame made unreliable by an
                // ellipse mask inside it) cannot lend reliability upstream.
                if !matches!(layers[j].ty.as_str(), "RECTANGLE" | "FRAME") || !layers[j].placement_reliable {
                    mask_reliable = false;
                }
                if mask_shown && let Some(mask_bounds) = mask_rect {
                    kids_union = Some(kids_union.map_or(mask_bounds, |u| union(u, mask_bounds)));
                }
                continue;
            }
            if !visibles[j] || draws_nothings[j] {
                continue;
            }
            if !layers[j].placement_reliable {
                contributors_reliable = false;
            }
            let Some(child_tight) = layers[j].tight else {
                contributors_reliable = false;
                continue;
            };
            if mask_shown {
                continue;
            }
            run_union = Some(run_union.map_or(child_tight, |u| union(u, child_tight)));
        }
        flush(&mut kids_union, run_union, mask_rect, mask_shown);
        let Some(kids_union) = kids_union else {
            if kid_idxs.iter().any(|&j| visibles[j] && !draws_nothings[j]) {
                layers[i].placement_reliable = false;
            }
            continue;
        };
        let (grown, grow_reliable) = tight_estimate(kids_union, &layers[i].ty, None, None, &Value::Null, own_clips[i], &own_effects[i], false);
        layers[i].tight = Some(match layers[i].ty.as_str() {
            "GROUP" => grown,
            _ => layers[i].tight.map_or(grown, |own| union(own, grown)),
        });
        layers[i].placement_reliable = layers[i].placement_reliable && contributors_reliable && grow_reliable && mask_reliable && complete[i];
    }
    Ok(layers)
}

/// Builds the frames (with layers) the manifest lists, whether the walk or the
/// discovery truncated, and how many selected non-FRAMEs were skipped.
fn collect(engine: EngineCall, selection: &[u64], inside: bool) -> Result<(Vec<FrameData>, bool, usize)> {
    let (roots, mut truncated, skipped_non_frame) = discover_roots(engine, selection)?;
    if roots.is_empty() {
        return Err(if truncated {
            "No dial frame found within the capped discovery scan — dial frames may exist past the limit; select a frame directly or narrow the page"
                .into()
        } else {
            "No dial frame selected or found on this page — select a dial frame, or use S*_ACTIVE/S*_AOD frames".into()
        });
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
                    let tight = layer.tight.map(|(x, y, w, h)| json!({"x": x, "y": y, "width": w, "height": h}));
                    let offset = match (layer.tight, frame.width, frame.height) {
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
                        "tightBoundsEstimate": tight,
                        "placementReliable": layer.placement_reliable,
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
    let partial_note = if truncated { " — partial manifest: discovery or layer cap reached" } else { "" };
    notify(&format!("Exporting slice manifest for {} frame(s), {} layer(s){partial_note}{skipped_note}", frames.len(), total));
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
    /// Extra `node.get` reply fields per layer (stroke/effects fixtures), merged
    /// into that layer's reply object.
    static FAKE_EXTRAS: std::sync::LazyLock<Mutex<HashMap<u64, Value>>> = std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));
    /// How many fake `node.get` calls asked for paint fields (`effects`): discovery
    /// reads must be light, so only walked layers may count here.
    static FAKE_FULL_READS: Mutex<usize> = Mutex::new(0);

    fn reset_full_reads() {
        match FAKE_FULL_READS.lock() {
            Ok(mut guard) => *guard = 0,
            Err(poisoned) => *poisoned.into_inner() = 0,
        }
    }

    fn full_read_count() -> usize {
        match FAKE_FULL_READS.lock() {
            Ok(guard) => *guard,
            Err(poisoned) => *poisoned.into_inner(),
        }
    }
    static SAVED: Mutex<Option<(String, String, Vec<u8>)>> = Mutex::new(None);

    fn fake_seed(mode: u8) {
        let mut nodes: HashMap<u64, FakeNode> = HashMap::new();
        let mut kids: HashMap<u64, Vec<u64>> = HashMap::new();
        let mut extras: HashMap<u64, Value> = HashMap::new();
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
            5 => {
                // Asymmetric-shadow hand (tight-estimate fixture): outside stroke
                // 4 + drop shadow offset (6,10), radius 8, spread 2.
                nodes.insert(60, ("S01_ACTIVE".to_string(), "FRAME".to_string(), (100.0, 200.0, 466.0, 466.0)));
                nodes.insert(61, ("hand_hour".to_string(), "RECTANGLE".to_string(), (300.0, 350.0, 20.0, 100.0)));
                kids.insert(77, vec![60]);
                kids.insert(60, vec![61]);
                extras.insert(
                    61,
                    figcraft_plugin_sdk::json!({
                        "strokeWeight": 4,
                        "strokeAlign": "outside",
                        "effects": [{"type": "dropShadow", "visible": true, "offset": [6, 10], "radius": 8, "spread": 2}],
                    }),
                );
            }
            6 => {
                // Discovery overflow with no dial frame at all: 10,001 FRAMEs.
                let mut top = Vec::new();
                for id in 30000..40001u64 {
                    nodes.insert(id, (format!("Card_{id}"), "FRAME".to_string(), (0.0, 0.0, 10.0, 10.0)));
                    top.push(id);
                }
                kids.insert(77, top);
            }
            7 => {
                // Left-only outside stroke: rect 61 at the frame origin, sides
                // [top0, right0, bottom0, left4].
                nodes.insert(60, ("S01_ACTIVE".to_string(), "FRAME".to_string(), (100.0, 200.0, 466.0, 466.0)));
                nodes.insert(61, ("hand_hour".to_string(), "RECTANGLE".to_string(), (100.0, 200.0, 20.0, 20.0)));
                kids.insert(77, vec![60]);
                kids.insert(60, vec![61]);
                extras.insert(61, figcraft_plugin_sdk::json!({"strokeWeight": 4, "strokeAlign": "outside", "strokeSides": [0, 0, 0, 4]}));
            }
            8 => {
                // Unclipped inner frame 70 (clip:false) with spread shadow; its
                // child 71 sits inside it.
                nodes.insert(60, ("S01_ACTIVE".to_string(), "FRAME".to_string(), (100.0, 200.0, 466.0, 466.0)));
                nodes.insert(70, ("panel".to_string(), "FRAME".to_string(), (700.0, 200.0, 50.0, 50.0)));
                nodes.insert(71, ("comp_steps".to_string(), "RECTANGLE".to_string(), (705.0, 205.0, 40.0, 40.0)));
                kids.insert(77, vec![60]);
                kids.insert(60, vec![70]);
                kids.insert(70, vec![71]);
                extras.insert(
                    70,
                    figcraft_plugin_sdk::json!({
                        "clip": false,
                        "effects": [{"type": "dropShadow", "visible": true, "offset": [-10, 0], "radius": 4, "spread": 6}],
                    }),
                );
            }
            9 => {
                // Group 70 sticking out past its own box via child 72.
                nodes.insert(60, ("S01_ACTIVE".to_string(), "FRAME".to_string(), (100.0, 200.0, 466.0, 466.0)));
                nodes.insert(70, ("cluster".to_string(), "GROUP".to_string(), (110.0, 210.0, 50.0, 50.0)));
                nodes.insert(71, ("comp_a".to_string(), "RECTANGLE".to_string(), (115.0, 215.0, 10.0, 10.0)));
                nodes.insert(72, ("comp_b".to_string(), "RECTANGLE".to_string(), (200.0, 300.0, 20.0, 20.0)));
                kids.insert(77, vec![60]);
                kids.insert(60, vec![70]);
                kids.insert(70, vec![71, 72]);
            }
            10 => {
                // Malformed strokeSides on the hand: cannot be accounted for.
                nodes.insert(60, ("S01_ACTIVE".to_string(), "FRAME".to_string(), (100.0, 200.0, 466.0, 466.0)));
                nodes.insert(61, ("hand_hour".to_string(), "RECTANGLE".to_string(), (100.0, 200.0, 20.0, 20.0)));
                kids.insert(77, vec![60]);
                kids.insert(60, vec![61]);
                extras.insert(61, figcraft_plugin_sdk::json!({"strokeSides": ["left", 0, 0, 0]}));
            }
            11 => {
                // 20px rect mask (71) over a 60px filled child (72) inside group 70.
                nodes.insert(60, ("S01_ACTIVE".to_string(), "FRAME".to_string(), (100.0, 200.0, 466.0, 466.0)));
                nodes.insert(70, ("cluster".to_string(), "GROUP".to_string(), (110.0, 210.0, 50.0, 50.0)));
                nodes.insert(71, ("mask_rect".to_string(), "RECTANGLE".to_string(), (115.0, 215.0, 20.0, 20.0)));
                nodes.insert(72, ("comp_steps".to_string(), "RECTANGLE".to_string(), (115.0, 215.0, 60.0, 60.0)));
                kids.insert(77, vec![60]);
                kids.insert(60, vec![70]);
                kids.insert(70, vec![71, 72]);
                extras.insert(71, figcraft_plugin_sdk::json!({"isMask": true, "showMask": false}));
            }
            12 => {
                // Layer cap cuts inside group 70: 65 -> 70 -> 10,001 rects.
                nodes.insert(60, ("S01_ACTIVE".to_string(), "FRAME".to_string(), (100.0, 200.0, 466.0, 466.0)));
                nodes.insert(65, ("panel".to_string(), "FRAME".to_string(), (110.0, 210.0, 100.0, 100.0)));
                nodes.insert(70, ("cluster".to_string(), "GROUP".to_string(), (120.0, 220.0, 50.0, 50.0)));
                let mut rects = Vec::new();
                for id in 1000..11001u64 {
                    nodes.insert(id, (format!("r{id}"), "RECTANGLE".to_string(), (120.0, 220.0, 5.0, 5.0)));
                    rects.push(id);
                }
                kids.insert(77, vec![60]);
                kids.insert(60, vec![65]);
                kids.insert(65, vec![70]);
                kids.insert(70, rects);
            }
            13 => {
                // Ellipse mask (71) over a 60px child: rect-intersection is only
                // an approximation here, so the container must flag unreliable.
                nodes.insert(60, ("S01_ACTIVE".to_string(), "FRAME".to_string(), (100.0, 200.0, 466.0, 466.0)));
                nodes.insert(70, ("cluster".to_string(), "GROUP".to_string(), (110.0, 210.0, 50.0, 50.0)));
                nodes.insert(71, ("mask_oval".to_string(), "ELLIPSE".to_string(), (115.0, 215.0, 20.0, 20.0)));
                nodes.insert(72, ("comp_steps".to_string(), "RECTANGLE".to_string(), (115.0, 215.0, 60.0, 60.0)));
                kids.insert(77, vec![60]);
                kids.insert(60, vec![70]);
                kids.insert(70, vec![71, 72]);
                extras.insert(71, figcraft_plugin_sdk::json!({"isMask": true, "showMask": false}));
            }
            14 => {
                // Region-painted vector beside a filled rect: the vector has no
                // node-level fills, so paint cannot be ruled out.
                nodes.insert(60, ("S01_ACTIVE".to_string(), "FRAME".to_string(), (100.0, 200.0, 466.0, 466.0)));
                nodes.insert(70, ("cluster".to_string(), "GROUP".to_string(), (100.0, 200.0, 120.0, 10.0)));
                nodes.insert(71, ("comp_a".to_string(), "RECTANGLE".to_string(), (100.0, 200.0, 10.0, 10.0)));
                nodes.insert(72, ("vec_art".to_string(), "VECTOR".to_string(), (200.0, 200.0, 20.0, 10.0)));
                kids.insert(77, vec![60]);
                kids.insert(60, vec![70]);
                kids.insert(70, vec![71, 72]);
                extras.insert(72, figcraft_plugin_sdk::json!({"fills": []}));
            }
            15 => {
                // Visible mask, invisible mask, then a 60px rect: the invisible
                // mask ends the first run, so the rect contributes unclipped.
                nodes.insert(60, ("S01_ACTIVE".to_string(), "FRAME".to_string(), (100.0, 200.0, 466.0, 466.0)));
                nodes.insert(70, ("cluster".to_string(), "GROUP".to_string(), (110.0, 210.0, 100.0, 100.0)));
                nodes.insert(71, ("mask_a".to_string(), "RECTANGLE".to_string(), (115.0, 215.0, 20.0, 20.0)));
                nodes.insert(72, ("mask_b".to_string(), "RECTANGLE".to_string(), (115.0, 215.0, 20.0, 20.0)));
                nodes.insert(73, ("comp_steps".to_string(), "RECTANGLE".to_string(), (115.0, 215.0, 60.0, 60.0)));
                kids.insert(77, vec![60]);
                kids.insert(60, vec![70]);
                kids.insert(70, vec![71, 72, 73]);
                extras.insert(71, figcraft_plugin_sdk::json!({"isMask": true, "showMask": false}));
                extras.insert(72, figcraft_plugin_sdk::json!({"isMask": true, "showMask": false, "visible": false}));
            }
            16 => {
                // Outer group 80 consumed under frame-mask 70, which itself holds
                // an ellipse mask (71) over rect 72 — 70 ends unreliable, and the
                // group must inherit that through the mask reliability.
                nodes.insert(60, ("S01_ACTIVE".to_string(), "FRAME".to_string(), (100.0, 200.0, 466.0, 466.0)));
                nodes.insert(80, ("outer".to_string(), "GROUP".to_string(), (110.0, 210.0, 100.0, 100.0)));
                nodes.insert(70, ("mask_frame".to_string(), "FRAME".to_string(), (115.0, 215.0, 50.0, 50.0)));
                nodes.insert(71, ("mask_oval".to_string(), "ELLIPSE".to_string(), (120.0, 220.0, 20.0, 20.0)));
                nodes.insert(72, ("comp_a".to_string(), "RECTANGLE".to_string(), (120.0, 220.0, 40.0, 40.0)));
                nodes.insert(73, ("comp_b".to_string(), "RECTANGLE".to_string(), (115.0, 215.0, 60.0, 60.0)));
                kids.insert(77, vec![60]);
                kids.insert(60, vec![80]);
                kids.insert(80, vec![70, 73]);
                kids.insert(70, vec![71, 72]);
                extras.insert(70, figcraft_plugin_sdk::json!({"isMask": true, "showMask": false}));
                extras.insert(71, figcraft_plugin_sdk::json!({"isMask": true, "showMask": false}));
            }
            17 => {
                // Cap cut after an invisible child: 9,998 fillers, group 70, its
                // invisible child 71 (the 10,000th layer), then rect 72 unvisited.
                nodes.insert(60, ("S01_ACTIVE".to_string(), "FRAME".to_string(), (100.0, 200.0, 466.0, 466.0)));
                nodes.insert(70, ("cluster".to_string(), "GROUP".to_string(), (110.0, 210.0, 50.0, 50.0)));
                nodes.insert(71, ("ghost".to_string(), "RECTANGLE".to_string(), (115.0, 215.0, 10.0, 10.0)));
                nodes.insert(72, ("comp_steps".to_string(), "RECTANGLE".to_string(), (130.0, 230.0, 10.0, 10.0)));
                let mut top: Vec<u64> = Vec::new();
                for id in 1000..10998u64 {
                    nodes.insert(id, (format!("r{id}"), "RECTANGLE".to_string(), (0.0, 0.0, 5.0, 5.0)));
                    top.push(id);
                }
                top.push(70);
                kids.insert(77, vec![60]);
                kids.insert(60, top);
                kids.insert(70, vec![71, 72]);
                extras.insert(71, figcraft_plugin_sdk::json!({"visible": false}));
            }
            18 => {
                // Maintainer mask-run example: 20px mask over siblings at
                // x=0..10, 20..25, 50..60 (frame-relative) — the run's union
                // intersected once with the mask crops to x=20..40.
                nodes.insert(60, ("S01_ACTIVE".to_string(), "FRAME".to_string(), (100.0, 200.0, 466.0, 466.0)));
                nodes.insert(70, ("cluster".to_string(), "GROUP".to_string(), (100.0, 200.0, 70.0, 20.0)));
                nodes.insert(71, ("mask_rect".to_string(), "RECTANGLE".to_string(), (120.0, 200.0, 20.0, 20.0)));
                nodes.insert(72, ("comp_a".to_string(), "RECTANGLE".to_string(), (100.0, 200.0, 10.0, 20.0)));
                nodes.insert(73, ("comp_b".to_string(), "RECTANGLE".to_string(), (120.0, 200.0, 5.0, 20.0)));
                nodes.insert(74, ("comp_c".to_string(), "RECTANGLE".to_string(), (150.0, 200.0, 10.0, 20.0)));
                kids.insert(77, vec![60]);
                kids.insert(60, vec![70]);
                kids.insert(70, vec![71, 72, 73, 74]);
                extras.insert(71, figcraft_plugin_sdk::json!({"isMask": true, "showMask": false}));
            }
            19 => {
                // Fully hidden outside stroke (left side 4px): exporter draws no
                // stroke outline at all, so the crop is the local box exactly.
                nodes.insert(60, ("S01_ACTIVE".to_string(), "FRAME".to_string(), (100.0, 200.0, 466.0, 466.0)));
                nodes.insert(61, ("hand_hour".to_string(), "RECTANGLE".to_string(), (100.0, 200.0, 20.0, 20.0)));
                kids.insert(77, vec![60]);
                kids.insert(60, vec![61]);
                extras.insert(
                    61,
                    figcraft_plugin_sdk::json!({
                        "strokeWeight": 4,
                        "strokeAlign": "outside",
                        "strokeSides": [0, 0, 0, 4],
                        "strokes": [{"visible": false}],
                    }),
                );
            }
            20 => {
                // One visible stroke paint among hidden ones: the exporter draws
                // the stroke outline, so the left side grows by 4.
                nodes.insert(60, ("S01_ACTIVE".to_string(), "FRAME".to_string(), (100.0, 200.0, 466.0, 466.0)));
                nodes.insert(61, ("hand_hour".to_string(), "RECTANGLE".to_string(), (100.0, 200.0, 20.0, 20.0)));
                kids.insert(77, vec![60]);
                kids.insert(60, vec![61]);
                extras.insert(
                    61,
                    figcraft_plugin_sdk::json!({
                        "strokeWeight": 4,
                        "strokeAlign": "outside",
                        "strokeSides": [0, 0, 0, 4],
                        "strokes": [{"visible": false}, {"visible": true}],
                    }),
                );
            }
            21 => {
                // Paintless ellipse (71) *despite* a visible stroke paint:
                // fills are empty, the uniform weight is 0, and per-side strokes
                // are not drawn on ellipses — so `has_visible_stroke` is false
                // and the exporter skips it. Keeping the paint visible is what
                // the old any-kind sides check caught (it counted the recorded
                // side width as showing). Must not grow the group crop (mode 7's
                // rect counterpart).
                nodes.insert(60, ("S01_ACTIVE".to_string(), "FRAME".to_string(), (100.0, 200.0, 466.0, 466.0)));
                nodes.insert(70, ("cluster".to_string(), "GROUP".to_string(), (110.0, 210.0, 50.0, 50.0)));
                nodes.insert(71, ("oval".to_string(), "ELLIPSE".to_string(), (160.0, 210.0, 20.0, 20.0)));
                nodes.insert(72, ("comp_a".to_string(), "RECTANGLE".to_string(), (115.0, 215.0, 10.0, 10.0)));
                kids.insert(77, vec![60]);
                kids.insert(60, vec![70]);
                kids.insert(70, vec![71, 72]);
                extras.insert(
                    71,
                    figcraft_plugin_sdk::json!({
                        "fills": [],
                        "strokes": [{"visible": true}],
                        "strokeWeight": 0,
                        "strokeAlign": "outside",
                        "strokeSides": [0, 0, 0, 4],
                    }),
                );
            }
            22 => {
                // SECTION with a left-only outside per-side stroke and zero
                // uniform weight (the rect counterpart is mode 7).
                nodes.insert(60, ("S01_ACTIVE".to_string(), "FRAME".to_string(), (100.0, 200.0, 466.0, 466.0)));
                nodes.insert(82, ("zone".to_string(), "SECTION".to_string(), (100.0, 200.0, 20.0, 20.0)));
                kids.insert(77, vec![60]);
                kids.insert(60, vec![82]);
                extras.insert(
                    82,
                    figcraft_plugin_sdk::json!({
                        "strokes": [{"visible": true}],
                        "strokeWeight": 0,
                        "strokeAlign": "outside",
                        "strokeSides": [0, 0, 0, 4],
                    }),
                );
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
        if let Ok(mut guard) = FAKE_EXTRAS.lock() {
            *guard = extras
        }
        reset_full_reads();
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
                if params["fields"].as_array().is_some_and(|f| f.iter().any(|v| v.as_str() == Some("effects"))) {
                    match FAKE_FULL_READS.lock() {
                        Ok(mut guard) => *guard += 1,
                        Err(poisoned) => *poisoned.into_inner() += 1,
                    }
                }
                // Single-node lookups only (no whole-map clone per read — the
                // overflow fixtures read ~10,000 nodes through here).
                let found = FAKE_NODES.lock().map(|g| g.get(&id).cloned()).unwrap_or_default();
                let kids = FAKE_KIDS.lock().map(|g| g.get(&id).cloned().unwrap_or_default()).unwrap_or_default();
                match found {
                    Some((name, ty, (x, y, w, h))) => {
                        let mut reply = figcraft_plugin_sdk::json!({
                            "id": id, "name": name, "type": ty,
                            "absoluteBounds": {"x": x, "y": y, "width": w, "height": h},
                            "fills": [{"visible": true}],
                            "strokes": [{"visible": true}],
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
        assert_eq!(full_read_count(), 4, "root discovery stayed light: only the 4 walked layers paid a paint read");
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
    fn long_slice_names_keep_portable_filenames_and_full_layer_names() {
        // The cutoff falls on an underscore, before the two names differ.
        let shared = format!("hand_{}", "x".repeat(234));
        let names =
            [format!("{shared}__first_{}", "a".repeat(80)), format!("{shared}__second_{}", "b".repeat(80)), "bg_dial".to_string(), "???".to_string()];
        let layers = names
            .iter()
            .map(|name| super::LayerData {
                name: name.clone(),
                ty: "RECTANGLE".to_string(),
                bounds: Some((0.0, 0.0, 20.0, 20.0)),
                tight: Some((0.0, 0.0, 20.0, 20.0)),
                placement_reliable: true,
            })
            .collect();
        let frame =
            super::FrameData { name: "S01_ACTIVE".to_string(), width: Some(466.0), height: Some(466.0), variant: "active", aod_twin: false, layers };
        let report = super::manifest_json(&[frame], false);
        let layers = report["frames"][0]["layers"].as_array().expect("layers");
        assert_eq!(layers.len(), names.len());
        for (i, layer) in layers.iter().enumerate() {
            let file = layer["file"].as_str().expect("filename");
            assert!(file.len() <= 255 && file.is_ascii(), "invalid component: {} bytes", file.len());
            assert!(file.starts_with(&format!("A100_{:03}_", i + 1)) && file.ends_with(".png"));
            assert_eq!(layer["layer"].as_str(), Some(names[i].as_str()));
            assert!(!file.ends_with("_.png"), "clipping must not leave a trailing separator");
        }
        assert_ne!(layers[0]["file"], layers[1]["file"]);
        assert_eq!(layers[0]["role"], "hand");
        assert_eq!(layers[0]["pivotCandidate"]["x"], 10.0);
        assert_eq!(layers[0]["pivotCandidate"]["y"], 10.0);
        assert_eq!(layers[2]["file"], "A100_003_bg_dial.png");
        assert_eq!(layers[3]["file"], "A100_004_layer.png");
        let max_sequence_file = format!("A100_{:03}_{}.png", super::MAX_LAYERS, super::file_stem(&"x".repeat(300)));
        assert!(max_sequence_file.len() <= 255);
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
    fn a_shadowed_hand_gets_a_tight_estimate_and_offset_from_it() {
        // Mode 5: outside stroke 4 + asymmetric drop shadow (6,10) r8 spread2 on
        // a (200,150,20,100) local box. Exporter framing: stroke -> (196,146,28,108);
        // shadow grown by 1.0*8+2=10 around that box, translated -> (192,146,48,128).
        let _guard = test_lock();
        fake_seed(5);
        let result = run_fake(fake_engine, fake_save, &[60], true);
        assert_eq!(result["layers"].as_u64(), Some(1));
        let layer = &saved_json()["frames"][0]["layers"][0];
        assert_eq!(layer["localBounds"]["x"], 200.0);
        assert_eq!(layer["tightBoundsEstimate"]["x"], 192.0);
        assert_eq!(layer["tightBoundsEstimate"]["y"], 146.0);
        assert_eq!(layer["tightBoundsEstimate"]["width"], 48.0);
        assert_eq!(layer["tightBoundsEstimate"]["height"], 128.0);
        assert_eq!(layer["offsetFromCenter"]["dx"], -17.0, "centre offset comes from the tight estimate centre (216,210)");
        assert_eq!(layer["offsetFromCenter"]["dy"], -23.0);
        assert_eq!(layer["placementReliable"], true);
        assert_eq!(layer["pivotCandidate"]["x"], 210.0, "pivot stays at the local-box centre");
        assert_eq!(layer["pivotCandidate"]["y"], 200.0);
    }

    #[test]
    fn the_exporter_shadow_example_crops_at_zero_to_thirty_eight() {
        // The reviewer's example, verbatim: unrotated filled rect 20 wide at the
        // origin, drop shadow blur 8 offset +10x, spread 0. The exporter frames
        // the crop at 1.0x radius — x = 0..38 — and so must the estimate.
        let effects = figcraft_plugin_sdk::json!([{"type": "dropShadow", "visible": true, "offset": [10, 0], "radius": 8, "spread": 0}]);
        let (tight, reliable) = super::tight_estimate((0.0, 0.0, 20.0, 20.0), "RECTANGLE", None, None, &Value::Null, None, &effects, false);
        assert_eq!(tight, (0.0, -8.0, 38.0, 36.0));
        assert!(reliable, "the exporter formula accounts for this shadow exactly");
    }

    #[test]
    fn bare_prefix_names_are_unclassified_and_get_no_pivot() {
        assert_eq!(super::role_of("hand"), "unclassified");
        assert_eq!(super::role_of("bg"), "unclassified");
        assert_eq!(super::role_of("hand_hour"), "hand");
        assert_eq!(super::role_of("bg_dial"), "background");
    }

    #[test]
    fn an_overflowing_discovery_with_no_dial_frame_says_so() {
        let _guard = test_lock();
        fake_seed(6);
        let Err(error) = super::run_with(fake_engine, fake_save, &[], true) else {
            panic!("an overflowing scan with no dial frame should be refused");
        };
        assert!(error.contains("past the limit"), "{error}");
        assert!(SAVED.lock().expect("saved lock").is_none(), "no manifest was written");
    }

    #[test]
    fn a_left_only_outside_stroke_grows_only_the_left() {
        let _guard = test_lock();
        fake_seed(7);
        run_fake(fake_engine, fake_save, &[60], true);
        let layer = &saved_json()["frames"][0]["layers"][0];
        assert_eq!(layer["tightBoundsEstimate"]["x"], -4.0);
        assert_eq!(layer["tightBoundsEstimate"]["y"], 0.0);
        assert_eq!(layer["tightBoundsEstimate"]["width"], 24.0);
        assert_eq!(layer["tightBoundsEstimate"]["height"], 20.0);
        assert_eq!(layer["placementReliable"], true);
    }

    #[test]
    fn an_unclipped_frame_drops_shadow_spread_like_the_exporter() {
        let _guard = test_lock();
        fake_seed(8);
        run_fake(fake_engine, fake_save, &[60], true);
        let layers = saved_json()["frames"][0]["layers"].as_array().expect("layers array").clone();
        let panel = layers.iter().find(|l| l["layer"] == "panel").expect("panel layer");
        // Unclipped: spread 6 ignored -> g = 4 (radius only). The panel's own
        // shadow reaches x=586; with spread applied it would reach x=580.
        assert_eq!(panel["tightBoundsEstimate"]["x"], 586.0);
        assert_eq!(panel["tightBoundsEstimate"]["y"], -4.0);
        assert_eq!(panel["tightBoundsEstimate"]["width"], 64.0);
        assert_eq!(panel["tightBoundsEstimate"]["height"], 58.0);
    }

    #[test]
    fn a_container_crop_unions_its_visible_children() {
        let _guard = test_lock();
        fake_seed(9);
        run_fake(fake_engine, fake_save, &[60], true);
        let layers = saved_json()["frames"][0]["layers"].as_array().expect("layers array").clone();
        let group = layers.iter().find(|l| l["layer"] == "cluster").expect("group layer");
        assert_eq!(group["tightBoundsEstimate"]["x"], 15.0);
        assert_eq!(group["tightBoundsEstimate"]["y"], 15.0);
        assert_eq!(group["tightBoundsEstimate"]["width"], 105.0);
        assert_eq!(group["tightBoundsEstimate"]["height"], 105.0);
        assert_eq!(group["placementReliable"], true);
    }

    #[test]
    fn malformed_stroke_sides_are_unreliable() {
        let _guard = test_lock();
        fake_seed(10);
        run_fake(fake_engine, fake_save, &[60], true);
        let layer = &saved_json()["frames"][0]["layers"][0];
        assert_eq!(layer["placementReliable"], false);
    }

    #[test]
    fn a_masked_child_crops_to_the_mask_rect() {
        let _guard = test_lock();
        fake_seed(11);
        run_fake(fake_engine, fake_save, &[60], true);
        let layers = saved_json()["frames"][0]["layers"].as_array().expect("layers array").clone();
        let group = layers.iter().find(|l| l["layer"] == "cluster").expect("group layer");
        assert_eq!(group["tightBoundsEstimate"]["x"], 15.0);
        assert_eq!(group["tightBoundsEstimate"]["y"], 15.0);
        assert_eq!(group["tightBoundsEstimate"]["width"], 20.0, "the 60px child contributes only inside the 20px mask");
        assert_eq!(group["tightBoundsEstimate"]["height"], 20.0);
        assert_eq!(group["placementReliable"], true);
        let child = layers.iter().find(|l| l["layer"] == "comp_steps").expect("child layer");
        assert_eq!(child["tightBoundsEstimate"]["width"], 60.0, "the child's own estimate stays unmasked");
    }

    #[test]
    fn a_non_rectangular_mask_marks_the_container_unreliable() {
        let _guard = test_lock();
        fake_seed(13);
        run_fake(fake_engine, fake_save, &[60], true);
        let layers = saved_json()["frames"][0]["layers"].as_array().expect("layers array").clone();
        let group = layers.iter().find(|l| l["layer"] == "cluster").expect("group layer");
        assert_eq!(group["placementReliable"], false, "rect intersection is not the ellipse mask's crop");
    }

    #[test]
    fn a_cap_cut_inside_a_container_marks_it_and_its_ancestors_unreliable() {
        let _guard = test_lock();
        fake_seed(12);
        let result = run_fake(fake_engine, fake_save, &[60], true);
        assert_eq!(result["truncated"].as_bool(), Some(true));
        let layers = saved_json()["frames"][0]["layers"].as_array().expect("layers array").clone();
        for name in ["panel", "cluster"] {
            let layer = layers.iter().find(|l| l["layer"] == name).expect("container layer");
            assert_eq!(layer["placementReliable"], false, "{name} was cut short by the cap");
        }
    }

    #[test]
    fn a_region_painted_vector_stays_in_the_union_unreliable() {
        let _guard = test_lock();
        fake_seed(14);
        run_fake(fake_engine, fake_save, &[60], true);
        let layers = saved_json()["frames"][0]["layers"].as_array().expect("layers array").clone();
        let group = layers.iter().find(|l| l["layer"] == "cluster").expect("group layer");
        assert_eq!(group["tightBoundsEstimate"]["x"], 0.0);
        assert_eq!(group["tightBoundsEstimate"]["width"], 120.0, "the vector paints to x=120");
        assert_eq!(group["placementReliable"], false, "region paint cannot be ruled out from node fills");
    }

    #[test]
    fn an_invisible_mask_ends_the_run() {
        let _guard = test_lock();
        fake_seed(15);
        run_fake(fake_engine, fake_save, &[60], true);
        let layers = saved_json()["frames"][0]["layers"].as_array().expect("layers array").clone();
        let group = layers.iter().find(|l| l["layer"] == "cluster").expect("group layer");
        assert_eq!(group["tightBoundsEstimate"]["width"], 60.0, "the rect after the invisible mask contributes unclipped");
        assert_eq!(group["placementReliable"], true);
    }

    #[test]
    fn a_masks_reliability_propagates_to_its_container() {
        let _guard = test_lock();
        fake_seed(16);
        run_fake(fake_engine, fake_save, &[60], true);
        let layers = saved_json()["frames"][0]["layers"].as_array().expect("layers array").clone();
        let outer = layers.iter().find(|l| l["layer"] == "outer").expect("outer group");
        assert_eq!(outer["tightBoundsEstimate"]["width"], 50.0);
        assert_eq!(outer["placementReliable"], false, "the unreliable ellipse-masked frame lends no reliability");
    }

    #[test]
    fn a_cap_cut_after_an_invisible_child_marks_the_group_unreliable() {
        let _guard = test_lock();
        fake_seed(17);
        let result = run_fake(fake_engine, fake_save, &[60], true);
        assert_eq!(result["truncated"].as_bool(), Some(true));
        let layers = saved_json()["frames"][0]["layers"].as_array().expect("layers array").clone();
        let group = layers.iter().find(|l| l["layer"] == "cluster").expect("group layer");
        assert_eq!(group["placementReliable"], false, "the unvisited rect makes the group incomplete");
    }

    #[test]
    fn a_masked_run_crops_its_union_once() {
        let _guard = test_lock();
        fake_seed(18);
        run_fake(fake_engine, fake_save, &[60], true);
        let layers = saved_json()["frames"][0]["layers"].as_array().expect("layers array").clone();
        let group = layers.iter().find(|l| l["layer"] == "cluster").expect("group layer");
        assert_eq!(group["tightBoundsEstimate"]["x"], 20.0);
        assert_eq!(group["tightBoundsEstimate"]["y"], 0.0);
        assert_eq!(group["tightBoundsEstimate"]["width"], 20.0, "run union x=0..60 intersected once with the mask x=20..40");
        assert_eq!(group["tightBoundsEstimate"]["height"], 20.0);
        assert_eq!(group["placementReliable"], true);
        assert_eq!(group["offsetFromCenter"]["dx"], -203.0, "centre follows the cropped tight box (30 vs 233)");
    }

    #[test]
    fn a_fully_hidden_stroke_grows_nothing() {
        let _guard = test_lock();
        fake_seed(19);
        run_fake(fake_engine, fake_save, &[60], true);
        let layer = &saved_json()["frames"][0]["layers"][0];
        assert_eq!(layer["tightBoundsEstimate"]["x"], 0.0, "exporter omits the outline when every stroke paint is hidden");
        assert_eq!(layer["tightBoundsEstimate"]["width"], 20.0);
        assert_eq!(layer["placementReliable"], true);
    }

    #[test]
    fn a_partly_visible_stroke_still_draws() {
        let _guard = test_lock();
        fake_seed(20);
        run_fake(fake_engine, fake_save, &[60], true);
        let layer = &saved_json()["frames"][0]["layers"][0];
        assert_eq!(layer["tightBoundsEstimate"]["x"], -4.0, "any visible stroke paint draws the outline");
        assert_eq!(layer["tightBoundsEstimate"]["width"], 24.0);
    }

    #[test]
    fn a_paintless_ellipse_with_side_widths_does_not_grow_the_group() {
        let _guard = test_lock();
        fake_seed(21);
        run_fake(fake_engine, fake_save, &[60], true);
        let layers = saved_json()["frames"][0]["layers"].as_array().expect("layers array").clone();
        let group = layers.iter().find(|l| l["layer"] == "cluster").expect("group layer");
        assert_eq!(group["tightBoundsEstimate"]["x"], 15.0, "only the filled rect contributes");
        assert_eq!(group["tightBoundsEstimate"]["width"], 10.0, "the paintless ellipse (sides recorded, no stroke on this kind) is excluded");
        assert_eq!(group["placementReliable"], true);
    }

    #[test]
    fn a_section_draws_its_per_side_stroke_like_a_rect() {
        let _guard = test_lock();
        fake_seed(22);
        run_fake(fake_engine, fake_save, &[60], true);
        let layer = &saved_json()["frames"][0]["layers"][0];
        assert_eq!(layer["type"], "SECTION");
        assert_eq!(layer["tightBoundsEstimate"]["x"], -4.0, "sections have independent corners in the exporter too");
        assert_eq!(layer["tightBoundsEstimate"]["width"], 24.0);
        assert_eq!(layer["placementReliable"], true);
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
