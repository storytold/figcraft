//! #1808: a whiteboard's code blocks, stamps, tables and sections come in as native board items.
//! Every record here is synthetic, written for these tests.

use figcraft_doc::{BoardItem, CODE_PANEL, CodeLanguage, Node, NodeId, Stamp};

use super::board::{board_node, board_schema_of};
use super::*;

/// The test schema with the whiteboard records these tests write: code blocks with a language,
/// stamps, sections, and tables that may merge cells.
fn items_schema() -> Schema {
    let base = format!(
        "enum CodeBlockLanguage TYPESCRIPT PYTHON MARKDOWN\nmessage MergedCell GUID rowId, GUID colId, int rowSpan, int colSpan\nmessage MergedCells MergedCell[] entries\n{}",
        SCHEMA
            .replace("CONNECTOR TABLE TABLE_CELL", "CONNECTOR TABLE TABLE_CELL CODE_BLOCK STAMP SECTION")
            .replace("\nmessage Blob ", ", CodeBlockLanguage codeBlockLanguage, MergedCells tableMergedCells\nmessage Blob ")
    );
    board_schema_of(&base)
}

/// Import `layers` (under page 1) with the `header` the canvas starts with.
fn import_with(layers: Vec<Kv<'static>>, header: &[u8; 8]) -> (Document, Vec<String>) {
    let mut nodes = vec![node(0, None, "DOCUMENT", "Synthetic board", vec![]), node(1, Some((0, "!")), "CANVAS", "Page", vec![])];
    nodes.extend(layers);
    let msg = o(vec![("nodeChanges", arr(nodes)), ("blobs", arr(vec![o(vec![("bytes", Kv::Bytes(triangle_blob()))])]))]);
    let mut bytes = canvas(&items_schema(), &msg);
    bytes.splice(..8, *header);
    import(&bytes, "Synthetic board").unwrap()
}

/// Import `layers` as a whiteboard (`.jam`).
fn jam(layers: Vec<Kv<'static>>) -> (Document, Vec<String>) {
    import_with(layers, b"fig-jam.")
}

fn code_block(id: u64, code: &str, language: Option<&'static str>) -> Kv<'static> {
    code_block_in(1, id, code, language)
}

/// [`code_block`] in layer `parent`.
fn code_block_in(parent: u64, id: u64, code: &str, language: Option<&'static str>) -> Kv<'static> {
    let mut more = vec![
        ("size", xy(400.0, 160.0)),
        ("transform", at(50.0, 700.0)),
        ("fillPaints", arr(vec![solid(1.0, 1.0, 1.0)])),
        ("textData", o(vec![("characters", s(code))])),
        ("fontSize", f(14.0)),
    ];
    more.extend(language.map(|l| ("codeBlockLanguage", e(l))));
    node(id, Some((parent, "(")), "CODE_BLOCK", "Code", more)
}

fn stamp(id: u64, name: &str, (x, y): (f64, f64)) -> Kv<'static> {
    node(id, Some((1, "~")), "STAMP", name, vec![("size", xy(40.0, 40.0)), ("transform", at(x, y))])
}

/// A cell of table 30 at column `c`, row `r` (each 120 by 50), coloured and holding `text`.
fn cell(id: u64, (c, r): (u32, u32), text: &str) -> Kv<'static> {
    let more = vec![
        ("size", xy(120.0, 50.0)),
        ("transform", at(f64::from(c) * 120.0, f64::from(r) * 50.0)),
        ("fillPaints", arr(vec![solid(0.8, 0.9, 1.0)])),
        ("strokePaints", arr(vec![solid(0.0, 0.0, 0.0)])),
        ("textData", o(vec![("characters", s(text))])),
    ];
    node(id, Some((30, "!")), "TABLE_CELL", &format!("Cell {text}"), more)
}

/// A 2 × 2 table at (600, 50) with the extra fields `more`.
fn table(more: Vec<(&'static str, Kv<'static>)>) -> Vec<Kv<'static>> {
    let mut fields = vec![("size", xy(240.0, 100.0)), ("transform", at(600.0, 50.0))];
    fields.extend(more);
    vec![
        node(30, Some((1, "\"")), "TABLE", "Grid", fields),
        cell(31, (0, 0), "A1"),
        cell(32, (1, 0), "B1"),
        cell(33, (0, 1), "A2"),
        cell(34, (1, 1), "B2"),
    ]
}

fn texts(doc: &Document, id: NodeId) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![id];
    while let Some(i) = stack.pop() {
        let Some(n) = doc.node(i) else { continue };
        if let Some(t) = n.kind.text() {
            out.push(t.characters.clone());
        }
        stack.extend(n.children.iter().rev());
    }
    out
}

/// A code block keeps its code, place and width, and its language picks the highlighting; it
/// takes FigCraft's own panel.
#[test]
fn a_jam_code_block_is_a_native_code_block_in_its_language() {
    let (doc, warnings) = jam(vec![code_block(20, "def f():\n    return 1", Some("PYTHON"))]);
    let block = named(&doc, "Code");
    assert_eq!(block.board, Some(BoardItem::CodeBlock { language: CodeLanguage::Python }));
    assert_eq!(block.transform.translation(), figcraft_doc::geom::Vec2::new(50.0, 700.0), "it stays where it was");
    assert_eq!(block.width, 400.0, "its width is kept");
    assert_eq!(block.fills[0].solid_color(), Some(CODE_PANEL));
    assert_eq!(texts(&doc, block.id), ["def f():\n    return 1"]);
    let code = doc.node(block.children[0]).unwrap();
    assert!(code.kind.text().unwrap().runs.is_empty(), "plain code: the editor colours it on open");
    assert!(!warnings.iter().any(|w| w.contains("code block")), "{warnings:?}");
}

/// A block without a saved language is in the default one; a language FigCraft doesn't colour is
/// plain text, with a note.
#[test]
fn a_code_block_language_falls_back_to_typescript_or_plain_text() {
    let (doc, warnings) = jam(vec![code_block(20, "let a = 1", None)]);
    assert_eq!(named(&doc, "Code").board, Some(BoardItem::CodeBlock { language: CodeLanguage::Typescript }));
    assert!(warnings.is_empty(), "{warnings:?}");
    let (doc, warnings) = jam(vec![code_block(20, "# Title", Some("MARKDOWN"))]);
    assert_eq!(named(&doc, "Code").board, Some(BoardItem::CodeBlock { language: CodeLanguage::PlainText }));
    assert!(warnings.iter().any(|w| w.contains("show as plain text")), "{warnings:?}");
}

/// A stamp is FigCraft's stamp of that name, at its saved size and place, stuck to what is under
/// its middle; one FigCraft has no stamp for keeps its layers, with a note.
#[test]
fn a_jam_stamp_is_stuck_to_the_object_under_it() {
    let (doc, warnings) =
        jam(vec![board_node("STICKY"), stamp(40, "Heart", (200.0, 250.0)), stamp(41, "Thumbs up", (900.0, 900.0)), stamp(42, "Party", (0.0, 0.0))]);
    let sticky = named(&doc, "Board object").id;
    let heart = named(&doc, "Heart");
    assert_eq!(heart.board, Some(BoardItem::Stamp { stamp: Stamp::Heart, author: String::new(), on: Some(sticky) }));
    assert_eq!((heart.width, heart.height), (40.0, 40.0));
    assert_eq!(heart.transform.translation(), figcraft_doc::geom::Vec2::new(200.0, 250.0));
    assert_eq!(heart.fills[0].solid_color(), Some(Stamp::Heart.color()));
    assert_eq!(heart.children.len(), Stamp::Heart.mark().len(), "FigCraft's mark");
    assert!(matches!(named(&doc, "Thumbs up").board, Some(BoardItem::Stamp { stamp: Stamp::ThumbsUp, on: None, .. })), "on nothing");
    assert!(named(&doc, "Party").board.is_none());
    assert!(warnings.iter().any(|w| w.contains("stamps FigCraft has no stamp for")), "{warnings:?}");
}

/// A table is a native table: rows of cells keeping their text, colour and the grid's sizes, a
/// line between the columns.
#[test]
fn a_jam_table_is_a_native_table_of_rows_and_cells() {
    let (doc, warnings) = jam(table(vec![]));
    let grid = named(&doc, "Grid");
    assert_eq!(grid.board, Some(BoardItem::Table));
    assert_eq!(grid.transform.translation(), figcraft_doc::geom::Vec2::new(600.0, 50.0));
    let (rows, lines): (Vec<&Node>, Vec<&Node>) = grid.children.iter().map(|c| doc.node(*c).unwrap()).partition(|n| !n.child_layout.absolute);
    assert_eq!(rows.len(), 2);
    assert_eq!(lines.len(), 1, "one line between two columns");
    for (row, want) in rows.iter().zip([["A1", "B1"], ["A2", "B2"]]) {
        let cells: Vec<&Node> = row.children.iter().map(|c| doc.node(*c).unwrap()).collect();
        assert_eq!(cells.iter().map(|c| texts(&doc, c.id).concat()).collect::<Vec<_>>(), want);
        assert!(cells.iter().all(|c| (c.width, c.height) == (120.0, 50.0)), "the grid's sizes are kept");
        assert!(cells.iter().all(|c| c.fills[0].solid_color().unwrap().to_rgba8() == [204, 230, 255, 255]), "cell colours are kept");
    }
    assert!(!warnings.iter().any(|w| w.contains("table")), "{warnings:?}");
}

/// A table FigCraft can't hold (merged cells, a cell missing from the grid) keeps its cells as
/// they were, with a note.
#[test]
fn a_table_with_merged_or_missing_cells_keeps_its_cells() {
    let merge = o(vec![("entries", arr(vec![o(vec![("rowId", g(90)), ("colId", g(91)), ("rowSpan", Kv::Int(2)), ("colSpan", Kv::Int(1))])]))]);
    let (doc, warnings) = jam(table(vec![("tableMergedCells", merge)]));
    assert!(named(&doc, "Grid").board.is_none());
    assert!(warnings.iter().any(|w| w.contains("tables with merged cells")), "{warnings:?}");

    let mut layers = table(vec![]);
    layers.pop();
    let (doc, warnings) = jam(layers);
    assert!(named(&doc, "Grid").board.is_none());
    assert_eq!(texts(&doc, named(&doc, "Grid").id).len(), 3, "the cells are all there");
    assert!(warnings.iter().any(|w| w.contains("don't fill a grid")), "{warnings:?}");
}

/// A table whose cells the grid snap rejects (one cell running over the next) keeps its cells as
/// saved, instead of being rebuilt at other sizes.
#[test]
fn a_table_the_grid_rejects_keeps_its_cells() {
    let mut layers = table(vec![]);
    let wide = vec![("size", xy(240.0, 50.0)), ("transform", at(0.0, 0.0)), ("textData", o(vec![("characters", s("A1"))]))];
    layers[1] = node(31, Some((30, "!")), "TABLE_CELL", "Cell A1", wide);
    let (doc, warnings) = jam(layers);
    let grid = named(&doc, "Grid");
    assert!(grid.board.is_none(), "not rebuilt");
    assert_eq!(named(&doc, "Cell A1").width, 240.0, "the cell keeps its saved width");
    assert_eq!(texts(&doc, grid.id).len(), 4);
    assert!(warnings.iter().any(|w| w.contains("don't fill a grid")), "{warnings:?}");
}

/// A table missing a whole leading or trailing row or column doesn't tile its saved box: it keeps
/// its cells where they were saved instead of being rebuilt from its corner.
#[test]
fn a_table_missing_an_edge_row_or_column_keeps_its_cells() {
    // Cells 31 (A1), 32 (B1), 33 (A2), 34 (B2): which two to leave out.
    for (missing, what) in [([31, 33], "leading column"), ([32, 34], "trailing column"), ([31, 32], "leading row"), ([33, 34], "trailing row")] {
        let keep = |layers: Vec<Kv<'static>>| -> Vec<Kv<'static>> {
            layers.into_iter().enumerate().filter(|(i, _)| !missing.contains(&(30 + *i as u64))).map(|(_, l)| l).collect()
        };
        let saved: Vec<(String, figcraft_doc::geom::Vec2)> = {
            let (doc, _) = import_with(keep(table(vec![])), b"fig-kiwi");
            doc.nodes().filter(|n| n.name.starts_with("Cell")).map(|n| (n.name.clone(), n.transform.translation())).collect()
        };
        assert_eq!(saved.len(), 2, "{what}");
        let (doc, warnings) = jam(keep(table(vec![])));
        let grid = named(&doc, "Grid");
        assert!(grid.board.is_none(), "{what}: not rebuilt");
        for (name, at) in &saved {
            let cell = named(&doc, name);
            assert_eq!(cell.parent, Some(grid.id), "{what}");
            assert_eq!(cell.transform.translation(), *at, "{what}: {name} stays where it was saved");
        }
        assert!(warnings.iter().any(|w| w.contains("don't fill a grid")), "{what}: {warnings:?}");
    }
}

/// A table of more cells than the import snaps to a grid keeps its cells.
#[test]
fn a_table_past_the_cell_limit_keeps_its_cells() {
    let columns = super::map::MAX_TABLE_CELLS as u64 + 1;
    let mut layers = vec![node(30, Some((1, "\"")), "TABLE", "Grid", vec![("size", xy(columns as f64 * 120.0, 50.0)), ("transform", at(0.0, 0.0))])];
    layers.extend((0..columns).map(|c| cell(100 + c, (c as u32, 0), "x")));
    let (doc, _) = jam(layers);
    let grid = named(&doc, "Grid");
    assert!(grid.board.is_none());
    assert_eq!(grid.children.len(), columns as usize, "every cell is kept");
}

/// What a native item adds comes out of the import's layer limit: at the limit the table keeps its
/// cells, with a note, and nothing else of the file is left out for it.
#[test]
fn native_items_stay_within_the_layer_limit() {
    let mut nodes = vec![node(0, None, "DOCUMENT", "Synthetic board", vec![]), node(1, Some((0, "!")), "CANVAS", "Page", vec![])];
    nodes.extend(table(vec![]));
    nodes.push(code_block(20, "x", Some("PYTHON")));
    let msg = o(vec![("nodeChanges", arr(nodes))]);
    let count = |json: &serde_json::Value| {
        let mut pending = vec![&json["document"]];
        let mut n = 0;
        while let Some(l) = pending.pop() {
            n += 1;
            pending.extend(l.get("children").and_then(serde_json::Value::as_array).into_iter().flatten());
        }
        n
    };
    let (roomy, _, _) = super::map::to_rest_for(&msg, "Capped", 100_000, true);
    // A table of two rows and two columns adds its two rows and its line: one short of that.
    let cap = count(&roomy) - 1;
    let (json, warnings, _) = super::map::to_rest_for(&msg, "Capped", cap, true);
    assert!(count(&json) <= cap, "{} layers at a cap of {cap}", count(&json));
    assert!(warnings.iter().any(|w| w.contains("past the file's layer limit")), "{warnings:?}");
    let (doc, more) = crate::rest::import_with_networks(&json, &|_: &str| None, vec![], cap).unwrap();
    assert!(!more.iter().any(|w| w.contains("the rest were skipped")), "{more:?}");
    assert!(named(&doc, "Grid").board.is_none(), "the table keeps its cells");
    assert_eq!(texts(&doc, named(&doc, "Grid").id).len(), 4);
    assert!(matches!(named(&doc, "Code").board, Some(BoardItem::CodeBlock { .. })), "what fits is still native");
}

/// A stamp holding a layer of its own keeps its layers, with a note, rather than losing them; the
/// text the record itself carries doesn't stop it being native.
#[test]
fn a_stamp_holding_other_layers_keeps_them() {
    let fields = vec![("size", xy(40.0, 40.0)), ("transform", at(0.0, 0.0)), ("textData", o(vec![("characters", s("Ann"))]))];
    let (doc, _) = jam(vec![node(40, Some((1, "~")), "STAMP", "Heart", fields)]);
    assert!(matches!(named(&doc, "Heart").board, Some(BoardItem::Stamp { stamp: Stamp::Heart, .. })));

    let inner = node(43, Some((41, "!")), "ELLIPSE", "Extra", vec![("size", xy(10.0, 10.0))]);
    let (doc, warnings) = jam(vec![stamp(41, "Star", (0.0, 0.0)), inner]);
    let star = named(&doc, "Star");
    assert!(star.board.is_none(), "kept as it was");
    assert_eq!(doc.node(star.children[0]).unwrap().name, "Extra");
    assert!(warnings.iter().any(|w| w.contains("stamps whose layers are damaged")), "{warnings:?}");
}

/// A section is a native section holding its objects, which are native too.
#[test]
fn a_jam_section_holds_its_native_objects() {
    let section = node(50, Some((1, "#")), "SECTION", "Ideas", vec![("size", xy(800.0, 800.0)), ("transform", at(-1000.0, 0.0))]);
    let inner = code_block_in(50, 51, "x", Some("PYTHON"));
    let (doc, _) = jam(vec![section, inner]);
    let ideas = named(&doc, "Ideas");
    assert!(matches!(ideas.kind, NodeKind::Section { .. }));
    let code = named(&doc, "Code");
    assert_eq!(code.parent, Some(ideas.id));
    assert!(matches!(code.board, Some(BoardItem::CodeBlock { .. })));
}

/// In a `.fig` design file the same records stay frames.
#[test]
fn in_a_design_file_they_stay_frames() {
    let mut layers = table(vec![]);
    layers.extend([code_block(20, "x", Some("PYTHON")), stamp(40, "Heart", (0.0, 0.0))]);
    let (doc, _) = import_with(layers, b"fig-kiwi");
    assert!(doc.nodes().all(|n| n.board.is_none()));
}

/// Hostile records (no size, negative, non-finite or huge numbers, a cell that isn't a frame, odd names and
/// languages) never panic: each is native or keeps its layers.
#[test]
fn hostile_board_records_never_panic() {
    let huge = |id, ty: &'static str, name: &str| {
        node(id, Some((1, "%")), ty, name, vec![("size", xy(1e30, -5.0)), ("transform", at(f64::INFINITY, -1e30))])
    };
    let bare = |id, ty: &'static str, name: &str| node(id, Some((1, "&")), ty, name, vec![]);
    let mut layers = vec![
        huge(60, "CODE_BLOCK", "Huge code"),
        bare(61, "CODE_BLOCK", "Bare code"),
        huge(62, "STAMP", "Heart"),
        bare(63, "STAMP", "+1"),
        bare(64, "STAMP", ""),
        huge(65, "TABLE", "Huge table"),
        bare(66, "TABLE", "Empty table"),
        node(67, Some((66, "!")), "TEXT", "Stray", vec![("textData", o(vec![("characters", s("loose"))]))]),
        node(68, Some((1, "'")), "CODE_BLOCK", "Odd code", vec![("size", xy(10.0, 10.0)), ("codeBlockLanguage", e("MARKDOWN"))]),
    ];
    let mut cells = table(vec![]);
    // A cell without a size.
    cells[2] = node(33, Some((30, "!")), "TABLE_CELL", "Cell A2", vec![("transform", at(0.0, 50.0))]);
    layers.extend(cells);
    let (doc, _) = jam(layers);
    for n in doc.nodes() {
        if let Some(BoardItem::Stamp { on: Some(on), .. }) = &n.board {
            assert!(doc.contains(*on));
        }
        assert!(n.width.is_finite() && n.height.is_finite(), "{}", n.name);
    }
}
