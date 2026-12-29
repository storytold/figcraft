//! The auto layout tidy sweep (`layout.fixSweep`, `layout.detachAbsolutes`): conservative, no
//! hierarchy change, one undo step, and a second run changes nothing.

use figcraft_doc::{Document, NodeId};
use serde_json::{Value, json};

use crate::cmd::props::LAYOUT_KEYS;
use crate::components::owning_instance;
use crate::measure::TextMeasure;
use crate::params::req_targets;
use crate::{Result, Session};

/// How far (px) a layer may land from where it sits and still count as already in the flow.
const IN_FLOW: f64 = 0.5;

pub(super) fn fix_sweep(s: &mut Session, p: &Value) -> Result<Value> {
    sweep(s, p, "layout.fixSweep", true)
}

pub(super) fn detach_absolutes(s: &mut Session, p: &Value) -> Result<Value> {
    sweep(s, p, "layout.detachAbsolutes", false)
}

/// Sweep the auto layout frames in the targets and everything inside them. The edits go to a
/// copy, written back only when something changed, so a run that finds nothing records no step.
fn sweep(s: &mut Session, p: &Value, cmd: &str, round: bool) -> Result<Value> {
    let ids = req_targets(cmd, s, p)?;
    let mut doc = s.doc()?.clone();
    // Not inside instances: their layout is their main component's.
    let mut frames: Vec<NodeId> = ids
        .iter()
        .flat_map(|i| doc.subtree(*i))
        .filter(|i| doc.node(*i).is_some_and(|n| n.layout.is_some()) && owning_instance(&doc, *i).is_none())
        .collect();
    frames.sort_unstable();
    frames.dedup();
    let rounded: Vec<NodeId> = if round { frames.iter().copied().filter(|f| round_spacing(&mut doc, *f)).collect() } else { Vec::new() };
    let mut detached = Vec::new();
    for f in &frames {
        let kids = doc.node(*f).map(|n| n.children.clone()).unwrap_or_default();
        detached.extend(kids.into_iter().filter(|c| back_into_flow(&mut doc, *f, *c)));
    }
    if !rounded.is_empty() || !detached.is_empty() {
        *s.doc_mut()? = doc;
    }
    Ok(json!({"rounded": rounded, "detached": detached}))
}

/// Gap, gap between lines and padding to whole pixels; `true` when one of them changed. A frame
/// with a variable on its auto layout is left alone: the variable would set its value back.
fn round_spacing(doc: &mut Document, frame: NodeId) -> bool {
    let Some(n) = doc.node(frame).filter(|n| !n.bound.keys().any(|k| LAYOUT_KEYS.contains(&k.as_str()))) else { return false };
    let Some(mut l) = n.layout.clone() else { return false };
    let mut changed = false;
    for v in [&mut l.gap, &mut l.cross_gap].into_iter().chain(l.padding.iter_mut()) {
        let whole = v.round();
        if v.is_finite() && whole != *v {
            *v = whole;
            changed = true;
        }
    }
    if changed && let Ok(n) = doc.get_mut(frame) {
        n.layout = Some(l);
    }
    changed
}

/// Take a visible absolute `child` of `frame` back into the flow when the flow leaves it where it
/// is; `true` when it did. Its siblings then follow the frame's rules as they would for any layer.
fn back_into_flow(doc: &mut Document, frame: NodeId, child: NodeId) -> bool {
    let Some(n) = doc.node(child).filter(|n| n.visible && n.child_layout.absolute) else { return false };
    let (at, w, h) = (n.transform.as_coeffs(), n.width, n.height);
    let mut probe = doc.clone();
    let Ok(c) = probe.get_mut(child) else { return false };
    c.child_layout.absolute = false;
    figcraft_layout::layout_frame(&mut probe, frame, &TextMeasure);
    let stays = probe.node(child).is_some_and(|n| {
        let near = |a: f64, b: f64| (a - b).abs() <= IN_FLOW;
        at.iter().zip(n.transform.as_coeffs()).all(|(a, b)| near(*a, b)) && near(w, n.width) && near(h, n.height)
    });
    if stays {
        *doc = probe;
    }
    stays
}
