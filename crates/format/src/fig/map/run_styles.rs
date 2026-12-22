//! Carry shared style references on text override rows through the shared mapper.
//! The mapper expands instances and scales row lengths, but only maps inline row properties.

use std::collections::HashMap;

use super::{Kv, Value, each_mapped_layer, node_id, origin};

#[derive(Default)]
struct Definitions<'s> {
    lengths: HashMap<String, Vec<(&'s str, Kv<'s>)>>,
    assets: HashMap<String, HashMap<String, String>>,
}

impl Definitions<'_> {
    fn link(&self, row: &Kv, key: &str, legacy: &str) -> Option<String> {
        let Some(link) = row.get(key) else { return row.get(legacy).and_then(origin) };
        let guid = link.get("guid").and_then(origin);
        if guid.as_ref().is_some_and(|id| self.lengths.contains_key(id)) {
            return guid;
        }
        if let Some(asset) = link.get("assetRef")
            && let Some(versions) = asset.get("key").and_then(Kv::str).and_then(|key| self.assets.get(key))
        {
            let found = match asset.get("version").and_then(Kv::str) {
                Some(v) => versions.get(v),
                None => versions.get("").or_else(|| (versions.len() == 1).then(|| versions.values().next()).flatten()),
            };
            if found.is_some() {
                return found.cloned();
            }
        }
        guid.is_none().then(|| row.get(legacy).and_then(origin)).flatten()
    }
}

type Links = HashMap<String, Value>;

/// Give linked rows ids outside the wire format's u32 range. The same local row number in
/// another text (including an instance override) can name entirely different styles.
pub(super) fn prepare(msg: &mut Kv) -> Links {
    let mut defs = Definitions::default();
    for n in msg.get("nodeChanges").map(Kv::list).unwrap_or_default() {
        let Some(kind @ ("TEXT" | "FILL")) = n.get("styleType").and_then(Kv::str) else { continue };
        if ["isSoftDeleted", "isSoftDeletedStyle"].iter().any(|k| n.get(k).and_then(Kv::bool) == Some(true)) {
            continue;
        }
        let Some(id) = node_id(n) else { continue };
        if let Some(key) = n.get("key").and_then(Kv::str).filter(|s| !s.is_empty()) {
            let version = n.get("version").and_then(Kv::str).unwrap_or_default();
            defs.assets.entry(key.into()).or_default().insert(version.into(), id.clone());
        }
        let mut lengths = Vec::new();
        if kind == "TEXT" {
            // Put lengths on the source row so scaled instances go through the same
            // conversion as inline values, including pixel vs percentage spacing.
            if let Some(Kv::Float(size)) = n.get("fontSize") {
                lengths.push(("fontSize", Kv::Float(*size)));
            }
            for field in ["lineHeight", "letterSpacing"] {
                if let Some(number) = n.get(field)
                    && let (Some(&Kv::Float(value)), Some(&Kv::Enum(units))) = (number.get("value"), number.get("units"))
                {
                    lengths.push((field, Kv::Object(vec![("value", Kv::Float(value)), ("units", Kv::Enum(units))])));
                }
            }
        }
        defs.lengths.insert(id, lengths);
    }
    let mut links = Links::new();
    if defs.lengths.is_empty() {
        return links;
    }
    let mut pending = vec![msg];
    while let Some(v) = pending.pop() {
        match v {
            Kv::Object(fields) => {
                if fields.iter().any(|(k, _)| *k == "characterStyleIDs") {
                    prepare_table(fields, &defs, &mut links);
                }
                pending
                    .extend(fields.iter_mut().filter(|(k, _)| !matches!(*k, "blobs" | "characterStyleIDs" | "styleOverrideTable")).map(|(_, v)| v));
            }
            Kv::Array(items) => pending.extend(items),
            _ => {}
        }
    }
    links
}

fn prepare_table<'s>(fields: &mut [(&'s str, Kv<'s>)], defs: &Definitions<'s>, links: &mut Links) {
    let Some((_, Kv::Array(rows))) = fields.iter_mut().find(|(k, _)| *k == "styleOverrideTable") else { return };
    let mut remap = HashMap::new();
    for row in rows {
        let mut refs = serde_json::Map::new();
        for (slot, key, legacy) in [("text", "styleIdForText", "inheritTextStyleID"), ("fill", "styleIdForFill", "inheritFillStyleID")] {
            if row.get(key).is_some() || row.get(legacy).is_some() {
                refs.insert(slot.into(), Value::from(defs.link(row, key, legacy)));
            }
        }
        if refs.is_empty() {
            continue;
        }
        let Kv::Object(props) = row else { continue };
        let Some((_, Kv::Uint(id))) = props.iter_mut().find(|(k, _)| *k == "styleID") else { continue };
        if *id == 0 {
            continue;
        }
        let global = u64::from(u32::MAX) + 1 + links.len() as u64;
        remap.insert(*id, global);
        *id = global;
        if let Some(lengths) = refs.get("text").and_then(Value::as_str).and_then(|id| defs.lengths.get(id)) {
            for (key, v) in lengths {
                if !props.iter().any(|(k, _)| k == key) {
                    props.push((key, v.clone()));
                }
            }
        }
        links.insert(global.to_string(), Value::Object(refs));
    }
    if !remap.is_empty()
        && let Some((_, Kv::Array(ids))) = fields.iter_mut().find(|(k, _)| *k == "characterStyleIDs")
    {
        for value in ids {
            if let Kv::Uint(id) = value
                && let Some(mapped) = remap.get(id)
            {
                *id = *mapped;
            }
        }
    }
}

pub(super) fn restore(json: &mut Value, links: &Links) {
    if links.is_empty() {
        return;
    }
    each_mapped_layer(json, &mut |layer| {
        if let Some(table) = layer.get_mut("styleOverrideTable").and_then(Value::as_object_mut) {
            for (id, row) in table {
                if let Some(refs) = links.get(id) {
                    row["_figRunStyles"] = refs.clone();
                }
            }
        }
    });
}
