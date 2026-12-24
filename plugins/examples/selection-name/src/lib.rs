//! A read-only panel that follows the editor's current selection.

use figcraft_plugin_sdk::{Input, Result, Value, call, entry, json, show_ui};

fn run(input: Input) -> Result<Value> {
    let label = match input.selection.as_slice() {
        [] => "Nothing selected".to_string(),
        [id] => {
            let layer = call("node.get", &json!({"id": id, "fields": ["name"]}))?;
            layer["name"].as_str().unwrap_or_default().chars().filter(|c| !c.is_control()).take(1000).collect()
        }
        ids => format!("{} layers selected", ids.len()),
    };
    show_ui(&json!({"title": "Selection name", "controls": [{"type": "note", "label": label}]}))?;
    Ok(Value::Null)
}

entry!(run);
