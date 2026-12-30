//! Watchface check: read-only dial geometry audit for the selected frame(s) — or,
//! with no selection, every `S*_ACTIVE`/`S*_AOD` frame on the current page. It reports
//! (never fixes): the 466×466 size, AOD twin presence, layers reaching past the
//! r219 bezel-safe radius from the dial centre (fail) or the r205 content
//! boundary (warn), and `hand_*`/`idx_*` presence. The rules mirror the local
//! production audit (`audit_layout.py`); see this plugin's README for the limits
//! of deriving them from inspection bounds, local size and rotation.

use figcraft_plugin_sdk::{Input, Result, Value, call, entry, json, log, notify, serde_json};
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

/// One light `node.get` as discovery reads it: (name, type, page `absoluteBounds`,
/// local size, own rotation in degrees, child ids, visible, has own paint).
type LightRead = (String, String, Option<Bounds>, Option<(f64, f64)>, f64, Vec<u64>, bool, bool);

/// One frame's finished report: (frame, its checks, twin present).
type FrameReport = (RootInfo, Vec<Check>, bool);

/// One frame discovered for the check, before its layers are walked. `bounds` is
/// the page axis-aligned box; `size` is the frame's local (unrotated) size and
/// `rotation` its own rotation — a locally 466×466 frame rotated on the canvas
/// has an axis-aligned box larger than 466, which must not fail the size check.
struct RootInfo {
    id: u64,
    name: String,
    bounds: Option<Bounds>,
    size: Option<(f64, f64)>,
    rotation: f64,
    kids: Vec<u64>,
    visible: bool,
}

/// One walked layer: page `absoluteBounds`, its centre in page coordinates (the
/// axis-aligned box of a rotated rectangle is centred on the rectangle), its
/// local size, its effective rotation (own plus ancestors' *within* the dial,
/// in Figma degrees — ancestors above the dial frame are folded in afterwards
/// by `ancestor_candidates`), whether it is a container painting nothing of its
/// own, and whether that world rotation could not be established at all (the
/// overflow metric then falls back to the axis-aligned box corners).
struct LayerInfo {
    name: String,
    ty: String,
    bounds: Option<Bounds>,
    centre: Option<(f64, f64)>,
    size: Option<(f64, f64)>,
    rotation: f64,
    paintless_container: bool,
    visible: bool,
    world_rotation_unknown: bool,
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

/// Whether an engine type name denotes a container that can hold painted
/// children while painting nothing itself.
fn is_container_type(ty: &str) -> bool {
    matches!(ty, "FRAME" | "GROUP" | "COMPONENT" | "COMPONENT_SET" | "SECTION" | "INSTANCE")
}

/// Bounds a name for DISPLAY (at most 512 chars: first 384, an ellipsis,
/// last 127) so retained detail strings and the serialized report cannot
/// carry unbounded copies and blow the sandbox memory cap. Display only:
/// logic (variant/twin matching, `_arc`/`_prog` exemptions, `hand_`/`idx_`
/// presence) always runs on the full name — truncating the stored name
/// would lose a middle marker and break twin matching for long names whose
/// tails differ by suffix length.
fn bounded_name(name: &str) -> String {
    let total = name.chars().count();
    if total <= 512 {
        return name.to_string();
    }
    let prefix: String = name.chars().take(384).collect();
    let suffix: String = name.chars().skip(total - 127).collect();
    format!("{prefix}…{suffix}")
}

/// A light targeted read (name, type, page bounds, local size, rotation,
/// visibility, child ids, and own-paint presence). The paint fields answer only
/// "painted or not" for the container exemption; the engine reports them only
/// when non-empty, and a hidden paint entry still arrives (with
/// `"visible": false`) while the renderer skips it — so presence alone is not
/// the signal, a visible entry is.
fn read_light(engine: EngineCall, id: u64) -> Result<LightRead> {
    let node = engine(
        "node.get",
        &json!({"id": id, "fields": ["name", "type", "absoluteBounds", "width", "height", "rotation", "visible", "fills", "strokes", "effects"]}),
    )?;
    let kids: Vec<u64> = node["children"].as_array().map(|a| a.iter().filter_map(|c| c["id"].as_u64()).collect()).unwrap_or_default();
    let size = match (node["width"].as_f64(), node["height"].as_f64()) {
        (Some(w), Some(h)) => Some((w, h)),
        _ => None,
    };
    let painted = ["fills", "strokes", "effects"]
        .iter()
        .any(|key| node[*key].as_array().is_some_and(|a| a.iter().any(|entry| entry["visible"].as_bool().unwrap_or(true))));
    Ok((
        node["name"].as_str().unwrap_or_default().to_string(),
        node["type"].as_str().unwrap_or_default().to_string(),
        bounds_of(&node),
        size,
        node["rotation"].as_f64().unwrap_or(0.0),
        kids,
        node["visible"].as_bool().unwrap_or(true),
        painted,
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
            let (name, ty, bounds, size, rotation, kids, visible, _) = read_light(engine, id)?;
            if ty == "FRAME" {
                roots.push(RootInfo { id, name, bounds, size, rotation, kids, visible });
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
        let (name, ty, bounds, size, rotation, kids, visible, _) = read_light(engine, id)?;
        if ty == "FRAME" && is_dial_frame_name(&name) {
            roots.push(RootInfo { id, name, bounds, size, rotation, kids, visible });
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
    // (id, effective visibility of the parent chain, accumulated rotation of the
    // parent chain including the root frame's own rotation)
    let mut stack: Vec<(u64, bool, f64)> = root.kids.iter().rev().map(|&id| (id, root.visible, root.rotation)).collect();
    let mut complete = true;
    while let Some((id, parent_visible, parent_rotation)) = stack.pop() {
        if !seen.insert(id) {
            continue;
        }
        if *budget == 0 {
            *truncated = true;
            complete = false;
            break;
        }
        *budget -= 1;
        let (name, ty, bounds, size, rotation, kids, visible, painted) = read_light(engine, id)?;
        let effective_visible = parent_visible && visible;
        let effective_rotation = parent_rotation + rotation;
        let centre = bounds.map(|(x, y, w, h)| (x + w / 2.0, y + h / 2.0));
        let paintless_container = is_container_type(&ty) && !painted;
        layers.push(LayerInfo {
            name,
            ty,
            bounds,
            centre,
            size,
            rotation: effective_rotation,
            paintless_container,
            visible: effective_visible,
            world_rotation_unknown: false,
        });
        stack.extend(kids.iter().rev().map(|&kid| (kid, effective_visible, effective_rotation)));
    }
    Ok((layers, complete))
}

/// Normalises an angle in degrees to (-90, 90] modulo 180: a rectangle's
/// corner set (and its axis-aligned box) is unchanged by a half turn, so an
/// ancestor rotation only matters modulo 180.
fn norm180(angle: f64) -> f64 {
    let a = angle % 180.0;
    if a <= -90.0 {
        a + 180.0
    } else if a > 90.0 {
        a - 180.0
    } else {
        a
    }
}

/// Whether the reported box dims match a `w`x`h` box rotated `theta` degrees
/// (Figma convention) within inspection rounding: a box at world rotation
/// `theta` reports `absoluteBounds` dims `w|c|+h|s|` by `w|s|+h|c|`.
fn dims_match(w: f64, h: f64, theta_deg: f64, bw: f64, bh: f64) -> bool {
    let t = theta_deg.to_radians();
    let (c, s) = (t.cos().abs(), t.sin().abs());
    let tol = 0.75 + 0.002 * w.max(h);
    (w * c + h * s - bw).abs() <= tol && (w * s + h * c - bh).abs() <= tol
}

/// One hypothesis for the ancestors *above* the dial frame: a shared
/// rotation `A` (degrees, modulo 180) and whether that chain reflects the
/// dial (an odd number of flips — Flip vertical/horizontal — above or on the
/// frame itself). Inspection derives rotation from a transform's first axis
/// and reports no reflection, so a flipped dial's descendants accumulate
/// rotation with the opposite sign; the corner set of a reflected box is the
/// corner set of a rotation by the effective angle below, so the hypothesis
/// only needs the effective angle per layer.
type AncestorCandidate = (f64, bool);

/// A layer's world rotation under a candidate: below-dial accumulation
/// negated when the chain above it reflects, plus the candidate rotation.
fn effective_rotation(theta_below: f64, cand: AncestorCandidate) -> f64 {
    if cand.1 { cand.0 - theta_below } else { theta_below + cand.0 }
}

/// The ancestor hypotheses consistent with the reported boxes. Inspection
/// reports each layer's local rotation and its page axis-aligned box, but not
/// its ancestors, so a dial nested in a rotated group would otherwise combine
/// local corner vectors with page-space offsets in different coordinate
/// spaces. Every layer with a known local size constrains the unknown shared
/// hypothesis: its box dims must match its effective world rotation under
/// it. A non-square layer fixes `|cos|`/`|sin|` of that rotation (two
/// effective angles, each read in the normal and the reflected family);
/// candidates (plus the prior `(0, false)`, an unflipped dial directly on
/// the page) that stay consistent with *every* reported box — the dial's
/// included — survive. Each survivor's mirror to the opposite reflection
/// parity is also kept when it fits every box, so square-only dials (no
/// non-square box to generate a flipped candidate) keep both parities.
/// Box dims alone cannot fix the sign of `A` or the
/// reflection parity, so several candidates can survive together: the
/// caller keeps them all, picks the smallest surviving `|A|` only for the
/// reported radii, and treats the overflow checks as indeterminate when the
/// survivors would classify a layer differently. An empty result (no
/// candidate consistent — scaled/sheared ancestors) falls back to the
/// enclosing-box metric for the frame's layers.
fn ancestor_candidates(root: &RootInfo, layers: &[LayerInfo]) -> Vec<AncestorCandidate> {
    // (local w, local h, box w, box h, rotation accumulated below the dial)
    let mut constraints: Vec<(f64, f64, f64, f64, f64)> = Vec::new();
    if let (Some((w, h)), Some((_, _, bw, bh))) = (root.size, root.bounds)
        && w > 0.0
        && h > 0.0
    {
        constraints.push((w, h, bw, bh, root.rotation));
    }
    for layer in layers {
        if let (Some((w, h)), Some((_, _, bw, bh))) = (layer.size, layer.bounds)
            && w > 0.0
            && h > 0.0
        {
            constraints.push((w, h, bw, bh, layer.rotation));
        }
    }
    if constraints.is_empty() {
        return vec![(0.0, false)];
    }
    let mut candidates: Vec<AncestorCandidate> = vec![(0.0, false)];
    if let Some(&(w, h, bw, bh, theta_below)) = constraints.iter().find(|&&(w, h, _, _, _)| (w - h).abs() > 0.5) {
        // Solve |cos| and |sin| of the world rotation from the box dims:
        // [w h; h w] * [c; s] = [bw; bh].
        let det = w * w - h * h;
        let (c, s) = ((w * bw - h * bh) / det, (w * bh - h * bw) / det);
        if (-0.05..=1.05).contains(&c) && (-0.05..=1.05).contains(&s) {
            let alpha = s.max(0.0).atan2(c.max(0.0)).to_degrees();
            // Each effective angle read in both families: normally
            // `A = theta - below`, reflected `A = theta + below`.
            let generated = [
                (norm180(alpha - theta_below), false),
                (norm180(-alpha - theta_below), false),
                (norm180(alpha + theta_below), true),
                (norm180(-alpha + theta_below), true),
            ];
            for cand in generated {
                if !candidates.iter().any(|&have| have.1 == cand.1 && (have.0 - cand.0).abs() < 1e-9) {
                    candidates.push(cand);
                }
            }
        }
    }
    let mut survivors: Vec<AncestorCandidate> = candidates
        .into_iter()
        .filter(|&cand| constraints.iter().all(|&(w, h, bw, bh, theta_below)| dims_match(w, h, effective_rotation(theta_below, cand), bw, bh)))
        .collect();
    // Keep reflection ambiguity when every layer is square: no non-square
    // box ever generated a flipped candidate above, but a flipped parity
    // can still fit every square box (dims use |cos|/|sin|). Mirror each
    // survivor to the opposite parity when the mirror also satisfies all
    // constraints, so a square-only dial retains both parities and the
    // caller's ambiguity check can skip rather than guess.
    let snapshot = survivors.clone();
    for &(angle, flipped) in &snapshot {
        let mirrored = (angle, !flipped);
        if survivors.iter().any(|&have| have.1 == mirrored.1 && (have.0 - mirrored.0).abs() < 1e-9) {
            continue;
        }
        if constraints.iter().all(|&(w, h, bw, bh, theta_below)| dims_match(w, h, effective_rotation(theta_below, mirrored), bw, bh)) {
            survivors.push(mirrored);
        }
    }
    survivors
}

/// The overflow band of a reach for one layer, mirroring `frame_checks`:
/// 0 = inside r205, 1 = warn band, 2 = fail band. Text warns past r221 and
/// never fails on its box; other layers fail past r219.
fn overflow_band(ty: &str, reach: f64) -> u8 {
    if ty == "TEXT" {
        u8::from(reach > DIAL_CONTENT_R + 16.0)
    } else if reach > DIAL_R {
        2
    } else {
        u8::from(reach > DIAL_CONTENT_R)
    }
}

/// Whether the layers `frame_checks` would judge classify differently under
/// two surviving ancestor-rotation candidates — in which case the reported
/// boxes do not establish the world orientation and the overflow checks are
/// indeterminate for this frame. Layers exempt or invisible in `frame_checks`
/// are not judged, and a size-less layer's box reach does not depend on the
/// candidate at all.
fn ancestor_ambiguous(centre: (f64, f64), layers: &[LayerInfo], candidates: &[AncestorCandidate]) -> bool {
    if candidates.len() < 2 {
        return false;
    }
    layers.iter().any(|layer| {
        if !layer.visible || layer.name.starts_with("bg_") || layer.paintless_container {
            return false;
        }
        if layer.name.starts_with("prog_") || layer.name.contains("_prog") || layer.name.contains("_arc") {
            return false;
        }
        let (Some(layer_centre), Some(size)) = (layer.centre, layer.size) else {
            return false;
        };
        let offset = (layer_centre.0 - centre.0, layer_centre.1 - centre.1);
        let first = overflow_band(&layer.ty, actual_reach(offset, size, effective_rotation(layer.rotation, candidates[0])));
        candidates.iter().skip(1).any(|&cand| overflow_band(&layer.ty, actual_reach(offset, size, effective_rotation(layer.rotation, cand))) != first)
    })
}

/// The farthest corner radius of a page axis-aligned box from the dial centre —
/// the fallback overflow metric when a layer's local size is unknown.
fn corner_reach(bounds: Bounds, centre: (f64, f64)) -> f64 {
    let (x, y, w, h) = bounds;
    [(x, y), (x + w, y), (x, y + h), (x + w, y + h)].iter().map(|&(px, py)| (px - centre.0).hypot(py - centre.1)).fold(0.0, f64::max)
}

/// The farthest *actual* corner radius of a locally `size` box whose centre sits
/// `offset` from the dial centre and which is rotated by `rotation` degrees
/// (Figma convention: positive turns counter-clockwise on screen, i.e. in
/// y-down page coordinates a local vector `(dx, dy)` maps to
/// `(dx·cos φ + dy·sin φ, −dx·sin φ + dy·cos φ)`). The axis-aligned box's corners
/// reach strictly farther for a rotated sparse box (a tangential 40×4 tick
/// centred 145 px along each axis has actual corners at r≈208 where its
/// enclosing box reaches r≈227), so failing on the box would condemn layers
/// that never paint outside the boundary.
fn actual_reach(offset: (f64, f64), size: (f64, f64), rotation: f64) -> f64 {
    let phi = rotation.to_radians();
    let (sin, cos) = (phi.sin(), phi.cos());
    let (hw, hh) = (size.0 / 2.0, size.1 / 2.0);
    [(-hw, -hh), (hw, -hh), (-hw, hh), (hw, hh)]
        .iter()
        .map(|&(dx, dy)| (offset.0 + dx * cos + dy * sin).hypot(offset.1 - dx * sin + dy * cos))
        .fold(0.0, f64::max)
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
/// walk cut short by the layer budget: partial never reads as success. The
/// overflow checks are likewise `skipped`, never pass, when the dial centre or
/// a visible layer's bounds are unreadable, or when surviving ancestor-rotation
/// candidates would classify a judged layer differently (`ambiguous_ancestor`).
fn frame_checks(root: &RootInfo, layers: &[LayerInfo], twin_present: bool, variant: &str, examined: bool, ambiguous_ancestor: bool) -> Vec<Check> {
    let mut checks = Vec::new();
    // Display copies are bounded; matching/exemption logic above and below
    // always uses the full names (see `bounded_name`).
    let shown_root = bounded_name(&root.name);
    // Local size first: a rotated 466×466 frame's axis-aligned box is larger
    // than 466 on both axes and must not warn. Fall back to the box dims when
    // no local size was reported.
    let root_size = root.size.or_else(|| root.bounds.map(|(_, _, w, h)| (w, h)));
    let size_ok = matches!(root_size, Some((w, h)) if w == DIAL_SIZE && h == DIAL_SIZE);
    checks.push(if size_ok {
        Check { id: "size", status: "pass", detail: format!("{} is 466x466", shown_root) }
    } else {
        let detail = match root_size {
            Some((w, h)) => format!("{} is {w}x{h}, not 466x466", shown_root),
            None => format!("{} has no readable bounds", shown_root),
        };
        Check { id: "size", status: "warn", detail }
    });
    if variant != "other" {
        checks.push(if twin_present {
            Check {
                id: "aod-twin",
                status: "pass",
                detail: format!("{} has its {} twin", shown_root, if variant == "active" { "AOD" } else { "ACTIVE" }),
            }
        } else {
            Check {
                id: "aod-twin",
                status: "warn",
                detail: format!("{} has no {} twin among the discovered frames", shown_root, if variant == "active" { "_AOD" } else { "_ACTIVE" }),
            }
        });
    }
    // Dial centre in page coordinates: the axis-aligned box of the (possibly
    // rotated) frame is centred on the frame's centre.
    let centre = root.bounds.map(|(x, y, w, h)| (x + w / 2.0, y + h / 2.0));
    let mut fails: Vec<String> = Vec::new();
    let mut warns: Vec<String> = Vec::new();
    let mut furniture: Vec<(f64, String)> = Vec::new();
    let mut estimates = 0usize;
    let mut unreadable = 0usize;
    if let Some(centre) = centre {
        for layer in layers {
            if !layer.visible || layer.name.starts_with("bg_") {
                continue;
            }
            // A container painting nothing of its own (a fill-free layout row
            // like `comp_stats`) has no artwork at its own box — its painted
            // children are judged individually below as their own entries.
            if layer.paintless_container {
                continue;
            }
            if layer.name.starts_with("prog_") || layer.name.contains("_prog") || layer.name.contains("_arc") {
                continue;
            }
            let Some(bounds) = layer.bounds else {
                unreadable += 1;
                continue;
            };
            let reach = match (layer.centre, layer.size) {
                (Some(layer_centre), Some(size)) if !layer.world_rotation_unknown => {
                    actual_reach((layer_centre.0 - centre.0, layer_centre.1 - centre.1), size, layer.rotation)
                }
                _ => corner_reach(bounds, centre),
            };
            if layer.ty == "TEXT" {
                if reach > DIAL_CONTENT_R + 16.0 {
                    warns.push(format!("{} r={reach:.1}", bounded_name(&layer.name)));
                }
                continue;
            }
            if reach > DIAL_R {
                // An enclosing-box reach overstates a rotated layer, so on
                // the unknown-rotation fallback it is an estimate, never a
                // definitive failure: warn with the estimate named instead.
                if layer.world_rotation_unknown {
                    estimates += 1;
                    warns.push(format!("{} r={reach:.1} (enclosing-box estimate)", bounded_name(&layer.name)));
                } else {
                    fails.push(format!("{} r={reach:.1}", bounded_name(&layer.name)));
                }
            } else if reach > DIAL_CONTENT_R {
                if is_furniture(&layer.name) {
                    furniture.push((reach, bounded_name(&layer.name)));
                } else {
                    warns.push(format!("{} r={reach:.1}", bounded_name(&layer.name)));
                }
            }
        }
    }
    let overflow_skip: Option<String> = if !examined {
        Some("not examined (children off or layer cap reached)".to_string())
    } else if ambiguous_ancestor {
        Some("ancestor rotation ambiguous from the reported boxes — overflow indeterminate".to_string())
    } else if centre.is_none() {
        Some("dial centre unreadable (frame bounds missing)".to_string())
    } else if unreadable > 0 {
        Some(format!("{unreadable} visible layer(s) had no readable bounds"))
    } else {
        None
    };
    checks.push(if let Some(reason) = &overflow_skip {
        Check { id: "overflow-fail", status: "skipped", detail: reason.clone() }
    } else if fails.is_empty() {
        Check {
            id: "overflow-fail",
            status: "pass",
            detail: if estimates > 0 {
                format!("no element definitively past r{DIAL_R:.0} ({estimates} enclosing-box estimate(s) in overflow-warn)")
            } else {
                format!("no element past r{DIAL_R:.0}")
            },
        }
    } else {
        let names: Vec<String> = fails.clone();
        Check { id: "overflow-fail", status: "fail", detail: format!("{} element(s) past r{DIAL_R:.0}: {}", fails.len(), name_list(&names)) }
    });
    if let Some((max_reach, max_name)) = furniture.iter().max_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal)) {
        warns.push(format!("dial furniture past r{DIAL_CONTENT_R:.0}: {} element(s) (max r={max_reach:.1}: {max_name})", furniture.len()));
    }
    checks.push(if let Some(reason) = &overflow_skip {
        Check { id: "overflow-warn", status: "skipped", detail: reason.clone() }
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
    // Twin presence is decided on the full names up front; roots are then
    // MOVED into the reports (no second full copy of every name retained).
    let names: HashSet<&str> = roots.iter().map(|root| root.name.as_str()).collect();
    let twin_flags: Vec<bool> = roots
        .iter()
        .map(|root| {
            let (_, twin) = variant_of(&root.name);
            twin.as_deref().is_some_and(|t| names.contains(t))
        })
        .collect();
    let mut budget = MAX_LAYERS;
    let mut frames = Vec::new();
    for (root, twin_present) in roots.into_iter().zip(twin_flags) {
        let (variant, _) = variant_of(&root.name);
        let (mut layers, examined) = collect_layers(engine, &root, inside, &mut budget, &mut truncated)?;
        // Fold in the rotation of the ancestors above the dial (recovered
        // from the reported boxes). Several candidates can stay consistent
        // with every box (dims fix no sign): the smallest surviving |A| is
        // used for the reported radii, but when the survivors would classify
        // a judged layer differently the world orientation is not
        // established and the overflow checks skip instead of guessing.
        // No consistent candidate at all falls back to enclosing-box corners.
        let candidates = ancestor_candidates(&root, &layers);
        let ambiguous_ancestor = match root.bounds {
            Some((x, y, w, h)) => ancestor_ambiguous((x + w / 2.0, y + h / 2.0), &layers, &candidates),
            None => false,
        };
        match candidates.iter().min_by(|a, b| a.0.abs().partial_cmp(&b.0.abs()).unwrap_or(std::cmp::Ordering::Equal)) {
            Some(&chosen) => {
                for layer in &mut layers {
                    layer.rotation = effective_rotation(layer.rotation, chosen);
                }
            }
            None => {
                for layer in &mut layers {
                    layer.world_rotation_unknown = true;
                }
            }
        }
        let checks = frame_checks(&root, &layers, twin_present, variant, examined, ambiguous_ancestor);
        frames.push((root, checks, twin_present));
    }
    Ok((frames, truncated, skipped_non_frame))
}

impl Clone for RootInfo {
    fn clone(&self) -> Self {
        RootInfo {
            id: self.id,
            name: self.name.clone(),
            bounds: self.bounds,
            size: self.size,
            rotation: self.rotation,
            kids: self.kids.clone(),
            visible: self.visible,
        }
    }
}

/// Detail log lines must stay under the sandbox log caps (1,000 lines, 8 KiB per
/// line, 1 MiB total — breaching any aborts the run before notify/result): emit
/// at most this many check lines, then one disclosure line naming how many were
/// omitted. The full detail survives in the result JSON, subject to its
/// size bound (names there are display-bounded; logic uses full names).
const MAX_CHECK_LOG_LINES: usize = 900;
/// Per-line byte cap for log output (sandbox limit is 8 KiB/line).
const MAX_LOG_LINE_BYTES: usize = 8000;
/// Cumulative log-byte budget for detail lines (sandbox total is 1 MiB; the
/// disclosure line gets the reserved tail below).
const MAX_LOG_TOTAL_BYTES: usize = 512 * 1024;
const LOG_DISCLOSURE_RESERVE: usize = 128;

/// Truncates one log line to `max` bytes at a UTF-8 character boundary, with an
/// ellipsis when cut. Frame names may be truncated *in the log*; the
/// result JSON carries display-bounded names, subject to its size bound.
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
            push(
                format!("watchface-check: {} {} [{}] {}", bounded_name(&root.name), check.id, check.status, check.detail),
                &mut lines,
                &mut omitted,
                &mut bytes,
            );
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
        lines.push(format!(
            "watchface-check: …and {omitted} more check line(s) not logged (full detail in the result JSON, subject to its size bound)"
        ));
    }
    lines
}

/// The serialized report must stay under the host's one-message cap
/// (16 MiB for the single `set_output` call): frame names repeat across the
/// name field and check details, so a capped discovery of long-named frames
/// can exceed it from names alone. Bound by truncating long strings in
/// stages until the serialized report fits with headroom; structure, ids,
/// statuses and counts are untouched (only over-long text is cut).
const MAX_REPORT_BYTES: usize = 8 * 1024 * 1024;

fn truncate_strings(value: &mut Value, cap: usize) {
    match value {
        Value::String(s) => {
            if s.len() > cap {
                let cut = s.floor_char_boundary(cap.saturating_sub(3));
                s.truncate(cut);
                s.push('…');
            }
        }
        Value::Array(items) => {
            for item in items {
                truncate_strings(item, cap);
            }
        }
        Value::Object(map) => {
            for (key, item) in map {
                if !matches!(key.as_str(), "id" | "status" | "variant") {
                    truncate_strings(item, cap);
                }
            }
        }
        _ => {}
    }
}

fn bounded_report(mut value: Value) -> Result<Value> {
    for cap in [None, Some(1024), Some(256), Some(64), Some(32), Some(16)] {
        if let Some(cap) = cap {
            truncate_strings(&mut value, cap);
        }
        let bytes = serde_json::to_string(&value).map_err(|e| format!("Could not serialize watchface report: {e}"))?.len();
        if bytes <= MAX_REPORT_BYTES {
            return Ok(value);
        }
    }
    Err("Watchface report still exceeds 8 MiB after shortening display text".into())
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
        let report_size = root.size.or_else(|| root.bounds.map(|b| (b.2, b.3)));
        frame_values.push(json!({
            "name": bounded_name(&root.name),
            "width": report_size.map(|s| s.0),
            "height": report_size.map(|s| s.1),
            "variant": variant_of(&root.name).0,
            "aodTwin": twin_present,
            "checks": checks.iter().map(|c| json!({"id": c.id, "status": c.status, "detail": c.detail})).collect::<Vec<_>>(),
        }));
    }
    let partial_note = if truncated { " — partial: discovery or layer cap reached" } else { "" };
    let skipped_note = if skipped_non_frame > 0 { format!(" ({skipped_non_frame} non-frame selection(s) skipped)") } else { String::new() };
    // Bound the report before notifying, so the notification never precedes
    // (or claims) an unbounded result.
    let report = bounded_report(json!({
        "frames": frame_values,
        "fails": fails,
        "warnings": warns,
        "truncated": truncated,
        "skippedNonFrame": skipped_non_frame,
    }))?;
    notify(&format!("Watchface check: {} frame(s), {} fail(s), {} warning(s){partial_note}{skipped_note}", frames.len(), fails, warns));
    Ok(report)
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
            4 => {
                // Paintless layout container: `comp_stats` (80) is a fill-free
                // 466-wide row at rel y=348 whose own box corners reach ~r260,
                // holding one centred steps rect that itself sits well inside.
                nodes.insert(60, ("S01_ACTIVE".to_string(), "FRAME".to_string(), (100.0, 200.0, 466.0, 466.0)));
                nodes.insert(80, ("comp_stats".to_string(), "FRAME".to_string(), (100.0, 548.0, 466.0, 40.0)));
                nodes.insert(61, ("comp_steps".to_string(), "RECTANGLE".to_string(), (318.0, 560.0, 30.0, 20.0)));
                nodes.insert(62, ("hand_hour".to_string(), "RECTANGLE".to_string(), (320.0, 280.0, 10.0, 120.0)));
                nodes.insert(64, ("idx_12".to_string(), "RECTANGLE".to_string(), (328.0, 220.0, 10.0, 20.0)));
                kids.insert(77, vec![60]);
                kids.insert(60, vec![80, 62, 64]);
                kids.insert(80, vec![61]);
                // No fills/strokes/effects extra on 80: the fake reports no paint.
            }
            5 => {
                // Mode 4's row, but painted (a fill of its own): the container's
                // own box now counts and fails at ~r260.
                nodes.insert(60, ("S01_ACTIVE".to_string(), "FRAME".to_string(), (100.0, 200.0, 466.0, 466.0)));
                nodes.insert(80, ("comp_stats".to_string(), "FRAME".to_string(), (100.0, 548.0, 466.0, 40.0)));
                nodes.insert(61, ("comp_steps".to_string(), "RECTANGLE".to_string(), (318.0, 560.0, 30.0, 20.0)));
                nodes.insert(62, ("hand_hour".to_string(), "RECTANGLE".to_string(), (320.0, 280.0, 10.0, 120.0)));
                nodes.insert(64, ("idx_12".to_string(), "RECTANGLE".to_string(), (328.0, 220.0, 10.0, 20.0)));
                kids.insert(77, vec![60]);
                kids.insert(60, vec![80, 62, 64]);
                kids.insert(80, vec![61]);
                extras.insert(80, figcraft_plugin_sdk::json!({"fills": [{"type": "SOLID"}]}));
            }
            6 => {
                // A tangential 40x4 rect centred (145,145) from the dial centre,
                // rotated 45 degrees: actual corners reach ~r208 (warn band),
                // its axis-aligned box corners would reach ~r227 (fail band).
                nodes.insert(60, ("S01_ACTIVE".to_string(), "FRAME".to_string(), (100.0, 200.0, 466.0, 466.0)));
                nodes.insert(66, ("comp_tangential".to_string(), "RECTANGLE".to_string(), (462.44, 562.44, 31.11, 31.11)));
                nodes.insert(62, ("hand_hour".to_string(), "RECTANGLE".to_string(), (320.0, 280.0, 10.0, 120.0)));
                nodes.insert(64, ("idx_12".to_string(), "RECTANGLE".to_string(), (328.0, 220.0, 10.0, 20.0)));
                kids.insert(77, vec![60]);
                kids.insert(60, vec![66, 62, 64]);
                extras.insert(66, figcraft_plugin_sdk::json!({"rotation": 45, "width": 40, "height": 4}));
            }
            7 => {
                // One visible layer (61) reports no readable bounds at all.
                nodes.insert(60, ("S01_ACTIVE".to_string(), "FRAME".to_string(), (100.0, 200.0, 466.0, 466.0)));
                nodes.insert(61, ("comp_steps".to_string(), "RECTANGLE".to_string(), (318.0, 300.0, 30.0, 20.0)));
                nodes.insert(62, ("hand_hour".to_string(), "RECTANGLE".to_string(), (320.0, 280.0, 10.0, 120.0)));
                nodes.insert(64, ("idx_12".to_string(), "RECTANGLE".to_string(), (328.0, 220.0, 10.0, 20.0)));
                kids.insert(77, vec![60]);
                kids.insert(60, vec![61, 62, 64]);
                extras.insert(61, figcraft_plugin_sdk::json!({"absoluteBounds": null}));
            }
            8 => {
                // The frame itself reports no readable bounds: no dial centre.
                nodes.insert(60, ("S01_ACTIVE".to_string(), "FRAME".to_string(), (100.0, 200.0, 466.0, 466.0)));
                nodes.insert(62, ("hand_hour".to_string(), "RECTANGLE".to_string(), (320.0, 280.0, 10.0, 120.0)));
                nodes.insert(64, ("idx_12".to_string(), "RECTANGLE".to_string(), (328.0, 220.0, 10.0, 20.0)));
                kids.insert(77, vec![60]);
                kids.insert(60, vec![62, 64]);
                extras.insert(60, figcraft_plugin_sdk::json!({"absoluteBounds": null}));
            }
            9 => {
                // A locally 466x466 frame rotated 30 degrees on the canvas: its
                // axis-aligned box is ~637x637 centred on the same centre.
                nodes.insert(60, ("S01_ACTIVE".to_string(), "FRAME".to_string(), (14.7, 114.7, 636.6, 636.6)));
                nodes.insert(62, ("hand_hour".to_string(), "RECTANGLE".to_string(), (320.0, 280.0, 10.0, 120.0)));
                nodes.insert(64, ("idx_12".to_string(), "RECTANGLE".to_string(), (328.0, 220.0, 10.0, 20.0)));
                kids.insert(77, vec![60]);
                kids.insert(60, vec![62, 64]);
                extras.insert(60, figcraft_plugin_sdk::json!({"rotation": 30, "width": 466, "height": 466}));
            }
            10 => {
                // The review's ancestor case: the dial (own rotation 0) sits
                // under a +45deg ancestor that inspection never reports. Its
                // axis-aligned box is the 466x466 square turned 45deg about
                // the centre (333,433): 466*(cos45+sin45) = 659.02 wide. The
                // 40x4 child is rotated +45 below the dial, so its world
                // rotation is 90deg: dial-space centre offset (145,145)
                // turns to page offset (205.06, 0), box 4x40 at (536.06,413).
                // Actual corners reach r208.02 (warn); judging the corners
                // at +45 (dial-only rotation) against the page offset gives
                // r220.98 — a false overflow-fail.
                nodes.insert(60, ("S01_ACTIVE".to_string(), "FRAME".to_string(), (3.49, 103.49, 659.02, 659.02)));
                nodes.insert(66, ("comp_tangential".to_string(), "RECTANGLE".to_string(), (536.06, 413.0, 4.0, 40.0)));
                nodes.insert(62, ("hand_hour".to_string(), "RECTANGLE".to_string(), (320.0, 280.0, 10.0, 120.0)));
                nodes.insert(64, ("idx_12".to_string(), "RECTANGLE".to_string(), (328.0, 220.0, 10.0, 20.0)));
                kids.insert(77, vec![60]);
                kids.insert(60, vec![66, 62, 64]);
                extras.insert(60, figcraft_plugin_sdk::json!({"width": 466, "height": 466}));
                extras.insert(66, figcraft_plugin_sdk::json!({"rotation": 45, "width": 40, "height": 4}));
            }
            11 => {
                // The review's ambiguity case: a 466x466 dial under a -30deg
                // ancestor (box 636.57x636.57) with one 40x4 child at page
                // offset (100,-175) and no below-dial rotation. Box dims fix
                // |cos|/|sin| only, so ancestor candidates +30 and -30 both
                // fit every reported box — but they place the child's actual
                // corners at r220.0 (fail) and r204.6 (inside) respectively.
                // The frame's size extras only; the child reports no rotation.
                nodes.insert(60, ("S01_ACTIVE".to_string(), "FRAME".to_string(), (14.71, 114.71, 636.57, 636.57)));
                nodes.insert(66, ("comp_tangential".to_string(), "RECTANGLE".to_string(), (414.68, 246.27, 36.64, 23.46)));
                nodes.insert(62, ("hand_hour".to_string(), "RECTANGLE".to_string(), (320.0, 280.0, 10.0, 120.0)));
                nodes.insert(64, ("idx_12".to_string(), "RECTANGLE".to_string(), (328.0, 220.0, 10.0, 20.0)));
                kids.insert(77, vec![60]);
                kids.insert(60, vec![66, 62, 64]);
                extras.insert(60, figcraft_plugin_sdk::json!({"width": 466, "height": 466}));
                extras.insert(66, figcraft_plugin_sdk::json!({"width": 40, "height": 4}));
            }
            12 => {
                // A vertically flipped dial: inspection reports the child's
                // local rotation (+30) but no reflection, so the unflipped
                // reading puts its corners at r220.0 (fail) while the flipped
                // reading (-30) reaches r204.6 (inside). Box dims match both,
                // so overflow is indeterminate, never a guessed failure.
                nodes.insert(60, ("S01_ACTIVE".to_string(), "FRAME".to_string(), (100.0, 200.0, 466.0, 466.0)));
                nodes.insert(66, ("comp_tangential".to_string(), "RECTANGLE".to_string(), (414.68, 246.27, 36.64, 23.46)));
                nodes.insert(62, ("hand_hour".to_string(), "RECTANGLE".to_string(), (320.0, 280.0, 10.0, 120.0)));
                nodes.insert(64, ("idx_12".to_string(), "RECTANGLE".to_string(), (328.0, 220.0, 10.0, 20.0)));
                kids.insert(77, vec![60]);
                kids.insert(60, vec![66, 62, 64]);
                extras.insert(60, figcraft_plugin_sdk::json!({"width": 466, "height": 466}));
                extras.insert(66, figcraft_plugin_sdk::json!({"rotation": 30, "width": 40, "height": 4}));
            }
            13 => {
                // Mode 5's painted row, but its fill is hidden: the entry
                // still arrives with visible:false and the renderer draws
                // nothing, so the container box is exempt like the empty row.
                nodes.insert(60, ("S01_ACTIVE".to_string(), "FRAME".to_string(), (100.0, 200.0, 466.0, 466.0)));
                nodes.insert(80, ("comp_stats".to_string(), "FRAME".to_string(), (100.0, 548.0, 466.0, 40.0)));
                nodes.insert(61, ("comp_steps".to_string(), "RECTANGLE".to_string(), (318.0, 560.0, 30.0, 20.0)));
                nodes.insert(62, ("hand_hour".to_string(), "RECTANGLE".to_string(), (320.0, 280.0, 10.0, 120.0)));
                nodes.insert(64, ("idx_12".to_string(), "RECTANGLE".to_string(), (328.0, 220.0, 10.0, 20.0)));
                kids.insert(77, vec![60]);
                kids.insert(60, vec![80, 62, 64]);
                kids.insert(80, vec![61]);
                extras.insert(80, figcraft_plugin_sdk::json!({"fills": [{"type": "SOLID", "visible": false}]}));
            }
            14 => {
                // Enclosing-box fallback: a dial under a 45deg ancestor with
                // only square layers — no candidate survives (the 0deg prior
                // contradicts the dial's 659.02 box), so the 22x22 layer at
                // page offset (145,145) is measured by its box corners
                // (r227.1) instead of its true corners (r216.3). That reach
                // is an estimate: warn, never fail.
                nodes.insert(60, ("S01_ACTIVE".to_string(), "FRAME".to_string(), (3.49, 103.49, 659.02, 659.02)));
                nodes.insert(66, ("comp_square".to_string(), "RECTANGLE".to_string(), (462.44, 562.44, 31.11, 31.11)));
                nodes.insert(62, ("hand_hour".to_string(), "RECTANGLE".to_string(), (320.0, 280.0, 10.0, 120.0)));
                nodes.insert(64, ("idx_12".to_string(), "RECTANGLE".to_string(), (328.0, 220.0, 10.0, 20.0)));
                kids.insert(77, vec![60]);
                kids.insert(60, vec![66, 62, 64]);
                extras.insert(60, figcraft_plugin_sdk::json!({"width": 466, "height": 466}));
                extras.insert(66, figcraft_plugin_sdk::json!({"width": 22, "height": 22}));
            }
            15 => {
                // Square-only dial: every sized layer is square, so no
                // non-square box generates a reflected candidate. The
                // 40x40 child at page centre (493,543) (offset (160,110)
                // from the dial centre (333,433)) with local rotation
                // +30deg reaches r221.0 unreflected (fail band) but
                // r216.5 reflected at -30deg (warn band); its box dims
                // (54.64 = 40*(cos30+sin30)) fit both parities, so
                // overflow is indeterminate, never a guessed failure.
                nodes.insert(60, ("S01_ACTIVE".to_string(), "FRAME".to_string(), (100.0, 200.0, 466.0, 466.0)));
                nodes.insert(66, ("comp_square".to_string(), "RECTANGLE".to_string(), (465.68, 515.68, 54.64, 54.64)));
                nodes.insert(62, ("hand_hour".to_string(), "RECTANGLE".to_string(), (320.0, 280.0, 10.0, 120.0)));
                nodes.insert(64, ("idx_12".to_string(), "RECTANGLE".to_string(), (328.0, 220.0, 10.0, 20.0)));
                kids.insert(77, vec![60]);
                kids.insert(60, vec![66, 62, 64]);
                extras.insert(60, figcraft_plugin_sdk::json!({"width": 466, "height": 466}));
                extras.insert(66, figcraft_plugin_sdk::json!({"rotation": 30, "width": 40, "height": 40}));
            }
            16 => {
                // Long twin names (>512 chars) plus a layer whose `_arc`
                // exemption marker sits in the middle of a 600-char name:
                // matching and exemptions run on full names, so the twins
                // still find each other and the arc layer stays exempt even
                // though its display name would be truncated.
                let base = format!("S{}_", "N".repeat(600));
                nodes.insert(60, (format!("{base}ACTIVE"), "FRAME".to_string(), (100.0, 200.0, 466.0, 466.0)));
                nodes.insert(70, (format!("{base}AOD"), "FRAME".to_string(), (700.0, 200.0, 466.0, 466.0)));
                nodes.insert(61, (format!("{}_arc{}", "x".repeat(400), "y".repeat(200)), "RECTANGLE".to_string(), (100.0, 200.0, 30.0, 30.0)));
                kids.insert(77, vec![60, 70]);
                kids.insert(60, vec![61]);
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
    fn a_paintless_container_box_does_not_fail_overflow() {
        // Mode 4: the fill-free `comp_stats` row's own box corners reach ~r260,
        // but it paints nothing — judged by its painted children, nothing fails.
        let _guard = test_lock();
        fake_seed(4);
        let result = run_fake(fake_engine, &[60], true);
        let frame = &result["frames"][0];
        assert_eq!(check(frame, "overflow-fail")["status"], "pass", "a paintless container box is not artwork");
        assert_eq!(result["fails"].as_u64(), Some(0));
    }

    #[test]
    fn a_painted_container_box_still_fails_overflow() {
        // Mode 5: the same row carrying its own fill counts as an element and
        // fails by its actual corners, naming the container.
        let _guard = test_lock();
        fake_seed(5);
        let result = run_fake(fake_engine, &[60], true);
        let frame = &result["frames"][0];
        let overflow = check(frame, "overflow-fail");
        assert_eq!(overflow["status"], "fail");
        assert!(overflow["detail"].as_str().expect("detail").contains("comp_stats"), "the painted container is named: {}", overflow["detail"]);
    }

    #[test]
    fn a_rotated_layer_whose_ancestor_angle_is_ambiguous_is_skipped() {
        // Mode 6: a tangential 40x4 rect rotated 45 degrees (actual corners
        // r208 at world rotation 45). But at exactly 45 degrees the box dims
        // are symmetric, so an ancestor rotation of +90 (world rotation 135,
        // corners r225) fits every reported box too: the candidate angles
        // classify this layer differently, the world orientation is not
        // established by the boxes, and overflow must skip rather than guess.
        // (Mode 10 pins the unambiguous counterpart, where the dial's own box
        // rules the other candidate out.)
        let _guard = test_lock();
        fake_seed(6);
        let result = run_fake(fake_engine, &[60], true);
        let frame = &result["frames"][0];
        for id in ["overflow-fail", "overflow-warn"] {
            let overflow = check(frame, id);
            assert_eq!(overflow["status"], "skipped", "{id} must not guess between the surviving candidates");
            assert!(overflow["detail"].as_str().expect("detail").contains("ambiguous"), "{id} says why: {}", overflow["detail"]);
        }
        assert_eq!(result["fails"].as_u64(), Some(0));
    }

    #[test]
    fn a_dial_whose_ancestor_sign_is_ambiguous_skips_overflow() {
        // Mode 11: the review's replay — a -30deg ancestor (true reach
        // r204.6, inside) vs the equally box-consistent +30 candidate
        // (r220.0, fail). Choosing either sign would invent a verdict, so
        // both overflow checks skip; size and presence are unaffected.
        let _guard = test_lock();
        fake_seed(11);
        let result = run_fake(fake_engine, &[60], true);
        let frame = &result["frames"][0];
        assert_eq!(check(frame, "size")["status"], "pass");
        for id in ["overflow-fail", "overflow-warn"] {
            let overflow = check(frame, id);
            assert_eq!(overflow["status"], "skipped", "{id} is indeterminate between +30 and -30 ancestor candidates");
            assert!(overflow["detail"].as_str().expect("detail").contains("ambiguous"), "{id} says why: {}", overflow["detail"]);
        }
        assert_eq!(result["fails"].as_u64(), Some(0));
    }

    #[test]
    fn unreadable_layer_bounds_skip_the_overflow_checks() {
        // Mode 7: one visible layer reports no bounds — partial never reads as
        // success, so both overflow checks skip instead of passing.
        let _guard = test_lock();
        fake_seed(7);
        let result = run_fake(fake_engine, &[60], true);
        let frame = &result["frames"][0];
        for id in ["overflow-fail", "overflow-warn"] {
            let overflow = check(frame, id);
            assert_eq!(overflow["status"], "skipped", "{id} must not pass on unreadable bounds");
            assert!(overflow["detail"].as_str().expect("detail").contains("no readable bounds"), "{id} says why: {}", overflow["detail"]);
        }
    }

    #[test]
    fn unreadable_frame_bounds_skip_the_overflow_checks() {
        // Mode 8: the frame reports no bounds, so there is no dial centre to
        // measure from — skipped, never pass.
        let _guard = test_lock();
        fake_seed(8);
        let result = run_fake(fake_engine, &[60], true);
        let frame = &result["frames"][0];
        for id in ["overflow-fail", "overflow-warn"] {
            let overflow = check(frame, id);
            assert_eq!(overflow["status"], "skipped", "{id} must not pass without a dial centre");
            assert!(overflow["detail"].as_str().expect("detail").contains("dial centre unreadable"), "{id} says why: {}", overflow["detail"]);
        }
    }

    #[test]
    fn a_rotated_frame_size_uses_its_local_size() {
        // Mode 9: a locally 466x466 frame rotated 30 degrees on the canvas —
        // its axis-aligned box is ~637x637 and must not warn on size.
        let _guard = test_lock();
        fake_seed(9);
        let result = run_fake(fake_engine, &[60], true);
        let frame = &result["frames"][0];
        assert_eq!(check(frame, "size")["status"], "pass", "local size is 466x466 despite the rotated box");
        assert_eq!(frame["width"].as_f64(), Some(466.0), "the reported width is the local size");
        assert_eq!(frame["height"].as_f64(), Some(466.0));
    }

    #[test]
    fn a_dial_under_a_rotated_ancestor_uses_the_world_rotation() {
        // Mode 10: a +45deg ancestor above the dial (never reported by
        // inspection) turns the child's world rotation to 90deg. Its actual
        // corners reach r208.02 — warn band, not the r220.98 overflow-fail
        // the dial-only rotation produced against the page-space offset.
        let _guard = test_lock();
        fake_seed(10);
        let result = run_fake(fake_engine, &[60], true);
        let frame = &result["frames"][0];
        assert_eq!(check(frame, "overflow-fail")["status"], "pass", "world corners stay inside r219");
        let warn = check(frame, "overflow-warn");
        assert_eq!(warn["status"], "warn", "world corners still pass r205");
        let detail = warn["detail"].as_str().expect("detail");
        assert!(detail.contains("comp_tangential"), "the child warns by name: {detail}");
        assert!(detail.contains("r=208.0"), "reach is the world-corner radius: {detail}");
        assert_eq!(result["fails"].as_u64(), Some(0));
    }

    #[test]
    fn a_flipped_dial_is_not_failed_on_the_unflipped_reading() {
        // Mode 12: the +30 reading fails this child at r220.0; the flipped
        // reading (-30) reaches r204.6. Both fit every box, so overflow
        // skips as indeterminate instead of reporting the guessed failure.
        let _guard = test_lock();
        fake_seed(12);
        let result = run_fake(fake_engine, &[60], true);
        let frame = &result["frames"][0];
        for id in ["overflow-fail", "overflow-warn"] {
            let overflow = check(frame, id);
            assert_eq!(overflow["status"], "skipped", "{id} must not guess the reflection parity");
            assert!(overflow["detail"].as_str().expect("detail").contains("ambiguous"), "{id}: {}", overflow["detail"]);
        }
        assert_eq!(result["fails"].as_u64(), Some(0));
    }

    #[test]
    fn a_container_with_a_hidden_fill_is_paintless() {
        // Mode 13: comp_stats carries a fill entry with visible:false — the
        // renderer draws nothing at its box, so the row is exempt exactly
        // like the fill-free row of mode 4.
        let _guard = test_lock();
        fake_seed(13);
        let result = run_fake(fake_engine, &[60], true);
        let frame = &result["frames"][0];
        assert_eq!(check(frame, "overflow-fail")["status"], "pass", "a hidden fill paints nothing at the container box");
        assert_eq!(result["fails"].as_u64(), Some(0));
    }

    #[test]
    fn an_enclosing_box_estimate_warns_instead_of_failing() {
        // Mode 14: no ancestor candidate survives, so the layer is measured
        // by its enclosing box (r227.1) while its true corners reach r216.3.
        // The box reach is an upper bound: warn as an estimate, never fail.
        let _guard = test_lock();
        fake_seed(14);
        let result = run_fake(fake_engine, &[60], true);
        let frame = &result["frames"][0];
        let fail_check = check(frame, "overflow-fail");
        assert_eq!(fail_check["status"], "pass", "an estimate must not fail the dial");
        assert!(fail_check["detail"].as_str().expect("detail").contains("estimate"), "the pass names the estimate: {}", fail_check["detail"]);
        let warn = check(frame, "overflow-warn");
        assert_eq!(warn["status"], "warn");
        let detail = warn["detail"].as_str().expect("detail");
        assert!(detail.contains("comp_square"), "the estimated layer warns by name: {detail}");
        assert!(detail.contains("enclosing-box estimate"), "the warn is labelled an estimate: {detail}");
        assert_eq!(result["fails"].as_u64(), Some(0));
    }

    #[test]
    fn a_square_only_dial_keeps_reflection_ambiguity() {
        // Mode 15: every sized layer is square, so both reflection
        // parities fit every reported box. The unreflected reading (+30)
        // reaches the fail band while the reflected reading (-30) reaches
        // only the warn band, so overflow skips as ambiguous instead of
        // reporting the unreflected candidate as a definitive failure.
        let _guard = test_lock();
        fake_seed(15);
        let result = run_fake(fake_engine, &[60], true);
        let frame = &result["frames"][0];
        for id in ["overflow-fail", "overflow-warn"] {
            let overflow = check(frame, id);
            assert_eq!(overflow["status"], "skipped", "{id} must not guess the reflection parity on a square-only dial");
            assert!(overflow["detail"].as_str().expect("detail").contains("ambiguous"), "{id}: {}", overflow["detail"]);
        }
        assert_eq!(result["fails"].as_u64(), Some(0));
    }

    #[test]
    fn bounded_name_caps_long_names_preserving_prefix_and_suffix() {
        assert_eq!(super::bounded_name("S01_ACTIVE"), "S01_ACTIVE", "short names are unchanged");
        let long = format!("hand_{}_ACTIVE", "x".repeat(600));
        let bounded = super::bounded_name(&long);
        assert!(bounded.chars().count() <= 512, "bounded to 512 chars, got {}", bounded.chars().count());
        assert!(bounded.starts_with("hand_"), "prefix preserved: {bounded:.20}…");
        assert!(bounded.ends_with("_ACTIVE"), "suffix preserved for variant/twin logic: …{}", &bounded[bounded.len() - 20..]);
    }

    #[test]
    fn the_serialized_report_stays_under_the_host_cap() {
        // 1,400 frames with 4,096-byte names repeated across name + details
        // would pass the host's 16 MiB one-message cap from names alone;
        // bounding truncates the long strings and keeps the structure.
        let long = "N".repeat(4096);
        let frames: Vec<Value> = (0..1400)
            .map(|_| {
                figcraft_plugin_sdk::json!({
                    "name": long,
                    "checks": [{"id": "size", "status": "warn", "detail": format!("{long} is 466x466")}],
                })
            })
            .collect();
        let worst = figcraft_plugin_sdk::json!({"frames": frames, "fails": 0});
        assert!(
            figcraft_plugin_sdk::serde_json::to_string(&worst).expect("serializes").len() > super::MAX_REPORT_BYTES,
            "the fixture really is over budget"
        );
        let bounded = super::bounded_report(worst).expect("report fits");
        assert!(figcraft_plugin_sdk::serde_json::to_string(&bounded).expect("serializes").len() <= super::MAX_REPORT_BYTES, "bounded under the cap");
        assert_eq!(bounded["frames"].as_array().map(Vec::len), Some(1400), "every frame survives bounding");
    }

    #[test]
    fn escaped_dial_names_keep_all_checks_within_the_serialized_limit() {
        // Each printable backslash takes two bytes in JSON. Exercise the full layer budget.
        fn engine(command: &str, params: &Value) -> Result<Value> {
            let count = super::MAX_LAYERS as u64;
            if command == "node.find" {
                return Ok(super::json!({"ids": (1..=count).collect::<Vec<_>>(), "total": count}));
            }
            let id = params["id"].as_u64().expect("node id");
            let escaped = "\\".repeat(500);
            let frame = id <= count;
            let side = if frame { 466 } else { 10 };
            Ok(super::json!({
                "name": if frame { format!("S{id:05}{escaped}_ACTIVE") } else { escaped },
                "type": if frame { "FRAME" } else { "RECTANGLE" },
                "absoluteBounds": {"x": 0, "y": 0, "width": side, "height": side},
                "width": side, "height": side, "visible": true, "fills": [{"visible": true}],
                "children": if frame { vec![super::json!({"id": id + count})] } else { vec![] },
            }))
        }
        let (frames, truncated, skipped) = super::collect(engine, &[], true).expect("dial frames");
        let count = super::MAX_LAYERS;
        let mut report = super::json!({"fails": count, "warnings": 3 * count, "truncated": truncated, "skippedNonFrame": skipped});
        report["frames"] = Value::Array(
            frames
                .into_iter()
                .map(|(root, checks, twin)| {
                    super::json!({
                        "name": super::bounded_name(&root.name), "width": 466.0, "height": 466.0,
                        "variant": super::variant_of(&root.name).0, "aodTwin": twin,
                        "checks": checks.iter().map(|c| super::json!({"id": c.id, "status": c.status, "detail": c.detail})).collect::<Vec<_>>(),
                    })
                })
                .collect(),
        );
        let initial = super::serde_json::to_string(&report).expect("serializes").len();
        assert!(initial > super::MAX_REPORT_BYTES);
        let bounded = super::bounded_report(report).expect("report fits");
        let bytes = super::serde_json::to_string(&bounded).expect("serializes").len();
        eprintln!("report bytes: {initial} before, {bytes} after");
        assert!(bytes <= super::MAX_REPORT_BYTES, "oversized report: {bytes} bytes");
        assert_eq!(bounded["fails"], count);
        assert_eq!(bounded["warnings"], 3 * count);
        assert_eq!(bounded["skippedNonFrame"], 0);
        assert_eq!(bounded["truncated"], false);
        let frames = bounded["frames"].as_array().expect("frames");
        assert_eq!(frames.len(), count);
        let expected =
            [("size", "pass"), ("aod-twin", "warn"), ("overflow-fail", "fail"), ("overflow-warn", "pass"), ("hands", "warn"), ("batons", "warn")];
        for (i, frame) in frames.iter().enumerate() {
            assert!(frame["name"].as_str().expect("name").starts_with(&format!("S{:05}", i + 1)));
            assert_eq!(frame["variant"], "active");
            assert_eq!(frame["aodTwin"], false);
            let checks = frame["checks"].as_array().expect("checks");
            assert_eq!(checks.len(), expected.len());
            for (check, (id, status)) in checks.iter().zip(expected) {
                assert_eq!(check["id"], id);
                assert_eq!(check["status"], status);
            }
        }
    }

    #[test]
    fn a_small_report_is_unchanged() {
        let report =
            super::json!({"frames": [{"name": "S01_ACTIVE", "checks": [{"id": "size", "status": "pass", "detail": "S01_ACTIVE is 466x466"}]}]});
        assert_eq!(super::bounded_report(report.clone()).expect("report fits"), report);
    }

    #[test]
    fn a_report_that_cannot_fit_without_changing_ids_is_rejected() {
        // Synthetic fixed data alone exceeds the limit. Never shorten identifiers to fit.
        let report = super::json!({"frames": [{"checks": [{"id": "x".repeat(super::MAX_REPORT_BYTES), "status": "pass"}]}]});
        assert!(matches!(super::bounded_report(report), Err(message) if message.contains("8 MiB")));
    }

    #[test]
    fn long_twin_names_still_match_and_middle_exemption_markers_survive() {
        // Mode 16: both twin names exceed the 512-char display bound (with
        // different tail lengths after _ACTIVE/_AOD) and the _arc marker sits
        // mid-name. Logic on full names: twins found, arc layer exempt.
        // Display copies in the report stay bounded.
        let _guard = test_lock();
        fake_seed(16);
        let result = run_fake(fake_engine, &[60, 70], true);
        assert_eq!(result["frames"].as_array().map(Vec::len), Some(2));
        for frame in result["frames"].as_array().expect("frames") {
            assert_eq!(check(frame, "aod-twin")["status"], "pass", "twins matched on full names: {}", frame["name"]);
            assert_eq!(check(frame, "overflow-fail")["status"], "pass", "the _arc layer in the corner stays exempt: {}", frame["name"]);
            let shown = frame["name"].as_str().expect("name");
            assert!(shown.chars().count() <= 512, "report name is display-bounded: {} chars", shown.chars().count());
        }
        assert_eq!(result["fails"].as_u64(), Some(0));
    }

    #[test]
    fn actual_corners_follow_the_figma_rotation_convention() {
        // Positive rotation turns counter-clockwise on screen (the engine's
        // `from_position_rotation`): a 40x4 box centred (100,50) from the dial
        // centre at +30 degrees has its farthest actual corner at (118.32, 41.73),
        // r=125.46 — the mirror-image convention would put a corner at
        // (118.32, 58.27), r=131.9, so this pins the sign, not just the size.
        let reach = super::actual_reach((100.0, 50.0), (40.0, 4.0), 30.0);
        assert!((reach - 125.46).abs() < 0.05, "actual reach {reach}");
        // No rotation: plain box corners.
        let flat = super::actual_reach((100.0, 50.0), (40.0, 4.0), 0.0);
        assert!((flat - (120.0f64.hypot(52.0))).abs() < 1e-9, "flat reach {flat}");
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
                        super::RootInfo {
                            id: 0,
                            name: f["name"].as_str().expect("name").to_string(),
                            bounds: None,
                            size: None,
                            rotation: 0.0,
                            kids: Vec::new(),
                            visible: true,
                        },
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
            super::RootInfo { id: 1, name: long_name.clone(), bounds: None, size: None, rotation: 0.0, kids: Vec::new(), visible: true },
            vec![super::Check { id: "size", status: "warn", detail: format!("{long_name} is 1x2, not 466x466") }],
            false,
        )];
        let lines = super::check_log_lines(&frames, false);
        assert_eq!(lines.len(), 1);
        assert!(lines[0].len() <= super::MAX_LOG_LINE_BYTES, "one line, {} bytes", lines[0].len());
        // The name is display-bounded before the line is built, so the line
        // may now fit without the byte-cap truncation (ellipsis) kicking in.
        assert!(
            lines[0].len() < super::MAX_LOG_LINE_BYTES || lines[0].ends_with('…'),
            "bounded, truncated only if it still had to be: {}",
            lines[0].len()
        );
    }
}
