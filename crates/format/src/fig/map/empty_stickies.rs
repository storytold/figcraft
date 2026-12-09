//! A whiteboard's sticky whose note is blank (empty, as one nobody has typed in yet, or only spaces
//! and line breaks) is a native sticky too. The shared mapper leaves out a generated text whose
//! characters are blank, so it keeps such a sticky's generated layers (its background and author);
//! this adapter lays them out as the mapper lays out a sticky with a note: the background's colour
//! on the frame, the note with its characters where the file put it, the author below, the frame
//! hugging its height down to the saved size.

use serde_json::{Value, json};

use super::{Kv, each_layer, generated_blank_body, layer_origin, origin, template_record, uncount};

/// The mapper's note on stickies it keeps as their generated layers.
const KEPT_AS_FRAMES: &str = "sticky layers import as frames with their text";

/// Turn every sticky of `msg` with a complete record and a blank note into a native sticky in
/// `json`, taking it off the count of stickies kept as frames in `warnings`.
pub(super) fn native_empty_stickies(msg: &Kv, json: &mut Value, warnings: &mut Vec<String>) {
    let Some(changes) = msg.get("nodeChanges") else { return };
    let mut stickies = std::collections::HashMap::new();
    for node in changes.list() {
        if node.get("type").and_then(Kv::str) != Some("STICKY") {
            continue;
        }
        let Some(characters) = generated_blank_body(node) else { continue };
        // Text the outer record carries is what the mapper kept instead: that sticky stays as it is.
        if node.get("textData").and_then(|t| t.get("characters")).and_then(Kv::str).is_some_and(|s| !s.trim().is_empty()) {
            continue;
        }
        if let Some(id) = node.get("guid").and_then(origin) {
            stickies.insert(id, (node, characters));
        }
    }
    if stickies.is_empty() {
        return;
    }
    let mut native = 0;
    each_layer(json, &mut |layer| {
        let Some((node, characters)) = layer_origin(layer).and_then(|o| stickies.get(o)) else { return };
        if layer.get("board").is_none() && native_sticky(layer, node, characters) {
            native += 1;
        }
    });
    uncount(warnings, KEPT_AS_FRAMES, native);
}

/// A finite, non-negative number of a record's field.
fn num(v: Option<&Kv>) -> Option<f64> {
    v.and_then(Kv::f64).filter(|x| x.is_finite())
}

/// The note's place and size in its sticky: (x, y, width, height).
fn note_bounds(node: &Kv) -> Option<(f64, f64, f64, f64)> {
    let r = template_record(node, "derivedImmutableFrameData", 1)?;
    let (size, t) = (r.get("size")?, r.get("transform")?);
    let (w, h) = (num(size.get("x"))?, num(size.get("y"))?);
    Some((num(t.get("m02"))?, num(t.get("m12"))?, w.max(0.0), h.max(0.0)))
}

/// The solid paints of a record's `fillPaints`, as the REST JSON writes them.
pub(super) fn solid_fills(record: &Kv) -> Vec<Value> {
    let Some(paints) = record.get("fillPaints") else { return Vec::new() };
    paints
        .list()
        .iter()
        .filter(|p| p.get("type").and_then(Kv::str) == Some("SOLID"))
        .filter_map(|p| {
            let c = p.get("color")?;
            let channel = |k: &str| num(c.get(k)).map(|v| v.clamp(0.0, 1.0));
            Some(json!({
                "type": "SOLID",
                "color": {"r": channel("r")?, "g": channel("g")?, "b": channel("b")?, "a": channel("a").unwrap_or(1.0)},
                "opacity": num(p.get("opacity")).map_or(1.0, |o| o.clamp(0.0, 1.0)),
                "visible": !matches!(p.get("visible"), Some(Kv::Bool(false))),
            }))
        })
        .collect()
}

/// Make mapped sticky `layer` (its generated layers, from record `node`) a native sticky whose note
/// is `characters`. `false`: its layers aren't those of a sticky (a background, then at most its
/// author), and it stays.
fn native_sticky(layer: &mut Value, node: &Kv, characters: &str) -> bool {
    let Some(children) = layer.get("children").and_then(Value::as_array) else { return false };
    let Some(background) = children.first() else { return false };
    let plain = |v: &Value| v.as_array().is_none_or(Vec::is_empty);
    let fills = background.get("fills").and_then(Value::as_array).cloned().unwrap_or_default();
    if !matches!(background["type"].as_str(), Some("VECTOR" | "RECTANGLE"))
        || fills.is_empty()
        || fills.iter().any(|f| f["type"] != "SOLID")
        || !background.get("strokes").is_none_or(plain)
    {
        return false;
    }
    let author = match &children[1..] {
        [] => None,
        [a] if a["type"] == "TEXT" && a["id"].as_str().is_some_and(|id| id.ends_with(";generated2")) => Some(a.clone()),
        _ => return false,
    };
    let (Some(width), Some(height)) = (num_json(layer, "x"), num_json(layer, "y")) else { return false };
    let Some((x, y, w, h)) = note_bounds(node) else { return false };
    let Some(style) = template_record(node, "nodeGenerationData", 1) else { return false };

    let mut text_style = json!({"textAlignHorizontal": "LEFT", "textAlignVertical": "TOP", "textAutoResize": "HEIGHT"});
    if let Some(font) = style.get("fontName") {
        if let Some(family) = font.get("family").and_then(Kv::str) {
            text_style["fontFamily"] = json!(family);
        }
        if let Some(face) = font.get("style").and_then(Kv::str) {
            text_style["fontStyle"] = json!(face);
        }
    }
    if let Some(size) = num(style.get("fontSize")).filter(|s| *s > 0.0) {
        text_style["fontSize"] = json!(size);
    }
    let id = layer["id"].as_str().unwrap_or_default().to_string();
    let note = json!({
        "id": format!("{id};generated1"),
        "type": "TEXT",
        "name": "",
        "characters": characters,
        "size": {"x": w, "y": h},
        "relativeTransform": [[1.0, 0.0, x], [0.0, 1.0, y]],
        "fills": solid_fills(style),
        "strokes": [],
        "style": text_style,
        "layoutSizingHorizontal": "FILL",
    });
    // The room below the author when there is one; else the note's inset at the top, as the mapper
    // pads a sticky without an author.
    let below = author.as_ref().and_then(|a| a["relativeTransform"][1][2].as_f64().zip(num_json(a, "y"))).map_or(y, |(ay, ah)| height - ay - ah);
    let mut kept = vec![note];
    if let Some(mut a) = author {
        a["name"] = json!("Author");
        a["layoutSizingHorizontal"] = json!("FILL");
        if let Some(s) = a.get_mut("style").and_then(Value::as_object_mut) {
            s.insert("textAutoResize".into(), json!("HEIGHT"));
        }
        kept.push(a);
    }
    let writer = kept.get(1).and_then(|a| a["characters"].as_str()).unwrap_or_default().to_string();
    layer["children"] = Value::Array(kept);
    layer["board"] = json!({"type": "sticky", "author": writer});
    layer["fills"] = Value::Array(fills);
    layer["strokes"] = json!([]);
    layer["clipsContent"] = json!(false);
    layer["layoutMode"] = json!("VERTICAL");
    layer["primaryAxisAlignItems"] = json!("SPACE_BETWEEN");
    layer["counterAxisAlignItems"] = json!("MIN");
    layer["primaryAxisSizingMode"] = json!("AUTO");
    layer["counterAxisSizingMode"] = json!("FIXED");
    layer["itemSpacing"] = json!(8.0);
    layer["paddingLeft"] = json!(x.max(0.0));
    layer["paddingTop"] = json!(y.max(0.0));
    layer["paddingRight"] = json!((width - x - w).max(0.0));
    layer["paddingBottom"] = json!(below.max(0.0));
    layer["minHeight"] = json!(height);
    // The note's corners are its background's, as the mapper gives a sticky with a note.
    let corners = template_record(node, "nodeGenerationData", 0);
    match corners.and_then(|r| num(r.get("cornerRadius"))).filter(|r| *r > 0.0) {
        Some(radius) => layer["cornerRadius"] = json!(radius),
        None => _ = layer.as_object_mut().map(|o| o.remove("cornerRadius")),
    }
    let corner = |k: &str| corners.and_then(|r| num(r.get(k))).map(|v| v.max(0.0));
    let keys =
        ["rectangleTopLeftCornerRadius", "rectangleTopRightCornerRadius", "rectangleBottomRightCornerRadius", "rectangleBottomLeftCornerRadius"];
    if let [Some(a), Some(b), Some(c), Some(d)] = keys.map(corner)
        && corners.is_some_and(|r| matches!(r.get("rectangleCornerRadiiIndependent"), Some(Kv::Bool(true))))
    {
        layer["rectangleCornerRadii"] = json!([a, b, c, d]);
    }
    true
}

/// A mapped layer's size along `axis` (`x` or `y`), when finite and positive.
fn num_json(layer: &Value, axis: &str) -> Option<f64> {
    layer.get("size")?.get(axis)?.as_f64().filter(|v| v.is_finite() && *v > 0.0)
}
