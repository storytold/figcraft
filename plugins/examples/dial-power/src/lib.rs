//! Dial power: estimates the selected dial frame's draw from its layers,
//! without exporting any PNG. The dial circle (the frame's smaller side,
//! centred on the frame) is sampled on a 2px grid; each sample composites
//! the frame fill and then every covering sibling layer in stacking order
//! (honouring the frame's `reverseZ`), and the same definitions as the
//! team's PNG-side measure carry over: nonblack is `max(R,G,B) > 24`,
//! bright is the `R>168 ∧ G>168 ∧ B>128 ∧ A>168` box, and the APL proxy
//! linearises each channel with gamma 2.2 and averages (the Dong-model
//! stand-in — a relative ranking signal, never a watt claim; see the
//! README for the full list of approximations).
//!
//! Paint that cannot be priced (gradients, images, visible strokes on
//! otherwise transparent layers) is tracked as *unknown* through the
//! whole stack: an opaque solid above it makes the sample known again, a
//! translucent one does not. Layers above a mask are scaled by the
//! mask's coverage (see [`mask_paint`]), not clipped at full strength.

use figcraft_plugin_sdk::{Input, Result, Value, call, entry, json, notify};

/// Sample grid pitch in frame pixels.
const STEP: f64 = 2.0;
/// Worst-window size in samples (200px at the 2px pitch).
const WINDOW: usize = 100;
/// Sample budget: the grid buffer stays well inside the host memory
/// limit (~1M samples); bigger frames refuse instead of allocating blind.
const MAX_SAMPLES: usize = 1_000_000;

/// A straight-alpha colour: channels 0..=255, alpha 0..=1.
#[derive(Clone, Copy)]
struct Rgba {
    r: f64,
    g: f64,
    b: f64,
    a: f64,
}

/// What a layer paints at a covered point: a solid colour (every visible
/// solid fill composited in order, × fill × layer opacity), an
/// unpriceable paint (`Unknown`), or nothing (`Transparent`). A visible
/// stroke on an otherwise transparent layer also reports `Unknown`.
#[derive(Clone, Copy)]
enum LayerPaint {
    Solid(Rgba),
    Unknown,
    Transparent,
    /// A visible stroke on an otherwise transparent layer: unpriceable
    /// only inside the stroke band (a rectangle's border band, or an
    /// ellipse's elliptical band), transparent elsewhere — the interior
    /// of a stroke-only ring still shows whatever is below it.
    StrokeBand {
        weight: f64,
        ellipse: bool,
        /// Stroke alignment: 0 centered, 1 inside, 2 outside.
        align: u8,
    },
}

/// One sample's compositing state: outside the dial, unpriceable, or a
/// known colour.
#[derive(Clone, Copy)]
enum Sample {
    Outside,
    Unknown,
    Known(Rgba),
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

/// Standard source-over for straight-alpha colours.
fn over(dst: Rgba, src: Rgba) -> Rgba {
    let a = src.a + dst.a * (1.0 - src.a);
    if a <= 0.0 {
        return Rgba { r: 0.0, g: 0.0, b: 0.0, a: 0.0 };
    }
    let mix = |s: f64, d: f64| (s * src.a + d * dst.a * (1.0 - src.a)) / a;
    Rgba { r: mix(src.r, dst.r), g: mix(src.g, dst.g), b: mix(src.b, dst.b), a }
}

/// The paint `node` shows at a covered point (see [`LayerPaint`]): fills
/// composite bottom-up in array order; a non-solid fill makes everything
/// below it unknown unless a later opaque solid covers it completely.
fn layer_paint(node: &Value) -> LayerPaint {
    let layer_opacity = node["opacity"].as_f64().filter(|o| o.is_finite()).unwrap_or(1.0).clamp(0.0, 1.0);
    if layer_opacity <= 0.0 {
        return LayerPaint::Transparent;
    }
    // Fills composite among themselves first (each at its own opacity);
    // the layer opacity applies afterwards to the composited result —
    // multiplying per-fill would double-count it in multi-fill stacks.
    match fill_composite(node) {
        LayerPaint::Solid(mut c) => {
            c.a *= layer_opacity;
            LayerPaint::Solid(c)
        }
        other => other,
    }
}

/// A node's own fills/strokes composited, before its layer opacity: the
/// frame's fill uses this directly (the frame opacity is applied once to
/// the whole assembled sample stack in [`estimate`], so counting it here
/// too would square it).
fn fill_composite(node: &Value) -> LayerPaint {
    let mut acc = Sample::Known(Rgba { r: 0.0, g: 0.0, b: 0.0, a: 0.0 });
    if let Some(fills) = node["fills"].as_array() {
        for fill in fills {
            if fill["visible"].as_bool() == Some(false) {
                continue;
            }
            let fo = fill["opacity"].as_f64().filter(|o| o.is_finite()).unwrap_or(1.0).clamp(0.0, 1.0);
            if fo <= 0.0 {
                continue;
            }
            if fill["type"].as_str() == Some("solid") {
                match fill["color"].as_str().and_then(parse_hex) {
                    Some(mut c) => {
                        c.a *= fo;
                        acc = match acc {
                            Sample::Known(d) => Sample::Known(over(d, c)),
                            // An opaque solid hides whatever is below.
                            _ if c.a >= 1.0 => Sample::Known(c),
                            other => other,
                        };
                    }
                    None => acc = Sample::Unknown,
                }
            } else {
                acc = Sample::Unknown;
            }
        }
    }
    match acc {
        Sample::Unknown => LayerPaint::Unknown,
        Sample::Known(c) if c.a > 0.0 => LayerPaint::Solid(c),
        Sample::Known(_) => {
            let stroked = node["strokes"]
                .as_array()
                .is_some_and(|ss| ss.iter().any(|s| s["visible"].as_bool() != Some(false) && s["opacity"].as_f64().unwrap_or(1.0) > 0.0));
            if stroked {
                let weight = node["strokeWeight"].as_f64().filter(|w| w.is_finite() && *w > 0.0).unwrap_or(1.0);
                let align = match node["strokeAlign"].as_str().unwrap_or_default().to_ascii_lowercase().as_str() {
                    "inside" => 1,
                    "outside" => 2,
                    _ => 0,
                };
                LayerPaint::StrokeBand { weight, ellipse: node["type"].as_str() == Some("ELLIPSE"), align }
            } else {
                LayerPaint::Transparent
            }
        }
        Sample::Outside => LayerPaint::Transparent,
    }
}

/// Whether point (`px`, `py`) lies in a stroke band, by alignment:
/// centered strokes straddle the path (half weight each side, plus one
/// sample margin), inside strokes lie within the path, outside strokes
/// beyond it. Rectangles measure from their edges; ellipses by
/// normalised radius from their rim (1).
fn in_stroke_band(px: f64, py: f64, bb: Bounds, weight: f64, ellipse: bool, align: u8) -> bool {
    let (x, y, w, h) = bb;
    if w == 0.0 || h == 0.0 {
        // A degenerate box is a line segment (the host creates lines
        // with a zero local dimension, and world bounds exclude the
        // stroke): the stroke rides the segment itself, so the band
        // is the distance to the segment box. Alignment has no
        // interior to offset into; outside strokes band wider.
        let out_dx = (x - px).max(0.0).max(px - (x + w));
        let out_dy = (y - py).max(0.0).max(py - (y + h));
        let inside = (x..=x + w).contains(&px) && (y..=y + h).contains(&py);
        let dist = if inside { 0.0 } else { out_dx.hypot(out_dy) };
        return dist <= if align == 2 { weight + STEP } else { weight / 2.0 + STEP };
    }
    if ellipse {
        let (rx, ry) = (w / 2.0, h / 2.0);
        if rx <= 0.0 || ry <= 0.0 {
            return false;
        }
        let q = ((px - (x + rx)) / rx).powi(2) + ((py - (y + ry)) / ry).powi(2);
        let r = q.sqrt();
        let center_t = (weight / 2.0 + STEP) / rx.min(ry);
        let full_t = (weight + STEP) / rx.min(ry);
        match align {
            1 => r >= (1.0 - full_t).max(0.0) && r <= 1.0,
            2 => r >= 1.0 && r <= 1.0 + full_t,
            _ => r >= (1.0 - center_t).max(0.0) && r <= 1.0 + center_t,
        }
    } else {
        let inside = (x..=x + w).contains(&px) && (y..=y + h).contains(&py);
        let edge_dist = (px - x).min(x + w - px).min(py - y).min(y + h - py);
        let out_dx = (x - px).max(0.0).max(px - (x + w));
        let out_dy = (y - py).max(0.0).max(py - (y + h));
        let out_dist = out_dx.hypot(out_dy);
        match align {
            1 => inside && edge_dist <= weight + STEP,
            2 => !inside && out_dist <= weight + STEP,
            _ => {
                if inside {
                    edge_dist <= weight / 2.0 + STEP
                } else {
                    out_dist <= weight / 2.0 + STEP
                }
            }
        }
    }
}

/// Whether point (`px`, `py`) lies inside a mask shape: a rectangle's
/// bounds, or an ellipse's normalised disc.
fn in_shape(px: f64, py: f64, bb: Bounds, ellipse: bool) -> bool {
    let (x, y, w, h) = bb;
    if ellipse {
        let (rx, ry) = (w / 2.0, h / 2.0);
        rx > 0.0 && ry > 0.0 && ((px - (x + rx)) / rx).powi(2) + ((py - (y + ry)) / ry).powi(2) <= 1.0
    } else {
        px >= x && px <= x + w && py >= y && py <= y + h
    }
}

/// A child's axis-aligned box (`absoluteBounds`): (x, y, width, height).
type Bounds = (f64, f64, f64, f64);

fn bounds(node: &Value) -> Option<Bounds> {
    let b = node.get("absoluteBounds")?;
    let x = b["x"].as_f64()?;
    let y = b["y"].as_f64()?;
    let w = b["width"].as_f64()?;
    let h = b["height"].as_f64()?;
    // Zero width/height is kept: lines have one (see
    // `in_stroke_band`); the frame itself rejects degenerate boxes.
    if [x, y, w, h].iter().all(|v| v.is_finite()) && w >= 0.0 && h >= 0.0 { Some((x, y, w, h)) } else { None }
}

fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

/// How an active mask scales the layers above it in its paint run,
/// following the renderer (`mask_pixels` + tiny-skia's `Mask`):
/// a vector mask counts its outline fully (paint and opacity aside),
/// an alpha mask scales by its painted alpha (fill alpha composited,
/// then layer opacity), a luminance mask by that alpha times the
/// painted colour's luminance (`0.2126R + 0.7152G + 0.0722B` on the
/// straight colour). Unpriceable mask paint (a gradient fill) has no
/// single factor; a stroke-only mask paints only in its stroke band.
#[derive(Clone, Copy)]
enum MaskPaint {
    Vector,
    Factor(f64),
    Unknown,
    StrokeBand { weight: f64, align: u8 },
}

/// An active mask's clip shape and coverage paint: `ellipse` is the
/// shape (and stroke-band) geometry, `bounds` its box.
#[derive(Clone, Copy)]
struct MaskClip {
    bounds: Bounds,
    ellipse: bool,
    paint: MaskPaint,
}

/// The coverage a mask applies at one sample: a known scale in
/// `0..=1`, or unpriceable (the mask's own paint varies there).
#[derive(Clone, Copy)]
enum MaskFactor {
    Known(f64),
    Unknown,
}

fn mask_factor_at(clip: &MaskClip, px: f64, py: f64) -> MaskFactor {
    // A degenerate (zero-width/height) box has no fill area: even
    // samples exactly on the collapsed axis get zero fill coverage
    // (the stroke-band branch below is unaffected).
    let (_, _, w, h) = clip.bounds;
    let inside = w > 0.0 && h > 0.0 && in_shape(px, py, clip.bounds, clip.ellipse);
    match clip.paint {
        MaskPaint::Vector => MaskFactor::Known(if inside { 1.0 } else { 0.0 }),
        MaskPaint::Factor(f) => MaskFactor::Known(if inside { f } else { 0.0 }),
        MaskPaint::Unknown => {
            if inside {
                MaskFactor::Unknown
            } else {
                MaskFactor::Known(0.0)
            }
        }
        MaskPaint::StrokeBand { weight, align } => {
            if in_stroke_band(px, py, clip.bounds, weight, clip.ellipse, align) {
                MaskFactor::Unknown
            } else {
                MaskFactor::Known(0.0)
            }
        }
    }
}

/// One paint over a sample state (see [`estimate`]): transparent
/// changes nothing, an opaque solid replaces an unknown sample, any
/// other solid composites over a known one, unknown paint makes the
/// sample unknown.
fn composite_over(state: Sample, eff: LayerPaint) -> Sample {
    match (state, &eff) {
        (_, LayerPaint::Transparent) => state,
        (Sample::Unknown, LayerPaint::Solid(c)) if c.a >= 1.0 => Sample::Known(*c),
        (Sample::Unknown, _) => Sample::Unknown,
        (Sample::Known(d), LayerPaint::Solid(c)) => Sample::Known(over(d, *c)),
        (Sample::Known(_), LayerPaint::Unknown) => Sample::Unknown,
        (Sample::Outside, _) => Sample::Outside,
        (Sample::Known(d), LayerPaint::StrokeBand { .. }) => Sample::Known(d),
    }
}

/// A paint run's composited result (over transparent black) applied
/// to the sample below the run. The renderer masks the composited
/// layer once (`draw_masked`), so coverage scales the run's alpha
/// here — never each child in turn. An unmasked run applies at full
/// strength; a run that paints nothing, or is masked to nothing,
/// leaves the sample below untouched.
fn apply_run(state: Sample, run: Sample, factor: Option<MaskFactor>) -> Sample {
    if let Sample::Known(c) = run
        && c.a <= 0.0
    {
        return state;
    }
    match factor {
        None => match run {
            Sample::Known(c) => composite_over(state, LayerPaint::Solid(c)),
            _ => Sample::Unknown,
        },
        Some(MaskFactor::Known(f)) if f <= 0.0 => state,
        Some(MaskFactor::Known(f)) => match run {
            Sample::Known(mut c) => {
                c.a = (c.a * f).clamp(0.0, 1.0);
                composite_over(state, LayerPaint::Solid(c))
            }
            _ => Sample::Unknown,
        },
        Some(MaskFactor::Unknown) => Sample::Unknown,
    }
}

/// The coverage paint of mask node `node`, from its own paint ignoring
/// `showMask` (an unshown mask still masks with its full paint; the
/// host emits `maskType` only on mask layers, `alpha` by default).
fn mask_paint(node: &Value, paint: LayerPaint) -> MaskPaint {
    let luminance = node["maskType"].as_str().unwrap_or_default().eq_ignore_ascii_case("luminance");
    if node["maskType"].as_str().unwrap_or_default().eq_ignore_ascii_case("vector") {
        return MaskPaint::Vector;
    }
    let factor = |c: Rgba| {
        // Simulate the renderer's 8-bit premultiplied mask pixel
        // (tiny-skia stores colour bytes rounded, then takes the
        // alpha byte for alpha masks and `ceil(luma * alpha * 255)`
        // — demultiplied, so the alpha cancels — for luminance
        // masks). Quantizing the float coverage directly would
        // overstate partial coverage: white at 99.7% fill opacity
        // stores 254, not 255, and at 66% it stores 168, not 169.
        // It also keeps opaque white at exactly 255 (the luminance
        // weights sum to 0.9999999999999999 unrounded).
        let a = c.a.clamp(0.0, 1.0);
        let alpha_byte = (a * 255.0).round();
        let f = if luminance {
            if alpha_byte <= 0.0 {
                0.0
            } else {
                let premult = |v: f64| (v.clamp(0.0, 255.0) * a).round();
                (0.2126 * premult(c.r) + 0.7152 * premult(c.g) + 0.0722 * premult(c.b)).ceil().clamp(0.0, 255.0) / 255.0
            }
        } else {
            alpha_byte / 255.0
        };
        MaskPaint::Factor(f)
    };
    match paint {
        LayerPaint::Solid(c) => factor(c),
        // No paint of its own hides everything — unless the node is a
        // container, whose painted alpha comes from descendants this
        // estimator does not fetch, so its coverage is unknown instead.
        LayerPaint::Transparent => {
            if matches!(node["type"].as_str(), Some("GROUP") | Some("FRAME")) {
                MaskPaint::Unknown
            } else {
                MaskPaint::Factor(0.0)
            }
        }
        LayerPaint::Unknown => MaskPaint::Unknown,
        LayerPaint::StrokeBand { weight, align, .. } => MaskPaint::StrokeBand { weight, align },
    }
}

/// One immediate layer's contribution (in stacking order): its bounds and
/// paint, plus the mask coverage it imposes on the layers above it when
/// it is an active mask.
struct KidPaint {
    bounds: Option<Bounds>,
    paint: LayerPaint,
    /// Coverage this layer imposes on the layers above it in its paint
    /// run (an active mask: `isMask` and visible — `showMask` only
    /// controls whether the mask itself also paints, not its coverage).
    mask: Option<MaskClip>,
    /// Raw `isMask` flag (any visibility): ends the previous paint run.
    mask_flag: bool,
}

/// The estimate for one frame node (pure: the tested core of the run).
fn estimate(frame: &Value) -> Result<Value> {
    if frame["type"].as_str() != Some("FRAME") {
        return Err("select a dial frame first".into());
    }
    let (bx, by, bw, bh) = bounds(frame).ok_or("the selected frame has no usable bounds")?;
    if bw <= 0.0 || bh <= 0.0 {
        return Err("the selected frame has no usable bounds".into());
    }
    let nx = (bw / STEP).ceil() as usize;
    let ny = (bh / STEP).ceil() as usize;
    let total = nx.saturating_mul(ny);
    if total > MAX_SAMPLES {
        return Err(format!("the frame is too large to estimate reliably ({bw:.0}x{bh:.0})"));
    }
    let center = (bx + bw / 2.0, by + bh / 2.0);
    let radius = bw.min(bh) / 2.0;
    let r2 = radius * radius;
    let frame_paint = fill_composite(frame);
    let base = match frame_paint {
        LayerPaint::Solid(c) => Sample::Known(over(Rgba { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }, c)),
        LayerPaint::Unknown => Sample::Unknown,
        LayerPaint::Transparent | LayerPaint::StrokeBand { .. } => Sample::Known(Rgba { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }),
    };
    let kid_paints: Vec<KidPaint> = frame["children"]
        .as_array()
        .map(|kids| {
            kids.iter()
                .map(|k| {
                    let hidden = k["visible"].as_bool() == Some(false);
                    let bb = if hidden { None } else { bounds(k) };
                    let mask_flag = k["isMask"].as_bool() == Some(true);
                    let own_paint = if hidden { LayerPaint::Transparent } else { layer_paint(k) };
                    let mask = if !hidden && mask_flag {
                        bb.map(|b| MaskClip { bounds: b, ellipse: k["type"].as_str() == Some("ELLIPSE"), paint: mask_paint(k, own_paint) })
                    } else {
                        None
                    };
                    // A shown mask also paints (beneath its content); an
                    // unshown one only masks.
                    let paint = if hidden || (mask_flag && k["showMask"].as_bool() != Some(true)) { LayerPaint::Transparent } else { own_paint };
                    KidPaint { bounds: bb, paint, mask, mask_flag }
                })
                .collect()
        })
        .unwrap_or_default();
    // Paint runs (Document::paint_runs_of): a visible mask starts a run
    // extending over the following non-mask layers; reverseZ reverses
    // the run order, not the layers inside a run.
    let mut runs: Vec<(usize, usize)> = Vec::new();
    {
        let mut i = 0;
        while i < kid_paints.len() {
            let mut j = i + 1;
            if kid_paints[i].mask.is_some() {
                while j < kid_paints.len() && !kid_paints[j].mask_flag {
                    j += 1;
                }
            }
            runs.push((i, j));
            i = j;
        }
        if frame["layout"]["reverseZ"].as_bool() == Some(true) {
            runs.reverse();
        }
    }
    // The renderer applies the frame's opacity to its whole assembled
    // contents, children included.
    let frame_opacity = frame["opacity"].as_f64().filter(|o| o.is_finite()).unwrap_or(1.0).clamp(0.0, 1.0);

    let mut samples: Vec<Sample> = Vec::with_capacity(total);
    for gy in 0..ny {
        for gx in 0..nx {
            let px = bx + (gx as f64 + 0.5) * STEP;
            let py = by + (gy as f64 + 0.5) * STEP;
            let dx = px - center.0;
            let dy = py - center.1;
            if dx * dx + dy * dy > r2 {
                samples.push(Sample::Outside);
                continue;
            }
            let mut state = base;
            // A stroke-only frame fill bands around the frame edge,
            // below every child run.
            if let LayerPaint::StrokeBand { weight, ellipse, align } = frame_paint
                && in_stroke_band(px, py, (bx, by, bw, bh), weight, ellipse, align)
            {
                state = Sample::Unknown;
            }
            for (rs, re) in &runs {
                let mut clip: Option<MaskClip> = None;
                // The run's own composite, over transparent black: the
                // mask (when the run has one) scales this result once,
                // in `apply_run` below — as `draw_masked` does.
                let mut run_state = Sample::Known(Rgba { r: 0.0, g: 0.0, b: 0.0, a: 0.0 });
                for kid in &kid_paints[*rs..*re] {
                    let own_mask = kid.mask.is_some();
                    if let Some(m) = kid.mask {
                        clip = Some(m);
                    }
                    // The mask's own (shown) paint draws beneath its
                    // content, gated only by its shape and unscaled.
                    if own_mask
                        && let Some(c) = clip
                        && !in_shape(px, py, c.bounds, c.ellipse)
                    {
                        continue;
                    }
                    let eff = match kid.paint {
                        LayerPaint::StrokeBand { weight, ellipse, align } => {
                            let Some(bb) = kid.bounds else { continue };
                            if in_stroke_band(px, py, bb, weight, ellipse, align) {
                                LayerPaint::Unknown
                            } else {
                                continue;
                            }
                        }
                        paint => {
                            let Some((x, y, w, h)) = kid.bounds else { continue };
                            // A fill paints no area on a degenerate
                            // box (stroke bands are handled above).
                            if w == 0.0 || h == 0.0 {
                                continue;
                            }
                            if px < x || px > x + w || py < y || py > y + h {
                                continue;
                            }
                            paint
                        }
                    };
                    if own_mask {
                        state = composite_over(state, eff);
                    } else {
                        run_state = composite_over(run_state, eff);
                    }
                }
                let factor = clip.map(|c| mask_factor_at(&c, px, py));
                state = apply_run(state, run_state, factor);
            }
            if frame_opacity <= 0.0 {
                state = Sample::Known(Rgba { r: 0.0, g: 0.0, b: 0.0, a: 0.0 });
            } else if let Sample::Known(mut c) = state {
                c.a *= frame_opacity;
                state = Sample::Known(c);
            }
            samples.push(state);
        }
    }

    let mut dial = 0usize;
    let mut known = 0usize;
    let mut nonblack = 0usize;
    let mut bright = 0usize;
    let mut lin_sum = 0.0f64;
    for s in &samples {
        let Sample::Known(c) = s else {
            if matches!(s, Sample::Unknown) {
                dial += 1;
            }
            continue;
        };
        dial += 1;
        known += 1;
        // A fully transparent composite contributes black, whatever RGB
        // the straight-alpha channels still carry.
        let c = if c.a <= 0.0 { Rgba { r: 0.0, g: 0.0, b: 0.0, a: 0.0 } } else { *c };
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

    // Worst local density over every WINDOW-sized placement, via summed-
    // area tables of the known and nonblack sample masks.
    let mut worst: Option<f64> = None;
    if nx >= WINDOW && ny >= WINDOW {
        let stride = nx + 1;
        let mut known_sum = vec![0i32; stride * (ny + 1)];
        let mut black_sum = vec![0i32; stride * (ny + 1)];
        for gy in 0..ny {
            for gx in 0..nx {
                let (kn, nb) = match samples[gy * nx + gx] {
                    Sample::Known(c) => (1, i32::from(c.r.max(c.g).max(c.b) > 24.0)),
                    _ => (0, 0),
                };
                known_sum[(gy + 1) * stride + gx + 1] =
                    kn + known_sum[gy * stride + gx + 1] + known_sum[(gy + 1) * stride + gx] - known_sum[gy * stride + gx];
                black_sum[(gy + 1) * stride + gx + 1] =
                    nb + black_sum[gy * stride + gx + 1] + black_sum[(gy + 1) * stride + gx] - black_sum[gy * stride + gx];
            }
        }
        let rect = |sat: &[i32], x0: usize, y0: usize| {
            let (x1, y1) = (x0 + WINDOW, y0 + WINDOW);
            sat[y1 * stride + x1] - sat[y0 * stride + x1] - sat[y1 * stride + x0] + sat[y0 * stride + x0]
        };
        for wy in 0..=(ny - WINDOW) {
            for wx in 0..=(nx - WINDOW) {
                let kn = rect(&known_sum, wx, wy);
                if kn > 0 {
                    let d = 100.0 * rect(&black_sum, wx, wy) as f64 / kn as f64;
                    worst = Some(worst.map_or(d, |w| w.max(d)));
                }
            }
        }
    }

    // Unavailable measurements report null, never a measured-looking 0:
    // no known samples (fully unknown dial) or no fitting window (small
    // frame) cannot be told apart from a true black dial by a bare 0.
    let pct_opt = |n: usize, d: usize| if d == 0 { Value::Null } else { json!(round1(100.0 * n as f64 / d as f64)) };
    Ok(json!({
        "frame": frame["name"].as_str().unwrap_or_default(),
        "nonblackPct": pct_opt(nonblack, known),
        "brightPct": pct_opt(bright, known),
        "aplLinearPct": if known == 0 { Value::Null } else { json!(round1(100.0 * lin_sum / known as f64)) },
        "worst200Pct": worst.map_or(Value::Null, |w| json!(round1(w))),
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
    let frame = call(
        "node.get",
        &json!({"id": id, "fields": ["id", "name", "type", "absoluteBounds", "fills", "strokes", "strokeWeight", "strokeAlign", "opacity", "visible", "layout", "isMask", "maskType", "showMask"]}),
    )?;
    let out = estimate(&frame)?;
    let show = |k: &str| match out[k].as_f64() {
        Some(v) => format!("{v}%"),
        None => "n/a".to_string(),
    };
    notify(&format!(
        "Dial power estimate: {} nonblack · {} bright · {} APL (linear) · worst200 {} · {}% unknown",
        show("nonblackPct"),
        show("brightPct"),
        show("aplLinearPct"),
        show("worst200Pct"),
        out["unknownPct"]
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
        let out = estimate(&dial(top)).expect("estimate");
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
    fn an_uncovered_gradient_frame_is_fully_unknown() {
        let frame = json!({
            "id": 9, "name": "GRAD", "type": "FRAME",
            "absoluteBounds": {"x": 0, "y": 0, "width": 466, "height": 466},
            "fills": [{"type": "gradientLinear"}],
            "children": [],
        });
        let out = estimate(&frame).expect("estimate");
        assert_eq!(pct_of(&out, "unknownPct"), 100.0);
        assert!(out["nonblackPct"].is_null(), "no known samples: null, not a measured 0");
    }

    #[test]
    fn an_opaque_cover_over_unknown_becomes_known() {
        let grad = layer(10, "grad", json!({"type": "gradientLinear"}), full());
        let cover = layer(11, "cover", solid("#FFFFFF"), full());
        let mut frame = dial(grad.clone());
        frame["children"] = json!([grad, cover]);
        let out = estimate(&frame).expect("estimate");
        assert_eq!(pct_of(&out, "unknownPct"), 0.0, "the opaque white cover prices every sample");
        assert!(pct_of(&out, "nonblackPct") > 99.0);
    }

    #[test]
    fn a_translucent_cover_over_unknown_stays_unknown() {
        let grad = layer(10, "grad", json!({"type": "gradientLinear"}), full());
        let mut veil = layer(11, "veil", solid("#000000"), full());
        veil["opacity"] = json!(0.5);
        let mut frame = dial(grad.clone());
        frame["children"] = json!([grad, veil]);
        let out = estimate(&frame).expect("estimate");
        assert!(pct_of(&out, "unknownPct") > 90.0, "50% black over a gradient still hides it: {}", pct_of(&out, "unknownPct"));
    }

    #[test]
    fn stacked_fills_composite_instead_of_replacing() {
        // Opaque white under a 50% black fill renders mid-grey (127).
        let layer = json!({
            "id": 10, "name": "stack", "type": "RECTANGLE",
            "fills": [solid("#FFFFFF"), {"type": "solid", "color": "#000000", "opacity": 0.5}],
            "absoluteBounds": full(),
        });
        let out = estimate(&dial(layer)).expect("estimate");
        assert!(pct_of(&out, "nonblackPct") > 99.0, "grey 127 is nonblack");
        let apl = pct_of(&out, "aplLinearPct");
        assert!((15.0..=30.0).contains(&apl), "APL of mid-grey ~21.7, got {apl}");
    }

    #[test]
    fn a_zero_opacity_white_frame_fill_is_black() {
        let frame = json!({
            "id": 9, "name": "GHOST", "type": "FRAME",
            "absoluteBounds": {"x": 0, "y": 0, "width": 466, "height": 466},
            "fills": [{"type": "solid", "color": "#FFFFFF", "opacity": 0.0}],
            "children": [],
        });
        let out = estimate(&frame).expect("estimate");
        assert_eq!(pct_of(&out, "nonblackPct"), 0.0);
        assert_eq!(pct_of(&out, "aplLinearPct"), 0.0);
    }

    #[test]
    fn a_stroke_only_layer_counts_as_unknown() {
        let ring = json!({
            "id": 10, "name": "ring", "type": "RECTANGLE", "fills": [],
            "strokes": [solid("#FFFFFF")], "absoluteBounds": full(),
        });
        let out = estimate(&dial(ring)).expect("estimate");
        let unknown = pct_of(&out, "unknownPct");
        assert!(unknown > 0.0 && unknown < 10.0, "only the border band is unpriceable, got {unknown}");
        assert_eq!(pct_of(&out, "nonblackPct"), 0.0, "the interior is the black frame");

        let mut hidden = json!({
            "id": 10, "name": "ring", "type": "RECTANGLE", "fills": [],
            "strokes": [{"type": "solid", "color": "#FFFFFF", "visible": false}], "absoluteBounds": full(),
        });
        hidden["strokes"] = json!([{"type": "solid", "color": "#FFFFFF", "visible": false}]);
        let out = estimate(&dial(hidden)).expect("estimate");
        assert_eq!(pct_of(&out, "unknownPct"), 0.0, "a hidden stroke prices as transparent");
    }

    #[test]
    fn reverse_z_flips_the_visible_top_layer() {
        let mut frame = json!({
            "id": 9, "name": "RZ", "type": "FRAME",
            "absoluteBounds": {"x": 0, "y": 0, "width": 466, "height": 466},
            "fills": [solid("#000000")],
            "children": [
                layer(10, "black", solid("#000000"), full()),
                layer(11, "white", solid("#FFFFFF"), full()),
            ],
        });
        let normal = estimate(&frame).expect("estimate");
        assert!(pct_of(&normal, "nonblackPct") > 99.0, "white on top normally");
        frame["layout"] = json!({"mode": "none", "reverseZ": true});
        let reversed = estimate(&frame).expect("estimate");
        assert_eq!(pct_of(&reversed, "nonblackPct"), 0.0, "black on top with reverseZ");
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
    fn worst_window_sees_edge_strips() {
        // A 16px white strip on the rightmost edge, inside every stride
        // blind spot of a strided search.
        let strip = json!({"x": 450, "y": 0, "width": 16, "height": 466});
        let out = estimate(&dial(layer(10, "strip", solid("#FFFFFF"), strip))).expect("estimate");
        assert!(pct_of(&out, "nonblackPct") > 0.0, "the strip counts overall");
        assert!(pct_of(&out, "worst200Pct") > 3.0, "and in some window: {}", pct_of(&out, "worst200Pct"));
    }

    #[test]
    fn an_oversized_frame_refuses_instead_of_allocating() {
        let big = json!({
            "id": 9, "name": "BIG", "type": "FRAME",
            "absoluteBounds": {"x": 0, "y": 0, "width": 10000, "height": 10000},
            "fills": [solid("#000000")],
            "children": [],
        });
        assert!(estimate(&big).is_err(), "10000x10000 must refuse, not allocate");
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

    #[test]
    fn layer_opacity_applies_after_its_fills_composite() {
        // White under 50% black (fills composite to grey 127), whole layer
        // at 50% over the black frame renders ~64: APL ~4.7%, not ~11.6%
        // from multiplying opacity into each fill first.
        let mut stack = layer(10, "stack", solid("#FFFFFF"), full());
        stack["fills"] = json!([solid("#FFFFFF"), {"type": "solid", "color": "#000000", "opacity": 0.5}]);
        stack["opacity"] = json!(0.5);
        let out = estimate(&dial(stack)).expect("estimate");
        let apl = pct_of(&out, "aplLinearPct");
        assert!((3.0..=7.0).contains(&apl), "APL of rendered ~64 grey should be ~4.7, got {apl}");
    }

    #[test]
    fn zero_opacity_paint_is_transparent_not_unknown() {
        let grad = layer(10, "grad", json!({"type": "gradientLinear", "opacity": 0.0}), full());
        let out = estimate(&dial(grad)).expect("estimate");
        assert_eq!(pct_of(&out, "unknownPct"), 0.0, "a 0-opacity gradient shows nothing");

        let mut ghost_grad = layer(10, "grad", json!({"type": "gradientLinear"}), full());
        ghost_grad["opacity"] = json!(0.0);
        let out = estimate(&dial(ghost_grad)).expect("estimate");
        assert_eq!(pct_of(&out, "unknownPct"), 0.0, "a 0-opacity layer shows nothing");

        let ring = json!({
            "id": 10, "name": "ring", "type": "RECTANGLE", "fills": [],
            "strokes": [{"type": "solid", "color": "#FFFFFF", "opacity": 0.0}], "absoluteBounds": full(),
        });
        let out = estimate(&dial(ring)).expect("estimate");
        assert_eq!(pct_of(&out, "unknownPct"), 0.0, "a 0-opacity stroke paints nothing");
    }

    #[test]
    fn a_stroke_only_ellipse_bands_only_its_rim() {
        let ring = json!({
            "id": 10, "name": "ring", "type": "ELLIPSE", "fills": [],
            "strokes": [solid("#FFFFFF")], "strokeWeight": 1.5, "absoluteBounds": full(),
        });
        let out = estimate(&dial(ring.clone())).expect("estimate");
        let unknown = pct_of(&out, "unknownPct");
        assert!(unknown > 0.0 && unknown < 25.0, "only the rim band is unknown, got {unknown}");
        assert_eq!(pct_of(&out, "nonblackPct"), 0.0, "the interior is the black frame");

        let mut hidden = ring;
        hidden["strokes"] = json!([{"type": "solid", "color": "#FFFFFF", "visible": false}]);
        let out = estimate(&dial(hidden)).expect("estimate");
        assert_eq!(pct_of(&out, "unknownPct"), 0.0, "hiding the stroke removes the band");
    }

    #[test]
    fn frame_opacity_applies_to_the_whole_composite() {
        // 50% frame + full white child: assembled alpha is 50%, below the
        // bright box (A>168), though the RGB is still white.
        let mut frame = dial(layer(10, "w", solid("#FFFFFF"), full()));
        frame["opacity"] = json!(0.5);
        let out = estimate(&frame).expect("estimate");
        assert_eq!(pct_of(&out, "brightPct"), 0.0, "50% assembled alpha cannot be RRMS-bright");
        assert!(pct_of(&out, "nonblackPct") > 99.0, "the white still shows (dimmer)");

        let mut zero = dial(layer(10, "w", solid("#FFFFFF"), full()));
        zero["opacity"] = json!(0.0);
        let out = estimate(&zero).expect("estimate");
        assert_eq!(pct_of(&out, "nonblackPct"), 0.0, "a 0% frame shows nothing at all");
        assert_eq!(pct_of(&out, "aplLinearPct"), 0.0);
        assert_eq!(pct_of(&out, "unknownPct"), 0.0);
    }

    #[test]
    fn masked_content_is_clipped_before_reporting() {
        // Half-width opaque mask, then a full-width white layer above it
        // over a black dial: only the masked half renders white.
        let mask = json!({
            "id": 10, "name": "mask", "type": "RECTANGLE", "isMask": true,
            "fills": [solid("#000000")],
            "absoluteBounds": {"x": 0, "y": 0, "width": 233, "height": 466},
        });
        let mut frame = dial(mask.clone());
        frame["children"] = json!([mask, layer(11, "w", solid("#FFFFFF"), full())]);
        let out = estimate(&frame).expect("estimate");
        let nb = pct_of(&out, "nonblackPct");
        assert!((45.0..=55.0).contains(&nb), "only the masked half is white, got {nb}");
        assert_eq!(pct_of(&out, "unknownPct"), 0.0);

        frame["layout"] = json!({"mode": "none", "reverseZ": true});
        let out = estimate(&frame).expect("estimate");
        let nb = pct_of(&out, "nonblackPct");
        assert!((45.0..=55.0).contains(&nb), "one mask run reversed is itself: still half masked, got {nb}");
    }

    #[test]
    fn unavailable_measurements_are_null_not_zero() {
        // 100x100 frame: no 200px window fits.
        let small = json!({
            "id": 9, "name": "SMALL", "type": "FRAME",
            "absoluteBounds": {"x": 0, "y": 0, "width": 100, "height": 100},
            "fills": [solid("#FFFFFF")],
            "children": [],
        });
        let out = estimate(&small).expect("estimate");
        assert!(out["worst200Pct"].is_null(), "no window fits: null, not a measured 0");
        assert!(pct_of(&out, "nonblackPct") > 99.0);

        // Fully unknown gradient dial: nothing is measurable.
        let grad = json!({
            "id": 9, "name": "GRAD", "type": "FRAME",
            "absoluteBounds": {"x": 0, "y": 0, "width": 466, "height": 466},
            "fills": [{"type": "gradientLinear"}],
            "children": [],
        });
        let out = estimate(&grad).expect("estimate");
        assert!(out["nonblackPct"].is_null() && out["brightPct"].is_null() && out["aplLinearPct"].is_null() && out["worst200Pct"].is_null());
        assert_eq!(pct_of(&out, "unknownPct"), 100.0);
    }

    #[test]
    fn stroke_alignment_places_the_band() {
        // 20px outside-aligned ellipse ring on a black dial: the unknown
        // annulus just outside the ellipse is a modest share, the center
        // stays known black.
        let ring = |align: &str| {
            json!({
                "id": 10, "name": "ring", "type": "ELLIPSE", "fills": [],
                "strokes": [solid("#FFFFFF")], "strokeWeight": 20, "strokeAlign": align,
                "absoluteBounds": {"x": 33, "y": 33, "width": 400, "height": 400},
            })
        };
        let out = estimate(&dial(ring("outside"))).expect("estimate");
        let unknown = pct_of(&out, "unknownPct");
        assert!((8.0..=25.0).contains(&unknown), "outside annulus ~15%, got {unknown}");
        assert_eq!(pct_of(&out, "nonblackPct"), 0.0, "interior stays known black");

        let out = estimate(&dial(ring("inside"))).expect("estimate");
        let unknown = pct_of(&out, "unknownPct");
        assert!((10.0..=30.0).contains(&unknown), "inside annulus ~15%, got {unknown}");
        assert_eq!(pct_of(&out, "nonblackPct"), 0.0);
    }

    #[test]
    fn frame_opacity_applies_once_to_its_own_fill() {
        // 80%-opacity frame, opaque white fill, no children: assembled
        // alpha is 0.8 everywhere (204 > 168, RRMS-bright) — not 0.64
        // from applying frame opacity to the fill and then again to
        // the composite.
        let frame = json!({
            "id": 9, "name": "FADED", "type": "FRAME", "opacity": 0.8,
            "absoluteBounds": {"x": 0, "y": 0, "width": 466, "height": 466},
            "fills": [solid("#FFFFFF")],
            "children": [],
        });
        let out = estimate(&frame).expect("estimate");
        assert!(pct_of(&out, "brightPct") > 99.0, "alpha 204 stays in the bright box: {}", pct_of(&out, "brightPct"));
    }

    #[test]
    fn reverse_z_reverses_runs_not_layers() {
        // Runs: [black], [mask, white]. Normal: white clipped to the
        // mask's left half over black = ~50% nonblack. reverseZ paints
        // the mask run first (white left half), then the black run over
        // everything = 0%. Per-layer reversal would wrongly give ~50%.
        let mask = json!({
            "id": 10, "name": "mask", "type": "RECTANGLE", "isMask": true,
            "fills": [solid("#000000")],
            "absoluteBounds": {"x": 0, "y": 0, "width": 233, "height": 466},
        });
        let mut frame = dial(layer(9, "black", solid("#000000"), full()));
        frame["children"] = json!([layer(10, "black", solid("#000000"), full()), mask, layer(11, "white", solid("#FFFFFF"), full()),]);
        let out = estimate(&frame).expect("estimate");
        let nb = pct_of(&out, "nonblackPct");
        assert!((45.0..=55.0).contains(&nb), "normal: masked half white, got {nb}");
        frame["layout"] = json!({"mode": "none", "reverseZ": true});
        let out = estimate(&frame).expect("estimate");
        assert_eq!(pct_of(&out, "nonblackPct"), 0.0, "reversed runs put the black run last, over everything");
    }

    #[test]
    fn a_shown_mask_paints_beneath_its_content() {
        let shown = json!({
            "id": 10, "name": "mask", "type": "RECTANGLE", "isMask": true, "showMask": true,
            "fills": [solid("#FF0000")],
            "absoluteBounds": full(),
        });
        let out = estimate(&dial(shown.clone())).expect("estimate");
        assert!(pct_of(&out, "nonblackPct") > 99.0, "a shown mask paints its own fill");

        let mut unshown = shown;
        unshown["showMask"] = json!(false);
        let out = estimate(&dial(unshown)).expect("estimate");
        assert_eq!(pct_of(&out, "nonblackPct"), 0.0, "an unshown mask paints nothing (but still clips)");
    }

    /// A dial of [mask, full white content] over the black frame.
    fn masked_white(mask: Value) -> Value {
        let mut frame = dial(layer(11, "w", solid("#FFFFFF"), full()));
        frame["children"] = json!([mask, layer(11, "w", solid("#FFFFFF"), full())]);
        frame
    }

    #[test]
    fn a_black_luminance_mask_hides_white_content() {
        // The renderer scales masked content by the mask's luminance
        // (and painted alpha): a full black luminance mask hides the
        // white layer entirely, a white one lets it all through.
        let black = json!({
            "id": 10, "name": "mask", "type": "RECTANGLE", "isMask": true,
            "maskType": "luminance", "fills": [solid("#000000")],
            "absoluteBounds": full(),
        });
        let out = estimate(&masked_white(black)).expect("estimate");
        assert_eq!(pct_of(&out, "nonblackPct"), 0.0, "black luminance hides white content");
        assert_eq!(pct_of(&out, "brightPct"), 0.0);
        assert_eq!(pct_of(&out, "aplLinearPct"), 0.0);
        assert_eq!(pct_of(&out, "unknownPct"), 0.0);

        let white = json!({
            "id": 10, "name": "mask", "type": "RECTANGLE", "isMask": true,
            "maskType": "luminance", "fills": [solid("#FFFFFF")],
            "absoluteBounds": full(),
        });
        let out = estimate(&masked_white(white)).expect("estimate");
        assert!(pct_of(&out, "nonblackPct") > 99.0, "white luminance shows white content");
        assert!(pct_of(&out, "brightPct") > 99.0);
    }

    #[test]
    fn a_mid_grey_luminance_mask_half_shows_white_content() {
        // #808080 luminance is ~0.5 coverage: white over black renders
        // mid-grey (~128): nonblack, well below the bright box, APL of
        // a half-covered white.
        let mask = json!({
            "id": 10, "name": "mask", "type": "RECTANGLE", "isMask": true,
            "maskType": "luminance", "fills": [solid("#808080")],
            "absoluteBounds": full(),
        });
        let out = estimate(&masked_white(mask)).expect("estimate");
        assert!(pct_of(&out, "nonblackPct") > 99.0, "half-shown white is still nonblack");
        assert_eq!(pct_of(&out, "brightPct"), 0.0, "but far below the bright box");
        let apl = pct_of(&out, "aplLinearPct");
        assert!((15.0..=30.0).contains(&apl), "APL of ~half coverage should be ~21, got {apl}");
    }

    #[test]
    fn an_alpha_mask_scales_by_its_painted_alpha() {
        // Default alpha mask at 50% layer opacity: white content renders
        // at half coverage over black (~127), whatever the mask colour.
        let mask = json!({
            "id": 10, "name": "mask", "type": "RECTANGLE", "isMask": true,
            "opacity": 0.5, "fills": [solid("#000000")],
            "absoluteBounds": full(),
        });
        let out = estimate(&masked_white(mask)).expect("estimate");
        assert!(pct_of(&out, "nonblackPct") > 99.0, "half-shown white is nonblack");
        assert_eq!(pct_of(&out, "brightPct"), 0.0, "half alpha is below the bright box");
        let apl = pct_of(&out, "aplLinearPct");
        assert!((15.0..=30.0).contains(&apl), "APL of 50% white over black ~21, got {apl}");

        // A fully transparent fill paints no alpha at all: the content
        // above it is hidden, mask rectangle notwithstanding.
        let clear = json!({
            "id": 10, "name": "mask", "type": "RECTANGLE", "isMask": true,
            "fills": [solid("#00000000")],
            "absoluteBounds": full(),
        });
        let out = estimate(&masked_white(clear)).expect("estimate");
        assert_eq!(pct_of(&out, "nonblackPct"), 0.0, "a transparent alpha mask hides its content");
        assert_eq!(pct_of(&out, "unknownPct"), 0.0, "and that is known, not unknown");
    }

    #[test]
    fn an_empty_default_mask_hides_its_content() {
        // A mask with no paint (the host default is an alpha mask)
        // renders alpha 0 everywhere, so nothing above it shows.
        let mask = json!({
            "id": 10, "name": "mask", "type": "RECTANGLE", "isMask": true,
            "absoluteBounds": full(),
        });
        let out = estimate(&masked_white(mask)).expect("estimate");
        assert_eq!(pct_of(&out, "nonblackPct"), 0.0, "an empty alpha mask hides its content");
        assert_eq!(pct_of(&out, "unknownPct"), 0.0);
    }

    #[test]
    fn a_vector_mask_uses_its_outline_regardless_of_paint() {
        // Vector masks count their outline fully: neither a transparent
        // fill nor 0% layer opacity weakens them — only the shape clips.
        let mask = json!({
            "id": 10, "name": "mask", "type": "RECTANGLE", "isMask": true,
            "maskType": "vector", "opacity": 0.0, "fills": [solid("#00000000")],
            "absoluteBounds": {"x": 0, "y": 0, "width": 233, "height": 466},
        });
        let out = estimate(&masked_white(mask)).expect("estimate");
        let nb = pct_of(&out, "nonblackPct");
        assert!((45.0..=55.0).contains(&nb), "the outline alone clips to the left half, got {nb}");
        assert_eq!(pct_of(&out, "unknownPct"), 0.0);
    }

    #[test]
    fn an_unpriceable_mask_paint_makes_its_content_unknown() {
        // A gradient alpha mask's coverage varies per point in a way the
        // estimator cannot price: covered samples report unknown, not
        // the white content showing through at full strength.
        let mask = json!({
            "id": 10, "name": "mask", "type": "RECTANGLE", "isMask": true,
            "fills": [{"type": "gradientLinear"}],
            "absoluteBounds": full(),
        });
        let out = estimate(&masked_white(mask)).expect("estimate");
        assert_eq!(pct_of(&out, "unknownPct"), 100.0, "every covered sample is unpriceable");
        assert!(out["nonblackPct"].is_null(), "no known samples: null, not a measured 0");

        // A group mask paints through its descendants, which the
        // estimator does not fetch: unknown, never a confident 0.
        let group = json!({
            "id": 10, "name": "mask", "type": "GROUP", "isMask": true,
            "absoluteBounds": full(),
        });
        let out = estimate(&masked_white(group)).expect("estimate");
        assert_eq!(pct_of(&out, "unknownPct"), 100.0, "a group mask's coverage is unpriceable here");
        assert!(out["nonblackPct"].is_null());
    }

    #[test]
    fn mask_coverage_applies_once_to_the_composited_run() {
        // The renderer composites the masked run into one layer and
        // masks that result once: two overlapping opaque white
        // children under a 50% alpha mask render at 50% white over
        // black (~127), not 75% from scaling each child in turn.
        let mask = json!({
            "id": 10, "name": "mask", "type": "RECTANGLE", "isMask": true,
            "opacity": 0.5, "fills": [solid("#000000")],
            "absoluteBounds": full(),
        });
        let mut frame = dial(mask.clone());
        frame["children"] = json!([mask.clone(), layer(11, "w1", solid("#FFFFFF"), full()), layer(12, "w2", solid("#FFFFFF"), full()),]);
        let out = estimate(&frame).expect("estimate");
        assert!(pct_of(&out, "nonblackPct") > 99.0, "the composited white layer shows at half coverage");
        assert_eq!(pct_of(&out, "brightPct"), 0.0, "~127 grey is below the bright box");
        let apl = pct_of(&out, "aplLinearPct");
        assert!((15.0..=30.0).contains(&apl), "APL of one 50% application ~21, got {apl}");

        // An opaque black child over white, masked at 50% over black:
        // the composited layer is black, so nothing shows — per-child
        // scaling would leave visible grey behind.
        frame["children"] = json!([mask, layer(11, "w", solid("#FFFFFF"), full()), layer(12, "b", solid("#000000"), full())]);
        let out = estimate(&frame).expect("estimate");
        assert_eq!(pct_of(&out, "nonblackPct"), 0.0, "the black top of the masked layer hides everything");
        assert_eq!(pct_of(&out, "aplLinearPct"), 0.0);
    }

    #[test]
    fn an_opaque_white_luminance_mask_keeps_full_coverage() {
        // Opaque white luminance is full coverage (the renderer's
        // 8-bit mask reads 255): opaque white content under it
        // replaces an unknown gradient frame instead of staying
        // unpriceable at coverage 0.9999999999999999.
        let mask = json!({
            "id": 10, "name": "mask", "type": "RECTANGLE", "isMask": true,
            "maskType": "luminance", "fills": [solid("#FFFFFF")],
            "absoluteBounds": full(),
        });
        let mut frame = masked_white(mask);
        frame["fills"] = json!([{"type": "gradientLinear"}]);
        let out = estimate(&frame).expect("estimate");
        assert_eq!(pct_of(&out, "unknownPct"), 0.0, "full coverage replaces the unknown frame");
        assert!(pct_of(&out, "nonblackPct") > 99.0);
        assert!(pct_of(&out, "brightPct") > 99.0);

        // At partial coverage the same stack stays unknown: a 50%
        // alpha mask over white content on a gradient cannot price
        // what the gradient contributes.
        let half = json!({
            "id": 10, "name": "mask", "type": "RECTANGLE", "isMask": true,
            "opacity": 0.5, "fills": [solid("#000000")],
            "absoluteBounds": full(),
        });
        let mut frame = masked_white(half);
        frame["fills"] = json!([{"type": "gradientLinear"}]);
        let out = estimate(&frame).expect("estimate");
        assert_eq!(pct_of(&out, "unknownPct"), 100.0, "partial coverage cannot replace the gradient");
        assert!(out["nonblackPct"].is_null());
    }

    #[test]
    fn partial_luminance_coverage_uses_the_premultiplied_byte() {
        // The renderer stores the mask as an 8-bit premultiplied
        // pixel first: a white luminance mask at 99.7% fill opacity
        // stores 254 (not 255), so its coverage is partial and
        // opaque white content cannot replace a gradient frame.
        let near_white = json!({
            "id": 10, "name": "mask", "type": "RECTANGLE", "isMask": true,
            "maskType": "luminance", "fills": [{"type": "solid", "color": "#FFFFFF", "opacity": 0.997}],
            "absoluteBounds": full(),
        });
        let mut frame = masked_white(near_white);
        frame["fills"] = json!([{"type": "gradientLinear"}]);
        let out = estimate(&frame).expect("estimate");
        assert_eq!(pct_of(&out, "unknownPct"), 100.0, "254/255 coverage cannot replace the gradient");
        assert!(out["nonblackPct"].is_null());

        // At 66% fill opacity the stored byte is 168: white content
        // renders at grey 168 over black, just below the bright box
        // (169 would classify the whole dial bright).
        let dim = json!({
            "id": 10, "name": "mask", "type": "RECTANGLE", "isMask": true,
            "maskType": "luminance", "fills": [{"type": "solid", "color": "#FFFFFF", "opacity": 0.66}],
            "absoluteBounds": full(),
        });
        let out = estimate(&masked_white(dim)).expect("estimate");
        assert!(pct_of(&out, "nonblackPct") > 99.0, "grey 168 is nonblack");
        assert_eq!(pct_of(&out, "brightPct"), 0.0, "grey 168 is not above the bright threshold");
    }

    #[test]
    fn line_strokes_count_as_unknown_in_their_band() {
        // Ordinary lines have a zero local dimension (the host
        // creates them that way, and world bounds exclude the
        // stroke): a horizontal white line's stroke band is unknown
        // over the black frame, wider for a heavier weight.
        let line = |bb: Value, weight: f64| {
            json!({
                "id": 10, "name": "line", "type": "LINE", "fills": [],
                "strokes": [solid("#FFFFFF")], "strokeWeight": weight,
                "absoluteBounds": bb,
            })
        };
        let horizontal = estimate(&dial(line(json!({"x": 0, "y": 233, "width": 466, "height": 0}), 6.0))).expect("estimate");
        let unknown = pct_of(&horizontal, "unknownPct");
        assert!(unknown > 0.0 && unknown < 10.0, "the 6px line's band is a thin unknown strip, got {unknown}");
        assert_eq!(pct_of(&horizontal, "nonblackPct"), 0.0, "the known dial stays black");

        let heavy = estimate(&dial(line(json!({"x": 0, "y": 233, "width": 466, "height": 0}), 40.0))).expect("estimate");
        assert!(pct_of(&heavy, "unknownPct") > unknown, "a heavier line bands wider");

        let vertical = estimate(&dial(line(json!({"x": 233, "y": 0, "width": 0, "height": 466}), 6.0))).expect("estimate");
        let unknown = pct_of(&vertical, "unknownPct");
        assert!(unknown > 0.0 && unknown < 10.0, "a vertical line bands too, got {unknown}");

        // A zero-height solid fill paints no area at all.
        let flat = layer(10, "flat", solid("#FFFFFF"), json!({"x": 0, "y": 233, "width": 466, "height": 0}));
        let out = estimate(&dial(flat)).expect("estimate");
        assert_eq!(pct_of(&out, "nonblackPct"), 0.0, "a degenerate solid fill shows nothing");
    }

    #[test]
    fn a_zero_width_mask_still_masks_its_run() {
        // A vertical line mask (zero width) must not be dropped:
        // following layers stay masked (unknown inside the line's
        // stroke band, hidden elsewhere) instead of painting freely.
        let mask = json!({
            "id": 10, "name": "mask", "type": "LINE", "isMask": true, "fills": [],
            "strokes": [solid("#FFFFFF")], "strokeWeight": 20,
            "absoluteBounds": {"x": 233, "y": 0, "width": 0, "height": 466},
        });
        let mut frame = dial(mask.clone());
        frame["children"] = json!([mask, layer(11, "w", solid("#FFFFFF"), full())]);
        let out = estimate(&frame).expect("estimate");
        assert_eq!(pct_of(&out, "nonblackPct"), 0.0, "the masked white layer never shows unrestricted");
        let unknown = pct_of(&out, "unknownPct");
        assert!(unknown > 0.0 && unknown < 15.0, "unknown only inside the mask's stroke band, got {unknown}");
    }

    #[test]
    fn a_degenerate_solid_mask_reveals_nothing() {
        // A solid zero-width mask has no fill area, so its coverage
        // is 0 everywhere — including the samples that land exactly
        // on the collapsed axis (the inclusive shape test would
        // otherwise reveal a 233-sample white column).
        let mask = |bb: Value, kind: &str| {
            json!({
                "id": 10, "name": "mask", "type": "RECTANGLE", "isMask": true,
                "maskType": kind, "fills": [solid("#000000")],
                "absoluteBounds": bb,
            })
        };
        for m in [
            mask(json!({"x": 233, "y": 0, "width": 0, "height": 466}), "alpha"),
            mask(json!({"x": 0, "y": 233, "width": 466, "height": 0}), "alpha"),
            mask(json!({"x": 233, "y": 0, "width": 0, "height": 466}), "vector"),
        ] {
            let kind = m["maskType"].as_str().expect("maskType");
            let mut frame = dial(m.clone());
            frame["children"] = json!([m, layer(11, "w", solid("#FFFFFF"), full())]);
            let out = estimate(&frame).expect("estimate");
            assert_eq!(pct_of(&out, "nonblackPct"), 0.0, "a degenerate {kind} mask reveals nothing");
            assert_eq!(pct_of(&out, "unknownPct"), 0.0, "and that is known, not unknown");
        }
    }
}
