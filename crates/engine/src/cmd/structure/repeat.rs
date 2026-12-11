//! Apply repeat: a repeated group's copies made into real layers.

use figcraft_doc::NodeId;
use serde_json::{Value, json};

use crate::params::req_targets;
use crate::{Result, Session, bad};

/// The most layers one Apply makes, so a large repeat of a large group can't stall the app.
const MAX_LAYERS: usize = 100_000;

/// Each repeated group of `ids` gets its layers again for every copy past its own, in the order
/// they draw, and loses its repeat.
pub(super) fn apply(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "object.applyRepeat";
    let ids = req_targets(CMD, s, p)?;
    let doc = s.doc_mut()?;
    let groups: Vec<NodeId> = ids.into_iter().filter(|i| doc.node(*i).is_some_and(|n| n.repeat_shown().is_some())).collect();
    if groups.is_empty() {
        return Err(bad(CMD, "select a group with a repeat"));
    }
    let made: usize = groups
        .iter()
        .filter_map(|g| {
            let n = doc.node(*g)?;
            let layers: usize = n.children.iter().map(|c| doc.subtree(*c).len()).sum();
            Some(layers.saturating_mul(n.repeat_shown()?.count() as usize - 1))
        })
        .sum();
    if made > MAX_LAYERS {
        return Err(bad(CMD, format!("the repeat would make {made} layers, more than {MAX_LAYERS}")));
    }
    for &g in &groups {
        let n = doc.get(g)?;
        let (Some(rep), kids, (w, h)) = (n.repeat_shown(), n.children.clone(), (n.width, n.height)) else { continue };
        for t in rep.copies(w, h).skip(1) {
            for (new, old) in doc.duplicate_all_into(&kids, g)?.into_iter().zip(&kids) {
                let at = t * doc.get(*old)?.transform;
                doc.get_mut(new)?.transform = at;
            }
        }
        doc.get_mut(g)?.repeat = None;
        doc.fit_to_children(g)?;
        doc.fit_ancestors(g);
    }
    s.set_selection(groups.clone());
    Ok(json!({"ids": groups}))
}
