//! The font features a text run turns on. Apple's text engine writes each as a feature type and
//! selector of its font feature registry, or as an OpenType tag and value; both are read as the
//! REST format's `opentypeFlags`.

use serde_json::{Map as JsonMap, Value, json};

/// Most features a run has, the two of [`POSITION`] included: as many as the REST reader keeps.
const MAX_FEATURES: usize = 64;
/// The features that set where characters sit, which each run has for itself.
const POSITION: [&str; 2] = ["SUPS", "SUBS"];

/// A font's `featureSettings` as `{TAG: 1 or 0}`. The position is always written: a run's style
/// starts from the text's (its first run's) and would keep that one's.
pub(super) fn flags(settings: Option<&Value>) -> Value {
    let mut out: JsonMap<String, Value> = POSITION.iter().map(|t| ((*t).to_owned(), json!(0))).collect();
    for f in settings.and_then(Value::as_array).into_iter().flatten() {
        let number = |k: &str| f.get(k).and_then(Value::as_u64);
        let found = match (number("CTFeatureTypeIdentifier"), number("CTFeatureSelectorIdentifier")) {
            (Some(kind), Some(selector)) => registry(kind, selector),
            _ => f.get("CTFeatureOpenTypeTag").and_then(Value::as_str).filter(|t| figcraft_doc::valid_feature_tag(t)).map(|t| {
                // Without a value the feature is on.
                (t.to_ascii_uppercase(), number("CTFeatureOpenTypeValue") != Some(0))
            }),
        };
        if let Some((tag, on)) = found
            && (out.len() < MAX_FEATURES || out.contains_key(&tag))
        {
            out.insert(tag, json!(u8::from(on)));
        }
    }
    Value::Object(out)
}

/// The OpenType feature the registry's `selector` of feature type `kind` turns on or off. `None`
/// for a selector that is the type's default or has no OpenType counterpart.
fn registry(kind: u64, selector: u64) -> Option<(String, bool)> {
    // Types whose selectors come in pairs: even turns the feature on, the odd one after it off.
    let pair = |tag: &str| Some((tag.to_owned(), selector.is_multiple_of(2)));
    let on = |tag: &str| Some((tag.to_owned(), true));
    match (kind, selector) {
        // Ligatures.
        (1, 2 | 3) => pair("LIGA"),
        (1, 4 | 5) => pair("DLIG"),
        (1, 18 | 19) => pair("CLIG"),
        (1, 20 | 21) => pair("HLIG"),
        // Number spacing.
        (6, 0) => on("TNUM"),
        (6, 1) => on("PNUM"),
        // Vertical position.
        (10, 1) => on("SUPS"),
        (10, 2) => on("SUBS"),
        (10, 3) => on("ORDN"),
        (10, 4) => on("SINF"),
        // Fractions.
        (11, 1) => on("AFRC"),
        (11, 2) => on("FRAC"),
        // Typographic extras: the slashed zero.
        (14, 4 | 5) => pair("ZERO"),
        // Number case.
        (21, 0) => on("ONUM"),
        (21, 1) => on("LNUM"),
        // Case-sensitive layout.
        (33, 0 | 1) => pair("CASE"),
        (33, 2 | 3) => pair("CPSP"),
        // Stylistic sets 1 to 20.
        (35, 2..=41) => pair(&format!("SS{:02}", selector / 2)),
        // Contextual alternatives.
        (36, 0 | 1) => pair("CALT"),
        (36, 2 | 3) => pair("SWSH"),
        (36, 4 | 5) => pair("CSWH"),
        // Lower case, upper case.
        (37, 1) => on("SMCP"),
        (37, 2) => on("PCAP"),
        (38, 1) => on("C2SC"),
        (38, 2) => on("C2PC"),
        _ => None,
    }
}

/// Whether type styles `a` and `b` turn different features on or off, their position aside: a text layer
/// has one set for all its characters.
pub(super) fn differ(a: &Value, b: &Value) -> bool {
    let set = |s: &Value| -> JsonMap<String, Value> {
        let flags = s.get("opentypeFlags").and_then(Value::as_object);
        flags.into_iter().flatten().filter(|(t, _)| !POSITION.contains(&t.as_str())).map(|(t, v)| (t.clone(), v.clone())).collect()
    };
    set(a) != set(b)
}
