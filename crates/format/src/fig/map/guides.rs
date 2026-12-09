//! Ruler guides: a page's and a frame's `guides` (a component's and an instance's too), each an `Axis` (Y for a
//! horizontal guide, X for a vertical one) and an offset as the ruler reads it, a frame's in its own coordinates. The
//! shared mapper doesn't carry them (the REST API has no guides), so they go to the importer on each mapped layer under
//! [`GUIDES_FIELD`], which only the `.fig` import reads.

use std::collections::{BTreeMap, HashMap};

use figcraft_doc::Guide;
use serde_json::{Value, json};

use super::{Kv, each_mapped_layer, glass_source, node_id, origin, own_guid, warn};

/// Where a mapped layer hands its ruler guides to the importer (not a field of the format).
pub(crate) const GUIDES_FIELD: &str = "figcraftGuides";
/// Most ruler guides read on one layer: as many as the editor lets a page or frame hold (`guide.add`), so every
/// document FigCraft writes comes back whole. A file with more is hostile or broken; the rest are skipped with a note.
pub(crate) const MAX_GUIDES: usize = 10_000;

/// Copy each record's ruler guides onto its mapped layers. An expanded copy shows its component layer's guides, unless
/// an instance it is in overrides them (the outermost one wins, as for any override); an instance shows its own
/// override, else its own record's guides, else its main's. Guides whose axis or offset can't be read are skipped. The
/// cached library branches are covered too: a library component keeps its guides as a local one does. Layers that had
/// more than [`MAX_GUIDES`] are noted in `warnings`.
pub(super) fn ruler_guides(msg: &Kv, json: &mut Value, warnings: &mut Vec<String>) {
    // Each record's own guides, and the main it is an instance of.
    let mut own: HashMap<String, &Kv> = HashMap::new();
    let mut mains: HashMap<String, String> = HashMap::new();
    // An instance's `guides` override on a layer of its copy (its root too, addressed by its main's guid), under that
    // copy's expanded id. An empty list counts: the override took the main's guides away.
    let mut rows: BTreeMap<String, &Kv> = BTreeMap::new();
    for n in msg.get("nodeChanges").map(Kv::list).unwrap_or_default() {
        let Some(id) = node_id(n) else { continue };
        if let Some(main) = n.get("symbolData").and_then(|d| d.get("symbolID")).and_then(origin) {
            mains.insert(id.clone(), main);
        }
        for row in n.get("symbolData").and_then(|d| d.get("symbolOverrides")).map(Kv::list).unwrap_or_default() {
            let Some(guides) = row.get("guides") else { continue };
            let path: Option<Vec<String>> =
                row.get("guidPath").and_then(|p| p.get("guids")).map(Kv::list).unwrap_or_default().iter().map(origin).collect();
            if let Some(path) = path.filter(|p| !p.is_empty()) {
                rows.insert(format!("I{id};{}", path.join(";")), guides);
            }
        }
        if let Some(guides) = n.get("guides") {
            own.insert(id, guides);
        }
    }
    if own.is_empty() && rows.is_empty() {
        return;
    }
    let mut capped = 0;
    each_mapped_layer(json, &mut |layer| {
        let Some(id) = layer.get("id").and_then(Value::as_str) else { return };
        let instance = layer.get("type").and_then(Value::as_str) == Some("INSTANCE");
        // The main this instance shows: the one the mapper resolved (after swaps), else the file's.
        let main = instance
            .then(|| layer.get("componentId").and_then(Value::as_str).map(|m| own_guid(m).to_string()).or_else(|| mains.get(own_guid(id)).cloned()))
            .flatten();
        let root_row = main.as_deref().and_then(|m| {
            let key = if id.starts_with('I') { format!("{id};{m}") } else { format!("I{id};{m}") };
            glass_source(&rows, &key)
        });
        let Some(guides) = glass_source(&rows, id).or(root_row).or_else(|| own.get(own_guid(id))).or_else(|| main.and_then(|m| own.get(&m))) else {
            return;
        };
        let (list, more) = read(guides);
        capped += usize::from(more);
        if let Some(object) = layer.as_object_mut().filter(|_| !list.is_empty()) {
            let list: Vec<Value> = list.iter().map(|g| json!({"vertical": g.vertical, "offset": g.offset})).collect();
            object.insert(GUIDES_FIELD.to_string(), Value::Array(list));
        }
    });
    // The number is MAX_GUIDES: the note is a key of the UI's catalogs, so it is written out.
    warn("ruler guides past 10000 on one layer were skipped", capped, warnings);
}

/// The guides of a record's `guides` list, at most [`MAX_GUIDES`], and whether it held more. A guide without an X or Y
/// axis or a finite offset is skipped.
fn read(guides: &Kv) -> (Vec<Guide>, bool) {
    let mut out = Vec::new();
    for g in guides.list() {
        let vertical = match g.get("axis").and_then(Kv::str) {
            Some("X") => true,
            Some("Y") => false,
            _ => continue,
        };
        let Some(offset) = g.get("offset").and_then(Kv::f64).filter(|o| o.is_finite()) else { continue };
        if out.len() == MAX_GUIDES {
            return (out, true);
        }
        out.push(Guide { vertical, offset });
    }
    (out, false)
}

/// The ruler guides [`ruler_guides`] left on mapped layer `j`, checked again: at most [`MAX_GUIDES`], each with a
/// finite offset.
pub(crate) fn layer_guides(j: &Value) -> Vec<Guide> {
    let list = j.get(GUIDES_FIELD).and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    list.iter()
        .filter_map(|g| {
            let vertical = g.get("vertical")?.as_bool()?;
            let offset = g.get("offset")?.as_f64().filter(|o| o.is_finite())?;
            Some(Guide { vertical, offset })
        })
        .take(MAX_GUIDES)
        .collect()
}
