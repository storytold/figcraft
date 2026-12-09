//! Ruler guides in `.fig` files: a page's and a frame's `guides`, as a synthetic file saved from
//! Figma's web app wrote them, and read back on import.

use std::collections::BTreeMap;

use figcraft_doc::{Document, Guide, NodeId, NodeKind};

use super::kiwi::Kv;
use super::{Archive, EXPORT_SCHEMA, decode_canvas, export, import, pack_canvas};

/// A document with a page guide at `page` and a frame guide at `frame` (both vertical and
/// horizontal), and the frame's id.
fn doc_with(page: &[Guide], frame: &[Guide]) -> (Document, NodeId) {
    let mut doc = Document::new("t");
    let p = doc.first_page().unwrap();
    let f = doc.create(p, NodeKind::Frame, "Frame 1", 1000.0, 500.0, 400.0, 300.0).unwrap();
    doc.node_mut(p).unwrap().guides = page.to_vec();
    doc.node_mut(f).unwrap().guides = frame.to_vec();
    (doc, f)
}

fn vertical(offset: f64) -> Guide {
    Guide { vertical: true, offset }
}

fn horizontal(offset: f64) -> Guide {
    Guide { vertical: false, offset }
}

/// The `guides` of the CANVAS record and of the FRAME record, as (axis, offset, sessionID, localID).
type Written = Option<Vec<(String, f32, u64, u64)>>;

fn written(doc: &Document) -> (Written, Written, Vec<String>) {
    let (bytes, warnings) = export(doc, None).unwrap();
    let archive = Archive::open(&bytes).unwrap();
    let (schema, message) = decode_canvas(&archive.canvas).unwrap();
    let msg = schema.decode_message(schema.find("Message").unwrap(), &message).unwrap();
    let nodes = msg.get("nodeChanges").unwrap().list();
    let of = |ty: &str| {
        let n = nodes
            .iter()
            .find(|n| n.get("type").and_then(Kv::str) == Some(ty) && n.get("name").and_then(Kv::str) != Some("Internal Only Canvas"))
            .unwrap();
        n.get("guides").map(|g| {
            g.list()
                .iter()
                .map(|x| {
                    let id = x.get("guid").unwrap();
                    (
                        x.get("axis").and_then(Kv::str).unwrap().to_string(),
                        x.get("offset").and_then(Kv::f64).unwrap() as f32,
                        id.get("sessionID").and_then(Kv::f64).unwrap() as u64,
                        id.get("localID").and_then(Kv::f64).unwrap() as u64,
                    )
                })
                .collect()
        })
    };
    (of("CANVAS"), of("FRAME"), warnings)
}

/// A component with a vertical guide at 24 that holds a frame with a vertical guide at 7, and an instance of it as the
/// engine makes one: its root a copy of the main's, guides included, and its layer mirroring the main's. Returns the
/// instance.
fn component_and_instance() -> (Document, NodeId) {
    let mut doc = Document::new("t");
    let p = doc.first_page().unwrap();
    let kind = NodeKind::Component { description: String::new(), props: BTreeMap::new(), prop_order: Vec::new() };
    let main = doc.create(p, kind, "Card", 0.0, 0.0, 200.0, 100.0).unwrap();
    let inner = doc.create(main, NodeKind::Frame, "Inner", 20.0, 30.0, 100.0, 50.0).unwrap();
    doc.node_mut(main).unwrap().guides = vec![vertical(24.0)];
    doc.node_mut(inner).unwrap().guides = vec![vertical(7.0)];
    let inst = doc.alloc_id();
    let mut root = doc.node(main).unwrap().clone();
    (root.id, root.kind, root.parent, root.source) = (inst, NodeKind::Instance { component: main, props: BTreeMap::new() }, None, Some(main));
    root.children.clear();
    doc.insert(root, p, None).unwrap();
    let mut layer = doc.node(inner).unwrap().clone();
    (layer.id, layer.parent, layer.source) = (doc.alloc_id(), None, Some(inner));
    doc.insert(layer, inst, None).unwrap();
    (doc, inst)
}

/// The `guides` of every instance override row in the file, as (axis, offset).
fn overridden(doc: &Document) -> Vec<Vec<(String, f32)>> {
    let (bytes, _) = export(doc, None).unwrap();
    let archive = Archive::open(&bytes).unwrap();
    let (schema, message) = decode_canvas(&archive.canvas).unwrap();
    let msg = schema.decode_message(schema.find("Message").unwrap(), &message).unwrap();
    let nodes = msg.get("nodeChanges").unwrap().list();
    let rows = nodes.iter().flat_map(|n| n.get("symbolData").and_then(|d| d.get("symbolOverrides")).map(Kv::list).unwrap_or_default());
    rows.filter_map(|row| row.get("guides"))
        .map(|g| {
            g.list()
                .iter()
                .map(|x| (x.get("axis").and_then(Kv::str).unwrap().to_string(), x.get("offset").and_then(Kv::f64).unwrap() as f32))
                .collect()
        })
        .collect()
}

#[test]
fn a_page_guide_at_120_and_a_frame_guide_at_40_are_written_as_figma_writes_them() {
    let (doc, _) = doc_with(&[horizontal(120.0), vertical(120.0)], &[horizontal(40.0), vertical(40.0)]);
    let (page, frame, warnings) = written(&doc);
    // Axis Y is a horizontal guide and X a vertical one; the offsets are the ruler readings (a frame's in its own
    // coordinates); localID is 1 and sessionID counts the file's guides from 3.
    assert_eq!(page, Some(vec![("Y".into(), 120.0, 3, 1), ("X".into(), 120.0, 4, 1)]));
    assert_eq!(frame, Some(vec![("Y".into(), 40.0, 5, 1), ("X".into(), 40.0, 6, 1)]));
    assert!(warnings.iter().all(|w| !w.contains("ruler guides")), "{warnings:?}");
}

#[test]
fn a_frame_without_guides_and_a_page_without_guides_write_no_field() {
    let (doc, _) = doc_with(&[], &[]);
    let (page, frame, warnings) = written(&doc);
    assert_eq!(page, None);
    assert_eq!(frame, None);
    assert!(warnings.iter().all(|w| !w.contains("ruler guides")), "{warnings:?}");
}

#[test]
fn a_frame_guide_is_not_shifted_by_the_frames_position() {
    let (doc, _) = doc_with(&[], &[vertical(78.0)]);
    let (_, frame, _) = written(&doc);
    assert_eq!(frame, Some(vec![("X".into(), 78.0, 3, 1)]));
}

#[test]
fn an_instance_overrides_guides_only_where_they_differ_from_its_mains() {
    let (mut doc, inst) = component_and_instance();
    // Untouched: the instance's guides and its layer's are the main's.
    assert_eq!(overridden(&doc), Vec::<Vec<(String, f32)>>::new());
    // Its own guide: one override, on the instance.
    doc.node_mut(inst).unwrap().guides = vec![horizontal(60.0)];
    assert_eq!(overridden(&doc), vec![vec![("Y".to_string(), 60.0)]]);
    // Its guides removed: an empty list, or it would show the main's.
    doc.node_mut(inst).unwrap().guides.clear();
    assert_eq!(overridden(&doc), vec![Vec::new()]);
}

#[test]
fn a_guide_whose_offset_is_not_finite_is_left_out() {
    let (doc, _) = doc_with(&[vertical(f64::NAN), vertical(10.0), horizontal(f64::INFINITY)], &[horizontal(f64::NEG_INFINITY)]);
    let (page, frame, _) = written(&doc);
    assert_eq!(page, Some(vec![("X".into(), 10.0, 3, 1)]));
    assert_eq!(frame, None);
}

#[test]
fn the_schema_numbers_the_guides() {
    let s = super::kiwi::Schema::parse(super::export::SCHEMA).unwrap();
    let def = |n: &str| s.defs.iter().find(|d| d.name == n).unwrap();
    let field = |d: &str, f: &str| def(d).fields.iter().find(|x| x.name == f).unwrap().value;
    assert_eq!(field("NodeChange", "guides"), 138);
    assert_eq!(field("Guide", "axis"), 1);
    assert_eq!(field("Guide", "offset"), 2);
    assert_eq!(field("Guide", "guid"), 3);
    let axis = def("Axis");
    assert_eq!(axis.fields.iter().find(|x| x.name == "X").unwrap().value, 0);
    assert_eq!(axis.fields.iter().find(|x| x.name == "Y").unwrap().value, 1);
}

/// `doc` written to a `.fig` file and imported again, with the import's warnings.
fn round_trip(doc: &Document) -> (Document, Vec<String>) {
    let (bytes, _) = export(doc, None).unwrap();
    import(&bytes, "t").unwrap()
}

/// The guides of the layer named `name` in `doc`.
fn guides_of<'d>(doc: &'d Document, name: &str) -> &'d [Guide] {
    doc.nodes().find(|n| n.name == name).unwrap_or_else(|| panic!("no layer {name}")).guides()
}

#[test]
fn page_and_frame_guides_survive_export_and_import() {
    let page = [horizontal(120.0), vertical(120.0), vertical(-30.5)];
    let frame = [horizontal(40.0), vertical(12.25)];
    let (doc, _) = doc_with(&page, &frame);
    let (back, warnings) = round_trip(&doc);
    assert_eq!(guides_of(&back, "Page 1"), page);
    // A frame's guides stay in its own coordinates, not moved by where the frame sits.
    assert_eq!(guides_of(&back, "Frame 1"), frame);
    assert!(warnings.iter().all(|w| !w.contains("ruler guides")), "{warnings:?}");
}

#[test]
fn a_page_and_a_frame_without_guides_import_without_guides() {
    let (doc, _) = doc_with(&[], &[]);
    let (back, _) = round_trip(&doc);
    assert!(guides_of(&back, "Page 1").is_empty());
    assert!(guides_of(&back, "Frame 1").is_empty());
}

#[test]
fn an_instance_imports_its_own_guides_over_its_mains() {
    let instance = |d: &Document| d.nodes().find(|n| matches!(n.kind, NodeKind::Instance { .. })).unwrap().guides().to_vec();
    let main = |d: &Document| d.nodes().find(|n| matches!(n.kind, NodeKind::Component { .. })).unwrap().guides().to_vec();
    let (mut doc, inst) = component_and_instance();
    // Untouched: the instance shows its main's guides, and its layer the main layer's.
    let (back, _) = round_trip(&doc);
    assert_eq!(main(&back), [vertical(24.0)]);
    assert_eq!(instance(&back), [vertical(24.0)]);
    let inner: Vec<&[Guide]> = back.nodes().filter(|n| n.name == "Inner").map(|n| n.guides()).collect();
    assert_eq!(inner, [[vertical(7.0)], [vertical(7.0)]]);
    // Its own guides win over the main's.
    doc.node_mut(inst).unwrap().guides = vec![horizontal(60.0)];
    let (back, _) = round_trip(&doc);
    assert_eq!(instance(&back), [horizontal(60.0)]);
    assert_eq!(main(&back), [vertical(24.0)]);
    // Its guides removed: none, not the main's.
    doc.node_mut(inst).unwrap().guides.clear();
    let (back, _) = round_trip(&doc);
    assert_eq!(instance(&back), Vec::<Guide>::new());
    assert_eq!(main(&back), [vertical(24.0)]);
}

/// Replace field `key` of record `v` with `value`.
fn set<'s>(v: &mut Kv<'s>, key: &'s str, value: Kv<'s>) {
    let Kv::Object(fields) = v else { panic!("not a record") };
    fields.retain(|(k, _)| *k != key);
    fields.push((key, value));
}

/// A `Guide` record with the fields given.
fn guide_kv(axis: Option<&'static str>, offset: Option<f32>) -> Kv<'static> {
    let mut fields = Vec::new();
    if let Some(a) = axis {
        fields.push(("axis", Kv::Enum(a)));
    }
    if let Some(x) = offset {
        fields.push(("offset", Kv::Float(x)));
    }
    Kv::Object(fields)
}

/// The message of `doc`'s `.fig` export with the page's `guides` replaced by `page` and the frame's by `frame`, handed
/// to `then`.
fn with_guides<R>(page: Vec<Kv<'static>>, frame: Vec<Kv<'static>>, then: impl FnOnce(&Kv) -> R) -> R {
    let (doc, _) = doc_with(&[vertical(1.0)], &[vertical(1.0)]);
    let (bytes, _) = export(&doc, None).unwrap();
    let archive = Archive::open(&bytes).unwrap();
    let (schema, message) = decode_canvas(&archive.canvas).unwrap();
    let mut msg = schema.decode_message(schema.find("Message").unwrap(), &message).unwrap();
    let Kv::Object(fields) = &mut msg else { panic!("no message") };
    let Some((_, Kv::Array(nodes))) = fields.iter_mut().find(|(k, _)| *k == "nodeChanges") else { panic!("no nodeChanges") };
    let (mut page, mut frame) = (Some(page), Some(frame));
    for n in nodes.iter_mut() {
        match n.get("type").and_then(Kv::str) {
            Some("CANVAS") if n.get("name").and_then(Kv::str) == Some("Page 1") => set(n, "guides", Kv::Array(page.take().unwrap())),
            Some("FRAME") => set(n, "guides", Kv::Array(frame.take().unwrap())),
            _ => {}
        }
    }
    then(&msg)
}

#[test]
fn a_file_with_more_guides_than_a_layer_keeps_and_guides_missing_fields_opens() {
    // More guides than a layer keeps (the editor's limit) on the page; guides missing their axis, their offset or both
    // on the frame.
    let page = (0..12_000).map(|i| guide_kv(Some("Y"), Some(i as f32))).collect();
    let frame = vec![guide_kv(None, Some(5.0)), guide_kv(Some("Y"), None), guide_kv(None, None), guide_kv(Some("X"), Some(3.0))];
    let canvas = with_guides(page, frame, |msg| pack_canvas(EXPORT_SCHEMA, msg).unwrap());
    let (back, warnings) = import(&canvas, "t").unwrap();
    assert_eq!(guides_of(&back, "Frame 1"), [vertical(3.0)]);
    let page = guides_of(&back, "Page 1");
    assert_eq!(page.len(), 10_000);
    assert_eq!(page[..2], [horizontal(0.0), horizontal(1.0)]);
    assert_eq!(page[9_999], horizontal(9_999.0));
    // The rest are noted, once.
    let notes: Vec<&String> = warnings.iter().filter(|w| w.contains("guides")).collect();
    assert_eq!(notes, ["ruler guides past 10000 on one layer were skipped"], "{warnings:?}");
}

#[test]
fn a_document_with_as_many_guides_as_the_editor_allows_survives_export_and_import() {
    // Thousands of guides on a page and on a frame, the page's up to the editor's limit, come back whole and unnoted.
    let page: Vec<Guide> = (0..10_000).map(|i| if i % 2 == 0 { vertical(f64::from(i)) } else { horizontal(-f64::from(i)) }).collect();
    let frame: Vec<Guide> = (0..1_500).map(|i| vertical(f64::from(i) + 0.5)).collect();
    let (doc, _) = doc_with(&page, &frame);
    let (back, warnings) = round_trip(&doc);
    assert_eq!(guides_of(&back, "Page 1"), page);
    assert_eq!(guides_of(&back, "Frame 1"), frame);
    assert!(warnings.iter().all(|w| !w.contains("guides")), "{warnings:?}");
}

#[test]
fn a_guide_whose_offset_is_not_finite_is_not_imported() {
    // The encoder refuses such a float, so the decoded message goes to the mapping and the importer directly.
    let page = vec![guide_kv(Some("X"), Some(f32::NAN)), guide_kv(Some("Y"), Some(-8.0))];
    let frame = vec![guide_kv(Some("Y"), Some(f32::INFINITY)), guide_kv(Some("X"), Some(f32::NEG_INFINITY)), guide_kv(Some("X"), Some(3.0))];
    let (json, _, _) = with_guides(page, frame, |msg| super::map::to_rest(msg, "t", 10_000));
    let (back, _) = crate::rest::import_fig(&json, &|_| None).unwrap();
    assert_eq!(guides_of(&back, "Page 1"), [horizontal(-8.0)]);
    assert_eq!(guides_of(&back, "Frame 1"), [vertical(3.0)]);
}

/// A schema with what [`a_cached_library_component_and_its_placed_instance_keep_their_guides`] writes.
const LIBRARY_SCHEMA: &str = "
enum NodeType NONE DOCUMENT CANVAS FRAME SYMBOL INSTANCE
enum Axis X Y
struct GUID uint sessionID, uint localID
struct Vector float x, float y
struct Matrix float m00, float m01, float m02, float m10, float m11, float m12
message ParentIndex GUID guid, string position
message GUIDPath GUID[] guids
message Guide Axis axis, float offset, GUID guid
message SymbolData GUID symbolID, NodeChange[] symbolOverrides
message NodeChange GUID guid, ParentIndex parentIndex, NodeType type, string name, bool internalOnly, Vector size, Matrix transform, SymbolData symbolData, Guide[] guides, GUIDPath guidPath
message Message NodeChange[] nodeChanges
";

/// A cached library component (on an internal-only page) with a vertical guide at 24 holding a frame with a horizontal
/// guide at 7, and an instance of it placed on the page.
#[test]
fn a_cached_library_component_and_its_placed_instance_keep_their_guides() {
    use super::tests::{arr, at, canvas, g, node, o, xy};
    let guide = |axis: &'static str, offset: f32| o(vec![("axis", Kv::Enum(axis)), ("offset", Kv::Float(offset)), ("guid", g(90))]);
    let nodes = vec![
        node(0, None, "DOCUMENT", "D", vec![]),
        node(1, Some((0, "!")), "CANVAS", "P", vec![]),
        node(2, Some((0, "~")), "CANVAS", "Internal", vec![("internalOnly", Kv::Bool(true))]),
        node(
            5,
            Some((2, "!")),
            "SYMBOL",
            "Library card",
            vec![("size", xy(200.0, 100.0)), ("transform", at(0.0, 0.0)), ("guides", arr(vec![guide("X", 24.0)]))],
        ),
        node(
            6,
            Some((5, "!")),
            "FRAME",
            "Library inner",
            vec![("size", xy(100.0, 50.0)), ("transform", at(20.0, 30.0)), ("guides", arr(vec![guide("Y", 7.0)]))],
        ),
        node(
            20,
            Some((1, "!")),
            "INSTANCE",
            "Placed",
            vec![("size", xy(200.0, 100.0)), ("transform", at(300.0, 0.0)), ("symbolData", o(vec![("symbolID", g(5))]))],
        ),
    ];
    let schema = super::kiwi::Schema::parse(LIBRARY_SCHEMA).unwrap();
    let (doc, _) = import(&canvas(&schema, &o(vec![("nodeChanges", arr(nodes))])), "x").unwrap();
    let card = doc.nodes().find(|n| n.name == "Library card").unwrap();
    assert!(doc.is_remote(card.id), "the main is a cached library component");
    assert_eq!(card.guides(), [vertical(24.0)]);
    let inner: Vec<&[Guide]> = doc.nodes().filter(|n| n.name == "Library inner").map(|n| n.guides()).collect();
    assert!(!inner.is_empty() && inner.iter().all(|g| *g == [horizontal(7.0)]), "{inner:?}");
    assert_eq!(guides_of(&doc, "Placed"), [vertical(24.0)]);
}
