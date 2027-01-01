//! `mermaid_to_board`: a Mermaid flowchart given to the server becomes board shapes and connectors.

use serde_json::json;

use crate::common::Client;

#[test]
fn a_flowchart_becomes_shapes_joined_by_connectors_and_bad_input_is_refused() {
    let mut c = Client::new();
    // Boards only.
    assert!(c.err("mermaid_to_board", json!({"source": "graph TD\nA-->B"})).contains("board"));
    c.run("file.newBoard", json!({"name": "Flow"}));
    let r = c.ok("mermaid_to_board", json!({"source": "flowchart LR\nA[Ask] -->|yes| B{Check}\nB -- no --> C((Stop))", "x": 0, "y": 0}));
    assert_eq!(r["direction"], "right");
    assert_eq!(r["nodes"].as_object().map(|n| n.len()), Some(3));
    assert_eq!(r["connectors"].as_array().map(Vec::len), Some(2));
    let a = c.node(&r["nodes"]["A"]);
    let b = c.node(&r["nodes"]["B"]);
    assert!(b["x"].as_f64() > a["x"].as_f64(), "left to right: {a} {b}");
    let e = c.err("mermaid_to_board", json!({"source": "pie title Pets\n\"Dogs\" : 3"}));
    assert!(e.contains("only flowcharts"), "{e}");
    assert!(c.err("mermaid_to_board", json!({})).contains("source"));
}
