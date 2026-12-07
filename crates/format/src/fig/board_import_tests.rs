//! FigJam generated layers (#1341). All document content and outlines are synthetic.

use super::*;

/// The synthetic FigJam schema adds generated layout and text alignment records.
fn board_schema() -> Schema {
    board_schema_of(SCHEMA)
}

/// [`board_schema`] over another base schema.
fn board_schema_of(base: &str) -> Schema {
    Schema::parse(&base.replace("enum ShapeWithTextType SQUARE ELLIPSE", "enum ShapeWithTextType SQUARE ROUNDED_RECTANGLE ELLIPSE DIAMOND TRIANGLE_UP TRIANGLE_DOWN PARALLELOGRAM_RIGHT PARALLELOGRAM_LEFT TRAPEZOID PENTAGON HEXAGON OCTAGON STAR PLUS ARROW_LEFT ARROW_RIGHT CHEVRON SPEECH_BUBBLE ENG_DATABASE DOCUMENT_SINGLE PREDEFINED_PROCESS MANUAL_INPUT INTERNAL_STORAGE ENG_QUEUE ENG_FILE ENG_FOLDER SHIELD DOCUMENT_MULTIPLE SUMMING_JUNCTION OR").replace(
        "\nmessage Blob ",
        ", GeneratedData nodeGenerationData, GeneratedData derivedImmutableFrameData, string textAlignHorizontal, string textAlignVertical\nmessage GeneratedData NodeChange[] overrides, uint version\nmessage Blob ",
    ))
    .unwrap()
}

/// Address a generated template child by its full GUID, independently of array order.
fn record(id: u64, mut fields: Vec<(&'static str, Kv<'static>)>) -> Kv<'static> {
    fields.push(("guidPath", o(vec![("guids", arr(vec![o(vec![("sessionID", u(40_000_000)), ("localID", u(id))])]))])));
    o(fields)
}

/// Synthetic styled text with an inline font-size override and explicit text paints.
fn text(chars: &str, size: f64) -> Vec<(&'static str, Kv<'static>)> {
    vec![
        (
            "textData",
            o(vec![
                ("characters", s(chars)),
                ("characterStyleIDs", arr(vec![u(0), u(1)])),
                ("styleOverrideTable", arr(vec![o(vec![("styleID", u(1)), ("fontSize", f(18.0))])])),
            ]),
        ),
        ("fontSize", f(size)),
        ("fontName", o(vec![("family", s("Synthetic Sans")), ("style", s("Bold"))])),
        ("fillPaints", arr(vec![solid(0.0, 0.0, 0.0)])),
        ("textAlignHorizontal", s("LEFT")),
        ("textAlignVertical", s("TOP")),
    ]
}

/// A synthetic note or shape with shuffled background, body and author records.
fn board_node(ty: &'static str) -> Kv<'static> {
    let background = record(0, vec![("fillPaints", arr(vec![solid(1.0, 0.75, 0.25)])), ("opacity", f(1.0))]);
    let note = record(1, text("Olá\nIdea", 24.0));
    let author = record(2, text("Test Author", 12.0));
    let bounds = |id, x, y, w, h| record(id, vec![("size", xy(w, h)), ("transform", at(x, y))]);
    node(
        2,
        Some((1, "!")),
        ty,
        "Board object",
        vec![
            ("size", xy(240.0, 240.0)),
            ("transform", at(100.0, 150.0)),
            ("opacity", f(0.5)),
            ("shapeWithTextType", e("ELLIPSE")),
            // Deliberately shuffled: records are addressed by their full template GUID.
            ("nodeGenerationData", o(vec![("overrides", arr(vec![author, background, note]))])),
            (
                "derivedImmutableFrameData",
                o(vec![
                    ("version", u(1)),
                    (
                        "overrides",
                        arr(vec![
                            bounds(2, 20.0, 204.0, 200.0, 16.0),
                            bounds(1, 20.0, 20.0, 200.0, 160.0),
                            record(
                                0,
                                vec![
                                    ("size", xy(240.0, 240.0)),
                                    ("transform", at(0.0, 0.0)),
                                    ("fillGeometry", arr(vec![o(vec![("commandsBlob", u(0)), ("windingRule", e("NONZERO"))])])),
                                ],
                            ),
                        ]),
                    ),
                ]),
            ),
        ],
    )
}

/// Wrap one board object in a page with its synthetic triangle path blob.
fn message(layer: Kv<'static>) -> Kv<'static> {
    o(vec![
        ("nodeChanges", arr(vec![node(0, None, "DOCUMENT", "Synthetic board", vec![]), node(1, Some((0, "!")), "CANVAS", "Page", vec![]), layer])),
        ("blobs", arr(vec![o(vec![("bytes", Kv::Bytes(triangle_blob()))])])),
    ])
}

/// Encode and import a synthetic board through the public binary file importer.
fn imported(layer: Kv<'static>) -> (Document, Vec<String>) {
    import(&canvas(&board_schema(), &message(layer)), "Synthetic board").unwrap()
}

/// Generated records retain editable geometry, styled text, paints, bounds and authors.
#[test]
fn generated_stickies_and_shapes_keep_their_background_text_and_author() {
    for ty in ["STICKY", "SHAPE_WITH_TEXT"] {
        let (doc, warnings) = imported(board_node(ty));
        assert_eq!(doc.kind, figcraft_doc::FileKind::Design, "the same layers in a .fig stay a design file");
        let frame = named(&doc, "Board object");
        assert!(matches!(frame.kind, NodeKind::Frame));
        assert_eq!(frame.opacity, 0.5);
        assert_eq!(frame.children.len(), if ty == "STICKY" { 3 } else { 2 });
        let background = doc.node(frame.children[0]).unwrap();
        assert!(matches!(background.kind, NodeKind::Vector { .. }));
        assert_eq!(background.fills[0].solid_color().unwrap().to_rgba8(), [255, 191, 64, 255]);
        assert_eq!(background.opacity, 1.0);
        let note = doc.node(frame.children[1]).unwrap();
        let t = note.kind.text().unwrap();
        assert_eq!(t.characters, "Olá\nIdea");
        assert_eq!(t.style.font_size, 24.0);
        assert_eq!(t.style.font_family, "Synthetic Sans");
        assert_eq!(note.fills[0].solid_color().unwrap().to_rgba8(), [0, 0, 0, 255]);
        assert_eq!(note.transform.translation(), figcraft_doc::geom::Vec2::new(20.0, 20.0));
        assert_eq!((note.width, note.height), (200.0, 160.0));
        assert!(t.runs.iter().any(|r| r.style.font_size == 18.0), "inline styles survive");
        if ty == "STICKY" {
            let author = doc.node(frame.children[2]).unwrap();
            assert_eq!(author.kind.text().unwrap().characters, "Test Author");
            assert_eq!(author.kind.text().unwrap().style.font_size, 12.0);
            assert_eq!(author.transform.translation(), figcraft_doc::geom::Vec2::new(20.0, 204.0));
        }
        assert!(!warnings.iter().any(|w| w.contains("skipped")), "{warnings:?}");
    }
}

/// Replace one fixture field, or add it when the synthetic object omits it.
fn set(value: &mut Kv<'static>, field: &'static str, replacement: Kv<'static>) {
    let Kv::Object(fields) = value else { panic!("object") };
    if let Some((_, old)) = fields.iter_mut().find(|(name, _)| *name == field) {
        *old = replacement;
    } else {
        fields.push((field, replacement));
    }
}

/// Incomplete text records warn while an independently valid background survives.
#[test]
fn missing_generated_bounds_warn_without_losing_the_background() {
    let mut layer = board_node("STICKY");
    set(
        &mut layer,
        "derivedImmutableFrameData",
        o(vec![("version", u(1)), ("overrides", arr(vec![record(0, vec![("size", xy(240.0, 240.0)), ("transform", at(0.0, 0.0))])]))]),
    );
    let (doc, warnings) = imported(layer);
    let frame = named(&doc, "Board object");
    assert_eq!(frame.children.len(), 1);
    let background = doc.node(frame.children[0]).unwrap();
    assert!(matches!(background.kind, NodeKind::Rectangle));
    assert_eq!(background.fills.len(), 1);
    assert!(warnings.iter().any(|w| w.contains("missing its style or bounds")), "{warnings:?}");
}

/// Invalid child bounds are rejected before they reach the document model.
#[test]
fn invalid_generated_sizes_and_transforms_are_skipped() {
    for (width, x) in [(-1.0, 20.0), (f64::INFINITY, 20.0), (200.0, f64::NAN)] {
        let mut layer = board_node("STICKY");
        set(
            &mut layer,
            "derivedImmutableFrameData",
            o(vec![("version", u(1)), ("overrides", arr(vec![record(1, vec![("size", xy(width, 160.0)), ("transform", at(x, 20.0))])]))]),
        );
        // The fixture encoder refuses non-finite floats; exercise the mapper's guard directly.
        let msg = message(layer);
        let (json, warnings, _) = map::to_rest(&msg, "Invalid bounds", 100);
        let (doc, _) = crate::rest::import(&json, &|_| None).unwrap();
        assert!(named(&doc, "Board object").children.is_empty());
        assert!(warnings.iter().any(|w| w.contains("invalid bounds")), "{warnings:?}");
    }
}

/// Unknown layout versions retain the legacy outer-frame and text fallback.
#[test]
fn unsupported_generated_versions_keep_the_legacy_fallback() {
    let mut layer = board_node("SHAPE_WITH_TEXT");
    set(&mut layer, "derivedImmutableFrameData", o(vec![("version", u(2))]));
    set(&mut layer, "textData", o(vec![("characters", s("Legacy text"))]));
    set(&mut layer, "fillPaints", arr(vec![solid(0.0, 1.0, 0.0)]));
    let (doc, warnings) = imported(layer);
    let frame = named(&doc, "Board object");
    assert_eq!(frame.fills.len(), 1);
    assert_eq!(frame.children.len(), 1);
    assert_eq!(doc.node(frame.children[0]).unwrap().kind.text().unwrap().characters, "Legacy text");
    assert!(warnings.iter().any(|w| w.contains("unsupported")), "{warnings:?}");
}

/// Generated backgrounds and text consume the same node budget as ordinary layers.
#[test]
fn generated_children_stay_within_the_layer_budget() {
    for cap in 1..6 {
        let msg = message(board_node("STICKY"));
        let (json, warnings, _) = map::to_rest(&msg, "Budget", cap);
        /// Count every emitted layer, including generated children.
        fn count(n: &Value) -> usize {
            1 + n.get("children").and_then(Value::as_array).map_or(0, |kids| kids.iter().map(count).sum::<usize>())
        }
        assert_eq!(count(&json["document"]) - 2, cap.min(4), "{json}");
        if cap < 4 {
            assert!(warnings.iter().any(|w| w.contains("limit") || w.contains("skipped")), "{warnings:?}");
        }
    }
}

/// Malformed generated records remain safe to map and import.
#[test]
fn malformed_generated_records_never_panic() {
    for junk in [Kv::Bool(false), f(f64::NAN), f(f64::INFINITY), s("junk"), arr(vec![]), o(vec![])] {
        for field in ["nodeGenerationData", "derivedImmutableFrameData"] {
            let mut layer = board_node("STICKY");
            set(&mut layer, field, junk.clone());
            let msg = message(layer);
            let (json, _, _) = map::to_rest(&msg, "Junk", 100);
            let _ = crate::rest::import(&json, &|_| None);
        }
    }
}

/// A non-rectangular background saved only as an editable network, with no path geometry.
#[test]
fn generated_background_reads_its_network_before_falling_back_to_a_rectangle() {
    use super::super::network::{self, Network, Region, Segment, Vertex};

    let outline = network::encode(&Network {
        vertices: vec![Vertex { style: 0, x: 0.0, y: 0.0 }, Vertex { style: 0, x: 240.0, y: 0.0 }, Vertex { style: 0, x: 120.0, y: 240.0 }],
        segments: (0..3).map(|a| Segment { style: 0, a, b: (a + 1) % 3, ta: (0.0, 0.0), tb: (0.0, 0.0) }).collect(),
        regions: vec![Region { style: 0, non_zero: true, loops: vec![vec![0, 1, 2]] }],
    });
    for valid in [true, false] {
        let mut layer = board_node("SHAPE_WITH_TEXT");
        set(
            &mut layer,
            "derivedImmutableFrameData",
            o(vec![
                ("version", u(1)),
                (
                    "overrides",
                    arr(vec![record(
                        0,
                        vec![
                            ("size", xy(240.0, 240.0)),
                            ("transform", at(0.0, 0.0)),
                            ("vectorData", o(vec![("vectorNetworkBlob", u(0)), ("normalizedSize", xy(240.0, 240.0))])),
                        ],
                    )]),
                ),
            ]),
        );
        let mut msg = message(layer);
        set(&mut msg, "blobs", arr(vec![o(vec![("bytes", Kv::Bytes(if valid { outline.clone() } else { b"damaged".to_vec() }))])]));
        let (doc, warnings) = import(&canvas(&board_schema(), &msg), "Network background").unwrap();
        let frame = named(&doc, "Board object");
        let background = doc.node(frame.children[0]).unwrap();
        if valid {
            let NodeKind::Vector { network } = &background.kind else { panic!("saved triangle must remain a vector") };
            assert_eq!(network.vertices.len(), 3);
            assert_eq!(network.segments.len(), 3);
            assert_eq!(network.regions.len(), 1);
            assert!(!warnings.iter().any(|w| w.contains("outline is missing")), "{warnings:?}");
        } else {
            assert!(matches!(background.kind, NodeKind::Rectangle));
            assert!(warnings.iter().any(|w| w.contains("outline is missing")), "{warnings:?}");
        }
        assert_eq!(background.fills[0].solid_color().unwrap().to_rgba8(), [255, 191, 64, 255]);
    }
}

/// Missing, invalid or blank generated text must not hide a usable outer text record.
#[test]
fn outer_text_survives_when_generated_text_does_not() {
    for ty in ["STICKY", "SHAPE_WITH_TEXT"] {
        for broken in 0..3 {
            let mut layer = board_node(ty);
            set(&mut layer, "textData", o(vec![("characters", s("Outer saved text"))]));
            set(&mut layer, "fontSize", f(30.0));
            set(
                &mut layer,
                "derivedImmutableFrameData",
                o(vec![
                    ("version", u(1)),
                    (
                        "overrides",
                        arr(vec![
                            record(0, vec![("size", xy(240.0, 240.0)), ("transform", at(0.0, 0.0))]),
                            record(1, vec![("size", xy(if broken == 1 { -1.0 } else { 200.0 }, 160.0)), ("transform", at(20.0, 20.0))]),
                        ]),
                    ),
                ]),
            );
            if broken == 0 {
                set(
                    &mut layer,
                    "nodeGenerationData",
                    o(vec![("overrides", arr(vec![record(0, vec![("fillPaints", arr(vec![solid(1.0, 0.75, 0.25)]))])]))]),
                );
            } else if broken == 2 {
                set(
                    &mut layer,
                    "nodeGenerationData",
                    o(vec![(
                        "overrides",
                        arr(vec![record(0, vec![("fillPaints", arr(vec![solid(1.0, 0.75, 0.25)]))]), record(1, text("  ", 24.0))]),
                    )]),
                );
            }
            let (doc, _) = imported(layer);
            let frame = named(&doc, "Board object");
            assert_eq!(frame.children.len(), 2, "background and fallback text both survive");
            assert!(matches!(doc.node(frame.children[0]).unwrap().kind, NodeKind::Rectangle));
            let text = doc.node(frame.children[1]).unwrap().kind.text().unwrap();
            assert_eq!(text.characters, "Outer saved text");
            assert_eq!(text.style.font_size, 30.0);
        }
    }
}

/// Valid generated text remains authoritative, while the outer fallback still obeys the cap.
#[test]
fn outer_text_fallback_avoids_duplicates_and_respects_the_layer_budget() {
    let mut layer = board_node("STICKY");
    set(&mut layer, "textData", o(vec![("characters", s("Outer saved text"))]));
    let (doc, _) = imported(layer.clone());
    assert!(!doc.nodes().any(|n| n.kind.text().is_some_and(|t| t.characters == "Outer saved text")));
    set(
        &mut layer,
        "derivedImmutableFrameData",
        o(vec![("version", u(1)), ("overrides", arr(vec![record(0, vec![("size", xy(240.0, 240.0)), ("transform", at(0.0, 0.0))])]))]),
    );
    for cap in 1..4 {
        let (json, _, _) = map::to_rest(&message(layer.clone()), "Fallback budget", cap);
        let children = json["document"]["children"][0]["children"][0]["children"].as_array().map_or(0, Vec::len);
        assert_eq!(children + 1, cap);
    }
}

/// A damaged generated network still keeps usable fill or stroke outlines on the outer shape.
#[test]
fn outer_shape_outline_survives_a_damaged_generated_network() {
    for field in ["fillGeometry", "strokeGeometry"] {
        let mut layer = board_node("SHAPE_WITH_TEXT");
        set(&mut layer, field, arr(vec![o(vec![("commandsBlob", u(0)), ("windingRule", e("NONZERO"))])]));
        let paint = if field == "fillGeometry" { "fillPaints" } else { "strokePaints" };
        set(&mut layer, "nodeGenerationData", o(vec![("overrides", arr(vec![record(0, vec![(paint, arr(vec![solid(1.0, 0.75, 0.25)]))])]))]));
        set(
            &mut layer,
            "derivedImmutableFrameData",
            o(vec![
                ("version", u(1)),
                (
                    "overrides",
                    arr(vec![record(
                        0,
                        vec![
                            ("size", xy(240.0, 240.0)),
                            ("transform", at(0.0, 0.0)),
                            ("vectorData", o(vec![("vectorNetworkBlob", u(1)), ("normalizedSize", xy(240.0, 240.0))])),
                        ],
                    )]),
                ),
            ]),
        );
        let mut msg = message(layer);
        set(&mut msg, "blobs", arr(vec![o(vec![("bytes", Kv::Bytes(triangle_blob()))]), o(vec![("bytes", Kv::Bytes(b"damaged".to_vec()))])]));
        let (doc, warnings) = import(&canvas(&board_schema(), &msg), "Outer shape outline").unwrap();
        let frame = named(&doc, "Board object");
        let background = doc.node(frame.children[0]).unwrap();
        let NodeKind::Vector { network } = &background.kind else { panic!("saved outer triangle must remain a vector") };
        assert_eq!(network.vertices.len(), 3, "{field}");
        assert_eq!(network.segments.len(), 3, "{field}");
        assert_eq!(background.fills[0].solid_color().unwrap().to_rgba8(), [255, 191, 64, 255]);
        assert!(frame.fills.is_empty());
        assert!(!warnings.iter().any(|w| w.contains("using its rectangle")), "{warnings:?}");
    }
}

/// A valid generated author cannot replace a missing, invalid or blank sticky body.
#[test]
fn outer_sticky_body_survives_alongside_the_generated_author() {
    for broken in 0..3 {
        let mut layer = board_node("STICKY");
        set(&mut layer, "textData", o(vec![("characters", s("Outer saved body"))]));
        set(&mut layer, "fontSize", f(30.0));
        let mut styles = vec![record(0, vec![("fillPaints", arr(vec![solid(1.0, 0.75, 0.25)]))]), record(2, text("Test Author", 12.0))];
        if broken != 0 {
            styles.push(record(1, text(if broken == 2 { "  " } else { "Generated body" }, 24.0)));
        }
        set(&mut layer, "nodeGenerationData", o(vec![("overrides", arr(styles))]));
        set(
            &mut layer,
            "derivedImmutableFrameData",
            o(vec![
                ("version", u(1)),
                (
                    "overrides",
                    arr(vec![
                        record(0, vec![("size", xy(240.0, 240.0)), ("transform", at(0.0, 0.0))]),
                        record(1, vec![("size", xy(if broken == 1 { -1.0 } else { 200.0 }, 160.0)), ("transform", at(20.0, 20.0))]),
                        record(2, vec![("size", xy(200.0, 16.0)), ("transform", at(20.0, 204.0))]),
                    ]),
                ),
            ]),
        );
        let (doc, _) = imported(layer.clone());
        let frame = named(&doc, "Board object");
        assert_eq!(frame.children.len(), 3, "background, body and author survive (case {broken})");
        let texts: Vec<_> = frame.children.iter().filter_map(|id| doc.node(*id).and_then(|n| n.kind.text())).collect();
        assert_eq!(texts.len(), 2);
        let body = texts.iter().find(|t| t.characters == "Outer saved body").unwrap();
        assert_eq!(body.style.font_size, 30.0);
        let author = texts.iter().find(|t| t.characters == "Test Author").unwrap();
        assert_eq!(author.style.font_size, 12.0);
        for cap in 1..5 {
            let (json, _, _) = map::to_rest(&message(layer.clone()), "Author fallback budget", cap);
            let children = json["document"]["children"][0]["children"][0]["children"].as_array().map_or(0, Vec::len);
            assert_eq!(children + 1, cap);
        }
    }
}

/// A FigJam `.jam` file (#1342) is the same archive as a `.fig` with a `fig-jam.` header on its
/// canvas (synthetic here, never a real file): it imports the same way, as a board, notes and
/// shapes with text as their frames, a table as its stand-in, and a layer type the importer doesn't know is
/// left out with a note instead of failing the file.
#[test]
fn a_jam_file_imports_like_a_fig() {
    let schema = board_schema_of(&SCHEMA.replace("CONNECTOR TABLE", "CONNECTOR TABLE SYNTHETIC_JAM_ONLY"));
    let layers = vec![
        node(0, None, "DOCUMENT", "Synthetic board", vec![]),
        node(1, Some((0, "!")), "CANVAS", "Page", vec![]),
        board_node("STICKY"),
        node(3, Some((1, "\"")), "TABLE", "Synthetic table", vec![("size", xy(200.0, 100.0)), ("transform", at(400.0, 0.0))]),
        node(4, Some((1, "#")), "SYNTHETIC_JAM_ONLY", "Unknown object", vec![("size", xy(50.0, 50.0)), ("transform", at(0.0, 400.0))]),
    ];
    let msg = o(vec![("nodeChanges", arr(layers)), ("blobs", arr(vec![o(vec![("bytes", Kv::Bytes(triangle_blob()))])]))]);
    let mut jam = canvas(&schema, &msg);
    jam.splice(..8, *b"fig-jam.");
    for bytes in [jam.clone(), zip_file(&jam)] {
        assert!(is_fig(&bytes), "read as the same archive");
        let (doc, warnings) = import(&bytes, "Synthetic board").unwrap();
        assert_eq!(doc.kind, figcraft_doc::FileKind::Board, "a FigJam whiteboard opens as a board");
        let note = named(&doc, "Board object");
        assert!(matches!(note.kind, NodeKind::Frame) && note.children.len() == 2, "the sticky is native: its note and author");
        assert_eq!(note.board, Some(figcraft_doc::BoardItem::Sticky { author: "Test Author".into() }));
        assert!(matches!(named(&doc, "Synthetic table").kind, NodeKind::Frame));
        assert!(doc.nodes().all(|n| n.name != "Unknown object"), "left out");
        assert!(warnings.iter().any(|w| w.contains("table layers import as")), "{warnings:?}");
        assert!(warnings.iter().any(|w| w.contains("SYNTHETIC_JAM_ONLY")), "a note says what was left out: {warnings:?}");
    }
}

/// Import `layer` through the public importer as a FigJam whiteboard (`fig-jam.` header).
fn jam(layer: Kv<'static>) -> (Document, Vec<String>) {
    let mut bytes = canvas(&board_schema(), &message(layer));
    bytes.splice(..8, *b"fig-jam.");
    import(&bytes, "Synthetic board").unwrap()
}

/// On a whiteboard a sticky is a native sticky: its colour, size, text and author come along.
#[test]
fn a_jam_sticky_is_a_native_sticky_with_its_colour_text_and_author() {
    let (doc, warnings) = jam(board_node("STICKY"));
    assert_eq!(doc.kind, figcraft_doc::FileKind::Board);
    let frame = named(&doc, "Board object");
    assert_eq!(frame.board, Some(figcraft_doc::BoardItem::Sticky { author: "Test Author".into() }));
    assert_eq!(frame.fills[0].solid_color().unwrap().to_rgba8(), [255, 191, 64, 255]);
    assert_eq!((frame.width, frame.height), (240.0, 240.0));
    assert_eq!(frame.opacity, 0.5);
    let layout = frame.layout.as_ref().expect("sticky auto layout");
    assert_eq!(layout.padding, [20.0; 4]);
    assert_eq!(frame.child_layout.min_h, Some(240.0));
    assert_eq!(frame.children.len(), 2, "the note and its author, no background vector");
    let texts: Vec<_> = frame.children.iter().map(|id| doc.node(*id).unwrap()).collect();
    assert!(texts.iter().all(|n| n.kind.text().is_some()));
    let note = texts[0].kind.text().unwrap();
    assert_eq!(note.characters, "Olá\nIdea");
    assert_eq!(note.style.font_size, 24.0);
    assert!(note.runs.iter().any(|r| r.style.font_size == 18.0), "inline styles survive");
    let author = texts[1].kind.text().unwrap();
    assert_eq!(author.characters, "Test Author");
    assert_eq!(author.style.font_size, 12.0);
    assert!(!warnings.iter().any(|w| w.contains("skipped")), "{warnings:?}");
}

/// A sticky whose author line is not saved has an empty author and just its note.
#[test]
fn a_jam_sticky_without_an_author_line_has_no_author() {
    let mut layer = board_node("STICKY");
    let background = record(0, vec![("fillPaints", arr(vec![solid(1.0, 0.75, 0.25)]))]);
    set(&mut layer, "nodeGenerationData", o(vec![("overrides", arr(vec![background, record(1, text("Olá\nIdea", 24.0))]))]));
    let (doc, _) = jam(layer);
    let frame = named(&doc, "Board object");
    assert_eq!(frame.children.len(), 1);
    let Some(figcraft_doc::BoardItem::Sticky { author }) = &frame.board else { panic!("{:?}", frame.board) };
    assert!(author.is_empty());
}

/// A sticky record that isn't complete keeps today's generated layers and no board item.
#[test]
fn a_damaged_jam_sticky_keeps_the_generated_layers() {
    let gradient = o(vec![("type", e("GRADIENT_LINEAR")), ("visible", Kv::Bool(true))]);
    let cases: Vec<Kv<'static>> = {
        let mut v = Vec::new();
        // Layout version 2.
        let mut a = board_node("STICKY");
        set(&mut a, "derivedImmutableFrameData", o(vec![("version", u(2))]));
        v.push(a);
        // Background record missing.
        let mut b = board_node("STICKY");
        set(&mut b, "nodeGenerationData", o(vec![("overrides", arr(vec![record(1, text("Olá", 24.0))]))]));
        v.push(b);
        // A stroke on the background.
        let mut c = board_node("STICKY");
        let stroked = record(0, vec![("fillPaints", arr(vec![solid(1.0, 0.75, 0.25)])), ("strokePaints", arr(vec![solid(0.0, 0.0, 0.0)]))]);
        set(&mut c, "nodeGenerationData", o(vec![("overrides", arr(vec![stroked, record(1, text("Olá", 24.0))]))]));
        v.push(c);
        // A gradient on the background.
        let mut d = board_node("STICKY");
        let graded = record(0, vec![("fillPaints", arr(vec![gradient]))]);
        set(&mut d, "nodeGenerationData", o(vec![("overrides", arr(vec![graded, record(1, text("Olá", 24.0))]))]));
        v.push(d);
        // Blank note.
        let mut f = board_node("STICKY");
        let background = record(0, vec![("fillPaints", arr(vec![solid(1.0, 0.75, 0.25)]))]);
        set(&mut f, "nodeGenerationData", o(vec![("overrides", arr(vec![background, record(1, text("  ", 24.0))]))]));
        v.push(f);
        v
    };
    for (i, layer) in cases.into_iter().enumerate() {
        let (as_fig, _) = imported(layer.clone());
        let (doc, _) = jam(layer);
        let frame = named(&doc, "Board object");
        assert!(frame.board.is_none(), "case {i}");
        assert_eq!(frame.children.len(), named(&as_fig, "Board object").children.len(), "case {i}: the generated layers, as in a .fig");
    }
}

/// The same sticky in a `.fig` stays the design frame it always was.
#[test]
fn a_fig_sticky_stays_a_design_frame() {
    let (doc, _) = imported(board_node("STICKY"));
    let frame = named(&doc, "Board object");
    assert!(frame.board.is_none());
    assert_eq!(frame.children.len(), 3);
}

/// `board_node("SHAPE_WITH_TEXT")` of one FigJam kind.
fn shape_node(kind: &'static str) -> Kv<'static> {
    let mut layer = board_node("SHAPE_WITH_TEXT");
    set(&mut layer, "shapeWithTextType", e(kind));
    layer
}

/// On a whiteboard a diamond is a native shape: FigCraft draws its outline and its text sits inside.
#[test]
fn a_jam_diamond_is_a_native_shape_drawn_by_figcraft() {
    let (doc, warnings) = jam(shape_node("DIAMOND"));
    let frame = named(&doc, "Board object");
    assert_eq!(frame.board, Some(figcraft_doc::BoardItem::Shape { shape: figcraft_doc::BoardShape::Diamond }));
    assert!(frame.fills.is_empty());
    assert_eq!((frame.width, frame.height), (240.0, 240.0));
    assert_eq!(frame.layout.as_ref().expect("shape auto layout").padding, [0.25 * 240.0; 4]);
    assert_eq!(
        (frame.child_layout.sizing_h, frame.child_layout.sizing_v),
        (figcraft_doc::Sizing::Fixed, figcraft_doc::Sizing::Fixed),
        "a fixed box, as a shape made here: it must not hug its text"
    );
    assert_eq!(frame.children.len(), 2, "the outline and the text: {warnings:?}");
    let outline = doc.node(frame.children[0]).unwrap();
    let NodeKind::Vector { network } = &outline.kind else { panic!("{:?}", outline.kind) };
    assert_eq!(*network, figcraft_doc::VectorNetwork::from_path(&figcraft_doc::BoardShape::Diamond.path(240.0, 240.0)).into());
    assert_eq!(outline.fills[0].solid_color().unwrap().to_rgba8(), [255, 191, 64, 255]);
    assert!(outline.child_layout.absolute);
    assert_eq!(outline.constraints.horizontal, figcraft_doc::HConstraint::Scale);
    assert_eq!(outline.constraints.vertical, figcraft_doc::VConstraint::Scale);
    let label = doc.node(frame.children[1]).unwrap().kind.text().unwrap();
    assert_eq!(label.characters, "Olá\nIdea");
    assert_eq!(label.align_h, figcraft_doc::TextAlignH::Center);
}

/// A shape past the importer's size cap is drawn at the capped size, so its outline stays inside
/// its frame.
#[test]
fn a_jam_shape_past_the_size_cap_draws_its_outline_at_the_cap() {
    let mut layer = shape_node("DIAMOND");
    set(&mut layer, "size", xy(2_000_000.0, 2_000_000.0));
    let (doc, warnings) = jam(layer);
    let frame = named(&doc, "Board object");
    assert_eq!(frame.board, Some(figcraft_doc::BoardItem::Shape { shape: figcraft_doc::BoardShape::Diamond }), "{warnings:?}");
    assert_eq!((frame.width, frame.height), (1e6, 1e6));
    let outline = doc.node(frame.children[0]).unwrap();
    let NodeKind::Vector { network } = &outline.kind else { panic!("{:?}", outline.kind) };
    assert_eq!(*network, figcraft_doc::VectorNetwork::from_path(&figcraft_doc::BoardShape::Diamond.path(1e6, 1e6)).into());
}

/// Every one of FigJam's 30 shape kinds has a FigCraft outline; a kind without one would stay a frame and say which.
#[test]
fn every_figjam_shape_kind_maps_or_stays_a_frame() {
    let kinds = [
        "SQUARE",
        "ROUNDED_RECTANGLE",
        "ELLIPSE",
        "DIAMOND",
        "TRIANGLE_UP",
        "TRIANGLE_DOWN",
        "PARALLELOGRAM_RIGHT",
        "PARALLELOGRAM_LEFT",
        "TRAPEZOID",
        "PENTAGON",
        "HEXAGON",
        "OCTAGON",
        "STAR",
        "PLUS",
        "ARROW_LEFT",
        "ARROW_RIGHT",
        "CHEVRON",
        "SPEECH_BUBBLE",
        "ENG_DATABASE",
        "DOCUMENT_SINGLE",
        "PREDEFINED_PROCESS",
        "MANUAL_INPUT",
        "INTERNAL_STORAGE",
        "ENG_QUEUE",
        "ENG_FILE",
        "ENG_FOLDER",
        "SHIELD",
        "DOCUMENT_MULTIPLE",
        "SUMMING_JUNCTION",
        "OR",
    ];
    assert_eq!(kinds.len(), 30);
    let mut mapped = 0;
    for kind in kinds {
        let table = super::map::board_shape(kind);
        let (doc, warnings) = jam(shape_node(kind));
        let frame = named(&doc, "Board object");
        if let Some(shape) = table {
            mapped += 1;
            assert_eq!(frame.board, Some(figcraft_doc::BoardItem::Shape { shape }), "{kind}");
        } else {
            assert!(frame.board.is_none(), "{kind}");
            assert!(warnings.iter().any(|w| w.contains(kind) && w.contains("no FigCraft outline")), "{kind}: {warnings:?}");
        }
    }
    assert_eq!(mapped, 30);
}

/// A square keeps the paints and weight the file gave it, as read.
#[test]
fn a_square_keeps_its_paints_and_weight() {
    let mut layer = shape_node("SQUARE");
    let background =
        record(0, vec![("fillPaints", arr(vec![solid(1.0, 1.0, 1.0)])), ("strokePaints", arr(vec![solid(0.5, 0.5, 0.5)])), ("strokeWeight", f(4.0))]);
    set(&mut layer, "nodeGenerationData", o(vec![("overrides", arr(vec![background, record(1, text("Olá", 16.0))]))]));
    let (doc, _) = jam(layer);
    let frame = named(&doc, "Board object");
    assert_eq!(frame.board, Some(figcraft_doc::BoardItem::Shape { shape: figcraft_doc::BoardShape::Rectangle }));
    let outline = doc.node(frame.children[0]).unwrap();
    assert_eq!(outline.fills[0].solid_color().unwrap().to_rgba8(), [255, 255, 255, 255]);
    assert_eq!(outline.strokes[0].solid_color().unwrap().to_rgba8(), [128, 128, 128, 255]);
    assert_eq!(outline.stroke.weight, 4.0);
}

/// A shape record that isn't complete keeps today's generated layers and no board item.
#[test]
fn a_damaged_shape_record_keeps_the_generated_layers() {
    let mut cases = Vec::new();
    let mut a = shape_node("DIAMOND");
    set(&mut a, "derivedImmutableFrameData", o(vec![("version", u(2))]));
    cases.push(a);
    let mut b = shape_node("DIAMOND");
    set(&mut b, "nodeGenerationData", o(vec![("overrides", arr(vec![record(1, text("Olá", 16.0))]))]));
    cases.push(b);
    let mut c = shape_node("DIAMOND");
    let background = record(0, vec![("fillPaints", arr(vec![solid(1.0, 1.0, 1.0)]))]);
    set(&mut c, "nodeGenerationData", o(vec![("overrides", arr(vec![background]))]));
    cases.push(c);
    for (i, layer) in cases.into_iter().enumerate() {
        let (as_fig, fig_warnings) = imported(layer.clone());
        let (doc, warnings) = jam(layer);
        let frame = named(&doc, "Board object");
        assert!(frame.board.is_none(), "case {i}");
        assert_eq!(frame.children.len(), named(&as_fig, "Board object").children.len(), "case {i}: the generated layers, as in a .fig");
        let sorted = |mut w: Vec<String>| {
            w.sort();
            w
        };
        assert_eq!(sorted(warnings), sorted(fig_warnings), "case {i}: today's warnings");
    }
}

/// A shape with no text yet is still a native shape (an empty one).
#[test]
fn a_jam_shape_without_text_is_still_a_native_shape() {
    let mut layer = shape_node("SQUARE");
    let background = record(0, vec![("fillPaints", arr(vec![solid(1.0, 1.0, 1.0)]))]);
    set(&mut layer, "nodeGenerationData", o(vec![("overrides", arr(vec![background, record(1, text("", 16.0))]))]));
    let (doc, _) = jam(layer);
    let frame = named(&doc, "Board object");
    assert_eq!(frame.board, Some(figcraft_doc::BoardItem::Shape { shape: figcraft_doc::BoardShape::Rectangle }));
    assert_eq!(doc.node(frame.children[1]).unwrap().kind.text().unwrap().characters, "");
}

/// Blank generated text must not hide text the outer node still carries (#1397): on a whiteboard
/// too, such a shape keeps the generated layers.
#[test]
fn a_jam_shape_whose_text_only_the_outer_node_carries_keeps_it() {
    let mut layer = shape_node("SQUARE");
    set(&mut layer, "textData", o(vec![("characters", s("Outer saved text"))]));
    let background = record(0, vec![("fillPaints", arr(vec![solid(1.0, 1.0, 1.0)]))]);
    set(&mut layer, "nodeGenerationData", o(vec![("overrides", arr(vec![background, record(1, text("  ", 24.0))]))]));
    let (doc, _) = jam(layer);
    let frame = named(&doc, "Board object");
    assert!(frame.board.is_none(), "the generated layers keep the outer text");
    assert!(frame.children.iter().filter_map(|id| doc.node(*id)?.kind.text()).any(|t| t.characters == "Outer saved text"));
}

/// A synthetic whiteboard of two boxes and connectors: one joining them by named and automatic
/// magnets, one from a box to a free point, one inside a moved frame with a free end, and one to
/// a layer the file doesn't have.
fn connected_board() -> Vec<u8> {
    let box_at = |id, name: &str, x| node(id, Some((1, "*")), "RECTANGLE", name, vec![("size", xy(100.0, 100.0)), ("transform", at(x, 600.0))]);
    let joined = |id, name: &str, parent: u64, start: Kv<'static>, finish: Kv<'static>| {
        node(
            id,
            Some((parent, "+")),
            "CONNECTOR",
            name,
            vec![
                ("strokePaints", arr(vec![solid(0.0, 0.0, 0.0)])),
                ("connectorStart", start),
                ("connectorEnd", finish),
                ("connectorLineStyle", e("ELBOWED")),
            ],
        )
    };
    let on = |node, magnet: &'static str| o(vec![("endpointNodeID", g(node)), ("magnet", e(magnet))]);
    let message = o(vec![
        (
            "nodeChanges",
            arr(vec![
                node(0, None, "DOCUMENT", "Synthetic board", vec![]),
                node(1, Some((0, "!")), "CANVAS", "Page", vec![]),
                box_at(60, "A", 0.0),
                box_at(61, "B", 300.0),
                joined(62, "Joined", 1, on(60, "BOTTOM"), on(61, "AUTO")),
                joined(63, "Loose", 1, on(60, "NONE"), o(vec![("position", xy(50.0, 900.0))])),
                node(64, Some((1, "-")), "FRAME", "Frame", vec![("size", xy(400.0, 400.0)), ("transform", at(40.0, 30.0))]),
                joined(65, "Framed", 64, on(60, "AUTO"), o(vec![("position", xy(10.0, 20.0))])),
                joined(66, "Dangling", 1, on(60, "AUTO"), on(99, "AUTO")),
            ]),
        ),
        ("blobs", arr(vec![o(vec![("bytes", Kv::Bytes(triangle_blob()))])])),
    ]);
    let mut bytes = canvas(&board_schema(), &message);
    bytes.splice(..8, *b"fig-jam.");
    bytes
}

/// #1808: on a whiteboard a connector is a native board connector attached to the layers it joins,
/// so it follows them when they move; a free end keeps its point on the page, also inside a frame.
#[test]
fn a_jam_connector_is_attached_to_the_layers_it_joins() {
    use figcraft_doc::{BoardItem, End, Routing, Side};
    let (doc, warnings) = import(&connected_board(), "Synthetic board").unwrap();
    let (a, b) = (named(&doc, "A").id, named(&doc, "B").id);
    let Some(BoardItem::Connector(c)) = &named(&doc, "Joined").board else { panic!("{:?}", named(&doc, "Joined").board) };
    assert!(matches!(c.from, End::Node { node, side: Side::Bottom, .. } if node == a), "{c:?}");
    assert!(matches!(c.to, End::Node { node, side: Side::Auto, .. } if node == b), "{c:?}");
    assert_eq!(c.routing, Routing::Elbow);
    assert!(matches!(named(&doc, "Joined").kind, figcraft_doc::NodeKind::Vector { .. }), "it keeps the line it was drawn with");

    let Some(BoardItem::Connector(loose)) = &named(&doc, "Loose").board else { panic!("the loose connector is attached too") };
    assert!(matches!(loose.from, End::Node { node, .. } if node == a));
    assert_eq!(loose.to, End::Point { x: 50.0, y: 900.0 }, "a free end keeps its point on the page");

    let Some(BoardItem::Connector(framed)) = &named(&doc, "Framed").board else { panic!("one inside a frame is attached too") };
    assert!(matches!(framed.from, End::Node { node, .. } if node == a));
    assert_eq!(framed.to, End::Point { x: 50.0, y: 50.0 }, "a free end in a frame is placed on the page through the frame");

    assert!(named(&doc, "Dangling").board.is_none(), "one to a missing layer stays a plain line");
    let note: Vec<_> = warnings.iter().filter(|w| w.starts_with("connector layers import as vectors")).collect();
    assert_eq!(note, ["connector layers import as vectors"], "only the one left a line is reported: {warnings:?}");
}

/// In a `.fig` design file connectors stay plain lines.
#[test]
fn a_fig_connector_stays_a_line() {
    let mut bytes = connected_board();
    bytes.splice(..8, *b"fig-kiwi");
    let (doc, _) = import(&bytes, "Synthetic design").unwrap();
    assert!(doc.nodes().all(|n| n.board.is_none()));
}

/// On a whiteboard a curved connector saved with its curve's control points is drawn through the
/// saved curve's middle and keeps that bend as its hand-shaped path, so the bend follows its ends
/// when one moves; a damaged control-point list leaves it routed, with no path.
#[test]
fn a_jam_curve_keeps_its_saved_bend_and_follows_its_ends() {
    use figcraft_doc::geom::{Point, Rect};
    use figcraft_doc::{BoardItem, ConnectorPath, RouteEnd, Routing, Side};
    let box_at = |id, name: &str, x, y| node(id, Some((1, "*")), "RECTANGLE", name, vec![("size", xy(100.0, 100.0)), ("transform", at(x, y))]);
    let on = |node, magnet: &'static str| o(vec![("endpointNodeID", g(node)), ("magnet", e(magnet))]);
    let curve = |id, name: &str, points: Vec<Kv<'static>>| {
        node(
            id,
            Some((1, "+")),
            "CONNECTOR",
            name,
            vec![
                ("strokePaints", arr(vec![solid(0.0, 0.0, 0.0)])),
                ("connectorStart", on(60, "RIGHT")),
                ("connectorEnd", on(61, "LEFT")),
                ("connectorLineStyle", e("CURVED")),
                ("connectorBezierControlPoints", arr(points)),
            ],
        )
    };
    let message = o(vec![
        (
            "nodeChanges",
            arr(vec![
                node(0, None, "DOCUMENT", "Synthetic board", vec![]),
                node(1, Some((0, "!")), "CANVAS", "Page", vec![]),
                box_at(60, "A", 0.0, 600.0),
                box_at(61, "B", 300.0, 800.0),
                curve(62, "Bent", vec![xy(250.0, 640.0), xy(250.0, 900.0)]),
                curve(63, "Damaged", vec![xy(250.0, 640.0)]),
                {
                    let mut c = curve(64, "Says", vec![xy(250.0, 640.0), xy(250.0, 900.0)]);
                    let Kv::Object(fields) = &mut c else { panic!() };
                    fields.extend([("textData", o(vec![("characters", s("yes"))])), ("fontSize", f(20.0))]);
                    c
                },
            ]),
        ),
        ("blobs", arr(vec![o(vec![("bytes", Kv::Bytes(triangle_blob()))])])),
    ]);
    let mut bytes = canvas(&board_schema(), &message);
    bytes.splice(..8, *b"fig-jam.");
    let (doc, _) = import(&bytes, "Synthetic board").unwrap();

    let Some(BoardItem::Connector(c)) = &named(&doc, "Bent").board else { panic!("{:?}", named(&doc, "Bent").board) };
    assert_eq!(c.routing, Routing::Curved);
    let Some(path @ ConnectorPath::Bow { .. }) = &c.path else { panic!("{:?}", c.path) };
    // The line as drawn on the page.
    let bent = named(&doc, "Bent");
    let world = doc.world_transform(bent.id);
    let figcraft_doc::NodeKind::Vector { network } = &bent.kind else { panic!() };
    let (s, a, b) = (&network.segments[0], network.vertices[0], network.vertices[1]);
    let drawn = [
        world * Point::new(a.x, a.y),
        world * Point::new(a.x + s.ta.0, a.y + s.ta.1),
        world * Point::new(b.x + s.tb.0, b.y + s.tb.1),
        world * Point::new(b.x, b.y),
    ];
    let middle = |p: &[Point]| ((p[0].to_vec2() + (p[1].to_vec2() + p[2].to_vec2()) * 3.0 + p[3].to_vec2()) / 8.0).to_point();
    let near = |p: Point, q: Point| (p - q).hypot() < 1e-6;
    // Through the saved curve's middle: ((104 + 3·(250 + 250) + 296) / 8, (650 + 3·(640 + 900) + 850) / 8).
    assert!(near(middle(&drawn), Point::new(237.5, 765.0)), "{drawn:?}");
    // It is the route its path gives, so it doesn't jump when the board routes it again.
    let ends = |b: Rect| (RouteEnd::Box(Rect::new(0.0, 600.0, 100.0, 700.0), Side::Right), RouteEnd::Box(b, Side::Left));
    let (from, to) = ends(Rect::new(300.0, 800.0, 400.0, 900.0));
    let routed = figcraft_doc::route_along(from, to, Routing::Curved, Some(path)).unwrap();
    assert!(routed.iter().zip(drawn).all(|(p, q)| near(*p, q)), "{routed:?} {drawn:?}");
    // B moves down 100: the end follows it and the bend goes with the ends' middle (down 50).
    let (from, to) = ends(Rect::new(300.0, 900.0, 400.0, 1000.0));
    let moved = figcraft_doc::route_along(from, to, Routing::Curved, Some(path)).unwrap();
    assert!(near(moved[3], Point::new(296.0, 950.0)), "{moved:?}");
    let plain = figcraft_doc::route_points(from, to, Routing::Curved).unwrap();
    assert!(near(middle(&moved) - (middle(&plain) - Point::ZERO), middle(&drawn) - (Point::new(200.0, 750.0) - Point::ZERO)), "{moved:?}");

    let Some(BoardItem::Connector(damaged)) = &named(&doc, "Damaged").board else { panic!("still a board connector") };
    assert_eq!(damaged.path, None, "a damaged list leaves it routed by itself");

    // A labelled one keeps the same bend, and its label sits halfway along the bent line by
    // length, where the board places a connector's label.
    let says = named(&doc, "Says");
    let Some(BoardItem::Connector(labelled)) = &says.board else { panic!("{:?}", says.board) };
    assert_eq!(labelled.path, c.path);
    let label = doc.nodes().find(|n| matches!(n.board, Some(BoardItem::Label { connector }) if connector == says.id)).expect("a board label");
    let centre = doc.world_transform(label.id) * Point::new(label.width / 2.0, label.height / 2.0);
    let (hx, hy) = super::tail::curve_halfway(drawn.map(|p| (p.x, p.y)));
    assert!((centre - Point::new(hx, hy)).hypot() < 0.5, "{centre:?} ({hx}, {hy})");
}
