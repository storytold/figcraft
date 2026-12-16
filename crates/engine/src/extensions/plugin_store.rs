//! Data plugins keep on the document itself, apart from any layer: string keys and values per
//! plugin id, saved in the file, synced in live sessions and undone like any edit. A plugin reaches
//! only its own (the plugin call path fills in its id, [`crate::plugins`]); the limits are
//! [`figcraft_doc::plugin_store`]'s. See `docs/plugins.md`.

use serde_json::{Value, json};

use crate::cmd::CommandSpec;
use crate::{Result, Session, bad, spec};
use figcraft_doc::plugin_store::{MAX_PLUGIN_STORES, entry_refusal, plugin_store_refusal};

pub(crate) const READ: &str = "document.pluginData";
pub(crate) const WRITE: &str = "document.setPluginData";

/// Parameter `key` of `p`, which must be a string.
fn text<'a>(cmd: &str, p: &'a Value, key: &str) -> Result<&'a str> {
    p.get(key).and_then(Value::as_str).ok_or_else(|| bad(cmd, format!("`{key}` required (a string)")))
}

fn read(s: &mut Session, p: &Value) -> Result<Value> {
    let plugin = text(READ, p, "plugin")?;
    let data = s.doc()?.plugin_data.get(plugin);
    Ok(match p.get("key").filter(|k| !k.is_null()) {
        Some(_) => {
            let key = text(READ, p, "key")?;
            json!({"plugin": plugin, "key": key, "value": data.and_then(|d| d.get(key))})
        }
        None => json!({"plugin": plugin, "data": data.cloned().unwrap_or_default()}),
    })
}

fn write(s: &mut Session, p: &Value) -> Result<Value> {
    let (plugin, key) = (text(WRITE, p, "plugin")?, text(WRITE, p, "key")?);
    if plugin == crate::branches::MOVED_ASSETS {
        return Err(bad(WRITE, "figcraft.merge is reserved for file merge history"));
    }
    let value = match p.get("value") {
        Some(Value::String(v)) => Some(v.as_str()),
        Some(Value::Null) => None,
        _ => return Err(bad(WRITE, "`value` required (a string, or null to remove the key)")),
    };
    if let Some(why) = entry_refusal(plugin, key, value.unwrap_or_default()) {
        return Err(bad(WRITE, why));
    }
    let store = &s.doc()?.plugin_data;
    let mut data = store.get(plugin).cloned().unwrap_or_default();
    let changed = match value {
        Some(v) => data.insert(key.to_string(), v.to_string()).as_deref() != Some(v),
        None => data.remove(key).is_some(),
    };
    let out = json!({"plugin": plugin, "key": key, "value": value});
    // The same value again, or a key that isn't there, leaves the document (and the undo history) as it is.
    if !changed {
        return Ok(out);
    }
    if let Some(why) = plugin_store_refusal(plugin, &data) {
        return Err(bad(WRITE, why));
    }
    if !store.contains_key(plugin) && store.len() >= MAX_PLUGIN_STORES {
        return Err(bad(WRITE, format!("a document keeps data for at most {MAX_PLUGIN_STORES} plugins")));
    }
    let store = &mut s.doc_mut()?.plugin_data;
    if data.is_empty() {
        store.remove(plugin);
    } else {
        store.insert(plugin.to_string(), data);
    }
    Ok(out)
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        spec!(
            READ,
            "Read document plugin data",
            "{plugin, key?} → {plugin, data: {key: value}}, or with `key` {plugin, key, value (null: none)}: the data plugin id keeps on the document (from a plugin: its own; leave out `plugin`)",
            false,
            read
        ),
        spec!(
            WRITE,
            "Set document plugin data",
            "{plugin, key, value (string; null removes the key)} → {plugin, key, value}  one undo step; keys 1–128 characters, values up to 64 KB, 256 KB per plugin (from a plugin: its own data; leave out `plugin`)",
            true,
            write
        ),
    ]
}
