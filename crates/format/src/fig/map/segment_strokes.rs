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

// The numeric strokeWeight alongside an alias is only its last resolved value.
fn bound_weight(row: &Kv) -> bool {
    let entries = row.get("variableConsumptionMap").and_then(|m| m.get("entries")).map(Kv::list).unwrap_or_default();
    entries.iter().any(|entry| {
        entry.get("variableField").and_then(Kv::str) == Some("STROKE_WEIGHT")
            && entry.get("variableData").and_then(|data| data.get("dataType")).and_then(Kv::str) == Some("ALIAS")
    })
}

/// An absent paint inherits the layer. An explicitly empty one turns off the edge.
/// A stack, gradient, linked paint or blend cannot be represented by one solid colour.
fn stroke(row: &Kv) -> Option<SegmentStroke> {
    // The layer writer uses an all-ones GUID to clear a paint link. An
    // accompanying asset or an unrecognized link still needs the fallback.
    if let Some(link) = row.get("styleIdForStrokeFill")
        && !matches!(link, Kv::Object(fields) if fields.len() == 1 && link.get("guid").and_then(origin).as_deref() == Some("4294967295:4294967295"))
    {
        return None;
    }
    if bound_weight(row)
        || ["inheritFillStyleIDForStroke", "styleIdForStroke", "strokeAlign", "dashPattern", "strokeWeightVar"]
            .iter()
            .any(|key| row.get(key).is_some())
    {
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

/// One vectorData row. Two rows can use the same blob with different paints.
struct Table {
    blob: usize,
    styles: HashMap<u64, Option<SegmentStroke>>,
}

#[derive(Default)]
pub(super) struct Sources {
    tables: Vec<Table>,
    expanded: bool,
    // Mapped id -> table and scale of the row that supplied it.
    layers: HashMap<String, (usize, f64)>,
}

fn each_record<'s>(msg: &mut Kv<'s>, mut f: impl FnMut(&mut Vec<(&'s str, Kv<'s>)>)) {
    let mut pending = vec![msg];
    while let Some(v) = pending.pop() {
        match v {
            Kv::Object(fields) => {
                f(fields);
                pending.extend(
                    fields
                        .iter_mut()
                        .filter(|(k, _)| matches!(*k, "nodeChanges" | "symbolData" | "symbolOverrides" | "derivedSymbolData"))
                        .map(|(_, v)| v),
                );
            }
            Kv::Array(items) => pending.extend(items),
            _ => {}
        }
    }
}

/// Like text_positions, ask the shared mapper which row wins, including swaps
/// and nested overrides. Dash lengths use the same lookup and scale as point
/// radii. A unit length and a table index recover both without guessing from
/// the layer size. The temporary mapping is dropped before the real one.
pub(super) fn sources(msg: &mut Kv, name: &str, options: &craft_fig::rest::Options) -> Sources {
    const KEPT: &str = "\0segmentDashes";
    let mut result = Sources::default();
    let mut scaled = false;
    let mut override_data = false;
    let mut strokes = false;
    each_record(msg, |fields| {
        let field = |key| fields.iter().find(|(k, _)| *k == key).map(|(_, v)| v);
        scaled |= field("uniformScaleFactor").and_then(Kv::f64).is_some_and(|k| k != 1.0);
        let Some(vd) = field("vectorData") else { return };
        let index = result.tables.len();
        if let Some(id) = field("guid").and_then(origin).filter(|_| field("guidPath").is_none()) {
            result.layers.insert(id, (index, 1.0));
        } else {
            override_data = true;
        }
        let blob = vd.get("vectorNetworkBlob").and_then(Kv::f64).map_or(usize::MAX, |v| v as usize);
        let styles = vd
            .get("styleOverrideTable")
            .map(Kv::list)
            .unwrap_or_default()
            .iter()
            .filter_map(|row| {
                let id = row.get("styleID")?.f64()? as u64;
                strokes |= row.get("strokePaints").is_some() || row.get("strokeWeight").is_some();
                Some((id, stroke(row)))
            })
            .collect();
        result.tables.push(Table { blob, styles });
    });
    // An override can point at a missing style or a link with no cached
    // paint. The blob still belongs to the instance for a named warning.
    if !(override_data || scaled && strokes) {
        return result;
    }

    // Visit the same records in the same order for the temporary mapping.
    let mut index = 0;
    each_record(msg, |fields| {
        super::rename(fields, "dashPattern", KEPT);
        if fields.iter().any(|(key, _)| *key == "vectorData") {
            fields.push(("dashPattern", Kv::Array(vec![Kv::Uint(1), Kv::Uint(index)])));
            index += 1;
        }
    });
    let mut probe = craft_fig::rest::to_rest(msg, name, options).json;
    each_record(msg, |fields| {
        fields.retain(|(key, _)| *key != "dashPattern");
        super::rename(fields, KEPT, "dashPattern");
    });
    result.expanded = true;
    each_mapped_layer(&mut probe, &mut |layer| {
        let Some(id) = layer.get("id").and_then(Value::as_str) else { return };
        let Some(values) = layer.get("strokeDashes").and_then(Value::as_array) else { return };
        let [scale, tag] = values.as_slice() else { return };
        if let (Some(k), Some(t)) = (scale.as_f64(), tag.as_f64())
            && k > 0.0
        {
            result.layers.insert(id.to_owned(), ((t / k).round() as usize, k));
        }
    });
    result
}

pub(super) fn restore(sources: Sources, msg: &Kv, json: &mut Value, networks: &mut [Option<VectorNetwork>], warnings: &mut Vec<String>) {
    if !warnings.iter().any(|w| w.starts_with(UNSUPPORTED) || w.starts_with(MISSING)) {
        return;
    }
    let blobs = msg.get("blobs").map(Kv::list).unwrap_or_default();
    let mut handled = [0; 2];
    let mut named = Vec::new();
    each_mapped_layer(json, &mut |layer| {
        let id = if sources.expanded { layer.get("id").and_then(Value::as_str) } else { layer_origin(layer) };
        let Some(&(index, scale)) = id.and_then(|id| sources.layers.get(id)) else { return };
        let Some(table) = sources.tables.get(index) else { return };
        let Some(blob) = blobs.get(table.blob).and_then(|b| b.get("bytes")).and_then(Kv::bytes) else { return };
        let Some(src) = craft_fig::network::decode(blob) else { return };
        if !src.segments.iter().any(|s| s.style != 0) {
            return;
        }
        let mut known = false;
        let mut missing = false;
        let mut unsupported = false;
        let shared =
            layer.get("vectorNetworkRef").and_then(Value::as_u64).and_then(|i| networks.get_mut(usize::try_from(i).ok()?)).and_then(Option::as_mut);
        let inline = layer.get_mut("vectorNetwork").and_then(|v| v.get_mut("segments")).and_then(Value::as_array_mut);
        let mut shared = shared.filter(|net| net.segments.len() == src.segments.len());
        let mut inline = inline.filter(|segs| segs.len() == src.segments.len());
        for (i, s) in src.segments.iter().enumerate().filter(|(_, s)| s.style != 0) {
            let Some(style) = table.styles.get(&u64::from(s.style)) else {
                missing = true;
                continue;
            };
            known = true;
            let Some(mut style) = *style else {
                unsupported = true;
                continue;
            };
            if let Some(weight) = &mut style.weight {
                *weight *= scale;
                if !(0.0..=MAX_SIZE).contains(weight) {
                    unsupported = true;
                    continue;
                }
            }
            if let Some(edge) = shared.as_mut().and_then(|net| net.segments.get_mut(i))
                && (edge.a, edge.b) == (s.a, s.b)
            {
                edge.stroke = Some(style);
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
