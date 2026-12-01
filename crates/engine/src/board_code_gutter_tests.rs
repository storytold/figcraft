//! A code block's line numbers (#2237): a gutter left of the code numbers its lines, level with
//! them, a wrapped line taking one number, and follows every edit, resize and undo.

use figcraft_color::Paint;
use figcraft_doc::{CODE_GUTTER, NodeId, NodeKind};
use figcraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;
use crate::board::text_of;
use crate::board_tests::{board, id, node};

fn bx(s: &Session, id: NodeId) -> Rect {
    s.doc().unwrap().world_bounds(id).unwrap()
}

/// `board.codeBlock` with `p`: the block and its code.
fn block(s: &mut Session, p: Value) -> (NodeId, NodeId) {
    let out = s.execute("board.codeBlock", &p).unwrap();
    (id(&out, "id"), id(&out, "text"))
}

/// The block's gutter and what it reads.
fn gutter(s: &Session, block: NodeId) -> (NodeId, String) {
    let code = text_of(s.doc().unwrap(), block).unwrap();
    let g = node(s, block).children.into_iter().find(|c| *c != code).expect("a gutter");
    match &node(s, g).kind {
        NodeKind::Text(td) => (g, td.characters.clone()),
        other => panic!("not text: {other:?}"),
    }
}

/// How many rows the code lays out in.
fn rows(s: &Session, code: NodeId) -> usize {
    figcraft_text::layout_node(&node(s, code)).map_or(0, |(l, _)| l.lines.len())
}

#[test]
fn a_block_numbers_its_lines_left_of_the_code_and_follows_edits() {
    let mut s = board();
    let (f, t) = block(&mut s, json!({"x": 100, "y": 200, "text": "let a = 1;\nlet b = 2;\nlet c = 3;"}));
    let (g, numbers) = gutter(&s, f);
    assert_eq!(numbers, "1\n2\n3");
    assert_eq!(text_of(s.doc().unwrap(), f), Some(t), "typing still goes in the code");
    let (gr, tr, fr) = (bx(&s, g), bx(&s, t), bx(&s, f));
    assert!(gr.x0 >= fr.x0 && gr.x1 < tr.x0, "in the panel, left of the code: {gr:?} {tr:?}");
    assert_eq!(gr.y0, tr.y0, "level with the code");
    assert_eq!(node(&s, g).fills, vec![Paint::solid(CODE_GUTTER)]);
    assert_eq!(fr.height(), 128.0, "the numbers take no room of their own");
    let depth = s.undo_depth().0;
    s.execute("text.set", &json!({"id": t, "characters": "a\nb\nc\nd\ne"})).unwrap();
    assert_eq!(gutter(&s, f).1, "1\n2\n3\n4\n5");
    assert_eq!(s.undo_depth().0, depth + 1, "the numbers come with the edit");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(gutter(&s, f).1, "1\n2\n3");
    // An empty block still shows its first line's number.
    let (e, _) = block(&mut s, json!({"x": 100, "y": 600}));
    assert_eq!(gutter(&s, e).1, "1");
}

#[test]
fn the_numbers_never_come_before_the_code() {
    let mut s = board();
    let (f, t) = block(&mut s, json!({"x": 0, "y": 0, "text": "a\nb"}));
    let (g, _) = gutter(&s, f);
    // Sent to the back of the block, they go back behind the code, which typing still finds.
    s.execute("arrange.back", &json!({"ids": [g]})).unwrap();
    assert_eq!(node(&s, f).children, vec![t, g]);
    assert_eq!(text_of(s.doc().unwrap(), f), Some(t));
    assert!(matches!(&node(&s, t).kind, NodeKind::Text(td) if td.characters == "a\nb"), "the code is untouched");
}

#[test]
fn a_wrapped_line_takes_one_number_and_a_wider_block_renumbers() {
    let mut s = board();
    let long = "x ".repeat(120);
    let (f, t) = block(&mut s, json!({"x": 0, "y": 0, "width": 210, "text": format!("{long}\nend")}));
    let n = rows(&s, t);
    // Only where the machine's fonts wrap the long line (they always do with a font installed).
    if n > 2 {
        let numbers = gutter(&s, f).1;
        assert_eq!(numbers.split('\n').count(), n, "a row per row of code");
        assert!(numbers.starts_with("1\n\n") && numbers.ends_with("\n2"), "{numbers:?}");
    }
    s.execute("node.set", &json!({"ids": [f], "props": {"width": 4000}})).unwrap();
    assert_eq!(rows(&s, t), 2);
    assert_eq!(gutter(&s, f).1, "1\n2");
}
