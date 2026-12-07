//! Component properties as current `.fig` files write them, on synthetic messages: the copy of a
//! set's definitions each variant keeps (`parentPropDefId`, no name or type of its own), and
//! assignments that carry their value only in the variable form (`varValue`).

use figcraft_doc::NodeKind;
use serde_json::Value;

use super::kiwi::Kv;
use super::map::to_rest;

fn g(local: u32) -> Kv<'static> {
    Kv::Object(vec![("sessionID", Kv::Uint(9)), ("localID", Kv::Uint(u64::from(local)))])
}

fn o(fields: Vec<(&'static str, Kv<'static>)>) -> Kv<'static> {
    Kv::Object(fields)
}

fn s(text: &str) -> Kv<'static> {
    Kv::Str(text.into())
}

fn node(local: u32, kind: &'static str, name: &str, parent: Option<u32>, mut fields: Vec<(&'static str, Kv<'static>)>) -> Kv<'static> {
    let mut all = vec![("guid", g(local)), ("type", Kv::Enum(kind)), ("name", s(name))];
    if let Some(parent) = parent {
        all.push(("parentIndex", o(vec![("guid", g(parent)), ("position", s("!"))])));
    }
    all.append(&mut fields);
    o(all)
}

/// A layer's `field` bound to property definition `def`.
fn bound(field: &'static str, def: u32) -> (&'static str, Kv<'static>) {
    let entry = o(vec![
        ("variableField", Kv::Enum(field)),
        ("variableData", o(vec![("value", o(vec![("propRefValue", o(vec![("defId", g(def))]))])), ("dataType", Kv::Enum("PROP_REF"))])),
    ]);
    ("parameterConsumptionMap", o(vec![("entries", Kv::Array(vec![entry]))]))
}

fn definition(id: u32, name: &str, kind: &'static str, initial: Kv<'static>) -> Kv<'static> {
    o(vec![("id", g(id)), ("name", s(name)), ("type", Kv::Enum(kind)), ("initialValue", initial)])
}

/// An assignment of `def` that leaves `value` empty and says it in `varValue` only.
fn variable_assignment(def: u32, data_type: &'static str, value: Kv<'static>) -> Kv<'static> {
    o(vec![
        ("defID", g(def)),
        ("value", o(vec![])),
        ("varValue", o(vec![("value", value), ("dataType", Kv::Enum(data_type)), ("resolvedDataType", Kv::Enum(data_type))])),
    ])
}

fn message(nodes: Vec<Kv<'static>>) -> Kv<'static> {
    let mut all = vec![node(1, "DOCUMENT", "Document", None, vec![]), node(2, "CANVAS", "Page", Some(1), vec![])];
    all.extend(nodes);
    o(vec![("nodeChanges", Kv::Array(all))])
}

fn by_id<'v>(v: &'v Value, id: &str) -> &'v Value {
    fn find<'v>(v: &'v Value, id: &str) -> Option<&'v Value> {
        if v.get("id").and_then(Value::as_str) == Some(id) {
            return Some(v);
        }
        v.get("children").and_then(Value::as_array).into_iter().flatten().find_map(|v| find(v, id))
    }
    find(v, id).unwrap_or_else(|| panic!("no layer {id}"))
}

fn instance_props(doc: &figcraft_doc::Document) -> &std::collections::BTreeMap<String, Value> {
    let instance = doc.ids().filter_map(|id| doc.node(id)).find(|n| n.name == "Instance").unwrap();
    let NodeKind::Instance { props, .. } = &instance.kind else { panic!("not an instance") };
    props
}

/// A "Field" set with a BOOL definition (9:70), a variant whose "Hint text" reads its copy (9:71),
/// and an instance of the variant that sets the property false through definition `assigned`.
fn field_set(assigned: u32) -> Kv<'static> {
    message(vec![
        node(
            9,
            "FRAME",
            "Field",
            Some(2),
            vec![
                ("isStateGroup", Kv::Bool(true)),
                ("componentPropDefs", Kv::Array(vec![definition(70, "Hint", "BOOL", o(vec![("boolValue", Kv::Bool(true))]))])),
            ],
        ),
        node(
            10,
            "SYMBOL",
            "State=Default",
            Some(9),
            vec![("componentPropDefs", Kv::Array(vec![o(vec![("id", g(71)), ("parentPropDefId", g(70))])]))],
        ),
        node(11, "TEXT", "Hint text", Some(10), vec![bound("VISIBLE", 71)]),
        node(
            20,
            "INSTANCE",
            "Instance",
            Some(2),
            vec![
                ("symbolData", o(vec![("symbolID", g(10))])),
                ("componentPropAssignments", Kv::Array(vec![o(vec![("defID", g(assigned)), ("value", o(vec![("boolValue", Kv::Bool(false))]))])])),
            ],
        ),
    ])
}

#[test]
fn variant_layers_bind_to_the_set_properties_their_copies_name() {
    let msg = field_set(71);
    let (rest, _, _) = to_rest(&msg, "Synthetic", crate::rest::MAX_NODES);
    assert_eq!(by_id(&rest["document"], "9:9")["componentPropertyDefinitions"]["Hint#9:70"]["type"], "BOOLEAN");
    assert_eq!(by_id(&rest["document"], "9:11")["componentPropertyReferences"]["visible"], "Hint#9:70");
    assert_eq!(by_id(&rest["document"], "9:20")["componentProperties"]["Hint#9:70"]["value"], false);

    let (doc, _) = crate::rest::import_fig(&rest, &crate::rest::no_images).unwrap();
    let hint = doc.ids().filter_map(|id| doc.node(id)).find(|n| n.name == "Hint text" && n.source.is_none()).unwrap();
    assert_eq!(hint.prop_refs.get("visible").map(String::as_str), Some("Hint"));
    assert_eq!(instance_props(&doc).get("Hint"), Some(&Value::Bool(false)));
}

/// An assignment reaches layers that read another copy of its definition: here the instance sets
/// the set's own definition while the variant's layer reads the variant's copy.
#[test]
fn assignments_reach_layers_that_read_another_copy_of_their_definition() {
    let (rest, _, _) = to_rest(&field_set(70), "Synthetic", crate::rest::MAX_NODES);
    let instance = by_id(&rest["document"], "9:20");
    assert_eq!(instance["componentProperties"]["Hint#9:70"]["value"], false);
    assert_eq!(by_id(instance, "I9:20;9:11")["visible"], false);
}

#[test]
fn property_values_written_only_as_variables_are_applied() {
    let msg = message(vec![
        node(
            10,
            "SYMBOL",
            "Field",
            Some(2),
            vec![(
                "componentPropDefs",
                Kv::Array(vec![
                    definition(70, "Hint", "BOOL", o(vec![("boolValue", Kv::Bool(true))])),
                    definition(71, "Label", "TEXT", o(vec![("textValue", o(vec![("characters", s("Label"))]))])),
                    definition(72, "Icon", "INSTANCE_SWAP", o(vec![("guidValue", g(40))])),
                ]),
            )],
        ),
        node(11, "TEXT", "Hint text", Some(10), vec![bound("VISIBLE", 70)]),
        node(12, "TEXT", "Label", Some(10), vec![("textData", o(vec![("characters", s("Label"))])), bound("TEXT_DATA", 71)]),
        node(13, "INSTANCE", "Icon", Some(10), vec![("symbolData", o(vec![("symbolID", g(40))])), bound("OVERRIDDEN_SYMBOL_ID", 72)]),
        node(40, "SYMBOL", "Mail", Some(2), vec![]),
        node(41, "SYMBOL", "Card", Some(2), vec![]),
        node(
            20,
            "INSTANCE",
            "Instance",
            Some(2),
            vec![
                ("symbolData", o(vec![("symbolID", g(10))])),
                (
                    "componentPropAssignments",
                    Kv::Array(vec![
                        variable_assignment(70, "BOOLEAN", o(vec![("boolValue", Kv::Bool(false))])),
                        variable_assignment(71, "TEXT_DATA", o(vec![("textDataValue", o(vec![("characters", s("Name on card"))]))])),
                        variable_assignment(72, "SYMBOL_ID", o(vec![("symbolIdValue", o(vec![("guid", g(41))]))])),
                    ]),
                ),
            ],
        ),
    ]);
    let (rest, _, _) = to_rest(&msg, "Synthetic", crate::rest::MAX_NODES);
    let instance = by_id(&rest["document"], "9:20");
    assert_eq!(instance["componentProperties"]["Hint#9:70"]["value"], false);
    assert_eq!(instance["componentProperties"]["Label#9:71"]["value"], "Name on card");
    assert_eq!(instance["componentProperties"]["Icon#9:72"]["value"], "9:41");
    assert_eq!(by_id(instance, "I9:20;9:11")["visible"], false);
    assert_eq!(by_id(instance, "I9:20;9:12")["characters"], "Name on card");
    assert_eq!(by_id(instance, "I9:20;9:13")["componentId"], "9:41");

    let (doc, _) = crate::rest::import_fig(&rest, &crate::rest::no_images).unwrap();
    let props = instance_props(&doc);
    assert_eq!(props.get("Hint"), Some(&Value::Bool(false)));
    assert_eq!(props.get("Label"), Some(&Value::String("Name on card".into())));
}

/// #2022: a set keeps each named text definition under its own name (Figma writes one per variant,
/// plus leftovers of deleted variants), and each variant's text reads its own copy.
#[test]
fn a_set_keeps_each_named_text_definition_and_layers_read_their_own() {
    let text = |chars: &str| o(vec![("textValue", o(vec![("characters", s(chars))]))]);
    let names = ["Type=Flag /  State=Default label", "Type=Flag /  State=Selected label", "Type=Issue /  State=Default label"];
    let set_defs: Vec<Kv<'static>> =
        names.iter().zip([70, 71, 72]).zip(["One", "Two", "Gone"]).map(|((n, id), c)| definition(id, n, "TEXT", text(c))).collect();
    let copies = |first: u32| Kv::Array((0..3).map(|k| o(vec![("id", g(first + k)), ("parentPropDefId", g(70 + k))])).collect());
    let msg = message(vec![
        node(9, "FRAME", "Chip", Some(2), vec![("isStateGroup", Kv::Bool(true)), ("componentPropDefs", Kv::Array(set_defs))]),
        node(10, "SYMBOL", "Type=Flag, State=Default", Some(9), vec![("componentPropDefs", copies(80))]),
        node(11, "TEXT", "Label", Some(10), vec![bound("TEXT_DATA", 80)]),
        node(20, "SYMBOL", "Type=Flag, State=Selected", Some(9), vec![("componentPropDefs", copies(90))]),
        node(21, "TEXT", "Label", Some(20), vec![bound("TEXT_DATA", 91)]),
    ]);
    let (rest, _, _) = to_rest(&msg, "Synthetic", crate::rest::MAX_NODES);
    let defs = &by_id(&rest["document"], "9:9")["componentPropertyDefinitions"];
    for (k, n) in names.iter().enumerate() {
        assert_eq!(defs[format!("{n}#9:{}", 70 + k)]["type"], "TEXT", "{n}");
    }
    assert_eq!(defs.as_object().map(|d| d.len()), Some(3), "{defs}");
    assert_eq!(by_id(&rest["document"], "9:11")["componentPropertyReferences"]["characters"], format!("{}#9:70", names[0]));
    assert_eq!(by_id(&rest["document"], "9:21")["componentPropertyReferences"]["characters"], format!("{}#9:71", names[1]));

    let (doc, _) = crate::rest::import_fig(&rest, &crate::rest::no_images).unwrap();
    let refs: Vec<Option<String>> = doc
        .ids()
        .filter_map(|id| doc.node(id))
        .filter(|n| n.name == "Label" && n.source.is_none())
        .map(|n| n.prop_refs.get("characters").cloned())
        .collect();
    assert_eq!(refs.len(), 2, "{refs:?}");
    assert!(refs.contains(&Some(names[0].to_string())) && refs.contains(&Some(names[1].to_string())), "{refs:?}");
    for set in doc.ids().filter_map(|id| doc.node(id)).filter(|n| matches!(n.kind, NodeKind::Component { .. })) {
        let NodeKind::Component { props, .. } = &set.kind else { continue };
        assert!(names.iter().all(|n| props.contains_key(*n)), "{} holds {:?}", set.name, props.keys().collect::<Vec<_>>());
    }
}

/// Rich text `characters` styled `ids`, whose override table entries say where their characters
/// sit (`Some`) or only change their size (`None`).
fn rich(characters: &str, ids: &[u64], table: &[(u64, Option<&'static str>)]) -> Kv<'static> {
    let entries = table
        .iter()
        .map(|(id, p)| {
            let mut fields = vec![("styleID", Kv::Uint(*id))];
            fields.push(p.map_or(("fontSize", Kv::Float(20.0)), |p| ("fontVariantPosition", Kv::Enum(p))));
            o(fields)
        })
        .collect();
    o(vec![
        ("characters", s(characters)),
        ("characterStyleIDs", Kv::Array(ids.iter().map(|i| Kv::Uint(*i)).collect())),
        ("styleOverrideTable", Kv::Array(entries)),
    ])
}

/// #2338: a text property's value replaces the text with its own override table, whose style ids
/// say nothing about the main's: a value raising nothing doesn't take the main's superscript, and
/// one lowering its own characters keeps that.
#[test]
fn a_text_property_value_brings_its_own_superscript_and_subscript() {
    use figcraft_doc::TextPosition::{None as Line, Subscript as Sub, Superscript as Sup};
    let assign = |id: u32, name: &str, value: Kv<'static>| {
        node(
            id,
            "INSTANCE",
            name,
            Some(2),
            vec![
                ("symbolData", o(vec![("symbolID", g(10))])),
                ("componentPropAssignments", Kv::Array(vec![o(vec![("defID", g(71)), ("value", o(vec![("textValue", value)]))])])),
            ],
        )
    };
    let msg = message(vec![
        node(
            10,
            "SYMBOL",
            "Note",
            Some(2),
            vec![(
                "componentPropDefs",
                Kv::Array(vec![definition(71, "Mark", "TEXT", o(vec![("textValue", rich("a1", &[0, 1], &[(1, Some("SUPER"))]))]))]),
            )],
        ),
        node(12, "TEXT", "Mark", Some(10), vec![("textData", rich("a1", &[0, 1], &[(1, Some("SUPER"))])), bound("TEXT_DATA", 71)]),
        assign(20, "Lowered", rich("bc", &[0, 1], &[(1, Some("SUB"))])),
        assign(30, "Larger", rich("de", &[0, 1], &[(1, None)])),
        // The same text and style ids, its "2" raised in one instance and lowered in the other.
        assign(40, "Raised H2O", rich("H2O", &[0, 1, 0], &[(1, Some("SUPER"))])),
        assign(50, "Lowered H2O", rich("H2O", &[0, 1, 0], &[(1, Some("SUB"))])),
    ]);
    let (rest, _, _) = to_rest(&msg, "Synthetic", crate::rest::MAX_NODES);
    assert_eq!(by_id(&rest["document"], "I9:20;9:12")["characters"], "bc");
    let (doc, _) = crate::rest::import_fig(&rest, &crate::rest::no_images).unwrap();
    let positions = |parent: &str| {
        let parent = doc.ids().filter_map(|id| doc.node(id)).find(|n| n.name == parent).unwrap();
        let td = doc.node(parent.children[0]).and_then(|n| n.kind.text()).unwrap();
        (0..td.char_count()).map(|i| td.position_of(td.style_at(i))).collect::<Vec<_>>()
    };
    assert_eq!(positions("Note"), [Line, Sup]);
    assert_eq!(positions("Lowered"), [Line, Sub], "the value's own subscript");
    assert_eq!(positions("Larger"), [Line, Line], "style 1 of the value is its own");
    assert_eq!(positions("Raised H2O"), [Line, Sup, Line], "each instance's own value");
    assert_eq!(positions("Lowered H2O"), [Line, Sub, Line], "each instance's own value");
}

/// #2338: a nested instance's text property set by the outer instance's override row wins over
/// the value the nested instance assigns itself, as the mapper writes the text.
#[test]
fn an_outer_instance_sets_a_nested_text_property_with_its_own_positions() {
    use figcraft_doc::TextPosition::{None as Line, Subscript as Sub, Superscript as Sup};
    let assignment = |value: Kv<'static>| Kv::Array(vec![o(vec![("defID", g(71)), ("value", o(vec![("textValue", value)]))])]);
    let msg = message(vec![
        node(
            10,
            "SYMBOL",
            "Note",
            Some(2),
            vec![("componentPropDefs", Kv::Array(vec![definition(71, "Mark", "TEXT", o(vec![("textValue", rich("a1", &[0, 1], &[]))]))]))],
        ),
        node(12, "TEXT", "Mark", Some(10), vec![("textData", rich("a1", &[0, 1], &[])), bound("TEXT_DATA", 71)]),
        node(30, "SYMBOL", "Card", Some(2), vec![]),
        node(
            31,
            "INSTANCE",
            "Inner",
            Some(30),
            vec![
                ("symbolData", o(vec![("symbolID", g(10))])),
                ("componentPropAssignments", assignment(rich("H2O", &[0, 1, 0], &[(1, Some("SUPER"))]))),
            ],
        ),
        node(
            40,
            "INSTANCE",
            "Outer",
            Some(2),
            vec![(
                "symbolData",
                o(vec![
                    ("symbolID", g(30)),
                    (
                        "symbolOverrides",
                        Kv::Array(vec![o(vec![
                            ("guidPath", o(vec![("guids", Kv::Array(vec![g(31)]))])),
                            ("componentPropAssignments", assignment(rich("H2O", &[0, 1, 0], &[(1, Some("SUB"))]))),
                        ])]),
                    ),
                ]),
            )],
        ),
    ]);
    let (rest, _, _) = to_rest(&msg, "Synthetic", crate::rest::MAX_NODES);
    let (doc, _) = crate::rest::import_fig(&rest, &crate::rest::no_images).unwrap();
    // The text two levels below the layer named `top` (its first child's first child).
    let positions = |top: &str| {
        let top = doc.ids().filter_map(|i| doc.node(i)).find(|n| n.name == top).unwrap();
        let child = doc.node(top.children[0]).unwrap();
        let td = doc.node(child.children[0]).and_then(|n| n.kind.text()).unwrap();
        (0..td.char_count()).map(|i| td.position_of(td.style_at(i))).collect::<Vec<_>>()
    };
    let inner = by_id(&rest["document"], "I9:31;9:12");
    let outer = by_id(&rest["document"], "I9:40;9:31;9:12");
    assert_eq!((inner["characters"].as_str(), outer["characters"].as_str()), (Some("H2O"), Some("H2O")), "{inner} {outer}");
    assert_eq!(positions("Card"), [Line, Sup, Line], "the nested instance's own value");
    assert_eq!(positions("Outer"), [Line, Sub, Line], "the outer instance's override wins");
}

/// The positions of the text in the first child of the layer named `parent`.
fn child_positions(doc: &figcraft_doc::Document, parent: &str) -> Vec<figcraft_doc::TextPosition> {
    let parent = doc.ids().filter_map(|id| doc.node(id)).find(|n| n.name == parent).unwrap();
    let td = doc.node(parent.children[0]).and_then(|n| n.kind.text()).unwrap();
    (0..td.char_count()).map(|i| td.position_of(td.style_at(i))).collect()
}

/// An instance assigning `value` to definition 71 or 72 of main 9:10, with override `rows`.
fn text_instance(id: u32, name: &str, def: u32, value: Kv<'static>, rows: Vec<Kv<'static>>) -> Kv<'static> {
    node(
        id,
        "INSTANCE",
        name,
        Some(2),
        vec![
            ("symbolData", o(vec![("symbolID", g(10)), ("symbolOverrides", Kv::Array(rows))])),
            ("componentPropAssignments", Kv::Array(vec![o(vec![("defID", g(def)), ("value", o(vec![("textValue", value)]))])])),
        ],
    )
}

/// A main 9:10 with text definitions "Mark" (9:71) and "Alt" (9:72) and a text 9:12 holding
/// `text` that reads "Mark", bound both ways FigCraft's export writes: the consumption map and
/// `componentPropRefs`.
fn two_text_props(text: Kv<'static>, instances: Vec<Kv<'static>>) -> Kv<'static> {
    let refs = Kv::Array(vec![o(vec![("defID", g(71)), ("componentPropNodeField", Kv::Enum("TEXT_DATA"))])]);
    let mut nodes = vec![
        node(
            10,
            "SYMBOL",
            "Note",
            Some(2),
            vec![(
                "componentPropDefs",
                Kv::Array(vec![
                    definition(71, "Mark", "TEXT", o(vec![("textValue", rich("a1", &[0, 1], &[]))])),
                    definition(72, "Alt", "TEXT", o(vec![("textValue", rich("x", &[], &[]))])),
                ]),
            )],
        ),
        node(12, "TEXT", "Mark", Some(10), vec![("textData", text), bound("TEXT_DATA", 71), ("componentPropRefs", refs)]),
    ];
    nodes.extend(instances);
    message(nodes)
}

/// #2338: an instance's override row binds the text to another property; the text and its
/// positions come from that property's value, not the one the main's layer reads.
#[test]
fn an_override_binding_the_text_to_another_property_brings_that_propertys_positions() {
    use figcraft_doc::TextPosition::{None as Line, Subscript as Sub};
    let rebind = o(vec![("guidPath", o(vec![("guids", Kv::Array(vec![g(12)]))])), bound("TEXT_DATA", 72)]);
    let msg =
        two_text_props(rich("a1", &[0, 1], &[]), vec![text_instance(20, "Rebound", 72, rich("H2O", &[0, 1, 0], &[(1, Some("SUB"))]), vec![rebind])]);
    let (rest, _, _) = to_rest(&msg, "Synthetic", crate::rest::MAX_NODES);
    assert_eq!(by_id(&rest["document"], "I9:20;9:12")["characters"], "H2O", "the mapper reads the property the override binds");
    let (doc, _) = crate::rest::import_fig(&rest, &crate::rest::no_images).unwrap();
    assert_eq!(child_positions(&doc, "Rebound"), [Line, Sub, Line]);
}

/// #2338: a property value reading the same as the layer's own text leaves the layer's styling
/// (the mapper keeps its table), even when the value's table places the characters otherwise.
#[test]
fn a_property_value_with_the_layers_own_characters_keeps_the_layers_positions() {
    use figcraft_doc::TextPosition::{None as Line, Superscript as Sup};
    let own = rich("H2O", &[0, 1, 0], &[(1, Some("SUPER"))]);
    let msg = two_text_props(own, vec![text_instance(20, "Same text", 71, rich("H2O", &[0, 1, 0], &[(1, Some("SUB"))]), vec![])]);
    let (rest, _, _) = to_rest(&msg, "Synthetic", crate::rest::MAX_NODES);
    let (doc, _) = crate::rest::import_fig(&rest, &crate::rest::no_images).unwrap();
    assert_eq!(child_positions(&doc, "Note"), [Line, Sup, Line]);
    assert_eq!(child_positions(&doc, "Same text"), [Line, Sup, Line], "the layer's own table stays");
}

/// #2338: an override row whose map binds nothing unbinds the text, so the mapper keeps the
/// layer's own text, and its positions stay, whatever the instance assigns the property.
#[test]
fn an_override_removing_the_text_binding_keeps_the_layers_positions() {
    use figcraft_doc::TextPosition::{None as Line, Superscript as Sup};
    let unbind =
        o(vec![("guidPath", o(vec![("guids", Kv::Array(vec![g(12)]))])), ("parameterConsumptionMap", o(vec![("entries", Kv::Array(vec![]))]))]);
    let own = rich("H2O", &[0, 1, 0], &[(1, Some("SUPER"))]);
    let msg = two_text_props(own, vec![text_instance(20, "Unbound", 71, rich("xyz", &[0, 1], &[]), vec![unbind])]);
    let (rest, _, _) = to_rest(&msg, "Synthetic", crate::rest::MAX_NODES);
    assert_eq!(by_id(&rest["document"], "I9:20;9:12")["characters"], "H2O", "the mapper keeps the layer's text");
    let (doc, _) = crate::rest::import_fig(&rest, &crate::rest::no_images).unwrap();
    assert_eq!(child_positions(&doc, "Unbound"), [Line, Sup, Line]);
}

/// #2338: an outer instance's override row that clears a nested instance's assignments leaves
/// the nested copy with the main's own text, and its positions, not the nested instance's value.
/// The nested copy of outer instance 9:40 whose override `rows` target nested instance 9:31,
/// which assigns "xyz" to the text the main's "H2O" (its "2" raised) reads.
fn cleared_by(rows: Vec<Kv<'static>>) {
    use figcraft_doc::TextPosition::{None as Line, Superscript as Sup};
    let own = rich("H2O", &[0, 1, 0], &[(1, Some("SUPER"))]);
    let nested = vec![
        node(30, "SYMBOL", "Card", Some(2), vec![]),
        node(
            31,
            "INSTANCE",
            "Inner",
            Some(30),
            vec![
                ("symbolData", o(vec![("symbolID", g(10))])),
                (
                    "componentPropAssignments",
                    Kv::Array(vec![o(vec![("defID", g(71)), ("value", o(vec![("textValue", rich("xyz", &[0, 1], &[]))]))])]),
                ),
            ],
        ),
        node(40, "INSTANCE", "Outer", Some(2), vec![("symbolData", o(vec![("symbolID", g(30)), ("symbolOverrides", Kv::Array(rows))]))]),
    ];
    let msg = two_text_props(own, nested);
    let (rest, _, _) = to_rest(&msg, "Synthetic", crate::rest::MAX_NODES);
    assert_eq!(by_id(&rest["document"], "I9:31;9:12")["characters"], "xyz", "the nested instance's own value");
    assert_eq!(by_id(&rest["document"], "I9:40;9:31;9:12")["characters"], "H2O", "the mapper drops the cleared assignment");
    let (doc, _) = crate::rest::import_fig(&rest, &crate::rest::no_images).unwrap();
    let outer = doc.ids().filter_map(|id| doc.node(id)).find(|n| n.name == "Outer").unwrap();
    let inner = doc.node(outer.children[0]).unwrap();
    let td = doc.node(inner.children[0]).and_then(|n| n.kind.text()).unwrap();
    let positions: Vec<_> = (0..td.char_count()).map(|i| td.position_of(td.style_at(i))).collect();
    assert_eq!(positions, [Line, Sup, Line]);
}

/// A row for nested instance 9:31 with the assignment list `list`.
fn assignments_row(list: Vec<Kv<'static>>) -> Kv<'static> {
    o(vec![("guidPath", o(vec![("guids", Kv::Array(vec![g(31)]))])), ("componentPropAssignments", Kv::Array(list))])
}

#[test]
fn an_outer_instance_clearing_nested_assignments_keeps_the_texts_positions() {
    cleared_by(vec![assignments_row(vec![])]);
}

/// A later row for the same copy replaces an earlier one, so its empty list clears the value.
#[test]
fn a_later_override_row_clearing_assignments_replaces_an_earlier_one() {
    let earlier = o(vec![("defID", g(71)), ("value", o(vec![("textValue", rich("CO2", &[0, 0, 1], &[(1, Some("SUB"))]))]))]);
    cleared_by(vec![assignments_row(vec![earlier]), assignments_row(vec![])]);
}
