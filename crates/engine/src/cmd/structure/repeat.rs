//! Apply repeat: a repeated group's copies made into real layers.

use std::collections::HashSet;

use figcraft_color::PaintKind;
use figcraft_doc::{Document, MAX_APPLIED_LAYERS, NodeId, NodeKind};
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
        made += doc.apply_repeat(g, MAX_APPLIED_LAYERS - made).map_err(|e| bad(CMD, e.to_string()))?;
    }
    s.set_selection(groups.clone());
    Ok(json!({"ids": groups}))
}

/// Refuses an Apply (`before` → `doc`, normalised: auto layout has run) that moved what was drawn:
/// a layer of an applied group (its own layers stay where they are, the copies about them), which
/// auto layout may place anew by the group's bigger box; or, in any layer a pattern tiles, its
/// cell: its size, or where in it (or how large) a layer it drew before sits, which the reflow
/// around the bigger group may change too, in the group's frame or a sibling it resizes; or the
/// box of a frame around the group that clips it, which decides the copies shown. Groups
/// only hold layers, so their own boxes don't count.
pub(crate) fn check_cells(cmd: &str, before: &Document, doc: &Document) -> Result<()> {
    let near = |x: f64, y: f64| (x - y).abs() < 1e-6;
    // Where layer `i` sits in `frame`'s space (the page's for none), and how large it is.
    let placed = |d: &Document, frame: Option<NodeId>, i: NodeId| {
        let to = frame.map_or(figcraft_geom::Affine::IDENTITY, |f| d.world_transform(f).inverse());
        d.node(i).map(|n| ((to * d.world_transform(i)).as_coeffs(), n.width, n.height))
    };
    let shifted = |frame: Option<NodeId>, i: NodeId| match (placed(before, frame, i), placed(doc, frame, i)) {
        (Some((t, w, h)), Some((u, x, y))) => !near(w, x) || !near(h, y) || t.iter().zip(u).any(|(p, q)| !near(*p, q)),
        _ => false,
    };
    let moved_in = |frame: Option<NodeId>, i: NodeId| before.node(i).is_some_and(|n| !matches!(n.kind, NodeKind::Group)) && shifted(frame, i);
    let applied: Vec<&figcraft_doc::Node> =
        before.nodes().filter(|n| n.repeat_shown().is_some() && doc.node(n.id).is_some_and(|m| m.repeat_shown().is_none())).collect();
    if let Some(g) = applied.iter().find(|g| before.subtree(g.id).into_iter().any(|i| moved_in(None, i))) {
        return Err(bad(
            cmd,
            format!(
                "the auto layout around \"{}\" would place it anew by the box of its copies, moving them: take it out of the auto layout first",
                g.name
            ),
        ));
    }
    // A frame around the group that clips its contents shows the copies inside its box: one the
    // reflow moves or resizes (a frame that hugs the bigger group) would show other copies.
    let clipped = |g: &&&figcraft_doc::Node| before.ancestors(g.id).into_iter().any(|a| before.node(a).is_some_and(|n| n.clip) && shifted(None, a));
    if let Some(g) = applied.iter().find(clipped) {
        return Err(bad(
            cmd,
            format!(
                "the frame clipping \"{}\" would change its box around the copies, showing others than now: take the group out of it first",
                g.name
            ),
        ));
    }
    let mut sources: Vec<NodeId> = before
        .nodes()
        .flat_map(|n| {
            n.paints().filter_map(|p| match &p.kind {
                PaintKind::Pattern(pt) => Some(NodeId(pt.source)),
                _ => None,
            })
        })
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    sources.sort();
    for s in sources {
        let (Some(a), Some(b)) = (before.node(s), doc.node(s)) else { continue };
        let moved = before.subtree(s).into_iter().filter(|i| *i != s).any(|i| moved_in(Some(s), i));
        if moved || !near(a.width, b.width) || !near(a.height, b.height) {
            return Err(bad(
                cmd,
                format!("\"{}\" is tiled by a pattern, and holding the copies would change its box, so the pattern's tiles would change", a.name),
            ));
        }
    }
    Ok(())
}

/// The nearest group around `id` that draws a repeat.
fn repeated_around(doc: &Document, id: NodeId) -> Option<NodeId> {
    doc.ancestors(id).into_iter().find(|a| doc.node(*a).is_some_and(|n| doc.shown_repeat(n).is_some()))
}
