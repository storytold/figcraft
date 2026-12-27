//! `diff`: what two files hold, counted by kind, and the counts that differ. A round trip that
//! keeps everything (open, save, reopen) shows no difference; exit status 1 when one does, for CI.

use std::collections::BTreeMap;

use figcraft_doc::{Document, NodeKind};
use serde_json::json;

use crate::files::{load_noted, plain};
use crate::{CliResult, Io};

/// What `doc` holds, counted by kind: layers by type, their paints, effects, prototype
/// interactions, variable bindings and the rest, and the file's styles by kind, variables, images
/// and comments.
pub(crate) fn census(doc: &Document) -> BTreeMap<String, usize> {
    let mut c: BTreeMap<String, usize> = BTreeMap::new();
    let mut add = |k: &str, n: usize| *c.entry(k.to_string()).or_default() += n;
    add("pages", doc.pages.len());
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
    }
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

/// Preview a .fig export without a destination. Drop the source before opening the encoded
/// bytes so that a large design doesn't need two live document trees at once.
pub fn fidelity(path: &str, as_json: bool, io: &mut Io) -> CliResult<i32> {
    use figcraft_engine::cmd::file;

    let (doc, source_notes) = load_noted(path)?;
    let before = census(&doc);
    let (bytes, warnings) = file::fig_bytes(&doc).map_err(|e| crate::CliError::Failed(format!("can't export .fig: {}", plain(&e.to_string()))))?;
    drop(doc);
    let (back, reopen_notes) = file::load_bytes(&bytes, "preview.fig")
        .map_err(|e| crate::CliError::Failed(format!("can't reopen the .fig export: {}", plain(&e.to_string()))))?;
    let reopened = census(&back);
    let diff = changed(&before, &reopened);
    let review = !diff.is_empty() || !source_notes.is_empty() || !warnings.is_empty() || !reopen_notes.is_empty();
    if as_json {
        let v = json!({
            "file":path, "format":"fig", "before":before, "reopened":reopened, "changed":json_changes(&diff),
            "sourceNotes":source_notes,"exportWarnings":warnings,"reopenNotes":reopen_notes,"needsReview":review
        });
        outln!(io, "{}", serde_json::to_string_pretty(&v).map_err(|e| crate::CliError::Failed(e.to_string()))?);
    } else {
        for (stage, notes) in [("source", &source_notes), ("export", &warnings), ("reopen", &reopen_notes)] {
            for note in notes {
                errln!(io, "note: {stage}: {}", plain(note));
            }
        }
        outln!(io, ".fig preview for {} (no file written)", plain(path));
        if diff.is_empty() {
            outln!(io, "Same counts. Property values and appearance were not compared.");
        }
        for (kind, (a, b)) in &diff {
            outln!(io, "{kind}: {a} → {b}");
        }
    }
    Ok(i32::from(review))
}

fn json_changes(diff: &BTreeMap<String, (usize, usize)>) -> BTreeMap<&String, serde_json::Value> {
    diff.iter().map(|(k, (x, y))| (k, json!({"a": x, "b": y}))).collect()
}

/// Compare what files `a` and `b` hold: 0 when every count matches, 1 when one differs.
pub fn diff(a: &str, b: &str, as_json: bool, io: &mut Io) -> CliResult<i32> {
    let (da, notes_a) = load_noted(a)?;
    let (db, notes_b) = load_noted(b)?;
    let (ca, cb) = (census(&da), census(&db));
    let diff = changed(&ca, &cb);
    if as_json {
        let changed = json_changes(&diff);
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
