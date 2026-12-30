//! Data plugins keep on the document itself (`document.setPluginData`): string keys and values,
//! kept apart per plugin id so one plugin can't read or overwrite another's. Layers keep their own
//! (`Node::plugin_data`).

use std::collections::BTreeMap;

/// Keys and values by plugin id.
pub type PluginStore = BTreeMap<String, BTreeMap<String, String>>;

/// Longest plugin id and key, in characters.
pub const MAX_PLUGIN_KEY: usize = 128;
/// Largest value, in bytes.
pub const MAX_PLUGIN_VALUE: usize = 64 * 1024;
/// Most one plugin may keep (its keys and values), in bytes.
pub const MAX_PLUGIN_STORE: usize = 256 * 1024;
/// Most plugins with data in one document.
pub const MAX_PLUGIN_STORES: usize = 256;

/// Why `name` can't be a plugin id or key: empty, too long, or with control characters.
fn bad_name(what: &str, name: &str) -> Option<String> {
    (name.is_empty() || name.chars().count() > MAX_PLUGIN_KEY || name.chars().any(char::is_control))
        .then(|| format!("a {what} must be 1–{MAX_PLUGIN_KEY} characters without control characters"))
}

/// Why plugin `id` can't keep `key` = `value` on its own (the plugin's total aside).
pub fn entry_refusal(id: &str, key: &str, value: &str) -> Option<String> {
    bad_name("plugin id", id)
        .or_else(|| bad_name("key", key))
        .or_else(|| (value.len() > MAX_PLUGIN_VALUE).then(|| format!("a value is limited to {} KB", MAX_PLUGIN_VALUE / 1024)))
}

/// What one plugin's data weighs against [`MAX_PLUGIN_STORE`]: its keys and values, in bytes.
pub fn store_bytes(data: &BTreeMap<String, String>) -> usize {
    data.iter().fold(0usize, |a, (k, v)| a.saturating_add(k.len()).saturating_add(v.len()))
}

/// The refusal when one plugin's data would weigh `bytes`.
pub fn over_store(bytes: usize) -> Option<String> {
    (bytes > MAX_PLUGIN_STORE).then(|| format!("a plugin's data in a document is limited to {} KB", MAX_PLUGIN_STORE / 1024))
}

/// Why plugin `id` can't keep `data`, if it can't.
pub fn plugin_store_refusal(id: &str, data: &BTreeMap<String, String>) -> Option<String> {
    data.iter().find_map(|(k, v)| entry_refusal(id, k, v)).or_else(|| bad_name("plugin id", id)).or_else(|| over_store(store_bytes(data)))
}

/// Drop from `store` the plugins whose data breaks the limits (or is empty), and those past
/// [`MAX_PLUGIN_STORES`] (what a file edited by hand may hold); whether any was dropped.
pub fn clamp_store(store: &mut PluginStore) -> bool {
    let before = store.len();
    store.retain(|id, data| !data.is_empty() && plugin_store_refusal(id, data).is_none());
    while store.len() > MAX_PLUGIN_STORES {
        store.pop_last();
    }
    store.len() != before
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn junk_and_oversized_stores_are_clamped_away() {
        let ok = BTreeMap::from([("k".to_string(), "v".to_string())]);
        let mut store = PluginStore::from([("a.b".into(), ok.clone())]);
        assert!(!clamp_store(&mut store.clone()));
        store.insert("bad\u{7}".into(), ok.clone());
        store.insert("a.c".into(), BTreeMap::from([("".into(), "v".into())]));
        store.insert("big".into(), BTreeMap::from([("k".into(), "x".repeat(MAX_PLUGIN_VALUE + 1))]));
        let many: BTreeMap<String, String> = (0..5).map(|i| (format!("k{i}"), "x".repeat(MAX_PLUGIN_VALUE))).collect();
        store.insert("full".into(), many);
        store.insert("empty".into(), BTreeMap::new());
        for i in 0..MAX_PLUGIN_STORES {
            store.insert(format!("z{i}"), ok.clone());
        }
        assert!(clamp_store(&mut store));
        assert_eq!(store.len(), MAX_PLUGIN_STORES);
        assert!(store.contains_key("a.b") && !store.keys().any(|k| ["bad\u{7}", "a.c", "big", "full", "empty"].contains(&k.as_str())));
    }
}
