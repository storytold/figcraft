//! Apply repeat: a repeated group's copies made into real layers.

use figcraft_doc::{Document, MAX_APPLIED_LAYERS, NodeId};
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
