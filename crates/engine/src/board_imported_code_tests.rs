//! #1808: a code block read from a whiteboard file comes in as plain code with no line numbers;
//! once opened it is coloured by its language and numbered, as one made here.

use figcraft_doc::{NodeId, NodeKind};
use serde_json::json;

use crate::board::text_of;
use crate::board_tests::{board, id};

/// The code's runs and the block's other texts (its line numbers).
fn colours_and_gutter(doc: &figcraft_doc::Document, block: NodeId) -> (usize, usize) {
    let code = text_of(doc, block).unwrap();
    let runs = match &doc.node(code).unwrap().kind {
        NodeKind::Text(td) => td.runs.len(),
        _ => 0,
    };
    let gutters = doc.node(block).unwrap().children.iter().filter(|c| **c != code).count();
    (runs, gutters)
}

#[test]
fn an_imported_code_block_is_coloured_and_numbered_on_open() {
    let mut s = board();
    let out = s.execute("board.codeBlock", &json!({"language": "python", "text": "def f():\n    return 1"})).unwrap();
    let block = id(&out, "id");
    let mut doc = s.doc().unwrap().clone();
    assert!(colours_and_gutter(&doc, block).0 > 0 && colours_and_gutter(&doc, block).1 == 1, "made here: coloured and numbered");
    // As the file importer leaves it: plain code, no line numbers.
    let code = text_of(&doc, block).unwrap();
    for c in doc.node(block).unwrap().children.clone() {
        if c != code {
            doc.remove(c).unwrap();
        }
    }
    if let Some(NodeKind::Text(td)) = doc.node_mut(code).map(|n| &mut n.kind) {
        td.runs.clear();
    }
    assert_eq!(colours_and_gutter(&doc, block), (0, 0));
    crate::board::settle_imported(&mut doc);
    let (runs, gutters) = colours_and_gutter(&doc, block);
    assert!(runs > 0, "coloured by its language");
    assert_eq!(gutters, 1, "its lines numbered");
}
