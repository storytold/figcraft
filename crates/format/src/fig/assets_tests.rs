//! Variables, shared styles and instance sizes in exported `.fig` files: collections with their
//! modes, variables with a value per mode, the bindings on layers, paints, gradient stops, effects
//! and layout grids, the modes frames and pages set, style definitions and the links to them, and
//! instances that keep their own size (resized, filling an auto layout, scaled) with their layers
//! laid out for it. Everything written reads back; what the format can't say is written as its
//! value with a warning; damaged files never panic.

use figcraft_doc::{Collection, ColorOperand, Mode, Style, StyleKind, Variable, VariableType, VariableValue};
use serde_json::json;

use super::*;

fn solid(r: f32, g: f32, b: f32) -> Paint {
    Paint::solid(Color::new(r, g, b, 1.0))
}

fn var(id: &str, name: &str, collection: &str, kind: VariableType, values: &[(&str, VariableValue)]) -> Variable {
    Variable {
        id: id.into(),
        name: name.into(),
        collection: collection.into(),
        kind,
        values: values.iter().map(|(m, v)| (m.to_string(), v.clone())).collect(),
        description: String::new(),
        scopes: None,
        hidden_from_publishing: false,
        extends: None,
        overrides: Default::default(),
        code_syntax: Default::default(),
    }
}

fn add(doc: &mut Document, parent: NodeId, kind: NodeKind, name: &str, at: (f64, f64), size: (f64, f64), edit: &dyn Fn(&mut Node)) -> NodeId {
    let id = doc.create(parent, kind, name, at.0, at.1, size.0, size.1).unwrap();
    let n = doc.node_mut(id).unwrap();
    n.fills = vec![solid(1.0, 1.0, 1.0)];
    n.strokes.clear();
    edit(n);
    id
}

/// Two collections (one with two modes), variables of every type (one an alias, some with scopes
/// and a description), and layers bound to them in every way the format has a field for.
fn themed() -> Document {
    use VariableValue::{Alias, Boolean, Number};
    let mut doc = Document::new("Themed");
    let page = doc.first_page().unwrap();
    let mode = |id: &str, name: &str| Mode { id: id.into(), name: name.into() };
    doc.variables.collections = vec![
        Collection { id: "c-theme".into(), name: "Theme".into(), modes: vec![mode("m-light", "Light"), mode("m-dark", "Dark")], extends: None },
        Collection { id: "c-space".into(), name: "Spacing".into(), modes: vec![mode("m-only", "Default")], extends: None },
    ];
    let color = |r: f32, g: f32, b: f32| VariableValue::Color(Color::new(r, g, b, 1.0));
    let mut bg = var("v-bg", "color/bg", "c-theme", VariableType::Color, &[("m-light", color(1.0, 1.0, 1.0)), ("m-dark", color(0.0, 0.125, 0.25))]);
    bg.description = "Behind everything".into();
    bg.scopes = Some(vec!["FRAME_FILL".into(), "SHAPE_FILL".into()]);
    let mut fg = var("v-fg", "color/fg", "c-theme", VariableType::Color, &[("m-light", color(0.0, 0.0, 0.0)), ("m-dark", color(0.75, 0.75, 0.75))]);
    fg.scopes = Some(vec!["TEXT_FILL".into(), "STROKE_COLOR".into(), "EFFECT_COLOR".into()]);
    let mut shown = var("v-shown", "shown", "c-theme", VariableType::Boolean, &[("m-light", Boolean(true)), ("m-dark", Boolean(false))]);
    shown.scopes = Some(Vec::new());
    doc.variables.variables = vec![
        // Out of collection order on purpose: the order of variables is the document's.
        var("v-gap", "space/gap", "c-space", VariableType::Number, &[("m-only", Number(8.0))]),
        bg,
        fg,
        var("v-accent", "color/accent", "c-theme", VariableType::Color, &[("m-light", Alias("v-fg".into())), ("m-dark", color(1.0, 0.5, 0.0))]),
        var("v-radius", "radius", "c-space", VariableType::Number, &[("m-only", Number(12.5))]),
        var(
            "v-title",
            "title",
            "c-theme",
            VariableType::String,
            &[("m-light", VariableValue::String("Hello".into())), ("m-dark", VariableValue::String("Grüße 😀".into()))],
        ),
        shown,
    ];
    doc.node_mut(page).unwrap().var_modes.insert("c-space".into(), "m-only".into());
    let bind = |n: &mut Node, pairs: &[(&str, &str)]| n.bound.extend(pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())));
    let frame = add(&mut doc, page, NodeKind::Frame, "Card", (0.0, 0.0), (300.0, 200.0), &|n| {
        n.layout = Some(AutoLayout::default());
        n.strokes = vec![solid(0.0, 0.0, 0.0)];
        n.stroke.sides = Some([2.0, 1.0, 1.0, 1.0]);
        n.grids = vec![LayoutGrid { kind: GridKind::Columns, ..LayoutGrid::default() }];
        n.var_modes.insert("c-theme".into(), "m-dark".into());
        bind(
            n,
            &[
                ("fill", "v-bg"),
                ("stroke", "v-fg"),
                ("gap", "v-gap"),
                ("crossGap", "v-gap"),
                ("paddingHorizontal", "v-gap"),
                ("paddingTop", "v-radius"),
                ("cornerRadius", "v-radius"),
                ("width", "v-gap"),
                ("minHeight", "v-gap"),
                ("opacity", "v-gap"),
                ("strokeTopWeight", "v-gap"),
                ("layoutGrids/0/gutter", "v-gap"),
                ("layoutGrids/0/count", "v-radius"),
            ],
        );
    });
    add(&mut doc, frame, NodeKind::Rectangle, "Swatch", (10.0, 10.0), (80.0, 60.0), &|n| {
        let mut g = Gradient::default_for(GradientKind::Linear, Color::BLACK);
        g.stops = vec![ColorStop { position: 0.0, color: Color::BLACK }, ColorStop { position: 1.0, color: Color::WHITE }];
        n.fills = vec![
            solid(0.5, 0.5, 0.5),
            Paint { kind: PaintKind::Gradient(g), opacity: 1.0, visible: true, blend: BlendMode::Normal, color_alpha: 1.0, show_in_export: true },
        ];
        n.strokes = vec![solid(0.0, 0.0, 0.0), solid(1.0, 0.0, 0.0)];
        n.effects = vec![Effect {
            kind: EffectKind::DropShadow(Shadow {
                color: Color::new(0.0, 0.0, 0.0, 0.25),
                offset: (0.0, 4.0),
                radius: 8.0,
                spread: 0.0,
                blend: BlendMode::Normal,
                show_behind: false,
            }),
            visible: true,
        }];
        bind(
            n,
            &[
                ("fills/0/color", "v-accent"),
                ("fills/1/stops/1/color", "v-bg"),
                ("strokes/1/color", "v-fg"),
                ("effects/0/color", "v-fg"),
                ("effects/0/radius", "v-gap"),
                ("effects/0/spread", "v-gap"),
                ("effects/0/offsetX", "v-gap"),
                ("effects/0/offsetY", "v-radius"),
                ("visible", "v-shown"),
                ("topLeftRadius", "v-radius"),
            ],
        );
    });
    add(&mut doc, frame, NodeKind::Text(TextData::new("Hello").into()), "Title", (10.0, 80.0), (60.0, 20.0), &|n| {
        n.fills = vec![solid(0.0, 0.0, 0.0)];
        bind(
            n,
            &[
                ("fill", "v-fg"),
                ("characters", "v-title"),
                ("fontSize", "v-radius"),
                ("lineHeight", "v-radius"),
                ("letterSpacing", "v-gap"),
                ("paragraphSpacing", "v-gap"),
                ("paragraphIndent", "v-gap"),
                ("fontFamily", "v-title"),
                ("fontStyle", "v-title"),
            ],
        );
    });
    doc
}

/// Ids of collections, modes, variables and styles replaced by names (a round trip gives them new
/// ids), wherever they are used.
fn by_name(doc: &mut Document) {
    let mut ids: BTreeMap<String, String> = BTreeMap::new();
    for c in &doc.variables.collections {
        ids.insert(c.id.clone(), format!("collection {}", c.name));
        for m in &c.modes {
            ids.insert(m.id.clone(), format!("mode {}/{}", c.name, m.name));
        }
    }
    ids.extend(doc.variables.variables.iter().map(|v| (v.id.clone(), format!("variable {}", v.name))));
    ids.extend(doc.styles.iter().map(|s| (s.id.clone(), format!("style {}", s.name))));
    let name = |id: &String| ids.get(id).cloned().unwrap_or_else(|| format!("unknown {id}"));
    for c in &mut doc.variables.collections {
        c.id = name(&c.id);
        for m in &mut c.modes {
            m.id = name(&m.id);
        }
    }
    for v in &mut doc.variables.variables {
        (v.id, v.collection) = (name(&v.id), name(&v.collection));
        v.values = std::mem::take(&mut v.values)
            .into_iter()
            .map(|(m, val)| {
                let val = match val {
                    VariableValue::Alias(a) => VariableValue::Alias(name(&a)),
                    other => other,
                };
                (name(&m), val)
            })
            .collect();
    }
    for s in &mut doc.styles {
        s.id = name(&s.id);
    }
    let nodes: Vec<NodeId> = doc.ids().collect();
    for id in nodes {
        let Some(n) = doc.node_mut(id) else { continue };
        for v in n.bound.values_mut() {
            *v = name(v);
        }
        n.var_modes = std::mem::take(&mut n.var_modes).into_iter().map(|(c, m)| (name(&c), name(&m))).collect();
        for r in [&mut n.styles.fill, &mut n.styles.stroke, &mut n.styles.effect, &mut n.styles.grid, &mut n.styles.text] {
            *r = r.as_ref().map(name);
        }
    }
}

/// Export `doc`, import the file and compare everything: layers with their bindings, modes and
/// style links, variables and styles. Returns the export's warnings.
fn same_after_round_trip(doc: &Document, what: &str) -> Vec<String> {
    let (bytes, warnings) = export(doc, None).unwrap();
    let (mut back, notes) = import(&bytes, "x").unwrap_or_else(|e| panic!("{what}: {e}"));
    assert!(notes.is_empty(), "{what}: the import warned: {notes:?}");
    let mut doc = doc.clone();
    by_name(&mut doc);
    by_name(&mut back);
    assert_same(&doc, &back, what);
    let assets = |d: &Document| {
        let mut styles = d.styles.clone();
        for s in &mut styles {
            // Held the way a layer's paints and text are.
            let mut n = Node::new(NodeId(0), NodeKind::Text(TextData::new("").into()), "", 0.0, 0.0);
            match &mut s.kind {
                StyleKind::Paint { paints } => {
                    n.fills = std::mem::take(paints);
                    normalize(&mut n, &|i| i);
                    *paints = n.fills;
                }
                StyleKind::Text { style, .. } => {
                    if let NodeKind::Text(td) = &mut n.kind {
                        td.style = style.clone();
                    }
                    n.fills.clear();
                    normalize(&mut n, &|i| i);
                    if let NodeKind::Text(td) = &n.kind {
                        *style = td.style.clone();
                    }
                }
                _ => {}
            }
        }
        json!({"variables": d.variables, "styles": styles})
    };
    if let Err(e) = close(&assets(&doc), &assets(&back), "assets") {
        panic!("{what}: {e}\nwritten:   {}\nread back: {}", assets(&doc), assets(&back));
    }
    warnings
}

/// The node changes of the written file as JSON.
fn written(doc: &Document) -> Vec<Value> {
    let (bytes, _) = export(doc, None).unwrap();
    let (schema, message) = decode_canvas(&Archive::open(&bytes).unwrap().canvas).unwrap();
    let msg = schema.decode_message(schema.find("Message").unwrap(), &message).unwrap();
    msg.get("nodeChanges").unwrap().list().iter().map(debug_json).collect()
}

fn named<'v>(nodes: &'v [Value], name: &str) -> &'v Value {
    nodes.iter().find(|n| n["name"] == name).unwrap_or_else(|| panic!("no {name} was written"))
}

#[test]
fn variables_modes_and_bindings_round_trip() {
    let doc = themed();
    let warnings = same_after_round_trip(&doc, "themed");
    assert!(warnings.is_empty(), "{warnings:?}");
    // Read back in the document's order, the default mode first.
    let (back, _) = import(&export(&doc, None).unwrap().0, "x").unwrap();
    let names = |d: &Document| d.variables.variables.iter().map(|v| v.name.clone()).collect::<Vec<_>>();
    assert_eq!(names(&back), names(&doc));
    assert_eq!(back.variables.collections.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Theme", "Spacing"]);
    assert_eq!(back.variables.collections[0].modes.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["Light", "Dark"]);
}

#[test]
fn variables_are_written_as_nodes_on_a_hidden_page() {
    let nodes = written(&themed());
    assert_hidden_theme(&nodes);
    assert_variable_values(&nodes);
    assert_variable_bindings(&nodes);
}

fn assert_hidden_theme(nodes: &[Value]) {
    let hidden = named(nodes, "Internal Only Canvas");
    assert_eq!((hidden["type"].as_str(), hidden["internalOnly"].as_bool(), hidden["visible"].as_bool()), (Some("CANVAS"), Some(true), Some(false)));
    let set = named(nodes, "Theme");
    assert_eq!(set["type"], "VARIABLE_SET");
    assert_eq!(set["parentIndex"]["guid"], hidden["guid"]);
    let modes = set["variableSetModes"].as_array().unwrap();
    assert_eq!(modes.iter().map(|m| m["name"].as_str().unwrap()).collect::<Vec<_>>(), ["Light", "Dark"]);
}

fn assert_variable_values(nodes: &[Value]) {
    let set = named(nodes, "Theme");
    let modes = set["variableSetModes"].as_array().unwrap();
    let bg = named(nodes, "color/bg");
    assert_eq!((bg["type"].as_str(), bg["variableResolvedType"].as_str()), (Some("VARIABLE"), Some("COLOR")));
    assert_eq!(bg["variableSetID"]["guid"], set["guid"]);
    assert_eq!(bg["description"], "Behind everything");
    assert_eq!(bg["variableScopes"], json!(["FRAME_FILL", "SHAPE_FILL"]));
    assert_eq!(named(nodes, "color/fg")["variableScopes"], json!(["TEXT_FILL", "STROKE", "EFFECT_COLOR"]));
    let values = bg["variableDataValues"]["entries"].as_array().unwrap();
    assert_eq!(values.len(), 2);
    assert_eq!(values[1]["modeID"], modes[1]["id"]);
    assert_eq!(
        (values[1]["variableData"]["dataType"].as_str(), values[1]["variableData"]["value"]["colorValue"]["b"].as_f64()),
        (Some("COLOR"), Some(0.25))
    );
    // An alias names the variable's node; every value says the type it resolves to.
    let accent = &named(nodes, "color/accent")["variableDataValues"]["entries"];
    assert_eq!(accent[0]["variableData"]["dataType"], "ALIAS");
    assert_eq!(accent[0]["variableData"]["resolvedDataType"], "COLOR");
    assert_eq!(accent[0]["variableData"]["value"]["alias"]["guid"], named(nodes, "color/fg")["guid"]);
    assert_eq!(named(nodes, "title")["variableDataValues"]["entries"][1]["variableData"]["value"]["textValue"], "Grüße 😀");
    assert_eq!(named(nodes, "shown")["variableDataValues"]["entries"][1]["variableData"]["value"]["boolValue"], false);
    assert_eq!(named(nodes, "space/gap")["variableDataValues"]["entries"][0]["variableData"]["value"]["floatValue"], 8.0);
}

fn assert_variable_bindings(nodes: &[Value]) {
    let bg = named(nodes, "color/bg");
    let set = named(nodes, "Theme");
    let modes = set["variableSetModes"].as_array().unwrap();
    // Bindings: on the paint, the gradient stop, the effect and the grid, and in the layer's map.
    let card = named(nodes, "Card");
    assert_eq!(card["fillPaints"][0]["colorVar"]["value"]["alias"]["guid"], bg["guid"]);
    assert_eq!(card["variableModeBySetMap"]["entries"][0]["variableSetID"]["guid"], set["guid"]);
    assert_eq!(card["variableModeBySetMap"]["entries"][0]["variableModeID"], modes[1]["id"]);
    assert_eq!(card["layoutGrids"][0]["gutterSizeVar"]["value"]["alias"]["guid"], named(nodes, "space/gap")["guid"]);
    let fields: Vec<&str> =
        card["variableConsumptionMap"]["entries"].as_array().unwrap().iter().map(|e| e["variableField"].as_str().unwrap()).collect();
    for f in
        ["STACK_SPACING", "STACK_PADDING_LEFT", "STACK_PADDING_RIGHT", "RECTANGLE_TOP_LEFT_CORNER_RADIUS", "WIDTH", "OPACITY", "BORDER_TOP_WEIGHT"]
    {
        assert!(fields.contains(&f), "{f} in {fields:?}");
    }
    let swatch = named(nodes, "Swatch");
    assert!(swatch["fillPaints"][1]["stopsVar"][0].get("colorVar").is_none());
    assert_eq!(swatch["fillPaints"][1]["stopsVar"][1]["colorVar"]["value"]["alias"]["guid"], bg["guid"]);
    assert_eq!(swatch["fillPaints"][1]["stopsVar"].as_array().unwrap().len(), 2);
    assert!(swatch["strokePaints"][0].get("colorVar").is_none() && swatch["strokePaints"][1].get("colorVar").is_some());
    for key in ["colorVar", "radiusVar", "spreadVar", "xVar", "yVar"] {
        assert_eq!(swatch["effects"][0][key]["dataType"], "ALIAS", "{key}");
    }
    // The page sets a mode too.
    assert_eq!(named(nodes, "Page 1")["variableModeBySetMap"]["entries"][0]["variableSetID"]["guid"], named(nodes, "Spacing")["guid"]);
}

#[test]
fn bindings_the_format_cant_say_keep_their_value_with_a_warning() {
    let mut doc = themed();
    let card = doc.nodes().find(|n| n.name == "Card").unwrap().id;
    let n = doc.node_mut(card).unwrap();
    n.bound.insert("componentProperties/Label".into(), "v-title".into());
    n.bound.insert("effects/x/radius".into(), "v-gap".into());
    n.bound.insert("fills/0/stops/zero/color".into(), "v-bg".into());
    n.bound.insert("height".into(), "v-gone".into());
    n.var_modes.insert("c-gone".into(), "m-light".into());
    n.styles.fill = Some("s-gone".into());
    doc.variables.variables[0].scopes = Some(vec!["GAP".into(), "FONT_WEIGHT".into()]);
    doc.variables.variables.push(var("v-lost", "lost", "c-gone", VariableType::Number, &[("m", VariableValue::Number(1.0))]));
    doc.variables.variables.push(var(
        "v-dangling",
        "dangling",
        "c-space",
        VariableType::Number,
        &[("m-only", VariableValue::Alias("v-gone".into()))],
    ));
    let (bytes, warnings) = export(&doc, None).unwrap();
    for part in [
        "properties the format has no field for",
        "variables that aren't in the document were written as their values",
        "modes of collections that aren't in the document",
        "styles that aren't in the document",
        "scopes the format has no name for",
        "whose collection isn't in the document",
        "aliases to variables that aren't in the document",
    ] {
        assert!(warnings.iter().any(|w| w.contains(part)), "{part} in {warnings:?}");
    }
    // The rest still comes across.
    let (back, _) = import(&bytes, "x").unwrap();
    let card = back.nodes().find(|n| n.name == "Card").unwrap();
    assert!(card.bound.contains_key("fill") && !card.bound.contains_key("height"));
    assert!(back.variables.get("lost").is_none());
}

/// A colour calculation has no encoding here: it is written as the colour it shows in each mode,
/// and one that can't resolve is left out with a warning rather than written as something else.
#[test]
fn colour_calculations_are_written_as_the_colour_they_show() {
    let mut doc = themed();
    let fade = |source: &str| VariableValue::ColorAlpha { variable: source.into(), opacity: 0.5 };
    let mix = VariableValue::ColorMix {
        from: ColorOperand::Variable { variable: "v-fg".into() },
        to: ColorOperand::Literal { literal: Color::new(1.0, 0.0, 0.0, 1.0) },
        t: 0.5,
    };
    doc.variables.variables.push(var("v-veil", "color/veil", "c-theme", VariableType::Color, &[("m-light", fade("v-bg")), ("m-dark", mix)]));
    doc.variables.variables.push(var("v-broken", "color/broken", "c-theme", VariableType::Color, &[("m-light", fade("v-gone"))]));
    let (bytes, warnings) = export(&doc, None).unwrap();
    assert!(warnings.iter().any(|w| w == crate::CALCULATIONS_LEFT_OUT), "{warnings:?}");
    let (back, _) = import(&bytes, "x").unwrap();
    assert!(back.variables.get("color/broken").is_none_or(|v| v.values.is_empty()), "left out, not written as something else");
    let theme = back.variables.collections.iter().find(|c| c.name == "Theme").unwrap();
    let veil = back.variables.get("color/veil").unwrap();
    let shown: Vec<String> = theme
        .modes
        .iter()
        .map(|m| match veil.values.get(&m.id) {
            Some(VariableValue::Color(c)) => c.to_css_hex(),
            other => panic!("{}: {other:?}", m.name),
        })
        .collect();
    assert_eq!(shown, ["#FFFFFF80", "#DF6060"]);
}

/// A number calculation has no encoding here: it is written as the number it shows in each mode,
/// and one that can't resolve (divide by zero, missing operand) is left out with a warning.
#[test]
fn number_calculations_are_written_as_the_number_they_show() {
    use figcraft_doc::{NumberCalcOp, NumberOperand};

    let mut doc = themed();
    let v_ctrl = var(
        "v-ctrl",
        "radius/control",
        "c-theme",
        VariableType::Number,
        &[("m-light", VariableValue::Number(8.0)), ("m-dark", VariableValue::Number(12.0))],
    );
    let add = VariableValue::NumberCalc {
        op: NumberCalcOp::Add,
        left: NumberOperand::Variable { variable: "v-ctrl".into() },
        right: NumberOperand::Literal { literal: 4.0 },
    };
    let div0 = VariableValue::NumberCalc {
        op: NumberCalcOp::Div,
        left: NumberOperand::Variable { variable: "v-ctrl".into() },
        right: NumberOperand::Literal { literal: 0.0 },
    };
    doc.variables.variables.push(v_ctrl);
    doc.variables.variables.push(var("v-focus", "radius/focus", "c-theme", VariableType::Number, &[("m-light", add.clone()), ("m-dark", add)]));
    doc.variables.variables.push(var("v-broken-num", "radius/broken", "c-theme", VariableType::Number, &[("m-light", div0)]));
    let (bytes, warnings) = export(&doc, None).unwrap();
    assert!(warnings.iter().any(|w| w == crate::CALCULATIONS_LEFT_OUT), "{warnings:?}");
    assert!(warnings.iter().any(|w| w == crate::NUMBER_CALCULATIONS_FLATTENED), "{warnings:?}");
    let (back, _) = import(&bytes, "x").unwrap();
    assert!(back.variables.get("radius/broken").is_none_or(|v| v.values.is_empty()), "left out, not written as something else");
    let theme = back.variables.collections.iter().find(|c| c.name == "Theme").unwrap();
    let focus = back.variables.get("radius/focus").unwrap();
    let shown: Vec<f64> = theme
        .modes
        .iter()
        .map(|m| match focus.values.get(&m.id) {
            Some(VariableValue::Number(x)) => *x,
            other => panic!("{}: {other:?}", m.name),
        })
        .collect();
    assert_eq!(shown, [12.0, 16.0]);

    // A document with only resolvable number calculations still reports flattening (without the
    // left-out warning).
    doc.variables.variables.retain(|v| v.id != "v-broken-num");
    let (_, clean_warnings) = export(&doc, None).unwrap();
    assert!(clean_warnings.iter().any(|w| w == crate::NUMBER_CALCULATIONS_FLATTENED), "{clean_warnings:?}");
    assert!(clean_warnings.iter().all(|w| w != crate::CALCULATIONS_LEFT_OUT), "{clean_warnings:?}");
}

/// The calculation's own collection sees only the default Light value of base.
fn calculation_aliases() -> Document {
    use VariableValue::{Alias, Number};
    use figcraft_doc::{NumberCalcOp, NumberOperand};

    let mut doc = themed();
    doc.variables.collections.extend([
        Collection {
            id: "c-mid".into(),
            name: "Intermediate".into(),
            modes: vec![Mode { id: "m-mid".into(), name: "Default".into() }],
            extends: None,
        },
        Collection { id: "c-copy".into(), name: "Consumer".into(), modes: vec![Mode { id: "m-copy".into(), name: "Default".into() }], extends: None },
    ]);
    let calc = VariableValue::NumberCalc {
        op: NumberCalcOp::Add,
        left: NumberOperand::Variable { variable: "base".into() },
        right: NumberOperand::Literal { literal: 4.0 },
    };
    let theme = |id, light, dark| var(id, id, "c-theme", VariableType::Number, &[("m-light", light), ("m-dark", dark)]);
    let alias = |id, target: &str| theme(id, Alias(target.into()), Alias(target.into()));
    doc.variables.variables.extend([
        theme("base", Number(10.0), Number(20.0)),
        theme("plain", Number(100.0), Number(200.0)),
        var("calc", "calc", "c-space", VariableType::Number, &[("m-only", calc)]),
        var("mid", "mid", "c-mid", VariableType::Number, &[("m-mid", Alias("calc".into()))]),
        alias("direct", "calc"),
        alias("indirect", "mid"),
        theme("mixed", Alias("plain".into()), Alias("calc".into())),
        var("copy", "copy", "c-copy", VariableType::Number, &[("m-copy", Alias("direct".into()))]),
        var("copy_mixed", "copy_mixed", "c-copy", VariableType::Number, &[("m-copy", Alias("mixed".into()))]),
    ]);
    doc
}

#[test]
fn variable_exports_keep_source_modes_through_included_and_excluded_calculations() {
    let doc = calculation_aliases();
    let vars = &doc.variables;
    let theme = vars.collection("Theme").unwrap();
    let consumer = vars.collection("Consumer").unwrap();
    for (name, other) in [("direct", "Spacing"), ("indirect", "Intermediate")] {
        let collections = [theme, vars.collection(other).unwrap(), consumer];
        let rest = crate::rest::export_variables(vars, &collections);
        assert_eq!(rest["meta"]["variables"][name]["valuesByMode"], json!({"m-light": 14.0, "m-dark": 24.0}), "{name}");
        // Upstream alias to the already-per-mode Theme.direct stays an alias so Dark still sees 24.
        assert_eq!(
            rest["meta"]["variables"]["copy"]["valuesByMode"]["m-copy"],
            json!({"type": "VARIABLE_ALIAS", "id": "direct"}),
            "{name}: copy must remain an alias to Theme.direct"
        );
        // Unrelated plain alias in Light mode of mixed stays an alias while Dark flattens calc.
        assert_eq!(
            rest["meta"]["variables"]["mixed"]["valuesByMode"]["m-light"],
            json!({"type": "VARIABLE_ALIAS", "id": "plain"}),
            "{name}: plain alias in another mode must remain intact"
        );
        assert_eq!(rest["meta"]["variables"]["mixed"]["valuesByMode"]["m-dark"], json!(24.0), "{name}");

        let (tokens, _) = crate::dtcg::export(vars, &collections, doc.color_profile, Some("Dark"), &|_| true);
        let token = &tokens["Theme"][name];
        assert_eq!(token["$value"], 24.0, "{name}");
        assert_eq!(token["$extensions"][crate::dtcg::EXTENSION]["modes"], json!({"Light": 14.0, "Dark": 24.0}), "{name}");
        assert_eq!(tokens["Consumer"]["copy"]["$value"], "{Theme.direct}", "{name}");
        assert_eq!(tokens["Theme"]["mixed"]["$extensions"][crate::dtcg::EXTENSION]["modes"]["Light"], "{Theme.plain}", "{name}");
        assert_eq!(tokens["Theme"]["mixed"]["$extensions"][crate::dtcg::EXTENSION]["modes"]["Dark"], 24.0, "{name}");
    }
}

#[test]
fn variable_aliases_to_flattened_or_omitted_calculations_keep_source_modes_in_fig() {
    let mut doc = calculation_aliases();
    let nodes = written(&doc);
    // The intermediate alias sees the same default as its target, so it can stay a reference.
    let mid = &named(&nodes, "mid")["variableDataValues"]["entries"][0]["variableData"];
    assert_eq!(mid["value"]["alias"]["guid"], named(&nodes, "calc")["guid"]);
    // Upstream alias to Theme.direct stays a reference, so switching Theme to Dark reads 24.
    let copy = &named(&nodes, "copy")["variableDataValues"]["entries"][0]["variableData"];
    assert_eq!(copy["value"]["alias"]["guid"], named(&nodes, "direct")["guid"]);
    // Plain alias in Light mode of mixed stays a reference while Dark flattens the calculation.
    let mixed = &named(&nodes, "mixed")["variableDataValues"]["entries"];
    assert_eq!(mixed[0]["variableData"]["value"]["alias"]["guid"], named(&nodes, "plain")["guid"]);
    assert_eq!(mixed[1]["variableData"]["value"]["floatValue"], 24.0);
    for name in ["direct", "indirect"] {
        let entries = &named(&nodes, name)["variableDataValues"]["entries"];
        assert_eq!(entries[0]["variableData"]["value"]["floatValue"], 14.0, "{name}");
        assert_eq!(entries[1]["variableData"]["value"]["floatValue"], 24.0, "{name}");
    }

    // The calculation now fails in its only mode, but still resolves from Dark.
    let base = doc.variables.variables.iter_mut().find(|v| v.id == "base").unwrap();
    base.values.insert("m-light".into(), VariableValue::Alias("missing".into()));
    let nodes = written(&doc);
    let dark = &named(&nodes, "Theme")["variableSetModes"][1]["id"];
    for name in ["direct", "indirect"] {
        let entries = named(&nodes, name)["variableDataValues"]["entries"].as_array().unwrap();
        assert_eq!(entries.len(), 1, "{name}");
        assert_eq!(entries[0]["modeID"], *dark);
        assert_eq!(entries[0]["variableData"]["value"]["floatValue"], 24.0);
    }
    // Plain alias in Light mode of mixed still survives even when Dark's target is unreferenceable,
    // and Consumer.copy_mixed stays an alias to mixed so switching Theme to Dark reads 24.
    let mixed = named(&nodes, "mixed")["variableDataValues"]["entries"].as_array().unwrap();
    assert_eq!(mixed.len(), 2);
    assert_eq!(mixed[0]["variableData"]["value"]["alias"]["guid"], named(&nodes, "plain")["guid"]);
    assert_eq!(mixed[1]["variableData"]["value"]["floatValue"], 24.0);
    let copy_mixed = named(&nodes, "copy_mixed")["variableDataValues"]["entries"].as_array().unwrap();
    assert_eq!(copy_mixed.len(), 1);
    assert_eq!(copy_mixed[0]["variableData"]["value"]["alias"]["guid"], named(&nodes, "mixed")["guid"]);
}

#[test]
fn variable_exports_preserve_multimode_alias_chains_and_flatten_partial_non_calc_chains() {
    use VariableValue::{Alias, Number};
    use figcraft_doc::{NumberCalcOp, NumberOperand};

    // 1. Multi-mode target chain: A.calc = 14/24, B.mid = (Light: Alias(A.calc), Dark: 99),
    //    A.copy = (Light: Alias(B.mid), Dark: Alias(B.mid)). Export keeps both aliases intact.
    let mut doc = themed();
    doc.variables.collections.push(Collection {
        id: "c-b".into(),
        name: "B".into(),
        modes: vec![Mode { id: "m-b-light".into(), name: "Light".into() }, Mode { id: "m-b-dark".into(), name: "Dark".into() }],
        extends: None,
    });
    let calc = VariableValue::NumberCalc {
        op: NumberCalcOp::Add,
        left: NumberOperand::Variable { variable: "base".into() },
        right: NumberOperand::Literal { literal: 4.0 },
    };
    let theme = |id, light, dark| var(id, id, "c-theme", VariableType::Number, &[("m-light", light), ("m-dark", dark)]);
    doc.variables.variables.extend([
        theme("base", Number(10.0), Number(20.0)),
        theme("a_calc", calc.clone(), calc),
        var("b_mid", "b_mid", "c-b", VariableType::Number, &[("m-b-light", Alias("a_calc".into())), ("m-b-dark", Number(99.0))]),
        theme("a_copy", Alias("b_mid".into()), Alias("b_mid".into())),
    ]);
    let vars = &doc.variables;
    let colls = [vars.collection("Theme").unwrap(), vars.collection("B").unwrap()];
    let rest = crate::rest::export_variables(vars, &colls);
    assert_eq!(rest["meta"]["variables"]["a_calc"]["valuesByMode"], json!({"m-light": 14.0, "m-dark": 24.0}));
    assert_eq!(
        rest["meta"]["variables"]["b_mid"]["valuesByMode"],
        json!({"m-b-light": {"type": "VARIABLE_ALIAS", "id": "a_calc"}, "m-b-dark": 99.0})
    );
    assert_eq!(
        rest["meta"]["variables"]["a_copy"]["valuesByMode"],
        json!({"m-light": {"type": "VARIABLE_ALIAS", "id": "b_mid"}, "m-dark": {"type": "VARIABLE_ALIAS", "id": "b_mid"}})
    );
    let nodes = written(&doc);
    let a_copy = named(&nodes, "a_copy")["variableDataValues"]["entries"].as_array().unwrap();
    let b_mid_guid = &named(&nodes, "b_mid")["guid"];
    assert_eq!(a_copy[0]["variableData"]["value"]["alias"]["guid"], *b_mid_guid);
    assert_eq!(a_copy[1]["variableData"]["value"]["alias"]["guid"], *b_mid_guid);

    // 2. Inverse partial export without calculations: B.pass -> A.base (B excluded),
    //    C.mid -> B.pass (included), A.result -> C.mid (included) must keep Light=10, Dark=20.
    let mut partial = themed();
    partial.variables.collections.push(Collection {
        id: "c-mid".into(),
        name: "Mid".into(),
        modes: vec![Mode { id: "m-mid".into(), name: "Default".into() }],
        extends: None,
    });
    partial.variables.variables.extend([
        theme("base", Number(10.0), Number(20.0)),
        var("pass", "pass", "c-space", VariableType::Number, &[("m-only", Alias("base".into()))]),
        var("mid", "mid", "c-mid", VariableType::Number, &[("m-mid", Alias("pass".into()))]),
        theme("result", Alias("mid".into()), Alias("mid".into())),
    ]);
    let pv = &partial.variables;
    let partial_colls = [pv.collection("Theme").unwrap(), pv.collection("Mid").unwrap()];
    let rest_p = crate::rest::export_variables(pv, &partial_colls);
    assert_eq!(rest_p["meta"]["variables"]["mid"]["valuesByMode"], json!({"m-mid": 10.0}));
    assert_eq!(rest_p["meta"]["variables"]["result"]["valuesByMode"], json!({"m-light": 10.0, "m-dark": 20.0}));

    // 3. Variable declaration order independence: A.copy precedes A.bridge in `variables`,
    //    where B.calc = A.base + 4, A.bridge -> B.calc, B.mid = (Light: A.bridge, Dark: 99),
    //    A.copy -> B.mid. A.bridge flattens to 14/24 while B.mid and A.copy stay live aliases.
    let mut ordered = themed();
    ordered.variables.collections.push(Collection {
        id: "c-b".into(),
        name: "B".into(),
        modes: vec![Mode { id: "m-b-light".into(), name: "Light".into() }, Mode { id: "m-b-dark".into(), name: "Dark".into() }],
        extends: None,
    });
    let calc2 = VariableValue::NumberCalc {
        op: NumberCalcOp::Add,
        left: NumberOperand::Variable { variable: "base".into() },
        right: NumberOperand::Literal { literal: 4.0 },
    };
    ordered.variables.variables.extend([
        theme("base", Number(10.0), Number(20.0)),
        theme("a_copy", Alias("b_mid".into()), Alias("b_mid".into())),
        var("b_mid", "b_mid", "c-b", VariableType::Number, &[("m-b-light", Alias("a_bridge".into())), ("m-b-dark", Number(99.0))]),
        theme("a_bridge", Alias("b_calc".into()), Alias("b_calc".into())),
        var("b_calc", "b_calc", "c-space", VariableType::Number, &[("m-only", calc2)]),
    ]);
    let ov = &ordered.variables;
    let o_colls = [ov.collection("Theme").unwrap(), ov.collection("B").unwrap(), ov.collection("Spacing").unwrap()];
    let rest_o = crate::rest::export_variables(ov, &o_colls);
    assert_eq!(rest_o["meta"]["variables"]["a_bridge"]["valuesByMode"], json!({"m-light": 14.0, "m-dark": 24.0}));
    assert_eq!(
        rest_o["meta"]["variables"]["b_mid"]["valuesByMode"],
        json!({"m-b-light": {"type": "VARIABLE_ALIAS", "id": "a_bridge"}, "m-b-dark": 99.0})
    );
    assert_eq!(
        rest_o["meta"]["variables"]["a_copy"]["valuesByMode"],
        json!({"m-light": {"type": "VARIABLE_ALIAS", "id": "b_mid"}, "m-dark": {"type": "VARIABLE_ALIAS", "id": "b_mid"}})
    );
}

#[test]
fn dtcg_export_omits_unstored_fallback_calc_failures_and_flattens_aliases() {
    use VariableValue::{Alias, Number};
    use figcraft_doc::{NumberCalcOp, NumberOperand};

    let mut doc = Document::new("DTCG fallback");
    doc.variables.collections.extend([
        Collection {
            id: "c-a".into(),
            name: "A".into(),
            modes: vec![Mode { id: "light".into(), name: "Light".into() }, Mode { id: "dark".into(), name: "Dark".into() }],
            extends: None,
        },
        Collection { id: "c-b".into(), name: "B".into(), modes: vec![Mode { id: "default".into(), name: "Default".into() }], extends: None },
    ]);
    let div_by_divisor = VariableValue::NumberCalc {
        op: NumberCalcOp::Div,
        left: NumberOperand::Literal { literal: 10.0 },
        right: NumberOperand::Variable { variable: "divisor".into() },
    };
    doc.variables.variables.extend([
        var("divisor", "divisor", "c-a", VariableType::Number, &[("light", Number(2.0)), ("dark", Number(0.0))]),
        var("ratio", "ratio", "c-a", VariableType::Number, &[("light", div_by_divisor)]),
        var("mid", "mid", "c-a", VariableType::Number, &[("light", Alias("ratio".into()))]),
        var("alias", "alias", "c-b", VariableType::Number, &[("default", Alias("ratio".into()))]),
        var("trans", "trans", "c-b", VariableType::Number, &[("default", Alias("mid".into()))]),
    ]);
    let vars = &doc.variables;
    let colls = [vars.collection("A").unwrap(), vars.collection("B").unwrap()];
    let (tokens, _) = crate::dtcg::export(vars, &colls, doc.color_profile, Some("Dark"), &|_| true);
    assert!(tokens["A"].get("ratio").is_none(), "{tokens}");
    assert!(tokens["A"].get("mid").is_none(), "{tokens}");
    assert_eq!(tokens["B"]["alias"]["$value"], json!(5.0));
    assert_eq!(tokens["B"]["trans"]["$value"], json!(5.0));
    assert!(!tokens.to_string().contains("{A."), "no dangling alias: {tokens}");
}

/// A style of each kind linked from a layer, and one that nothing uses.
fn styled() -> Document {
    let mut doc = Document::new("Styled");
    let page = doc.first_page().unwrap();
    let shadow = Effect {
        kind: EffectKind::DropShadow(Shadow {
            color: Color::new(0.0, 0.0, 0.0, 0.25),
            offset: (0.0, 2.0),
            radius: 6.0,
            spread: 1.0,
            blend: BlendMode::Normal,
            show_behind: false,
        }),
        visible: true,
    };
    let grid = LayoutGrid { kind: GridKind::Columns, count: 12, gutter: 16.0, ..LayoutGrid::default() };
    let heading = TextStyle {
        font_family: "Inter".into(),
        font_style: "Bold".into(),
        font_size: 24.0,
        line_height: LineHeight::Pixels(32.0),
        ..TextStyle::default()
    };
    let style = |id: &str, name: &str, kind: StyleKind| Style {
        id: id.into(),
        name: name.into(),
        description: String::new(),
        kind,
        bound: Default::default(),
    };
    doc.styles = vec![
        style("s-text", "Heading", StyleKind::Text { style: heading.clone(), paragraph: Default::default() }),
        style("s-brand", "Brand/Primary", StyleKind::Paint { paints: vec![solid(0.25, 0.5, 1.0)] }),
        style("s-unused", "Brand/Unused", StyleKind::Paint { paints: vec![solid(1.0, 0.0, 0.0), solid(0.0, 1.0, 0.0)] }),
        style("s-shadow", "Elevation/1", StyleKind::Effect { effects: vec![shadow.clone()] }),
        style("s-grid", "Desktop/12 columns", StyleKind::Grid { grids: vec![grid.clone()] }),
        style("s-line", "Line", StyleKind::Paint { paints: vec![solid(0.0, 0.0, 0.0)] }),
    ];
    doc.styles[1].description = "The brand colour".into();
    let frame = add(&mut doc, page, NodeKind::Frame, "Screen", (0.0, 0.0), (400.0, 300.0), &|n| {
        n.grids = vec![grid.clone()];
        n.effects = vec![shadow.clone()];
        n.styles.grid = Some("s-grid".into());
        n.styles.effect = Some("s-shadow".into());
    });
    add(&mut doc, frame, NodeKind::Rectangle, "Button", (10.0, 10.0), (120.0, 40.0), &|n| {
        n.fills = vec![solid(0.25, 0.5, 1.0)];
        n.strokes = vec![solid(0.0, 0.0, 0.0)];
        n.styles.fill = Some("s-brand".into());
        n.styles.stroke = Some("s-line".into());
    });
    let mut td = TextData::new("Title");
    td.style = heading;
    add(&mut doc, frame, NodeKind::Text(td.into()), "Title", (10.0, 80.0), (100.0, 32.0), &|n| {
        n.fills = vec![solid(0.0, 0.0, 0.0)];
        n.styles.text = Some("s-text".into());
    });
    doc
}

#[test]
fn shared_styles_and_their_links_round_trip() {
    let doc = styled();
    let warnings = same_after_round_trip(&doc, "styled");
    assert!(warnings.is_empty(), "{warnings:?}");
    let (back, _) = import(&export(&doc, None).unwrap().0, "x").unwrap();
    // In the document's order, the unused one included, each with its values.
    let names = |d: &Document| d.styles.iter().map(|s| (s.name.clone(), s.kind.type_name())).collect::<Vec<_>>();
    assert_eq!(names(&back), names(&doc));
    assert_eq!(back.styles[1].description, "The brand colour");
    assert!(matches!(&back.styles[2].kind, StyleKind::Paint { paints } if paints.len() == 2));
    let nodes = written(&doc);
    let style = named(&nodes, "Brand/Primary");
    assert_eq!((style["styleType"].as_str(), style["type"].as_str()), (Some("FILL"), Some("ROUNDED_RECTANGLE")));
    assert_eq!(style["parentIndex"]["guid"], named(&nodes, "Internal Only Canvas")["guid"]);
    assert_eq!(named(&nodes, "Heading")["styleType"], "TEXT");
    assert_eq!(named(&nodes, "Heading")["fontSize"], 24.0);
    assert_eq!(named(&nodes, "Elevation/1")["styleType"], "EFFECT");
    assert_eq!(named(&nodes, "Desktop/12 columns")["styleType"], "GRID");
    let button = named(&nodes, "Button");
    assert_eq!(button["styleIdForFill"]["guid"], style["guid"]);
    assert_eq!(button["styleIdForStrokeFill"]["guid"], named(&nodes, "Line")["guid"]);
    assert_eq!(named(&nodes, "Screen")["styleIdForEffect"]["guid"], named(&nodes, "Elevation/1")["guid"]);
    assert_eq!(named(&nodes, "Screen")["styleIdForGrid"]["guid"], named(&nodes, "Desktop/12 columns")["guid"]);
    assert_eq!(named(&nodes, "Title")["styleIdForText"]["guid"], named(&nodes, "Heading")["guid"]);
}

/// Text height as lines times the line height, so a layout follows the text's typography.
struct Lines;

impl figcraft_layout::Measure for Lines {
    fn text_height(&self, doc: &Document, id: NodeId, _: f64) -> Option<f64> {
        let td = doc.node(id)?.kind.text()?;
        Some(td.characters.lines().count() as f64 * td.style.line_height.resolve(td.style.font_size, 1.2))
    }
    fn text_size(&self, doc: &Document, id: NodeId) -> Option<(f64, f64)> {
        Some((doc.node(id)?.size().0, self.text_height(doc, id, 0.0)?))
    }
}

/// Headings linked to the desktop style "Heading" (Inter Bold 24/32) at their own size and line
/// height, each first in a fixed-height stack above a "… link" box, laid out with [`Lines`].
const RESPONSIVE: [(&str, f64, f64); 4] =
    [("Mobile", 18.0, 20.0), ("Tablet", 21.0, 26.0), ("Size only", 18.0, 32.0), ("Line height only", 24.0, 20.0)];
const STACK_HEIGHT: f64 = 140.0;

/// [`styled`] with the [`RESPONSIVE`] headings.
fn responsive() -> Document {
    let mut doc = styled();
    let page = doc.first_page().unwrap();
    for (i, (name, size, line)) in RESPONSIVE.into_iter().enumerate() {
        let stack = add(&mut doc, page, NodeKind::Frame, &format!("{name} stack"), (500.0 + 400.0 * i as f64, 0.0), (350.0, STACK_HEIGHT), &|n| {
            n.layout = Some(AutoLayout { mode: figcraft_doc::LayoutMode::Vertical, ..AutoLayout::default() });
        });
        let mut td = TextData::new("Responsive\nheading\nhere");
        td.style = TextStyle {
            font_family: "Inter".into(),
            font_style: "Bold".into(),
            font_size: size,
            line_height: LineHeight::Pixels(line),
            ..TextStyle::default()
        };
        td.auto_resize = figcraft_doc::TextAutoResize::Height;
        let title = format!("{name} title");
        add(&mut doc, stack, NodeKind::Text(td.into()), &title, (0.0, 0.0), (330.0, 60.0), &|n| n.styles.text = Some("s-text".into()));
        add(&mut doc, stack, NodeKind::Rectangle, &format!("{name} link"), (0.0, 0.0), (100.0, 20.0), &|_| {});
    }
    figcraft_layout::layout_page(&mut doc, page, &Lines);
    doc
}

/// The font size and line height of the text layer `name`.
fn typography(doc: &Document, name: &str) -> (f64, LineHeight) {
    let text = doc.nodes().find(|n| n.name == name).unwrap_or_else(|| panic!("no {name}")).kind.text().unwrap();
    (text.style.font_size, text.style.line_height)
}

#[test]
fn text_layers_sized_unlike_their_style_keep_their_size_and_the_layout_they_drive() {
    let doc = responsive();
    let link_y = |d: &Document, name: &str| d.nodes().find(|n| n.name == format!("{name} link")).unwrap().transform.translation().y;
    let (bytes, warnings) = export(&doc, None).unwrap();
    let (mut back, _) = import(&bytes, "x").unwrap();
    let page = back.first_page().unwrap();
    figcraft_layout::layout_page(&mut back, page, &Lines);
    for (name, size, line) in RESPONSIVE {
        assert_eq!(typography(&back, &format!("{name} title")), (size, LineHeight::Pixels(line)), "{name}");
        let after = link_y(&back, name);
        assert_eq!(after, link_y(&doc, name), "{name}: the link below the heading stays where it was");
        assert!(after + 20.0 <= STACK_HEIGHT, "{name}: and inside its fixed-height parent");
    }

    // The links a reader would resolve to the style's size are left out, and said so.
    assert!(warnings.iter().any(|w| w.contains("text style links")), "{warnings:?}");
    let nodes = written(&doc);
    for (name, ..) in RESPONSIVE {
        assert!(named(&nodes, &format!("{name} title")).get("styleIdForText").is_none(), "{name}");
    }
    // The desktop layer that shows its style as it is stays linked.
    assert_eq!(named(&nodes, "Title")["styleIdForText"]["guid"], named(&nodes, "Heading")["guid"]);
}

#[test]
fn an_unchanged_instance_does_not_link_what_its_main_left_unlinked() {
    let mut doc = styled();
    let page = doc.first_page().unwrap();
    let component = NodeKind::Component { description: String::new(), props: BTreeMap::new(), prop_order: Vec::new() };
    let main = add(&mut doc, page, component, "Hero", (0.0, 400.0), (350.0, 100.0), &|_| {});
    let mut td = TextData::new("Mobile hero");
    td.style = TextStyle {
        font_family: "Inter".into(),
        font_style: "Bold".into(),
        font_size: 18.0,
        line_height: LineHeight::Pixels(20.0),
        ..TextStyle::default()
    };
    add(&mut doc, main, NodeKind::Text(td.into()), "Hero title", (0.0, 0.0), (330.0, 20.0), &|n| n.styles.text = Some("s-text".into()));
    let mut g = Gen { r: Lcg(1), doc, image: String::new(), frames: Vec::new(), layers: Vec::new() };
    let inst = g.instance(main, page, BTreeMap::new());
    let mut doc = g.doc;
    doc.node_mut(inst).unwrap().name = "Hero copy".into();

    let nodes = written(&doc);
    let (overridden, _) = overrides(named(&nodes, "Hero copy"));
    assert!(overridden.values().flatten().all(|k| k != "styleIdForText"), "{overridden:?}");
    let (back, _) = import(&export(&doc, None).unwrap().0, "x").unwrap();
    let copy = back.nodes().find(|n| n.name == "Hero copy").unwrap().children[0];
    let NodeKind::Text(td) = &back.node(copy).unwrap().kind else { panic!("the instance's title") };
    assert_eq!((td.style.font_size, td.style.line_height), (18.0, LineHeight::Pixels(20.0)));
}

#[test]
fn an_instance_relinked_to_another_style_keeps_the_size_it_sets_on_top() {
    // The main's title shows "Heading" (24/32) as it is; each instance links it to "Mobile" (18/20).
    let (mut doc, heading, mobile) = heading_and_mobile();
    let page = doc.first_page().unwrap();
    let component = NodeKind::Component { description: String::new(), props: BTreeMap::new(), prop_order: Vec::new() };
    let main = add(&mut doc, page, component, "Hero", (0.0, 400.0), (350.0, 100.0), &|_| {});
    let mut td = TextData::new("Hero");
    td.style = heading;
    add(&mut doc, main, NodeKind::Text(td.into()), "Hero title", (0.0, 0.0), (330.0, 32.0), &|n| n.styles.text = Some("s-text".into()));
    let mut g = Gen { r: Lcg(1), doc, image: String::new(), frames: Vec::new(), layers: Vec::new() };
    let insts = [(); 2].map(|_| g.instance(main, page, BTreeMap::new()));
    let mut doc = g.doc;
    // "As style" shows "Mobile" as it is; "Smaller" sets 16/18 on top of it.
    for (inst, name, (size, line)) in [(insts[0], "As style", (18.0, 20.0)), (insts[1], "Smaller", (16.0, 18.0))] {
        doc.node_mut(inst).unwrap().name = name.into();
        let title = doc.node(inst).unwrap().children[0];
        restyle(&mut doc, title, "s-mobile", TextStyle { font_size: size, line_height: LineHeight::Pixels(line), ..mobile.clone() });
    }

    let (bytes, warnings) = export(&doc, None).unwrap();
    let (back, _) = import(&bytes, "x").unwrap();
    let title = |name: &str| back.node(back.nodes().find(|n| n.name == name).unwrap().children[0]).unwrap();
    for (name, size, line, linked) in [("As style", 18.0, 20.0, Some("Mobile")), ("Smaller", 16.0, 18.0, None)] {
        let n = title(name);
        let NodeKind::Text(td) = &n.kind else { panic!("{name}: the instance's title") };
        assert_eq!((td.style.font_size, td.style.line_height), (size, LineHeight::Pixels(line)), "{name}");
        let link = n.styles.text.as_deref().and_then(|id| back.style(id)).map(|s| s.name.as_str());
        assert_eq!(link, linked, "{name}");
    }
    assert!(warnings.iter().any(|w| w.contains("text style links")), "{warnings:?}");
}

/// [`styled`]'s "Heading" (Inter Bold 24/32) and a "Mobile" text style (18/20) beside it.
fn heading_and_mobile() -> (Document, TextStyle, TextStyle) {
    let mut doc = styled();
    let heading = TextStyle {
        font_family: "Inter".into(),
        font_style: "Bold".into(),
        font_size: 24.0,
        line_height: LineHeight::Pixels(32.0),
        ..TextStyle::default()
    };
    let mobile = TextStyle { font_size: 18.0, line_height: LineHeight::Pixels(20.0), ..heading.clone() };
    doc.styles.push(Style {
        id: "s-mobile".into(),
        name: "Mobile".into(),
        description: String::new(),
        kind: StyleKind::Text { style: mobile.clone(), paragraph: Default::default() },
        bound: Default::default(),
    });
    (doc, heading, mobile)
}

/// Link text layer `id` to style `style` showing `shown`.
fn restyle(doc: &mut Document, id: NodeId, style: &str, shown: TextStyle) {
    let n = doc.node_mut(id).unwrap();
    n.styles.text = Some(style.into());
    let NodeKind::Text(td) = &mut n.kind else { panic!("a text layer") };
    td.style = shown;
}

#[test]
fn a_nested_instance_relinked_back_keeps_the_size_it_sets_on_top() {
    // A badge's title shows "Heading"; the card's badge links it to "Mobile"; an instance of the
    // card links it back to "Heading" and sets 16 px on top.
    let (mut doc, heading, mobile) = heading_and_mobile();
    let page = doc.first_page().unwrap();
    let component = || NodeKind::Component { description: String::new(), props: BTreeMap::new(), prop_order: Vec::new() };
    let badge = add(&mut doc, page, component(), "Badge", (0.0, 400.0), (350.0, 40.0), &|_| {});
    let mut td = TextData::new("Badge");
    td.style = heading.clone();
    add(&mut doc, badge, NodeKind::Text(td.into()), "Badge title", (0.0, 0.0), (330.0, 32.0), &|n| n.styles.text = Some("s-text".into()));
    let card = add(&mut doc, page, component(), "Card", (0.0, 500.0), (350.0, 60.0), &|_| {});
    let mut g = Gen { r: Lcg(1), doc, image: String::new(), frames: Vec::new(), layers: Vec::new() };
    let nested = g.instance(badge, card, BTreeMap::new());
    let outer = g.instance(card, page, BTreeMap::new());
    let mut doc = g.doc;
    let title_of = |doc: &Document, inst: NodeId| {
        let mut id = inst;
        while let Some(c) = doc.node(id).unwrap().children.first() {
            id = *c;
        }
        id
    };
    let nested_title = title_of(&doc, nested);
    restyle(&mut doc, nested_title, "s-mobile", mobile);
    doc.node_mut(outer).unwrap().name = "Card copy".into();
    let outer_title = title_of(&doc, outer);
    restyle(&mut doc, outer_title, "s-text", TextStyle { font_size: 16.0, ..heading });

    let (bytes, warnings) = export(&doc, None).unwrap();
    let (back, _) = import(&bytes, "x").unwrap();
    let copy = back.nodes().find(|n| n.name == "Card copy").unwrap().id;
    let NodeKind::Text(td) = &back.node(title_of(&back, copy)).unwrap().kind else { panic!("the card copy's title") };
    assert_eq!((td.style.font_size, td.style.line_height), (16.0, LineHeight::Pixels(32.0)));
    assert!(warnings.iter().any(|w| w.contains("text style links")), "{warnings:?}");
}

/// "Heading" (Inter Bold 24/32) with its `field` bound to a variable of a Screen collection (the
/// `desktop` value in Desktop, `mobile` in Mobile), and per title a frame in `mode` holding a
/// "<name> title" linked to the style that shows `style` changed by `set`.
type Title<'a> = (&'a str, &'a str, fn(&mut TextStyle));

fn screens(field: &str, desktop: VariableValue, mobile: VariableValue, titles: &[Title]) -> Document {
    let mut doc = styled();
    let page = doc.first_page().unwrap();
    let mode = |id: &str, name: &str| Mode { id: id.into(), name: name.into() };
    doc.variables.collections = vec![Collection {
        id: "c-screen".into(),
        name: "Screen".into(),
        modes: vec![mode("m-desk", "Desktop"), mode("m-mob", "Mobile")],
        extends: None,
    }];
    let kind = if matches!(desktop, VariableValue::Number(_)) { VariableType::Number } else { VariableType::String };
    doc.variables.variables = vec![var("v-screen", "heading/value", "c-screen", kind, &[("m-desk", desktop), ("m-mob", mobile)])];
    doc.styles[0].bound.insert(field.into(), "v-screen".into());
    let heading = match &doc.styles[0].kind {
        StyleKind::Text { style, .. } => style.clone(),
        k => panic!("{k:?}"),
    };
    for (i, (name, mode, set)) in titles.iter().enumerate() {
        let frame = add(&mut doc, page, NodeKind::Frame, &format!("{name} screen"), (500.0 + 400.0 * i as f64, 0.0), (350.0, 100.0), &|n| {
            n.var_modes.insert("c-screen".into(), (*mode).into());
        });
        let mut td = TextData::new("Heading");
        td.style = heading.clone();
        set(&mut td.style);
        add(&mut doc, frame, NodeKind::Text(td.into()), &format!("{name} title"), (0.0, 0.0), (330.0, 32.0), &|n| {
            n.styles.text = Some("s-text".into())
        });
    }
    doc
}

#[test]
fn a_text_style_bound_to_variables_stays_linked_in_every_mode() {
    // "Heading"'s size follows a variable: 24 in Desktop, 18 in Mobile. A title in each mode shows
    // its mode's size; a third, in Mobile, sets 14 on top.
    let doc = screens(
        "fontSize",
        VariableValue::Number(24.0),
        VariableValue::Number(18.0),
        &[("Desktop", "m-desk", |_| {}), ("Mobile", "m-mob", |s| s.font_size = 18.0), ("Smaller", "m-mob", |s| s.font_size = 14.0)],
    );

    let nodes = written(&doc);
    for (name, linked) in [("Desktop", true), ("Mobile", true), ("Smaller", false)] {
        assert_eq!(named(&nodes, &format!("{name} title")).get("styleIdForText").is_some(), linked, "{name}");
    }
    let (back, _) = import(&export(&doc, None).unwrap().0, "x").unwrap();
    let heading = back.styles.iter().find(|s| s.name == "Heading").unwrap();
    assert!(heading.bound.contains_key("fontSize"), "the style keeps its variable: {:?}", heading.bound);
    for (name, size, linked) in [("Desktop", 24.0, true), ("Mobile", 18.0, true), ("Smaller", 14.0, false)] {
        let n = back.nodes().find(|n| n.name == format!("{name} title")).unwrap();
        assert_eq!(n.styles.text.as_deref() == Some(heading.id.as_str()), linked, "{name}");
        if linked {
            // A linked title shows the style's variable in its own mode (the editor resolves it on
            // open, and again when the mode changes).
            let bound = back.variables.resolve(&heading.bound["fontSize"], &back.modes_for(n.id));
            assert_eq!(bound, Some(VariableValue::Number(size)), "{name}");
        } else {
            assert_eq!(typography(&back, &n.name).0, size, "{name}");
        }
    }
}

#[test]
fn a_text_style_whose_weight_follows_a_variable_is_left_off_layers_in_another_weight() {
    // "Heading"'s weight follows a variable: Bold in Desktop, Regular in Mobile. The file can't
    // carry a weight binding, so the style reads back Bold everywhere: the Mobile title keeps its
    // Regular face unlinked, with the warning.
    let doc = screens(
        "fontWeight",
        VariableValue::Number(700.0),
        VariableValue::Number(400.0),
        &[("Desktop", "m-desk", |_| {}), ("Mobile", "m-mob", |s| s.set_font_style("Regular"))],
    );
    let (bytes, warnings) = export(&doc, None).unwrap();
    assert!(warnings.iter().any(|w| w.contains("text style links")), "{warnings:?}");
    let (back, _) = import(&bytes, "x").unwrap();
    let heading = back.styles.iter().find(|s| s.name == "Heading").unwrap();
    for (name, face, linked) in [("Desktop", "Bold", true), ("Mobile", "Regular", false)] {
        let n = back.nodes().find(|n| n.name == format!("{name} title")).unwrap();
        assert_eq!(n.styles.text.as_deref() == Some(heading.id.as_str()), linked, "{name}");
        assert_eq!(n.kind.text().unwrap().style.font_style, face, "{name}");
    }
}

#[test]
fn a_styled_layers_fill_variable_survives_a_round_trip() {
    let mut doc = Document::new("Overlap");
    let page = doc.first_page().unwrap();
    let mode = |id: &str, name: &str| Mode { id: id.into(), name: name.into() };
    doc.variables.collections =
        vec![Collection { id: "c-theme".into(), name: "Theme".into(), modes: vec![mode("m-light", "Light"), mode("m-dark", "Dark")], extends: None }];
    let light = Color::new(0.1, 0.3, 0.7, 1.0);
    let dark = VariableValue::Color(Color::new(0.8, 0.9, 1.0, 1.0));
    doc.variables.variables =
        vec![var("v-accent", "Accent color", "c-theme", VariableType::Color, &[("m-light", VariableValue::Color(light)), ("m-dark", dark)])];
    doc.styles = vec![Style {
        id: "s-accent".into(),
        name: "Accent".into(),
        description: String::new(),
        kind: StyleKind::Paint { paints: vec![Paint::solid(light)] },
        bound: Default::default(),
    }];
    add(&mut doc, page, NodeKind::Rectangle, "Swatch", (0.0, 0.0), (120.0, 80.0), &|n| {
        n.fills = vec![Paint::solid(light)];
        n.styles.fill = Some("s-accent".into());
        n.bound.insert("fill".into(), "v-accent".into());
    });
    let (back, _) = import(&export(&doc, None).unwrap().0, "x").unwrap();
    let var = back.variables.variables.iter().find(|v| v.name == "Accent color").unwrap().id.clone();
    let swatch = back.nodes().find(|n| n.name == "Swatch").unwrap();
    let on_layer = swatch.bound.get("fill") == Some(&var) || swatch.bound.get("fills/0/color") == Some(&var);
    let style = back.styles.iter().find(|s| Some(&s.id) == swatch.styles.fill.as_ref()).unwrap();
    let on_style = style.bound.get("fills/0/color") == Some(&var);
    assert!(on_layer || on_style, "the fill binding was lost: layer {:?}, style {:?}", swatch.bound, style.bound);
}

#[test]
fn text_styles_on_part_of_a_text_are_written_as_values() {
    let mut doc = styled();
    let title = doc.nodes().find(|n| n.name == "Title").unwrap().id;
    let n = doc.node_mut(title).unwrap();
    n.styles.text = None;
    if let NodeKind::Text(td) = &mut n.kind {
        let mut run = td.style.clone();
        run.style_id = Some("s-text".into());
        run.font_size = 12.0;
        td.runs = vec![StyleRun { start: 0, end: 2, style: run }];
    }
    let (bytes, warnings) = export(&doc, None).unwrap();
    assert!(warnings.iter().any(|w| w.contains("part of a text")), "{warnings:?}");
    let (back, _) = import(&bytes, "x").unwrap();
    let td = back.nodes().find_map(|n| n.kind.text().filter(|_| n.name == "Title")).unwrap();
    assert_eq!(td.runs.iter().map(|r| r.style.font_size).collect::<Vec<_>>(), [12.0]);
}

/// A component (a box that scales with it, a label that stays put) and instances of it: as it
/// is, resized, and scaled 1.5 times as a whole. Returns the document and the instances.
fn sized() -> (Document, [NodeId; 3]) {
    let mut doc = Document::new("Sized");
    let page = doc.first_page().unwrap();
    let main = add(
        &mut doc,
        page,
        NodeKind::Component { description: String::new(), props: BTreeMap::new(), prop_order: Vec::new() },
        "Card",
        (0.0, 0.0),
        (100.0, 60.0),
        &|_| {},
    );
    add(&mut doc, main, NodeKind::Rectangle, "Box", (10.0, 10.0), (40.0, 40.0), &|n| {
        n.constraints = Constraints { horizontal: HConstraint::Scale, vertical: VConstraint::Scale };
    });
    add(&mut doc, main, NodeKind::Text(TextData::new("Card").into()), "Label", (56.0, 20.0), (32.0, 16.0), &|_| {});
    let mut g = Gen { r: Lcg(1), doc, image: String::new(), frames: Vec::new(), layers: Vec::new() };
    let insts = [(); 3].map(|_| g.instance(main, page, BTreeMap::new()));
    let mut doc = g.doc;
    let kids = |doc: &Document, i: NodeId| doc.node(i).unwrap().children.clone();
    for (i, name) in insts.iter().zip(["Same", "Resized", "Scaled"]) {
        doc.node_mut(*i).unwrap().name = name.into();
    }
    // Resized to twice the size: the box follows, the label stays.
    let n = doc.node_mut(insts[1]).unwrap();
    (n.width, n.height) = (200.0, 120.0);
    let b = doc.node_mut(kids(&doc, insts[1])[0]).unwrap();
    (b.width, b.height, b.transform) = (80.0, 80.0, Affine::translate((20.0, 20.0)));
    // Scaled: every length grows, stroke weights and the font size too.
    for id in std::iter::once(insts[2]).chain(kids(&doc, insts[2])) {
        let n = doc.node_mut(id).unwrap();
        (n.width, n.height) = (n.width * 1.5, n.height * 1.5);
        n.stroke.weight *= 1.5;
        if id != insts[2] {
            let t = n.transform.translation();
            n.transform = Affine::translate((t.x * 1.5, t.y * 1.5));
        }
        if let NodeKind::Text(td) = &mut n.kind {
            td.style.font_size *= 1.5;
        }
    }
    (doc, insts)
}

/// The overrides (by the last id of their path) of a written instance: (overridden, derived).
fn overrides(inst: &Value) -> (BTreeMap<u64, Vec<String>>, BTreeMap<u64, Vec<String>>) {
    let list = |v: &Value| -> BTreeMap<u64, Vec<String>> {
        let entry = |e: &Value| {
            let id = e["guidPath"]["guids"].as_array().unwrap().last().unwrap()["localID"].as_u64().unwrap();
            (id, e.as_object().unwrap().keys().filter(|k| *k != "guidPath").cloned().collect())
        };
        v.as_array().map(|a| a.iter().map(entry).collect()).unwrap_or_default()
    };
    (list(&inst["symbolData"]["symbolOverrides"]), list(&inst["derivedSymbolData"]))
}

#[test]
fn instances_keep_their_own_size_and_lay_their_layers_out_for_it() {
    let (mut doc, insts) = sized();
    let scaled_box = doc.node(insts[2]).unwrap().children[0];
    doc.node_mut(scaled_box).unwrap().overrides.insert("size".into());
    let nodes = written(&doc);
    let id = |name: &str| named(&nodes, name)["guid"]["localID"].as_u64().unwrap();
    let (main, boxed, label) = (id("Card"), id("Box"), id("Label"));
    // As its main: only its name is its own.
    let same = named(&nodes, "Same");
    assert_eq!(overrides(same), (BTreeMap::from([(main, vec!["name".to_string()])]), BTreeMap::new()));
    assert_eq!(same["symbolData"]["uniformScaleFactor"], 1.0);
    // Resized: the size is the instance's override (addressed by the main's id); where the box
    // lands follows from it.
    let resized = named(&nodes, "Resized");
    assert_eq!(resized["size"], json!({"x": 200.0, "y": 120.0}));
    let (over, derived) = overrides(resized);
    assert_eq!(over, BTreeMap::from([(main, vec!["name".to_string(), "size".to_string()])]));
    assert_eq!(derived, BTreeMap::from([(boxed, vec!["fillGeometry".to_string(), "size".to_string(), "transform".to_string()])]));
    assert_eq!(resized["derivedSymbolData"][0]["size"], json!({"x": 80.0, "y": 80.0}));
    assert_eq!(resized["symbolData"]["uniformScaleFactor"], 1.0);
    // Scaled: the factor says it; what it makes of the main's values is derived, not overridden.
    // A reader scales size overrides by the factor, so none is written, even for a layer whose
    // size is marked as its own (#2936).
    let scaled = named(&nodes, "Scaled");
    assert_eq!(scaled["size"], json!({"x": 150.0, "y": 90.0}));
    assert_eq!(scaled["symbolData"]["uniformScaleFactor"], 1.5);
    let (over, derived) = overrides(scaled);
    assert_eq!(over, BTreeMap::from([(main, vec!["name".to_string()])]));
    assert!(derived[&boxed].contains(&"strokeWeight".to_string()) && derived[&label].contains(&"fontSize".to_string()), "{derived:?}");
    // All of it reads back.
    let warnings = same_after_round_trip(&doc, "sized");
    assert!(warnings.is_empty(), "{warnings:?}");
}

#[test]
fn an_instance_named_after_its_set_has_no_name_of_its_own() {
    let (mut doc, insts) = sized();
    let page = doc.first_page().unwrap();
    let main = doc.nodes().find(|n| n.name == "Card").unwrap().id;
    let set = doc.create(page, NodeKind::ComponentSet { description: String::new() }, "Chip", 0.0, 200.0, 300.0, 100.0).unwrap();
    doc.reparent(main, set, None).unwrap();
    doc.node_mut(main).unwrap().name = "State=On".into();
    doc.node_mut(insts[0]).unwrap().name = "Chip".into();
    let nodes = written(&doc);
    let chip = nodes.iter().find(|n| n["type"] == "INSTANCE" && n["name"] == "Chip").unwrap();
    assert!(overrides(chip).0.values().all(|keys| !keys.contains(&"name".to_string())));
    // Renamed, the name is its own.
    let other = nodes.iter().find(|n| n["type"] == "INSTANCE" && n["name"] == "Resized").unwrap();
    assert!(overrides(other).0.values().any(|keys| keys.contains(&"name".to_string())));
}

#[test]
fn layers_bound_like_their_mains_are_no_overrides_in_another_mode() {
    let mut doc = themed();
    let page = doc.first_page().unwrap();
    let main = add(
        &mut doc,
        page,
        NodeKind::Component { description: String::new(), props: BTreeMap::new(), prop_order: Vec::new() },
        "Chip",
        (0.0, 300.0),
        (80.0, 30.0),
        &|n| {
            n.bound.insert("fill".into(), "v-bg".into());
        },
    );
    add(&mut doc, main, NodeKind::Text(TextData::new("Chip").into()), "Chip label", (8.0, 6.0), (40.0, 16.0), &|n| {
        n.fills = vec![solid(0.0, 0.0, 0.0)];
        n.bound.insert("fill".into(), "v-fg".into());
    });
    let dark = add(&mut doc, page, NodeKind::Frame, "Dark", (200.0, 300.0), (200.0, 100.0), &|n| {
        n.var_modes.insert("c-theme".into(), "m-dark".into());
    });
    let mut g = Gen { r: Lcg(2), doc, image: String::new(), frames: Vec::new(), layers: Vec::new() };
    let inst = g.instance(main, dark, BTreeMap::new());
    let mut doc = g.doc;
    // What the variables give in the dark mode.
    doc.node_mut(inst).unwrap().name = "Dark chip".into();
    doc.node_mut(inst).unwrap().fills = vec![solid(0.0, 0.125, 0.25)];
    let label = doc.node(inst).unwrap().children[0];
    doc.node_mut(label).unwrap().fills = vec![solid(0.75, 0.75, 0.75)];
    let nodes = written(&doc);
    let chip = named(&nodes, "Dark chip");
    let (over, derived) = overrides(chip);
    assert!(over.values().all(|keys| !keys.contains(&"fillPaints".to_string())), "{over:?}");
    assert_eq!(derived.values().next().unwrap(), &["fillPaints".to_string()]);
    assert_eq!(chip["fillPaints"][0]["color"]["b"], 0.25);
    assert!(chip["fillPaints"][0]["colorVar"].is_object());
    let warnings = same_after_round_trip(&doc, "dark chip");
    assert!(warnings.is_empty(), "{warnings:?}");
}

#[test]
fn layers_of_a_swapped_nested_instance_keep_what_they_change() {
    let (mut doc, insts) = sized();
    let page = doc.first_page().unwrap();
    let card = doc.nodes().find(|n| n.name == "Card").unwrap().id;
    // Another component like the card, and a row holding a card instance.
    let other = add(
        &mut doc,
        page,
        NodeKind::Component { description: String::new(), props: BTreeMap::new(), prop_order: Vec::new() },
        "Other",
        (0.0, 400.0),
        (100.0, 60.0),
        &|_| {},
    );
    add(&mut doc, other, NodeKind::Ellipse { start: 0.0, sweep: std::f64::consts::TAU, inner: 0.0 }, "Dot", (10.0, 10.0), (40.0, 40.0), &|_| {});
    let row = add(
        &mut doc,
        page,
        NodeKind::Component { description: String::new(), props: BTreeMap::new(), prop_order: Vec::new() },
        "Row",
        (0.0, 500.0),
        (300.0, 80.0),
        &|_| {},
    );
    let mut g = Gen { r: Lcg(3), doc, image: String::new(), frames: Vec::new(), layers: Vec::new() };
    let thumb = g.instance(card, row, BTreeMap::new());
    g.doc.node_mut(thumb).unwrap().name = "Thumb".into();
    let outer = g.instance(row, page, BTreeMap::new());
    let mut doc = g.doc;
    doc.node_mut(outer).unwrap().name = "Row instance".into();
    // In the row's instance the thumb shows the other component, its dot made smaller.
    let nested = doc.node(outer).unwrap().children[0];
    let old: Vec<NodeId> = doc.node(nested).unwrap().children.clone();
    for k in old {
        doc.remove(k).unwrap();
    }
    if let Some(NodeKind::Instance { component, .. }) = doc.node_mut(nested).map(|n| &mut n.kind) {
        *component = other;
    }
    let dot_main = doc.node(other).unwrap().children[0];
    let mut dot = doc.node(dot_main).unwrap().clone();
    (dot.id, dot.source, dot.width, dot.height) = (doc.alloc_id(), Some(dot_main), 20.0, 20.0);
    dot.fills = vec![solid(1.0, 0.0, 0.0)];
    doc.insert(dot, nested, None).unwrap();
    let (bytes, warnings) = export(&doc, None).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    let nodes = written(&doc);
    let (over, derived) = overrides(named(&nodes, "Row instance"));
    let dot_id = named(&nodes, "Dot")["guid"]["localID"].as_u64().unwrap();
    assert!(over[&dot_id].contains(&"fillPaints".to_string()) && derived[&dot_id].contains(&"size".to_string()), "{over:?} {derived:?}");
    let (back, _) = import(&bytes, "x").unwrap();
    let dots: Vec<(f64, usize)> = back.nodes().filter(|n| n.name == "Dot").map(|n| (n.width, n.fills.len())).collect();
    assert_eq!(dots, [(40.0, 1), (20.0, 1)]);
    let _ = insts;
}

/// A line with a stroke of weight 8 and `profile` (`[t, scale, bias]` points).
fn tapered(profile: &[(f64, f64, f64)]) -> Document {
    let mut doc = Document::new("Widths");
    let page = doc.first_page().unwrap();
    add(&mut doc, page, NodeKind::Line, "Tapered", (20.0, 20.0), (100.0, 0.0), &|n| {
        n.fills.clear();
        n.strokes = vec![solid(0.0, 0.0, 0.0)];
        n.stroke.weight = 8.0;
        n.stroke.align = StrokeAlign::Center;
        let mut p = WidthProfile::new(profile.iter().map(|q| (q.0, q.1)));
        for (point, q) in p.points.iter_mut().zip(profile) {
            point.bias = q.2;
        }
        n.stroke.width_profile = Some(p);
    });
    doc
}

#[test]
fn variable_width_strokes_say_their_reach_as_a_share_of_the_weight() {
    let mut doc = tapered(&[(0.0, 0.25, 0.0), (0.5, 1.0, 0.0), (1.0, 0.0, 0.0)]);
    let nodes = written(&doc);
    let line = named(&nodes, "Tapered");
    let points = line["variableWidthPoints"].as_array().unwrap();
    assert_eq!(points.len(), 3);
    assert_eq!(points[0], json!({"position": 0.0, "ascent": 0.125, "descent": 0.125}));
    // The full weight is half of it on each side.
    assert_eq!(points[1], json!({"position": 0.5, "ascent": 0.5, "descent": 0.5}));
    // The outline is left to the reader: it follows from the points.
    assert!(line.get("strokeGeometry").is_none() && line.get("pluginData").is_none());
    let warnings = same_after_round_trip(&doc, "widths");
    assert!(warnings.is_empty(), "{warnings:?}");
    // A stroke without a weight has no reach to say.
    let line = doc.nodes().find(|n| n.name == "Tapered").unwrap().id;
    doc.node_mut(line).unwrap().stroke.weight = 0.0;
    assert!(named(&written(&doc), "Tapered").get("variableWidthPoints").is_none());
}

#[test]
fn strokes_wider_on_one_side_are_written_as_their_outline_and_come_back_as_strokes() {
    let doc = tapered(&[(0.0, 0.0, 1.0), (0.5, 1.0, 1.0), (1.0, 0.0, 1.0)]);
    let nodes = written(&doc);
    let line = named(&nodes, "Tapered");
    // A vector filled with the stroke's paint, in the line's place; no stroke left to draw.
    assert_eq!(line["type"], "VECTOR");
    assert!(line.get("variableWidthPoints").is_none());
    assert_eq!((line["fillPaints"].as_array().unwrap().len(), line["strokePaints"].as_array().unwrap().len()), (1, 0));
    assert!(line["fillGeometry"].is_array() && line["vectorData"].is_object());
    assert_eq!(line["transform"]["m02"], 20.0);
    let kept = &line["pluginData"][0];
    assert_eq!((kept["pluginID"].as_str(), kept["key"].as_str()), (Some("figcraft"), Some("stroke")));
    assert!(kept["value"].as_str().unwrap().contains("width_profile"));
    // Our own import gets the line and its stroke back.
    let (bytes, warnings) = export(&doc, None).unwrap();
    assert!(warnings.iter().any(|w| w.contains("filled outlines")), "{warnings:?}");
    let (back, _) = import(&bytes, "x").unwrap();
    let (a, b) = (doc.nodes().find(|n| n.name == "Tapered").unwrap(), back.nodes().find(|n| n.name == "Tapered").unwrap());
    assert_eq!((&b.kind, &b.stroke, &b.strokes, &b.fills), (&a.kind, &a.stroke, &a.strokes, &a.fills));
    assert_eq!((b.width, b.height, b.transform), (a.width, a.height, a.transform));
    // A filled shape keeps its stroke, with the width on both sides and a warning.
    let mut filled = doc.clone();
    let id = a.id;
    let n = filled.node_mut(id).unwrap();
    n.kind = NodeKind::Rectangle;
    (n.height, n.fills) = (40.0, vec![solid(1.0, 0.0, 0.0)]);
    let (_, warnings) = export(&filled, None).unwrap();
    assert!(warnings.iter().any(|w| w.contains("on both sides")), "{warnings:?}");
    let shape = written(&filled);
    let shape = named(&shape, "Tapered");
    assert_eq!(shape["type"], "ROUNDED_RECTANGLE");
    assert_eq!(shape["variableWidthPoints"][1], json!({"position": 0.5, "ascent": 0.5, "descent": 0.5}));
}

#[test]
fn junk_kept_strokes_are_ignored_or_made_safe() {
    let node = |kept: Value| {
        json!({"name": "x", "document": {"id": "0:0", "type": "DOCUMENT", "children": [{"id": "0:1", "type": "CANVAS", "name": "P", "children": [
            {"id": "1:2", "type": "VECTOR", "name": "V", "size": {"x": 10, "y": 10}, "fills": [], "outlinedStroke": kept}]}]}})
    };
    let stroke = json!({"weight": 1e300, "dashes": vec![1.0; 500], "width_profile": {"points": [{"t": 9.0, "scale": -4.0, "bias": 77.0}]}});
    for kept in [
        json!(null),
        json!("stroke"),
        json!({"kind": {"type": "page"}, "fills": [], "strokes": [], "stroke": {}}),
        json!({"kind": {"type": "instance", "component": 5}, "fills": [], "strokes": [], "stroke": {}}),
        json!({"kind": {"type": "line"}, "fills": 5, "strokes": [], "stroke": {}}),
        json!({"kind": {"type": "line"}, "fills": [], "strokes": [], "stroke": stroke}),
        json!({"kind": {"type": "vector", "network": {"vertices": [{"x": 0.0, "y": 0.0}], "segments": [{"a": 0, "b": 99, "ta": [0.0, 0.0], "tb": [0.0, 0.0]}], "regions": [{"loops": [[7]], "winding": "nonZero"}]}},
               "fills": [], "strokes": [], "stroke": {}}),
    ] {
        let (doc, _) = crate::rest::import(&node(kept), &|_| None).unwrap();
        let v = doc.nodes().find(|n| n.name == "V").unwrap();
        assert!(matches!(v.kind, NodeKind::Vector { .. } | NodeKind::Line));
        assert!(v.stroke.weight <= 1e6 && v.stroke.dashes.len() <= 64);
        if let NodeKind::Vector { network } = &v.kind {
            assert!(network.segments.iter().all(|s| s.a < network.vertices.len() && s.b < network.vertices.len()));
        }
        export(&doc, None).unwrap();
    }
}

#[test]
fn bound_layer_fields_name_their_property_and_the_field_that_holds_it() {
    let nodes = written(&themed());
    let entries = |name: &str| -> BTreeMap<String, u64> {
        let list = named(&nodes, name)["variableConsumptionMap"]["entries"].as_array().unwrap();
        list.iter().map(|e| (e["variableField"].as_str().unwrap().to_string(), e["nodeField"].as_u64().unwrap())).collect()
    };
    let card = entries("Card");
    // The numbers are those of the layer's own fields in the schema.
    for (field, id) in [
        ("STACK_SPACING", 107),
        ("STACK_PADDING_LEFT", 209),
        ("STACK_PADDING_RIGHT", 233),
        ("CORNER_RADIUS", 20),
        ("WIDTH", 11),
        ("OPACITY", 8),
        ("BORDER_TOP_WEIGHT", 295),
    ] {
        assert_eq!(card.get(field), Some(&id), "{field}");
    }
    let title = entries("Title");
    for (field, id) in [("TEXT_DATA", 42), ("FONT_SIZE", 21), ("FONT_FAMILY", 41), ("LINE_HEIGHT", 40)] {
        assert_eq!(title.get(field), Some(&id), "{field}");
    }
    assert_eq!(entries("Swatch").get("VISIBLE"), Some(&6));
}

#[test]
fn the_schema_numbers_variables_styles_and_instance_data_as_the_format_does() {
    let s = Schema::parse(export::SCHEMA).unwrap();
    let def = |n: &str| s.defs.iter().find(|d| d.name == n).unwrap_or_else(|| panic!("no {n}"));
    let id = |d: &str, f: &str| def(d).fields.iter().find(|x| x.name == f).unwrap_or_else(|| panic!("no {d}.{f}")).value;
    let node = |f: &str| id("NodeChange", f);
    assert_eq!((id("NodeType", "VARIABLE"), id("NodeType", "VARIABLE_SET")), (28, 31));
    assert_eq!((node("variableConsumptionMap"), node("variableModeBySetMap"), node("variableSetModes")), (307, 316, 312));
    assert_eq!((node("variableSetID"), node("variableResolvedType"), node("variableDataValues"), node("variableScopes")), (313, 314, 315, 353));
    assert_eq!((node("styleType"), node("sortPosition"), node("description")), (163, 320, 318));
    assert_eq!((node("isSymbolPublishable"), node("isPublishable")), (123, 174));
    assert_eq!(
        (node("styleIdForFill"), node("styleIdForStrokeFill"), node("styleIdForText"), node("styleIdForEffect"), node("styleIdForGrid")),
        (332, 333, 334, 335, 336)
    );
    assert_eq!((node("derivedSymbolData"), id("SymbolData", "uniformScaleFactor"), node("variableWidthPoints")), (125, 3, 447));
    assert_eq!((id("Paint", "colorVar"), id("Paint", "stopsVar"), id("Effect", "colorVar"), id("Effect", "startRadiusVar")), (21, 23, 10, 45));
    assert_eq!((id("LayoutGrid", "numSectionsVar"), id("LayoutGrid", "gutterSizeVar")), (10, 13));
    assert_eq!((id("VariableAnyValue", "alias"), id("VariableAnyValue", "colorValue"), id("VariableField", "BORDER_RIGHT_WEIGHT")), (4, 5, 21));
    assert_eq!((id("VariableScope", "STROKE"), id("StyleType", "GRID"), id("VariableDataType", "ALIAS")), (9, 6, 3));
    for n in [
        "StyleId",
        "VariableID",
        "VariableSetID",
        "VariableSetMode",
        "VariableDataValues",
        "VariableModeBySetMap",
        "ColorStopVar",
        "VariableWidthPoint",
    ] {
        assert_eq!(def(n).kind, Kind::Message, "{n}");
    }
}

// ---- damaged input ----

/// Change values all over a decoded message, keeping each value's kind and its numbers finite (so
/// it still encodes).
fn scramble(v: &mut Kv, r: &mut Lcg) {
    match v {
        Kv::Float(f) if r.chance(8) => *f = r.pick(&[f32::MAX, -1e30, 1e30, 0.0, -1.0, 1e-30]),
        Kv::Uint(u) if r.chance(12) => *u = r.pick(&[0, 1, 2, 7, 4_294_967_295]),
        Kv::Int(i) if r.chance(12) => *i = r.pick(&[0, -1, 2_147_483_647, -2_147_483_648]),
        Kv::Str(s) if r.chance(8) => *s = r.pick(&["", "!", "~~~~~~", "\u{FFFF}", "ALIAS"]).to_string(),
        Kv::Bool(b) if r.chance(8) => *b = !*b,
        Kv::Array(a) => {
            match r.below(12) {
                0 => a.clear(),
                1 => a.truncate(a.len() / 2),
                2 if a.len() < 64 => a.extend(a.clone()),
                _ => {}
            }
            a.iter_mut().for_each(|x| scramble(x, r));
        }
        Kv::Object(f) => {
            // Messages may lose fields (structs must keep theirs to encode).
            let message = f.iter().any(|(k, _)| matches!(*k, "type" | "guidPath" | "entries" | "variableData" | "symbolID" | "dataType"));
            if message && f.len() > 2 && r.chance(6) {
                let i = r.below(f.len() as u64) as usize;
                f.remove(i);
            }
            f.iter_mut().for_each(|(_, x)| scramble(x, r));
        }
        _ => {}
    }
}

#[test]
fn damaged_variables_styles_and_instances_never_panic() {
    let docs = [themed(), styled(), sized().0];
    let mut read = 0;
    for (d, doc) in docs.iter().enumerate() {
        let (bytes, _) = export(doc, None).unwrap();
        let (schema, message) = decode_canvas(&Archive::open(&bytes).unwrap().canvas).unwrap();
        let root = schema.find("Message").unwrap();
        for seed in 0..120 {
            let mut msg = schema.decode_message(root, &message).unwrap();
            scramble(&mut msg, &mut Lcg(seed * 3 + d as u64));
            let Ok(body) = encode::message(&schema, root, &msg) else { continue };
            let mut canvas = b"fig-kiwi".to_vec();
            canvas.extend_from_slice(&101u32.to_le_bytes());
            for chunk in [encode::schema(&schema), body] {
                let mut z = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::fast());
                std::io::Write::write_all(&mut z, &chunk).unwrap();
                let c = z.finish().unwrap();
                canvas.extend_from_slice(&(c.len() as u32).to_le_bytes());
                canvas.extend_from_slice(&c);
            }
            if let Ok((back, _)) = import(&canvas, "x") {
                read += 1;
                // What came back can be written again.
                export(&back, None).unwrap();
            }
        }
    }
    assert!(read > 100, "only {read} damaged files were read");
}

#[test]
fn junk_style_definitions_and_orders_never_panic() {
    let page = json!({"id": "0:1", "type": "CANVAS", "name": "P", "explicitVariableModes": {"c": 5, "": "m", "x": null},
        "children": [{"id": "1:2", "type": "FRAME", "name": "R", "styles": {"fill": "1:9", "text": 4},
            "fills": [{"type": "SOLID", "color": {"r": 1, "g": 0, "b": 0, "a": 1}, "boundVariables": {"color": {"type": "VARIABLE_ALIAS", "id": "v"}}},
                      {"type": "GRADIENT_LINEAR", "gradientStops": [{"position": 0, "color": {"r": 0, "g": 0, "b": 0, "a": 1}, "boundVariables": {"color": 7}},
                                                                    {"boundVariables": {"color": {"type": "VARIABLE_ALIAS", "id": "v"}}}]}],
            "effects": [{"type": "DROP_SHADOW", "boundVariables": {"radius": {"type": "VARIABLE_ALIAS", "id": "n"}, "nope": 1, "color": []}}],
            "layoutGrids": [{"pattern": "GRID", "boundVariables": {"count": {"type": "VARIABLE_ALIAS", "id": "n"}, "offset": "x"}}]}]});
    let meta = json!({"variableCollections": {"c": {"id": "c", "name": "C", "modes": [{"modeId": "m", "name": "M"}]}},
        "variables": {"v": {"id": "v", "name": "V", "variableCollectionId": "c", "resolvedType": "COLOR", "valuesByMode": {"m": {"r": 1, "g": 1, "b": 1, "a": 1}}},
                      "n": {"id": "n", "name": "N", "variableCollectionId": "c", "resolvedType": "FLOAT", "valuesByMode": {"m": 4}}},
        "collectionOrder": [5, "c", "c", null, {"x": 1}], "variableOrder": "v"});
    let definitions = [
        json!([]),
        json!("styles"),
        json!([5, null, {}, {"id": ""}, {"id": "1:9"}, {"id": "1:9", "node": 5, "styleType": "FILL"}]),
        json!([{"id": "1:9", "styleType": "FILL", "node": {"fills": "red"}}, {"id": "1:9", "styleType": "TEXT", "node": {"style": []}}]),
        json!([{"id": "a", "styleType": "EFFECT", "node": {"effects": [1, {"type": "?"}]}}, {"id": "b", "styleType": "GRID", "node": {"layoutGrids": {}}},
               {"id": "c", "styleType": "TEXT", "node": {"type": "TEXT", "characters": 7, "style": {"fontSize": "big"}}}, {"id": "d", "styleType": "NOPE", "node": {}}]),
        Value::Array((0..20_000).map(|i| json!({"id": format!("s{i}"), "styleType": "FILL", "node": {"fills": []}})).collect()),
    ];
    for d in definitions {
        let file = json!({"name": "x", "document": {"id": "0:0", "type": "DOCUMENT", "children": [page.clone()]}, "meta": meta.clone(), "styleDefinitions": d});
        let (doc, _) = crate::rest::import(&file, &|_| None).unwrap();
        assert!(doc.styles.len() <= 10_001);
        // The bound paint, stop, effect and grid fields come across: on the layer, or (the fill it
        // takes from a shared style) on that style.
        let r = doc.nodes().find(|n| n.name == "R").unwrap();
        let mut keys: Vec<&str> = r.bound.keys().map(String::as_str).collect();
        keys.extend(doc.styles.iter().filter(|s| s.id == "1:9").flat_map(|s| s.bound.keys().map(String::as_str)));
        keys.sort_unstable();
        assert_eq!(keys, ["effects/0/radius", "fills/0/color", "layoutGrids/0/count"]);
        export(&doc, None).unwrap();
    }
}

/// Local only (`FIGCRAFT_FIG_SAMPLES`): each sample's variables, modes, bindings, styles and style
/// links come back the same after an export and another import.
#[test]
fn local_samples_keep_their_variables_and_styles() {
    for p in crate::fig::tests::samples() {
        let bytes = std::fs::read(&p).unwrap();
        let (mut a, _) = import(&bytes, "sample").unwrap();
        link(&mut a);
        let (out, warnings) = export(&a, None).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
        let (mut b, _) = import(&out, "sample").unwrap_or_else(|e| panic!("{}: {e}", p.display()));
        assert!(!warnings.iter().any(|w| w.contains("variable") || w.contains("style")), "{}: {warnings:?}", p.display());
        by_name(&mut a);
        by_name(&mut b);
        assert_same(&a, &b, &p.display().to_string());
        assert_eq!(json!(a.variables), json!(b.variables), "{}", p.display());
        let styles = |d: &Document| d.styles.iter().map(|s| (s.name.clone(), s.kind.type_name())).collect::<Vec<_>>();
        assert_eq!(styles(&a), styles(&b), "{}", p.display());
    }
}

/// #2091 item 1, round trip: the Scale tool's result (radius 10 -> 15) must survive export and import.
#[test]
fn a_scaled_instance_keeps_its_radius_through_a_round_trip() {
    let (mut doc, insts) = sized();
    let main_box = doc.nodes().find(|n| n.name == "Box" && n.parent.is_some_and(|p| doc.node(p).unwrap().name == "Card")).unwrap().id;
    doc.node_mut(main_box).unwrap().corners.radii = [10.0; 4];
    let kid = doc.node(insts[2]).unwrap().children[0];
    doc.node_mut(kid).unwrap().corners.radii = [15.0; 4];
    let (bytes, _) = export(&doc, None).unwrap();
    let (back, _) = import(&bytes, "x").unwrap();
    let inst = back.nodes().find(|n| n.name == "Scaled").unwrap();
    let b = inst.children.iter().map(|c| back.node(*c).unwrap()).find(|n| n.name == "Box").unwrap();
    // The 40 px box at the instance's 1.5 scale. The exporter writes every scaled value of a layer
    // in a derived row, so there is no main-layer value left unwritten here to round-trip; the
    // scaling of values with no row stays covered by `scale_factor_tests`.
    assert_eq!((b.width, b.height), (60.0, 60.0));
    assert_eq!(b.corners.radii, [15.0; 4]);
}

/// Factors outside the importer's range use explicit values, not an ignored scale factor.
#[test]
fn exported_instance_scale_factors_stay_within_the_importers_range() {
    for (factor, written_factor) in [(0.0005, 1.0), (0.001, 0.001), (1.0, 1.0), (1000.0, 1000.0), (2000.0, 1.0)] {
        let (mut doc, insts) = sized();
        let ids: Vec<_> = std::iter::once(insts[2]).chain(doc.node(insts[2]).unwrap().children.clone()).collect();
        for id in ids {
            let n = doc.node(id).unwrap();
            let source = match n.kind {
                NodeKind::Instance { component, .. } => component,
                _ => n.source.unwrap(),
            };
            let src = doc.node(source).unwrap().clone();
            let n = doc.node_mut(id).unwrap();
            (n.width, n.height) = (src.width * factor, src.height * factor);
            n.stroke.weight = src.stroke.weight * factor;
            n.corners.radii = [10.0 * factor; 4];
            if id != insts[2] {
                let t = src.transform.translation();
                n.transform = Affine::translate((t.x * factor, t.y * factor));
            }
            if let NodeKind::Text(td) = &mut n.kind {
                td.style.font_size = src.kind.text().unwrap().style.font_size * factor;
            }
        }
        let nodes = written(&doc);
        assert_eq!(named(&nodes, "Scaled")["symbolData"]["uniformScaleFactor"], f64::from(written_factor as f32), "factor {factor}");
        let (bytes, _) = export(&doc, None).unwrap();
        let (back, _) = import(&bytes, "scale range").unwrap();
        let instance = back.nodes().find(|n| n.name == "Scaled").unwrap();
        let child = back.node(instance.children[0]).unwrap();
        assert!((child.width - 40.0 * factor).abs() < 1e-6 * factor.max(1.0), "factor {factor}: {}", child.width);
        assert!((child.corners.radii[0] - 10.0 * factor).abs() < 1e-6 * factor.max(1.0), "factor {factor}: {:?}", child.corners.radii);
    }
}

/// A scaled child may override its radius back to the unscaled main's value.
#[test]
fn a_scaled_instance_keeps_a_radius_reset_to_its_main_through_a_round_trip() {
    let (mut doc, insts) = sized();
    let main_box = doc.nodes().find(|n| n.name == "Box" && n.parent.is_some_and(|p| doc.node(p).unwrap().name == "Card")).unwrap().id;
    doc.node_mut(main_box).unwrap().corners.radii = [10.0; 4];
    let kid = doc.node(insts[2]).unwrap().children[0];
    doc.node_mut(kid).unwrap().corners.radii = [10.0; 4];
    let (bytes, _) = export(&doc, None).unwrap();
    let (back, _) = import(&bytes, "x").unwrap();
    let inst = back.nodes().find(|n| n.name == "Scaled").unwrap();
    let b = inst.children.iter().map(|c| back.node(*c).unwrap()).find(|n| n.name == "Box").unwrap();
    // Its geometry is still scaled; only the authored corner radius was reset.
    assert_eq!((b.width, b.height), (60.0, 60.0));
    assert_eq!(b.corners.radii, [10.0; 4]);
}

#[test]
fn a_scaled_instance_keeps_main_equal_layout_and_grid_lengths() {
    let (mut doc, insts) = sized();
    let main = doc.nodes().find(|n| n.name == "Card").unwrap().id;
    let boxes: Vec<_> = doc.nodes().filter(|n| n.name == "Box").map(|n| n.id).collect();
    for id in [main, insts[0], insts[1], insts[2]].into_iter().chain(boxes) {
        let n = doc.node_mut(id).unwrap();
        if n.name == "Box" {
            n.kind = NodeKind::Frame;
        }
        n.corners.radii = [4.0, 8.0, 12.0, 16.0];
        n.layout = Some(AutoLayout { gap: 8.0, cross_gap: 6.0, padding: [2.0, 4.0, 6.0, 8.0], ..AutoLayout::default() });
        n.grids = vec![LayoutGrid { kind: GridKind::Columns, count: 4, gutter: 8.0, ..LayoutGrid::default() }];
        n.child_layout.min_w = Some(20.0);
        n.child_layout.max_h = Some(200.0);
    }
    let nodes = written(&doc);
    assert_eq!(named(&nodes, "Scaled")["symbolData"]["uniformScaleFactor"], 1.5);
    same_after_round_trip(&doc, "scaled main-equal layout and grid lengths");
}

#[test]
fn a_scaled_instance_keeps_main_equal_stroke_and_effect_lengths() {
    let (mut doc, insts) = sized();
    let child = doc.node(insts[2]).unwrap().children[0];
    let source = doc.node(child).unwrap().source.unwrap();
    for id in [source, child] {
        let n = doc.node_mut(id).unwrap();
        n.corners.radii = [2.0, 4.0, 6.0, 8.0];
        n.stroke.dashes = vec![4.0, 2.0];
        n.effects = vec![Effect {
            kind: EffectKind::DropShadow(Shadow {
                color: Color::new(0.0, 0.0, 0.0, 0.25),
                offset: (2.0, 4.0),
                radius: 8.0,
                spread: 2.0,
                blend: BlendMode::Normal,
                show_behind: false,
            }),
            visible: true,
        }];
    }
    let nodes = written(&doc);
    assert_eq!(named(&nodes, "Scaled")["symbolData"]["uniformScaleFactor"], 1.5);
    same_after_round_trip(&doc, "scaled main-equal stroke and effect lengths");
}

#[test]
fn a_scaled_instance_keeps_main_equal_text_lengths_and_runs() {
    let (mut doc, insts) = sized();
    let child = doc.node(insts[2]).unwrap().children[1];
    let source = doc.node(child).unwrap().source.unwrap();
    for id in [source, child] {
        let NodeKind::Text(td) = &mut doc.node_mut(id).unwrap().kind else { panic!("text fixture") };
        td.style.font_size = 16.0;
        td.style.line_height = LineHeight::Pixels(24.0);
        td.style.letter_spacing = LetterSpacing::Pixels(2.0);
        td.paragraph_spacing = 6.0;
        td.paragraph_indent = 4.0;
        td.runs = vec![StyleRun { start: 0, end: 2, style: TextStyle { font_size: 20.0, ..td.style.clone() } }];
    }
    let nodes = written(&doc);
    assert_eq!(named(&nodes, "Scaled")["symbolData"]["uniformScaleFactor"], 1.5);
    same_after_round_trip(&doc, "scaled main-equal text lengths and runs");
}

#[test]
fn a_scaled_instance_keeps_a_main_equal_text_length_above_its_shared_style() {
    let (mut doc, insts) = sized();
    let child = doc.node(insts[2]).unwrap().children[1];
    let source = doc.node(child).unwrap().source.unwrap();
    let base = TextStyle { font_size: 12.0, line_height: LineHeight::Pixels(24.0), ..TextStyle::default() };
    doc.styles.push(Style {
        id: "label-style".into(),
        name: "Label style".into(),
        description: String::new(),
        kind: StyleKind::Text { style: base.clone(), paragraph: Default::default() },
        bound: Default::default(),
    });
    for id in [source, child] {
        let n = doc.node_mut(id).unwrap();
        n.styles.text = Some("label-style".into());
        let NodeKind::Text(td) = &mut n.kind else { panic!("text fixture") };
        td.style = base.clone();
        if id == child {
            td.style.line_height = LineHeight::Pixels(36.0);
        }
    }
    let nodes = written(&doc);
    assert_eq!(named(&nodes, "Scaled")["symbolData"]["uniformScaleFactor"], 1.5);
    same_after_round_trip(&doc, "one text length reset above an inherited shared style");
}

#[test]
fn a_scaled_instance_keeps_reset_lists_above_a_changed_style_link() {
    for (scaled, value) in [false, true].into_iter().flat_map(|scaled| [Some(10.0), Some(20.0), Some(15.0), None].map(|value| (scaled, value))) {
        let (mut doc, insts) = sized();
        let inst = insts[if scaled { 2 } else { 0 }];
        let child = doc.node(inst).unwrap().children[0];
        let source = doc.node(child).unwrap().source.unwrap();
        let boxes: Vec<_> = doc.nodes().filter(|n| n.name == "Box").map(|n| n.id).collect();
        for id in boxes {
            doc.node_mut(id).unwrap().kind = NodeKind::Frame;
        }
        let effects = |radius| vec![Effect { kind: EffectKind::DropShadow(Shadow { radius, ..Shadow::default() }), visible: true }];
        let grids = |gutter| vec![LayoutGrid { kind: GridKind::Columns, count: 4, gutter, ..LayoutGrid::default() }];
        for (id, kind) in [
            ("effect-a", StyleKind::Effect { effects: effects(10.0) }),
            ("effect-b", StyleKind::Effect { effects: effects(20.0) }),
            ("grid-a", StyleKind::Grid { grids: grids(10.0) }),
            ("grid-b", StyleKind::Grid { grids: grids(20.0) }),
        ] {
            doc.styles.push(Style { id: id.into(), name: id.into(), description: String::new(), kind, bound: Default::default() });
        }
        for id in [source, child] {
            let n = doc.node_mut(id).unwrap();
            let value = if id == source { Some(10.0) } else { value };
            n.effects = value.map_or_else(Vec::new, effects);
            n.grids = value.map_or_else(Vec::new, grids);
            n.styles.effect = Some(if id == source { "effect-a" } else { "effect-b" }.into());
            n.styles.grid = Some(if id == source { "grid-a" } else { "grid-b" }.into());
        }
        let nodes = written(&doc);
        let name = if scaled { "Scaled" } else { "Same" };
        assert_eq!(named(&nodes, name)["symbolData"]["uniformScaleFactor"], if scaled { 1.5 } else { 1.0 });
        if value == Some(20.0) {
            let inst = named(&nodes, name);
            for rows in [&inst["symbolData"]["symbolOverrides"], &inst["derivedSymbolData"]] {
                assert!(
                    rows.as_array().into_iter().flatten().all(|row| row.get("effects").is_none() && row.get("layoutGrids").is_none()),
                    "values supplied by the new style remain linked, not overridden"
                );
            }
        }
        same_after_round_trip(&doc, "explicit list values above a changed style link");
    }
}

/// The checkbox toggles the imported variable before choosing its status branch.
#[test]
fn checkbox_variable_and_conditional_actions_round_trip() {
    use figcraft_doc::proto::{ConditionalBlock, Expr, ExprOp};

    let mut doc = Document::new("Checkbox");
    let page = doc.first_page().unwrap();
    doc.variables.collections.push(Collection {
        id: "demo".into(),
        name: "Demo".into(),
        modes: vec![Mode { id: "default".into(), name: "Default".into() }],
        extends: None,
    });
    doc.variables.variables = vec![
        var("checked", "checked", "demo", VariableType::Boolean, &[("default", VariableValue::Boolean(false))]),
        var("status", "status", "demo", VariableType::String, &[("default", VariableValue::String("Unchecked".into()))]),
    ];
    let frame = doc.create(page, NodeKind::Frame, "Checkbox demo", 0.0, 0.0, 320.0, 180.0).unwrap();
    let toggle = doc.create(frame, NodeKind::Frame, "Toggle checkbox", 24.0, 24.0, 44.0, 44.0).unwrap();
    let mark = doc.create(toggle, NodeKind::Rectangle, "Checked indicator", 12.0, 12.0, 20.0, 20.0).unwrap();
    let label = doc.create(frame, NodeKind::Text(TextData::new("Unchecked").into()), "Status", 84.0, 36.0, 120.0, 20.0).unwrap();
    doc.node_mut(mark).unwrap().bound.insert("visible".into(), "checked".into());
    doc.node_mut(label).unwrap().bound.insert("characters".into(), "status".into());
    let set_status = |value| Action::SetVariable { variable: "status".into(), value: json!(value), expr: None };
    doc.node_mut(toggle).unwrap().interactions.push(Interaction {
        trigger: Trigger::OnClick,
        actions: vec![
            Action::SetVariable { variable: "checked".into(), value: Value::Null, expr: Some(Expr::op(ExprOp::Not, vec![Expr::var("checked")])) },
            Action::Conditional {
                blocks: vec![
                    ConditionalBlock { condition: Some(Expr::var("checked")), actions: vec![set_status("Checked")] },
                    ConditionalBlock { condition: None, actions: vec![set_status("Unchecked")] },
                ],
            },
        ],
        transition: Transition::Instant,
        duration_ms: 300,
        easing: Easing::EaseOut,
        delay_ms: 0,
        bound: Default::default(),
    });

    let (bytes, warnings) = export(&doc, None).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    let (mut back, warnings) = import(&bytes, "Checkbox").unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    let toggle = back.nodes().find(|n| n.name == "Toggle checkbox").unwrap();
    let [interaction] = toggle.interactions.as_slice() else { panic!("missing checkbox interaction") };
    assert_eq!(interaction.trigger, Trigger::OnClick);
    let [Action::SetVariable { variable, expr: Some(expr), .. }, Action::Conditional { blocks }] = interaction.actions.as_slice() else {
        panic!("wrong action order: {:?}", interaction.actions);
    };
    let checked = back.nodes().find(|n| n.name == "Checked indicator").unwrap().bound["visible"].clone();
    let status = back.nodes().find(|n| n.name == "Status").unwrap().bound["characters"].clone();
    assert_eq!(variable, &checked);
    assert_eq!(expr, &Expr::op(ExprOp::Not, vec![Expr::var(&checked)]));
    assert_eq!(blocks.len(), 2);
    assert_eq!(blocks[0].condition, Some(Expr::var(&checked)));
    assert_eq!(blocks[1].condition, None);
    let (expr, blocks) = (expr.clone(), blocks.clone());
    let modes = BTreeMap::new();
    for (is_checked, expected) in [(true, "Checked"), (false, "Unchecked")] {
        let value = expr.eval(&back.variables, &modes).unwrap();
        assert_eq!(value, VariableValue::Boolean(is_checked));
        let checked = back.variables.variables.iter_mut().find(|v| v.id == checked).unwrap();
        *checked.values.values_mut().next().unwrap() = value;
        let branch = ConditionalBlock::choose(&blocks, &back.variables, &modes).unwrap();
        assert_eq!(branch, &[Action::SetVariable { variable: status.clone(), value: json!(expected), expr: None }]);
    }
}

/// An unrepresentable condition leaves other actions in the interaction intact.
#[test]
fn overdeep_conditional_is_omitted_without_losing_the_export() {
    use figcraft_doc::proto::{ConditionalBlock, Expr, ExprOp, MAX_EXPR_DEPTH};

    let mut doc = Document::new("Depth");
    let frame = doc.create(doc.first_page().unwrap(), NodeKind::Frame, "Trigger", 0.0, 0.0, 100.0, 100.0).unwrap();
    let condition = (0..MAX_EXPR_DEPTH).fold(Expr::Value(VariableValue::Boolean(true)), |inner, _| Expr::op(ExprOp::Not, vec![inner]));
    doc.node_mut(frame).unwrap().interactions.push(Interaction {
        trigger: Trigger::OnClick,
        actions: vec![
            Action::Conditional {
                blocks: vec![
                    ConditionalBlock { condition: Some(condition), actions: vec![Action::Back] },
                    ConditionalBlock { condition: None, actions: vec![Action::CloseOverlay] },
                ],
            },
            Action::Back,
        ],
        transition: Transition::Instant,
        duration_ms: 300,
        easing: Easing::EaseOut,
        delay_ms: 0,
        bound: Default::default(),
    });

    let (bytes, warnings) = export(&doc, None).unwrap();
    assert!(warnings.iter().any(|w| w.contains("nesting")), "{warnings:?}");
    let (back, _) = import(&bytes, "Depth").unwrap();
    let frame = back.nodes().find(|n| n.name == "Trigger").unwrap();
    assert_eq!(frame.interactions[0].actions, vec![Action::Back]);
}

/// The longest conditions with a variable-reference leaf survive at each tested nesting level.
#[test]
fn conditional_expression_depth_boundary_round_trips() {
    use figcraft_doc::proto::{ConditionalBlock, Expr, ExprOp};

    let conditional = |condition, action| Action::Conditional { blocks: vec![ConditionalBlock { condition, actions: vec![action] }] };
    let nested_action = |depth, operators, variable: String| {
        let flag = Expr::var(variable);
        let condition = (0..operators).fold(flag.clone(), |inner, _| Expr::op(ExprOp::Not, vec![inner]));
        (0..depth).fold(conditional(Some(condition), Action::Back), |inner, _| conditional(Some(flag.clone()), inner))
    };

    // The deepest alias is at Kiwi depth 8 + 2 × conditional depth + 3 × operator count.
    for (depth, operators) in [(0, 18), (1, 18), (15, 8)] {
        let mut doc = Document::new("Depth boundary");
        let page = doc.first_page().unwrap();
        doc.variables.collections.push(Collection {
            id: "demo".into(),
            name: "Demo".into(),
            modes: vec![Mode { id: "default".into(), name: "Default".into() }],
            extends: None,
        });
        doc.variables.variables.push(var("checked", "checked", "demo", VariableType::Boolean, &[("default", VariableValue::Boolean(true))]));
        let frame = doc.create(page, NodeKind::Frame, "Trigger", 0.0, 0.0, 100.0, 100.0).unwrap();
        doc.node_mut(frame).unwrap().interactions.push(Interaction {
            trigger: Trigger::OnClick,
            actions: vec![nested_action(depth, operators, "checked".into())],
            transition: Transition::Instant,
            duration_ms: 300,
            easing: Easing::EaseOut,
            delay_ms: 0,
            bound: Default::default(),
        });

        let (bytes, warnings) = export(&doc, None).unwrap();
        assert!(warnings.is_empty(), "export at conditional depth {depth}: {warnings:?}");
        let (back, warnings) = import(&bytes, "Depth boundary").unwrap();
        assert!(warnings.is_empty(), "import at conditional depth {depth}: {warnings:?}");
        let trigger = back.nodes().find(|node| node.name == "Trigger").unwrap();
        let checked = back.variables.variables.iter().find(|variable| variable.name == "checked").unwrap();
        assert_eq!(trigger.interactions[0].actions, [nested_action(depth, operators, checked.id.clone())], "conditional depth {depth}");
    }
}

#[test]
fn instance_override_conditions_respect_the_kiwi_depth_limit() {
    use figcraft_doc::proto::{ConditionalBlock, Expr, ExprOp};

    let (mut doc, [same, resized, _]) = sized();
    doc.variables.collections.push(Collection {
        id: "demo".into(),
        name: "Demo".into(),
        modes: vec![Mode { id: "default".into(), name: "Default".into() }],
        extends: None,
    });
    doc.variables.variables.push(var("checked", "checked", "demo", VariableType::Boolean, &[("default", VariableValue::Boolean(true))]));
    for (instance, operators) in [(same, 17), (resized, 18)] {
        let child = doc.node(instance).unwrap().children[0];
        let condition = (0..operators).fold(Expr::var("checked"), |inner, _| Expr::op(ExprOp::Not, vec![inner]));
        doc.node_mut(child).unwrap().interactions.push(Interaction {
            trigger: Trigger::OnClick,
            actions: vec![
                Action::Conditional {
                    blocks: vec![ConditionalBlock {
                        condition: Some(Expr::var("checked")),
                        actions: vec![Action::Conditional {
                            blocks: vec![ConditionalBlock { condition: Some(condition), actions: vec![Action::Back] }],
                        }],
                    }],
                },
                Action::Back,
            ],
            transition: Transition::Instant,
            duration_ms: 300,
            easing: Easing::EaseOut,
            delay_ms: 0,
            bound: Default::default(),
        });
    }

    let (_, warnings) = export(&doc, None).unwrap();
    assert!(warnings.iter().any(|w| w.contains("nesting")), "{warnings:?}");
    let nodes = written(&doc);
    for (name, expected) in [("Same", vec!["CONDITIONAL", "BACK"]), ("Resized", vec!["BACK"])] {
        let rows = named(&nodes, name)["symbolData"]["symbolOverrides"].as_array().unwrap();
        let actions = rows.iter().find_map(|row| row["prototypeInteractions"][0]["actions"].as_array()).unwrap();
        assert_eq!(actions.iter().map(|action| action["connectionType"].as_str().unwrap()).collect::<Vec<_>>(), expected);
    }
}

/// A glass pane's light, bend and reach, as the kit stores a notification (a small bend, a 1-unit
/// bevel) and a deep pane (the reach in the radius, the bend left at its default).
#[test]
fn glass_light_refraction_and_bevel_round_trip() {
    let mut doc = Document::new("Glass");
    let page = doc.first_page().unwrap();
    let notice = Glass { light_angle: 45.0, light_intensity: 0.6, refraction: 0.67, depth: 1.0, dispersion: 0.0, frost: 80.0, ..Glass::default() };
    let deep = Glass { light_angle: 0.0, light_intensity: 1.0, depth: 40.0, dispersion: 0.5, frost: 8.0, ..Glass::default() };
    add(&mut doc, page, NodeKind::Rectangle, "Notice", (0.0, 0.0), (80.0, 40.0), &|n| {
        n.effects = vec![Effect { kind: EffectKind::Glass(notice.clone()), visible: true }];
    });
    add(&mut doc, page, NodeKind::Rectangle, "Mode", (100.0, 0.0), (80.0, 40.0), &|n| {
        n.effects = vec![Effect { kind: EffectKind::Glass(deep.clone()), visible: true }];
    });
    let (bytes, warnings) = export(&doc, None).unwrap();
    assert!(warnings.iter().all(|w| !w.contains("frost")), "{warnings:?}");
    let (back, notes) = import(&bytes, "x").unwrap();
    assert!(notes.is_empty(), "{notes:?}");
    let glass = |name: &str| {
        let EffectKind::Glass(g) = &back.nodes().find(|n| n.name == name).unwrap().effects[0].kind else { panic!("{name}") };
        g.clone()
    };
    let (notice, mode) = (glass("Notice"), glass("Mode"));
    assert!((notice.light_angle - 45.0).abs() < 1e-3 && (notice.light_intensity - 0.6).abs() < 1e-3, "{notice:?}");
    assert!((notice.refraction - 0.67).abs() < 1e-3 && (notice.depth - 1.0).abs() < 1e-3 && notice.dispersion < 1e-3, "{notice:?}");
    assert!((notice.frost - 80.0).abs() < 1e-3, "{notice:?}");
    assert!((mode.depth - 40.0).abs() < 1e-3 && (mode.light_angle).abs() < 1e-3 && (mode.light_intensity - 1.0).abs() < 1e-3, "{mode:?}");
    assert!((mode.refraction - Glass::default().refraction).abs() < 1e-3 && (mode.dispersion - 0.5).abs() < 1e-3, "{mode:?}");
    assert!((mode.frost - 8.0).abs() < 1e-3, "{mode:?}");
}

fn component(doc: &mut Document, parent: NodeId, name: &str, at: (f64, f64), size: (f64, f64)) -> NodeId {
    add(doc, parent, NodeKind::Component { description: String::new(), props: BTreeMap::new(), prop_order: Vec::new() }, name, at, size, &|_| {})
}

fn nest_instance(doc: &mut Document, main: NodeId, parent: NodeId, name: &str, size: (f64, f64)) -> NodeId {
    let mut n = doc.node(main).unwrap().clone();
    let id = doc.alloc_id();
    n.id = id;
    n.kind = NodeKind::Instance { component: main, props: BTreeMap::new() };
    n.name = name.into();
    n.children.clear();
    n.parent = None;
    n.source = None;
    n.bound.clear();
    (n.width, n.height) = size;
    n.child_layout.absolute = true;
    n.constraints = Constraints { horizontal: HConstraint::LeftRight, vertical: VConstraint::TopBottom };
    doc.insert(n, parent, None).unwrap()
}

/// A Light/Dark `Mode` bound to a string variable, and a glass pane a bar stretches past the
/// variant, survive export. The dark mode's value is still the dark variant's name, and a bound
/// fill keeps its dark colour.
#[test]
fn a_mode_binding_and_a_stretched_pane_round_trip() {
    let mut doc = Document::new("Kit");
    let page = doc.first_page().unwrap();
    let mode = |id: &str, name: &str| Mode { id: id.into(), name: name.into() };
    doc.variables.collections = vec![Collection {
        id: "c-scheme".into(),
        name: "Color Scheme".into(),
        modes: vec![mode("m-light", "Light"), mode("m-dark", "Dark")],
        extends: None,
    }];
    doc.variables.variables = vec![
        var(
            "v-mode",
            "Mode",
            "c-scheme",
            VariableType::String,
            &[("m-light", VariableValue::String("Light".into())), ("m-dark", VariableValue::String("Dark".into()))],
        ),
        var(
            "v-bg",
            "Background",
            "c-scheme",
            VariableType::Color,
            &[("m-light", VariableValue::Color(Color::new(1.0, 1.0, 1.0, 1.0))), ("m-dark", VariableValue::Color(Color::new(0.11, 0.11, 0.12, 1.0)))],
        ),
    ];
    let light = component(&mut doc, page, "Mode=Light", (0.0, 0.0), (48.0, 48.0));
    let dark = component(&mut doc, page, "Mode=Dark", (60.0, 0.0), (48.0, 48.0));
    let set = doc.create(page, NodeKind::ComponentSet { description: String::new() }, "Glass", 0.0, 0.0, 120.0, 48.0).unwrap();
    doc.reparent(light, set, None).unwrap();
    doc.reparent(dark, set, None).unwrap();
    let bar = component(&mut doc, page, "Tab Bar", (0.0, 80.0), (200.0, 44.0));
    let pane = nest_instance(&mut doc, light, bar, "BG", (208.0, 52.0));
    doc.node_mut(pane).unwrap().bound.insert("componentProperties/Mode".into(), "v-mode".into());
    let screen = add(&mut doc, page, NodeKind::Frame, "Dark screen", (0.0, 200.0), (220.0, 80.0), &|n| {
        n.var_modes.insert("c-scheme".into(), "m-dark".into());
    });
    add(&mut doc, screen, NodeKind::Rectangle, "Fill", (0.0, 0.0), (220.0, 80.0), &|n| {
        n.fills = vec![solid(0.11, 0.11, 0.12)];
        n.bound.insert("fill".into(), "v-bg".into());
    });
    nest_instance(&mut doc, bar, screen, "Placed", (200.0, 44.0));

    let nodes = written(&doc);
    let bg = named(&nodes, "BG");
    let entry = &bg["variableConsumptionMap"]["entries"][0];
    assert_eq!(entry["variableField"], "VARIANT_PROPERTIES");
    assert_eq!(entry["variableData"]["value"]["expressionValue"]["expressionFunction"], "RESOLVE_VARIANT");
    assert_eq!(entry["variableData"]["value"]["expressionValue"]["expressionArguments"][0]["value"]["mapValue"]["values"][0]["key"], "Mode");

    let (back, notes) = import(&export(&doc, None).unwrap().0, "x").unwrap();
    assert!(notes.is_empty(), "{notes:?}");
    let mode_var = back.variables.variables.iter().find(|v| v.name == "Mode").unwrap();
    let scheme = back.variables.collections.iter().find(|c| c.name == "Color Scheme").unwrap();
    let dark_mode = scheme.modes.iter().find(|m| m.name == "Dark").unwrap();
    assert_eq!(mode_var.values.get(&dark_mode.id), Some(&VariableValue::String("Dark".into())));
    let bg_var = back.variables.variables.iter().find(|v| v.name == "Background").unwrap();
    let VariableValue::Color(c) = bg_var.values.get(&dark_mode.id).unwrap() else { panic!("dark background") };
    assert!(c.r < 0.2 && c.g < 0.2 && c.b < 0.2, "{c:?}");
    let bound = |name: &str| back.nodes().find(|n| n.name == name).unwrap().bound.get("componentProperties/Mode").cloned();
    assert_eq!(bound("BG").as_deref(), Some(mode_var.id.as_str()));
    let placed = back.nodes().find(|n| n.name == "Placed").unwrap();
    let nested = back
        .subtree(placed.id)
        .into_iter()
        .find(|id| back.node(*id).is_some_and(|n| n.bound.contains_key("componentProperties/Mode")))
        .expect("the placed bar keeps the Mode binding");
    let nested = back.node(nested).unwrap();
    assert!(nested.width > 150.0 && nested.height > 40.0, "the placed glass stays stretched, got {}×{}", nested.width, nested.height);
    let pane = back.nodes().find(|n| n.name == "BG").unwrap();
    assert!(pane.width > 150.0 && pane.height > 40.0, "the stretched glass stays, got {}×{}", pane.width, pane.height);
    let fill = back.nodes().find(|n| n.name == "Fill").unwrap();
    assert_eq!(fill.bound.get("fill").map(String::as_str), Some(bg_var.id.as_str()));
}
