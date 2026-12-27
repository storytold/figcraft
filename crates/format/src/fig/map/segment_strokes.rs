//! Keep a vector's own stroke settings on the editable segments. The shared mapper
//! has already built and scaled the network, but currently leaves out its segment styles.

use std::collections::HashMap;

use figcraft_doc::color::Color;
use figcraft_doc::{SegmentStroke, VectorNetwork};
use serde_json::Value;

use super::{Kv, each_mapped_layer, layer_origin, origin, uncount};
use crate::rest::props::{MAX_SIZE, clip_str};

const UNSUPPORTED: &str = "style settings of some vector segments aren't supported; those segments use the layer's stroke";
const MISSING: &str = "some vector segments refer to style settings missing from the file; they use the layer's stroke";

/// An absent paint inherits the layer. An explicitly empty one turns off the edge.
/// A stack, gradient, linked paint or blend cannot be represented by one solid colour.
fn stroke(row: &Kv) -> Option<SegmentStroke> {
    if ["styleIdForStroke", "strokeAlign", "dashPattern", "strokeWeightVar"].iter().any(|key| row.get(key).is_some()) {
        return None;
    }
    let weight = match row.get("strokeWeight") {
        Some(w) => Some(w.f64().filter(|w| (0.0..=MAX_SIZE).contains(w))?),
        None => None,
    };
    let color = match row.get("strokePaints") {
        Some(Kv::Array(list)) => Some(match list.as_slice() {
            [] => Color::TRANSPARENT,
            [paint] => solid(paint)?,
            _ => return None,
        }),
        None if weight.is_some() => None,
        _ => return None,
    };
    Some(SegmentStroke { color, weight })
}

fn solid(p: &Kv) -> Option<Color> {
    if p.get("type").and_then(Kv::str) != Some("SOLID")
        || p.get("colorVar").is_some()
        || p.get("blendMode").and_then(Kv::str).is_some_and(|mode| mode != "NORMAL")
    {
        return None;
    }
    if matches!(p.get("visible"), Some(Kv::Bool(false))) {
        return Some(Color::TRANSPARENT);
    }
    let c = p.get("color")?;
    let channel = |k: &str| c.get(k)?.f64().filter(|x| x.is_finite()).map(|x| x.clamp(0.0, 1.0) as f32);
    let alpha = channel("a").unwrap_or(1.0);
    let opacity = p.get("opacity").and_then(Kv::f64).unwrap_or(1.0);
    opacity.is_finite().then_some(Color { r: channel("r")?, g: channel("g")?, b: channel("b")?, a: alpha * opacity.clamp(0.0, 1.0) as f32 })
}

pub(super) fn restore(msg: &Kv, json: &mut Value, networks: &mut [Option<VectorNetwork>], warnings: &mut Vec<String>) {
    if !warnings.iter().any(|w| w.starts_with(UNSUPPORTED) || w.starts_with(MISSING)) {
        return;
    }
    let blobs = msg.get("blobs").map(Kv::list).unwrap_or_default();
    let data: HashMap<_, _> = msg
        .get("nodeChanges")
        .map(Kv::list)
        .unwrap_or_default()
        .iter()
        .filter_map(|n| Some((origin(n.get("guid")?)?, n.get("vectorData")?)))
        .collect();
    let mut handled = [0; 2];
    let mut named = Vec::new();
    each_mapped_layer(json, &mut |layer| {
        let Some(vd) = layer_origin(layer).and_then(|id| data.get(id)) else { return };
        let Some(blob) =
            vd.get("vectorNetworkBlob").and_then(Kv::f64).and_then(|i| blobs.get(i as usize)).and_then(|b| b.get("bytes")).and_then(Kv::bytes)
        else {
            return;
        };
        let Some(src) = craft_fig::network::decode(blob) else { return };
        if !src.segments.iter().any(|s| s.style != 0) {
            return;
        }
        let styles: HashMap<_, _> = vd
            .get("styleOverrideTable")
            .map(Kv::list)
            .unwrap_or_default()
            .iter()
            .filter_map(|row| Some((row.get("styleID")?.f64()? as u32, stroke(row))))
            .collect();
        let mut known = false;
        let mut missing = false;
        let mut unsupported = false;
        let shared =
            layer.get("vectorNetworkRef").and_then(Value::as_u64).and_then(|i| networks.get_mut(usize::try_from(i).ok()?)).and_then(Option::as_mut);
        let inline = layer.get_mut("vectorNetwork").and_then(|v| v.get_mut("segments")).and_then(Value::as_array_mut);
        let mut shared = shared.filter(|net| net.segments.len() == src.segments.len());
        let mut inline = inline.filter(|segs| segs.len() == src.segments.len());
        for (i, s) in src.segments.iter().enumerate().filter(|(_, s)| s.style != 0) {
            let Some(style) = styles.get(&s.style) else {
                missing = true;
                continue;
            };
            known = true;
            let Some(style) = style else {
                unsupported = true;
                continue;
            };
            if let Some(edge) = shared.as_mut().and_then(|net| net.segments.get_mut(i))
                && (edge.a, edge.b) == (s.a, s.b)
            {
                edge.stroke = Some(*style);
            } else if let Some(edge) = inline.as_mut().and_then(|segments| segments.get_mut(i))
                && edge["a"] == s.a
                && edge["b"] == s.b
            {
                edge["stroke"] = serde_json::json!(style);
            } else {
                unsupported = true;
            }
        }
        // The mapper counts one occurrence per layer and reason, not per edge.
        let name = clip_str(layer.get("name").and_then(Value::as_str).unwrap_or(""));
        let id = clip_str(layer.get("id").and_then(Value::as_str).unwrap_or(""));
        for (index, (reason, seen, failed)) in [(UNSUPPORTED, known, unsupported), (MISSING, missing, missing)].into_iter().enumerate() {
            if seen && (!failed || named.len() < craft_figma_rest::MAX_WARNINGS) {
                handled[index] += 1;
                if failed {
                    named.push(format!("{reason} \"{name}\" (layer {id})"));
                }
            }
        }
    });
    uncount(warnings, UNSUPPORTED, handled[0]);
    uncount(warnings, MISSING, handled[1]);
    warnings.extend(named);
}
