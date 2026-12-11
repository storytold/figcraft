//! Apply repeat: a repeated group's copies made into real layers.

use std::collections::HashSet;

use figcraft_color::PaintKind;
use figcraft_doc::{Document, MAX_APPLIED_LAYERS, NodeId};
use figcraft_geom::Affine;
use serde_json::{Value, json};

use crate::params::req_targets;
use crate::{Result, Session, bad};

const CMD: &str = "object.applyRepeat";

/// Each repeated group of `ids` gets real copies of its layers in place of its repeat, as they
/// are drawn ([`Document::apply_repeat`]), outer groups before the groups in them.
pub(super) fn apply(s: &mut Session, p: &Value) -> Result<Value> {
    let ids = req_targets(CMD, s, p)?;
    let doc = s.doc_mut()?;
    let mut groups: Vec<NodeId> = ids.into_iter().filter(|i| doc.node(*i).is_some_and(|n| n.repeat_shown().is_some())).collect();
    if groups.is_empty() {
        return Err(bad(CMD, "select a group with a repeat"));
    }
    // An outer group's copies take the repeats in it along, so it goes first.
    groups.sort_by_key(|g| doc.ancestors(*g).len());
    // A layer a pattern tiles is the pattern's cell: its box and what is drawn in it.
    let sources: HashSet<NodeId> = doc
        .nodes()
        .flat_map(|n| {
            n.paints().filter_map(|p| match &p.kind {
                PaintKind::Pattern(pt) => Some(NodeId(pt.source)),
                _ => None,
            })
        })
        .collect();
    let mut made = 0;
    for &g in &groups {
        if let Some(around) = repeated_around(doc, g) {
            let name = doc.node(around).map(|n| n.name.clone()).unwrap_or_default();
            return Err(bad(
                CMD,
                format!("apply the repeat of \"{name}\" around it first: its copies are spaced by this group's size, which Apply changes"),
            ));
        }
        if doc.node(g).is_some_and(|n| doc.shown_repeat(n).is_none()) {
            return Err(bad(CMD, "the repeats around this one multiply past what is drawn: lower a count first"));
        }
        let cells = |doc: &Document| tiled_boxes(doc, g, &sources);
        let before = cells(doc);
        made += doc.apply_repeat(g, MAX_APPLIED_LAYERS - made).map_err(|e| bad(CMD, e.to_string()))?;
        let after = cells(doc);
        if let Some((id, ..)) = before.iter().zip(&after).find(|(a, b)| !same_cell(a, b)).map(|(a, _)| a) {
            let name = doc.node(*id).map(|n| n.name.clone()).unwrap_or_default();
            return Err(bad(
                CMD,
                format!("\"{name}\" is tiled by a pattern, and holding the copies would change its box, so the pattern's tiles would change"),
            ));
        }
    }
    s.set_selection(groups.clone());
    Ok(json!({"ids": groups}))
}

/// For `g` and each group around it that a pattern tiles (`sources`): its size, and where `g`'s
/// first layer sits in it (which stays put while Apply refits the boxes around it).
fn tiled_boxes(doc: &Document, g: NodeId, sources: &HashSet<NodeId>) -> Vec<(NodeId, (f64, f64), Affine)> {
    let Some(first) = doc.node(g).and_then(|n| n.children.first().copied()) else { return Vec::new() };
    let at = doc.world_transform(first);
    std::iter::once(g)
        .chain(doc.ancestors(g))
        .filter(|i| sources.contains(i))
        .filter_map(|i| doc.node(i).map(|n| (i, (n.width, n.height), doc.world_transform(i).inverse() * at)))
        .collect()
}

/// Whether a tiled box keeps its size and what is drawn where in it.
fn same_cell(a: &(NodeId, (f64, f64), Affine), b: &(NodeId, (f64, f64), Affine)) -> bool {
    let near = |x: f64, y: f64| (x - y).abs() < 1e-6;
    let (ca, cb) = (a.2.as_coeffs(), b.2.as_coeffs());
    near(a.1.0, b.1.0) && near(a.1.1, b.1.1) && ca.iter().zip(cb).all(|(x, y)| near(*x, y))
}

/// The nearest group around `id` that draws a repeat.
fn repeated_around(doc: &Document, id: NodeId) -> Option<NodeId> {
    doc.ancestors(id).into_iter().find(|a| doc.node(*a).is_some_and(|n| doc.shown_repeat(n).is_some()))
}

/// Refuses a repeat on `id` (already set) that the repeats around or inside it would multiply
/// past what is drawn, so no copy goes missing without a word.
pub(crate) fn check_drawn(cmd: &str, doc: &Document, id: NodeId) -> Result<()> {
    let capped = doc.subtree(id).into_iter().filter_map(|i| doc.node(i)).any(|n| n.repeat_shown().is_some() && doc.shown_repeat(n).is_none());
    if capped {
        return Err(bad(cmd, format!("repeat: repeats inside repeats draw at most {} copies together", figcraft_doc::MAX_REPEAT_LOAD)));
    }
    Ok(())
}
