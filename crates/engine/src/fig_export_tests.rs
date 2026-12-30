//! `.fig` export through `file.export {format: "fig"}`: files written by the command open again
//! with the same layers, linked instances and auto layout. The export's own round-trip tests
//! (generated documents, fuzzing) are in `figcraft_format::fig`; the local check here runs only
//! when `FIGCRAFT_FIG_SAMPLES` names a folder of `.fig` files.

use base64::Engine as _;
use figcraft_doc::{Document, NodeKind};
use serde_json::{Value, json};

use crate::{EngineError, Session};

fn id(v: &Value) -> u64 {
    v["id"].as_u64().unwrap()
}

fn temp(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("figcraft-fig-export-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

/// The layers depth-first: kind, name, position, size, text and fill count, and whether an
/// instance's layers are linked to its main's.
fn outline(doc: &Document) -> Vec<String> {
    doc.pages
        .iter()
        .flat_map(|p| doc.subtree(*p))
        .filter_map(|i| doc.node(i))
        .map(|n| {
            let t = n.transform.translation();
            let text = n.kind.text().map(|t| t.characters.clone()).unwrap_or_default();
            let inside = doc.ancestors(n.id).iter().any(|a| matches!(doc.node(*a).map(|x| &x.kind), Some(NodeKind::Instance { .. })));
            format!(
                "{} {:?} ({:.1}, {:.1}) {:.1}×{:.1} {text:?} fills {} linked {} layout {:?}",
                n.kind.type_name(),
                n.name,
                t.x,
                t.y,
                n.width,
                n.height,
                n.fills.len(),
                !inside || n.source.is_some(),
                n.layout.as_ref().map(|l| (l.mode, l.gap, l.padding))
            )
        })
        .collect()
}

/// Each layer's name, text and visibility, in layer order (what component properties set).
fn shown(doc: &Document) -> Vec<(String, String, bool)> {
    doc.pages
        .iter()
        .flat_map(|p| doc.subtree(*p))
        .filter_map(|i| doc.node(i))
        .map(|n| (n.name.clone(), n.kind.text().map(|t| t.characters.clone()).unwrap_or_default(), n.visible))
        .collect()
}

/// Each instance's name and component property values, in layer order.
fn instance_props(doc: &Document) -> Vec<String> {
    doc.pages
        .iter()
        .flat_map(|p| doc.subtree(*p))
        .filter_map(|i| doc.node(i))
        .filter_map(|n| match &n.kind {
            NodeKind::Instance { props, .. } => Some(format!("{} {props:?}", n.name)),
            _ => None,
        })
        .collect()
}

/// A small file: a frame with auto layout holding text and a rectangle, a component with a text
/// property and an instance of it setting the property, and a click from the frame to the
/// instance.
fn build(s: &mut Session) {
    let frame = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 200, "height": 100})).unwrap());
    s.execute("text.create", &json!({"text": "Hello 😀", "x": 10, "y": 10, "parent": frame})).unwrap();
    s.execute("shape.rectangle", &json!({"x": 10, "y": 40, "width": 50, "height": 20, "parent": frame})).unwrap();
    s.execute("layout.add", &json!({"ids": [frame], "direction": "vertical"})).unwrap();
    let card = id(&s.execute("frame.create", &json!({"x": 300, "y": 0, "width": 120, "height": 60})).unwrap());
    let label = id(&s.execute("text.create", &json!({"text": "Label", "x": 10, "y": 10, "parent": card})).unwrap());
    let comp = id(&s.execute("component.create", &json!({"ids": [card]})).unwrap());
    s.execute("component.addProperty", &json!({"id": comp, "name": "Title", "type": "text", "default": "Label", "layer": label})).unwrap();
    let inst = id(&s.execute("instance.create", &json!({"component": comp, "x": 300, "y": 200})).unwrap());
    s.execute("instance.setProperties", &json!({"ids": [inst], "properties": {"Title": "Changed"}})).unwrap();
    s.execute("proto.interaction.add", &json!({"id": frame, "dest": inst})).unwrap();
}

#[test]
fn exported_fig_files_open_with_the_same_layers() {
    let mut s = Session::new();
    build(&mut s);
    let path = temp("roundtrip.fig");
    let r = s.execute("file.export", &json!({"format": "fig", "path": path.to_string_lossy()})).unwrap();
    assert_eq!(r["format"], "fig");
    assert!(r["warnings"].is_array());
    let before = outline(s.doc().unwrap());
    let r = s.execute("file.open", &json!({"path": path.to_string_lossy()})).unwrap();
    assert!(r["warnings"].is_array());
    let doc = s.doc().unwrap();
    assert_eq!(outline(doc), before);
    let inst = doc.nodes().find(|n| matches!(n.kind, NodeKind::Instance { .. })).unwrap();
    assert!(inst.children.iter().all(|c| doc.node(*c).is_some_and(|c| c.source.is_some())));
    assert_eq!(doc.nodes().filter(|n| !n.interactions.is_empty()).count(), 1);
    let _ = std::fs::remove_file(&path);
}

/// #2045: a file started from a template and edited, saved as `.fig`, opens again with the edits,
/// text typed into instances included, rather than as the template.
#[test]
fn edited_template_saved_as_fig_opens_with_the_edits() {
    let mut s = Session::empty();
    s.execute("file.newFromTemplate", &json!({"template": "mobile-app"})).unwrap();
    let texts: Vec<u64> = {
        let doc = s.doc().unwrap();
        doc.pages.iter().flat_map(|p| doc.subtree(*p)).filter(|i| doc.node(*i).is_some_and(|n| n.kind.text().is_some())).map(|i| i.0).collect()
    };
    for (k, t) in texts.iter().enumerate() {
        s.execute("node.set", &json!({"id": t, "props": {"characters": format!("Edited {k}")}})).unwrap();
    }
    let before = outline(s.doc().unwrap());
    let props = instance_props(s.doc().unwrap());
    let path = temp("edited-template.fig");
    s.execute("file.saveAs", &json!({"path": path.to_string_lossy()})).unwrap();
    let mut reopened = Session::empty();
    reopened.execute("file.open", &json!({"path": path.to_string_lossy()})).unwrap();
    assert_eq!(outline(reopened.doc().unwrap()), before);
    // The edits are the layers', not new property values, and they stay when an instance is rebuilt.
    assert_eq!(instance_props(reopened.doc().unwrap()), props);
    let mut rebuilt = reopened.doc().unwrap().clone();
    let insts: Vec<_> = rebuilt.nodes().filter(|n| matches!(n.kind, NodeKind::Instance { .. })).map(|n| n.id).collect();
    for i in insts {
        crate::components::sync_instance(&mut rebuilt, i);
    }
    assert_eq!(shown(&rebuilt), shown(s.doc().unwrap()));
    let _ = std::fs::remove_file(&path);
}

/// #2045: a text bound to a property of a component nested in another (a Button's label inside a
/// Toolbar) and then edited directly in a Toolbar instance keeps the edit through a `.fig` save,
/// open and rebuild; the Toolbar instance left alone keeps the value the Toolbar main gives.
#[test]
fn an_edited_text_in_a_nested_instance_survives_a_fig_round_trip() {
    let mut s = Session::empty();
    s.execute("file.new", &json!({})).unwrap();
    let card = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 120, "height": 60})).unwrap());
    let label = id(&s.execute("text.create", &json!({"text": "Label", "x": 10, "y": 10, "parent": card})).unwrap());
    let button = id(&s.execute("component.create", &json!({"ids": [card]})).unwrap());
    s.execute("component.addProperty", &json!({"id": button, "name": "Title", "type": "text", "default": "Label", "layer": label})).unwrap();
    let bar = id(&s.execute("frame.create", &json!({"x": 0, "y": 200, "width": 200, "height": 100})).unwrap());
    let nested = id(&s.execute("instance.create", &json!({"component": button, "x": 10, "y": 210, "parent": bar})).unwrap());
    s.execute("instance.setProperties", &json!({"ids": [nested], "properties": {"Title": "Save"}})).unwrap();
    let toolbar = id(&s.execute("component.create", &json!({"ids": [bar]})).unwrap());
    let edited = id(&s.execute("instance.create", &json!({"component": toolbar, "x": 300, "y": 200})).unwrap());
    s.execute("instance.create", &json!({"component": toolbar, "x": 300, "y": 400})).unwrap();
    let text = {
        let doc = s.doc().unwrap();
        doc.subtree(figcraft_doc::NodeId(edited)).into_iter().find(|i| doc.node(*i).is_some_and(|n| n.kind.text().is_some())).unwrap().0
    };
    s.execute("node.set", &json!({"id": text, "props": {"characters": "Edited"}})).unwrap();
    let texts = |doc: &Document| -> Vec<String> {
        doc.nodes().filter_map(|n| n.kind.text().map(|t| t.characters.clone())).collect::<std::collections::BTreeSet<_>>().into_iter().collect()
    };
    assert_eq!(texts(s.doc().unwrap()), ["Edited", "Label", "Save"]);
    let before = shown(s.doc().unwrap());
    let path = temp("nested-edit.fig");
    s.execute("file.saveAs", &json!({"path": path.to_string_lossy()})).unwrap();
    let mut reopened = Session::empty();
    reopened.execute("file.open", &json!({"path": path.to_string_lossy()})).unwrap();
    assert_eq!(shown(reopened.doc().unwrap()), before);
    let mut rebuilt = reopened.doc().unwrap().clone();
    let insts: Vec<_> =
        rebuilt.nodes().filter(|n| matches!(n.kind, NodeKind::Instance { .. })).map(|n| (rebuilt.ancestors(n.id).len(), n.id)).collect();
    for (_, i) in insts {
        crate::components::sync_instance(&mut rebuilt, i);
    }
    assert_eq!(shown(&rebuilt), before);
    let _ = std::fs::remove_file(&path);
}

/// #4339: a Button inside a Row instance selects its own icon. The shapes are built here
/// so a stale layer name cannot hide a swap back to the default.
#[test]
fn a_nested_icon_property_survives_a_fig_round_trip() {
    nested_icon_round_trip(true);
}

/// A direct swap overrides the bound icon on this layer, leaving the property alone.
#[test]
fn a_direct_swap_of_a_bound_icon_survives_a_fig_round_trip() {
    nested_icon_round_trip(false);
}

fn nested_icon_round_trip(set_property: bool) {
    let mut s = Session::empty();
    s.execute("file.new", &json!({})).unwrap();
    let mut component = |name: &str, children: Value| {
        id(&s.execute("node.create", &json!({"type": "component", "name": name, "width": 24, "height": 24, "children": children})).unwrap())
    };
    let square = component("Square", json!([{"type": "rectangle", "width": 16, "height": 16}]));
    let circle = component("Circle", json!([{"type": "ellipse", "width": 16, "height": 16}]));
    let button = component("Button", json!([]));
    let row = component("Row", json!([]));
    let toolbar = component("Toolbar", json!([]));
    let icon = id(&s.execute("instance.create", &json!({"component": square, "parent": button})).unwrap());
    s.execute("component.addProperty", &json!({"id": button, "layer": icon, "name": "Icon", "type": "instanceSwap", "default": square})).unwrap();
    s.execute("instance.create", &json!({"component": button, "parent": row})).unwrap();
    let placed = id(&s.execute("instance.create", &json!({"component": row, "parent": toolbar})).unwrap());
    let nested = s.doc().unwrap().node(figcraft_doc::NodeId(placed)).unwrap().children[0];
    if set_property {
        s.execute("instance.setProperties", &json!({"ids": [nested.0], "properties": {"Icon": circle}})).unwrap();
    } else {
        let icon = s.doc().unwrap().node(nested).unwrap().children[0];
        s.execute("instance.swap", &json!({"ids": [icon.0], "component": circle})).unwrap();
    }

    // In a copy of the toolbar, hide only the shape inside the chosen icon.
    let copy = id(&s.execute("instance.create", &json!({"component": toolbar})).unwrap());
    let doc = s.doc().unwrap();
    let glyph = doc.subtree(figcraft_doc::NodeId(copy)).into_iter().find(|i| matches!(doc.node(*i).unwrap().kind, NodeKind::Ellipse { .. })).unwrap();
    s.execute("node.set", &json!({"ids": [glyph.0], "props": {"visible": false}})).unwrap();

    let check = |doc: &Document| {
        let main = |name: &str| doc.nodes().find(|n| n.name == name && matches!(n.kind, NodeKind::Component { .. })).unwrap();
        let toolbar = main("Toolbar");
        let copy = doc.nodes().find(|n| matches!(n.kind, NodeKind::Instance { component, .. } if component == toolbar.id)).unwrap();
        let child = |n: &figcraft_doc::Node| doc.node(n.children[0]).unwrap();
        for (row, expected, visible) in
            [(main("Row"), main("Square"), true), (child(toolbar), main("Circle"), true), (child(copy), main("Circle"), false)]
        {
            let button = child(row);
            let NodeKind::Instance { props, .. } = &button.kind else { panic!("expected a button instance") };
            let selected = if set_property { expected } else { main("Square") };
            assert_eq!(props["Icon"], selected.id.0);
            let icon = child(button);
            assert!(matches!(icon.kind, NodeKind::Instance { component, .. } if component == expected.id));
            assert_eq!(child(icon).kind.type_name(), child(expected).kind.type_name());
            assert_eq!(child(icon).visible, visible);
        }
        copy.id
    };
    check(s.doc().unwrap());
    let (bytes, warnings) = figcraft_format::fig::export(s.doc().unwrap(), None).unwrap();
    let mut reopened = crate::cmd::file::load_fig(&bytes, "nested-icon").unwrap().unwrap().doc;
    let copy = check(&reopened);
    assert!(warnings.is_empty(), "{warnings:?}");
    crate::components::sync_instance(&mut reopened, copy);
    check(&reopened);
}

/// #2045: only a `.fig` file marks an instance layer without its main's binding as edited. A REST
/// API file that doesn't list an instance layer's bindings opens with the layer still following
/// the instance's property.
#[test]
fn a_rest_file_without_instance_layer_bindings_keeps_them_following_properties() {
    let at = |x: f64, y: f64| json!([[1, 0, x], [0, 1, y]]);
    let label = |id: &str, s: &str| {
        json!({"id": id, "name": "Label", "type": "TEXT", "characters": s, "style": {"fontSize": 14},
               "relativeTransform": at(10.0, 10.0), "size": {"x": 60, "y": 20}})
    };
    let mut main_label = label("1:2", "Button");
    main_label["componentPropertyReferences"] = json!({"characters": "Label#1:3"});
    let file = json!({"name": "Rest", "document": {"id": "0:0", "type": "DOCUMENT", "children": [{"id": "0:1", "name": "Page", "type": "CANVAS", "children": [
        {"id": "1:1", "name": "Button", "type": "COMPONENT", "relativeTransform": at(0.0, 0.0), "size": {"x": 80, "y": 40},
         "componentPropertyDefinitions": {"Label#1:3": {"type": "TEXT", "defaultValue": "Button"}}, "children": [main_label]},
        {"id": "2:1", "name": "Go", "type": "INSTANCE", "componentId": "1:1", "relativeTransform": at(0.0, 100.0), "size": {"x": 80, "y": 40},
         "componentProperties": {"Label#1:3": {"type": "TEXT", "value": "Go"}}, "children": [label("I2:1;1:2", "Go")]}
    ]}]}, "components": {"1:1": {"key": "key-button", "name": "Button"}}});
    let mut s = Session::empty();
    let data = base64::engine::general_purpose::STANDARD.encode(file.to_string());
    s.execute("file.open", &json!({"data": data, "name": "rest.json"})).unwrap();
    let (inst, prop) = {
        let doc = s.doc().unwrap();
        let i = doc.nodes().find(|n| n.name == "Go").unwrap();
        let NodeKind::Instance { props, .. } = &i.kind else { panic!("Go is not an instance") };
        (i.id, props.keys().next().unwrap().clone())
    };
    let shown = |s: &Session| {
        let doc = s.doc().unwrap();
        doc.subtree(inst)
            .into_iter()
            .filter_map(|i| doc.node(i))
            .find(|n| n.name == "Label")
            .map(|n| (n.kind.text().unwrap().characters.clone(), n.overrides.contains("characters")))
    };
    assert_eq!(shown(&s), Some(("Go".into(), false)));
    s.execute("instance.setProperties", &json!({"ids": [inst.0], "properties": {prop: "Stop"}})).unwrap();
    assert_eq!(shown(&s), Some(("Stop".into(), false)));
}

#[test]
fn fig_export_without_a_path_returns_the_file() {
    let mut s = Session::new();
    build(&mut s);
    let r = s.execute("file.export", &json!({"format": "FIG"})).unwrap();
    let bytes = base64::engine::general_purpose::STANDARD.decode(r["data"].as_str().unwrap()).unwrap();
    assert!(figcraft_format::fig::is_fig(&bytes));
    let (doc, _) = crate::cmd::file::load_bytes(&bytes, "x.fig").unwrap();
    assert_eq!(outline(&doc), outline(s.doc().unwrap()));
    // A path ending in .fig picks the format.
    let path = temp("by-extension.fig");
    let r = s.execute("file.export", &json!({"path": path.to_string_lossy()})).unwrap();
    assert_eq!(r["format"], "fig");
    let _ = std::fs::remove_file(&path);
}

#[test]
fn fig_export_survives_junk_params() {
    let junk = [
        json!({"format": "fig", "path": [5]}),
        json!({"format": "fig", "path": ""}),
        json!({"format": "fig", "path": "\u{0}/x.fig"}),
        json!({"format": "fig", "ids": ["x"], "scale": "NaN", "size": {"by": 1}}),
        json!({"format": ["fig"]}),
        json!({"path": "nowhere/../\u{0}.fig"}),
    ];
    for j in &junk {
        let mut s = Session::new();
        build(&mut s);
        if let Err(EngineError::Internal { cmd, msg }) = s.execute("file.export", j) {
            panic!("{cmd} panicked on {j}: {msg}");
        }
    }
    // A failed write leaves no temporary file behind.
    assert!(!std::path::Path::new(".tmp-figcraft").exists());
    // An empty document exports too.
    let mut s = Session::new();
    assert!(s.execute("file.export", &json!({"format": "fig"})).is_ok());
}

/// Local only (`FIGCRAFT_FIG_SAMPLES`): each sample opened, exported and opened again has the
/// same layers, with its instances linked.
#[test]
fn local_samples_export_and_open_again() {
    let Some(dir) = std::env::var_os("FIGCRAFT_FIG_SAMPLES") else { return };
    let Ok(dir) = std::fs::read_dir(dir) else { return };
    for p in dir.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "fig")) {
        let mut s = Session::new();
        s.execute("file.open", &json!({"path": p.to_string_lossy()})).unwrap();
        let before = outline(s.doc().unwrap());
        let out = temp(&format!("again-{}", p.file_name().unwrap().to_string_lossy()));
        s.execute("file.export", &json!({"format": "fig", "path": out.to_string_lossy()})).unwrap();
        s.execute("file.open", &json!({"path": out.to_string_lossy()})).unwrap();
        assert_eq!(outline(s.doc().unwrap()), before, "{}", p.display());
        let _ = std::fs::remove_file(&out);
    }
}
