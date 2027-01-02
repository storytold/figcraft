//! `diff`: what two files hold, counted by kind, and the counts that differ. A round trip that
//! keeps everything (open, save, reopen) shows no difference; exit status 1 when one does, for CI.

use std::collections::BTreeMap;

use figcraft_doc::color::{Paint, PaintKind};
use figcraft_doc::{Document, NodeKind, StyleKind, proto};
use serde_json::json;

use crate::files::{load_noted, plain};
use crate::{CliResult, Io};

/// Count each non-neutral setting, even when a paint keeps some other adjustment.
fn adjustments(paint: &Paint) -> usize {
    match &paint.kind {
        PaintKind::Image(image) => image.filters.key().into_iter().filter(|v| *v != 0).count(),
        _ => 0,
    }
}

/// What `doc` holds, counted by kind: layers by type, their paints, effects, prototype
/// interactions, variable bindings and the rest, and the file's styles by kind, variables, images
/// and comments.
pub(crate) fn census(doc: &Document) -> BTreeMap<String, usize> {
    let mut c: BTreeMap<String, usize> = BTreeMap::new();
    let mut add = |k: &str, n: usize| *c.entry(k.to_string()).or_default() += n;
    add("pages", doc.pages.len());
    let mut image_adjustments = 0;
    let mut features = 0;
    let mut range_links = 0;
    let mut actions = 0;
    for n in doc.nodes() {
        add("layers", 1);
        add(&format!("layers.{}", n.kind.type_name()), 1);
        add("fills", n.fills.len());
        add("strokes", n.strokes.len());
        add("effects", n.effects.len());
        add("layoutGrids", n.grids.len());
        add("autoLayouts", usize::from(n.layout.is_some()));
        add("exportSettings", n.exports.len());
        add("interactions", n.interactions.len());
        actions += n.interactions.iter().flat_map(|i| proto::walk(&i.actions)).count();
        image_adjustments += n.paints().map(adjustments).sum::<usize>();
        if let NodeKind::Text(text) = &n.kind {
            features += text.features.len();
            // Count stored links, including the base style outside explicitly styled runs.
            range_links += std::iter::once(&text.style).chain(text.runs.iter().map(|r| &r.style)).filter(|s| s.style_id.is_some()).count();
        }
        add("variableBindings", n.bound.len());
        let s = &n.styles;
        add("styleLinks", [&s.fill, &s.stroke, &s.effect, &s.grid, &s.text].iter().filter(|r| r.is_some()).count());
        if let NodeKind::Page { flows, .. } = &n.kind {
            add("flows", flows.len());
        }
    }
    add("styles", doc.styles.len());
    for s in &doc.styles {
        add(&format!("styles.{}", s.kind.type_name()), 1);
        match &s.kind {
            StyleKind::Paint { paints } => image_adjustments += paints.iter().map(adjustments).sum::<usize>(),
            StyleKind::Text { style, paragraph } => {
                features += paragraph.features.len();
                image_adjustments += style.fills.iter().flatten().map(adjustments).sum::<usize>();
            }
            _ => {}
        }
    }
    add("prototypeActions", actions);
    add("imageAdjustments", image_adjustments);
    add("openTypeFeatures", features);
    add("textRangeStyleLinks", range_links);
    add("variables", doc.variables.variables.len());
    add("variableCollections", doc.variables.collections.len());
    add("variableModes", doc.variables.collections.iter().map(|k| k.modes.len()).sum());
    add("images", doc.images.len());
    add("comments", doc.comments.len());
    c
}

/// The kinds whose counts differ between `a` and `b`, with both counts (0 where one has none).
pub(crate) fn changed(a: &BTreeMap<String, usize>, b: &BTreeMap<String, usize>) -> BTreeMap<String, (usize, usize)> {
    a.keys()
        .chain(b.keys())
        .map(|k| (k.clone(), (a.get(k).copied().unwrap_or(0), b.get(k).copied().unwrap_or(0))))
        .filter(|(_, (x, y))| x != y)
        .collect()
}

/// Compare what files `a` and `b` hold: 0 when every count matches, 1 when one differs.
pub fn diff(a: &str, b: &str, as_json: bool, io: &mut Io) -> CliResult<i32> {
    let (da, notes_a) = load_noted(a)?;
    let (db, notes_b) = load_noted(b)?;
    let (ca, cb) = (census(&da), census(&db));
    let diff = changed(&ca, &cb);
    if as_json {
        let changed: BTreeMap<&String, _> = diff.iter().map(|(k, (x, y))| (k, json!({"a": x, "b": y}))).collect();
        let v = json!({"a": {"file": a, "counts": ca, "notes": notes_a}, "b": {"file": b, "counts": cb, "notes": notes_b}, "same": diff.is_empty(), "changed": changed});
        outln!(io, "{}", serde_json::to_string_pretty(&v).unwrap_or_default());
    } else {
        for (file, notes) in [(a, &notes_a), (b, &notes_b)] {
            for n in notes {
                errln!(io, "note: {}: {}", plain(file), plain(n));
            }
        }
        if diff.is_empty() {
            outln!(io, "same counts: {} layers, {} styles, {} variables, {} images", ca["layers"], ca["styles"], ca["variables"], ca["images"]);
        }
        for (k, (x, y)) in &diff {
            outln!(io, "{k}: {x} → {y} ({:+})", *y as i64 - *x as i64);
        }
    }
    Ok(i32::from(!diff.is_empty()))
}
