//! Manual SVG refresh (#3650). The caller supplies the file each time. The document
//! remembers the source name and ids, never an instruction to read a local path.
use std::collections::BTreeMap;

use sha2::{Digest, Sha256};

use super::{Document, EngineError, Node, NodeId, NodeKind, Result, Session, Value, bad, boolean, get, json};

const CMD: &str = "file.import";
const LINK: &str = "svg.link";
const ELEMENT: &str = "svg.id";
const TRANSFORM: &str = "svg.transform";
const FILLS: &str = "svg.fills";
const STROKES: &str = "svg.strokes";

/// Keep bounded comparisons with the last import, even for long gradient stop lists.
fn stamp(value: &impl serde::Serialize) -> Result<String> {
    let bytes = serde_json::to_vec(value).map_err(|e| bad(CMD, e.to_string()))?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

fn index(doc: &Document, frame: NodeId) -> Result<BTreeMap<String, NodeId>> {
    let mut ids = BTreeMap::new();
    for id in doc.subtree(frame).into_iter().skip(1) {
        let n = doc.get(id)?;
        let key = n.plugin_data.get(ELEMENT).filter(|k| !k.is_empty()).ok_or_else(|| bad(CMD, "each linked SVG layer needs an element id"))?;
        if ids.insert(key.clone(), id).is_some() {
            return Err(bad(CMD, "linked SVG element ids must be unique"));
        }
    }
    if ids.is_empty() {
        return Err(bad(CMD, "no SVG layers to link"));
    }
    Ok(ids)
}

fn remember_source(n: &mut Node) -> Result<()> {
    n.plugin_data.insert(TRANSFORM.into(), stamp(&n.transform)?);
    n.plugin_data.insert(FILLS.into(), stamp(&n.fills)?);
    n.plugin_data.insert(STROKES.into(), stamp(&n.strokes)?);
    Ok(())
}

fn refresh_layer(n: &mut Node, source: Node) -> Result<()> {
    if n.locked || n.kind.type_name() != source.kind.type_name() {
        return Err(bad(CMD, "a linked layer is locked or has changed type"));
    }
    for key in [TRANSFORM, FILLS, STROKES] {
        if !n.plugin_data.contains_key(key) {
            return Err(bad(CMD, "missing linked SVG source values"));
        }
    }
    if n.plugin_data.get(TRANSFORM) == Some(&stamp(&n.transform)?) {
        n.transform = source.transform;
    }
    if n.styles.fill.is_none() && n.plugin_data.get(FILLS) == Some(&stamp(&n.fills)?) {
        n.fills = source.fills;
    }
    if n.styles.stroke.is_none() && n.plugin_data.get(STROKES) == Some(&stamp(&n.strokes)?) {
        n.strokes = source.strokes;
    }
    // Leave layer identity, local names, links and interactions intact.
    n.kind = source.kind;
    n.width = source.width;
    n.height = source.height;
    n.corners = source.corners;
    n.stroke = source.stroke;
    n.opacity = source.opacity;
    n.blend = source.blend;
    n.effects = source.effects;
    for (key, value) in source.plugin_data {
        if matches!(key.as_str(), TRANSFORM | FILLS | STROKES) {
            n.plugin_data.insert(key, value);
        }
    }
    Ok(())
}

fn refresh(doc: &mut Document, frame: NodeId, incoming: NodeId, ids: BTreeMap<String, NodeId>) -> Result<()> {
    let old = index(doc, frame)?;
    if old.keys().ne(ids.keys()) {
        return Err(bad(CMD, "the linked SVG's element ids changed"));
    }
    for (key, next) in ids {
        let id = old.get(&key).copied().ok_or_else(|| bad(CMD, "missing linked SVG layer"))?;
        let source = doc.get(next)?;
        let parent_key = |n: &Node| n.parent.and_then(|p| doc.node(p)?.plugin_data.get(ELEMENT));
        if parent_key(source) != parent_key(doc.get(id)?) {
            return Err(bad(CMD, "the linked SVG's group structure changed"));
        }
        let source = source.clone();
        refresh_layer(doc.get_mut(id)?, source)?;
    }
    let size = doc.get(incoming)?.size();
    let target = doc.get_mut(frame)?;
    target.width = size.0;
    target.height = size.1;
    doc.remove(incoming)?;
    Ok(())
}

pub(super) fn import(s: &mut Session, p: &Value, bytes: &[u8], name: &str, (x, y): (f64, f64)) -> Result<Value> {
    let page = s.page()?;
    let doc = s.doc_mut()?;
    let update = get(p, "updateSvg").map(|_| crate::params::req_id(CMD, p, "updateSvg")).transpose()?;
    if let Some(frame) = update {
        if ["linkSvg", "x", "y", "center"].iter().any(|k| get(p, k).is_some()) {
            return Err(bad(CMD, "updateSvg keeps the linked frame's position and takes no linkSvg, x, y or center"));
        }
        let n = doc.get(frame)?;
        if !matches!(n.kind, NodeKind::Frame) || doc.page_of(frame) != Some(page) || n.plugin_data.get(LINK).map(String::as_str) != Some(name) {
            return Err(bad(CMD, "updateSvg needs a frame linked to this SVG name on the current page"));
        }
        if n.locked || doc.ancestors(frame).iter().any(|&a| doc.node(a).is_some_and(|p| p.locked || matches!(p.kind, NodeKind::Instance { .. }))) {
            return Err(bad(CMD, "the linked frame is locked or inside an instance"));
        }
    }
    let imported = figcraft_svg::import_linked_svg(doc, bytes, page, x, y, name).map_err(|e| EngineError::Other(e.to_string()))?;
    let ids = index(doc, imported.frame)?;
    for &id in ids.values() {
        remember_source(doc.get_mut(id)?)?;
    }
    let id = if let Some(frame) = update {
        refresh(doc, frame, imported.frame, ids)?;
        frame
    } else {
        let n = doc.get_mut(imported.frame)?;
        n.plugin_data.insert(LINK.into(), name.into());
        if boolean(p, "center").unwrap_or(false) {
            n.transform = figcraft_geom::Affine::translate(((x - n.width / 2.0).round(), (y - n.height / 2.0).round()));
        }
        imported.frame
    };
    s.set_selection(vec![id]);
    let mut out = json!({"id":id});
    if !imported.notes.is_empty() {
        out["warnings"] = json!(imported.notes);
    }
    Ok(out)
}
