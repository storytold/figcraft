//! Variable font axes a `.fig` text sets itself (`fontVariations`), on the layer and on its styled
//! runs, on import: an explicit optical size wins over the one taken from the text size, the other
//! axes are kept as given, and junk entries are left out. Messages built in code.

use std::collections::BTreeMap;

use figcraft_doc::{Document, TextData};
use serde_json::Value;

use super::kiwi::Kv;

type Fields = Vec<(&'static str, Kv<'static>)>;

fn object(fields: Fields) -> Kv<'static> {
    Kv::Object(fields)
}

fn guid(id: u64) -> Kv<'static> {
    object(vec![("sessionID", Kv::Uint(9)), ("localID", Kv::Uint(id))])
}

fn node(id: u64, ty: &'static str, name: &str, parent: u64, mut more: Fields) -> Kv<'static> {
    let mut fields = vec![
        ("guid", guid(id)),
        ("type", Kv::Enum(ty)),
        ("name", Kv::Str(name.into())),
        ("parentIndex", object(vec![("guid", guid(parent)), ("position", Kv::Str("a".into()))])),
    ];
    fields.append(&mut more);
    object(fields)
}

/// A tag as the file writes it: its four bytes as a big-endian number.
fn tag(t: &[u8; 4]) -> Kv<'static> {
    Kv::Uint(u32::from_be_bytes(*t).into())
}

fn axis(tag: Kv<'static>, value: f32) -> Kv<'static> {
    object(vec![("axisTag", tag), ("axisName", Kv::Str("Axis".into())), ("value", Kv::Float(value))])
}

fn variations(axes: Vec<Kv<'static>>) -> (&'static str, Kv<'static>) {
    ("fontVariations", Kv::Array(axes))
}

/// A 20 px Inter text "abcd" whose last two characters are run 5 (`run` its fields), with `more`
/// on the layer.
fn text(id: u64, name: &str, parent: u64, more: Fields, run: Fields) -> Kv<'static> {
    let mut row = vec![("styleID", Kv::Uint(5))];
    row.extend(run);
    let data = object(vec![
        ("characters", Kv::Str("abcd".into())),
        ("characterStyleIDs", Kv::Array(vec![Kv::Uint(0), Kv::Uint(0), Kv::Uint(5), Kv::Uint(5)])),
        ("styleOverrideTable", Kv::Array(vec![object(row)])),
    ]);
    let font = object(vec![("family", Kv::Str("Inter".into())), ("style", Kv::Str("Regular".into())), ("postscript", Kv::Str(String::new()))]);
    let mut fields = vec![("fontName", font), ("fontSize", Kv::Float(20.0)), ("textData", data)];
    fields.extend(more);
    node(id, "TEXT", name, parent, fields)
}

/// The REST JSON of a page holding `nodes`.
fn rest(nodes: Vec<Kv<'static>>) -> Value {
    let base = vec![
        object(vec![("guid", guid(1)), ("type", Kv::Enum("DOCUMENT")), ("name", Kv::Str("Document".into()))]),
        node(2, "CANVAS", "Page", 1, vec![]),
    ];
    let message = object(vec![("nodeChanges", Kv::Array(base.into_iter().chain(nodes).collect()))]);
    super::map::to_rest(&message, "Synthetic axes", crate::rest::MAX_NODES).0
}

fn import(value: &Value) -> Document {
    let (doc, warnings) = crate::rest::import_fig(value, &|_| None).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    doc
}

/// The text layer called `name` (the first, depth first).
fn text_of<'d>(doc: &'d Document, name: &str) -> &'d TextData {
    doc.nodes().find(|n| n.name == name).and_then(|n| n.kind.text()).unwrap()
}

fn axes(pairs: &[(&str, f64)]) -> BTreeMap<String, f64> {
    pairs.iter().map(|(k, v)| (k.to_string(), *v)).collect()
}

/// The variations of the layer, then of the run over "cd".
fn layer_and_run(td: &TextData) -> (BTreeMap<String, f64>, BTreeMap<String, f64>) {
    let run = td.runs.iter().find(|r| r.start == 2 && r.end == 4).unwrap_or_else(|| panic!("no run over cd: {:?}", td.runs));
    (td.style.variations.clone(), run.style.variations.clone())
}

#[test]
fn a_fig_text_and_its_runs_keep_the_axes_they_set() {
    let layer = vec![variations(vec![axis(tag(b"opsz"), 12.0), axis(tag(b"wght"), 650.0)])];
    let run = vec![variations(vec![axis(tag(b"opsz"), 32.0), axis(tag(b"wdth"), 80.0)])];
    let value = rest(vec![text(10, "Label", 2, layer, run)]);
    let mapped = &value["document"]["children"][0]["children"][0];
    assert_eq!(mapped["style"]["fontVariations"], serde_json::json!({"opsz": 12.0, "wght": 650.0}));
    assert_eq!(mapped["styleOverrideTable"]["5"]["fontVariations"], serde_json::json!({"opsz": 32.0, "wdth": 80.0}));
    let doc = import(&value);
    let (layer, run) = layer_and_run(text_of(&doc, "Label"));
    // The explicit optical size stays, rather than the 20 the size would give.
    assert_eq!(layer, axes(&[("opsz", 12.0), ("wght", 650.0)]));
    assert_eq!(run, axes(&[("opsz", 32.0), ("wdth", 80.0)]));
}

#[test]
fn a_run_without_axes_keeps_the_layers() {
    let layer = vec![variations(vec![axis(tag(b"opsz"), 9.0)])];
    let run = vec![("fontSize", Kv::Float(30.0))];
    let doc = import(&rest(vec![text(10, "Label", 2, layer, run)]));
    let (layer, run) = layer_and_run(text_of(&doc, "Label"));
    assert_eq!(layer, axes(&[("opsz", 9.0)]));
    assert_eq!(run, axes(&[("opsz", 9.0)]));
}

#[test]
fn a_fig_text_without_axes_sets_none() {
    // Nothing set (or an empty list): the import's size-derived optical size still applies later.
    for (more, mapped_axes) in [(vec![], None), (vec![variations(vec![])], Some(serde_json::json!({})))] {
        let value = rest(vec![text(10, "Plain", 2, more, vec![("fontSize", Kv::Float(30.0))])]);
        let mapped = &value["document"]["children"][0]["children"][0];
        assert_eq!(mapped["style"].get("fontVariations"), mapped_axes.as_ref(), "{}", mapped["style"]);
        let doc = import(&value);
        let (layer, run) = layer_and_run(text_of(&doc, "Plain"));
        assert!(layer.is_empty() && run.is_empty(), "{layer:?} {run:?}");
    }
}

#[test]
fn junk_axes_are_left_out() {
    let junk = vec![
        axis(tag(b"opsz"), f32::NAN),
        axis(tag(b"wght"), f32::INFINITY),
        axis(tag(b"slnt"), f32::NEG_INFINITY),
        axis(Kv::Uint(0x0102_0304), 5.0),             // control bytes
        axis(Kv::Uint(u64::from(u32::MAX) + 1), 5.0), // wider than a tag
        axis(Kv::Int(-1), 5.0),
        axis(Kv::Float(1.5), 5.0),
        axis(Kv::Str("toolong".into()), 5.0),
        axis(Kv::Str("é!".into()), 5.0),
        object(vec![("axisName", Kv::Str("Weight".into())), ("value", Kv::Float(500.0))]), // no tag
        object(vec![("axisTag", tag(b"wght"))]),                                           // no value
        axis(tag(b"wdth"), 90.0),
        axis(Kv::Str("GRAD".into()), -50.0),
    ];
    let run = vec![variations(vec![axis(tag(b"opsz"), f32::NAN)])];
    let doc = import(&rest(vec![text(10, "Label", 2, vec![variations(junk)], run)]));
    let td = text_of(&doc, "Label");
    assert_eq!(td.style.variations, axes(&[("GRAD", -50.0), ("wdth", 90.0)]));
    // A run with only junk keeps the layer's axes (so it folds into the layer's style).
    assert!(td.runs.iter().all(|r| r.style.variations == td.style.variations), "{:?}", td.runs);
}

#[test]
fn an_instance_copy_takes_its_component_texts_axes_or_its_override() {
    let main_axes = vec![variations(vec![axis(tag(b"opsz"), 14.0)])];
    let row = |id: u64| object(vec![("guidPath", object(vec![("guids", Kv::Array(vec![guid(id)]))])), variations(vec![axis(tag(b"opsz"), 40.0)])]);
    let instance = |id: u64, name: &str, rows: Vec<Kv<'static>>| {
        node(id, "INSTANCE", name, 2, vec![("symbolData", object(vec![("symbolID", guid(20)), ("symbolOverrides", Kv::Array(rows))]))])
    };
    let value = rest(vec![
        node(20, "SYMBOL", "Main", 2, vec![]),
        text(21, "Label", 20, main_axes, vec![]),
        instance(30, "Plain copy", vec![]),
        instance(31, "Overridden copy", vec![row(21)]),
    ]);
    let doc = import(&value);
    let in_instance = |name: &str| {
        let inst = doc.nodes().find(|n| n.name == name).unwrap().id;
        let label = doc.nodes().find(|n| n.name == "Label" && n.parent == Some(inst)).unwrap();
        label.kind.text().unwrap().style.variations.clone()
    };
    assert_eq!(text_of(&doc, "Label").style.variations, axes(&[("opsz", 14.0)]));
    assert_eq!(in_instance("Plain copy"), axes(&[("opsz", 14.0)]));
    assert_eq!(in_instance("Overridden copy"), axes(&[("opsz", 40.0)]));
}

#[test]
fn a_partial_instance_override_keeps_the_component_texts_other_axes() {
    let main_axes = vec![variations(vec![axis(tag(b"opsz"), 14.0)])];
    let main_run = vec![variations(vec![axis(tag(b"opsz"), 30.0), axis(tag(b"wght"), 700.0)])];
    let path = || ("guidPath", object(vec![("guids", Kv::Array(vec![guid(21)]))]));
    // Only the layer's axes.
    let layer_only = object(vec![path(), variations(vec![axis(tag(b"opsz"), 40.0)])]);
    // Only run 5's axes, in the override's copy of the text data.
    let run_row = object(vec![("styleID", Kv::Uint(5)), variations(vec![axis(tag(b"opsz"), 60.0)])]);
    let data = object(vec![
        ("characters", Kv::Str("abcd".into())),
        ("characterStyleIDs", Kv::Array(vec![Kv::Uint(0), Kv::Uint(0), Kv::Uint(5), Kv::Uint(5)])),
        ("styleOverrideTable", Kv::Array(vec![run_row])),
    ]);
    let runs_only = object(vec![path(), ("textData", data)]);
    let instance = |id: u64, name: &str, rows: Vec<Kv<'static>>| {
        node(id, "INSTANCE", name, 2, vec![("symbolData", object(vec![("symbolID", guid(20)), ("symbolOverrides", Kv::Array(rows))]))])
    };
    let value = rest(vec![
        node(20, "SYMBOL", "Main", 2, vec![]),
        text(21, "Label", 20, main_axes, main_run),
        instance(30, "Layer override", vec![layer_only]),
        instance(31, "Run override", vec![runs_only]),
    ]);
    let doc = import(&value);
    let in_instance = |name: &str| {
        let inst = doc.nodes().find(|n| n.name == name).unwrap().id;
        let label = doc.nodes().find(|n| n.name == "Label" && n.parent == Some(inst)).unwrap();
        layer_and_run(label.kind.text().unwrap())
    };
    assert_eq!(layer_and_run(text_of(&doc, "Label")), (axes(&[("opsz", 14.0)]), axes(&[("opsz", 30.0), ("wght", 700.0)])));
    assert_eq!(in_instance("Layer override"), (axes(&[("opsz", 40.0)]), axes(&[("opsz", 30.0), ("wght", 700.0)])));
    assert_eq!(in_instance("Run override"), (axes(&[("opsz", 14.0)]), axes(&[("opsz", 60.0)])));
}

#[test]
fn replacement_text_data_takes_none_of_the_component_runs_axes() {
    let main_axes = vec![variations(vec![axis(tag(b"opsz"), 14.0)])];
    let main_run = vec![variations(vec![axis(tag(b"opsz"), 30.0), axis(tag(b"wght"), 700.0)])];
    // New text whose run reuses style ID 5 for another size, with no axes of its own.
    let data = object(vec![
        ("characters", Kv::Str("wxyz".into())),
        ("characterStyleIDs", Kv::Array(vec![Kv::Uint(0), Kv::Uint(0), Kv::Uint(5), Kv::Uint(5)])),
        ("styleOverrideTable", Kv::Array(vec![object(vec![("styleID", Kv::Uint(5)), ("fontSize", Kv::Float(30.0))])])),
    ]);
    let row = object(vec![("guidPath", object(vec![("guids", Kv::Array(vec![guid(21)]))])), ("textData", data)]);
    let value = rest(vec![
        node(20, "SYMBOL", "Main", 2, vec![]),
        text(21, "Label", 20, main_axes, main_run),
        node(30, "INSTANCE", "Replaced", 2, vec![("symbolData", object(vec![("symbolID", guid(20)), ("symbolOverrides", Kv::Array(vec![row]))]))]),
    ]);
    let doc = import(&value);
    let inst = doc.nodes().find(|n| n.name == "Replaced").unwrap().id;
    let label = doc.nodes().find(|n| n.name == "Label" && n.parent == Some(inst)).unwrap();
    let td = label.kind.text().unwrap();
    assert_eq!(td.characters, "wxyz", "the override's text data must be the one shown");
    // The run keeps the layer's axes (the component's, not overridden), not the component run's.
    assert_eq!(layer_and_run(td), (axes(&[("opsz", 14.0)]), axes(&[("opsz", 14.0)])));
    assert_eq!(td.runs.iter().find(|r| r.start == 2).map(|r| r.style.font_size), Some(30.0));
}

/// An override row on the path to the main's text 21, with `fields`.
fn label_row(fields: Fields) -> Kv<'static> {
    let mut all = vec![("guidPath", object(vec![("guids", Kv::Array(vec![guid(21)]))]))];
    all.extend(fields);
    object(all)
}

/// Text data "abcd" whose run 5 sets `opsz` to `opsz`.
fn run_data(opsz: f32) -> (&'static str, Kv<'static>) {
    run_text(opsz, "abcd")
}

/// Four characters `chars` whose last two are run 5, setting `opsz` to `opsz`.
fn run_text(opsz: f32, chars: &str) -> (&'static str, Kv<'static>) {
    let row = object(vec![("styleID", Kv::Uint(5)), variations(vec![axis(tag(b"opsz"), opsz)])]);
    let data = object(vec![
        ("characters", Kv::Str(chars.into())),
        ("characterStyleIDs", Kv::Array(vec![Kv::Uint(0), Kv::Uint(0), Kv::Uint(5), Kv::Uint(5)])),
        ("styleOverrideTable", Kv::Array(vec![row])),
    ]);
    ("textData", data)
}

/// The layer and run axes of main 20's text in an instance holding override `rows`.
fn copy_axes(rows: Vec<Kv<'static>>) -> (BTreeMap<String, f64>, BTreeMap<String, f64>) {
    let main_axes = vec![variations(vec![axis(tag(b"opsz"), 14.0)])];
    let main_run = vec![variations(vec![axis(tag(b"opsz"), 30.0)])];
    let value = rest(vec![
        node(20, "SYMBOL", "Main", 2, vec![]),
        text(21, "Label", 20, main_axes, main_run),
        node(30, "INSTANCE", "Inst", 2, vec![("symbolData", object(vec![("symbolID", guid(20)), ("symbolOverrides", Kv::Array(rows))]))]),
    ]);
    let doc = import(&value);
    let inst = doc.nodes().find(|n| n.name == "Inst").unwrap().id;
    let label = doc.nodes().find(|n| n.name == "Label" && n.parent == Some(inst)).unwrap();
    layer_and_run(label.kind.text().unwrap())
}

#[test]
fn a_row_restating_a_nested_level_loses_to_the_instances_own_axes() {
    let nested = |fields: Fields| {
        let mut fields = fields;
        fields.push(("overrideLevel", Kv::Int(1)));
        label_row(fields)
    };
    // The own row first on the wire, the restated nested level after it; and the other way round.
    let own_first = vec![
        label_row(vec![variations(vec![axis(tag(b"opsz"), 40.0)]), run_data(50.0)]),
        nested(vec![variations(vec![axis(tag(b"opsz"), 9.0)]), run_data(10.0)]),
    ];
    assert_eq!(copy_axes(own_first), (axes(&[("opsz", 40.0)]), axes(&[("opsz", 50.0)])));
    let nested_first = vec![
        nested(vec![variations(vec![axis(tag(b"opsz"), 9.0)]), run_data(10.0)]),
        label_row(vec![variations(vec![axis(tag(b"opsz"), 40.0)]), run_data(50.0)]),
    ];
    assert_eq!(copy_axes(nested_first), (axes(&[("opsz", 40.0)]), axes(&[("opsz", 50.0)])));
    // A nested-level row still applies where the own row sets nothing of its kind.
    let split = vec![label_row(vec![variations(vec![axis(tag(b"opsz"), 40.0)])]), nested(vec![run_data(10.0)])];
    assert_eq!(copy_axes(split), (axes(&[("opsz", 40.0)]), axes(&[("opsz", 10.0)])));
}

#[test]
fn separate_rows_for_one_path_keep_both_layer_and_run_axes() {
    let rows = vec![label_row(vec![variations(vec![axis(tag(b"opsz"), 40.0)])]), label_row(vec![run_data(60.0)])];
    assert_eq!(copy_axes(rows), (axes(&[("opsz", 40.0)]), axes(&[("opsz", 60.0)])));
    let rows = vec![label_row(vec![run_data(60.0)]), label_row(vec![variations(vec![axis(tag(b"opsz"), 40.0)])])];
    assert_eq!(copy_axes(rows), (axes(&[("opsz", 40.0)]), axes(&[("opsz", 60.0)])));
}

#[test]
fn nested_instances_rank_override_rows_by_depth_and_level() {
    let main_axes = vec![variations(vec![axis(tag(b"opsz"), 14.0)])];
    let main_run = vec![variations(vec![axis(tag(b"opsz"), 30.0)])];
    let instance = |id: u64, name: &str, parent: u64, of: u64, rows: Vec<Kv<'static>>| {
        node(id, "INSTANCE", name, parent, vec![("symbolData", object(vec![("symbolID", guid(of)), ("symbolOverrides", Kv::Array(rows))]))])
    };
    // A row of the outer instance on the nested copy's text, at `level`.
    let outer_row = |level: i64, fields: Fields| {
        let mut all = vec![("guidPath", object(vec![("guids", Kv::Array(vec![guid(41), guid(21)]))])), ("overrideLevel", Kv::Int(level))];
        all.extend(fields);
        object(all)
    };
    let outer_layer = |level| outer_row(level, vec![variations(vec![axis(tag(b"opsz"), 40.0)])]);
    let outer_runs = |level| outer_row(level, vec![run_text(50.0, "outr")]);
    let value = rest(vec![
        node(20, "SYMBOL", "Main", 2, vec![]),
        text(21, "Label", 20, main_axes, main_run),
        // The card's nested instance sets its own layer and run axes.
        node(40, "SYMBOL", "Card", 2, vec![]),
        instance(41, "Nested", 40, 20, vec![label_row(vec![variations(vec![axis(tag(b"opsz"), 20.0)]), run_text(25.0, "nest")])]),
        // Restating level 2 (the main's) loses to the nested instance's own rows (depth 1)...
        instance(50, "Restated", 2, 40, vec![outer_layer(2), outer_runs(2)]),
        // ...the outer instance's own rows (level 0) win...
        instance(51, "Own", 2, 40, vec![outer_layer(0), outer_runs(0)]),
        // ...and the layer's axes and the text data are ranked apart.
        instance(52, "Mixed", 2, 40, vec![outer_layer(2), outer_runs(0)]),
        instance(53, "Mixed back", 2, 40, vec![outer_layer(0), outer_runs(2)]),
    ]);
    let doc = import(&value);
    let in_instance = |name: &str| {
        let inst = doc.nodes().find(|n| n.name == name).unwrap().id;
        let nested = doc.nodes().find(|n| n.name == "Nested" && n.parent == Some(inst)).unwrap().id;
        let label = doc.nodes().find(|n| n.name == "Label" && n.parent == Some(nested)).unwrap();
        let td = label.kind.text().unwrap();
        let (layer, run) = layer_and_run(td);
        (layer, run, td.characters.clone())
    };
    // The run axes go with the text data the import shows (its characters tell which).
    assert_eq!(in_instance("Restated"), (axes(&[("opsz", 20.0)]), axes(&[("opsz", 25.0)]), "nest".into()));
    assert_eq!(in_instance("Own"), (axes(&[("opsz", 40.0)]), axes(&[("opsz", 50.0)]), "outr".into()));
    assert_eq!(in_instance("Mixed"), (axes(&[("opsz", 20.0)]), axes(&[("opsz", 50.0)]), "outr".into()));
    assert_eq!(in_instance("Mixed back"), (axes(&[("opsz", 40.0)]), axes(&[("opsz", 25.0)]), "nest".into()));
}

/// What the `.fig` export writes comes back: the text's axes, a run's own, a run back at its
/// font's named instance (an empty list, which must not inherit the text's), and an instance
/// copy that cleared its main's axes.
#[test]
fn exported_axes_and_axis_resets_import_back() {
    use figcraft_doc::{NodeKind, StyleRun};
    let mut doc = Document::new("Axes");
    let page = doc.first_page().unwrap();
    let mut text = TextData::new("Hi there you");
    text.style.variations = axes(&[("opsz", 12.0), ("wght", 330.0)]);
    let mut bold = text.style.clone();
    bold.variations.insert("wght".into(), 650.0);
    let mut plain = text.style.clone();
    plain.variations.clear();
    text.runs = vec![StyleRun { start: 3, end: 8, style: bold }, StyleRun { start: 9, end: 12, style: plain }];
    doc.create(page, NodeKind::Text(text.into()), "Label", 0.0, 0.0, 200.0, 30.0).unwrap();
    let component = NodeKind::Component { description: String::new(), props: Default::default(), prop_order: Vec::new() };
    let main = doc.create(page, component, "Card", 0.0, 100.0, 200.0, 40.0).unwrap();
    let mut title = TextData::new("Title");
    title.style.variations = axes(&[("opsz", 20.0)]);
    let main_text = doc.create(main, NodeKind::Text(title.clone().into()), "Title", 0.0, 0.0, 200.0, 30.0).unwrap();
    let inst = doc.create(page, NodeKind::Instance { component: main, props: Default::default() }, "Card copy", 0.0, 200.0, 200.0, 40.0).unwrap();
    title.style.variations.clear();
    let copy = doc.create(inst, NodeKind::Text(title.into()), "Title", 0.0, 0.0, 200.0, 30.0).unwrap();
    doc.node_mut(copy).unwrap().source = Some(main_text);
    doc.node_mut(copy).unwrap().overrides.insert("textStyle".into());

    let (bytes, _) = super::export(&doc, None).unwrap();
    let (back, _) = super::import(&bytes, "Axes").unwrap();
    let label = text_of(&back, "Label");
    assert_eq!(label.style.variations, axes(&[("opsz", 12.0), ("wght", 330.0)]));
    let run = |start: usize| label.runs.iter().find(|r| r.start == start).map(|r| r.style.variations.clone());
    assert_eq!(run(3), Some(axes(&[("opsz", 12.0), ("wght", 650.0)])));
    assert_eq!(run(9), Some(BTreeMap::new()), "the reset run keeps no axes: {:?}", label.runs);
    let titles: Vec<_> = back.nodes().filter(|n| n.name == "Title").map(|n| (n.parent, n.kind.text().unwrap().style.variations.clone())).collect();
    let copy_parent = back.nodes().find(|n| n.name == "Card copy").map(|n| n.id);
    assert!(titles.iter().any(|(p, v)| *p != copy_parent && *v == axes(&[("opsz", 20.0)])), "{titles:?}");
    assert!(titles.iter().any(|(p, v)| *p == copy_parent && v.is_empty()), "the copy's cleared axes stay cleared: {titles:?}");
}

/// Override levels rank as the import ranks them for the text it shows: fractions cut off,
/// negative and non-finite levels as 0, and levels past the deepest told apart as that one. The
/// layer's axes then always come from the row whose text data is shown.
#[test]
fn fractional_and_oversized_override_levels_rank_as_the_text_they_go_with() {
    // Two rows on the main's text, each setting the layer's axes and its own text data.
    let shown = |first: Kv<'static>, second: Kv<'static>| {
        let row = |level: Kv<'static>, opsz: f32, chars: &str| {
            label_row(vec![("overrideLevel", level), variations(vec![axis(tag(b"opsz"), opsz)]), run_text(opsz, chars)])
        };
        let rows = vec![row(first, 11.0, "frst"), row(second, 22.0, "scnd")];
        let value = rest(vec![
            node(20, "SYMBOL", "Main", 2, vec![]),
            text(21, "Label", 20, vec![], vec![]),
            node(30, "INSTANCE", "Inst", 2, vec![("symbolData", object(vec![("symbolID", guid(20)), ("symbolOverrides", Kv::Array(rows))]))]),
        ]);
        let doc = import(&value);
        let inst = doc.nodes().find(|n| n.name == "Inst").unwrap().id;
        let td = doc.nodes().find(|n| n.name == "Label" && n.parent == Some(inst)).unwrap().kind.text().unwrap();
        let opsz = td.style.variations.get("opsz").copied();
        // The axes go with the text: the first row's 11 with "frst", the second's 22 with "scnd".
        match td.characters.as_str() {
            "frst" => assert_eq!(opsz, Some(11.0)),
            "scnd" => assert_eq!(opsz, Some(22.0)),
            other => panic!("unexpected text {other}"),
        }
        td.characters.clone()
    };
    assert_eq!(shown(Kv::Int(0), Kv::Float(0.5)), "scnd", "0.5 ranks as 0, and the later row wins a tie");
    assert_eq!(shown(Kv::Float(0.5), Kv::Int(0)), "scnd");
    assert_eq!(shown(Kv::Int(1), Kv::Float(1.9)), "scnd");
    assert_eq!(shown(Kv::Int(0), Kv::Int(-3)), "scnd", "a negative level ranks as 0");
    assert_eq!(shown(Kv::Int(5), Kv::Float(f32::INFINITY)), "scnd", "a non-finite level ranks as 0");
    assert_eq!(shown(Kv::Float(f32::NAN), Kv::Int(5)), "frst");
    assert_eq!(shown(Kv::Uint(255), Kv::Uint(256)), "frst");
    assert_eq!(shown(Kv::Uint(256), Kv::Uint(1 << 40)), "scnd", "levels past the deepest rank as one");
    assert_eq!(shown(Kv::Uint(1 << 40), Kv::Uint(300)), "scnd");
}

/// A main's text in the file's cached library keeps its axes, in the store and in the instance
/// placed from it.
#[test]
fn a_cached_library_mains_text_keeps_its_axes() {
    let main_axes = vec![variations(vec![axis(tag(b"opsz"), 14.0), axis(tag(b"wght"), 600.0)])];
    let main_run = vec![variations(vec![axis(tag(b"opsz"), 30.0)])];
    let value = rest(vec![
        node(3, "CANVAS", "Library", 1, vec![("internalOnly", Kv::Bool(true))]),
        node(20, "SYMBOL", "Cached main", 3, vec![]),
        text(21, "Label", 20, main_axes, main_run),
        node(30, "INSTANCE", "Placed", 2, vec![("symbolData", object(vec![("symbolID", guid(20))]))]),
    ]);
    let doc = import(&value);
    let store = doc.library_store().expect("the cached main is kept in the library store");
    let main = doc.nodes().find(|n| n.name == "Cached main").unwrap().id;
    assert!(doc.ancestors(main).contains(&store), "the main is in the store");
    let label_in =
        |parent| doc.nodes().find(|n| n.name == "Label" && n.parent == Some(parent)).map(|n| layer_and_run(n.kind.text().unwrap())).unwrap();
    let expected = (axes(&[("opsz", 14.0), ("wght", 600.0)]), axes(&[("opsz", 30.0)]));
    assert_eq!(label_in(main), expected, "the stored main");
    assert_eq!(label_in(doc.nodes().find(|n| n.name == "Placed").unwrap().id), expected, "the placed instance");
}

/// An override row naming the text by its old key, and a derived row, are resolved as the import
/// resolves the text they set: the run axes shown are those of the text data shown.
#[test]
fn override_keys_and_derived_rows_carry_the_axes_of_the_text_they_set() {
    let path = |id: u64| ("guidPath", object(vec![("guids", Kv::Array(vec![guid(id)]))]));
    let instance = |id: u64, name: &str, rows: Vec<Kv<'static>>, derived: Vec<Kv<'static>>| {
        let data = object(vec![("symbolID", guid(20)), ("symbolOverrides", Kv::Array(rows))]);
        node(id, "INSTANCE", name, 2, vec![("symbolData", data), ("derivedSymbolData", Kv::Array(derived))])
    };
    let keyed = object(vec![path(121), variations(vec![axis(tag(b"opsz"), 40.0)]), run_text(50.0, "keyd")]);
    let derived = object(vec![path(21), variations(vec![axis(tag(b"opsz"), 70.0)]), run_text(60.0, "derv")]);
    let mut label = text(21, "Label", 20, vec![variations(vec![axis(tag(b"opsz"), 14.0)])], vec![variations(vec![axis(tag(b"opsz"), 30.0)])]);
    if let Kv::Object(fields) = &mut label {
        fields.push(("overrideKey", guid(121)));
    }
    let value = rest(vec![
        node(20, "SYMBOL", "Main", 2, vec![]),
        label,
        instance(30, "Keyed", vec![keyed], vec![]),
        instance(31, "Derived", vec![], vec![derived]),
    ]);
    let doc = import(&value);
    let in_instance = |name: &str| {
        let inst = doc.nodes().find(|n| n.name == name).unwrap().id;
        let td = doc.nodes().find(|n| n.name == "Label" && n.parent == Some(inst)).unwrap().kind.text().unwrap();
        let (layer, run) = layer_and_run(td);
        (td.characters.clone(), layer, run)
    };
    assert_eq!(in_instance("Keyed"), ("keyd".into(), axes(&[("opsz", 40.0)]), axes(&[("opsz", 50.0)])));
    assert_eq!(in_instance("Derived"), ("derv".into(), axes(&[("opsz", 70.0)]), axes(&[("opsz", 60.0)])));
}

/// A well-formed tag is kept whether or not a font has that axis: the import knows no font faces,
/// and the renderer applies only the axes the face in use declares, so a custom axis survives a
/// round trip and an unsupported one changes nothing.
#[test]
fn a_well_formed_axis_tag_is_kept_for_the_face_to_apply() {
    let layer = vec![variations(vec![axis(tag(b"opsz"), 12.0), axis(tag(b"zzzz"), 3.0), axis(tag(b"GRAD"), 20.0)])];
    let doc = import(&rest(vec![text(10, "Label", 2, layer, vec![])]));
    assert_eq!(text_of(&doc, "Label").style.variations, axes(&[("GRAD", 20.0), ("opsz", 12.0), ("zzzz", 3.0)]));
}

/// The message is left as it was: each record's own text case is back, and no axis token is left.
#[test]
fn mapping_leaves_the_text_case_of_the_message_alone() {
    let layer = vec![("textCase", Kv::Enum("UPPER")), variations(vec![axis(tag(b"opsz"), 12.0)])];
    let run = vec![("textCase", Kv::Enum("LOWER")), variations(vec![axis(tag(b"opsz"), 20.0)])];
    let base = vec![
        object(vec![("guid", guid(1)), ("type", Kv::Enum("DOCUMENT")), ("name", Kv::Str("Document".into()))]),
        node(2, "CANVAS", "Page", 1, vec![]),
        text(10, "Label", 2, layer, run),
    ];
    let mut message = object(vec![("nodeChanges", Kv::Array(base))]);
    let before = message.clone();
    let (value, _, _) = super::map::to_rest_with(&mut message, "Case", crate::rest::MAX_NODES, false, [false; 2]);
    assert_eq!(message, before);
    let mapped = &value["document"]["children"][0]["children"][0];
    assert_eq!(mapped["style"]["textCase"], "UPPER");
    assert_eq!(mapped["styleOverrideTable"]["5"]["textCase"], "LOWER");
    assert_eq!(mapped["style"]["fontVariations"], serde_json::json!({"opsz": 12.0}));
}
