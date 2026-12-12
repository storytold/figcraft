//! Tick ring: makes a radial ring of minute ticks and hour batons around the selected
//! frame (or centred on the selected layer) — `mtick_0..59` (majors every fifth minute)
//! and `idx_1..11` plus the `idx_12_l`/`idx_12_r` pair at 12 o'clock — in one undo step.
//!
//! Placement uses the host's centre-anchored rotation: a rectangle is created at
//! `TL = centre - (w/2, h/2)` with `props.rotation` set, and the engine rotates it about
//! its centre (`set_rotation_about_center`), so the stored centre
//! (`transform . (w/2, h/2)`, the value `tools/probe_rotation.py` measures) is exactly the
//! orbit point. See `research/tick-ring-spike.md` for the source-level evidence.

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
/// `(cx + r·sinθ, cy - r·cosθ)` plus a tangential shift — `tools/probe_rotation.py`'s
/// target formula.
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

/// The single host call, as a `command.batch` of rectangle creations. Each step creates
/// at TL = centre - (w/2, h/2) with the rotation in `props`, so the about-centre rotation
/// leaves the centre on the orbit point.
fn batch_params(specs: &[Spec], parent: Option<u64>) -> Value {
    let commands: Vec<Value> = specs
        .iter()
        .map(|s| {
            let mut params = json!({
                "x": s.cx - s.w / 2.0,
                "y": s.cy - s.h / 2.0,
                "width": s.w,
                "height": s.h,
                "name": s.name,
                "select": false,
                "props": {"rotation": s.rotation},
            });
            if let Some(p) = parent {
                params["parent"] = json!(p);
            }
            json!({"command": "shape.rectangle", "params": params})
        })
        .collect();
    json!({"label": "Tick ring", "commands": commands})
}

/// Where the ring goes for the selected node `node` (a `node.get` result): a frame (or
/// section) hosts the ticks as its children around its own centre; any other layer
/// centres the ring on it, created on the page at its absolute centre. Limitation: a
/// non-frame selection's ticks land on the page, not inside the selection's parent frame
/// (`node.get` exposes no parent id).
fn placement(node: &Value) -> (f64, f64, Option<u64>) {
    let w = node["width"].as_f64().unwrap_or(0.0);
    let h = node["height"].as_f64().unwrap_or(0.0);
    let ty = node["type"].as_str().unwrap_or_default();
    if matches!(ty, "frame" | "section") {
        (w / 2.0, h / 2.0, node["id"].as_u64())
    } else if let Some(b) = node.get("absoluteBounds") {
        let bx = b["x"].as_f64().unwrap_or(0.0);
        let by = b["y"].as_f64().unwrap_or(0.0);
        let bw = b["width"].as_f64().unwrap_or(w);
        let bh = b["height"].as_f64().unwrap_or(h);
        (bx + bw / 2.0, by + bh / 2.0, None)
    } else {
        (0.0, 0.0, None)
    }
}

/// The whole run against any host callable (the SDK `call` in production, a recording
/// fake in tests): one `command.batch` call creates the ring.
fn execute<F: FnMut(&str, &Value) -> Result<Value>>(host: &mut F, node: &Value, o: &Opts) -> Result<Value> {
    let (cx, cy, parent) = placement(node);
    if cx == 0.0 && cy == 0.0 {
        return Err("select a frame (or a layer with bounds) first".into());
    }
    let made = specs(cx, cy, o);
    let n = made.len();
    host("command.batch", &batch_params(&made, parent))?;
    Ok(json!({"created": n}))
}

fn run(input: Input) -> Result<Value> {
    let Some(&id) = input.selection.first() else {
        return Err("Select the dial frame first".into());
    };
    let node = call("node.get", &json!({"id": id}))?;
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

    /// Fake host: records every call, answers the batch with dummy ids.
    fn fake_execute(node: &Value, o: &Opts) -> (Vec<(String, Value)>, Value) {
        let mut calls: Vec<(String, Value)> = Vec::new();
        let out = execute(
            &mut |cmd: &str, params: &Value| {
                calls.push((cmd.to_string(), params.clone()));
                Ok(json!([{"id": 1}]))
            },
            node,
            o,
        )
        .unwrap_or(Value::Null);
        (calls, out)
    }

    fn frame_node() -> Value {
        json!({"id": 9, "type": "frame", "x": 40, "y": 30, "width": 466, "height": 466})
    }

    fn batch_steps(calls: &[(String, Value)]) -> Vec<Value> {
        calls.first().and_then(|c| c.1["commands"].as_array()).cloned().unwrap_or_default()
    }

    #[test]
    fn one_batch_call_carries_every_creation_with_its_rotation() {
        let (calls, out) = fake_execute(&frame_node(), &Opts::default());
        assert_eq!(out["created"].as_u64(), Some(73), "60 ticks + 11 batons + the idx_12 pair");
        assert_eq!(calls.len(), 1, "exactly one host call");
        assert_eq!(calls.first().map(|c| c.0.as_str()), Some("command.batch"));
        let steps = batch_steps(&calls);
        assert_eq!(steps.len(), 73);
        assert!(steps.iter().all(|s| s["command"] == "shape.rectangle"));
        assert!(steps.iter().all(|s| s["params"]["parent"].as_u64() == Some(9)), "ticks are children of the frame");
        assert!(steps.iter().all(|s| s["params"]["props"]["rotation"].as_f64().is_some()), "rotation set in props");
        assert!(steps.iter().all(|s| s["params"]["select"] == false));
        let names: Vec<String> = steps.iter().map(|s| s["params"]["name"].as_str().unwrap_or_default().to_string()).collect();
        assert_eq!(names.first().map(String::as_str), Some("mtick_0"));
        assert_eq!(names.get(59).map(String::as_str), Some("mtick_59"));
        assert_eq!(names.get(60).map(String::as_str), Some("idx_1"));
        assert_eq!(names.get(70).map(String::as_str), Some("idx_11"));
        assert_eq!(names.get(71).map(String::as_str), Some("idx_12_l"));
        assert_eq!(names.get(72).map(String::as_str), Some("idx_12_r"));
    }

    #[test]
    fn centres_land_on_the_probe_orbit() {
        // Probe rule (tools/probe_rotation.py): centre = transform . (w/2, h/2), i.e. in
        // TL form: TL + R_A(-rotation) . (w/2, h/2) with kurbo coeffs. The host rotates
        // about the centre, so the stored centre equals the creation centre
        // (TL + (w/2, h/2)) — assert that against the probe's target orbit point.
        let o = Opts { tick_major_r: 203.0, baton12_offset: 6.5, ..Opts::default() };
        let made = specs(233.0, 233.0, &o);
        for s in &made {
            let (tx, ty, theta) = target_of(s, &o);
            assert!((s.cx - tx).abs() < 1e-9 && (s.cy - ty).abs() < 1e-9, "{} at ({}, {}), target ({}, {})", s.name, s.cx, s.cy, tx, ty);
            assert_eq!(s.rotation, rotation_for(theta), "{} rotation", s.name);
            // Post-rotation translation T = C - R_A(-rotation)·(w/2,h/2); probe centre
            // T + R(w/2,h/2) with kurbo coeffs [cos a, sin a, -sin a, cos a], a = -rotation.
            let a = (-s.rotation).to_radians();
            let (sin, cos) = a.sin_cos();
            let rx = cos * (s.w / 2.0) - sin * (s.h / 2.0);
            let ry = sin * (s.w / 2.0) + cos * (s.h / 2.0);
            let (px, py) = (s.cx - rx, s.cy - ry);
            assert!((px + rx - tx).abs() < 1e-9 && (py + ry - ty).abs() < 1e-9, "{} probe-form centre", s.name);
            // The creation TL the batch sends centres identically (centre-anchored rotation).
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

    /// The probe's target point for a spec under `o` on a 466 frame centred (233, 233).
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
        let names: Vec<String> = batch_steps(&calls).iter().map(|s| s["params"]["name"].as_str().unwrap_or_default().to_string()).collect();
        assert!(!names.iter().any(|n| n == "mtick_15"));
        assert!(names.iter().any(|n| n == "mtick_14") && names.iter().any(|n| n == "mtick_16"));
    }

    #[test]
    fn a_plain_selection_centres_on_the_page() {
        let node =
            json!({"id": 5, "type": "rectangle", "width": 466, "height": 466, "absoluteBounds": {"x": 100, "y": 50, "width": 466, "height": 466}});
        let (calls, out) = fake_execute(&node, &Opts::default());
        assert_eq!(out["created"].as_u64(), Some(73));
        let steps = batch_steps(&calls);
        // No parent: created on the page at absolute coordinates around (333, 283).
        assert!(steps.iter().all(|s| s["params"].get("parent").is_none()));
        let first = &steps[0]["params"];
        let (cx, cy) = (first["x"].as_f64().unwrap_or(0.0) + 1.5, first["y"].as_f64().unwrap_or(0.0) + 9.0);
        assert!((cx - 333.0).abs() < 1e-9 && (cy - (283.0 - 204.0)).abs() < 1e-9, "mtick_0 above the absolute centre: ({cx}, {cy})");
    }
}
