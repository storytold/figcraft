//! Dial power: estimates the selected dial frame's draw from its layers,
//! without exporting any PNG. The dial circle (the frame's smaller side,
//! centred on the frame) is sampled on a 2px grid; each sample composites
//! the frame fill and then every covering sibling layer in stacking order
//! (last child on top), and the same definitions as the team's PNG-side
//! measure carry over: nonblack is `max(R,G,B) > 24`, bright is the
//! `R>168 ∧ G>168 ∧ B>128 ∧ A>168` box, and the APL proxy linearises each
//! channel with gamma 2.2 and averages (the Dong-model stand-in — a
//! relative ranking signal, never a watt claim; see the README for the
//! full list of approximations).

use figcraft_plugin_sdk::{Input, Result, Value, call, entry, json, notify};

/// Sample grid pitch in frame pixels.
const STEP: f64 = 2.0;
/// Worst-window size in samples (200px at the 2px pitch).
const WINDOW: usize = 100;
/// Worst-window stride in samples (50px).
const STRIDE: usize = 25;

/// A straight-alpha colour: channels 0..=255, alpha 0..=1.
#[derive(Clone, Copy)]
struct Rgba {
    r: f64,
    g: f64,
    b: f64,
    a: f64,
}

/// What a layer paints at a covered point: a solid colour (topmost visible
/// solid fill × fill opacity × layer opacity), a non-solid paint we cannot
/// price (`Unknown`, reported separately), or nothing (`Transparent`).
enum LayerPaint {
    Solid(Rgba),
    Unknown,
    Transparent,
}

/// Parses a CSS hex colour (`#RRGGBB` or `#RRGGBBAA`) to 0..=255 channels.
fn parse_hex(s: &str) -> Option<Rgba> {
    let hex = s.strip_prefix('#')?;
    if hex.len() != 6 && hex.len() != 8 {
        return None;
    }
    let pair = |i: usize| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok().map(f64::from);
    let (r, g, b) = (pair(0)?, pair(2)?, pair(4)?);
    let a = if hex.len() == 8 { pair(6)? / 255.0 } else { 1.0 };
    Some(Rgba { r, g, b, a })
}

/// The paint `node` shows at a covered point (see [`LayerPaint`]).
fn layer_paint(node: &Value) -> LayerPaint {
    let layer_opacity = node["opacity"].as_f64().filter(|o| o.is_finite()).unwrap_or(1.0).clamp(0.0, 1.0);
    let mut paint = LayerPaint::Transparent;
    if let Some(fills) = node["fills"].as_array() {
        for fill in fills {
            if fill["visible"].as_bool() == Some(false) {
                continue;
            }
            paint = if fill["type"].as_str() == Some("solid") {
                match fill["color"].as_str().and_then(parse_hex) {
                    Some(mut c) => {
                        let fo = fill["opacity"].as_f64().filter(|o| o.is_finite()).unwrap_or(1.0).clamp(0.0, 1.0);
                        c.a *= fo * layer_opacity;
                        LayerPaint::Solid(c)
                    }
                    None => LayerPaint::Unknown,
                }
            } else {
                LayerPaint::Unknown
            };
        }
    }
    paint
}

/// Standard source-over for straight-alpha colours.
fn over(dst: Rgba, src: Rgba) -> Rgba {
    let a = src.a + dst.a * (1.0 - src.a);
    if a <= 0.0 {
        return Rgba { r: 0.0, g: 0.0, b: 0.0, a: 0.0 };
    }
    let mix = |s: f64, d: f64| (s * src.a + d * dst.a * (1.0 - src.a)) / a;
    Rgba { r: mix(src.r, dst.r), g: mix(src.g, dst.g), b: mix(src.b, dst.b), a }
}

/// A child's axis-aligned box (`absoluteBounds`): (x, y, width, height).
type Bounds = (f64, f64, f64, f64);

fn bounds(node: &Value) -> Option<Bounds> {
    let b = node.get("absoluteBounds")?;
    let x = b["x"].as_f64()?;
    let y = b["y"].as_f64()?;
    let w = b["width"].as_f64()?;
    let h = b["height"].as_f64()?;
    if [x, y, w, h].iter().all(|v| v.is_finite()) && w > 0.0 && h > 0.0 { Some((x, y, w, h)) } else { None }
}

fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

/// The estimate for one frame node (pure: the tested core of the run).
fn estimate(frame: &Value) -> Result<Value> {
    if frame["type"].as_str() != Some("FRAME") {
        return Err("select a dial frame first".into());
    }
    let (bx, by, bw, bh) = bounds(frame).ok_or("the selected frame has no usable bounds")?;
    let center = (bx + bw / 2.0, by + bh / 2.0);
    let radius = bw.min(bh) / 2.0;
    let base = match layer_paint(frame) {
        LayerPaint::Solid(c) => c,
        // A non-solid frame fill cannot be priced; start transparent and
        // let the layers speak (the unknown share will show it).
        _ => Rgba { r: 0.0, g: 0.0, b: 0.0, a: 0.0 },
    };
    let kids: Vec<Value> = frame["children"].as_array().cloned().unwrap_or_default();
    let kid_paints: Vec<(Option<Bounds>, LayerPaint)> = kids
        .iter()
        .map(|k| {
            let hidden = k["visible"].as_bool() == Some(false);
            (if hidden { None } else { bounds(k) }, if hidden { LayerPaint::Transparent } else { layer_paint(k) })
        })
        .collect();

    let nx = (bw / STEP).ceil() as usize;
    let ny = (bh / STEP).ceil() as usize;
    // Per-sample composite over the grid; `None` = outside the dial or an
    // unknown (unpriceable) top paint.
    let mut samples: Vec<Option<Rgba>> = Vec::with_capacity(nx * ny);
    let r2 = radius * radius;
    for gy in 0..ny {
        for gx in 0..nx {
            let px = bx + (f64::from(u32::try_from(gx).unwrap_or(0)) + 0.5) * STEP;
            let py = by + (f64::from(u32::try_from(gy).unwrap_or(0)) + 0.5) * STEP;
            let dx = px - center.0;
            let dy = py - center.1;
            if dx * dx + dy * dy > r2 {
                samples.push(None);
                continue;
            }
            let mut color = base;
            let mut unknown = false;
            for (bb, paint) in &kid_paints {
                let Some((x, y, w, h)) = bb else { continue };
                if px < *x || px > x + w || py < *y || py > y + h {
                    continue;
                }
                match paint {
                    LayerPaint::Solid(c) => color = over(color, *c),
                    LayerPaint::Unknown => {
                        unknown = true;
                        break;
                    }
                    LayerPaint::Transparent => {}
                }
            }
            samples.push(if unknown { None } else { Some(color) });
        }
    }

    let idx = |gx: usize, gy: usize| gy * nx + gx;
    let mut dial = 0usize;
    let mut known = 0usize;
    let mut nonblack = 0usize;
    let mut bright = 0usize;
    let mut lin_sum = 0.0f64;
    for (i, s) in samples.iter().enumerate() {
        let gx = i % nx;
        let gy = i / nx;
        let px = bx + (gx as f64 + 0.5) * STEP;
        let py = by + (gy as f64 + 0.5) * STEP;
        let dx = px - center.0;
        let dy = py - center.1;
        if dx * dx + dy * dy > r2 {
            continue;
        }
        dial += 1;
        let Some(c) = s else { continue };
        known += 1;
        if c.r.max(c.g).max(c.b) > 24.0 {
            nonblack += 1;
        }
        if c.r > 168.0 && c.g > 168.0 && c.b > 128.0 && c.a * 255.0 > 168.0 {
            bright += 1;
        }
        let lin = |v: f64| (v / 255.0).powf(2.2);
        lin_sum += (lin(c.r) + lin(c.g) + lin(c.b)) / 3.0;
    }
    let pct = |n: usize, d: usize| if d == 0 { 0.0 } else { 100.0 * n as f64 / d as f64 };

    // Worst local density: densest WINDOW×WINDOW sample window by
    // nonblack share of its known samples.
    let mut worst = 0.0f64;
    if nx >= WINDOW && ny >= WINDOW {
        let mut wy = 0;
        while wy + WINDOW <= ny {
            let mut wx = 0;
            while wx + WINDOW <= nx {
                let mut nb = 0usize;
                let mut kn = 0usize;
                for yy in wy..wy + WINDOW {
                    for xx in wx..wx + WINDOW {
                        if let Some(c) = samples[idx(xx, yy)] {
                            kn += 1;
                            if c.r.max(c.g).max(c.b) > 24.0 {
                                nb += 1;
                            }
                        }
                    }
                }
                if kn > 0 {
                    worst = worst.max(100.0 * nb as f64 / kn as f64);
                }
                wx += STRIDE;
            }
            wy += STRIDE;
        }
    }

    Ok(json!({
        "frame": frame["name"].as_str().unwrap_or_default(),
        "nonblackPct": round1(pct(nonblack, known)),
        "brightPct": round1(pct(bright, known)),
        "aplLinearPct": round1(if known == 0 { 0.0 } else { 100.0 * lin_sum / known as f64 }),
        "worst200Pct": round1(worst),
        "unknownPct": round1(pct(dial - known, dial)),
        "knownSamples": known,
    }))
}

fn run(input: Input) -> Result<Value> {
    let Some(&id) = input.selection.first() else {
        return Err("Select the dial frame first".into());
    };
    // Depth 1 lists the immediate layers carrying just these fields; the
    // estimate prices their solid fills over the frame fill.
    let frame = call("node.get", &json!({"id": id, "fields": ["id", "name", "type", "absoluteBounds", "fills", "opacity", "visible"]}))?;
    let out = estimate(&frame)?;
    notify(&format!(
        "Dial power estimate: {}% nonblack · {}% APL (linear) · worst200 {}% · {}% unknown",
        out["nonblackPct"], out["aplLinearPct"], out["worst200Pct"], out["unknownPct"]
    ));
    Ok(out)
}

entry!(run);

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(hex: &str) -> Value {
        json!({"type": "solid", "color": hex})
    }

    /// A 466 dial (bounds at the origin): black frame, one child layer.
    fn dial(child: Value) -> Value {
        json!({
            "id": 9, "name": "S01_ACTIVE", "type": "FRAME",
            "absoluteBounds": {"x": 0, "y": 0, "width": 466, "height": 466},
            "fills": [solid("#000000")],
            "children": [child],
        })
    }

    fn layer(id: u64, name: &str, fill: Value, bounds: Value) -> Value {
        json!({"id": id, "name": name, "type": "RECTANGLE", "fills": [fill], "absoluteBounds": bounds})
    }

    fn full() -> Value {
        json!({"x": 0, "y": 0, "width": 466, "height": 466})
    }

    fn pct_of(out: &Value, key: &str) -> f64 {
        out[key].as_f64().unwrap_or(-1.0)
    }

    #[test]
    fn a_white_left_half_is_about_half_nonblack() {
        let half = json!({"x": 0, "y": 0, "width": 233, "height": 466});
        let out = estimate(&dial(layer(10, "half", solid("#FFFFFF"), half))).expect("estimate");
        let nb = pct_of(&out, "nonblackPct");
        assert!((45.0..=55.0).contains(&nb), "nonblack {nb} should be ~50");
        let apl = pct_of(&out, "aplLinearPct");
        assert!((45.0..=55.0).contains(&apl), "APL {apl} should be ~50 (white lines at 1, black at 0)");
        assert_eq!(pct_of(&out, "unknownPct"), 0.0);
    }

    #[test]
    fn an_invisible_top_layer_is_ignored() {
        let mut top = layer(11, "ghost", solid("#FFFFFF"), full());
        top["visible"] = json!(false);
        let frame = dial(top);
        let out = estimate(&frame).expect("estimate");
        assert_eq!(pct_of(&out, "nonblackPct"), 0.0, "the hidden white layer never shows");
    }

    #[test]
    fn bright_threshold_matches_the_shared_box() {
        // #B3B3B3 (179) is RRMS-bright; #999999 (153) is not.
        let bright = estimate(&dial(layer(10, "g", solid("#B3B3B3"), full()))).expect("estimate");
        assert!(pct_of(&bright, "brightPct") > 99.0, "179 grey fills the bright box: {}", pct_of(&bright, "brightPct"));
        let dim = estimate(&dial(layer(10, "g", solid("#999999"), full()))).expect("estimate");
        assert_eq!(pct_of(&dim, "brightPct"), 0.0, "153 grey stays out of the box");
        assert!(pct_of(&dim, "nonblackPct") > 99.0, "but it is still nonblack");
    }

    #[test]
    fn an_unpriceable_top_paint_reports_unknown_not_black() {
        let half = json!({"x": 0, "y": 0, "width": 466, "height": 233});
        let grad = layer(10, "grad", json!({"type": "gradientLinear"}), half);
        let out = estimate(&dial(grad)).expect("estimate");
        let unknown = pct_of(&out, "unknownPct");
        assert!((40.0..=60.0).contains(&unknown), "unknown share ~half the dial, got {unknown}");
        assert_eq!(pct_of(&out, "nonblackPct"), 0.0, "the known half is the black frame");
    }

    #[test]
    fn worst_window_finds_a_dense_corner() {
        // A 200x200 white block centred on the dial.
        let block = json!({"x": 133, "y": 133, "width": 200, "height": 200});
        let out = estimate(&dial(layer(10, "block", solid("#FFFFFF"), block))).expect("estimate");
        assert!(pct_of(&out, "worst200Pct") > 75.0, "a window over the block is dense: {}", pct_of(&out, "worst200Pct"));
        assert!(pct_of(&out, "nonblackPct") < 35.0, "overall share stays modest: {}", pct_of(&out, "nonblackPct"));
    }

    #[test]
    fn non_frames_and_missing_bounds_refuse() {
        let mut rect = dial(layer(10, "x", solid("#FFFFFF"), full()));
        rect["type"] = json!("RECTANGLE");
        assert!(estimate(&rect).is_err());
        let mut bare = dial(layer(10, "x", solid("#FFFFFF"), full()));
        bare.as_object_mut().expect("object").remove("absoluteBounds");
        assert!(estimate(&bare).is_err());
    }
}
