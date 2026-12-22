//! A file that sets paddings per side leaves `stackPaddingRight` / `stackPaddingBottom` out when
//! that side is 0: such a layer imports with no padding there, not its left / top one (#2914). A
//! file whose schema predates those fields keeps one padding for both ends of an axis.

use figcraft_doc::{Document, Node};

use super::kiwi::{Kv, Schema};
use super::tests::{arr, at, canvas, e, f, g, node, o, s, xy};
use super::*;

const SCHEMA: &str = "
enum NodeType NONE DOCUMENT CANVAS FRAME ROUNDED_RECTANGLE SYMBOL INSTANCE
enum StackMode NONE HORIZONTAL VERTICAL
enum StackSize FIXED RESIZE_TO_FIT RESIZE_TO_FIT_WITH_IMPLICIT_SIZE
struct GUID uint sessionID, uint localID
struct Vector float x, float y
struct Matrix float m00, float m01, float m02, float m10, float m11, float m12
message ParentIndex GUID guid, string position
message GUIDPath GUID[] guids
message SymbolData GUID symbolID, NodeChange[] symbolOverrides
message NodeChange GUID guid, ParentIndex parentIndex, NodeType type, string name, bool internalOnly, GUID overriddenSymbolID, Vector size, Matrix transform, SymbolData symbolData, StackMode stackMode, StackSize stackPrimarySizing, float stackSpacing, float stackHorizontalPadding, float stackVerticalPadding, float stackPaddingRight, float stackPaddingBottom, NodeChange[] derivedSymbolData, GUIDPath guidPath
message Message NodeChange[] nodeChanges
";

/// The schema of a file written before paddings were set per side.
fn legacy() -> Schema {
    Schema::parse(&SCHEMA.replace(", float stackPaddingRight, float stackPaddingBottom", "")).unwrap()
}

fn import_with(schema: &Schema, nodes: Vec<Kv<'static>>) -> Document {
    let mut all = vec![node(0, None, "DOCUMENT", "D", vec![]), node(1, Some((0, "!")), "CANVAS", "P", vec![])];
    all.extend(nodes);
    import(&canvas(schema, &o(vec![("nodeChanges", arr(all))])), "x").unwrap().0
}

fn import_nodes(nodes: Vec<Kv<'static>>) -> Document {
    import_with(&Schema::parse(SCHEMA).unwrap(), nodes)
}

fn find<'d>(doc: &'d Document, name: &str) -> &'d Node {
    doc.nodes().find(|n| n.name == name).unwrap_or_else(|| panic!("no layer {name}"))
}

/// Padding [top, right, bottom, left] of the layer named `name`.
fn padding(doc: &Document, name: &str) -> [f64; 4] {
    find(doc, name).layout.as_ref().unwrap_or_else(|| panic!("{name} has no auto layout")).padding
}

/// A 200 x 136 vertical hug frame `name` with paddings `pads` (field, value) holding a 100 px
/// rectangle: 36 at the top and nothing below fills its height exactly.
fn column(id: u64, ty: &'static str, name: &str, pads: Vec<(&'static str, Kv<'static>)>) -> Vec<Kv<'static>> {
    let mut fields = vec![
        ("size", xy(200.0, 136.0)),
        ("transform", at(0.0, 0.0)),
        ("stackMode", e("VERTICAL")),
        ("stackPrimarySizing", e("RESIZE_TO_FIT_WITH_IMPLICIT_SIZE")),
    ];
    fields.extend(pads);
    vec![
        node(id, Some((1, "!")), ty, name, fields),
        node(id + 1, Some((id, "!")), "ROUNDED_RECTANGLE", "Box", vec![("size", xy(200.0, 100.0)), ("transform", at(0.0, 36.0))]),
    ]
}

#[test]
fn a_missing_bottom_padding_is_zero_not_the_top_one() {
    let doc = import_nodes(column(5, "FRAME", "Column", vec![("stackVerticalPadding", f(36.0))]));
    assert_eq!(padding(&doc, "Column"), [36.0, 0.0, 0.0, 0.0]);
}

#[test]
fn a_missing_right_padding_is_zero_not_the_left_one() {
    let doc = import_nodes(column(5, "FRAME", "Column", vec![("stackHorizontalPadding", f(12.0)), ("stackVerticalPadding", f(36.0))]));
    assert_eq!(padding(&doc, "Column"), [36.0, 0.0, 0.0, 12.0]);
}

#[test]
fn stored_far_paddings_are_kept() {
    let pads =
        vec![("stackHorizontalPadding", f(4.0)), ("stackVerticalPadding", f(36.0)), ("stackPaddingRight", f(8.0)), ("stackPaddingBottom", f(16.0))];
    let doc = import_nodes(column(5, "FRAME", "Column", pads));
    assert_eq!(padding(&doc, "Column"), [36.0, 8.0, 16.0, 4.0]);
}

#[test]
fn a_file_without_per_side_paddings_keeps_one_padding_per_axis() {
    let pads = vec![("stackHorizontalPadding", f(12.0)), ("stackVerticalPadding", f(36.0))];
    let doc = import_with(&legacy(), column(5, "FRAME", "Column", pads));
    assert_eq!(padding(&doc, "Column"), [36.0, 12.0, 36.0, 12.0]);
}

#[test]
fn an_instance_takes_its_mains_far_paddings() {
    let mut nodes = column(5, "SYMBOL", "Stored", vec![("stackVerticalPadding", f(36.0)), ("stackPaddingBottom", f(16.0))]);
    nodes.extend(column(10, "SYMBOL", "Missing", vec![("stackVerticalPadding", f(36.0))]));
    for (id, name, main) in [(20, "StoredCopy", 5), (21, "MissingCopy", 10)] {
        nodes.push(node(
            id,
            Some((1, "\"")),
            "INSTANCE",
            name,
            vec![("size", xy(200.0, 152.0)), ("transform", at(300.0, 0.0)), ("symbolData", o(vec![("symbolID", g(main))]))],
        ));
    }
    let doc = import_nodes(nodes);
    assert_eq!(padding(&doc, "Stored"), [36.0, 0.0, 16.0, 0.0]);
    assert_eq!(padding(&doc, "StoredCopy")[2], 16.0);
    assert_eq!(padding(&doc, "Missing"), [36.0, 0.0, 0.0, 0.0]);
    assert_eq!(padding(&doc, "MissingCopy")[2], 0.0);
}

/// An instance `name` of main `main`, with further `symbolData` fields.
fn instance(id: u64, parent: (u64, &str), name: &str, main: u64, symbol: Vec<(&'static str, Kv<'static>)>) -> Kv<'static> {
    let mut data = vec![("symbolID", g(main))];
    data.extend(symbol);
    node(id, Some(parent), "INSTANCE", name, vec![("size", xy(200.0, 136.0)), ("transform", at(300.0, 0.0)), ("symbolData", o(data))])
}

#[test]
fn a_cached_library_component_gets_no_missing_bottom_padding() {
    let mut nodes = vec![node(2, Some((0, "~")), "CANVAS", "Internal", vec![("internalOnly", Kv::Bool(true))])];
    let mut main = column(5, "SYMBOL", "Library column", vec![("stackVerticalPadding", f(36.0))]);
    let Kv::Object(fields) = &mut main[0] else { panic!("not a node") };
    fields.iter_mut().find(|(k, _)| *k == "parentIndex").unwrap().1 = o(vec![("guid", g(2)), ("position", s("!"))]);
    nodes.extend(main);
    nodes.push(instance(20, (1, "!"), "Placed", 5, vec![]));
    let doc = import_nodes(nodes);
    assert!(doc.is_remote(find(&doc, "Library column").id), "the main is a cached library component");
    assert_eq!(padding(&doc, "Library column"), [36.0, 0.0, 0.0, 0.0]);
    assert_eq!(padding(&doc, "Placed")[2], 0.0);
}

#[test]
fn a_swapped_instance_takes_the_far_paddings_of_the_main_it_was_swapped_to() {
    // "Plain" leaves its bottom padding out and "Padded" stores one. "Card" holds an instance of
    // "Plain", which a placed "Card" swaps for "Padded".
    let mut nodes = column(5, "SYMBOL", "Plain", vec![("stackVerticalPadding", f(36.0))]);
    nodes.extend(column(10, "SYMBOL", "Padded", vec![("stackVerticalPadding", f(36.0)), ("stackPaddingBottom", f(16.0))]));
    nodes.push(node(30, Some((1, "#")), "SYMBOL", "Card", vec![("size", xy(200.0, 152.0)), ("transform", at(0.0, 400.0))]));
    nodes.push(instance(31, (30, "!"), "Slot", 5, vec![]));
    let swap = o(vec![("guidPath", o(vec![("guids", arr(vec![g(31)]))])), ("overriddenSymbolID", g(10))]);
    nodes.push(instance(40, (1, "$"), "Placed card", 30, vec![("symbolOverrides", arr(vec![swap]))]));
    let doc = import_nodes(nodes);
    assert_eq!(padding(&doc, "Slot")[2], 0.0);
    let placed = find(&doc, "Placed card");
    let slot = doc.node(placed.children[0]).unwrap();
    assert_eq!(slot.layout.as_ref().expect("the swapped copy has auto layout").padding[2], 16.0);
}
