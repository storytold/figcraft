//! Tick ring: makes a radial ring of minute ticks and hour batons around the selected
//! frame (or centred on the selected layer) — `mtick_0..59` (majors every fifth minute)
//! and `idx_1..11` plus the `idx_12_l`/`idx_12_r` pair at 12 o'clock — in one undo step.
//!
//! Placement uses the host's centre-anchored rotation: a rectangle is created at
//! `TL = centre - (w/2, h/2)` with `props.rotation` set, and the engine rotates it about
//! its centre (`set_rotation_about_center`), so the stored centre
//! (`transform . (w/2, h/2)`) is exactly the orbit point. Each tick is its own
//! `shape.rectangle` call (the host denies `command.batch` to plugins); the host wraps
//! the whole run in one undo step, so the ring still lands — or rolls back — as one.

use figcraft_plugin_sdk::{Input, Result, Value, call, entry, json, notify};

/// Orbit parameters (defaults mirror a 466px dial: ticks at r204, batons at r178).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Opts {
    tick_r: f64,
    tick_major_r: f64,
    baton_r: f64,
    baton12_offset: f64,
    tick_w: f64,
    tick_h: f64,
    major_tick_w: f64,
    major_tick_h: f64,
    baton_w: f64,
    baton_h: f64,
    skip15: bool,
}

impl Default for Opts {
    fn default() -> Self {
        Opts {
            tick_r: 204.0,
            tick_major_r: 204.0,
            baton_r: 178.0,
            baton12_offset: 0.0,
            tick_w: 2.0,
            tick_h: 14.0,
            major_tick_w: 3.0,
            major_tick_h: 18.0,
            baton_w: 4.0,
            baton_h: 22.0,
            skip15: false,
        }
    }
}

impl Opts {
    fn from_input(input: &Input) -> Opts {
        let mut o = Opts::default();
        if let Some(v) = input.f64("tickRadius").filter(|v| *v > 0.0) {
            o.tick_r = v;
            o.tick_major_r = v;
        }
        if let Some(v) = input.f64("tickMajorRadius").filter(|v| *v > 0.0) {
            o.tick_major_r = v;
        }
        if let Some(v) = input.f64("batonRadius").filter(|v| *v > 0.0) {
            o.baton_r = v;
        }
        if let Some(v) = input.f64("baton12Offset").filter(|v| *v >= 0.0) {
            o.baton12_offset = v;
        }
        if let Some(v) = input.f64("tickWidth").filter(|v| *v > 0.0) {
            o.tick_w = v;
        }
        if let Some(v) = input.f64("tickHeight").filter(|v| *v > 0.0) {
            o.tick_h = v;
        }
        if let Some(v) = input.f64("majorTickWidth").filter(|v| *v > 0.0) {
            o.major_tick_w = v;
        }
        if let Some(v) = input.f64("majorTickHeight").filter(|v| *v > 0.0) {
            o.major_tick_h = v;
        }
        if let Some(v) = input.f64("batonWidth").filter(|v| *v > 0.0) {
            o.baton_w = v;
        }
        if let Some(v) = input.f64("batonHeight").filter(|v| *v > 0.0) {
            o.baton_h = v;
        }
        o.skip15 = input.bool("skip15").unwrap_or(false);
        o
    }
}

/// One tick/baton to create: desired centre, box size and Figma rotation in degrees
/// (counter-clockwise on screen, so a clockwise orbit angle θ is rotation -θ).
#[derive(Clone, Debug, PartialEq)]
struct Spec {
    name: String,
    cx: f64,
    cy: f64,
    w: f64,
    h: f64,
    rotation: f64,
}

/// Orbit point at clockwise angle `theta` degrees from 12 o'clock (screen y-down):
/// `(cx + r·sinθ, cy - r·cosθ)` plus a tangential shift — the dial's target formula:
/// clockwise from 12 o'clock, screen y down.
fn orbit(cx: f64, cy: f64, r: f64, theta_deg: f64, tangential: f64) -> (f64, f64) {
    let t = theta_deg.to_radians();
    (cx + r * t.sin() + tangential * t.cos(), cy - r * t.cos() + tangential * t.sin())
}

/// The Figma `rotation` value for a clockwise orbit angle: -θ normalized to (-180, 180].
fn rotation_for(theta_deg: f64) -> f64 {
    let r = -theta_deg.rem_euclid(360.0);
    if r <= -180.0 { r + 360.0 } else { r }
}

/// 60 minute ticks (`mtick_0..59`, majors every 5th) plus hour batons (`idx_1..11`, and
/// the `idx_12_l`/`idx_12_r` pair offset tangentially). `skip15` leaves the 3-o'clock
/// tick out (a date window sits there).
fn specs(cx: f64, cy: f64, o: &Opts) -> Vec<Spec> {
    let mut out = Vec::new();
    for i in 0..60u32 {
        if o.skip15 && i == 15 {
            continue;
        }
        let major = i % 5 == 0;
        let theta = 6.0 * f64::from(i);
        let (x, y) = orbit(cx, cy, if major { o.tick_major_r } else { o.tick_r }, theta, 0.0);
        out.push(Spec {
            name: format!("mtick_{i}"),
            cx: x,
            cy: y,
            w: if major { o.major_tick_w } else { o.tick_w },
            h: if major { o.major_tick_h } else { o.tick_h },
            rotation: rotation_for(theta),
        });
    }
    for i in 1..12u32 {
        let theta = 30.0 * f64::from(i);
        let (x, y) = orbit(cx, cy, o.baton_r, theta, 0.0);
        out.push(Spec { name: format!("idx_{i}"), cx: x, cy: y, w: o.baton_w, h: o.baton_h, rotation: rotation_for(theta) });
    }
    for (suffix, tang) in [("_l", -o.baton12_offset), ("_r", o.baton12_offset)] {
        let (x, y) = orbit(cx, cy, o.baton_r, 0.0, tang);
        out.push(Spec { name: format!("idx_12{suffix}"), cx: x, cy: y, w: o.baton_w, h: o.baton_h, rotation: rotation_for(0.0) });
    }
    out
}

/// One tick's `shape.rectangle` params: created at TL = centre - (w/2, h/2) with the
/// rotation in `props`, so the about-centre rotation leaves the centre on the orbit point.
/// `props.absolute` keeps the tick out of a selected frame's auto layout, whose
/// normalization would otherwise replace the orbit position with a row position; it has
/// no effect on ordinary frames or on children of the page.
fn create_params(s: &Spec, parent: Option<u64>) -> Value {
    let mut params = json!({
        "x": s.cx - s.w / 2.0,
        "y": s.cy - s.h / 2.0,
        "width": s.w,
        "height": s.h,
        "name": s.name,
        "select": false,
        "props": {"rotation": s.rotation, "absolute": true},
    });
    if let Some(p) = parent {
        params["parent"] = json!(p);
    }
    params
}

/// Where the ring goes for the selected node `node` (a `node.get` result): a frame,
/// section or component hosts the ticks as its children around its own centre; any other layer
/// centres the ring on it, created on the page at its absolute centre. Limitation: a
/// non-frame selection's ticks land on the page, not inside the selection's parent frame
/// (`node.get` exposes no parent id).
fn placement(node: &Value) -> Option<(f64, f64, Option<u64>)> {
    let w = node["width"].as_f64().filter(|v| v.is_finite() && *v > 0.0);
    let h = node["height"].as_f64().filter(|v| v.is_finite() && *v > 0.0);
    // `node.get` reports the engine's uppercase type names (`NodeKind::type_name`).
    let ty = node["type"].as_str().unwrap_or_default();
    if matches!(ty, "FRAME" | "SECTION" | "COMPONENT")
        && let (Some(w), Some(h)) = (w, h)
    {
        return Some((w / 2.0, h / 2.0, node["id"].as_u64()));
    }
    // A hosting node whose local size is unusable — a Markdown document at
    // a fixed width of zero, say — still reports absolute bounds, so fall
    // through to page placement instead of giving up here (as #3685's
    // placement handled it).
    page_centre(node, w, h).map(|(cx, cy)| (cx, cy, None))
}

/// The node's centre in page coordinates from its `absoluteBounds` — the
/// fallback placement for selections that cannot host the ticks.
fn page_centre(node: &Value, w: Option<f64>, h: Option<f64>) -> Option<(f64, f64)> {
    let b = node.get("absoluteBounds")?;
    let bx = b["x"].as_f64().filter(|v| v.is_finite())?;
    let by = b["y"].as_f64().filter(|v| v.is_finite())?;
    let bw = b["width"].as_f64().filter(|v| v.is_finite()).unwrap_or_else(|| w.unwrap_or(0.0));
    let bh = b["height"].as_f64().filter(|v| v.is_finite()).unwrap_or_else(|| h.unwrap_or(0.0));
    Some((bx + bw / 2.0, by + bh / 2.0))
}

/// The whole run against any host callable (the SDK `call` in production, a recording
/// fake in tests): one `shape.rectangle` call per tick. The host denies `command.batch`
/// to plugins and wraps the whole run in one undo step with rollback on failure, so a
/// plain loop keeps the all-or-nothing guarantee.
fn execute<F: FnMut(&str, &Value) -> Result<Value>>(host: &mut F, node: &Value, o: &Opts) -> Result<Value> {
    let Some((cx, cy, parent)) = placement(node) else {
        return Err("select a frame (or a layer with bounds) first".into());
    };
    let made = specs(cx, cy, o);
    let n = made.len();
    let mut first = true;
    for s in &made {
        match host("shape.rectangle", &create_params(s, parent)) {
            Ok(_) => first = false,
            Err(e) => {
                // A parent that turns out not to host children — a Markdown
                // document reports as FRAME but its children are generated
                // from its source, so creation rejects it — fails its FIRST
                // creation, before anything was made. Fall back to page
                // placement centred on the node's bounds instead of failing
                // the whole run. (Detecting this up front would mean asking
                // `node.get` for the `markdown` field, which also pulls every
                // immediate child's full Markdown source into the reply.)
                if first
                    && parent.is_some()
                    && let Some((px, py)) = page_centre(
                        node,
                        node["width"].as_f64().filter(|v| v.is_finite() && *v > 0.0),
                        node["height"].as_f64().filter(|v| v.is_finite() && *v > 0.0),
                    )
                {
                    let made = specs(px, py, o);
                    let n = made.len();
                    for s in &made {
                        host("shape.rectangle", &create_params(s, None))?;
                    }
                    return Ok(json!({"created": n}));
                }
                return Err(e);
            }
        }
    }
    Ok(json!({"created": n}))
}

fn run(input: Input) -> Result<Value> {
    let Some(&id) = input.selection.first() else {
        return Err("Select the dial frame first".into());
    };
    // Placement needs only the type, the local size and the page bounds: ask
    // for just those fields at depth 0 instead of the full inspection
    // payload, so the host does not compute bounds for every immediate
    // child of the selected layer.
    let node = call("node.get", &json!({"id": id, "depth": 0, "fields": ["id", "type", "width", "height", "absoluteBounds"]}))?;
    let opts = Opts::from_input(&input);
    let out = execute(&mut |c, p| call(c, p), &node, &opts)?;
    notify(&format!("Made {} tick-ring layers", out["created"].as_u64().unwrap_or(0)));
    Ok(out)
}

entry!(run);

#[cfg(test)]
mod tests {
    use super::*;
    use figcraft_plugin_sdk::json;

    /// Fake host modelling the real one's refusals (`DENIED` in the engine): `command.batch`
    /// is denied to plugins outright, so any regression to batching fails here first.
    /// Records every (allowed) call and answers creations with a dummy result.
    fn fake_execute(node: &Value, o: &Opts) -> (Vec<(String, Value)>, Value) {
        let mut calls: Vec<(String, Value)> = Vec::new();
        let out = execute(
            &mut |cmd: &str, params: &Value| {
                if cmd == "command.batch" {
                    return Err("`command.batch` isn't available to plugins".into());
                }
                calls.push((cmd.to_string(), params.clone()));
                Ok(json!({"id": 1}))
            },
            node,
            o,
        )
        .unwrap_or(Value::Null);
        (calls, out)
    }

    fn frame_node() -> Value {
        // The host's real `node.get` shape: uppercase engine type names.
        json!({"id": 9, "type": "FRAME", "x": 40, "y": 30, "width": 466, "height": 466})
    }

    fn created_params(calls: &[(String, Value)]) -> Vec<Value> {
        calls.iter().map(|c| c.1.clone()).collect()
    }

    #[test]
    fn every_creation_carries_its_rotation_and_batch_is_refused_by_the_fake_host() {
        let (calls, out) = fake_execute(&frame_node(), &Opts::default());
        assert_eq!(out["created"].as_u64(), Some(73), "60 ticks + 11 batons + the idx_12 pair");
        assert_eq!(calls.len(), 73, "one shape.rectangle call per tick");
        assert!(calls.iter().all(|c| c.0 == "shape.rectangle"), "no batch call: the fake host would have refused it");
        let steps = created_params(&calls);
        assert!(steps.iter().all(|s| s["parent"].as_u64() == Some(9)), "ticks are children of the frame");
        assert!(steps.iter().all(|s| s["props"]["rotation"].as_f64().is_some()), "rotation set in props");
        assert!(steps.iter().all(|s| s["props"]["absolute"] == true), "ticks ignore any auto layout on the frame");
        assert!(steps.iter().all(|s| s["select"] == false));
        let names: Vec<String> = steps.iter().map(|s| s["name"].as_str().unwrap_or_default().to_string()).collect();
        assert_eq!(names.first().map(String::as_str), Some("mtick_0"));
        assert_eq!(names.get(59).map(String::as_str), Some("mtick_59"));
        assert_eq!(names.get(60).map(String::as_str), Some("idx_1"));
        assert_eq!(names.get(70).map(String::as_str), Some("idx_11"));
        assert_eq!(names.get(71).map(String::as_str), Some("idx_12_l"));
        assert_eq!(names.get(72).map(String::as_str), Some("idx_12_r"));
    }

    #[test]
    fn a_markdown_document_gets_the_ring_on_the_page_not_inside_it() {
        // A Markdown document reports as FRAME, but creating rectangles
        // inside it is rejected (its children are generated from the source)
        // and the run would roll back. Placement must not special-case the
        // `markdown` field (asking for it would pull every child's full
        // Markdown source into the reply); the rejection fallback in
        // `execute` puts the ring on the page instead.
        let node = json!({
            "id": 9, "type": "FRAME", "width": 466, "height": 466, "markdown": "# Notes",
            "absoluteBounds": {"x": 40, "y": 30, "width": 466, "height": 466}
        });
        let mut calls: Vec<Value> = Vec::new();
        let out = execute(
            &mut |cmd: &str, params: &Value| {
                assert_eq!(cmd, "shape.rectangle");
                if params["parent"].as_u64() == Some(9) {
                    return Err("the parent generates its children from Markdown".into());
                }
                calls.push(params.clone());
                Ok(json!({"id": 1}))
            },
            &node,
            &Opts::default(),
        )
        .expect("the fallback placement succeeds");
        assert_eq!(out["created"].as_u64(), Some(73), "the ring is still created");
        assert!(calls.iter().all(|s| s.get("parent").is_none()), "no tick is parented to the Markdown document");
        // mtick_0 (a major tick, default 3x18) at page centre (273, 263)
        // minus tickMajorRadius (204) up:
        // TL = (273 - 3/2, 263 - 204 - 18/2).
        assert_eq!(calls[0]["x"].as_f64(), Some(271.5));
        assert_eq!(calls[0]["y"].as_f64(), Some(50.0));
    }

    #[test]
    fn a_parent_that_rejects_creation_falls_back_to_the_page() {
        // A Markdown document reports as FRAME: placement picks it as parent,
        // the host rejects the first creation, and the run must fall back to
        // page placement centred on the node's bounds instead of failing.
        let node = json!({
            "id": 9, "type": "FRAME", "width": 466, "height": 466,
            "absoluteBounds": {"x": 40, "y": 30, "width": 466, "height": 466}
        });
        let mut calls: Vec<Value> = Vec::new();
        let out = execute(
            &mut |cmd: &str, params: &Value| {
                assert_eq!(cmd, "shape.rectangle");
                if params["parent"].as_u64() == Some(9) {
                    return Err("the parent generates its children from Markdown".into());
                }
                calls.push(params.clone());
                Ok(json!({"id": 1}))
            },
            &node,
            &Opts::default(),
        )
        .expect("the fallback placement succeeds");
        assert_eq!(out["created"].as_u64(), Some(73));
        assert_eq!(calls.len(), 73, "every tick was created on the fallback attempt");
        assert!(calls.iter().all(|s| s.get("parent").is_none()), "no tick is parented to the rejecting node");
        // mtick_0 (major 3x18) at page centre (273, 263) minus radius 204 up.
        assert_eq!(calls[0]["x"].as_f64(), Some(271.5));
        assert_eq!(calls[0]["y"].as_f64(), Some(50.0));
    }

    #[test]
    fn a_zero_width_markdown_document_still_gets_the_ring_on_the_page() {
        // The engine accepts a Markdown document at a fixed width of zero
        // and still reports its absolute bounds (width 0, at its x/y).
        // Placement must not bail out on the unusable local width before
        // trying those bounds, as the page placement merged in #3685 did
        // not: the ring centres on the bounds (the document's x line).
        let node = json!({
            "id": 9, "type": "FRAME", "width": 0, "height": 466, "markdown": "# Notes",
            "absoluteBounds": {"x": 40, "y": 30, "width": 0, "height": 466}
        });
        let (calls, out) = fake_execute(&node, &Opts::default());
        assert_eq!(out["created"].as_u64(), Some(73), "the ring is still created");
        let steps = created_params(&calls);
        assert!(steps.iter().all(|s| s.get("parent").is_none()), "no tick is parented to the Markdown document");
        // Centre (40, 263): mtick_0 (major 3x18) TL = (40 - 3/2, 263 - 204 - 18/2).
        assert_eq!(steps[0]["x"].as_f64(), Some(38.5));
        assert_eq!(steps[0]["y"].as_f64(), Some(50.0));
    }

    #[test]
    fn a_rejection_after_a_successful_tick_fails_instead_of_falling_back() {
        // The page fallback is only for a parent that rejects its FIRST
        // creation, before anything was made. A rejection after a tick
        // already landed must fail the run (the host rolls the whole undo
        // step back) rather than also creating a page ring on top of the
        // partial one.
        let node = frame_node();
        let mut calls: Vec<Value> = Vec::new();
        let out = execute(
            &mut |cmd: &str, params: &Value| {
                assert_eq!(cmd, "shape.rectangle");
                calls.push(params.clone());
                if calls.len() == 2 {
                    return Err("rejected".into());
                }
                Ok(json!({"id": 1}))
            },
            &node,
            &Opts::default(),
        );
        assert!(out.is_err(), "a late rejection propagates");
        assert_eq!(calls.len(), 2, "no fallback attempt after a successful tick");
        assert!(calls.iter().all(|s| s.get("parent").is_some()), "nothing was created on the page");
    }

    #[test]
    fn centres_land_on_the_orbit() {
        // Centre rule: centre = transform . (w/2, h/2), i.e. in
        // TL form: TL + R_A(-rotation) . (w/2, h/2) with kurbo coeffs. The host rotates
        // about the centre, so the stored centre equals the creation centre
        // (TL + (w/2, h/2)) — assert that against the target orbit point.
        let o = Opts { tick_major_r: 203.0, baton12_offset: 6.5, ..Opts::default() };
        let made = specs(233.0, 233.0, &o);
        for s in &made {
            let (tx, ty, theta) = target_of(s, &o);
            assert!((s.cx - tx).abs() < 1e-9 && (s.cy - ty).abs() < 1e-9, "{} at ({}, {}), target ({}, {})", s.name, s.cx, s.cy, tx, ty);
            assert_eq!(s.rotation, rotation_for(theta), "{} rotation", s.name);
            // Post-rotation translation T = C - R_A(-rotation)·(w/2,h/2); the centre read
            // back from the stored transform is T + R(w/2,h/2) with kurbo coeffs
            // [cos a, sin a, -sin a, cos a], a = -rotation.
            let a = (-s.rotation).to_radians();
            let (sin, cos) = a.sin_cos();
            let rx = cos * (s.w / 2.0) - sin * (s.h / 2.0);
            let ry = sin * (s.w / 2.0) + cos * (s.h / 2.0);
            let (px, py) = (s.cx - rx, s.cy - ry);
            assert!((px + rx - tx).abs() < 1e-9 && (py + ry - ty).abs() < 1e-9, "{} transform-form centre", s.name);
            // The creation TL sent per tick centres identically (centre-anchored rotation).
            assert!(((s.cx - s.w / 2.0) + s.w / 2.0 - tx).abs() < 1e-9);
        }
        // Spot numeric example: idx_3 (theta=90, r=178) centre (411, 233) on a 466 frame.
        let idx3 = made.iter().find(|s| s.name == "idx_3");
        assert!(idx3.is_some_and(|s| (s.cx - 411.0).abs() < 1e-9 && (s.cy - 233.0).abs() < 1e-9 && s.rotation == -90.0));
        let l = made.iter().find(|s| s.name == "idx_12_l");
        let r = made.iter().find(|s| s.name == "idx_12_r");
        assert!(l.is_some_and(|s| (s.cx - 226.5).abs() < 1e-9 && (s.cy - 55.0).abs() < 1e-9));
        assert!(r.is_some_and(|s| (s.cx - 239.5).abs() < 1e-9 && (s.cy - 55.0).abs() < 1e-9));
        // Majors sit on their own (smaller) radius with the major size.
        let m0 = made.iter().find(|s| s.name == "mtick_0");
        assert!(m0.is_some_and(|s| (s.cy - (233.0 - 203.0)).abs() < 1e-9 && s.h == o.major_tick_h));
    }

    /// The target orbit point for a spec under `o` on a 466 frame centred (233, 233).
    fn target_of(s: &Spec, o: &Opts) -> (f64, f64, f64) {
        if let Some(i) = s.name.strip_prefix("mtick_").and_then(|v| v.parse::<u32>().ok()) {
            let r = if i % 5 == 0 { o.tick_major_r } else { o.tick_r };
            let th = 6.0 * f64::from(i);
            let (x, y) = orbit(233.0, 233.0, r, th, 0.0);
            (x, y, th)
        } else if s.name == "idx_12_l" || s.name == "idx_12_r" {
            let tang = if s.name.ends_with("_l") { -o.baton12_offset } else { o.baton12_offset };
            let (x, y) = orbit(233.0, 233.0, o.baton_r, 0.0, tang);
            (x, y, 0.0)
        } else {
            let i: u32 = s.name.strip_prefix("idx_").unwrap_or_default().parse().unwrap_or_default();
            let th = 30.0 * f64::from(i);
            let (x, y) = orbit(233.0, 233.0, o.baton_r, th, 0.0);
            (x, y, th)
        }
    }

    #[test]
    fn skip15_leaves_the_three_oclock_tick_out() {
        let (calls, out) = fake_execute(&frame_node(), &Opts { skip15: true, ..Opts::default() });
        assert_eq!(out["created"].as_u64(), Some(72));
        let names: Vec<String> = created_params(&calls).iter().map(|s| s["name"].as_str().unwrap_or_default().to_string()).collect();
        assert!(!names.iter().any(|n| n == "mtick_15"));
        assert!(names.iter().any(|n| n == "mtick_14") && names.iter().any(|n| n == "mtick_16"));
    }

    #[test]
    fn ticks_in_a_horizontal_auto_layout_frame_stay_on_the_orbit() {
        // A selected horizontal auto-layout frame packs its flow children into a row and
        // only `child_layout.absolute` keeps a child's transform (`flow_children` and
        // `place_flow_line` in crates/layout/src/lib.rs). Replay the recorded creations
        // through that rule: with `props.absolute` every tick keeps its orbit centre,
        // without it the same run would land on the row instead.
        let node = json!({
            "id": 12, "type": "FRAME", "width": 466, "height": 466,
            "layout": {"mode": "horizontal", "gap": 10, "padding": [10, 10, 10, 10]},
        });
        let (calls, out) = fake_execute(&node, &Opts::default());
        assert_eq!(out["created"].as_u64(), Some(73));
        let steps = created_params(&calls);
        assert!(steps.iter().all(|s| s["parent"].as_u64() == Some(12)), "ticks are children of the frame");
        assert!(steps.iter().all(|s| s["props"]["absolute"] == true), "ticks are outside the frame's auto layout");
        let o = Opts::default();
        let made = specs(233.0, 233.0, &o);
        let mut row_moves = 0;
        for (i, (s, p)) in made.iter().zip(&steps).enumerate() {
            let (w, h) = (p["width"].as_f64().unwrap_or_default(), p["height"].as_f64().unwrap_or_default());
            // Left padding, then each flow item a gap after the one before it.
            let (row_x, row_y) = (10.0 + made[..i].iter().map(|m| m.w + 10.0).sum::<f64>(), 10.0);
            let (x, y) = if p["props"]["absolute"].as_bool() == Some(true) {
                (p["x"].as_f64().unwrap_or_default(), p["y"].as_f64().unwrap_or_default())
            } else {
                (row_x, row_y)
            };
            let (tx, ty, _) = target_of(s, &o);
            assert!((x + w / 2.0 - tx).abs() < 1e-9 && (y + h / 2.0 - ty).abs() < 1e-9, "{} centre after layout", s.name);
            if (row_x - p["x"].as_f64().unwrap_or_default()).abs() > 1.0 || (row_y + h / 2.0 - ty).abs() > 1e-9 {
                row_moves += 1;
            }
        }
        assert!(row_moves > 70, "the row would move the ticks, so the test notices a missing `absolute`");
    }

    #[test]
    fn a_plain_selection_centres_on_the_page() {
        let node =
            json!({"id": 5, "type": "RECTANGLE", "width": 466, "height": 466, "absoluteBounds": {"x": 100, "y": 50, "width": 466, "height": 466}});
        let (calls, out) = fake_execute(&node, &Opts::default());
        assert_eq!(out["created"].as_u64(), Some(73));
        let steps = created_params(&calls);
        // No parent: created on the page at absolute coordinates around (333, 283).
        assert!(steps.iter().all(|s| s.get("parent").is_none()));
        let first = &steps[0];
        let (cx, cy) = (first["x"].as_f64().unwrap_or(0.0) + 1.5, first["y"].as_f64().unwrap_or(0.0) + 9.0);
        assert!((cx - 333.0).abs() < 1e-9 && (cy - (283.0 - 204.0)).abs() < 1e-9, "mtick_0 above the absolute centre: ({cx}, {cy})");
    }

    #[test]
    fn a_selection_centred_on_the_origin_is_accepted() {
        // (0, 0) is a perfectly good centre (bounds straddling the origin): absence of
        // bounds, not the coordinates, is what placement rejects.
        let node =
            json!({"id": 5, "type": "RECTANGLE", "width": 466, "height": 466, "absoluteBounds": {"x": -233, "y": -233, "width": 466, "height": 466}});
        let (calls, out) = fake_execute(&node, &Opts::default());
        assert_eq!(out["created"].as_u64(), Some(73), "a (0, 0)-centred selection rings normally");
        let first = &created_params(&calls)[0];
        let (cx, cy) = (first["x"].as_f64().unwrap_or(0.0) + 1.5, first["y"].as_f64().unwrap_or(0.0) + 9.0);
        assert!((cx - 0.0).abs() < 1e-9 && (cy - (0.0 - 204.0)).abs() < 1e-9, "mtick_0 above the origin: ({cx}, {cy})");
        // And a node with no usable bounds at all is still refused.
        let bare = json!({"id": 6, "type": "RECTANGLE"});
        let (_, out) = fake_execute(&bare, &Opts::default());
        assert_eq!(out, Value::Null, "missing bounds are rejected");
    }
}
