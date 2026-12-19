//! The `export` tool's `.fig` format: advice about the written file (a fallback font for letters
//! the text's own font lacks) comes back with the data as it does with a path.

use crate::common::Client;
use serde_json::{Value, json};

fn result(r: &Value) -> Value {
    serde_json::from_str(r["content"][0]["text"].as_str().unwrap()).unwrap()
}

#[test]
fn an_inline_fig_export_keeps_the_notes_a_path_export_has() {
    let mut c = Client::new();
    let id = c.create(json!({"type": "text", "text": "Hi سلام you", "x": 0, "y": 0}));
    let dir = std::env::temp_dir().join(format!("figcraft-mcp-notes-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("notes.fig");
    let by_path = result(&c.call("export", json!({"ids": [id], "format": "fig", "path": path.to_str().unwrap()})));
    let inline = result(&c.call("export", json!({"ids": [id], "format": "fig"})));
    let _ = std::fs::remove_dir_all(&dir);
    if !by_path["notes"].is_array() {
        // No font here draws the Arabic letters, so there is no fallback to name.
        eprintln!("no fallback font on this host; skipping");
        return;
    }
    assert_eq!(inline["notes"], by_path["notes"], "{inline} / {by_path}");
    assert_eq!(inline["warnings"], by_path["warnings"], "{inline} / {by_path}");
}
