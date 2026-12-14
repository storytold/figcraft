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
    // Connectors map (#147): they get no warning.
    s.execute("board.connector", &json!({"from": a, "to": b, "label": "then"})).unwrap();
    s.execute("board.connector", &json!({"from": b, "to": a, "style": "straight"})).unwrap();
    let blocks = [
        id(&s.execute("board.codeBlock", &json!({"x": 0, "y": 300, "text": "let x = 1;"})).unwrap(), "id"),
        id(&s.execute("board.codeBlock", &json!({"x": 700, "y": 300, "text": "let y = 2;"})).unwrap(), "id"),
    ];
    let warnings = jam_warnings(&mut s);
    for i in blocks {
        let mine = format!("(layer {})", i.0);
        assert!(warnings.iter().any(|w| w.starts_with("code block") && w.contains(&mine) && w.contains("written as a plain")), "{i:?}: {warnings:?}");
    }
    let objects = warnings.iter().filter(|w| w.contains("(layer ")).count();
    assert_eq!(objects, 2, "one each, and the shapes and connectors map: {warnings:?}");
}

/// A whole number of hundredths: what a file keeps of a place (its floats are 32-bit).
fn hundredths(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

/// What a connector is in `s`'s file, by name: the layers its ends join (by name) with their sides
/// and places, its line style and path reshaped by hand, its caps, weight, dashes and colour, its
/// label's text, size and colour, and the page points its line runs through.
fn connector_report(s: &Session, name: &str) -> String {
    use figcraft_doc::{BoardItem, ConnectorPath, End};
    let doc = s.doc().unwrap();
    let n = doc.nodes().find(|n| n.name == name).unwrap_or_else(|| panic!("no {name}"));
    let Some(BoardItem::Connector(c)) = &n.board else { panic!("{name} isn't a board connector: {:?}", n.board) };
    let end = |e: &End| match e {
        End::Point { x, y } => format!("({}, {})", hundredths(*x), hundredths(*y)),
        End::Node { node, side, at } => format!("{} by {side:?} at {at:?}", doc.node(*node).unwrap().name),
    };
    let path = c.path.as_ref().map(|p| match p {
        ConnectorPath::Runs { across, at } => format!("runs {across} {:?}", at.iter().map(|x| hundredths(*x)).collect::<Vec<_>>()),
        ConnectorPath::Bow { x, y } => format!("bow {} {}", hundredths(*x), hundredths(*y)),
        ConnectorPath::Bends { at } => format!("bends {:?}", at.iter().map(|[x, y]| (hundredths(*x), hundredths(*y))).collect::<Vec<_>>()),
    });
    let colour = |n: &figcraft_doc::Node, strokes: bool| {
        let paints = if strokes { &n.strokes } else { &n.fills };
        paints.iter().find_map(figcraft_doc::color::Paint::solid_color).map(|c| c.to_rgba8())
    };
    let label = doc.nodes().find(|l| l.board == Some(BoardItem::Label { connector: n.id })).map(|l| {
        let t = doc.node(l.children[0]).unwrap();
        let data = t.kind.text().unwrap();
        format!("{:?} at {} in {:?} on {:?}", data.characters, data.style.font_size, colour(t, false), colour(l, false))
    });
    let figcraft_doc::NodeKind::Vector { network } = &n.kind else { panic!("{name} isn't a line") };
    let w = doc.world_transform(n.id);
    let line: Vec<(f64, f64)> = network.vertices.iter().map(|v| w * v.point()).map(|p| (hundredths(p.x), hundredths(p.y))).collect();
    format!(
        "{} -> {} {:?} {path:?} caps {:?}/{:?} weight {} dashes {:?} in {:?} fills {} label {label:?} line {line:?}",
        end(&c.from),
        end(&c.to),
        c.routing,
        n.stroke.cap_start,
        n.stroke.cap_end,
        n.stroke.weight,
        n.stroke.dashes,
        colour(n, true),
        n.fills.len(),
    )
}

/// Where the middle of the label of connector `name` is on the page.
fn label_middle(s: &Session, name: &str) -> figcraft_doc::geom::Point {
    let doc = s.doc().unwrap();
    let c = doc.nodes().find(|n| n.name == name).unwrap().id;
    let l = doc.nodes().find(|l| l.board == Some(figcraft_doc::BoardItem::Label { connector: c })).unwrap();
    doc.world_transform(l.id) * figcraft_doc::geom::Point::new(l.width / 2.0, l.height / 2.0)
}

/// #147: a board's connectors export as FigJam connector records and open again as native board
/// connectors: attached to the same layers by the same sides (or free points), in the same line
/// style with the path they were reshaped into, with their caps, weight, dashes, colour and label,
/// and following what they join when it moves.
#[test]
fn connectors_export_as_a_jam_that_opens_attached_and_styled() {
    use crate::board_tests::id;
    let mut s = crate::board_tests::board();
    let made = |s: &mut Session, cmd: &str, p: serde_json::Value, name: &str| {
        let k = id(&s.execute(cmd, &p).unwrap(), "id");
        s.execute("node.set", &json!({"ids": [k], "props": {"name": name}})).unwrap();
        k
    };
    let a = made(&mut s, "board.shape", json!({"x": 0, "y": 0, "width": 100, "height": 100, "text": "Start"}), "A");
    let b = made(&mut s, "board.sticky", json!({"x": 400, "y": 300, "text": "Idea"}), "B");
    let c = made(&mut s, "board.shape", json!({"shape": "ellipse", "x": 800, "y": 0, "width": 120, "height": 80, "text": "End"}), "C");
    let elbow = made(&mut s, "board.connector", json!({"from": a, "to": b, "style": "elbow", "fromSide": "bottom", "label": "yes"}), "Elbow");
    let curve = made(&mut s, "board.connector", json!({"from": a, "to": b, "style": "curved", "startCap": "circleFilled"}), "Curve");
    let bent = made(&mut s, "board.connector", json!({"from": {"x": -100, "y": -100}, "to": a, "style": "straight", "toAt": [0.25, 0.0]}), "Bent");
    made(&mut s, "board.connector", json!({"from": b, "to": c, "style": "straight", "label": "then"}), "Plain");
    made(&mut s, "board.connector", json!({"from": c, "to": b, "style": "elbow", "toSide": "right", "label": "back"}), "Routed");
    s.execute("board.reshape", &json!({"id": elbow, "portion": 1, "x": 250, "y": 200})).unwrap();
    s.execute("board.reshape", &json!({"id": curve, "portion": 0, "x": 400, "y": 0})).unwrap();
    s.execute("board.reshape", &json!({"id": bent, "portion": 0, "x": -100, "y": 50})).unwrap();
    s.execute("node.set", &json!({"ids": [curve], "props": {"stroke": "#D0342C", "strokeWeight": 4, "dashes": [10, 6]}})).unwrap();
    let names = ["Elbow", "Curve", "Bent", "Plain", "Routed"];
    let before: Vec<String> = names.iter().map(|n| connector_report(&s, n)).collect();
    assert!(before[0].contains("runs") && before[1].contains("bow") && before[2].contains("bends"), "reshaped by hand: {before:#?}");

    let path = std::env::temp_dir().join(format!("figcraft-jam-connectors-{}.jam", std::process::id()));
    let out = s.execute("file.export", &json!({"format": "jam", "path": path})).unwrap();
    assert_eq!(out["warnings"], json!([]), "connectors and their labels leave nothing out");
    let mut opened = Session::new();
    let o = opened.execute("file.open", &json!({"path": path})).unwrap();
    // Only Routed, which wasn't reshaped, is routed here.
    let routed: Vec<&str> = o["warnings"].as_array().unwrap().iter().filter_map(|w| w.as_str()).filter(|w| w.contains("routed afresh")).collect();
    assert!(matches!(routed[..], [w] if !w.contains('×')), "every reshaped path is kept: {}", o["warnings"]);
    assert!(!o["warnings"].to_string().contains("source link"), "a label isn't an instance's layer: {}", o["warnings"]);
    for (name, was) in names.iter().zip(&before) {
        assert_eq!(&connector_report(&opened, name), was, "{name}");
    }
    for name in ["Elbow", "Plain", "Routed"] {
        let (was, now) = (label_middle(&s, name), label_middle(&opened, name));
        assert!((was - now).hypot() < 1.0, "{name}'s label stays on its line: {was:?} -> {now:?}");
    }

    // Moved, B takes its connectors along in the opened file as in the board it came from.
    for t in [&mut s, &mut opened] {
        let b = t.doc().unwrap().nodes().find(|n| n.name == "B").unwrap().id;
        t.execute("node.set", &json!({"ids": [b], "props": {"x": 500, "y": 450}})).unwrap();
    }
    let _ = b;
    for name in names {
        let (was, now) = (connector_report(&s, name), connector_report(&opened, name));
        assert_eq!(now, was, "{name} follows B");
    }
    assert_ne!(connector_report(&opened, "Elbow"), before[0], "the elbow was routed again");
    std::fs::remove_file(path).unwrap();
}

/// A mind map's sides, and its outline: each node's depth and text, siblings in order.
type MindMapShape = (Option<crate::board::MindSides>, Vec<(usize, String)>);

/// Every mind map in `s`'s file.
fn mind_maps(s: &Session) -> Vec<MindMapShape> {
    let doc = s.doc().unwrap();
    let mut maps: Vec<_> = doc
        .nodes()
        .filter_map(|n| {
            let rows = crate::board::mind_outline(doc, n.id);
            (rows.first()?.id == n.id).then(|| (crate::board::mind_sides(doc, n.id), rows.into_iter().map(|r| (r.depth, r.text)).collect()))
        })
        .collect();
    maps.sort_by(|a: &MindMapShape, b| a.1.cmp(&b.1));
    maps
}

/// #246: a board's mind maps export as nodes naming their parents and open again as the same mind
/// maps: every node with its text, every branch, siblings in order, each map growing its way.
#[test]
fn mind_maps_export_as_a_jam_that_opens_with_every_node_and_branch() {
    use crate::board_tests::id;
    let mut s = crate::board_tests::board();
    let map = |s: &mut Session, x: f64, text: &str, children: &[&str]| {
        let out = s.execute("board.mindMap", &json!({"x": x, "y": 0, "text": text, "children": children})).unwrap();
        let kids: Vec<_> = out["children"].as_array().unwrap().iter().map(|k| id(k, "id")).collect();
        (id(&out, "id"), kids)
    };
    let add = |s: &mut Session, to, text: &str| id(&s.execute("board.mindMapAdd", &json!({"id": to, "text": text})).unwrap(), "id");
    let (_, kids) = map(&mut s, 0.0, "Plan", &["Design", "Build", "Ship"]);
    add(&mut s, kids[0], "Sketch");
    let review = add(&mut s, kids[0], "Review");
    add(&mut s, review, "Sign off");
    add(&mut s, kids[1], "Code");
    let (both, kids) = map(&mut s, 2000.0, "Both ways", &["East", "West"]);
    s.execute("board.mindMapLayout", &json!({"id": both, "layout": "both"})).unwrap();
    add(&mut s, kids[1], "Far west");
    let (chart, kids) = map(&mut s, 5000.0, "Chief", &["One", "Two", "Three"]);
    s.execute("board.mindMapLayout", &json!({"id": chart, "layout": "down"})).unwrap();
    add(&mut s, kids[2], "Under three");
    let before = mind_maps(&s);
    assert_eq!(before.len(), 3);
    let branches =
        |s: &Session| s.doc().unwrap().nodes().filter(|n| matches!(&n.board, Some(figcraft_doc::BoardItem::Connector(c)) if c.branch)).count();
    assert_eq!(branches(&s), 14);

    let path = std::env::temp_dir().join(format!("figcraft-jam-mind-{}.jam", std::process::id()));
    let out = s.execute("file.export", &json!({"format": "jam", "path": path})).unwrap();
    let warnings = out["warnings"].to_string();
    assert!(!warnings.contains("(layer "), "every node maps: {warnings}");
    let mut opened = Session::new();
    let o = opened.execute("file.open", &json!({"path": path})).unwrap();
    assert!(!o["warnings"].to_string().contains("connectors between mind map nodes"), "no branch comes back twice: {}", o["warnings"]);
    assert_eq!(mind_maps(&opened), before);
    assert_eq!(branches(&opened), 14);
    assert!(
        !opened.doc().unwrap().nodes().any(|n| matches!(&n.board, Some(figcraft_doc::BoardItem::Connector(c)) if !c.branch)),
        "no branch comes back as a connector of its own"
    );
    std::fs::remove_file(path).unwrap();
}

/// `s`'s board exported as a `.jam` and opened again: the export's warnings, the opened session and
/// its warnings.
fn jam_round_trip(s: &mut Session, tag: &str) -> (Vec<String>, Session, Vec<String>) {
    let path = std::env::temp_dir().join(format!("figcraft-jam-{tag}-{}.jam", std::process::id()));
    let out = s.execute("file.export", &json!({"format": "jam", "path": path})).unwrap();
    let mut opened = Session::new();
    let o = opened.execute("file.open", &json!({"path": path})).unwrap();
    std::fs::remove_file(path).unwrap();
    (serde_json::from_value(out["warnings"].clone()).unwrap(), opened, serde_json::from_value(o["warnings"].clone()).unwrap_or_default())
}

/// The layer whose text is `text`'s mind map node in `s`.
fn mind_node(s: &Session, text: &str) -> figcraft_doc::NodeId {
    let doc = s.doc().unwrap();
    doc.nodes()
        .find(|n| {
            matches!(n.board, Some(figcraft_doc::BoardItem::MindNode { .. }))
                && n.children.iter().any(|c| matches!(&doc.node(*c).unwrap().kind, figcraft_doc::NodeKind::Text(t) if t.characters == text))
        })
        .map(|n| n.id)
        .unwrap_or_else(|| panic!("no mind map node {text:?}"))
}

/// The board's connectors: (branches, connectors of their own).
fn connector_kinds(s: &Session) -> (usize, usize) {
    let doc = s.doc().unwrap();
    let lines: Vec<bool> = doc
        .nodes()
        .filter_map(|n| match &n.board {
            Some(figcraft_doc::BoardItem::Connector(c)) => Some(c.branch),
            _ => None,
        })
        .collect();
    (lines.iter().filter(|b| **b).count(), lines.iter().filter(|b| !**b).count())
}

/// A first node with nothing under it opens again as a mind map node with its text, and takes a
/// new node.
#[test]
fn a_mind_map_of_one_node_opens_as_a_mind_map() {
    let mut s = crate::board_tests::board();
    s.execute("board.mindMap", &json!({"x": 0, "y": 0, "text": "Alone", "children": []})).unwrap();
    let before = mind_maps(&s);
    let (warnings, mut opened, _) = jam_round_trip(&mut s, "mind-one");
    assert!(!warnings.iter().any(|w| w.contains("(layer ")), "{warnings:?}");
    assert_eq!(mind_maps(&opened), before);
    let alone = mind_node(&opened, "Alone");
    opened.execute("board.mindMapAdd", &json!({"id": alone, "text": "Next"})).unwrap();
    assert_eq!(mind_maps(&opened)[0].1, vec![(0, "Alone".to_owned()), (1, "Next".to_owned())]);
}

/// A fold is kept: the folded node opens folded, what it hides (nodes and branches) hidden, and
/// unfolding it shows them again.
#[test]
fn a_folded_mind_map_node_opens_folded_with_what_it_hides_hidden() {
    use crate::board_tests::id;
    let mut s = crate::board_tests::board();
    let out = s.execute("board.mindMap", &json!({"x": 0, "y": 0, "text": "Root", "children": ["A", "B"]})).unwrap();
    let a = id(&out["children"][0], "id");
    let under = id(&s.execute("board.mindMapAdd", &json!({"id": a, "text": "Under A"})).unwrap(), "id");
    s.execute("board.mindMapAdd", &json!({"id": under, "text": "Deeper"})).unwrap();
    s.execute("board.mindMapFold", &json!({"id": a, "folded": true})).unwrap();
    let before = mind_maps(&s);
    let (_, mut opened, _) = jam_round_trip(&mut s, "mind-fold");
    assert_eq!(mind_maps(&opened), before);
    let doc = opened.doc().unwrap();
    let a = mind_node(&opened, "A");
    assert!(matches!(doc.node(a).unwrap().board, Some(figcraft_doc::BoardItem::MindNode { folded: true, .. })));
    let shown = |s: &Session, text: &str| s.doc().unwrap().node(mind_node(s, text)).unwrap().visible;
    assert!(shown(&opened, "A") && shown(&opened, "B") && !shown(&opened, "Under A") && !shown(&opened, "Deeper"));
    let hidden_branches = |s: &Session| {
        s.doc().unwrap().nodes().filter(|n| matches!(&n.board, Some(figcraft_doc::BoardItem::Connector(c)) if c.branch) && !n.visible).count()
    };
    assert_eq!(hidden_branches(&opened), 2, "the branches under the fold are hidden with their nodes");
    opened.execute("board.mindMapFold", &json!({"id": a, "folded": false})).unwrap();
    assert!(shown(&opened, "Under A") && shown(&opened, "Deeper"));
    assert_eq!(hidden_branches(&opened), 0);
}

/// A branch with a label opens as the same branch carrying its label: the map's tree is whole and
/// no connector stands beside it.
#[test]
fn a_labelled_mind_map_branch_opens_as_the_branch_with_its_label() {
    use crate::board_tests::id;
    let mut s = crate::board_tests::board();
    let out = s.execute("board.mindMap", &json!({"x": 0, "y": 0, "text": "Root", "children": ["A", "B"]})).unwrap();
    let a = id(&out["children"][0], "id");
    s.execute("board.mindMapAdd", &json!({"id": a, "text": "Under A"})).unwrap();
    s.execute("board.label", &json!({"id": id(&out["children"][0], "connector"), "text": "because"})).unwrap();
    let before = mind_maps(&s);
    let (_, opened, opened_warnings) = jam_round_trip(&mut s, "mind-label");
    assert_eq!(mind_maps(&opened), before);
    assert_eq!(connector_kinds(&opened), (3, 0), "{opened_warnings:?}");
    let doc = opened.doc().unwrap();
    let label = doc
        .nodes()
        .find_map(|n| match n.board {
            Some(figcraft_doc::BoardItem::Label { connector }) => Some((n, connector)),
            _ => None,
        })
        .expect("the label comes back");
    let line = doc.node(label.1).unwrap();
    let Some(figcraft_doc::BoardItem::Connector(c)) = &line.board else { panic!("the label is on a connector") };
    assert!(c.branch && c.from.node() == Some(mind_node(&opened, "Root")) && c.to.node() == Some(mind_node(&opened, "A")));
    let text = crate::board::text_of(doc, label.0.id).and_then(|t| doc.node(t));
    assert!(matches!(text.map(|t| &t.kind), Some(figcraft_doc::NodeKind::Text(t)) if t.characters == "because"));
}

/// An org chart whose first row is far wider than it is deep opens as an org chart, its siblings
/// in order, and new nodes grow down.
#[test]
fn a_wide_org_chart_opens_as_an_org_chart() {
    use crate::board_tests::id;
    let mut s = crate::board_tests::board();
    let row = ["One", "Two", "Three", "Four", "Middle", "Six", "Seven", "Eight", "Last"];
    let out = s.execute("board.mindMap", &json!({"x": 0, "y": 0, "text": "Chief", "children": row})).unwrap();
    s.execute("board.mindMapLayout", &json!({"id": id(&out, "id"), "layout": "down"})).unwrap();
    let before = mind_maps(&s);
    assert_eq!(before[0].0, Some(crate::board::MindSides::Down));
    // The outer topics lie further to the side of the first node than below it.
    let doc = s.doc().unwrap();
    let (root, outer) = (doc.world_bounds(id(&out, "id")).unwrap(), doc.world_bounds(mind_node(&s, "Last")).unwrap());
    assert!((outer.center().x - root.center().x).abs() > outer.center().y - root.center().y, "{root:?} {outer:?}");
    let (_, mut opened, _) = jam_round_trip(&mut s, "mind-wide");
    assert_eq!(mind_maps(&opened), before);
    let middle = mind_node(&opened, "Middle");
    let at = opened.doc().unwrap().world_bounds(middle).unwrap();
    let new = id(&opened.execute("board.mindMapAdd", &json!({"id": middle, "text": "Below"})).unwrap(), "id");
    assert!(opened.doc().unwrap().world_bounds(new).unwrap().y0 > at.y1, "a new node grows down");
}

/// Each label of `s`'s board by its text: whether it shows, and whether its connector does.
fn labels(s: &Session) -> std::collections::BTreeMap<String, (bool, bool)> {
    let doc = s.doc().unwrap();
    doc.nodes()
        .filter_map(|n| match n.board {
            Some(figcraft_doc::BoardItem::Label { connector }) => {
                let text = match &doc.node(crate::board::text_of(doc, n.id)?)?.kind {
                    figcraft_doc::NodeKind::Text(t) => t.characters.clone(),
                    _ => return None,
                };
                Some((text, (n.visible, doc.node(connector)?.visible)))
            }
            _ => None,
        })
        .collect()
}

/// A fold hides the labels of the branches it hides with them. Through the file they stay hidden
/// while folded, and unfolding shows only what showed before the fold: a label or node hidden by
/// hand stays hidden, as on the board it was written from.
#[test]
fn labels_under_a_fold_hide_with_their_branches_and_keep_what_was_hidden_by_hand() {
    use crate::board_tests::id;
    let mut s = crate::board_tests::board();
    let out = s.execute("board.mindMap", &json!({"x": 0, "y": 0, "text": "Root", "children": ["A"]})).unwrap();
    let a = id(&out["children"][0], "id");
    let shown = s.execute("board.mindMapAdd", &json!({"id": a, "text": "Shown"})).unwrap();
    s.execute("board.label", &json!({"id": id(&shown, "connector"), "text": "because"})).unwrap();
    let secret = s.execute("board.mindMapAdd", &json!({"id": a, "text": "Secret"})).unwrap();
    let label = id(&s.execute("board.label", &json!({"id": id(&secret, "connector"), "text": "hush"})).unwrap(), "label");
    s.execute("node.set", &json!({"id": label, "props": {"visible": false}})).unwrap();
    let hidden = id(&s.execute("board.mindMapAdd", &json!({"id": a, "text": "Hidden"})).unwrap(), "id");
    s.execute("node.set", &json!({"id": hidden, "props": {"visible": false}})).unwrap();
    s.execute("board.mindMapFold", &json!({"id": a, "folded": true})).unwrap();
    let all_hidden = std::collections::BTreeMap::from([("because".to_owned(), (false, false)), ("hush".to_owned(), (false, false))]);
    assert_eq!(labels(&s), all_hidden, "a fold hides its branches' labels");
    let before = mind_maps(&s);

    let (_, mut opened, _) = jam_round_trip(&mut s, "mind-fold-label");
    assert_eq!(mind_maps(&opened), before);
    assert_eq!(labels(&opened), all_hidden, "folded");
    let a2 = mind_node(&opened, "A");
    s.execute("board.mindMapFold", &json!({"id": a, "folded": false})).unwrap();
    opened.execute("board.mindMapFold", &json!({"id": a2, "folded": false})).unwrap();
    let unfolded = std::collections::BTreeMap::from([("because".to_owned(), (true, true)), ("hush".to_owned(), (false, true))]);
    assert_eq!(labels(&s), unfolded);
    assert_eq!(labels(&opened), unfolded, "unfolded");
    let node_shown = |s: &Session, text: &str| s.doc().unwrap().node(mind_node(s, text)).unwrap().visible;
    assert!(node_shown(&opened, "Shown") && node_shown(&opened, "Secret") && !node_shown(&opened, "Hidden"));
}

/// A branch hidden by hand stays hidden through the file, and stays the map's branch.
#[test]
fn a_branch_hidden_by_hand_opens_hidden() {
    use crate::board_tests::id;
    let mut s = crate::board_tests::board();
    let out = s.execute("board.mindMap", &json!({"x": 0, "y": 0, "text": "Root", "children": ["A", "B"]})).unwrap();
    s.execute("node.set", &json!({"id": id(&out["children"][1], "connector"), "props": {"visible": false}})).unwrap();
    let before = mind_maps(&s);
    let (_, opened, _) = jam_round_trip(&mut s, "mind-hidden-branch");
    assert_eq!(mind_maps(&opened), before);
    assert_eq!(connector_kinds(&opened), (2, 0));
    let doc = opened.doc().unwrap();
    let b = mind_node(&opened, "B");
    let shown: Vec<(bool, bool)> = doc
        .nodes()
        .filter_map(|n| match &n.board {
            Some(figcraft_doc::BoardItem::Connector(c)) => Some((c.to.node() == Some(b), n.visible)),
            _ => None,
        })
        .collect();
    assert!(shown.iter().all(|(to_b, visible)| *to_b != *visible), "only the branch to B is hidden: {shown:?}");
}

/// A map past the reader's coordinate range is written as frames joined by connectors, with a
/// note: no line is lost.
#[test]
fn a_mind_map_far_from_the_origin_keeps_its_lines_as_connectors() {
    use crate::board_tests::id;
    let mut s = crate::board_tests::board();
    let out = s.execute("board.mindMap", &json!({"x": 1_100_000, "y": 0, "text": "Far", "children": ["F1", "F2"]})).unwrap();
    let far = id(&out, "id");
    let (warnings, opened, _) = jam_round_trip(&mut s, "mind-far");
    assert!(
        warnings.iter().any(|w| w.starts_with("mind map node") && w.contains(&format!("(layer {})", far.0)) && w.contains("too far")),
        "{warnings:?}"
    );
    assert_eq!(connector_kinds(&opened), (0, 2), "every line comes back, as a connector of its own");
}

/// A folded map written as plain layers shows what only its fold hid; a node hidden by hand stays
/// hidden, and the note says so.
#[test]
fn a_folded_map_written_as_plain_layers_is_unfolded() {
    use crate::board_tests::id;
    let mut s = crate::board_tests::board();
    let out = s.execute("board.mindMap", &json!({"x": 0, "y": 0, "text": "Root", "children": ["A", "B"]})).unwrap();
    let (a, b) = (id(&out["children"][0], "id"), id(&out["children"][1], "id"));
    s.execute("board.mindMapImage", &json!({"id": b, "data": png(40, 30)})).unwrap();
    let shown_kid = s.execute("board.mindMapAdd", &json!({"id": a, "text": "Shown"})).unwrap();
    let label = id(&s.execute("board.label", &json!({"id": id(&shown_kid, "connector"), "text": "hush"})).unwrap(), "label");
    s.execute("node.set", &json!({"id": label, "props": {"visible": false}})).unwrap();
    let hand = id(&s.execute("board.mindMapAdd", &json!({"id": a, "text": "By hand"})).unwrap(), "id");
    s.execute("node.set", &json!({"id": hand, "props": {"visible": false}})).unwrap();
    s.execute("board.mindMapFold", &json!({"id": a, "folded": true})).unwrap();
    let (warnings, opened, _) = jam_round_trip(&mut s, "mind-plain-fold");
    assert_eq!(labels(&opened), std::collections::BTreeMap::from([("hush".to_owned(), (false, true))]), "a label hidden by hand stays hidden");
    assert!(warnings.iter().any(|w| w.contains("frames joined by connectors, unfolded")), "{warnings:?}");
    let doc = opened.doc().unwrap();
    let shown = |text: &str| {
        doc.nodes()
            .find(|n| n.children.iter().any(|c| matches!(&doc.node(*c).unwrap().kind, figcraft_doc::NodeKind::Text(t) if t.characters == text)))
            .unwrap_or_else(|| panic!("{text}"))
            .visible
    };
    assert!(shown("Shown") && !shown("By hand"));
    let lines: Vec<bool> = doc.nodes().filter(|n| matches!(n.board, Some(figcraft_doc::BoardItem::Connector(_)))).map(|n| n.visible).collect();
    assert_eq!(lines, vec![true; 4], "every line shows");
}

/// A topic's links come back: one on all its text and one on part of it, each where it was.
#[test]
fn links_on_mind_map_topics_open_again() {
    use crate::board_tests::id;
    let mut s = crate::board_tests::board();
    let out = s.execute("board.mindMap", &json!({"x": 0, "y": 0, "text": "Root", "children": ["Docs", "Read more here"]})).unwrap();
    let text_in = |s: &Session, node| crate::board::text_of(s.doc().unwrap(), node).unwrap();
    let docs = text_in(&s, id(&out["children"][0], "id"));
    s.execute("text.link", &json!({"ids": [docs], "url": "https://example.com/docs"})).unwrap();
    let part = text_in(&s, id(&out["children"][1], "id"));
    if let figcraft_doc::NodeKind::Text(t) = &mut s.doc_mut().unwrap().node_mut(part).unwrap().kind {
        let mut style = t.style.clone();
        style.link = Some("https://example.com/more".into());
        t.runs = vec![figcraft_doc::StyleRun { start: 5, end: 9, style }];
    }
    let (_, opened, _) = jam_round_trip(&mut s, "mind-links");
    let doc = opened.doc().unwrap();
    let text = |topic: &str| match &doc.node(crate::board::text_of(doc, mind_node(&opened, topic)).unwrap()).unwrap().kind {
        figcraft_doc::NodeKind::Text(t) => t.clone(),
        _ => panic!("{topic} has no text"),
    };
    assert_eq!(text("Docs").style.link.as_deref(), Some("https://example.com/docs"));
    let more = text("Read more here");
    assert_eq!(more.style.link, None);
    let linked: Vec<(usize, usize)> =
        more.runs.iter().filter(|r| r.style.link.as_deref() == Some("https://example.com/more")).map(|r| (r.start, r.end)).collect();
    assert_eq!(linked, vec![(5, 9)], "the link stays on \"more\"");
}

/// A folded map moved past the nodes its fold left behind opens growing the way it did: unfolded,
/// its children are on the side they were, also one whose branch leaves by no side of its own.
#[test]
fn a_folded_map_moved_past_its_hidden_nodes_keeps_its_sides() {
    use crate::board_tests::id;
    let mut s = crate::board_tests::board();
    let out = s.execute("board.mindMap", &json!({"x": 0, "y": 0, "text": "Root", "children": ["A", "B", "C"]})).unwrap();
    let root = id(&out, "id");
    let auto = id(&out["children"][2], "connector");
    s.execute("board.reattach", &json!({"id": auto, "end": "from", "target": root, "side": "auto"})).unwrap();
    let Some(figcraft_doc::BoardItem::Connector(c)) = &s.doc().unwrap().node(auto).unwrap().board else { panic!("a branch") };
    assert!(c.branch && matches!(c.from, figcraft_doc::End::Node { side: figcraft_doc::Side::Auto, .. }));
    s.execute("board.mindMapFold", &json!({"id": root, "folded": true})).unwrap();
    s.execute("transform.move", &json!({"ids": [root], "dx": 3000, "dy": 0})).unwrap();
    let before = mind_maps(&s);
    assert_eq!(before[0].0, Some(crate::board::MindSides::Right));
    let (_, mut opened, _) = jam_round_trip(&mut s, "mind-moved-fold");
    let root2 = mind_node(&opened, "Root");
    opened.execute("board.mindMapFold", &json!({"id": root2, "folded": false})).unwrap();
    assert_eq!(crate::board::mind_sides(opened.doc().unwrap(), root2), Some(crate::board::MindSides::Right));
    let doc = opened.doc().unwrap();
    let r = doc.world_bounds(root2).unwrap();
    for kid in ["A", "B", "C"] {
        assert!(doc.world_bounds(mind_node(&opened, kid)).unwrap().x0 > r.x1, "{kid} grows right of the root");
    }
}

/// A second branch between the same two nodes, with a label, opens as a connector of its own
/// carrying that label beside the map's own branch, which carries none.
#[test]
fn a_labelled_second_branch_between_two_nodes_stays_a_connector() {
    use crate::board_tests::id;
    let mut s = crate::board_tests::board();
    let out = s.execute("board.mindMap", &json!({"x": 0, "y": 0, "text": "Root", "children": ["A", "B"]})).unwrap();
    let a = id(&out["children"][0], "id");
    let second = id(&out["children"][1], "connector");
    s.execute("board.reattach", &json!({"id": second, "end": "to", "target": a})).unwrap();
    s.execute("board.label", &json!({"id": second, "text": "again"})).unwrap();
    let (_, opened, _) = jam_round_trip(&mut s, "mind-second-label");
    let doc = opened.doc().unwrap();
    let (root, a) = (mind_node(&opened, "Root"), mind_node(&opened, "A"));
    let joining: Vec<(figcraft_doc::NodeId, bool)> = doc
        .nodes()
        .filter_map(|n| match &n.board {
            Some(figcraft_doc::BoardItem::Connector(c)) if c.from.node() == Some(root) && c.to.node() == Some(a) => Some((n.id, c.branch)),
            _ => None,
        })
        .collect();
    assert_eq!(joining.len(), 2, "both lines come back: {joining:?}");
    let labelled: Vec<figcraft_doc::NodeId> = doc
        .nodes()
        .filter_map(|n| match n.board {
            Some(figcraft_doc::BoardItem::Label { connector }) => Some(connector),
            _ => None,
        })
        .collect();
    assert_eq!(labelled.len(), 1);
    assert!(joining.contains(&(labelled[0], false)), "the label is on the connector of its own: {joining:?}");
    assert!(joining.iter().any(|j| j.1 && j.0 != labelled[0]), "the map's branch carries no label: {joining:?}");
    assert_eq!(labels(&opened).keys().collect::<Vec<_>>(), vec!["again"]);
}

/// A branch with an end moved onto a board shape is written as a connector, with a note naming it.
#[test]
fn a_branch_moved_onto_a_shape_is_reported() {
    use crate::board_tests::id;
    let mut s = crate::board_tests::board();
    let out = s.execute("board.mindMap", &json!({"x": 0, "y": 0, "text": "Root", "children": ["A", "B"]})).unwrap();
    let line = id(&out["children"][1], "connector");
    let shape = id(&s.execute("board.shape", &json!({"x": 600, "y": 400, "width": 100, "height": 100})).unwrap(), "id");
    s.execute("board.reattach", &json!({"id": line, "end": "to", "target": shape})).unwrap();
    let Some(figcraft_doc::BoardItem::Connector(c)) = &s.doc().unwrap().node(line).unwrap().board else { panic!("a connector") };
    assert!(c.branch && c.to.node() == Some(shape), "still a branch, now ending on the shape");
    let (warnings, opened, _) = jam_round_trip(&mut s, "mind-onto-shape");
    assert!(
        warnings.iter().any(|w| w.starts_with("mind map branch") && w.contains(&format!("(layer {})", line.0)) && w.contains("two mind map nodes")),
        "{warnings:?}"
    );
    assert_eq!(connector_kinds(&opened), (1, 1), "the map's branch to A, and the line to the shape");
}

/// Bold and italic text on part of a topic, and an underline on all of another, come back.
#[test]
fn emphasis_in_mind_map_topics_opens_again() {
    use crate::board_tests::id;
    let mut s = crate::board_tests::board();
    let out = s.execute("board.mindMap", &json!({"x": 0, "y": 0, "text": "Root", "children": ["Make it bold", "All of it"]})).unwrap();
    let text_in = |s: &Session, node| crate::board::text_of(s.doc().unwrap(), node).unwrap();
    let part = text_in(&s, id(&out["children"][0], "id"));
    if let figcraft_doc::NodeKind::Text(t) = &mut s.doc_mut().unwrap().node_mut(part).unwrap().kind {
        let (mut bold, mut italic) = (t.style.clone(), t.style.clone());
        bold.font_style = "Bold".into();
        italic.font_style = "Medium Italic".into();
        t.runs = vec![figcraft_doc::StyleRun { start: 0, end: 4, style: italic }, figcraft_doc::StyleRun { start: 8, end: 12, style: bold }];
    }
    let all = text_in(&s, id(&out["children"][1], "id"));
    s.execute("text.underline", &json!({"ids": [all]})).unwrap();
    let (_, opened, _) = jam_round_trip(&mut s, "mind-emphasis");
    let doc = opened.doc().unwrap();
    let text = |topic: &str| match &doc.node(crate::board::text_of(doc, mind_node(&opened, topic)).unwrap()).unwrap().kind {
        figcraft_doc::NodeKind::Text(t) => t.clone(),
        _ => panic!("{topic} has no text"),
    };
    let made = text("Make it bold");
    let styled: Vec<(usize, usize, &str)> =
        made.runs.iter().filter(|r| r.style.font_style != made.style.font_style).map(|r| (r.start, r.end, r.style.font_style.as_str())).collect();
    assert_eq!(styled, vec![(0, 4, "Medium Italic"), (8, 12, "Bold")]);
    assert_eq!(text("All of it").style.decoration, figcraft_doc::TextDecoration::Underline);
}

/// A second branch reaching a node, and nodes in a loop of branches, can't be a map's tree: they
/// are written as connectors and frames, each with a note.
#[test]
fn branches_outside_a_maps_tree_are_reported() {
    use crate::board_tests::id;
    let mut s = crate::board_tests::board();
    let out = s.execute("board.mindMap", &json!({"x": 0, "y": 0, "text": "Root", "children": ["A", "B"]})).unwrap();
    let a = id(&out["children"][0], "id");
    let second = id(&out["children"][1], "connector");
    s.execute("board.reattach", &json!({"id": second, "end": "to", "target": a})).unwrap();
    let out = s.execute("board.mindMap", &json!({"x": 3000, "y": 0, "text": "Top", "children": ["X"]})).unwrap();
    let x = id(&out["children"][0], "id");
    let y = id(&s.execute("board.mindMapAdd", &json!({"id": x, "text": "Y"})).unwrap(), "id");
    s.execute("board.reattach", &json!({"id": id(&out["children"][0], "connector"), "end": "from", "target": y})).unwrap();
    let warnings = jam_warnings(&mut s);
    let doc = s.doc().unwrap();
    let extra: Vec<_> =
        doc.nodes().filter(|n| matches!(&n.board, Some(figcraft_doc::BoardItem::Connector(c)) if c.branch && c.to.node() == Some(a))).collect();
    assert_eq!(extra.len(), 2, "two branches reach A");
    let later = extra.iter().map(|n| n.id).max().unwrap();
    assert!(
        warnings.iter().any(|w| w.starts_with("mind map branch") && w.contains(&format!("(layer {})", later.0)) && w.contains("another branch")),
        "{warnings:?}"
    );
    assert!(warnings.iter().any(|w| w.contains(&format!("(layer {})", x.0)) && w.contains("loop of branches")), "{warnings:?}");
}

/// A `w` × `h` PNG, base64 as `board.mindMapImage` takes it.
fn png(w: u32, h: u32) -> String {
    use base64::Engine;
    let img = image::RgbaImage::from_pixel(w, h, image::Rgba([40, 120, 200, 255]));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    base64::engine::general_purpose::STANDARD.encode(out.into_inner())
}

/// A map the reader can't rebuild (a node holding a picture, a node moved into a section) is
/// written as its frames joined by connectors, with a note naming the node: every node's text
/// and every line between them comes back.
#[test]
fn a_mind_map_the_file_cant_rebuild_keeps_its_lines_as_connectors_with_a_note() {
    use crate::board_tests::id;
    let mut s = crate::board_tests::board();
    let out = s.execute("board.mindMap", &json!({"x": 0, "y": 0, "text": "Pictured", "children": ["P1", "P2"]})).unwrap();
    let pictured = id(&out["children"][0], "id");
    s.execute("board.mindMapImage", &json!({"id": pictured, "data": png(40, 30)})).unwrap();
    let out = s.execute("board.mindMap", &json!({"x": 3000, "y": 0, "text": "Split", "children": ["S1", "S2"]})).unwrap();
    let moved = id(&out["children"][1], "id");
    let sec = id(&s.execute("node.create", &json!({"type": "section", "x": 3000, "y": 2000, "width": 800, "height": 600})).unwrap(), "id");
    s.execute("node.reparent", &json!({"ids": [moved], "parent": sec})).unwrap();
    assert_eq!(connector_kinds(&s), (4, 0));
    let (warnings, opened, _) = jam_round_trip(&mut s, "mind-plain");
    let names = |node: figcraft_doc::NodeId, why: &str| {
        warnings.iter().any(|w| w.starts_with("mind map node") && w.contains(&format!("(layer {})", node.0)) && w.contains(why))
    };
    assert!(names(pictured, "picture"), "{warnings:?}");
    assert!(names(moved, "another frame or section"), "{warnings:?}");
    assert_eq!(connector_kinds(&opened), (0, 4), "every line comes back, as a connector of its own");
    let doc = opened.doc().unwrap();
    for text in ["Pictured", "P1", "P2", "Split", "S1", "S2"] {
        assert!(doc.nodes().any(|n| matches!(&n.kind, figcraft_doc::NodeKind::Text(t) if t.characters == text)), "{text} comes back");
    }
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
