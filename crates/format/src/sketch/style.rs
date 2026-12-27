//! Sketch styles → REST paints, strokes, effects, opacity and blend modes.
//!
//! A layer's `style` lists `fills` and `borders` (each a colour, gradient or, for fills, an image
//! pattern, with its own `contextSettings` opacity and blend mode), `borderOptions` (dashes, caps,
//! joins), `shadows`, `innerShadows`, one `blur` and the layer's own `contextSettings`. Every
//! border has its own thickness and position; FigCraft strokes share one, so the layer takes the
//! first enabled border's and borders of other widths or positions are drawn by stroked copies.

use serde_json::{Map as JsonMap, Value, json};

use super::path::parse_point;
use super::tree::{Cx, color};

/// Most paints or effects read from one list.
const MAX_LIST: usize = 64;
/// The largest blur a shadow is drawn with, whatever the file says.
const MAX_SHADOW_BLUR: f64 = 100.0;
/// Where [`apply`] leaves the borders a layer's own strokes can't carry (other widths or
/// positions): a list of `{strokes, strokeWeight, strokeAlign, individualStrokeWeights}`, bottom to
/// top. Not REST: `tree::border_copies` turns it into stroked copies of the layer.
pub(crate) const MORE_BORDERS: &str = "sketchMoreBorders";

/// Write the paints, strokes, effects, opacity and blend mode of `style` into `node`, a layer of
/// `w`×`h`. Lists the style doesn't have are left as they are.
pub(crate) fn apply(cx: &mut Cx, style: &Value, w: f64, h: f64, node: &mut JsonMap<String, Value>) {
    let fills = fills(cx, style, w, h);
    // A text without a fill that is on keeps its own colour.
    let on = || fills.iter().any(|f| f.get("visible").and_then(Value::as_bool) != Some(false));
    if !fills.is_empty() && (node.get("type").and_then(Value::as_str) != Some("TEXT") || on()) {
        node.insert("fills".into(), Value::Array(fills));
    }
    borders(cx, style, w, h, node);
    let effects = effects(cx, style, w, h);
    if !effects.is_empty() {
        node.insert("effects".into(), Value::Array(effects));
    }
    if let Some(ctx) = style.get("contextSettings") {
        if let Some(o) = num(ctx, "opacity") {
            node.insert("opacity".into(), json!(o.clamp(0.0, 1.0)));
        }
        if let Some(b) = ctx.get("blendMode").and_then(Value::as_i64).filter(|b| *b != 0).and_then(blend) {
            node.insert("blendMode".into(), json!(b));
        }
    }
}

/// A style's fills as REST paints.
pub(crate) fn fills(cx: &mut Cx, style: &Value, w: f64, h: f64) -> Vec<Value> {
    let glass = has_glass(style);
    let painted = |f: &&Value| match f.get("layeringType").and_then(Value::as_i64) {
        // A tint colours the layers inside; it isn't a paint of the layer.
        Some(1) => false,
        // Kept in the file, but not drawn on a layer without glass.
        Some(2 | 3) => glass,
        _ => true,
    };
    list(style, "fills").iter().filter(painted).filter_map(|f| paint(cx, f, w, h)).collect()
}

/// Whether a style's layer is glass: an enabled blur of `type` 4.
fn has_glass(style: &Value) -> bool {
    let many = style.get("blurs").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default().iter().take(MAX_LIST);
    style
        .get("blur")
        .into_iter()
        .chain(many)
        .any(|b| b.get("isEnabled").and_then(Value::as_bool) == Some(true) && b.get("type").and_then(Value::as_i64) == Some(4))
}

/// A style's borders as REST paints.
pub(crate) fn border_paints(cx: &mut Cx, style: &Value, w: f64, h: f64) -> Vec<Value> {
    list(style, "borders").iter().filter_map(|b| paint(cx, b, w, h)).collect()
}

/// Remove what [`apply`] writes, so another style can take its place.
pub(crate) fn clear(node: &mut JsonMap<String, Value>) {
    for key in [
        "fills",
        "strokes",
        "strokeWeight",
        "strokeAlign",
        "individualStrokeWeights",
        MORE_BORDERS,
        "strokeDashes",
        "strokeCap",
        "strokeCapStart",
        "strokeCapEnd",
        "strokeJoin",
        "effects",
        "opacity",
        "blendMode",
    ] {
        node.remove(key);
    }
}

/// One fill or border as a REST paint; `None` for kinds FigCraft doesn't have (with a warning).
fn paint(cx: &mut Cx, f: &Value, w: f64, h: f64) -> Option<Value> {
    let mut p = match f.get("fillType").and_then(Value::as_i64).unwrap_or(0) {
        0 => json!({"type": "SOLID", "color": f.get("color").and_then(color).unwrap_or_else(|| json!({"r": 0.0, "g": 0.0, "b": 0.0, "a": 1.0}))}),
        1 => {
            let (g, resampled) = gradient(f.get("gradient")?, w, h)?;
            if resampled {
                cx.warn("gradients mixed in OKLab or OKLCH became sRGB gradients with stops along the same colours");
            }
            g
        }
        4 => {
            let Some(r) = f.get("image").and_then(|i| i.get("_ref")).and_then(Value::as_str) else {
                cx.warn("image fills stored inside the JSON were skipped");
                return None;
            };
            let mut p = json!({"type": "IMAGE", "imageRef": r});
            match f.get("patternFillType").and_then(Value::as_i64).unwrap_or(1) {
                0 => {
                    p["scaleMode"] = json!("TILE");
                    p["scalingFactor"] = json!(num(f, "patternTileScale").filter(|s| *s > 0.0).unwrap_or(1.0));
                }
                2 => {
                    p["scaleMode"] = json!("STRETCH");
                    p["imageTransform"] = json!([[1, 0, 0], [0, 1, 0]]);
                }
                3 => p["scaleMode"] = json!("FIT"),
                _ => p["scaleMode"] = json!("FILL"),
            }
            p
        }
        5 => {
            cx.warn("noise fills were skipped");
            return None;
        }
        other => {
            cx.warn(format!("fills of type {other} were skipped"));
            return None;
        }
    };
    p["visible"] = json!(f.get("isEnabled").and_then(Value::as_bool).unwrap_or(true));
    // A colour variable binds a plain colour (a gradient's or image's `color` is unused).
    if f.get("fillType").and_then(Value::as_i64).unwrap_or(0) == 0
        && let Some(var) = swatch(cx, f.get("color"))
    {
        p["boundVariables"] = var;
    }
    if let Some(ctx) = f.get("contextSettings") {
        if let Some(o) = num(ctx, "opacity") {
            p["opacity"] = json!(o.clamp(0.0, 1.0));
        }
        if let Some(b) = ctx.get("blendMode").and_then(Value::as_i64).and_then(blend) {
            p["blendMode"] = json!(b);
        }
    }
    Some(p)
}

/// A gradient fill: `from` and `to` in 0–1 of the layer; a radial gradient's `elipseLength` is its
/// width across the main axis as a share of the main axis, measured in pixels.
/// Also whether its stops were resampled from OKLab or OKLCH.
fn gradient(g: &Value, w: f64, h: f64) -> Option<(Value, bool)> {
    let point = |k: &str| g.get(k).and_then(Value::as_str).and_then(parse_point);
    let (from, to) = (point("from").unwrap_or((0.5, 0.0)), point("to").unwrap_or((0.5, 1.0)));
    let stops: Vec<Value> = list(g, "stops")
        .iter()
        .filter_map(|s| Some(json!({"position": num(s, "position")?.clamp(0.0, 1.0), "color": s.get("color").and_then(color)?})))
        .collect();
    // `colorInterpolation` 1 mixes in OKLab, 2 in OKLCH (the shorter way round the hue); FigCraft
    // mixes in sRGB, so stops in between carry the curve.
    let (stops, resampled) = match g.get("colorInterpolation").and_then(Value::as_i64) {
        Some(mode @ (1 | 2)) => (oklab::resample(&stops, mode == 2), true),
        _ => (stops, false),
    };
    let (ty, handles) = match g.get("gradientType").and_then(Value::as_i64).unwrap_or(0) {
        1 => {
            let e = num(g, "elipseLength").filter(|e| *e > 0.0).unwrap_or(1.0);
            let (dx, dy) = ((to.0 - from.0) * w, (to.1 - from.1) * h);
            let across = if w > 0.0 && h > 0.0 { (from.0 - dy * e / w, from.1 + dx * e / h) } else { from };
            ("GRADIENT_RADIAL", json!([pt(from), pt(to), pt(across)]))
        }
        // Sketch starts on the right and turns clockwise; from/to don't change it.
        2 => ("GRADIENT_ANGULAR", json!([pt((0.5, 0.5)), pt((1.0, 0.5)), pt((0.5, 1.0))])),
        // Square to the line in pixels, as Sketch draws it (FigCraft's default is square in 0–1).
        _ => {
            let (dx, dy) = ((to.0 - from.0) * w, (to.1 - from.1) * h);
            let across = if w > 0.0 && h > 0.0 { (from.0 - dy / w, from.1 + dx / h) } else { (from.0 - (to.1 - from.1), from.1 + (to.0 - from.0)) };
            ("GRADIENT_LINEAR", json!([pt(from), pt(to), pt(across)]))
        }
    };
    Some((json!({"type": ty, "gradientHandlePositions": handles, "gradientStops": stops}), resampled))
}

fn pt((x, y): (f64, f64)) -> Value {
    json!({"x": x, "y": y})
}

/// Borders → stroke paints. The layer takes the first enabled border's thickness and position, with
/// the enabled borders right after it that share them (and the disabled ones); each later run of
/// borders of one thickness and position goes under [`MORE_BORDERS`], drawn above the layer by a
/// stroked copy of it (see `tree::border_copies`).
fn borders(cx: &mut Cx, style: &Value, w: f64, h: f64, node: &mut JsonMap<String, Value>) {
    let list = list(style, "borders");
    let enabled = |b: &Value| b.get("isEnabled").and_then(Value::as_bool).unwrap_or(true);
    let shape = |b: &Value| (num(b, "thickness").unwrap_or(1.0), b.get("position").and_then(Value::as_i64).unwrap_or(0));
    let same = |a: &Value, b: &Value| shape(a) == shape(b) && a.get("sides") == b.get("sides");
    let mut strokes = Vec::new();
    let mut first: Option<&Value> = None;
    // Later runs: (their first border, their paints), bottom to top.
    let mut more: Vec<(&Value, Vec<Value>)> = Vec::new();
    for b in list {
        let Some(p) = paint(cx, b, w, h) else { continue };
        match first {
            _ if !enabled(b) => strokes.push(p),
            None => {
                first = Some(b);
                strokes.push(p);
            }
            Some(f) if more.is_empty() && same(f, b) => strokes.push(p),
            Some(_) => match more.last_mut() {
                Some((m, paints)) if same(m, b) => paints.push(p),
                _ => more.push((b, vec![p])),
            },
        }
    }
    if strokes.is_empty() {
        return;
    }
    if let Some(b) = first.or_else(|| list.iter().find(|b| enabled(b))).or(list.first()) {
        stroke_shape(b, node);
    }
    node.insert("strokes".into(), Value::Array(strokes));
    node.remove(MORE_BORDERS);
    if !more.is_empty() {
        cx.warn("layers with several borders of different widths or positions keep the first ones as their strokes; the others are drawn by stroked copies above them, named after the layer with (border)");
        let runs: Vec<Value> = more
            .into_iter()
            .map(|(b, paints)| {
                let mut m = JsonMap::new();
                stroke_shape(b, &mut m);
                m.insert("strokes".into(), Value::Array(paints));
                Value::Object(m)
            })
            .collect();
        node.insert(MORE_BORDERS.into(), Value::Array(runs));
    }
    if let Some(o) = style.get("borderOptions") {
        let dashes: Vec<f64> = o
            .get("dashPattern")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .filter_map(Value::as_f64)
            .filter(|d| d.is_finite() && *d >= 0.0)
            .take(MAX_LIST)
            .collect();
        if !dashes.is_empty() {
            node.insert("strokeDashes".into(), json!(dashes));
        }
        node.insert(
            "strokeCap".into(),
            json!(match o.get("lineCapStyle").and_then(Value::as_i64) {
                Some(1) => "ROUND",
                Some(2) => "SQUARE",
                _ => "NONE",
            }),
        );
        node.insert(
            "strokeJoin".into(),
            json!(match o.get("lineJoinStyle").and_then(Value::as_i64) {
                Some(1) => "ROUND",
                Some(2) => "BEVEL",
                _ => "MITER",
            }),
        );
    }
    for (key, field) in [("startMarkerType", "strokeCapStart"), ("endMarkerType", "strokeCapEnd")] {
        let cap = match style.get(key).and_then(Value::as_i64).unwrap_or(0) {
            0 => continue,
            1 => "LINE_ARROW",
            2 => "TRIANGLE_ARROW",
            5 => "CIRCLE_FILLED",
            _ => {
                cx.warn("line ends other than arrows and filled circles were drawn without an end");
                continue;
            }
        };
        node.insert(field.into(), json!(cap));
    }
}

/// Border `b`'s thickness and position as REST stroke weight and alignment, and its per-side
/// thickness (Sketch 2025+: a side is as thick as the border less its inset).
fn stroke_shape(b: &Value, node: &mut JsonMap<String, Value>) {
    let t = num(b, "thickness").unwrap_or(1.0).clamp(0.0, 1e6);
    node.insert("strokeWeight".into(), json!(t));
    node.insert(
        "strokeAlign".into(),
        json!(match b.get("position").and_then(Value::as_i64).unwrap_or(0) {
            1 => "INSIDE",
            2 => "OUTSIDE",
            _ => "CENTER",
        }),
    );
    if let Some(sides) = b.get("sides").filter(|_| b.get("isEnabled").and_then(Value::as_bool) != Some(false)) {
        let side = |k: &str| (t - num(sides, k).unwrap_or(0.0)).clamp(0.0, 1e6);
        node.insert(
            "individualStrokeWeights".into(),
            json!({"top": side("topInset"), "right": side("rightInset"), "bottom": side("bottomInset"), "left": side("leftInset")}),
        );
    }
}

/// Shadows, inner shadows and the blur of a `w`×`h` layer as REST effects.
pub(crate) fn effects(cx: &mut Cx, style: &Value, w: f64, h: f64) -> Vec<Value> {
    let mut out = Vec::new();
    for (key, ty) in [("shadows", "DROP_SHADOW"), ("innerShadows", "INNER_SHADOW")] {
        for s in list(style, key) {
            // Sketch 2025 and newer keep inner shadows in the one list, marked.
            let ty = if s.get("isInnerShadow").and_then(Value::as_bool) == Some(true) { "INNER_SHADOW" } else { ty };
            let mut c = s.get("color").and_then(color).unwrap_or_else(|| json!({"r": 0.0, "g": 0.0, "b": 0.0, "a": 0.5}));
            let o = s.get("contextSettings").and_then(|c| num(c, "opacity")).unwrap_or(1.0).clamp(0.0, 1.0);
            c["a"] = json!(c["a"].as_f64().unwrap_or(1.0) * o);
            let blend = s.get("contextSettings").and_then(|c| c.get("blendMode")).and_then(Value::as_i64).and_then(blend);
            out.push(json!({
                "type": ty,
                "blendMode": blend,
                "visible": s.get("isEnabled").and_then(Value::as_bool).unwrap_or(true),
                "radius": num(s, "blurRadius").unwrap_or(0.0).clamp(0.0, MAX_SHADOW_BLUR),
                "spread": num(s, "spread").unwrap_or(0.0),
                "offset": {"x": num(s, "offsetX").unwrap_or(0.0), "y": num(s, "offsetY").unwrap_or(0.0)},
                "color": c,
            }));
        }
    }
    // One `blur` (older files) or a list of `blurs` (Sketch 2025 and newer).
    let one = style.get("blur").into_iter();
    let many = style.get("blurs").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default().iter().take(MAX_LIST);
    for b in one.chain(many).filter(|b| b.get("isEnabled").and_then(Value::as_bool) == Some(true)) {
        let radius = num(b, "radius").unwrap_or(0.0).clamp(0.0, 1e6);
        // Sketch's blur radius is the blur's standard deviation (Gaussian, background and motion
        // blurs alike); FigCraft's is twice it.
        let deviation = radius * 2.0;
        match b.get("type").and_then(Value::as_i64).unwrap_or(0) {
            0 => out.push(json!({"type": "LAYER_BLUR", "visible": true, "radius": deviation})),
            3 => out.push(background_blur(b, deviation)),
            4 => out.push(glass(b, deviation, w, h)),
            kind => {
                // A motion blur softens an edge across it as much as a Gaussian one of the same
                // radius; a zoom blur about as much as a plain blur of half its radius.
                cx.warn("motion and zoom blurs were drawn as plain blurs");
                out.push(json!({"type": "LAYER_BLUR", "visible": true, "radius": if kind == 1 { deviation } else { radius / 2.0 }}));
            }
        }
    }
    out.truncate(MAX_LIST);
    out
}

/// How soft the edge of a glass of `depth` 1 is, in pixels, on a layer whose shorter side is
/// [`GLASS_FULL`] or more; on a smaller one as much less.
const GLASS_SOFT: f64 = 10.0;

/// The shorter side of the smallest layer whose glass is as soft as on any larger one.
const GLASS_FULL: f64 = 80.0;

/// A glass on a `w`×`h` layer. It frosts as Sketch's blurs do (`frost`), splits colours only by
/// its chromatic aberration and has a light rim only where the file
/// turns its lighting on (kits draw theirs with shadows).
///
/// Its lens pulls the backdrop towards the layer's centre ([`figcraft_doc::Glass::pull`]), measured
/// on synthetic files with a position-coded backdrop, of several sizes, depths and distortions.
fn glass(b: &Value, frost: f64, w: f64, h: f64) -> Value {
    let share = |k: &str, neutral: f64| num(b, k).unwrap_or(neutral).clamp(0.0, 1.0);
    json!({
        "type": "GLASS",
        "visible": true,
        "radius": frost,
        "lightIntensity": glass_light(b),
        "dispersion": share("chromaticAberrationMultiplier", 0.0),
        "refraction": share("distortion", 0.5),
        "depth": share("depth", 0.5).max(0.1) * GLASS_SOFT * (w.min(h) / GLASS_FULL).clamp(0.0, 1.0),
        "pull": true,
        "saturation": num(b, "saturation").unwrap_or(1.0),
        "brightness": (num(b, "brightness").unwrap_or(1.0) - 1.0) / 2.0,
    })
}

/// How bright the light rim of glass `b` is: FigCraft's usual one where the file turns the lighting on
/// (`skipLightingEffects` is there and false), else none.
fn glass_light(b: &Value) -> f64 {
    if b.get("skipLightingEffects").and_then(Value::as_bool) == Some(false) { figcraft_doc::Glass::default().light_intensity } else { 0.0 }
}

/// A background blur; a progressive one (`isProgressive`) ramps along its gradient, whose stops'
/// opacity scales the radius at each end.
fn background_blur(b: &Value, radius: f64) -> Value {
    let g = b.get("gradient").filter(|_| b.get("isProgressive").and_then(Value::as_bool) == Some(true));
    let saturation = num(b, "saturation").unwrap_or(1.0);
    let Some(g) = g else { return json!({"type": "BACKGROUND_BLUR", "visible": true, "radius": radius, "saturation": saturation}) };
    let stops = g.get("stops").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    let at = |s: Option<&Value>| s.and_then(|s| s.get("color")).and_then(|c| num(c, "alpha")).unwrap_or(1.0).clamp(0.0, 1.0) * radius;
    let end = |k: &str, d: (f64, f64)| {
        let (x, y) = g.get(k).and_then(Value::as_str).and_then(super::path::parse_point).unwrap_or(d);
        json!({"x": x.clamp(-1e3, 1e3), "y": y.clamp(-1e3, 1e3)})
    };
    json!({
        "type": "BACKGROUND_BLUR",
        "visible": true,
        "blurType": "PROGRESSIVE",
        "startRadius": at(stops.first()),
        "radius": at(stops.last()),
        "startOffset": end("from", (0.5, 0.0)),
        "endOffset": end("to", (0.5, 1.0)),
        "saturation": saturation,
    })
}

/// A bitmap's colour adjustments (`colorControls`: saturation and contrast 0–2 with 1 neutral,
/// brightness −1–1, hue in radians) as REST image filters; hue has no filter (a note).
pub(crate) fn color_controls(cx: &mut Cx, style: Option<&Value>) -> Option<Value> {
    let c = style?.get("colorControls").filter(|c| c.get("isEnabled").and_then(Value::as_bool) == Some(true))?;
    let get = |k: &str, neutral: f64| num(c, k).unwrap_or(neutral);
    if get("hue", 0.0).abs() > 1e-6 {
        cx.warn("hue changes of bitmaps were skipped");
    }
    // Sketch scales about mid-grey by the contrast and then adds the brightness,
    // (v - 0.5)·C + 0.5 + b; FigCraft multiplies by the exposure E first, (v·E - 0.5)·c + 0.5.
    // The two agree for c = C - 2b and E = C / c within FigCraft's ranges (c in 0..=2, E in
    // 1/4..=4); past them the slope C stays exact and the offset gives.
    let (b, contrast) = (get("brightness", 0.0).clamp(-1.0, 1.0), get("contrast", 1.0).clamp(0.0, 2.0));
    let c = (contrast - 2.0 * b).clamp(1e-6, 2.0);
    let e = (contrast / c).clamp(0.25, 4.0);
    let c = (contrast / e).clamp(0.0, 2.0);
    Some(json!({
        "saturation": (get("saturation", 1.0) - 1.0).clamp(-1.0, 1.0),
        "contrast": (c - 1.0).clamp(-1.0, 1.0),
        "exposure": (e.log2() / 2.0).clamp(-1.0, 1.0),
    }))
}

/// The variable binding of a colour that names a swatch the file has (`{color: alias}`).
pub(crate) fn swatch(cx: &Cx, c: Option<&Value>) -> Option<Value> {
    let id = c?.get("swatchID").and_then(Value::as_str).filter(|id| cx.shared.has_swatch(id))?;
    Some(json!({"color": {"type": "VARIABLE_ALIAS", "id": id}}))
}

/// The tint a style gives the layers inside: its first enabled plain fill with `layeringType` 1
/// (Sketch 2025 and newer), or with no `layeringType` when `legacy` (older files: a group's or
/// instance's fill was its tint). Sketch draws a tint as the colour of everything inside.
pub(crate) fn tint_of(style: Option<&Value>, legacy: bool) -> Option<Value> {
    let fills = style?.get("fills")?.as_array()?;
    let f = fills.iter().filter(|f| f.get("isEnabled").and_then(Value::as_bool) != Some(false)).find(|f| {
        match f.get("layeringType").and_then(Value::as_i64) {
            Some(t) => t == 1,
            None => legacy,
        }
    })?;
    (f.get("fillType").and_then(Value::as_i64).unwrap_or(0) == 0).then(|| f.get("color").filter(|c| c.is_object()).cloned()).flatten()
}

/// Recolour `layers` (Sketch JSON) with tint `color`: every enabled fill and border takes it,
/// text takes it, nested instances take it as their own tint. Opacity stays as it was.
pub(crate) fn tint_layers(layers: &mut [Value], color: &Value, depth: usize) {
    if depth > 64 {
        return;
    }
    for l in layers {
        if let Some(st) = l.get_mut("style").and_then(Value::as_object_mut) {
            for key in ["fills", "borders"] {
                for p in st.get_mut(key).and_then(Value::as_array_mut).into_iter().flatten() {
                    if let Some(m) = p.as_object_mut()
                        && m.get("isEnabled").and_then(Value::as_bool) != Some(false)
                        && !matches!(m.get("fillType").and_then(Value::as_i64), Some(4))
                    {
                        let c = tinted(m.get("color"), color);
                        m.insert("fillType".into(), json!(0));
                        m.insert("color".into(), c);
                    }
                }
            }
            if let Some(enc) = st.get_mut("textStyle").and_then(|t| t.get_mut("encodedAttributes")).and_then(Value::as_object_mut) {
                let c = tinted(enc.get("MSAttributedStringColorAttribute"), color);
                enc.insert("MSAttributedStringColorAttribute".into(), c);
            }
        }
        if let Some(runs) = l.get_mut("attributedString").and_then(|a| a.get_mut("attributes")).and_then(Value::as_array_mut) {
            for r in runs.iter_mut().filter_map(|r| r.get_mut("attributes")).filter_map(Value::as_object_mut) {
                let c = tinted(r.get("MSAttributedStringColorAttribute"), color);
                r.insert("MSAttributedStringColorAttribute".into(), c);
            }
        }
        if l.get("_class").and_then(Value::as_str) == Some("symbolInstance") {
            set_tint(l, color);
        }
        if let Some(kids) = l.get_mut("layers").and_then(Value::as_array_mut) {
            tint_layers(kids, color, depth + 1);
        }
    }
}

/// Colour `old` (Sketch JSON) tinted with `tint`: the tint's colour, with both opacities.
fn tinted(old: Option<&Value>, tint: &Value) -> Value {
    let alpha = |c: Option<&Value>| c.and_then(|c| num(c, "alpha")).unwrap_or(1.0).clamp(0.0, 1.0);
    let mut c = tint.clone();
    if let Some(m) = c.as_object_mut() {
        m.insert("alpha".into(), json!(alpha(Some(tint)) * alpha(old)));
    }
    c
}

/// Give layer `l` (Sketch JSON) tint `color`: as its one fill.
pub(crate) fn set_tint(l: &mut Value, color: &Value) {
    let fill = json!({"_class": "fill", "isEnabled": true, "fillType": 0, "color": color});
    if let Some(m) = l.as_object_mut() {
        let st = m.entry("style").or_insert_with(|| json!({"_class": "style"}));
        if let Some(st) = st.as_object_mut() {
            st.insert("fills".into(), json!([fill]));
        }
    }
}

/// Sketch's blend modes (0 normal … 17 plus lighter) by REST name.
fn blend(mode: i64) -> Option<&'static str> {
    const MODES: [&str; 18] = [
        "NORMAL",
        "DARKEN",
        "MULTIPLY",
        "COLOR_BURN",
        "LIGHTEN",
        "SCREEN",
        "COLOR_DODGE",
        "OVERLAY",
        "SOFT_LIGHT",
        "HARD_LIGHT",
        "DIFFERENCE",
        "EXCLUSION",
        "HUE",
        "SATURATION",
        "COLOR",
        "LUMINOSITY",
        "LINEAR_BURN",
        "LINEAR_DODGE",
    ];
    MODES.get(usize::try_from(mode).ok()?).copied()
}

fn list<'v>(v: &'v Value, key: &str) -> &'v [Value] {
    let l = v.get(key).and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    l.get(..MAX_LIST).unwrap_or(l)
}

fn num(v: &Value, key: &str) -> Option<f64> {
    v.get(key).and_then(Value::as_f64).filter(|x| x.is_finite())
}

/// Gradient stops mixed in OKLab or OKLCH, as sRGB stops close enough to follow the curve.
mod oklab {
    use serde_json::{Value, json};

    /// Stops added between each pair.
    const STEPS: usize = 16;
    /// Most stops given back.
    const MAX_STOPS: usize = 1024;

    type Lab = [f64; 3];

    fn lin(v: f64) -> f64 {
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    }

    fn enc(v: f64) -> f64 {
        let v = v.max(0.0);
        if v <= 0.003_130_8 { 12.92 * v } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
    }

    fn to_lab([r, g, b]: [f64; 3]) -> Lab {
        let (r, g, b) = (lin(r), lin(g), lin(b));
        let l = (0.412_221_470_8 * r + 0.536_332_536_3 * g + 0.051_445_992_9 * b).cbrt();
        let m = (0.211_903_498_2 * r + 0.680_699_545_1 * g + 0.107_396_956_6 * b).cbrt();
        let s = (0.088_302_461_9 * r + 0.281_718_837_6 * g + 0.629_978_700_5 * b).cbrt();
        [
            0.210_454_255_3 * l + 0.793_617_785_0 * m - 0.004_072_046_8 * s,
            1.977_998_495_1 * l - 2.428_592_205_0 * m + 0.450_593_709_9 * s,
            0.025_904_037_1 * l + 0.782_771_766_2 * m - 0.808_675_766_0 * s,
        ]
    }

    fn from_lab([l, a, b]: Lab) -> [f64; 3] {
        let l_ = (l + 0.396_337_777_4 * a + 0.215_803_757_3 * b).powi(3);
        let m_ = (l - 0.105_561_345_8 * a - 0.063_854_172_8 * b).powi(3);
        let s_ = (l - 0.089_484_177_5 * a - 1.291_485_548_0 * b).powi(3);
        [
            enc(4.076_741_662_1 * l_ - 3.307_711_591_3 * m_ + 0.230_969_929_2 * s_),
            enc(-1.268_438_004_6 * l_ + 2.609_757_401_1 * m_ - 0.341_319_396_5 * s_),
            enc(-0.004_196_086_3 * l_ - 0.703_418_614_7 * m_ + 1.707_614_701_0 * s_),
        ]
        .map(|v| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 })
    }

    /// The colour `t` of the way from `a` to `b`; in OKLCH the hue turns the shorter way (a grey
    /// end takes the other's hue).
    fn mix(a: Lab, b: Lab, t: f64, lch: bool) -> Lab {
        let lerp = |x: f64, y: f64| x + (y - x) * t;
        if !lch {
            return [lerp(a[0], b[0]), lerp(a[1], b[1]), lerp(a[2], b[2])];
        }
        let (ca, cb) = (a[1].hypot(a[2]), b[1].hypot(b[2]));
        let (mut ha, mut hb) = (a[2].atan2(a[1]), b[2].atan2(b[1]));
        if ca < 1e-4 {
            ha = hb;
        }
        if cb < 1e-4 {
            hb = ha;
        }
        let mut dh = hb - ha;
        if dh > std::f64::consts::PI {
            dh -= std::f64::consts::TAU;
        } else if dh < -std::f64::consts::PI {
            dh += std::f64::consts::TAU;
        }
        let (c, h) = (lerp(ca, cb), ha + dh * t);
        [lerp(a[0], b[0]), c * h.cos(), c * h.sin()]
    }

    fn rgba(stop: &Value) -> Option<(f64, [f64; 3], f64)> {
        let c = stop.get("color")?;
        let n = |k: &str| c.get(k).and_then(Value::as_f64).filter(|v| v.is_finite());
        Some((stop.get("position").and_then(Value::as_f64)?, [n("r")?, n("g")?, n("b")?], n("a").unwrap_or(1.0)))
    }

    pub(super) fn resample(stops: &[Value], lch: bool) -> Vec<Value> {
        let mut parsed: Vec<(f64, [f64; 3], f64)> = stops.iter().filter_map(rgba).collect();
        if parsed.len() != stops.len() || parsed.len() < 2 || parsed.len() * STEPS > MAX_STOPS {
            return stops.to_vec();
        }
        parsed.sort_by(|a, b| a.0.total_cmp(&b.0));
        let stop = |pos: f64, [r, g, b]: [f64; 3], a: f64| json!({"position": pos, "color": {"r": r, "g": g, "b": b, "a": a}});
        let mut out = Vec::new();
        for pair in parsed.windows(2) {
            let [(p0, c0, a0), (p1, c1, a1)] = pair else { continue };
            let (l0, l1) = (to_lab(*c0), to_lab(*c1));
            for k in 0..STEPS {
                let t = k as f64 / STEPS as f64;
                out.push(stop(p0 + (p1 - p0) * t, from_lab(mix(l0, l1, t, lch)), a0 + (a1 - a0) * t));
            }
        }
        if let Some((p, c, a)) = parsed.last() {
            out.push(stop(*p, *c, *a));
        }
        out
    }
}
