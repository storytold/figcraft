//! Repeat on a group: its layers draw again around a circle or along a line, in PNG and SVG as on
//! the canvas, through a save and reopen; Apply makes the copies real layers in one undo step.

use figcraft_doc::{Document, NodeId};
use figcraft_engine::Session;
use figcraft_render::render_node;
use serde_json::{Value, json};

fn run(s: &mut Session, command: &str, params: Value) -> Value {
    s.execute(command, &params).unwrap()
}

fn id(v: &Value) -> NodeId {
    NodeId(v.as_u64().unwrap())
}

fn shape(s: &mut Session, kind: &str, (x, y, w, h): (i32, i32, i32, i32), props: Value) -> NodeId {
    id(&run(s, kind, json!({"x": x, "y": y, "width": w, "height": h, "props": props}))["id"])
}

fn group(s: &mut Session, ids: &[NodeId], repeat: Value) -> NodeId {
    let g = id(&run(s, "object.group", json!({"ids": ids}))["id"]);
    run(s, "node.set", json!({"ids": [g], "props": {"repeat": repeat}}));
    g
}

/// A group holding one red petal and one blue dot, with `repeat`.
fn repeated(repeat: Value) -> (Session, NodeId) {
    let mut s = Session::new();
    let petal = shape(&mut s, "shape.ellipse", (90, 20, 20, 40), json!({"fill": "#FF0000"}));
    let dot = shape(&mut s, "shape.rectangle", (95, 10, 10, 10), json!({"fill": "#0000FF"}));
    let g = group(&mut s, &[petal, dot], repeat);
    (s, g)
}

/// The group exported to PNG: its size and pixels.
fn png(doc: &Document, g: NodeId) -> (u32, u32, Vec<u8>) {
    let p = render_node(doc, g, 1.0).unwrap();
    (p.width(), p.height(), p.data().to_vec())
}

/// How many channels of `a` and `b` (the same size) differ by more than anti-aliasing does.
fn changed(a: &[u8], b: &[u8]) -> usize {
    a.iter().zip(b).filter(|(x, y)| x.abs_diff(**y) > 8).count()
}

fn svg(doc: &Document, g: NodeId) -> String {
    figcraft_svg::export_svg(doc, &[g], &Default::default()).unwrap()
}

/// Apply `g`'s repeat in one undo step: the PNG export of `g` before and after is the same size,
/// with the same pixels. Returns the document as it was.
fn applies_alike(s: &mut Session, g: NodeId, what: &str) -> Document {
    let doc = s.doc().unwrap().clone();
    let (w, h, drawn) = png(&doc, g);
    let depth = s.undo_depth();
    run(s, "object.applyRepeat", json!({"ids": [g]}));
    assert_eq!(s.undo_depth(), (depth.0 + 1, 0), "{what}: one undo step");
    let (aw, ah, after) = png(s.doc().unwrap(), g);
    assert_eq!((aw, ah), (w, h), "{what}: the export frames the copies alike");
    assert!(changed(&after, &drawn) * 1000 < drawn.len(), "{what}: the copies draw where the repeat drew them");
    doc
}

#[test]
fn a_repeat_draws_copies_and_apply_makes_them_real_in_one_undo_step() {
    for repeat in [
        json!({"kind": "radial", "count": 8, "offset": 60}),
        json!({"kind": "radial", "count": 5, "offset": 45}),
        json!({"kind": "horizontal", "count": 4, "offset": 6}),
        json!({"kind": "vertical", "count": 3, "offset": -4}),
    ] {
        let (mut s, g) = repeated(repeat.clone());
        let doc = s.doc().unwrap().clone();
        let count = repeat["count"].as_u64().unwrap() as usize;
        let own = doc.node(g).unwrap().clone();
        let (w, h, drawn) = png(&doc, g);
        assert!(f64::from(w) * f64::from(h) > own.width * own.height * 2.0, "{repeat}: the export takes in the copies");

        // Through a save and reopen.
        let (back, _) = figcraft_format::load_bytes(&figcraft_format::save_bytes(&doc, None).unwrap()).unwrap();
        assert_eq!(back.node(g).unwrap().repeat, own.repeat, "{repeat}");
        assert_eq!(png(&back, g), (w, h, drawn), "{repeat}: the reopened file draws the same");

        applies_alike(&mut s, g, &repeat.to_string());
        let applied = s.doc().unwrap();
        let n = applied.node(g).unwrap();
        assert_eq!((n.children.len(), &n.repeat), (count, &None), "{repeat}: a group per copy in place of the repeat");
        assert_eq!(svg(&doc, g), svg(applied, g), "{repeat}: the SVG writes the copies Apply makes");

        run(&mut s, "edit.undo", json!({}));
        let undone = s.doc().unwrap().node(g).unwrap();
        assert_eq!((undone.children.len(), &undone.repeat), (2, &own.repeat), "{repeat}");
    }
}

#[test]
fn a_round_layer_and_effects_apply_alike_in_png_and_svg() {
    let cases = [
        ("a circle", json!({"fill": "#208040"})),
        ("a blurred circle", json!({"fill": "#208040", "effects": [{"type": "layerBlur", "radius": 6}]})),
        (
            "a circle with a shadow",
            json!({"fill": "#208040", "effects": [{"type": "dropShadow", "offset": [4, 6], "radius": 4, "color": "#00000080"}]}),
        ),
        // Grain falls by the layer: the copies keep the grain the repeat drew.
        ("a circle with noise", json!({"fill": "#208040", "effects": [{"type": "noise", "size": 2, "density": 0.5}]})),
        ("a circle with texture", json!({"fill": "#208040", "effects": [{"type": "texture", "radius": 4}]})),
    ];
    for (what, props) in cases {
        let mut s = Session::new();
        let dot = shape(&mut s, "shape.ellipse", (100, 20, 30, 30), props);
        let g = group(&mut s, &[dot], json!({"kind": "radial", "count": 8, "offset": 50}));
        let before = applies_alike(&mut s, g, what);
        assert_eq!(svg(&before, g), svg(s.doc().unwrap(), g), "{what}: the SVG writes the copies Apply makes, effects too");
    }
    // Grain on the repeated group itself stays where it was when Apply fits the group to its copies.
    for (what, effects) in [
        ("noise on the group", json!([{"type": "noise", "size": 2, "density": 0.5}])),
        ("texture on the group", json!([{"type": "texture", "radius": 4}])),
    ] {
        let mut s = Session::new();
        let dot = shape(&mut s, "shape.ellipse", (100, 20, 30, 30), json!({"fill": "#208040"}));
        let g = group(&mut s, &[dot], json!({"kind": "radial", "count": 8, "offset": 50}));
        run(&mut s, "node.set", json!({"ids": [g], "props": {"effects": effects}}));
        let before = applies_alike(&mut s, g, what);
        assert_eq!(png(&before, g), png(s.doc().unwrap(), g), "{what}: the same grain");
        assert_eq!(svg(&before, g), svg(s.doc().unwrap(), g), "{what}: the SVG writes the grain Apply keeps");
    }
}

#[test]
fn apply_keeps_each_copys_mask_to_itself() {
    let mut s = Session::new();
    // Under the mask, the mask, and what it masks.
    let under = shape(&mut s, "shape.rectangle", (0, 0, 20, 40), json!({"fill": "#0000FF"}));
    let mask = shape(&mut s, "shape.ellipse", (20, 0, 40, 40), json!({"fill": "#000000"}));
    let masked = shape(&mut s, "shape.rectangle", (20, 10, 60, 20), json!({"fill": "#FF0000"}));
    run(&mut s, "node.set", json!({"ids": [mask], "props": {"isMask": true}}));
    let g = group(&mut s, &[under, mask, masked], json!({"kind": "horizontal", "count": 3, "offset": 10}));
    applies_alike(&mut s, g, "a group with a mask");
}

#[test]
fn nested_repeats_apply_outer_first_and_keep_their_places() {
    let mut s = Session::new();
    let dot = shape(&mut s, "shape.ellipse", (20, 20, 16, 16), json!({"fill": "#FF0000"}));
    let inner = group(&mut s, &[dot], json!({"kind": "horizontal", "count": 3, "offset": 4}));
    let bar = shape(&mut s, "shape.rectangle", (20, 0, 10, 10), json!({"fill": "#0000FF"}));
    let outer = group(&mut s, &[inner, bar], json!({"kind": "radial", "count": 6, "offset": 70}));
    // The inner group alone would grow the outer group's box, which spaces the outer copies.
    assert!(s.execute("object.applyRepeat", &json!({"ids": [inner]})).is_err());

    let doc = s.doc().unwrap().clone();
    let (w, h, drawn) = png(&doc, outer);
    run(&mut s, "object.applyRepeat", json!({"ids": [inner, outer]}));
    let applied = s.doc().unwrap();
    assert_eq!(applied.node(inner).unwrap().repeat, None);
    let (aw, ah, after) = png(applied, outer);
    assert_eq!((aw, ah), (w, h));
    assert!(changed(&after, &drawn) * 1000 < drawn.len(), "both repeats applied draw as they did");
}

#[test]
fn only_groups_take_a_repeat_and_bad_values_are_refused() {
    let (mut s, g) = repeated(json!(null));
    let petal = s.doc().unwrap().node(g).unwrap().children[0];
    let set = |s: &mut Session, ids: &[NodeId], r: Value| s.execute("node.set", &json!({"ids": ids, "props": {"repeat": r}}));
    assert!(set(&mut s, &[petal], json!({"count": 3})).is_err(), "a shape");
    assert!(set(&mut s, &[g], json!({"count": 0})).is_err());
    assert!(set(&mut s, &[g], json!({"count": 1001})).is_err());
    assert!(set(&mut s, &[g], json!({"kind": "spiral", "count": 3})).is_err());
    assert!(s.execute("object.applyRepeat", &json!({"ids": [g]})).is_err(), "nothing to apply");
    assert!(set(&mut s, &[g], json!({"count": 3})).is_ok());
    assert!(set(&mut s, &[g], json!(null)).is_ok());
    assert_eq!(s.doc().unwrap().node(g).unwrap().repeat, None);
}

#[test]
fn repeats_that_would_lose_copies_are_refused() {
    let (mut s, g) = repeated(json!({"count": 1000}));
    let outer = id(&run(&mut s, "object.group", json!({"ids": [g]}))["id"]);
    // Together past what is drawn: the inner copies would go missing.
    assert!(s.execute("node.set", &json!({"ids": [outer], "props": {"repeat": {"count": 20}}})).is_err());
    assert!(s.execute("node.set", &json!({"ids": [outer], "props": {"repeat": {"count": 10}}})).is_ok());
    let n = s.doc().unwrap().node(g).unwrap().clone();
    assert!(s.doc().unwrap().shown_repeat(&n).is_some());
    // A frame doesn't repeat, so a repeated group stays a group until its repeat is applied.
    assert!(s.execute("object.convertToFrame", &json!({"ids": [g]})).is_err());
    // Nor does Ungroup drop the copies.
    assert!(s.execute("object.ungroup", &json!({"ids": [g]})).is_err());
    assert!(s.doc().unwrap().node(g).unwrap().repeat_shown().is_some());

    // Moving a repeated group into another one that would multiply it past what is drawn.
    let (mut s, g) = repeated(json!({"count": 1000}));
    let dot = shape(&mut s, "shape.rectangle", (300, 0, 10, 10), json!({"fill": "#00FF00"}));
    let other = group(&mut s, &[dot], json!({"count": 20}));
    let before = s.doc().unwrap().clone();
    assert!(s.execute("node.reparent", &json!({"ids": [g], "parent": other})).is_err());
    assert!(s.execute("object.group", &json!({"ids": [g, other]})).is_ok(), "side by side, nothing multiplies");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc().unwrap().node(g).unwrap().parent, before.node(g).unwrap().parent, "the refused move changed nothing");
    // Within the limit the move goes through.
    run(&mut s, "node.set", json!({"ids": [g], "props": {"repeat": {"count": 400}}}));
    run(&mut s, "node.reparent", json!({"ids": [g], "parent": other}));
    assert_eq!(s.doc().unwrap().node(g).unwrap().parent, Some(other));
}

#[test]
fn an_export_expands_only_the_repeats_it_draws() {
    let mut s = Session::new();
    let lone = shape(&mut s, "shape.rectangle", (0, 0, 10, 10), json!({"fill": "#00FF00"}));
    // Copies past what one export may make: 120 layers, 1000 times.
    let many: Vec<NodeId> = (0..120).map(|i| shape(&mut s, "shape.rectangle", (100 + i, 0, 1, 1), json!({"fill": "#FF0000"}))).collect();
    let big = group(&mut s, &many, json!({"kind": "radial", "count": 1000, "offset": 100}));
    let doc = s.doc().unwrap();
    assert!(figcraft_svg::try_export_svg(doc, &[big], &Default::default()).is_err(), "too many layers to write");
    assert!(figcraft_svg::try_export_svg(doc, &[lone], &Default::default()).is_ok(), "an unrelated layer still exports");
    assert!(figcraft_pdf::export_nodes_pdf(doc, &[lone]).is_ok());
    // Hidden in what is exported, it isn't drawn either.
    let frame = id(&run(&mut s, "object.frameSelection", json!({"ids": [lone, big]}))["id"]);
    run(&mut s, "node.set", json!({"ids": [big], "props": {"visible": false}}));
    let exports = |doc: &Document, id: NodeId| {
        figcraft_svg::try_export_svg(doc, &[id], &Default::default()).is_ok() && figcraft_pdf::export_nodes_pdf(doc, &[id]).is_ok()
    };
    assert!(exports(s.doc().unwrap(), frame));
    // Nor is a pattern paint that is switched off, or fully transparent.
    for paint in [
        figcraft_color::Paint { visible: false, ..figcraft_color::Paint::pattern(big.0) },
        figcraft_color::Paint { opacity: 0.0, ..figcraft_color::Paint::pattern(big.0) },
    ] {
        s.doc_mut().unwrap().get_mut(lone).unwrap().fills = vec![paint];
        assert!(exports(s.doc().unwrap(), lone));
    }
    // Nor are hidden layers inside a repeat that is drawn: only what shows is copied.
    let dot = shape(&mut s, "shape.rectangle", (0, 300, 4, 4), json!({"fill": "#0000FF"}));
    run(&mut s, "node.set", json!({"ids": [big], "props": {"visible": true}}));
    let shown = id(&run(&mut s, "object.group", json!({"ids": [dot, big]}))["id"]);
    run(&mut s, "node.set", json!({"ids": [big], "props": {"visible": false, "repeat": null}}));
    run(&mut s, "node.set", json!({"ids": [shown], "props": {"repeat": {"kind": "radial", "count": 1000, "offset": 100}}}));
    assert!(exports(s.doc().unwrap(), shown));
}

/// A repeated group tiled by a pattern, on a layer's fill or on a text's own fill, is written with
/// its copies into the cell the canvas draws: its own box, as without the repeat.
#[test]
fn an_svg_tiles_a_repeated_pattern_source_in_its_own_box() {
    use figcraft_color::{Color, Paint, PaintKind};
    use figcraft_doc::{NodeKind, Repeat, RepeatKind, TextData};
    let mut d = Document::new("pattern");
    let page = d.first_page().unwrap();
    let source = d.create(page, NodeKind::Group, "Source", 400.0, 0.0, 20.0, 20.0).unwrap();
    for (x, y, w, h) in [(0.0, 0.0, 6.0, 20.0), (14.0, 14.0, 6.0, 6.0)] {
        let r = d.create(source, NodeKind::Rectangle, "R", x, y, w, h).unwrap();
        d.get_mut(r).unwrap().fills = vec![Paint::solid(Color::from_hex("E03030").unwrap())];
    }
    d.get_mut(source).unwrap().repeat = Some(Box::new(Repeat { kind: RepeatKind::Horizontal, count: 3, offset: -10.0 }));
    let mut fill = Paint::pattern(source.0);
    if let PaintKind::Pattern(pt) = &mut fill.kind {
        pt.spacing = (10.0, 10.0);
    }
    let rect = d.create(page, NodeKind::Rectangle, "Filled", 0.0, 0.0, 200.0, 200.0).unwrap();
    d.get_mut(rect).unwrap().fills = vec![fill.clone()];
    let mut filled = vec![rect];
    // A machine without fonts draws no text.
    figcraft_text::scan_system_fonts();
    let mut td = TextData::new("H");
    td.style.font_size = 200.0;
    td.style.fills = Some(vec![fill]);
    if figcraft_text::layout(&td, None, None).width > 0.0 {
        filled.push(d.create(page, NodeKind::Text(td.into()), "Text", 0.0, 220.0, 200.0, 240.0).unwrap());
    }
    let mut single = d.clone();
    single.get_mut(source).unwrap().repeat = None;
    let cell = |svg: &str| svg.find("<pattern").and_then(|at| Some(svg[at..at + svg[at..].find('>')?].to_string()));
    for id in filled {
        let (repeated, once) = (svg(&d, id), svg(&single, id));
        assert!(cell(&repeated).is_some(), "{repeated}");
        assert_eq!(cell(&repeated), cell(&once), "the cell is the source's own box");
        assert_ne!(repeated, once, "the copies are written into it");
    }
}

/// A group a pattern tiles is the pattern's cell. Apply goes ahead when the copies stay within the
/// group's box, the pattern drawing as before, and is refused when holding them would grow it.
#[test]
fn apply_keeps_the_cell_of_a_pattern_the_group_is_the_source_of() {
    let mut s = Session::new();
    let square = shape(&mut s, "shape.rectangle", (300, 0, 40, 40), json!({"fill": "#E03030"}));
    let dot = shape(&mut s, "shape.rectangle", (304, 4, 8, 8), json!({"fill": "#3030E0"}));
    // Turned about its own centre, a quarter at a time: the copies fill the same box.
    let source = group(&mut s, &[square, dot], json!({"kind": "radial", "count": 4, "offset": 0}));
    let filled = shape(&mut s, "shape.rectangle", (0, 0, 200, 200), json!({"fill": "#FFFFFF"}));
    s.doc_mut().unwrap().get_mut(filled).unwrap().fills = vec![figcraft_color::Paint::pattern(source.0)];
    let before = png(s.doc().unwrap(), filled);
    run(&mut s, "object.applyRepeat", json!({"ids": [source]}));
    assert_eq!(s.doc().unwrap().node(source).unwrap().repeat, None);
    let after = png(s.doc().unwrap(), filled);
    assert_eq!((after.0, after.1), (before.0, before.1));
    assert!(changed(&after.2, &before.2) * 1000 < before.2.len(), "the pattern draws as before");

    // Copies in a row would widen the box, and with it each tile: refused, nothing changed.
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "node.set", json!({"ids": [source], "props": {"repeat": {"kind": "horizontal", "count": 3, "offset": 4}}}));
    let doc = s.doc().unwrap().clone();
    assert!(s.execute("object.applyRepeat", &json!({"ids": [source]})).is_err());
    assert_eq!(s.doc().unwrap().node(source), doc.node(source));

    // The cell is measured by where the group's own first layer stays, not by the group made to
    // hold its copies (here the dot's, which takes the square's box).
    let mut s = Session::new();
    let dot = shape(&mut s, "shape.rectangle", (304, 4, 8, 8), json!({"fill": "#3030E0"}));
    let square = shape(&mut s, "shape.rectangle", (300, 0, 40, 40), json!({"fill": "#E03030"}));
    let source = group(&mut s, &[dot, square], json!({"kind": "radial", "count": 4, "offset": 0}));
    assert_eq!(s.doc().unwrap().node(source).unwrap().children.first(), Some(&dot));
    let filled = shape(&mut s, "shape.rectangle", (0, 0, 200, 200), json!({"fill": "#FFFFFF"}));
    s.doc_mut().unwrap().get_mut(filled).unwrap().fills = vec![figcraft_color::Paint::pattern(source.0)];
    run(&mut s, "object.applyRepeat", json!({"ids": [source]}));

    // An auto layout frame hugging the group's height, as the source: laid out again around the
    // copies, it would grow. Refused, nothing changed.
    let mut s = Session::new();
    let square = shape(&mut s, "shape.rectangle", (300, 0, 40, 40), json!({"fill": "#E03030"}));
    let g = group(&mut s, &[square], json!({"kind": "vertical", "count": 3, "offset": 4}));
    let mark = shape(&mut s, "shape.rectangle", (300, 50, 10, 10), json!({"fill": "#3030E0"}));
    run(&mut s, "layout.add", json!({"ids": [g, mark]}));
    let frame = s.doc().unwrap().node(g).unwrap().parent.unwrap();
    let filled = shape(&mut s, "shape.rectangle", (0, 0, 200, 200), json!({"fill": "#FFFFFF"}));
    s.doc_mut().unwrap().get_mut(filled).unwrap().fills = vec![figcraft_color::Paint::pattern(frame.0)];
    let doc = s.doc().unwrap().clone();
    assert!(s.execute("object.applyRepeat", &json!({"ids": [g]})).is_err());
    assert_eq!(s.doc().unwrap().node(frame), doc.node(frame));
    assert_eq!(s.doc().unwrap().node(g), doc.node(g));
}

/// Commands that would treat a repeated group's own layers as all there is refuse it until the
/// repeat is applied: they would drop the copies, or repeat what they add.
#[test]
fn commands_that_would_drop_the_copies_ask_for_apply_first() {
    let (mut s, g) = repeated(json!({"kind": "radial", "count": 8, "offset": 60}));
    let cutter = shape(&mut s, "shape.rectangle", (80, 0, 40, 40), json!({"fill": "#00FF00"}));
    let doc = s.doc().unwrap().clone();
    for (command, ids) in [
        ("vector.flatten", vec![g]),
        ("component.create", vec![g]),
        ("component.createMultiple", vec![g]),
        ("bool.subtractEach", vec![g, cutter]),
        ("bool.intersectEach", vec![g, cutter]),
    ] {
        assert!(s.execute(command, &json!({"ids": ids})).is_err(), "{command}");
        assert_eq!(s.doc().unwrap().node(g), doc.node(g), "{command} left the group as it was");
        assert_eq!(s.doc().unwrap().node(g).unwrap().children, doc.node(g).unwrap().children);
    }
    // Applied, the copies are layers like any other: Flatten traces all 8.
    run(&mut s, "object.applyRepeat", json!({"ids": [g]}));
    let applied = png(s.doc().unwrap(), g);
    let v = id(&run(&mut s, "vector.flatten", json!({"ids": [g]}))["id"]);
    let b = s.doc().unwrap().world_bounds(v).unwrap();
    let near = |px: u32, len: f64| (f64::from(px) - len).abs() < 2.0;
    assert!(near(applied.0, b.width()) && near(applied.1, b.height()), "{b:?} {:?}", (applied.0, applied.1));
}

/// Flatten traces what is shown: a hidden repeated group loses nothing, so it doesn't hold
/// Flatten back; a shown one still does.
#[test]
fn flatten_goes_past_a_hidden_repeat() {
    let (mut s, g) = repeated(json!({"kind": "radial", "count": 8, "offset": 60}));
    let bar = shape(&mut s, "shape.rectangle", (300, 0, 40, 10), json!({"fill": "#00FF00"}));
    let frame = id(&run(&mut s, "object.frameSelection", json!({"ids": [g, bar]}))["id"]);
    assert!(s.execute("vector.flatten", &json!({"ids": [frame]})).is_err(), "its copies would go");
    run(&mut s, "node.set", json!({"ids": [g], "props": {"visible": false}}));
    run(&mut s, "vector.flatten", json!({"ids": [frame]}));
}

/// A main component with a group in it, and an instance of it inside a group repeated 20 times.
/// Returns the main's group, the instance and the instance's copy of the group.
fn main_and_instance(s: &mut Session) -> (NodeId, NodeId, NodeId) {
    let petal = shape(s, "shape.rectangle", (0, 0, 10, 10), json!({"fill": "#FF0000"}));
    let g = id(&run(s, "object.group", json!({"ids": [petal]}))["id"]);
    let frame = id(&run(s, "object.frameSelection", json!({"ids": [g]}))["id"]);
    let main = id(&run(s, "component.create", json!({"ids": [frame]}))["id"]);
    let instance = id(&run(s, "instance.create", json!({"component": main, "x": 300, "y": 0}))["id"]);
    group(s, &[instance], json!({"count": 20}));
    let copy = s.doc().unwrap().node(instance).unwrap().children[0];
    (g, instance, copy)
}

#[test]
fn repeats_in_instances_follow_their_main_component() {
    let mut s = Session::new();
    let (g, _, copy) = main_and_instance(&mut s);
    // An instance's group takes no repeat of its own: it is rebuilt from the main's.
    assert!(s.execute("node.set", &json!({"ids": [copy], "props": {"repeat": {"count": 3}}})).is_err());
    run(&mut s, "node.set", json!({"ids": [g], "props": {"repeat": {"count": 3}}}));
    assert_eq!(s.doc().unwrap().node(copy).unwrap().repeat_shown().map(|r| r.count), Some(3), "the instance follows the main");

    // The main draws 1000 copies, but the instance, repeated 20 times, would draw past the cap:
    // refused, main and instance as they were.
    let mut s = Session::new();
    let (g, _, copy) = main_and_instance(&mut s);
    let doc = s.doc().unwrap().clone();
    assert!(s.execute("node.set", &json!({"ids": [g], "props": {"repeat": {"count": 1000}}})).is_err());
    assert_eq!(s.doc().unwrap().node(g), doc.node(g));
    assert_eq!(s.doc().unwrap().node(copy), doc.node(copy));
}

/// A file whose repeats are past the cap already (counts 100, 200 and 1000, nested): one rect.
fn capped_file() -> (Session, [NodeId; 3]) {
    use figcraft_doc::{NodeKind, Repeat, RepeatKind};
    let mut d = Document::new("capped");
    let mut parent = d.first_page().unwrap();
    let mut groups = [NodeId(0); 3];
    for (k, count) in [100, 200, 1000].into_iter().enumerate() {
        parent = d.create(parent, NodeKind::Group, "G", 0.0, 0.0, 10.0, 10.0).unwrap();
        d.get_mut(parent).unwrap().repeat = Some(Box::new(Repeat { kind: RepeatKind::Horizontal, count, offset: 2.0 }));
        groups[k] = parent;
    }
    d.create(parent, NodeKind::Rectangle, "R", 0.0, 0.0, 10.0, 10.0).unwrap();
    (Session::with_document(d), groups)
}

#[test]
fn a_repeat_capped_in_a_file_stays_editable_and_undoable() {
    let (mut s, [_, middle, inner]) = capped_file();
    let capped = |s: &Session, i: NodeId| s.doc().unwrap().shown_repeat(s.doc().unwrap().node(i).unwrap()).is_none();
    assert!(capped(&s, inner));
    // Taking the middle repeat off leaves the inner one capped as it was: not refused.
    run(&mut s, "node.set", json!({"ids": [middle], "props": {"repeat": null}}));
    assert!(capped(&s, inner));
    // Lowering the inner count brings it under the cap; Undo brings the capped one back, and Redo
    // takes it away again.
    run(&mut s, "node.set", json!({"ids": [inner], "props": {"repeat": {"count": 5}}}));
    assert!(!capped(&s, inner));
    run(&mut s, "edit.undo", json!({}));
    assert!(capped(&s, inner));
    run(&mut s, "edit.redo", json!({}));
    assert!(!capped(&s, inner));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc().unwrap().node(middle).unwrap().repeat.is_some(), "back to the file as it opened");
}

/// Undo in a batch, and going back from a version shown in place of the file, bring back a capped
/// repeat the file had, as Undo itself does: neither is refused half way, the history or the
/// preview already moved.
#[test]
fn a_capped_repeat_comes_back_through_a_batched_undo_and_a_version_preview() {
    let (mut s, [_, middle, _]) = capped_file();
    let has_repeat = |s: &Session| s.doc().unwrap().node(middle).unwrap().repeat.is_some();
    run(&mut s, "node.set", json!({"ids": [middle], "props": {"repeat": null}}));
    run(&mut s, "command.batch", json!({"commands": [{"command": "edit.undo"}]}));
    assert!(has_repeat(&s), "the batch's undo brought the capped repeat back");

    // A version without the repeat, shown and left again: the file has its capped repeat back.
    run(&mut s, "node.set", json!({"ids": [middle], "props": {"repeat": null}}));
    let v = run(&mut s, "file.saveVersion", json!({"name": "Without"}));
    run(&mut s, "edit.undo", json!({}));
    assert!(has_repeat(&s));
    run(&mut s, "version.preview", json!({"id": v["id"]}));
    assert!(!has_repeat(&s));
    run(&mut s, "version.exitPreview", json!({}));
    assert!(has_repeat(&s), "back to the file, its capped repeat included");
    // A new edit that caps a repeat is still refused, in a batch too.
    let r =
        s.execute("command.batch", &json!({"commands": [{"command": "node.set", "params": {"ids": [middle], "props": {"repeat": {"count": 3}}}}]}));
    assert!(r.is_ok(), "under the cap");
    let inner = s.doc().unwrap().node(middle).unwrap().children[0];
    run(&mut s, "node.set", json!({"ids": [inner], "props": {"repeat": {"count": 5}}}));
    let r =
        s.execute("command.batch", &json!({"commands": [{"command": "node.set", "params": {"ids": [inner], "props": {"repeat": {"count": 1000}}}}]}));
    assert!(r.is_err(), "past it");
}

/// A gap or size that is a finite number can still put a later copy beyond the number range.
#[test]
fn a_repeat_whose_copies_would_reach_past_the_number_range_is_refused() {
    let (mut s, g) = repeated(json!(null));
    let doc = s.doc().unwrap().clone();
    assert!(s.execute("node.set", &json!({"ids": [g], "props": {"repeat": {"kind": "horizontal", "count": 4, "offset": 1e308}}})).is_err());
    assert_eq!(s.doc().unwrap().node(g), doc.node(g), "nothing changed");
    run(&mut s, "node.set", json!({"ids": [g], "props": {"repeat": {"kind": "vertical", "count": 4, "offset": 1e307}}}));
    let petal = s.doc().unwrap().node(g).unwrap().children[0];
    assert!(s.execute("node.set", &json!({"ids": [petal], "props": {"y": 1.7e308}})).is_err(), "nor a layer moved where its copies would");
}

/// Each repeat alone stays in the number range, but a copy inside a copy adds both gaps: refused
/// when the inner repeat would carry the copies of the outer one beyond it.
#[test]
fn nested_repeats_whose_copies_together_would_reach_past_the_number_range_are_refused() {
    let mut s = Session::new();
    let square = shape(&mut s, "shape.rectangle", (300, 0, 40, 40), json!({"fill": "#E03030"}));
    let inner = group(&mut s, &[square], json!(null));
    let outer = id(&run(&mut s, "object.group", json!({"ids": [inner]}))["id"]);
    let far = json!({"repeat": {"kind": "horizontal", "count": 2, "offset": 1e308}});
    run(&mut s, "node.set", json!({"ids": [outer], "props": far}));
    let doc = s.doc().unwrap().clone();
    assert!(s.execute("node.set", &json!({"ids": [inner], "props": far})).is_err(), "the copies of both together overflow");
    assert_eq!(s.doc().unwrap().node(inner), doc.node(inner), "nothing changed");
    // A layer further in, in a frame at the group's corner, counts as well.
    let mut s = Session::new();
    let page = s.doc().unwrap().first_page().unwrap();
    let frame = s.doc_mut().unwrap().create(page, figcraft_doc::NodeKind::Frame, "Frame", 0.0, 0.0, 40.0, 40.0).unwrap();
    s.doc_mut().unwrap().create(frame, figcraft_doc::NodeKind::Rectangle, "Far", 1e308, 0.0, 10.0, 10.0).unwrap();
    let g = group(&mut s, &[frame], json!(null));
    let doc = s.doc().unwrap().clone();
    assert!(s.execute("node.set", &json!({"ids": [g], "props": far})).is_err(), "the layer in the frame overflows in the copy");
    assert_eq!(s.doc().unwrap().node(g), doc.node(g), "nothing changed");
    // A group placed far off, its copies further still: beyond the range on the page.
    let mut s = Session::new();
    let page = s.doc().unwrap().first_page().unwrap();
    let off = s.doc_mut().unwrap().create(page, figcraft_doc::NodeKind::Rectangle, "Off", 1e308, 0.0, 10.0, 10.0).unwrap();
    let g = group(&mut s, &[off], json!(null));
    let doc = s.doc().unwrap().clone();
    assert!(s.execute("node.set", &json!({"ids": [g], "props": far})).is_err(), "the second copy is past the range on the page");
    assert_eq!(s.doc().unwrap().node(g), doc.node(g), "nothing changed");
    // A plain frame moved far off moves the copies inside it with it: refused, the frame stays.
    let mut s = Session::new();
    let page = s.doc().unwrap().first_page().unwrap();
    let holder = s.doc_mut().unwrap().create(page, figcraft_doc::NodeKind::Frame, "Holder", 0.0, 0.0, 100.0, 100.0).unwrap();
    let inside = s.doc_mut().unwrap().create(holder, figcraft_doc::NodeKind::Rectangle, "Inside", 0.0, 0.0, 10.0, 10.0).unwrap();
    let g = group(&mut s, &[inside], json!(null));
    run(&mut s, "node.set", json!({"ids": [g], "props": far}));
    let doc = s.doc().unwrap().clone();
    assert!(s.execute("node.set", &json!({"ids": [holder], "props": {"x": 1e308}})).is_err(), "the copy inside goes past the range");
    assert_eq!(s.doc().unwrap().node(holder), doc.node(holder), "the frame keeps its place");
    // Far apart the other way: on the page the group's place and a layer's cancel out, but in the
    // group's own space, where its copies' bounds are measured, the copy is past the range.
    let mut s = Session::new();
    let page = s.doc().unwrap().first_page().unwrap();
    let frame = s.doc_mut().unwrap().create(page, figcraft_doc::NodeKind::Frame, "Frame", -1e308, 0.0, 40.0, 40.0).unwrap();
    s.doc_mut().unwrap().create(frame, figcraft_doc::NodeKind::Rectangle, "Far", 1e308, 0.0, 10.0, 10.0).unwrap();
    let g = group(&mut s, &[frame], json!(null));
    let doc = s.doc().unwrap().clone();
    assert!(s.execute("node.set", &json!({"ids": [g], "props": far})).is_err(), "past the range in the group's space");
    assert_eq!(s.doc().unwrap().node(g), doc.node(g), "nothing changed");
    // The same repeat with no repeat around it is fine.
    let lone = shape(&mut s, "shape.rectangle", (300, 300, 40, 40), json!({"fill": "#3030E0"}));
    let lone = group(&mut s, &[lone], json!(null));
    run(&mut s, "node.set", json!({"ids": [lone], "props": far}));
}

/// A fixed-size auto layout frame as the source: Apply keeps its box, but the wider group would
/// push the layer after it along the row, in every tile. Refused, nothing changed.
#[test]
fn apply_keeps_the_layers_of_a_fixed_pattern_cell_in_place() {
    let mut s = Session::new();
    let square = shape(&mut s, "shape.rectangle", (300, 0, 40, 40), json!({"fill": "#E03030"}));
    let g = group(&mut s, &[square], json!({"kind": "horizontal", "count": 3, "offset": 4}));
    let mark = shape(&mut s, "shape.rectangle", (350, 0, 10, 10), json!({"fill": "#3030E0"}));
    run(&mut s, "layout.add", json!({"ids": [g, mark]}));
    let frame = s.doc().unwrap().node(g).unwrap().parent.unwrap();
    run(&mut s, "node.set", json!({"ids": [frame], "props": {"sizingH": "fixed", "sizingV": "fixed"}}));
    let filled = shape(&mut s, "shape.rectangle", (0, 0, 200, 200), json!({"fill": "#FFFFFF"}));
    s.doc_mut().unwrap().get_mut(filled).unwrap().fills = vec![figcraft_color::Paint::pattern(frame.0)];
    let doc = s.doc().unwrap().clone();
    assert!(s.execute("object.applyRepeat", &json!({"ids": [g]})).is_err());
    assert_eq!(s.doc().unwrap().node(mark), doc.node(mark));
    assert_eq!(s.doc().unwrap().node(g), doc.node(g));
}

/// Taking off an outer repeat that capped one inside it can let that one draw, and so cap one
/// further in: refused, each inner repeat capped or drawn as it was.
#[test]
fn clearing_a_repeat_that_would_cap_another_inside_is_refused() {
    use figcraft_doc::{NodeKind, Repeat, RepeatKind};
    let mut d = Document::new("capped");
    let page = d.first_page().unwrap();
    let mut parent = page;
    let mut groups = Vec::new();
    for count in [100, 0, 200, 60] {
        let kind = if count == 0 { NodeKind::Frame } else { NodeKind::Group };
        parent = d.create(parent, kind, "G", 0.0, 0.0, 10.0, 10.0).unwrap();
        if count > 0 {
            d.get_mut(parent).unwrap().repeat = Some(Box::new(Repeat { kind: RepeatKind::Horizontal, count, offset: 2.0 }));
            groups.push(parent);
        }
    }
    d.create(parent, NodeKind::Rectangle, "R", 0.0, 0.0, 10.0, 10.0).unwrap();
    let mut s = Session::with_document(d);
    let capped = |s: &Session, i: NodeId| s.doc().unwrap().shown_repeat(s.doc().unwrap().node(i).unwrap()).is_none();
    let (outer, middle, inner) = (groups[0], groups[1], groups[2]);
    assert!(capped(&s, middle) && !capped(&s, inner));
    assert!(s.execute("node.set", &json!({"ids": [outer], "props": {"repeat": null}})).is_err());
    assert!(s.doc().unwrap().node(outer).unwrap().repeat.is_some());
    assert!(capped(&s, middle) && !capped(&s, inner));
}

/// A repeated vector mask of two coincident squares, one turned over: their outlines cancel, so
/// in a later copy nothing masked is drawn, clicked or listed; with the turned one hidden, the
/// masked bar is drawn, clicked and listed at that same point.
#[test]
fn picking_through_a_repeated_vector_mask_follows_its_drawn_outline() {
    use figcraft_color::{Color, Paint};
    use figcraft_doc::geometry::{hit_leaf, layers_at};
    use figcraft_doc::{MaskType, NodeKind, Repeat, RepeatKind};
    let mut d = Document::new("cancelling mask");
    let page = d.first_page().unwrap();
    let frame = d.create(page, NodeKind::Frame, "Frame", 0.0, 0.0, 80.0, 20.0).unwrap();
    d.get_mut(frame).unwrap().fills = vec![Paint::solid(Color::WHITE)];
    // Mask copies at 0..20, 30..50 and 60..80.
    let mask = d.create(frame, NodeKind::Group, "Mask", 0.0, 0.0, 20.0, 20.0).unwrap();
    d.create(mask, NodeKind::Rectangle, "Square", 0.0, 0.0, 20.0, 20.0).unwrap();
    let turned = d.create(mask, NodeKind::Rectangle, "Turned", 0.0, 0.0, 20.0, 20.0).unwrap();
    d.get_mut(turned).unwrap().transform = figcraft_geom::Affine::new([-1.0, 0.0, 0.0, 1.0, 20.0, 0.0]);
    let m = d.get_mut(mask).unwrap();
    (m.is_mask, m.mask_type) = (true, MaskType::Vector);
    m.repeat = Some(Box::new(Repeat { kind: RepeatKind::Horizontal, count: 3, offset: 10.0 }));
    let bar = d.create(frame, NodeKind::Rectangle, "Bar", 0.0, 0.0, 80.0, 20.0).unwrap();
    d.get_mut(bar).unwrap().fills = vec![Paint::solid(Color::from_hex("FF0000").unwrap())];
    let at = figcraft_geom::Point::new(45.0, 10.0);
    let seen = |d: &Document| {
        let red = render_node(d, frame, 1.0).unwrap().pixel(45, 10).unwrap().green() < 128;
        let f = figcraft_engine::booleans::result_outline(d, &[]);
        let clicked = hit_leaf(d, page, at, 0.0, Some(&f)) == Some(bar);
        let listed = layers_at(d, page, at, 0.0, Some(&f)).iter().any(|(i, _)| *i == bar);
        (red, clicked, listed)
    };
    assert_eq!(seen(&d), (false, false, false), "the outlines cancel");
    d.get_mut(turned).unwrap().visible = false;
    assert_eq!(seen(&d), (true, true, true), "the square alone lets the bar show");
}

/// An even-odd vector mask in a repeated group: in a later copy, the hole between its two nested
/// squares shows nothing masked, and nothing masked is clicked or listed there; its ring shows,
/// is clicked and listed.
#[test]
fn picking_through_an_even_odd_mask_in_a_later_copy_follows_its_fill() {
    use figcraft_color::{Color, Paint};
    use figcraft_doc::geometry::{hit_leaf, layers_at};
    use figcraft_doc::{MaskType, NodeKind, Repeat, RepeatKind, VectorNetwork, WindingRule};
    let mut d = Document::new("even-odd mask");
    let page = d.first_page().unwrap();
    let frame = d.create(page, NodeKind::Frame, "Frame", 0.0, 0.0, 80.0, 20.0).unwrap();
    d.get_mut(frame).unwrap().fills = vec![Paint::solid(Color::WHITE)];
    // Copies of the group at 0..20, 30..50 and 60..80.
    let g = d.create(frame, NodeKind::Group, "G", 0.0, 0.0, 20.0, 20.0).unwrap();
    let mut rings = figcraft_geom::rounded_rect(20.0, 20.0, [0.0; 4], 0.0);
    let mut inner = figcraft_geom::rounded_rect(10.0, 10.0, [0.0; 4], 0.0);
    inner.apply_affine(figcraft_geom::Affine::translate((5.0, 5.0)));
    rings.extend(inner);
    let mut network = VectorNetwork::from_path(&rings);
    for r in &mut network.regions {
        r.winding = WindingRule::EvenOdd;
    }
    let mask = d.create(g, NodeKind::Vector { network: network.into() }, "Mask", 0.0, 0.0, 20.0, 20.0).unwrap();
    let m = d.get_mut(mask).unwrap();
    (m.is_mask, m.mask_type, m.fills) = (true, MaskType::Vector, vec![Paint::solid(Color::BLACK)]);
    let bar = d.create(g, NodeKind::Rectangle, "Bar", 0.0, 0.0, 20.0, 20.0).unwrap();
    d.get_mut(bar).unwrap().fills = vec![Paint::solid(Color::from_hex("FF0000").unwrap())];
    d.get_mut(g).unwrap().repeat = Some(Box::new(Repeat { kind: RepeatKind::Horizontal, count: 3, offset: 10.0 }));
    let seen = |x: f64, y: f64| {
        let red = render_node(&d, frame, 1.0).unwrap().pixel(x as u32, y as u32).unwrap().green() < 128;
        let at = figcraft_geom::Point::new(x, y);
        let f = figcraft_engine::booleans::result_outline(&d, &[]);
        let clicked = hit_leaf(&d, page, at, 0.0, Some(&f)) == Some(bar);
        let listed = layers_at(&d, page, at, 0.0, Some(&f)).iter().any(|(i, _)| *i == bar);
        (red, clicked, listed)
    };
    assert_eq!(seen(40.0, 10.0), (false, false, false), "in the hole of the second copy");
    assert_eq!(seen(32.0, 10.0), (true, true, true), "on the ring of the second copy");
}

/// A subtract group used as a vector mask: while its cutter is selected, a click in the cutout
/// still picks the cutter, and the masked layer above stays out there.
#[test]
fn a_selected_boolean_masks_cutter_stays_pickable_in_its_cutout() {
    use figcraft_color::{Color, Paint};
    use figcraft_doc::geometry::{hit_leaf, layers_at};
    use figcraft_doc::{BoolOp, MaskType, NodeKind};
    let mut d = Document::new("boolean mask");
    let page = d.first_page().unwrap();
    let mask = d.create(page, NodeKind::BooleanOp { op: BoolOp::Subtract }, "Cut", 0.0, 0.0, 40.0, 40.0).unwrap();
    d.create(mask, NodeKind::Rectangle, "Base", 0.0, 0.0, 40.0, 40.0).unwrap();
    let cutter = d.create(mask, NodeKind::Rectangle, "Cutter", 10.0, 10.0, 20.0, 20.0).unwrap();
    let m = d.get_mut(mask).unwrap();
    (m.is_mask, m.mask_type, m.fills) = (true, MaskType::Vector, vec![Paint::solid(Color::BLACK)]);
    let bar = d.create(page, NodeKind::Rectangle, "Bar", 0.0, 0.0, 40.0, 40.0).unwrap();
    d.get_mut(bar).unwrap().fills = vec![Paint::solid(Color::from_hex("FF0000").unwrap())];
    let at = figcraft_geom::Point::new(20.0, 20.0);
    let selection = [cutter];
    let f = figcraft_engine::booleans::result_outline(&d, &selection);
    assert_eq!(hit_leaf(&d, page, at, 0.0, Some(&f)), Some(cutter));
    let listed = layers_at(&d, page, at, 0.0, Some(&f));
    // Select Layer lists a boolean group as a whole.
    assert!(listed.iter().any(|(i, _)| *i == mask) && !listed.iter().any(|(i, _)| *i == bar), "{listed:?}");
    // Outside the cutout the masked layer shows and is picked.
    assert_eq!(hit_leaf(&d, page, figcraft_geom::Point::new(5.0, 5.0), 0.0, Some(&f)), Some(bar));
}

/// A subtract group as an alpha mask in a repeated group: in a later copy, its hole shows nothing
/// masked, and nothing masked is clicked or listed there; around it the masked layer shows, is
/// clicked and listed.
#[test]
fn picking_through_a_repeated_boolean_alpha_mask_follows_its_result() {
    use figcraft_color::{Color, Paint};
    use figcraft_doc::geometry::{hit_leaf, layers_at};
    use figcraft_doc::{BoolOp, NodeKind, Repeat, RepeatKind};
    let mut d = Document::new("boolean alpha mask");
    let page = d.first_page().unwrap();
    let frame = d.create(page, NodeKind::Frame, "Frame", 0.0, 0.0, 80.0, 20.0).unwrap();
    d.get_mut(frame).unwrap().fills = vec![Paint::solid(Color::WHITE)];
    // Copies of the group at 0..20, 30..50 and 60..80.
    let g = d.create(frame, NodeKind::Group, "G", 0.0, 0.0, 20.0, 20.0).unwrap();
    let mask = d.create(g, NodeKind::BooleanOp { op: BoolOp::Subtract }, "Cut", 0.0, 0.0, 20.0, 20.0).unwrap();
    for (x, w) in [(0.0, 20.0), (5.0, 10.0)] {
        let r = d.create(mask, NodeKind::Rectangle, "R", x, x, w, w).unwrap();
        d.get_mut(r).unwrap().fills = vec![Paint::solid(Color::BLACK)];
    }
    let m = d.get_mut(mask).unwrap();
    (m.is_mask, m.fills) = (true, vec![Paint::solid(Color::BLACK)]);
    let bar = d.create(g, NodeKind::Rectangle, "Bar", 0.0, 0.0, 20.0, 20.0).unwrap();
    d.get_mut(bar).unwrap().fills = vec![Paint::solid(Color::from_hex("FF0000").unwrap())];
    d.get_mut(g).unwrap().repeat = Some(Box::new(Repeat { kind: RepeatKind::Horizontal, count: 3, offset: 10.0 }));
    let seen = |x: f64, y: f64| {
        let red = render_node(&d, frame, 1.0).unwrap().pixel(x as u32, y as u32).unwrap().green() < 128;
        let at = figcraft_geom::Point::new(x, y);
        let f = figcraft_engine::booleans::result_outline(&d, &[]);
        let clicked = hit_leaf(&d, page, at, 0.0, Some(&f)) == Some(bar);
        let listed = layers_at(&d, page, at, 0.0, Some(&f)).iter().any(|(i, _)| *i == bar);
        (red, clicked, listed)
    };
    assert_eq!(seen(40.0, 10.0), (false, false, false), "in the hole of the second copy");
    assert_eq!(seen(32.0, 10.0), (true, true, true), "around it");
}

/// Dragged into a frame in a group repeated 20 times, a group repeated 1000 times would draw past
/// the cap: the drop is undone with the reason, as `node.reparent` refuses it. Within it the drop
/// goes through.
#[test]
fn a_drop_that_would_cap_a_repeat_is_undone() {
    use figcraft_engine::tools::{PointerEvent, PointerKind};
    for (count, lands) in [(1000, false), (400, true)] {
        let mut s = Session::new();
        let board = shape(&mut s, "shape.rectangle", (300, 0, 100, 100), json!({"fill": "#FFFFFF"}));
        let frame = id(&run(&mut s, "object.frameSelection", json!({"ids": [board]}))["id"]);
        let outer = group(&mut s, &[frame], json!({"kind": "horizontal", "count": 20, "offset": 10}));
        let petal = shape(&mut s, "shape.rectangle", (0, 0, 20, 20), json!({"fill": "#FF0000"}));
        let g = group(&mut s, &[petal], json!({"kind": "vertical", "count": count, "offset": 4}));
        run(&mut s, "select.none", json!({}));
        let page = s.page().unwrap();
        s.pointer(&PointerEvent::at(PointerKind::Down, 10.0, 10.0, 1.0)).unwrap();
        s.pointer(&PointerEvent::at(PointerKind::Move, 200.0, 30.0, 1.0)).unwrap();
        s.pointer(&PointerEvent::at(PointerKind::Move, 340.0, 50.0, 1.0)).unwrap();
        let up = s.pointer(&PointerEvent::at(PointerKind::Up, 340.0, 50.0, 1.0));
        let parent = s.doc().unwrap().node(g).unwrap().parent;
        if lands {
            assert!(up.is_ok(), "{up:?}");
            assert_eq!(parent, Some(frame), "dropped into the frame in {outer:?}");
        } else {
            assert!(up.is_err_and(|e| e.to_string().contains("repeat")));
            assert_eq!(parent, Some(page), "the drop was undone");
            let n = s.doc().unwrap().node(g).unwrap().clone();
            assert!(s.doc().unwrap().shown_repeat(&n).is_some(), "its copies all draw");
        }
    }
}

/// In an auto layout row, a group whose copies reach to its left would be placed anew by their
/// box, moving every copy; and a wider group would shrink a sibling that fills the row, the source
/// of a pattern elsewhere, changing its tiles. Both Applies are refused, nothing changed; out of the
/// auto layout, Apply leaves every copy where it was drawn.
/// A frame that clips its contents and hugs them shows the copies inside its box: Apply would
/// widen the group and the frame with it, showing copies clipped before. Refused, nothing changed.
#[test]
fn apply_in_a_clipping_frame_that_hugs_shows_no_other_copies() {
    let mut s = Session::new();
    let square = shape(&mut s, "shape.rectangle", (0, 0, 40, 40), json!({"fill": "#E03030"}));
    let g = group(&mut s, &[square], json!({"kind": "horizontal", "count": 3, "offset": 4}));
    let mark = shape(&mut s, "shape.rectangle", (0, 50, 10, 10), json!({"fill": "#3030E0"}));
    run(&mut s, "layout.add", json!({"ids": [g, mark]}));
    let frame = s.doc().unwrap().node(g).unwrap().parent.unwrap();
    run(&mut s, "node.set", json!({"ids": [frame], "props": {"sizingH": "hug", "clip": true}}));
    let doc = s.doc().unwrap().clone();
    let refused = s.execute("object.applyRepeat", &json!({"ids": [g]}));
    assert!(refused.is_err_and(|e| e.to_string().contains("clipping")));
    assert_eq!(s.doc().unwrap().node(frame), doc.node(frame), "the frame keeps its box");
    assert_eq!(s.doc().unwrap().node(g), doc.node(g));
}

#[test]
fn apply_in_auto_layout_moves_nothing_that_is_drawn() {
    let mut s = Session::new();
    let square = shape(&mut s, "shape.rectangle", (300, 0, 40, 40), json!({"fill": "#E03030"}));
    let g = group(&mut s, &[square], json!({"kind": "radial", "count": 4, "offset": 60}));
    let mark = shape(&mut s, "shape.rectangle", (350, 0, 10, 10), json!({"fill": "#3030E0"}));
    run(&mut s, "layout.add", json!({"ids": [g, mark]}));
    let doc = s.doc().unwrap().clone();
    let refused = s.execute("object.applyRepeat", &json!({"ids": [g]}));
    assert!(refused.is_err_and(|e| e.to_string().contains("moving them")));
    assert_eq!(s.doc().unwrap().node(square), doc.node(square));
    assert_eq!(s.doc().unwrap().node(g), doc.node(g));

    let mut s = Session::new();
    let square = shape(&mut s, "shape.rectangle", (0, 0, 40, 40), json!({"fill": "#E03030"}));
    let g = group(&mut s, &[square], json!({"kind": "horizontal", "count": 3, "offset": 4}));
    let filler = shape(&mut s, "shape.rectangle", (50, 0, 100, 40), json!({"fill": "#3030E0"}));
    run(&mut s, "layout.add", json!({"ids": [g, filler]}));
    let frame = s.doc().unwrap().node(g).unwrap().parent.unwrap();
    run(&mut s, "node.set", json!({"ids": [frame], "props": {"sizingH": "fixed"}}));
    run(&mut s, "node.set", json!({"ids": [filler], "props": {"sizingH": "fill"}}));
    let tiled = shape(&mut s, "shape.rectangle", (0, 300, 200, 200), json!({"fill": "#FFFFFF"}));
    s.doc_mut().unwrap().get_mut(tiled).unwrap().fills = vec![figcraft_color::Paint::pattern(filler.0)];
    let doc = s.doc().unwrap().clone();
    let refused = s.execute("object.applyRepeat", &json!({"ids": [g]}));
    assert!(refused.is_err_and(|e| e.to_string().contains("tiled by a pattern")));
    assert_eq!(s.doc().unwrap().node(filler), doc.node(filler), "the sibling keeps its width, and its tiles");

    // Out of the auto layout, the copies reaching left stay where they were drawn.
    let (mut s, g) = repeated(json!({"kind": "radial", "count": 4, "offset": 60}));
    let before = png(s.doc().unwrap(), g);
    let petal = s.doc().unwrap().node(g).unwrap().children[0];
    let world = s.doc().unwrap().world_bounds(petal);
    run(&mut s, "object.applyRepeat", json!({"ids": [g]}));
    assert_eq!(s.doc().unwrap().world_bounds(petal), world, "the first copy stays");
    assert!(changed(&png(s.doc().unwrap(), g).2, &before.2) * 1000 < before.2.len());
}

/// A repeated group that is both an operand of a union and the source of a pattern beside it, with
/// a layer that a clear mask hides: the SVG, read back and drawn, has the PNG's pixels. That layer
/// still shapes the union's outline in every copy, and the pattern's tile doesn't paint it.
#[test]
fn an_svg_draws_both_uses_of_a_repeated_operand_tiled_as_a_pattern() {
    use figcraft_color::{Color, Paint};
    use figcraft_doc::{BoolOp, NodeKind, Repeat, RepeatKind};
    let mut d = Document::new("operand and source");
    let p = d.first_page().unwrap();
    let f = d.create(p, NodeKind::Frame, "Frame", 0.0, 0.0, 240.0, 240.0).unwrap();
    d.get_mut(f).unwrap().fills = vec![Paint::solid(Color::from_hex("FFFFFF").unwrap())];
    let bo = d.create(f, NodeKind::BooleanOp { op: BoolOp::Union }, "Union", 10.0, 20.0, 60.0, 60.0).unwrap();
    d.get_mut(bo).unwrap().fills = vec![Paint::solid(Color::from_hex("E03030").unwrap())];
    let g = d.create(bo, NodeKind::Group, "G", 0.0, 0.0, 60.0, 60.0).unwrap();
    // Under the mask, so painted in the tiles.
    let dot = d.create(g, NodeKind::Rectangle, "Dot", 0.0, 0.0, 10.0, 10.0).unwrap();
    d.get_mut(dot).unwrap().fills = vec![Paint::solid(Color::from_hex("30A030").unwrap())];
    let mask = d.create(g, NodeKind::Rectangle, "Clear mask", 0.0, 0.0, 10.0, 10.0).unwrap();
    let m = d.get_mut(mask).unwrap();
    (m.fills, m.is_mask, m.opacity) = (vec![Paint::solid(Color::BLACK)], true, 0.0);
    let hidden = d.create(g, NodeKind::Rectangle, "Hidden", 30.0, 30.0, 20.0, 20.0).unwrap();
    d.get_mut(hidden).unwrap().fills = vec![Paint::solid(Color::from_hex("3030E0").unwrap())];
    d.get_mut(g).unwrap().repeat = Some(Box::new(Repeat { kind: RepeatKind::Horizontal, count: 3, offset: 10.0 }));
    let filled = d.create(f, NodeKind::Rectangle, "Filled", 0.0, 120.0, 240.0, 120.0).unwrap();
    d.get_mut(filled).unwrap().fills = vec![Paint::pattern(g.0)];

    // Written, read back and drawn: the PNG's pixels.
    let back = |d: &Document| {
        let mut b = Document::new("back");
        let bp = b.first_page().unwrap();
        let at = figcraft_svg::import_svg(&mut b, svg(d, f).as_bytes(), bp, 0.0, 0.0, "Back").unwrap();
        png(&b, at)
    };
    let (w, h, drawn) = png(&d, f);
    let (bw, bh, read) = back(&d);
    assert_eq!((bw, bh), (w, h));
    assert!(changed(&read, &drawn) * 200 < drawn.len(), "the SVG draws as the PNG does");
    let pixel = |px: &[u8], x: u32, y: u32| px[((y * w + x) * 4) as usize..][..4].to_vec();
    let white = pixel(&drawn, 235, 100);
    // The hidden layer's place in the last copy is part of the union.
    assert_ne!(pixel(&read, 10 + 140 + 40, 60), white, "the union keeps the hidden layer's outline");
    // Without the hidden layer the tiles draw the same: it isn't painted there.
    let mut without = d.clone();
    without.remove(hidden).unwrap();
    let tiles = |px: &[u8]| px[(120 * w * 4) as usize..].to_vec();
    assert_eq!(tiles(&read), tiles(&back(&without).2), "the tile doesn't paint what the clear mask hides");
    assert_ne!(pixel(&read, 5, 125), white, "the tile paints the layer under the mask");
}
