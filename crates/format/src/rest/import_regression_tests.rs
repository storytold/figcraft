//! Stroke-only vectors that import as the outline of their stroke keep the stroke's style and variables.

use super::proto_variable_tests::{BRAND, alias, variables_json};
use super::*;
use serde_json::json;

fn at(x: f64, y: f64) -> Value {
    json!([[1, 0, x], [0, 1, y]])
}

fn file(children: Value) -> Value {
    json!({"name": "Fixture", "schemaVersion": 0, "document": {"id": "0:0", "name": "Document", "type": "DOCUMENT", "children": [
        {"id": "0:1", "name": "Page", "type": "CANVAS", "children": children}
    ]}})
}

fn named<'a>(doc: &'a Document, name: &str) -> &'a Node {
    doc.nodes().find(|n| n.name == name).unwrap_or_else(|| panic!("no node {name}"))
}

/// A stroke-only icon vector as `geometry=paths` returns it: no fills, one visible stroke.
fn stroke_only_vector(id: &str, name: &str, stroke: Value) -> Value {
    json!({"id": id, "name": name, "type": "VECTOR", "relativeTransform": at(0.0, 0.0), "size": {"x": 10, "y": 10},
           "fills": [], "strokes": [stroke], "strokeWeight": 2,
           "fillGeometry": [],
           "strokeGeometry": [{"path": "M 0 0 L 10 0 L 10 2 L 0 2 Z", "windingRule": "NONZERO"}],
           "styles": {"stroke": "S:stroke"}})
}

#[test]
fn stroke_only_vector_shared_stroke_style_keeps_paints() {
    let stroke = json!({"type": "SOLID", "color": {"r": 1, "g": 0, "b": 0, "a": 1}});
    let mut v = file(json!([stroke_only_vector("1:1", "Icon", stroke)]));
    v["styles"] = json!({"S:stroke": {"key": "k", "name": "Brand/Stroke", "styleType": "FILL"}});
    let (doc, _) = import(&v, &no_images).unwrap();
    let icon = named(&doc, "Icon");
    assert!(matches!(icon.kind, NodeKind::Vector { .. }));
    let style = doc.style("S:stroke").expect("shared stroke style is created");
    match &style.kind {
        StyleKind::Paint { paints } => assert_eq!(paints.len(), 1, "shared stroke style must keep the stroke paint, got {paints:?}"),
        k => panic!("unexpected style kind {k:?}"),
    }
}

#[test]
fn public_rest_ignores_region_fills_and_private_fig_handoff() {
    let network = json!({
        "vertices": [{"x": 0, "y": 0}, {"x": 10, "y": 0}, {"x": 10, "y": 10}],
        "segments": [{"a": 0, "b": 1}, {"a": 1, "b": 2}, {"a": 2, "b": 0}],
        "regions": [{"loops": [[0, 1, 2]], "winding": "nonZero", "fills": [{"type": "solid", "color": {"r": 0, "g": 1, "b": 0}}],
                     "paint_space": {"width": 10, "height": 10, "transform": [1, 0, 0, 1, 5, 5]},
                     "_figRegionFills": [{"type": "SOLID", "color": {"r": 1, "g": 0, "b": 0}}]}]
    });
    let node = json!({"id": "1:1", "name": "Vector", "type": "VECTOR", "relativeTransform": at(0.0, 0.0),
                      "size": {"x": 10, "y": 10}, "vectorNetwork": network});
    let (doc, _) = import(&file(json!([node])), &no_images).unwrap();
    let vector = named(&doc, "Vector");
    let NodeKind::Vector { network } = &vector.kind else { panic!("{:#?}", vector.kind) };
    assert!(network.regions[0].fills.is_none());
    assert!(network.regions[0].paint_space.is_none());
}

#[test]
fn stroke_colour_variable_on_outlined_vector_is_kept() {
    let stroke = json!({"type": "SOLID", "color": {"r": 1, "g": 0, "b": 0, "a": 1}, "boundVariables": {"color": alias(BRAND)}});
    let mut node = stroke_only_vector("1:1", "Icon", stroke);
    node.as_object_mut().unwrap().remove("styles");
    node["boundVariables"] = json!({"strokes": [alias(BRAND)]});
    let (doc, warnings) = import_with(&file(json!([node])), Some(&variables_json()), &no_images).unwrap();
    let icon = named(&doc, "Icon");
    // The stroke paint now paints the outline as its fill: its colour token must follow it.
    assert!(
        icon.bound.values().any(|v| v == BRAND),
        "colour variable bound on the outlined stroke was dropped; bound={:?} warnings={warnings:?}",
        icon.bound
    );
}

#[test]
fn thousands_of_distinct_style_references_import_in_linear_time() {
    // Each reference used to search every style imported so far (quadratic in their number).
    let fill = json!({"type": "SOLID", "color": {"r": 1, "g": 0, "b": 0, "a": 1}});
    let n = 20_000;
    let children: Vec<Value> = (0..n)
        .map(|i| {
            json!({"id": format!("1:{i}"), "name": "R", "type": "RECTANGLE", "relativeTransform": at(0.0, 0.0), "size": {"x": 10, "y": 10},
                   "fills": [fill], "styles": {"fill": format!("S:{i}")}})
        })
        .collect();
    let v = file(Value::Array(children));
    let start = std::time::Instant::now();
    let (doc, _) = import(&v, &no_images).unwrap();
    assert!(start.elapsed() < std::time::Duration::from_secs(10), "{:?}", start.elapsed());
    assert_eq!(doc.styles.len(), n);
}

#[test]
fn a_board_field_becomes_the_nodes_board_item() {
    let frame = json!({"id": "1:1", "name": "Note", "type": "FRAME", "relativeTransform": at(0.0, 0.0), "size": {"x": 200, "y": 200},
                       "board": {"type": "sticky", "author": "A\u{7}"}});
    let (doc, warnings) = import(&file(json!([frame])), &no_images).unwrap();
    assert_eq!(named(&doc, "Note").board, Some(figcraft_doc::BoardItem::Sticky { author: "A".into() }));
    assert!(!warnings.iter().any(|w| w.contains("board item")), "{warnings:?}");
}

/// A code block keeps its language, a table is a table, and a stamp sits on the layer under its
/// middle (stamps never on each other), or on nothing.
#[test]
fn code_block_table_and_stamp_board_fields() {
    let frame = |id: &str, name: &str, x: f64, size: f64, board: Value| json!({"id": id, "name": name, "type": "FRAME", "relativeTransform": at(x, 0.0), "size": {"x": size, "y": size}, "board": board});
    let layers = json!([
        frame("1:1", "Code", 0.0, 300.0, json!({"type": "codeBlock", "language": "rust"})),
        frame("1:2", "Table", 400.0, 200.0, json!({"type": "table"})),
        frame("1:3", "On code", 100.0, 40.0, json!({"type": "stamp", "stamp": "star"})),
        frame("1:4", "On top", 110.0, 40.0, json!({"type": "stamp", "stamp": "heart"})),
        frame("1:5", "Alone", 2000.0, 40.0, json!({"type": "stamp", "stamp": "check"})),
    ]);
    let (doc, warnings) = import(&file(layers), &no_images).unwrap();
    use figcraft_doc::{BoardItem, CodeLanguage, Stamp};
    assert_eq!(named(&doc, "Code").board, Some(BoardItem::CodeBlock { language: CodeLanguage::Rust }));
    assert_eq!(named(&doc, "Table").board, Some(BoardItem::Table));
    let code = Some(named(&doc, "Code").id);
    assert_eq!(named(&doc, "On code").board, Some(BoardItem::Stamp { stamp: Stamp::Star, author: String::new(), on: code }));
    assert_eq!(
        named(&doc, "On top").board,
        Some(BoardItem::Stamp { stamp: Stamp::Heart, author: String::new(), on: code }),
        "not on the stamp under it"
    );
    assert!(matches!(named(&doc, "Alone").board, Some(BoardItem::Stamp { on: None, .. })));
    assert!(!warnings.iter().any(|w| w.contains("board item")), "{warnings:?}");
}

#[test]
fn junk_board_fields_are_ignored_with_a_warning() {
    for junk in [
        json!(5),
        json!({"type": "nope"}),
        json!({"type": "shape", "shape": "blob"}),
        json!({"type": "connector"}),
        json!({"type": "codeBlock", "language": "klingon"}),
        json!({"type": "codeBlock"}),
        json!({"type": "stamp", "stamp": "confetti"}),
        json!({"type": "stamp", "stamp": 7}),
    ] {
        let frame =
            json!({"id": "1:1", "name": "Junk", "type": "FRAME", "relativeTransform": at(0.0, 0.0), "size": {"x": 20, "y": 20}, "board": junk});
        let (doc, warnings) = import(&file(json!([frame])), &no_images).unwrap();
        assert!(named(&doc, "Junk").board.is_none(), "{junk}");
        assert!(warnings.iter().any(|w| w.contains("unknown board item on Junk was ignored")), "{junk}: {warnings:?}");
    }
    // A sticky is a frame holding its layers: on a rectangle the item is ignored.
    let rect = json!({"id": "1:2", "name": "Rect", "type": "RECTANGLE", "relativeTransform": at(0.0, 0.0), "size": {"x": 20, "y": 20},
                      "board": {"type": "sticky", "author": "A"}});
    let (doc, warnings) = import(&file(json!([rect])), &no_images).unwrap();
    assert!(named(&doc, "Rect").board.is_none());
    assert!(warnings.iter().any(|w| w.contains("unknown board item on Rect was ignored")), "{warnings:?}");
}

#[test]
fn a_group_with_zero_horizontal_scale_keeps_its_imported_bounds() {
    let group = json!({"id": "1:1", "name": "Group", "type": "GROUP", "size": {"x": 8, "y": 6},
        "relativeTransform": [[0, 0, 0], [0, 1, 0]], "children": [
            {"id": "1:2", "name": "Child", "type": "RECTANGLE", "relativeTransform": at(2.0, 1.0), "size": {"x": 4, "y": 3}}
        ]});
    let (doc, warnings) = import(&file(json!([group])), &no_images).unwrap();
    let group = named(&doc, "Group");
    let child = named(&doc, "Child");
    assert!(warnings.iter().any(|w| w.contains("kept its imported bounds")), "{warnings:?}");
    assert_eq!((group.width, group.height), (8.0, 6.0));
    assert_eq!((child.parent, child.width, child.height), (Some(group.id), 4.0, 3.0));
}
