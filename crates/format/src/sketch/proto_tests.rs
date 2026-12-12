//! Sketch prototype links, hotspots, export options, layout grids, smart layout and locked
//! overrides.

use figcraft_doc::{Document, ExportFormat, Node, NodeKind};
use serde_json::{Value, json};

use super::fixture::*;
use super::import;

fn open(layers: Vec<Value>) -> (Document, Vec<String>) {
    let z = sketch_zip("50.2", 103, document(&["P"]), &[page("P", "Page", layers)], &[]);
    import(&z, "f").unwrap()
}

fn node<'d>(doc: &'d Document, name: &str) -> &'d Node {
    doc.nodes().find(|n| n.name == name).unwrap_or_else(|| panic!("no {name}"))
}

fn screens(button: Value) -> Vec<Value> {
    vec![artboard("A1", "Home", 0.0, 0.0, 100.0, 100.0, vec![button]), artboard("A2", "Detail", 200.0, 0.0, 100.0, 100.0, vec![])]
}

#[test]
fn flow_navigates() {
    let b = with(
        rect("Go", 0.0, 0.0, 20.0, 20.0),
        "flow",
        json!({"_class": "MSImmutableFlowConnection", "destinationArtboardID": "A2", "animationType": 1}),
    );
    let (doc, _) = open(screens(b));
    let go = node(&doc, "Go");
    assert_eq!(go.interactions.len(), 1, "{:?}", go.interactions);
    let detail = node(&doc, "Detail").id;
    let text = format!("{:?}", go.interactions[0]);
    assert!(text.contains(&format!("{detail:?}")), "{text}");
}

#[test]
fn flow_back() {
    let b = with(
        rect("Back", 0.0, 0.0, 20.0, 20.0),
        "flow",
        json!({"_class": "MSImmutableFlowConnection", "destinationArtboardID": "back", "animationType": 0}),
    );
    let (doc, _) = open(screens(b));
    let text = format!("{:?}", node(&doc, "Back").interactions);
    assert!(text.contains("Back"), "{text}");
}

#[test]
fn hotspot_is_transparent_frame_with_interaction() {
    let mut h = with(
        rect("Hot", 0.0, 0.0, 20.0, 20.0),
        "flow",
        json!({"_class": "MSImmutableFlowConnection", "destinationArtboardID": "A2", "animationType": 0}),
    );
    h["_class"] = json!("MSImmutableHotspotLayer");
    let (doc, _) = open(screens(h));
    let n = node(&doc, "Hot");
    assert!(matches!(n.kind, NodeKind::Frame));
    assert!(n.fills.is_empty());
    assert_eq!(n.interactions.len(), 1);
}

#[test]
fn flow_home_is_starting_point() {
    let mut home = artboard("A1", "Home", 0.0, 0.0, 100.0, 100.0, vec![]);
    home["isFlowHome"] = json!(true);
    let (doc, _) = open(vec![home]);
    let page = doc.node(doc.pages[0]).unwrap();
    let NodeKind::Page { flows, .. } = &page.kind else { panic!("not a page") };
    assert_eq!(flows.len(), 1);
    assert_eq!(flows[0].start, node(&doc, "Home").id);
}

#[test]
fn export_options() {
    let mut r = rect("Icon", 0.0, 0.0, 20.0, 20.0);
    r["exportOptions"] = json!({"_class": "exportOptions", "exportFormats": [
        {"_class": "exportFormat", "fileFormat": "png", "scale": 2, "name": "@2x", "namingScheme": 0, "absoluteSize": 0, "visibleScaleType": 0},
        {"_class": "exportFormat", "fileFormat": "svg", "scale": 1, "name": "", "namingScheme": 0, "absoluteSize": 0, "visibleScaleType": 0},
        {"_class": "exportFormat", "fileFormat": "png", "scale": 1, "name": "", "namingScheme": 0, "absoluteSize": 64, "visibleScaleType": 1},
    ]});
    let (doc, _) = open(vec![artboard("A", "Board", 0.0, 0.0, 100.0, 100.0, vec![r])]);
    let e = &node(&doc, "Icon").exports;
    assert_eq!(e.len(), 3);
    assert_eq!(e[0].format, ExportFormat::Png);
    assert_eq!(e[0].suffix, "@2x");
    assert_eq!(e[1].format, ExportFormat::Svg);
    let text = format!("{:?}", e[2]);
    assert!(text.contains("64"), "{text}");
}

#[test]
fn layout_and_square_grids() {
    let mut a = artboard("A", "Board", 0.0, 0.0, 1200.0, 800.0, vec![]);
    a["layout"] = json!({"_class": "layoutGrid", "isEnabled": true, "columnWidth": 84, "gutterWidth": 16, "horizontalOffset": 24, "numberOfColumns": 12,
        "totalWidth": 1152, "guttersOutside": false, "drawVertical": true, "drawHorizontal": false, "gutterHeight": 8, "rowHeightMultiplication": 3});
    a["grid"] = json!({"_class": "simpleGrid", "isEnabled": true, "gridSize": 8, "thickGridTimes": 0});
    let (doc, _) = open(vec![a]);
    let grids = format!("{:?}", node(&doc, "Board").grids);
    assert_eq!(node(&doc, "Board").grids.len(), 2, "{grids}");
    assert!(grids.contains("12") && grids.contains("16"), "{grids}");
    // Hidden, as Sketch shows them only when its layout view is on.
    assert!(node(&doc, "Board").grids.iter().all(|g| !g.visible), "{grids}");
}

/// `l` with Smart Layout: `axis` 0 horizontal, 1 vertical; `anchor` 0 left/top, 1 middle,
/// 2 right/bottom.
fn smart(l: Value, axis: i64, anchor: i64) -> Value {
    with(l, "groupLayout", json!({"_class": "MSImmutableInferredGroupLayout", "axis": axis, "layoutAnchor": anchor, "maxSize": 0, "minSize": 0}))
}

/// Lay the first page out (as on open) and return each named layer's place on the page.
fn laid_out(mut doc: Document, names: &[&str]) -> (Document, Vec<[f64; 4]>) {
    let page = doc.first_page().unwrap();
    figcraft_layout::layout_page(&mut doc, page, &figcraft_layout::NoMeasure);
    let places = names
        .iter()
        .map(|n| {
            let b = doc.world_bounds(node(&doc, n).id).unwrap();
            [b.x0, b.y0, b.width(), b.height()]
        })
        .collect();
    (doc, places)
}

fn assert_near(got: &[[f64; 4]], want: &[[f64; 4]]) {
    for (g, w) in got.iter().zip(want) {
        assert!(g.iter().zip(w).all(|(a, b)| (a - b).abs() < 1e-6), "got {got:?}, want {want:?}");
    }
}

#[test]
fn smart_layout_rows_become_auto_layout() {
    // Listed out of their order on the canvas; even gaps of 8, aligned at the top.
    let row = smart(
        group(
            "Row",
            10.0,
            20.0,
            76.0,
            16.0,
            vec![rect("C", 66.0, 0.0, 10.0, 10.0), rect("A", 0.0, 0.0, 20.0, 10.0), rect("B", 28.0, 0.0, 30.0, 16.0)],
        ),
        0,
        0,
    );
    let (doc, warnings) = open(vec![artboard("Ab", "Board", 0.0, 0.0, 200.0, 100.0, vec![row])]);
    assert!(!warnings.iter().any(|w| w.contains("Smart Layout")), "{warnings:?}");
    let r = node(&doc, "Row");
    assert!(matches!(r.kind, NodeKind::Frame) && !r.clip && r.fills.is_empty());
    let l = r.layout.as_ref().expect("auto layout");
    assert_eq!(l.mode, figcraft_doc::LayoutMode::Horizontal);
    assert_eq!(l.gap, 8.0);
    assert_eq!(l.padding, [0.0; 4]);
    assert_eq!((l.main_align, l.cross_align), (figcraft_doc::MainAlign::Min, figcraft_doc::CrossAlign::Min));
    assert_eq!((r.child_layout.sizing_h, r.child_layout.sizing_v), (figcraft_doc::Sizing::Hug, figcraft_doc::Sizing::Hug));
    let order: Vec<&str> = r.children.iter().map(|c| doc.node(*c).unwrap().name.as_str()).collect();
    assert_eq!(order, ["A", "B", "C"], "flow order is the order on the canvas");
    let (mut doc, places) = laid_out(doc, &["Row", "A", "B", "C"]);
    assert_near(&places, &[[10.0, 20.0, 76.0, 16.0], [10.0, 20.0, 20.0, 10.0], [38.0, 20.0, 30.0, 16.0], [76.0, 20.0, 10.0, 10.0]]);
    // Growing from the left: the left edge stays, the layers after B move along.
    let b = node(&doc, "B").id;
    figcraft_layout::set_size(&mut doc, b, 50.0, 16.0);
    let (_, places) = laid_out(doc, &["Row", "C"]);
    assert_near(&places, &[[10.0, 20.0, 96.0, 16.0], [96.0, 20.0, 10.0, 10.0]]);
}

#[test]
fn smart_layout_columns_grow_from_the_top_and_keep_their_centring() {
    // Centred across, growing from the top, gap 4; the hidden layer takes no room.
    let mut hidden = rect("Hidden", 0.0, 0.0, 40.0, 40.0);
    hidden["isVisible"] = json!(false);
    let col =
        smart(group("Col", 0.0, 0.0, 40.0, 34.0, vec![rect("Top", 10.0, 0.0, 20.0, 10.0), hidden, rect("Bottom", 0.0, 14.0, 40.0, 20.0)]), 1, 0);
    let (doc, warnings) = open(vec![artboard("Ab", "Board", 0.0, 0.0, 200.0, 100.0, vec![col])]);
    assert!(!warnings.iter().any(|w| w.contains("Smart Layout")), "{warnings:?}");
    let l = node(&doc, "Col").layout.as_ref().expect("auto layout");
    assert_eq!(l.mode, figcraft_doc::LayoutMode::Vertical);
    assert_eq!(l.gap, 4.0);
    assert_eq!((l.main_align, l.cross_align), (figcraft_doc::MainAlign::Min, figcraft_doc::CrossAlign::Center));
    let (mut doc, places) = laid_out(doc, &["Col", "Top", "Bottom"]);
    assert_near(&places, &[[0.0, 0.0, 40.0, 34.0], [10.0, 0.0, 20.0, 10.0], [0.0, 14.0, 40.0, 20.0]]);
    // Growing from the top: the top edge stays, the bottom layer moves down.
    let top = node(&doc, "Top").id;
    figcraft_layout::set_size(&mut doc, top, 20.0, 30.0);
    let (_, places) = laid_out(doc, &["Col", "Bottom"]);
    assert_near(&places, &[[0.0, 0.0, 40.0, 54.0], [0.0, 34.0, 40.0, 20.0]]);
}

#[test]
fn smart_layout_growing_from_the_centre_or_end_stays_laid_out() {
    // A hugging auto layout frame grows from its start, so these anchors can't be kept.
    let row = |id: &str, y: f64, axis: i64, anchor: i64| {
        let (w, h) = if axis == 0 { (30.0, 10.0) } else { (10.0, 30.0) };
        let second = if axis == 0 { rect(&format!("{id}b"), 20.0, 0.0, 10.0, 10.0) } else { rect(&format!("{id}b"), 0.0, 20.0, 10.0, 10.0) };
        smart(group(id, 0.0, y, w, h, vec![rect(&format!("{id}a"), 0.0, 0.0, 10.0, 10.0), second]), axis, anchor)
    };
    let groups = vec![row("HC", 0.0, 0, 1), row("HE", 20.0, 0, 2), row("VC", 40.0, 1, 1), row("VE", 80.0, 1, 2)];
    let (doc, warnings) = open(vec![artboard("A", "Board", 0.0, 0.0, 100.0, 200.0, groups)]);
    assert_eq!(warnings.iter().filter(|w| w.contains("Smart Layout growing from the centre or the end")).count(), 1, "{warnings:?}");
    for g in ["HC", "HE", "VC", "VE"] {
        assert!(matches!(node(&doc, g).kind, NodeKind::Group) && node(&doc, g).layout.is_none(), "{g}");
    }
}

#[test]
fn smart_layout_backgrounds_follow_their_pins() {
    // A button: a background pinned left and right behind a label, 16 and 12 from its edges.
    let mut bg = rect("Bg", 0.0, 0.0, 100.0, 40.0);
    bg["resizingConstraint"] = json!(63 & !4 & !1 & !16 & !32);
    let button = smart(group("Button", 0.0, 0.0, 100.0, 40.0, vec![bg, rect("Label", 16.0, 12.0, 68.0, 16.0)]), 0, 0);
    let (doc, _) = open(vec![artboard("Ab", "Board", 0.0, 0.0, 200.0, 100.0, vec![button])]);
    let l = node(&doc, "Button").layout.as_ref().expect("auto layout");
    assert_eq!(l.padding, [12.0, 16.0, 12.0, 16.0], "top, right, bottom, left");
    assert!(node(&doc, "Bg").child_layout.absolute);
    let (mut doc, places) = laid_out(doc, &["Button", "Bg", "Label"]);
    assert_near(&places, &[[0.0, 0.0, 100.0, 40.0], [0.0, 0.0, 100.0, 40.0], [16.0, 12.0, 68.0, 16.0]]);
    // The label grows: the button hugs it and the background stretches with it.
    let label = node(&doc, "Label").id;
    figcraft_layout::set_size(&mut doc, label, 88.0, 16.0);
    let (_, places) = laid_out(doc, &["Button", "Bg"]);
    assert_near(&places, &[[0.0, 0.0, 120.0, 40.0], [0.0, 0.0, 120.0, 40.0]]);
}

#[test]
fn smart_layout_spanning_layers_that_arent_backgrounds_stay_laid_out() {
    let pinned = |id: &str| with(rect(id, 0.0, 0.0, 100.0, 40.0), "resizingConstraint", json!(63 & !4 & !1 & !16 & !32));
    let label = |id: &str| rect(id, 16.0, 12.0, 68.0, 16.0);
    // A stretching layer over the label (a decoration in front), and one behind it its pins don't
    // stretch.
    let front = smart(group("Front", 0.0, 0.0, 100.0, 40.0, vec![label("Fl"), pinned("Fd")]), 0, 0);
    let loose = smart(group("Loose", 0.0, 50.0, 100.0, 40.0, vec![rect("Lb", 0.0, 0.0, 100.0, 40.0), label("Ll")]), 0, 0);
    // One behind it that doesn't cover it across.
    let short = smart(
        group("Short", 0.0, 100.0, 100.0, 40.0, vec![with(rect("Sb", 0.0, 0.0, 100.0, 4.0), "resizingConstraint", json!(58)), label("Sl")]),
        0,
        0,
    );
    let (doc, warnings) = open(vec![artboard("A", "Board", 0.0, 0.0, 200.0, 200.0, vec![front, loose, short])]);
    assert!(warnings.iter().any(|w| w.contains("Smart Layout")), "{warnings:?}");
    for g in ["Front", "Loose", "Short"] {
        assert!(node(&doc, g).layout.is_none(), "{g}");
    }
}

/// A master growing from the left: a background pinned left and right behind a label.
fn chip() -> Value {
    let mut bg = rect("Bg", 0.0, 0.0, 100.0, 40.0);
    bg["resizingConstraint"] = json!(63 & !4 & !1 & !16 & !32);
    smart(master("M", "S", "Chip", 100.0, 40.0, vec![bg, rect("Label", 16.0, 12.0, 68.0, 16.0)]), 0, 0)
}

/// Open `chip` with one instance `w` wide and lay it out; the instance's, its background's and its
/// label's places.
fn chip_instance(w: f64) -> (Document, Vec<String>, Vec<[f64; 4]>) {
    let (mut doc, warnings) = open(vec![chip(), instance("I", "S", 0.0, 100.0, w, 40.0, &[])]);
    let inst = node(&doc, "I").id;
    let kids = doc.subtree(inst);
    let find = |doc: &Document, name: &str| kids.iter().copied().find(|k| doc.node(*k).is_some_and(|n| n.name == name)).unwrap();
    let ids = [inst, find(&doc, "Bg"), find(&doc, "Label")];
    let page = doc.first_page().unwrap();
    figcraft_layout::layout_page(&mut doc, page, &figcraft_layout::NoMeasure);
    let places = ids
        .iter()
        .map(|id| {
            let b = doc.world_bounds(*id).unwrap();
            [b.x0, b.y0, b.width(), b.height()]
        })
        .collect();
    (doc, warnings, places)
}

#[test]
fn smart_layout_instances_keep_their_size() {
    // Saved wider than the master: the background stretches, the label keeps its place.
    let (doc, warnings, places) = chip_instance(140.0);
    assert!(!warnings.iter().any(|w| w.contains("Smart Layout")), "{warnings:?}");
    let inst = node(&doc, "I");
    assert!(inst.layout.is_some() && inst.child_layout.sizing_h == figcraft_doc::Sizing::Fixed);
    assert_near(&places, &[[0.0, 100.0, 140.0, 40.0], [0.0, 100.0, 140.0, 40.0], [16.0, 112.0, 68.0, 16.0]]);
}

#[test]
fn smart_layout_narrower_instances_keep_the_masters_plan() {
    // Saved narrower than the master: resizing the background to 60 must not change the layout
    // (the label, not resized, is then wider than the background).
    let (doc, warnings, places) = chip_instance(60.0);
    assert!(!warnings.iter().any(|w| w.contains("Smart Layout")), "{warnings:?}");
    let inst = node(&doc, "I");
    let l = inst.layout.as_ref().expect("auto layout");
    assert_eq!(l.padding, [12.0, 16.0, 12.0, 16.0]);
    assert!(node(&doc, "Bg").child_layout.absolute);
    assert_near(&places, &[[0.0, 100.0, 60.0, 40.0], [0.0, 100.0, 60.0, 40.0], [16.0, 112.0, 68.0, 16.0]]);
}

#[test]
fn smart_layout_that_cannot_map_warns_once() {
    // Uneven gaps (2, then 6) can't be one auto layout gap.
    let g = |id: &str| {
        let kids = vec![
            rect(&format!("{id}a"), 0.0, 0.0, 10.0, 10.0),
            rect(&format!("{id}b"), 12.0, 0.0, 10.0, 10.0),
            rect(&format!("{id}c"), 28.0, 0.0, 10.0, 10.0),
        ];
        smart(group(id, 0.0, 0.0, 38.0, 10.0, kids), 0, 0)
    };
    let (doc, warnings) = open(vec![artboard("A", "Board", 0.0, 0.0, 100.0, 100.0, vec![g("G1"), g("G2"), g("G3")])]);
    assert_eq!(warnings.iter().filter(|w| w.contains("Smart Layout")).count(), 1, "{warnings:?}");
    assert!(matches!(node(&doc, "G1").kind, NodeKind::Group) && node(&doc, "G1").layout.is_none());
}

#[test]
fn smart_layout_mixed_alignment_and_rotation_stay_laid_out() {
    let mixed = smart(group("Mixed", 0.0, 0.0, 30.0, 20.0, vec![rect("Ma", 0.0, 0.0, 10.0, 10.0), rect("Mb", 20.0, 3.0, 10.0, 17.0)]), 0, 0);
    let mut turned = rect("Tb", 20.0, 0.0, 10.0, 10.0);
    turned["rotation"] = json!(30);
    let rotated = smart(group("Rotated", 0.0, 50.0, 30.0, 10.0, vec![rect("Ta", 0.0, 0.0, 10.0, 10.0), turned]), 0, 0);
    let (doc, warnings) = open(vec![artboard("A", "Board", 0.0, 0.0, 100.0, 100.0, vec![mixed, rotated])]);
    assert!(warnings.iter().any(|w| w.contains("Smart Layout")), "{warnings:?}");
    assert!(node(&doc, "Mixed").layout.is_none() && node(&doc, "Rotated").layout.is_none());
}

#[test]
fn locked_overrides_are_noted() {
    let mut m = master("M", "S", "Locked", 50.0, 20.0, vec![text("L", 0.0, 0.0, 50.0, 20.0, "x", &[(0, 1, "Helvetica", 9.0, [0.0, 0.0, 0.0, 1.0])])]);
    m["overrideProperties"] = json!([{"_class": "MSImmutableOverrideProperty", "overrideName": "L_stringValue", "canOverride": false}]);
    let (_, warnings) = open(vec![m]);
    assert!(warnings.iter().any(|w| w.contains("locked")), "{warnings:?}");
}
