//! Text layers and their shared text styles on import: which of the style, the layer's own
//! values and an instance's overrides win, on messages built in code.

use figcraft_doc::{Document, LetterSpacing, StyleKind, TextCase, TextDecoration, TextPosition};
use serde_json::Value;

use super::kiwi::Kv;

type Fields = Vec<(&'static str, Kv<'static>)>;

const NO_STYLE: u64 = 4_294_967_295;

fn object(fields: Fields) -> Kv<'static> {
    Kv::Object(fields)
}

fn guid(id: u64) -> Kv<'static> {
    object(vec![("sessionID", Kv::Uint(9)), ("localID", Kv::Uint(id))])
}

fn link(id: u64) -> Kv<'static> {
    object(vec![("guid", guid(id))])
}

fn node(id: u64, ty: &'static str, name: &str, parent: Option<u64>, mut more: Fields) -> Kv<'static> {
    let mut fields = vec![("guid", guid(id)), ("type", Kv::Enum(ty)), ("name", Kv::Str(name.into()))];
    if let Some(parent) = parent {
        fields.push(("parentIndex", object(vec![("guid", guid(parent)), ("position", Kv::Str("a".into()))])));
    }
    fields.append(&mut more);
    object(fields)
}

fn font(family: &str) -> Kv<'static> {
    object(vec![("family", Kv::Str(family.into())), ("style", Kv::Str("Regular".into())), ("postscript", Kv::Str(String::new()))])
}

fn chars(text: &str) -> Kv<'static> {
    object(vec![("characters", Kv::Str(text.into()))])
}

/// The REST JSON of a page holding `nodes`.
fn rest(nodes: Vec<Kv<'static>>) -> Value {
    let base = vec![node(1, "DOCUMENT", "Document", None, vec![]), node(2, "CANVAS", "Page", Some(1), vec![])];
    let message = object(vec![("nodeChanges", Kv::Array(base.into_iter().chain(nodes).collect()))]);
    super::map::to_rest(&message, "Synthetic text", crate::rest::MAX_NODES).0
}

fn import(value: &Value) -> Document {
    let (doc, warnings) = crate::rest::import_fig(value, &|_| None).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    doc
}

/// Depth-first search for a REST node by name below `v`.
fn find<'v>(v: &'v Value, name: &str) -> Option<&'v Value> {
    if v["name"] == name {
        return Some(v);
    }
    v["children"].as_array()?.iter().find_map(|c| find(c, name))
}

/// A shared text style (Inter, 20 px, with `shared` fields) and a layer linking it whose own
/// copy of the typography is stale (40 px, another family) and which sets `local`.
fn linked(shared: Fields, local: Fields) -> Document {
    let mut definition = vec![("styleType", Kv::Enum("TEXT")), ("fontName", font("Inter")), ("fontSize", Kv::Float(20.0))];
    definition.extend(shared);
    let mut layer = vec![("fontName", font("Stale copy")), ("fontSize", Kv::Float(40.0)), ("styleIdForText", link(10)), ("textData", chars("a\nb"))];
    layer.extend(local);
    import(&rest(vec![node(10, "TEXT", "Shared", Some(2), definition), node(11, "TEXT", "Label", Some(2), layer)]))
}

struct Seen {
    case: TextCase,
    decoration: TextDecoration,
    spacing: f64,
    indent: f64,
    shared_case: TextCase,
}

fn seen(doc: &Document) -> Seen {
    let label = doc.nodes().find(|n| n.name == "Label").unwrap();
    let text = label.kind.text().unwrap();
    // The shared style's typography beats the layer's stale copy, whatever the layer sets locally.
    assert_eq!((text.style.font_family.as_str(), text.style.font_size), ("Inter", 20.0));
    let linked = doc.style(label.styles.text.as_deref().unwrap()).unwrap();
    assert_eq!(linked.name, "Shared");
    let StyleKind::Text { style, .. } = &linked.kind else { panic!("the linked definition must stay a text style") };
    Seen {
        case: text.style.case,
        decoration: text.style.decoration,
        spacing: text.paragraph_spacing,
        indent: text.paragraph_indent,
        shared_case: style.case,
    }
}

#[test]
fn local_case_decoration_and_paragraph_values_beat_the_shared_style() {
    let shared = vec![
        ("textCase", Kv::Enum("UPPER")),
        ("textDecoration", Kv::Enum("UNDERLINE")),
        ("paragraphSpacing", Kv::Float(24.0)),
        ("paragraphIndent", Kv::Float(12.0)),
    ];
    // Nothing set on the layer: the style's values stay.
    let s = seen(&linked(shared.clone(), vec![]));
    assert_eq!((s.case, s.decoration, s.spacing, s.indent), (TextCase::Upper, TextDecoration::Underline, 24.0, 12.0));
    // Explicit values on the layer win, and "original", "none" and zero clear the style's.
    let cleared = vec![
        ("textCase", Kv::Enum("ORIGINAL")),
        ("textDecoration", Kv::Enum("NONE")),
        ("paragraphSpacing", Kv::Float(0.0)),
        ("paragraphIndent", Kv::Float(0.0)),
    ];
    let s = seen(&linked(shared.clone(), cleared));
    assert_eq!((s.case, s.decoration, s.spacing, s.indent), (TextCase::Original, TextDecoration::None, 0.0, 0.0));
    assert_eq!(s.shared_case, TextCase::Upper, "a local value must not change the definition");
    let local = vec![
        ("textCase", Kv::Enum("SMALL_CAPS_FORCED")),
        ("textDecoration", Kv::Enum("STRIKETHROUGH")),
        ("paragraphSpacing", Kv::Float(6.0)),
        ("paragraphIndent", Kv::Float(3.0)),
    ];
    let s = seen(&linked(vec![], local));
    assert_eq!((s.case, s.decoration, s.spacing, s.indent), (TextCase::SmallCaps, TextDecoration::Strikethrough, 6.0, 3.0));
    // A value the importer does not know leaves the style's in place.
    let s = seen(&linked(shared, vec![("textCase", Kv::Enum("UNSUPPORTED_CASE")), ("textDecoration", Kv::Enum("WAVY"))]));
    assert_eq!((s.case, s.decoration), (TextCase::Upper, TextDecoration::Underline));
}

#[test]
fn an_instance_override_beats_the_shared_style_and_a_detach_unlinks_it() {
    let value = rest(vec![
        node(10, "TEXT", "Body", Some(2), vec![("styleType", Kv::Enum("TEXT")), ("fontName", font("Inter")), ("fontSize", Kv::Float(14.0))]),
        node(20, "SYMBOL", "Main", Some(2), vec![]),
        node(
            21,
            "TEXT",
            "Label",
            Some(20),
            vec![("fontName", font("Inter")), ("fontSize", Kv::Float(14.0)), ("styleIdForText", link(10)), ("textData", chars("Hi"))],
        ),
        node(
            30,
            "INSTANCE",
            "Inst",
            Some(2),
            vec![(
                "symbolData",
                object(vec![
                    ("symbolID", guid(20)),
                    (
                        "symbolOverrides",
                        Kv::Array(vec![object(vec![
                            ("guidPath", object(vec![("guids", Kv::Array(vec![guid(21)]))])),
                            ("fontSize", Kv::Float(30.0)),
                        ])]),
                    ),
                ]),
            )],
        ),
        // An explicit "no style" detaches, even when the older field still names a style.
        node(
            40,
            "TEXT",
            "Detached",
            Some(2),
            vec![
                ("fontName", font("Roboto")),
                ("fontSize", Kv::Float(40.0)),
                ("styleIdForText", object(vec![("guid", object(vec![("sessionID", Kv::Uint(NO_STYLE)), ("localID", Kv::Uint(NO_STYLE))]))])),
                ("inheritTextStyleID", guid(10)),
                ("textData", chars("ab")),
            ],
        ),
    ]);
    let label = find(find(&value["document"], "Inst").unwrap(), "Label").unwrap();
    assert_eq!(label["style"]["fontSize"].as_f64(), Some(30.0), "the override beats the style");
    let detached = find(&value["document"], "Detached").unwrap();
    assert!(detached["styles"].get("text").is_none(), "{}", detached["styles"]);
    assert_eq!(detached["style"]["fontSize"].as_f64(), Some(40.0));
}

/// A link naming a library style by its asset `key` and `version` instead of a guid.
fn asset_link(key: &str, version: &str) -> Kv<'static> {
    object(vec![("assetRef", object(vec![("key", Kv::Str(key.into())), ("version", Kv::Str(version.into()))]))])
}

/// The file's copy of library text style "Heading" (Inter 24, asset `lib-heading` version 3).
fn library_heading() -> Kv<'static> {
    node(
        10,
        "TEXT",
        "Heading",
        Some(2),
        vec![
            ("styleType", Kv::Enum("TEXT")),
            ("key", Kv::Str("lib-heading".into())),
            ("version", Kv::Str("3".into())),
            ("fontName", font("Inter")),
            ("fontSize", Kv::Float(24.0)),
        ],
    )
}

/// An override row for the layer at `path` (guids) with `fields`.
fn row(path: &[u64], mut fields: Fields) -> Kv<'static> {
    let mut all = vec![("guidPath", object(vec![("guids", Kv::Array(path.iter().map(|g| guid(*g)).collect()))]))];
    all.append(&mut fields);
    object(all)
}

fn instance(id: u64, name: &str, parent: u64, main: u64, rows: Vec<Kv<'static>>) -> Kv<'static> {
    node(id, "INSTANCE", name, Some(parent), vec![("symbolData", object(vec![("symbolID", guid(main)), ("symbolOverrides", Kv::Array(rows))]))])
}

#[test]
fn a_library_text_style_linked_by_asset_key_is_resolved() {
    let layer = vec![
        ("fontName", font("Stale copy")),
        ("fontSize", Kv::Float(40.0)),
        ("styleIdForText", asset_link("lib-heading", "3")),
        ("textData", chars("Hi")),
    ];
    let doc = import(&rest(vec![library_heading(), node(11, "TEXT", "Label", Some(2), layer)]));
    let label = doc.nodes().find(|n| n.name == "Label").unwrap();
    assert_eq!(doc.style(label.styles.text.as_deref().unwrap()).unwrap().name, "Heading");
    let text = label.kind.text().unwrap();
    assert_eq!((text.style.font_family.as_str(), text.style.font_size), ("Inter", 24.0), "the style beats the stale copy");
    // A version the file holds no copy of names nothing: the layer keeps its own values, unlinked.
    let layer = vec![
        ("fontName", font("Roboto")),
        ("fontSize", Kv::Float(40.0)),
        ("styleIdForText", asset_link("lib-heading", "9")),
        ("textData", chars("Hi")),
    ];
    let value = rest(vec![library_heading(), node(11, "TEXT", "Label", Some(2), layer)]);
    let label = find(&value["document"], "Label").unwrap();
    assert!(label["styles"].get("text").is_none(), "{}", label["styles"]);
    assert_eq!(label["style"]["fontSize"].as_f64(), Some(40.0));
}

#[test]
fn a_library_text_style_an_instance_links_beats_the_copies_below_it_and_outer_overrides_beat_it() {
    let value = rest(vec![
        library_heading(),
        node(11, "TEXT", "Body", Some(2), vec![("styleType", Kv::Enum("TEXT")), ("fontName", font("Inter")), ("fontSize", Kv::Float(14.0))]),
        node(20, "SYMBOL", "Main", Some(2), vec![]),
        node(
            21,
            "TEXT",
            "Label",
            Some(20),
            vec![("fontName", font("Inter")), ("fontSize", Kv::Float(14.0)), ("styleIdForText", link(11)), ("textData", chars("Hi"))],
        ),
        // The instance relinks the label to the library style; its row keeps a stale copy (40).
        instance(30, "Linked", 2, 20, vec![row(&[21], vec![("styleIdForText", asset_link("lib-heading", "3")), ("fontSize", Kv::Float(40.0))])]),
        node(40, "SYMBOL", "Card", Some(2), vec![]),
        instance(41, "Nested", 40, 20, vec![row(&[21], vec![("styleIdForText", asset_link("lib-heading", "3")), ("fontSize", Kv::Float(40.0))])]),
        // An instance of the card sets the size on top of the nested instance's style.
        instance(50, "Outer", 2, 40, vec![row(&[41, 21], vec![("fontSize", Kv::Float(30.0))])]),
    ]);
    let linked = find(find(&value["document"], "Linked").unwrap(), "Label").unwrap();
    assert_eq!(linked["styles"]["text"], "9:10");
    assert_eq!(linked["style"]["fontSize"].as_f64(), Some(24.0), "the linked style beats the copies below it");
    let outer = find(find(&value["document"], "Outer").unwrap(), "Label").unwrap();
    assert_eq!(outer["styles"]["text"], "9:10");
    assert_eq!(outer["style"]["fontSize"].as_f64(), Some(30.0), "an override above the link is kept");
}

#[test]
fn a_row_restating_a_nested_level_loses_to_the_instances_own_row() {
    let label = vec![("fontName", font("Inter")), ("fontSize", Kv::Float(14.0)), ("textData", chars("Hi"))];
    let value = rest(vec![
        node(20, "SYMBOL", "Main", Some(2), vec![]),
        node(21, "TEXT", "Label", Some(20), label),
        // The own row comes first on the wire; the restated nested-level row after it.
        instance(
            30,
            "Inst",
            2,
            20,
            vec![row(&[21], vec![("fontSize", Kv::Float(30.0))]), row(&[21], vec![("fontSize", Kv::Float(12.0)), ("overrideLevel", Kv::Int(1))])],
        ),
    ]);
    let label = find(find(&value["document"], "Inst").unwrap(), "Label").unwrap();
    assert_eq!(label["style"]["fontSize"].as_f64(), Some(30.0));
}

#[test]
fn a_text_property_value_drops_the_run_styles_made_for_the_main_text() {
    let ids = [0u64, 0, 0, 1, 1, 1].map(Kv::Uint).to_vec();
    let value = rest(vec![
        node(
            20,
            "SYMBOL",
            "Main",
            Some(2),
            vec![(
                "componentPropDefs",
                Kv::Array(vec![object(vec![
                    ("id", guid(70)),
                    ("name", Kv::Str("Text".into())),
                    ("type", Kv::Enum("TEXT")),
                    ("initialValue", object(vec![("textValue", chars("Hi you"))])),
                ])]),
            )],
        ),
        node(
            21,
            "TEXT",
            "Label",
            Some(20),
            vec![
                ("fontName", font("Inter")),
                ("fontSize", Kv::Float(12.0)),
                (
                    "textData",
                    object(vec![
                        ("characters", Kv::Str("Hi you".into())),
                        ("characterStyleIDs", Kv::Array(ids)),
                        ("styleOverrideTable", Kv::Array(vec![object(vec![("styleID", Kv::Uint(1)), ("fontSize", Kv::Float(30.0))])])),
                    ]),
                ),
                (
                    "parameterConsumptionMap",
                    object(vec![(
                        "entries",
                        Kv::Array(vec![object(vec![
                            ("variableField", Kv::Enum("TEXT_DATA")),
                            ("variableData", object(vec![("value", object(vec![("propRefValue", object(vec![("defId", guid(70))]))]))])),
                        ])]),
                    )]),
                ),
            ],
        ),
        node(
            30,
            "INSTANCE",
            "Inst",
            Some(2),
            vec![
                ("symbolData", object(vec![("symbolID", guid(20))])),
                (
                    "componentPropAssignments",
                    Kv::Array(vec![object(vec![("defID", guid(70)), ("value", object(vec![("textValue", chars("Goodbye"))]))])]),
                ),
            ],
        ),
    ]);
    let main = find(find(&value["document"], "Main").unwrap(), "Label").unwrap();
    let kept: Vec<u64> = main["characterStyleOverrides"].as_array().map(|a| a.iter().filter_map(Value::as_u64).collect()).unwrap_or_default();
    assert_eq!(kept, [0, 0, 0, 1, 1, 1], "the main keeps its run styles");
    let inst = find(&value["document"], "Inst").unwrap();
    let layer = find(inst, "Label").unwrap();
    assert_eq!(layer["characters"], "Goodbye");
    assert!(layer.get("characterStyleOverrides").is_none(), "positions of the main's runs do not fit the property text");
}

#[test]
fn percent_letter_spacing_stays_a_percentage() {
    let spacing = |units: &'static str, value: f32| object(vec![("value", Kv::Float(value)), ("units", Kv::Enum(units))]);
    let layer = |id, name: &str, letter: Kv<'static>| {
        node(
            id,
            "TEXT",
            name,
            Some(2),
            vec![("fontName", font("Inter")), ("fontSize", Kv::Float(20.0)), ("letterSpacing", letter), ("textData", chars("Hello"))],
        )
    };
    let doc = import(&rest(vec![layer(10, "Percent", spacing("PERCENT", 5.0)), layer(11, "Pixels", spacing("PIXELS", 2.0))]));
    let spacing = |name: &str| doc.nodes().find(|n| n.name == name).unwrap().kind.text().unwrap().style.letter_spacing;
    assert_eq!(spacing("Percent"), LetterSpacing::Percent(5.0));
    assert_eq!(spacing("Pixels"), LetterSpacing::Pixels(2.0));
}

#[test]
fn the_private_percent_is_read_for_fig_imports_only() {
    let value = rest(vec![node(
        10,
        "TEXT",
        "Label",
        Some(2),
        vec![
            ("fontName", font("Inter")),
            ("fontSize", Kv::Float(20.0)),
            ("letterSpacing", object(vec![("value", Kv::Float(5.0)), ("units", Kv::Enum("PERCENT"))])),
            ("textData", chars("Hello")),
        ],
    )]);
    let spacing = |doc: &Document| doc.nodes().find(|n| n.name == "Label").unwrap().kind.text().unwrap().style.letter_spacing;
    assert_eq!(spacing(&import(&value)), LetterSpacing::Percent(5.0));
    // The same JSON through the public REST import is pixels.
    let (public, _) = crate::rest::import(&value, &|_| None).unwrap();
    assert_eq!(spacing(&public), LetterSpacing::Pixels(1.0));
}

/// Text `characters` whose characters take the override table's styles `ids`, each entry
/// `(style id, position)`.
fn positioned(characters: &str, ids: &[u64], table: &[(u64, &'static str)]) -> Kv<'static> {
    let entries = table.iter().map(|(id, p)| object(vec![("styleID", Kv::Uint(*id)), ("fontVariantPosition", Kv::Enum(p))])).collect();
    object(vec![
        ("characters", Kv::Str(characters.into())),
        ("characterStyleIDs", Kv::Array(ids.iter().map(|i| Kv::Uint(*i)).collect())),
        ("styleOverrideTable", Kv::Array(entries)),
    ])
}

fn positions_of(doc: &Document, id: figcraft_doc::NodeId) -> Vec<TextPosition> {
    let td = doc.node(id).and_then(|n| n.kind.text()).unwrap();
    (0..td.char_count()).map(|i| td.position_of(td.style_at(i))).collect()
}

#[test]
fn superscript_and_subscript_come_in_per_style_from_a_fig() {
    let (none, sup, sub) = (TextPosition::None, TextPosition::Superscript, TextPosition::Subscript);
    let text = |id, name, parent, position: Option<&'static str>, data| {
        let mut fields = vec![("fontName", font("Inter")), ("fontSize", Kv::Float(14.0)), ("textData", data)];
        fields.extend(position.map(|p| ("fontVariantPosition", Kv::Enum(p))));
        node(id, "TEXT", name, Some(parent), fields)
    };
    let value = rest(vec![
        // A raised layer with one override back on the line and one lowered.
        text(11, "Raised", 2, Some("SUPER"), positioned("abcd", &[0, 1, 2, 0], &[(1, "NORMAL"), (2, "SUB")])),
        // "H2O" on the line with the "2" lowered.
        text(12, "Formula", 2, None, positioned("H2O", &[0, 1, 0], &[(1, "SUB")])),
        // A shared text style that raises, and a main whose raised mark an instance lowers.
        node(
            10,
            "TEXT",
            "Shared",
            Some(2),
            vec![("styleType", Kv::Enum("TEXT")), ("fontName", font("Inter")), ("fontVariantPosition", Kv::Enum("SUPER"))],
        ),
        node(20, "SYMBOL", "Main", Some(2), vec![]),
        text(21, "Mark", 20, Some("SUPER"), chars("1")),
        node(
            30,
            "INSTANCE",
            "Inst",
            Some(2),
            vec![(
                "symbolData",
                object(vec![
                    ("symbolID", guid(20)),
                    ("symbolOverrides", Kv::Array(vec![row(&[21], vec![("fontVariantPosition", Kv::Enum("SUB"))])])),
                ]),
            )],
        ),
    ]);
    let doc = import(&value);
    let named = |name: &str| doc.nodes().find(|n| n.name == name).unwrap().id;
    assert_eq!(positions_of(&doc, named("Raised")), [sup, none, sub, sup]);
    assert_eq!(positions_of(&doc, named("Formula")), [none, sub, none]);
    let shared = doc.styles.iter().find(|s| s.name == "Shared").unwrap();
    let StyleKind::Text { style, .. } = &shared.kind else { panic!("the definition must stay a text style") };
    assert_eq!(style.position, sup, "the text style keeps its position");
    let main = doc.node(named("Main")).unwrap().children[0];
    let copy = doc.node(named("Inst")).unwrap().children[0];
    assert_eq!((positions_of(&doc, main), positions_of(&doc, copy)), (vec![sup], vec![sub]), "the instance's override wins on its copy only");
}

#[test]
fn replaced_text_does_not_take_the_positions_of_the_text_it_replaced() {
    let (none, sup) = (TextPosition::None, TextPosition::Superscript);
    // The main's "a1" raises its "1" with style 1; the instance replaces the text with "bc", whose
    // own style 1 only makes the "c" larger.
    let replacement = object(vec![
        ("characters", Kv::Str("bc".into())),
        ("characterStyleIDs", Kv::Array(vec![Kv::Uint(0), Kv::Uint(1)])),
        ("styleOverrideTable", Kv::Array(vec![object(vec![("styleID", Kv::Uint(1)), ("fontSize", Kv::Float(20.0))])])),
    ]);
    let value = rest(vec![
        node(20, "SYMBOL", "Main", Some(2), vec![]),
        node(
            21,
            "TEXT",
            "Mark",
            Some(20),
            vec![("fontName", font("Inter")), ("fontSize", Kv::Float(14.0)), ("textData", positioned("a1", &[0, 1], &[(1, "SUPER")]))],
        ),
        node(
            30,
            "INSTANCE",
            "Inst",
            Some(2),
            vec![(
                "symbolData",
                object(vec![("symbolID", guid(20)), ("symbolOverrides", Kv::Array(vec![row(&[21], vec![("textData", replacement)])]))]),
            )],
        ),
    ]);
    let doc = import(&value);
    let named = |name: &str| doc.nodes().find(|n| n.name == name).unwrap().id;
    let main = doc.node(named("Main")).unwrap().children[0];
    let copy = doc.node(named("Inst")).unwrap().children[0];
    assert_eq!(doc.node(copy).and_then(|n| n.kind.text()).map(|t| t.characters.as_str()), Some("bc"), "the instance's text replaces the main's");
    assert_eq!(positions_of(&doc, main), [none, sup]);
    assert_eq!(positions_of(&doc, copy), [none, none], "style 1 of the replacement is its own");
}

#[test]
fn a_layer_linked_to_a_raised_style_is_raised_unless_it_says_otherwise() {
    let (none, sup, sub) = (TextPosition::None, TextPosition::Superscript, TextPosition::Subscript);
    let label = |doc: &Document| positions_of(doc, doc.nodes().find(|n| n.name == "Label").unwrap().id);
    let raised = || vec![("fontVariantPosition", Kv::Enum("SUPER"))];
    // Nothing on the layer: the style's position.
    assert_eq!(label(&linked(raised(), vec![])), [sup, sup, sup]);
    // The layer's own position wins, back on the line included.
    assert_eq!(label(&linked(raised(), vec![("fontVariantPosition", Kv::Enum("NORMAL"))])), [none, none, none]);
    assert_eq!(label(&linked(raised(), vec![("fontVariantPosition", Kv::Enum("SUB"))])), [sub, sub, sub]);
    // A style on the line leaves the layer there.
    assert_eq!(label(&linked(vec![], vec![])), [none, none, none]);
}

#[test]
fn superscript_and_subscript_survive_a_fig_round_trip() {
    let (none, sup, sub) = (TextPosition::None, TextPosition::Superscript, TextPosition::Subscript);
    let mut doc = Document::new("Round trip");
    let page = doc.first_page().unwrap();
    let id = doc.create(page, figcraft_doc::NodeKind::Text(figcraft_doc::TextData::new("$29(1) H2O").into()), "Note", 0.0, 0.0, 200.0, 20.0).unwrap();
    if let Some(figcraft_doc::NodeKind::Text(td)) = doc.node_mut(id).map(|n| &mut n.kind) {
        td.set_position(3, 6, sup);
        td.set_position(8, 9, sub);
    }
    let before = positions_of(&doc, id);
    assert!(before.contains(&sup) && before.contains(&sub), "{before:?}");
    let (bytes, _) = super::export(&doc, None).unwrap();
    let (back, _) = super::import(&bytes, "Round trip").unwrap();
    let note = back.nodes().find(|n| n.name == "Note").unwrap().id;
    assert_eq!(positions_of(&back, note), before);
    assert_eq!(positions_of(&back, note)[0], none);
}

/// #2338: a main cached from a library (on a hidden page) keeps its superscript, as the visible
/// instance of it does.
#[test]
fn a_cached_library_main_keeps_its_superscript_with_its_instance() {
    let (none, sup) = (TextPosition::None, TextPosition::Superscript);
    let value = rest(vec![
        node(3, "CANVAS", "Remote library", Some(1), vec![("internalOnly", Kv::Bool(true))]),
        node(20, "SYMBOL", "Cached note", Some(3), vec![]),
        node(
            21,
            "TEXT",
            "Mark",
            Some(20),
            vec![("fontName", font("Inter")), ("fontSize", Kv::Float(14.0)), ("textData", positioned("a1", &[0, 1], &[(1, "SUPER")]))],
        ),
        node(30, "INSTANCE", "Visible note", Some(2), vec![("symbolData", object(vec![("symbolID", guid(20))]))]),
    ]);
    assert!(value.get(crate::rest::FIG_LIBRARY_CONTEXTS_FIELD).is_some(), "the main is in the library cache");
    let doc = import(&value);
    let main = doc.nodes().find(|n| n.name == "Cached note").unwrap();
    assert!(doc.library_store().is_some_and(|_| doc.is_remote(main.id)), "the main comes in as a cached library main");
    let copy = doc.node(doc.nodes().find(|n| n.name == "Visible note").unwrap().id).unwrap().children[0];
    assert_eq!(positions_of(&doc, main.children[0]), [none, sup], "the cached main");
    assert_eq!(positions_of(&doc, copy), [none, sup], "its visible instance");
}
