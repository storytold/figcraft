//! Scaled symbol instances: an instance's `scale` scales what its master holds, letters, borders
//! and effects included, unlike a change of its size.

use serde_json::{Value, json};

/// The lengths a layer's JSON holds, by name, wherever in the layer they are.
const LENGTHS: [&str; 33] = [
    "x",
    "y",
    "width",
    "height",
    "thickness",
    "topInset",
    "rightInset",
    "bottomInset",
    "leftInset",
    "offsetX",
    "offsetY",
    "blurRadius",
    "spread",
    "radius",
    "fixedRadius",
    "cornerRadius",
    "topLeftCornerRadius",
    "topRightCornerRadius",
    "bottomRightCornerRadius",
    "bottomLeftCornerRadius",
    "patternTileScale",
    "topPadding",
    "rightPadding",
    "bottomPadding",
    "leftPadding",
    "allGuttersGap",
    "crossAxisGutterGap",
    // Of a text's runs: the font's size, then the rest.
    "size",
    "kerning",
    "minimumLineHeight",
    "maximumLineHeight",
    "paragraphSpacing",
    // A nested instance's scale: what it holds is scaled by both.
    "scale",
];

/// The parts of a layer's JSON that hold no lengths of its own: a nested instance's overrides are
/// in its master's lengths, and an export's scale isn't the layer's.
const SKIPPED: [&str; 7] = ["overrideValues", "overrideProperties", "exportOptions", "color", "gradient", "grid", "layout"];

/// The scale of symbol instance `l`, when it has one: a sensible number other than 1.
pub(super) fn of(l: &Value) -> Option<f64> {
    l.get("scale").and_then(Value::as_f64).filter(|s| s.is_finite() && *s > 0.0 && (s - 1.0).abs() > 1e-9)
}

/// Scale the lengths in layer `l` by `k`, those of its layers too when `deep`.
pub(super) fn lengths(l: &mut Value, k: f64, deep: bool) {
    walk(l, k, deep, 0);
}

fn walk(v: &mut Value, k: f64, deep: bool, depth: usize) {
    if depth > 512 {
        return;
    }
    match v {
        Value::Array(a) => a.iter_mut().for_each(|v| walk(v, k, deep, depth + 1)),
        Value::Object(o) => {
            // A star's `radius` is its inner one as a share of the outer.
            let star = o.get("_class").and_then(Value::as_str) == Some("star");
            for (key, v) in o.iter_mut() {
                let key = key.as_str();
                if SKIPPED.contains(&key) || (key == "layers" && !deep) || (key == "radius" && star) {
                    continue;
                }
                match v {
                    // Sketch 50 stores "not scaled" as 0.
                    Value::Number(n) if LENGTHS.contains(&key) => {
                        if let Some(n) = n.as_f64().filter(|n| n.is_finite()) {
                            *v = json!(if key == "scale" && n == 0.0 { k } else { n * k });
                        }
                    }
                    Value::Array(a) if matches!(key, "radii" | "dashPattern") => {
                        for n in a {
                            if let Some(was) = n.as_f64() {
                                *n = json!(was * k);
                            }
                        }
                    }
                    _ => walk(v, k, deep, depth + 1),
                }
            }
        }
        _ => {}
    }
}
