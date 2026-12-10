//! Documents (gap 31): a frame holding Markdown, drawn as its headings, paragraphs, lists and code,
//! kept in step with its source, saved and reopened as it was, and exported as written.

use base64::Engine as _;
use figcraft_doc::{BoardItem, CodeLanguage, ListStyle, NodeId, NodeKind, TextData, TextDecoration};
use serde_json::{Value, json};

use crate::Session;
use crate::board::text_of;
use crate::board_tests::{id, node};
use crate::tools::{PointerEvent, PointerKind};

const SOURCE: &str =
    "# Voice\n\nWe write **plainly**, see [the kit](https://example.com/kit).\n\n1. Short\n   - Shorter\n2. Clear\n\n```rust\nfn main() {}\n```\n";

fn document(s: &mut Session, markdown: &str) -> NodeId {
    id(&s.execute("node.create", &json!({"type": "document", "x": 40, "y": 60, "markdown": markdown})).unwrap(), "id")
}

/// The document's layers, as what each one is: its text, or a code block's language and code.
fn layers(s: &Session, d: NodeId) -> Vec<(NodeId, Value)> {
    node(s, d)
        .children
        .into_iter()
        .map(|c| {
            let n = node(s, c);
            let what = match (&n.board, &n.kind) {
                (Some(BoardItem::CodeBlock { language }), _) => {
                    json!({"code": text(s, text_of(s.doc().unwrap(), c).unwrap()).characters, "language": language.id()})
                }
                (_, NodeKind::Text(td)) => json!(td.characters),
                (_, other) => json!(other.type_name()),
            };
            (c, what)
        })
        .collect()
}

fn text(s: &Session, id: NodeId) -> TextData {
    match node(s, id).kind {
        NodeKind::Text(td) => (*td).clone(),
        other => panic!("not text: {other:?}"),
    }
}

fn markdown(s: &Session, d: NodeId) -> String {
    node(s, d).markdown.unwrap().to_string()
}

#[test]
fn a_document_draws_its_headings_paragraphs_lists_and_code() {
    let mut s = Session::new();
    let d = document(&mut s, SOURCE);
    let shown: Vec<Value> = layers(&s, d).into_iter().map(|(_, v)| v).collect();
    assert_eq!(
        shown,
        vec![
            json!("Voice"),
            json!("We write plainly, see the kit."),
            json!("Short\nShorter\nClear"),
            json!({"code": "fn main() {}", "language": "rust"}),
        ]
    );
    let kids = node(&s, d).children;
    let (heading, para, list) = (text(&s, kids[0]), text(&s, kids[1]), text(&s, kids[2]));
    assert!(heading.style.font_size > para.style.font_size, "a heading is larger");
    assert!(heading.style.weight() > para.style.weight(), "and bolder");
    let link = para.runs.iter().find(|r| r.style.link.is_some()).expect("a link run");
    assert_eq!(link.style.link.as_deref(), Some("https://example.com/kit"));
    assert_eq!(link.style.decoration, TextDecoration::Underline, "a link is more than its colour");
    assert!(para.runs.iter().any(|r| r.style.weight() > para.style.weight() && r.end - r.start == "plainly".len()));
    let items: Vec<(ListStyle, u8)> = (0..3).map(|p| list.para_list(p)).map(|pl| (pl.list, pl.indent)).collect();
    assert_eq!(items, vec![(ListStyle::Numbered, 0), (ListStyle::Bulleted, 1), (ListStyle::Numbered, 0)]);
    let doc = s.doc().unwrap();
    let (outer, code) = (doc.world_bounds(d).unwrap(), doc.world_bounds(kids[3]).unwrap());
    assert!(outer.contains(code.origin()) && code.y1 < outer.y1, "the document grows to hold its blocks: {outer:?} {code:?}");
    assert!(doc.world_bounds(kids[1]).unwrap().y0 > doc.world_bounds(kids[0]).unwrap().y1, "blocks stack top to bottom");
    assert_eq!(markdown(&s, d), SOURCE);
    // A click on any of its layers picks the document.
    assert_eq!(figcraft_doc::geometry::select_target(doc, kids[1], &[], false), d);
}

#[test]
fn editing_the_source_updates_the_blocks_in_place_and_undoes_in_one_step() {
    let mut s = Session::new();
    let d = document(&mut s, "# Title\n\nFirst\n\nSecond");
    let before = layers(&s, d);
    let depth = s.undo_depth().0;
    s.execute("node.set", &json!({"id": d, "props": {"markdown": "# Title\n\nFirst, edited\n\n```\nx\n```"}})).unwrap();
    let after = layers(&s, d);
    assert_eq!(s.undo_depth().0, depth + 1);
    assert_eq!(after[0], before[0], "an unchanged block keeps its layer");
    assert_eq!(after[1].0, before[1].0, "a changed paragraph is the same layer");
    assert_eq!(after[1].1, json!("First, edited"));
    assert_eq!(after[2].1, json!({"code": "x", "language": "plainText"}));
    assert_eq!(after.len(), 3);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(layers(&s, d), before);
    // Emptied, it keeps no layers.
    s.execute("node.set", &json!({"id": d, "props": {"markdown": ""}})).unwrap();
    assert!(node(&s, d).children.is_empty());
}

#[test]
fn a_document_saves_reopens_and_exports_its_source_unchanged() {
    let dir = std::env::temp_dir().join(format!("figcraft-markdown-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("doc.figcraft").to_string_lossy().to_string();
    let md = dir.join("doc.md").to_string_lossy().to_string();
    let source = format!("{SOURCE}\r\nTrailing *spaces*  \nand ~~~ marks\n");
    let mut s = Session::new();
    let d = document(&mut s, &source);
    let drawn = layers(&s, d);
    s.execute("file.save", &json!({"path": file})).unwrap();
    let mut t = Session::empty();
    t.execute("file.open", &json!({"path": file})).unwrap();
    assert_eq!(markdown(&t, d), source);
    assert_eq!(layers(&t, d), drawn, "reopened, the document draws the same layers");
    // An edit elsewhere leaves a reopened document's layers as they are.
    t.execute("node.create", &json!({"type": "rectangle", "x": 900, "y": 0})).unwrap();
    assert_eq!(layers(&t, d), drawn);
    let r = t.execute("file.exportMarkdown", &json!({"id": d, "path": md})).unwrap();
    assert_eq!(std::fs::read(&md).unwrap(), source.as_bytes(), "{r}");
    // Without a path, from a layer inside it selected.
    t.set_selection(vec![drawn[1].0]);
    let r = t.execute("file.exportMarkdown", &json!({})).unwrap();
    let data = base64::engine::general_purpose::STANDARD.decode(r["data"].as_str().unwrap()).unwrap();
    assert_eq!(data, source.as_bytes());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn layers_go_in_a_document_only_through_its_source() {
    let mut s = Session::new();
    let d = document(&mut s, "Text");
    let r = id(&s.execute("node.create", &json!({"type": "rectangle"})).unwrap(), "id");
    assert!(s.execute("node.reparent", &json!({"ids": [r], "parent": d})).is_err());
    assert!(s.execute("node.create", &json!({"type": "rectangle", "parent": d})).is_err());
    assert!(s.execute("node.set", &json!({"id": r, "props": {"markdown": "# No"}})).is_err(), "a rectangle is no document");
    assert!(s.execute("node.create", &json!({"type": "frame", "markdown": "# No"})).is_err());
    assert!(s.execute("file.exportMarkdown", &json!({"id": r})).is_err());
    // Nor through the clipboard: paste into it, over a layer of it, or in place of one.
    s.execute("edit.copy", &json!({"ids": [r]})).unwrap();
    let inner = node(&s, d).children[0];
    assert!(s.execute("edit.paste", &json!({"parent": d})).is_err());
    s.execute("select.set", &json!({"ids": [inner]})).unwrap();
    // A plain paste with a layer of it selected goes on the page, beside it.
    let pasted = NodeId(s.execute("edit.paste", &json!({})).unwrap()["ids"][0].as_u64().unwrap());
    assert_eq!(s.doc().unwrap().node(pasted).unwrap().parent, Some(s.page().unwrap()));
    s.execute("select.set", &json!({"ids": [inner]})).unwrap();
    assert!(s.execute("edit.pasteOver", &json!({})).is_err());
    assert!(s.execute("edit.pasteReplace", &json!({"ids": [inner]})).is_err());
    assert_eq!(node(&s, d).children, vec![inner]);
    assert_eq!(s.doc().unwrap().node(r).unwrap().parent, Some(s.page().unwrap()));
}

#[test]
fn the_document_tool_places_one_and_asks_for_its_source() {
    let mut s = Session::new();
    s.execute("tool.set", &json!({"tool": "document"})).unwrap();
    s.ui_requests.clear();
    s.pointer(&PointerEvent::at(PointerKind::Down, 300.0, 200.0, 1.0)).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Up, 300.0, 200.0, 1.0)).unwrap();
    let [d] = s.selection()[..] else { panic!("one layer selected") };
    assert_eq!(markdown(&s, d), "");
    assert_eq!(s.doc().unwrap().world_bounds(d).unwrap().origin(), figcraft_geom::Point::new(300.0, 200.0));
    assert!(s.ui_requests.iter().any(|q| q.kind == "document.editSource" && q.data["id"] == json!(d)));
    assert_eq!(s.tool.tool, crate::ToolId::Move);
    // A double-click on it asks again.
    s.set_selection(vec![]);
    s.ui_requests.clear();
    s.pointer(&PointerEvent::at(PointerKind::DoubleClick, 310.0, 210.0, 1.0)).unwrap();
    assert!(s.ui_requests.iter().any(|q| q.kind == "document.editSource" && q.data["id"] == json!(d)));
    assert_eq!(s.selection(), vec![d]);
}

#[test]
fn a_fence_language_picks_the_code_highlighting() {
    let mut s = Session::new();
    let d = document(&mut s, "```py\nx = 1\n```");
    let b = node(&s, d).children[0];
    assert_eq!(node(&s, b).board, Some(BoardItem::CodeBlock { language: CodeLanguage::Python }));
    let code = text(&s, text_of(s.doc().unwrap(), b).unwrap());
    assert!(!code.runs.is_empty(), "the code is coloured");
}

#[test]
fn a_code_block_that_lost_its_code_is_made_again() {
    let mut s = Session::new();
    let d = document(&mut s, "Intro\n\n```py\nx = 1\ny = 2\n```");
    let drawn: Vec<Value> = layers(&s, d).into_iter().map(|(_, v)| v).collect();
    let b = node(&s, d).children[1];
    let code = text_of(s.doc().unwrap(), b).unwrap();
    s.execute("edit.delete", &json!({"ids": [code]})).unwrap();
    let again: Vec<Value> = layers(&s, d).into_iter().map(|(_, v)| v).collect();
    assert_eq!(again, drawn, "the source is drawn as before");
    let b = node(&s, d).children[1];
    // Its code flows in the block; only its line numbers sit apart, in the padding.
    let texts: Vec<bool> =
        node(&s, b).children.iter().map(|c| node(&s, *c)).filter(|n| n.kind.text().is_some()).map(|n| n.child_layout.absolute).collect();
    assert_eq!(texts, vec![false, true], "its code, then its line numbers");
}
