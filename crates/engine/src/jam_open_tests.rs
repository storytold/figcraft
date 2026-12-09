//! FigJam `.jam` files (#1342) open and import like `.fig` files: File ▸ Open (`file.open`), the
//! command line (the same command) and File ▸ Import / drag and drop (`file.import`). The file is
//! made here from our own `.fig` export with the canvas header FigJam writes (`fig-jam.`).

use std::io::{Read, Write};

use serde_json::json;

use crate::Session;

/// A `.jam` holding one page with a rectangle named `Card`, written to a temporary file.
fn jam_file(tag: &str) -> std::path::PathBuf {
    let mut doc = figcraft_doc::Document::new("Synthetic board");
    let page = doc.first_page().unwrap();
    doc.create(page, figcraft_doc::NodeKind::Rectangle, "Card", 10.0, 10.0, 80.0, 40.0).unwrap();
    let (fig, _) = figcraft_format::fig::export(&doc, None).unwrap();
    let mut from = zip::ZipArchive::new(std::io::Cursor::new(fig)).unwrap();
    let mut to = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for i in 0..from.len() {
        let mut member = from.by_index(i).unwrap();
        let mut bytes = Vec::new();
        member.read_to_end(&mut bytes).unwrap();
        if member.name().expect("ZIP member name") == "canvas.fig" {
            assert!(bytes.starts_with(b"fig-kiwi"));
            bytes.splice(..8, *b"fig-jam.");
        }
        to.start_file(member.name().expect("ZIP member name"), zip::write::SimpleFileOptions::default()).unwrap();
        to.write_all(&bytes).unwrap();
    }
    let path = std::env::temp_dir().join(format!("figcraft-jam-{tag}-{}.jam", std::process::id()));
    std::fs::write(&path, to.finish().unwrap().into_inner()).unwrap();
    path
}

fn cards(s: &Session) -> usize {
    s.doc().unwrap().nodes().filter(|n| n.name == "Card").count()
}

#[test]
fn a_jam_file_opens_and_imports_like_a_fig() {
    let path = jam_file("open");
    let mut s = Session::new();
    s.execute("file.open", &json!({"path": path})).unwrap();
    assert_eq!(cards(&s), 1, "opened");
    assert!(crate::board::is_board(s.doc().unwrap()), "a whiteboard opens as a board");
    // Imported into a design file, it adds its pages to it (not an image of its bytes), which
    // stays a design file.
    s.execute("doc.switch", &json!({"index": 0})).unwrap();
    let before = s.doc().unwrap().pages.len();
    s.execute("file.import", &json!({"path": path})).unwrap();
    assert_eq!(s.doc().unwrap().pages.len(), before + 1);
    assert_eq!(cards(&s), 1);
    assert!(!crate::board::is_board(s.doc().unwrap()));
    std::fs::remove_file(path).unwrap();
}

/// What a board object is in a file: its board item, its size, its colour (a sticky's own, a
/// shape's outline's), its text and text size, for a shape its outline's line colour and weight, and
/// its corner radii.
type BoardObject = (figcraft_doc::BoardItem, (f64, f64), Option<[u8; 4]>, String, Option<([u8; 4], f64)>, [f64; 4]);

/// The board objects on the first page of `s`'s file, in order.
fn board_objects(s: &Session) -> Vec<BoardObject> {
    let doc = s.doc().unwrap();
    let page = doc.node(doc.pages[0]).unwrap();
    let colour = |n: &figcraft_doc::Node| n.fills.iter().find_map(figcraft_doc::color::Paint::solid_color).map(|c| c.to_rgba8());
    page.children
        .iter()
        .filter_map(|c| doc.node(*c))
        .filter_map(|n| {
            let mut item = n.board.clone()?;
            let kids: Vec<_> = n.children.iter().filter_map(|c| doc.node(*c)).collect();
            let text = kids.iter().find_map(|k| k.kind.text()).map(|t| format!("{} at {}", t.characters, t.style.font_size)).unwrap_or_default();
            let (fill, line) = match &mut item {
                figcraft_doc::BoardItem::Shape { fit, .. } => {
                    // How a shape last fitted its text is FigCraft's own record, not the file's.
                    *fit = Default::default();
                    let outline = kids.iter().find(|k| matches!(k.kind, figcraft_doc::NodeKind::Vector { .. })).unwrap();
                    let stroke =
                        outline.strokes.iter().find_map(figcraft_doc::color::Paint::solid_color).map(|c| (c.to_rgba8(), outline.stroke.weight));
                    (colour(outline), stroke)
                }
                _ => (colour(n), None),
            };
            let size = ((n.width * 100.0).round() / 100.0, (n.height * 100.0).round() / 100.0);
            Some((item, size, fill, text, line, n.corners.radii))
        })
        .collect()
}

/// #146: a board of stickies and shapes with text exports as a `.jam` that opens again as a board
/// with the same native stickies and shapes: their colours, text, authors, kinds and sizes.
#[test]
fn a_board_of_stickies_and_shapes_exports_as_a_jam_that_opens_the_same() {
    let mut s = crate::board_tests::board();
    // Notes of only spaces or line breaks keep their characters too.
    let stickies =
        [("yellow", "First idea", "Ada"), ("#A6E1FF", "Olá\nSecond", "Grace"), ("pink", "", ""), ("green", "  ", "Ada"), ("violet", "\n\n", "")];
    for (i, (color, text, author)) in stickies.iter().enumerate() {
        let author = if author.is_empty() { json!(false) } else { json!(author) };
        let size = [16, 40, 24, 16, 24][i];
        s.execute("board.sticky", &json!({"x": i as f64 * 300.0, "y": 0, "color": color, "text": text, "author": author, "fontSize": size})).unwrap();
    }
    for (i, shape) in figcraft_doc::BoardShape::ALL.iter().enumerate() {
        let (x, y) = ((i % 6) as f64 * 250.0, 400.0 + (i / 6) as f64 * 250.0);
        let color = ["green", "#FFC2A6", "violet"][i % 3];
        let (w, h) = (120.0 + i as f64 * 3.0, 100.0 + i as f64 * 2.0);
        let text = if i % 5 == 4 { ["", "  ", "\n\n"][i / 5 % 3].to_string() } else { format!("{} {i}", shape.id()) };
        s.execute("board.shape", &json!({"shape": shape.id(), "x": x, "y": y, "width": w, "height": h, "color": color, "text": text})).unwrap();
    }
    let before = board_objects(&s);
    assert_eq!(before.len(), 5 + 30);
    for blank in ["  ", "\n\n"] {
        let sticky = |o: &&BoardObject| matches!(o.0, figcraft_doc::BoardItem::Sticky { .. });
        let blanks: Vec<_> = before.iter().filter(|o| o.3.starts_with(&format!("{blank} at "))).collect();
        assert!(blanks.iter().any(sticky) && !blanks.iter().all(sticky), "a blank note and label {blank:?}: {before:?}");
    }
    assert!(before.iter().any(|o| matches!(o.0, figcraft_doc::BoardItem::Sticky { .. }) && o.5[0] > 0.0), "stickies have round corners");

    let path = std::env::temp_dir().join(format!("figcraft-jam-export-{}.jam", std::process::id()));
    let out = s.execute("file.export", &json!({"format": "jam", "path": path})).unwrap();
    assert_eq!(out["format"], "jam");
    assert_eq!(out["warnings"], json!([]), "stickies and shapes leave nothing out");
    let mut opened = Session::new();
    opened.execute("file.open", &json!({"path": path})).unwrap();
    assert!(crate::board::is_board(opened.doc().unwrap()), "the .jam opens as a board");
    let after = board_objects(&opened);
    assert_eq!(after.len(), before.len());
    for (a, b) in before.iter().zip(&after) {
        assert_eq!(a, b);
    }
    // Without a path the file comes back as data.
    let data = s.execute("file.export", &json!({"format": "jam"})).unwrap();
    assert_eq!(data["format"], "jam");
    assert!(data["data"].as_str().is_some_and(|d| !d.is_empty()));
    std::fs::remove_file(path).unwrap();
}

/// A design file isn't a whiteboard: it doesn't export as `.jam`.
#[test]
fn a_design_file_is_refused_as_a_jam() {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let err = s.execute("file.export", &json!({"format": "jam"})).unwrap_err().to_string();
    assert!(err.contains("only a board exports as .jam"), "{err}");
}

/// The warnings of a `.jam` export of `s`'s file.
fn jam_warnings(s: &mut Session) -> Vec<String> {
    let out = s.execute("file.export", &json!({"format": "jam"})).unwrap();
    serde_json::from_value(out["warnings"].clone()).unwrap()
}

/// Board objects the `.jam` export doesn't map yet are written as their plain layers, each object
/// with a warning of its own naming it.
#[test]
fn board_objects_not_mapped_yet_are_plain_layers_with_a_warning_each() {
    use crate::board_tests::id;
    let mut s = crate::board_tests::board();
    let a = id(&s.execute("board.shape", &json!({"x": 0, "y": 0, "width": 100, "height": 100})).unwrap(), "id");
    let b = id(&s.execute("board.shape", &json!({"x": 300, "y": 0, "width": 100, "height": 100})).unwrap(), "id");
    let lines = [
        id(&s.execute("board.connector", &json!({"from": a, "to": b})).unwrap(), "id"),
        id(&s.execute("board.connector", &json!({"from": b, "to": a, "style": "straight"})).unwrap(), "id"),
    ];
    let blocks = [
        id(&s.execute("board.codeBlock", &json!({"x": 0, "y": 300, "text": "let x = 1;"})).unwrap(), "id"),
        id(&s.execute("board.codeBlock", &json!({"x": 700, "y": 300, "text": "let y = 2;"})).unwrap(), "id"),
    ];
    let warnings = jam_warnings(&mut s);
    for (ids, what) in [(lines, "board connector"), (blocks, "code block")] {
        for i in ids {
            let mine = format!("(layer {})", i.0);
            assert!(warnings.iter().any(|w| w.starts_with(what) && w.contains(&mine) && w.contains("written as a plain")), "{i:?}: {warnings:?}");
        }
    }
    let objects = warnings.iter().filter(|w| w.contains("(layer ")).count();
    assert_eq!(objects, 4, "one each, and the shapes map: {warnings:?}");
}

/// An ink stroke has no FigJam record here yet: it is written as a plain vector with a warning
/// naming it, so a strict export refuses the file.
#[test]
fn an_ink_stroke_is_a_plain_vector_with_a_warning() {
    let mut s = crate::board_tests::board();
    s.execute("tool.set", &json!({"tool": "marker"})).unwrap();
    for (k, x) in [(crate::PointerKind::Down, 0.0), (crate::PointerKind::Move, 100.0), (crate::PointerKind::Up, 200.0)] {
        s.pointer(&crate::PointerEvent::at(k, x, 50.0, 1.0)).unwrap();
    }
    let doc = s.doc().unwrap();
    let ink = doc.nodes().find(|n| n.board == Some(figcraft_doc::BoardItem::Ink)).map(|n| n.id).expect("a stroke");
    let warnings = jam_warnings(&mut s);
    let mine = format!("(layer {})", ink.0);
    assert!(warnings.iter().any(|w| w.starts_with("ink stroke") && w.contains(&mine) && w.contains("plain vector")), "{warnings:?}");
}

/// A sticky or shape holding a layer the FigJam record has no room for keeps that layer: it is
/// written as a plain frame with its layers, with a warning naming it.
#[test]
fn a_sticky_or_shape_with_a_layer_of_its_own_stays_a_frame_with_a_warning() {
    use crate::board_tests::id;
    let mut s = crate::board_tests::board();
    let sticky = id(&s.execute("board.sticky", &json!({"x": 0, "y": 0, "text": "Idea"})).unwrap(), "id");
    let shape = id(&s.execute("board.shape", &json!({"x": 400, "y": 0, "width": 100, "height": 100, "text": "Step"})).unwrap(), "id");
    let plain = id(&s.execute("board.sticky", &json!({"x": 0, "y": 400, "text": "Plain"})).unwrap(), "id");
    for (owner, name) in [(sticky, "Extra in sticky"), (shape, "Extra in shape")] {
        let made = s.execute("node.create", &json!({"type": "rectangle", "parent": owner, "x": 4, "y": 4, "width": 8, "height": 8})).unwrap();
        let rect = id(&made, "id");
        s.execute("node.set", &json!({"id": rect, "props": {"name": name}})).unwrap();
    }
    let warnings = jam_warnings(&mut s);
    for (owner, what) in [(sticky, "sticky"), (shape, "shape with text")] {
        let mine = format!("(layer {})", owner.0);
        assert!(warnings.iter().any(|w| w.starts_with(what) && w.contains(&mine) && w.contains("plain frame")), "{owner:?}: {warnings:?}");
    }
    assert!(!warnings.iter().any(|w| w.contains(&format!("(layer {})", plain.0))), "an ordinary sticky maps: {warnings:?}");

    let path = std::env::temp_dir().join(format!("figcraft-jam-extra-{}.jam", std::process::id()));
    s.execute("file.export", &json!({"format": "jam", "path": path})).unwrap();
    let mut opened = Session::new();
    opened.execute("file.open", &json!({"path": path})).unwrap();
    let doc = opened.doc().unwrap();
    for name in ["Extra in sticky", "Extra in shape"] {
        assert!(doc.nodes().any(|n| n.name == name), "{name} kept");
    }
    assert!(doc.nodes().any(|n| matches!(n.board, Some(figcraft_doc::BoardItem::Sticky { .. }))), "the ordinary sticky is native");
    std::fs::remove_file(path).unwrap();
}

/// A second text put into a sticky isn't its author: a sticky without an author holding one, or one
/// whose second text isn't its author's line, stays a frame with its texts and a warning, and
/// opens again without an author made up from that text.
#[test]
fn a_sticky_with_a_text_that_isnt_its_author_stays_a_frame() {
    use crate::board_tests::id;
    let mut s = crate::board_tests::board();
    let lone = id(&s.execute("board.sticky", &json!({"x": 0, "y": 0, "text": "Idea", "author": false})).unwrap(), "id");
    let signed = id(&s.execute("board.sticky", &json!({"x": 300, "y": 0, "text": "Plan", "author": "Ada"})).unwrap(), "id");
    let made = s.execute("node.create", &json!({"type": "text", "text": "Not an author", "parent": lone})).unwrap();
    s.execute("node.set", &json!({"id": id(&made, "id"), "props": {"name": "Extra text"}})).unwrap();
    let ada = s.doc().unwrap().node(signed).unwrap().children[1];
    s.execute("node.set", &json!({"id": ada, "props": {"characters": "Someone else"}})).unwrap();
    assert_eq!(s.doc().unwrap().node(ada).unwrap().kind.text().unwrap().characters, "Someone else");
    let warnings = jam_warnings(&mut s);
    for owner in [lone, signed] {
        let mine = format!("sticky \"Sticky\" (layer {})", owner.0);
        assert!(warnings.iter().any(|w| w.starts_with(&mine) && w.contains("plain frame")), "{owner:?}: {warnings:?}");
    }

    let path = std::env::temp_dir().join(format!("figcraft-jam-texts-{}.jam", std::process::id()));
    s.execute("file.export", &json!({"format": "jam", "path": path})).unwrap();
    let mut opened = Session::new();
    opened.execute("file.open", &json!({"path": path})).unwrap();
    let doc = opened.doc().unwrap();
    let texts: Vec<_> = doc.nodes().filter_map(|n| n.kind.text()).map(|t| t.characters.clone()).collect();
    for kept in ["Idea", "Not an author", "Plan", "Someone else"] {
        assert!(texts.iter().any(|t| t == kept), "{kept} kept: {texts:?}");
    }
    assert!(
        !doc.nodes()
            .any(|n| matches!(&n.board, Some(figcraft_doc::BoardItem::Sticky { author }) if author == "Not an author" || author == "Someone else")),
        "no author made up from a text"
    );
    std::fs::remove_file(path).unwrap();
}
