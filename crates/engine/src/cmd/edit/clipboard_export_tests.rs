//! The clipboard HTML a copy writes for design apps (#1917): the metadata and canvas spans Figma
//! reads, the hidden helper page that carries instance mains, and the round trip back through
//! FigCraft's own design paste.

use figcraft_doc::{NodeId, NodeKind};
use serde_json::{Value, json};

use super::clipboard::clipboard_design_document;
use super::{CLIP_CLOSE, CLIP_OPEN, clipboard_design_html, design_clipboard_buffer, design_clipboard_html, design_clipboard_metadata};
use crate::Session;
use crate::params::id_of;

fn run(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

fn id(s: &mut Session, cmd: &str, p: Value) -> NodeId {
    id_of(&run(s, cmd, p)["id"]).unwrap()
}

fn ids(v: &Value) -> Vec<NodeId> {
    v["ids"].as_array().unwrap().iter().map(|x| id_of(x).unwrap()).collect()
}

fn clipboard_html(s: &Session) -> Option<String> {
    clipboard_design_html(s)
}

#[test]
fn copy_builds_native_figma_html_that_pastes_back_its_layers() {
    let mut s = Session::new();
    let frame = id(&mut s, "frame.create", json!({"x": 40, "y": 60, "width": 220, "height": 120, "name": "Card"}));
    let _badge = id(&mut s, "shape.rectangle", json!({"x": 10, "y": 10, "width": 40, "height": 20, "parent": frame, "name": "Badge"}));
    let _label = id(&mut s, "node.create", json!({"type": "text", "x": 10, "y": 50, "parent": frame, "name": "Label", "text": "Hello world"}));
    run(&mut s, "edit.copy", json!({"ids": [frame]}));

    let html = clipboard_design_html(&s).expect("a copy mirrors native design HTML");
    assert!(html.contains("data-metadata=\"<!--(figmeta)"), "{html:.200}");
    assert!(html.contains("(/figmeta)-->"), "metadata span closes");
    assert!(html.contains(CLIP_OPEN) && html.contains(CLIP_CLOSE), "canvas span present");
    assert!(html.contains("<p>Hello world</p>"), "the plain-text mirror rides along: {html:.200}");
    let meta = design_clipboard_metadata(&html).expect("metadata parses");
    assert!(meta.file.starts_with("figcraft"), "{}", meta.file);
    assert!(meta.images.is_empty());
    assert_eq!(meta.selected_nodes, ["1:2"]);
    let canvas = design_clipboard_buffer(&html).expect("the canvas is readable");
    assert!(canvas.starts_with(b"fig-kiwi"), "starts with the .fig canvas header");

    // Paste the HTML the way paste from another design app does: the copied layers come back whole.
    let mut p = Session::new();
    let out = run(&mut p, "edit.pasteDesignLayers", json!({"html": html}));
    assert!(out.get("warnings").is_none(), "no paste warnings: {out}");
    let pasted = ids(&out);
    assert_eq!(pasted.len(), 1);
    let doc = p.doc().unwrap();
    let card = doc.node(pasted[0]).unwrap();
    assert_eq!(card.name, "Card");
    assert_eq!((card.width, card.height), (220.0, 120.0));
    let children: Vec<&str> = card.children.iter().map(|c| doc.node(*c).unwrap().name.as_str()).collect();
    assert_eq!(children, ["Badge", "Label"]);
    let label = doc.node(card.children[1]).unwrap();
    assert_eq!(label.kind.text().expect("text layer").characters, "Hello world");
    let b = doc.world_bounds(pasted[0]).unwrap();
    assert_eq!((b.x0, b.y0), (40.0, 60.0), "the copy keeps its place");
}

#[test]
fn clipboard_component_copies_do_not_reuse_a_different_main() {
    let mut s = Session::new();
    let mut target = Session::new();
    let page = target.page().unwrap();
    let mut previous = None;
    for name in ["First main", "Second main"] {
        let frame = id(&mut s, "frame.create", json!({"name": name}));
        let main = id(&mut s, "component.create", json!({"ids": [frame]}));
        let instance = id(&mut s, "instance.create", json!({"component": main}));
        run(&mut s, "edit.copy", json!({"ids": [instance]}));
        let html = clipboard_html(&s).unwrap();
        let pasted = ids(&run(&mut target, "edit.pasteDesignLayers", json!({"html": html, "parent": page})));
        let doc = target.doc().unwrap();
        let NodeKind::Instance { component, .. } = doc.node(pasted[0]).unwrap().kind else { panic!("expected an instance") };
        assert_eq!(doc.node(component).unwrap().name, name);
        assert_ne!(previous.replace(component), Some(component));
    }
    assert_eq!(target.doc().unwrap().node(page).unwrap().children.len(), 2);
}

#[test]
fn clipboard_component_copy_handles_main_and_instance_selected_together() {
    let mut s = Session::new();
    let frame = id(&mut s, "frame.create", json!({"name": "Main"}));
    let main = id(&mut s, "component.create", json!({"ids": [frame]}));
    let instance = id(&mut s, "instance.create", json!({"component": main}));
    run(&mut s, "edit.copy", json!({"ids": [main, instance]}));
    let html = clipboard_html(&s).unwrap();
    let canvas = design_clipboard_buffer(&html).unwrap();
    let (doc, _) = figcraft_format::fig::try_import_pasted(&canvas, "Clipboard").unwrap().unwrap();
    let tops = &doc.node(doc.first_page().unwrap()).unwrap().children;
    assert_eq!(tops.len(), 2);
    let pasted_main = tops.iter().filter_map(|&id| doc.node(id)).find(|n| matches!(n.kind, NodeKind::Component { .. })).unwrap();
    let pasted_instance = tops.iter().filter_map(|&id| doc.node(id)).find(|n| matches!(n.kind, NodeKind::Instance { .. })).unwrap();
    let selected = design_clipboard_metadata(&html).unwrap().selected_nodes;
    assert_eq!(selected.len(), tops.len());
    assert!(selected.contains(&pasted_main.plugin_data["fig.guid"]));
    assert!(matches!(pasted_instance.kind, NodeKind::Instance { component, .. } if component == pasted_main.id));
}

#[test]
fn clipboard_component_graph_keeps_nested_mains_and_instance_overrides() {
    let mut s = Session::new();
    let outer = id(&mut s, "frame.create", json!({"name": "Outer"}));
    let label = id(&mut s, "text.create", json!({"parent": outer, "text": "Original label"}));
    let inner = id(&mut s, "frame.create", json!({"name": "Inner"}));
    let inner = id(&mut s, "component.create", json!({"ids": [inner]}));
    id(&mut s, "instance.create", json!({"component": inner, "parent": outer}));
    let outer = id(&mut s, "component.create", json!({"ids": [outer]}));
    let inst = id(&mut s, "instance.create", json!({"component": outer, "x": 400, "y": 0}));
    let override_label =
        s.doc().unwrap().node(inst).unwrap().children.iter().find(|&&c| s.doc().unwrap().node(c).unwrap().source == Some(label)).copied().unwrap();
    run(&mut s, "text.set", json!({"id": override_label, "characters": "Edited label"}));

    for selection in [vec![inst], vec![outer, inst]] {
        run(&mut s, "edit.copy", json!({"ids": selection}));
        let canvas = design_clipboard_buffer(&clipboard_html(&s).unwrap()).unwrap();
        let (back, _) = figcraft_format::fig::try_import_pasted(&canvas, "Clipboard").unwrap().unwrap();
        let tops = &back.node(back.first_page().unwrap()).unwrap().children;
        assert_eq!(tops.len(), selection.len());
        let instance = tops.iter().filter_map(|&i| back.node(i)).find(|n| matches!(n.kind, NodeKind::Instance { .. })).unwrap();
        let NodeKind::Instance { component, .. } = instance.kind else { panic!("expected an instance") };
        let main = back.node(component).unwrap();
        assert_eq!(main.name, "Outer");
        assert_eq!(back.is_remote(component), selection.len() == 1);
        assert!(
            main.children
                .iter()
                .filter_map(|&i| back.node(i))
                .any(|n| matches!(n.kind, NodeKind::Instance { component, .. } if back.node(component).is_some_and(|c| c.name == "Inner")))
        );
        let edited = instance.children.iter().filter_map(|&i| back.node(i)).find(|n| n.kind.text().is_some()).unwrap();
        assert_eq!(edited.kind.text().unwrap().characters, "Edited label");
        assert!(main.children.contains(&edited.source.unwrap()));
    }
}

#[test]
fn clipboard_carries_style_bindings_aliases_and_source_colour_profile() {
    use figcraft_doc::{VariableValue, color::ColorProfile};

    let mut s = Session::new();
    s.doc_mut().unwrap().color_profile = ColorProfile::DisplayP3;
    let outer = id(&mut s, "frame.create", json!({"name": "Main"}));
    let swatch = id(&mut s, "shape.rectangle", json!({"parent": outer, "name": "Swatch"}));
    run(&mut s, "variable.createCollection", json!({"name": "Palette"}));
    run(&mut s, "variable.createCollection", json!({"name": "Theme", "modes": ["Light", "Dark"]}));
    for (collection, name, value) in
        [("Palette", "Base", json!("#dd4500")), ("Theme", "Alias", json!({"alias": "Base"})), ("Theme", "Unused", json!("#333333"))]
    {
        run(&mut s, "variable.create", json!({"collection": collection, "name": name, "type": "color", "value": value}));
    }
    run(&mut s, "variable.setMode", json!({"collection": "Theme", "mode": "Dark", "ids": [outer]}));
    let style = run(&mut s, "style.create", json!({"type": "paint", "name": "Brand", "from": swatch}))["id"].as_str().unwrap().to_owned();
    run(&mut s, "style.bind", json!({"style": style, "field": "fill", "variable": "Alias"}));
    run(&mut s, "style.apply", json!({"style": style, "id": swatch}));
    let vector = id(&mut s, "vector.create", json!({"parent": outer, "points": [[0, 0], [40, 0], [0, 40]], "closed": true, "name": "Region"}));
    let linked = id(&mut s, "vector.create", json!({"parent": outer, "points": [[0, 0], [40, 0], [0, 40]], "closed": true, "name": "Styled region"}));
    let paint =
        run(&mut s, "style.create", json!({"type": "paint", "name": "Region paint", "value": ["#000000"]}))["id"].as_str().unwrap().to_owned();
    run(&mut s, "variable.create", json!({"collection": "Palette", "name": "Tint", "type": "color", "value": "#ee7700"}));
    let tint = s.doc().unwrap().variables.get("Tint").unwrap().id.clone();
    let doc = s.doc_mut().unwrap();
    let NodeKind::Vector { network } = &mut doc.get_mut(vector).unwrap().kind else { panic!("expected a vector") };
    network.regions[0].fills = Some(vec![figcraft_color::Paint::solid(figcraft_color::Color::BLACK)]);
    network.regions[0].bound.insert("fills/0/color".into(), tint);
    let NodeKind::Vector { network } = &mut doc.get_mut(linked).unwrap().kind else { panic!("expected a vector") };
    network.regions[0].fills = Some(vec![figcraft_color::Paint::solid(figcraft_color::Color::BLACK)]);
    network.regions[0].fill_style = Some(paint);
    let main = id(&mut s, "component.create", json!({"ids": [outer]}));
    let instance = id(&mut s, "instance.create", json!({"component": main}));
    run(&mut s, "edit.copy", json!({"ids": [instance]}));

    assert_eq!(clipboard_design_document(&s).unwrap().0.color_profile, ColorProfile::DisplayP3);

    let canvas = design_clipboard_buffer(&clipboard_html(&s).unwrap()).unwrap();
    let (back, _) = figcraft_format::fig::try_import_pasted(&canvas, "Clipboard").unwrap().unwrap();
    let base = back.variables.variables.iter().find(|v| v.name == "Base").unwrap();
    let alias = back.variables.variables.iter().find(|v| v.name == "Alias").unwrap();
    assert_ne!(base.collection, alias.collection);
    assert!(alias.values.values().any(|v| v == &VariableValue::Alias(base.id.clone())));
    assert!(!back.variables.variables.iter().any(|v| v.name == "Unused"));
    let dark = back.variables.collection("Theme").unwrap().modes.iter().find(|m| m.name == "Dark").unwrap();
    assert!(back.nodes().any(|n| back.is_remote(n.id) && n.var_modes.get(&alias.collection) == Some(&dark.id)));
    let brand = back.styles.iter().find(|st| st.name == "Brand").unwrap();
    assert!(brand.bound.values().any(|v| v == &alias.id));
    let swatch = back.nodes().find(|n| n.name == "Swatch" && back.is_remote(n.id)).unwrap();
    assert_eq!(swatch.styles.fill.as_deref(), Some(brand.id.as_str()));
    let tint = back.variables.variables.iter().find(|v| v.name == "Tint").unwrap();
    let vector = back.nodes().find(|n| n.name == "Region" && back.is_remote(n.id)).unwrap();
    let NodeKind::Vector { network } = &vector.kind else { panic!("expected a vector") };
    assert_eq!(network.regions[0].bound.get("fills/0/color"), Some(&tint.id));
    let styled = back.nodes().find(|n| n.name == "Styled region" && back.is_remote(n.id)).unwrap();
    let (_, region) = styled.linked_regions().next().expect("the region stays linked");
    assert_eq!(back.style(region.fill_style.as_deref().unwrap()).unwrap().name, "Region paint");
}

#[test]
fn clipboard_keeps_supported_prototype_variable_actions() {
    let mut s = Session::new();
    let rect = id(&mut s, "shape.rectangle", json!({"name": "Action target"}));
    run(&mut s, "variable.createCollection", json!({"name": "State"}));
    let variable = run(&mut s, "variable.create", json!({"collection": "State", "name": "Count", "type": "number", "value": 0}))["id"]
        .as_str()
        .unwrap()
        .to_owned();
    run(&mut s, "variable.createCollection", json!({"name": "Theme", "modes": ["Light", "Dark"]}));
    run(
        &mut s,
        "proto.interaction.add",
        json!({"id": rect, "trigger": {"type": "onClick"}, "actions": [
            {"type": "setVariable", "variable": variable, "value": 5},
            {"type": "setVariableMode", "collection": "Theme", "mode": "Dark"}
        ]}),
    );
    run(&mut s, "edit.copy", json!({"ids": [rect]}));
    assert!(clipboard_design_html(&s).is_some(), "prototype action variables do not disable native HTML copy");
    let html = clipboard_html(&s).unwrap();
    let canvas = design_clipboard_buffer(&html).unwrap();
    let (doc, _) = figcraft_format::fig::try_import_pasted(&canvas, "Clipboard").unwrap().unwrap();
    let copied = doc.nodes().find(|n| n.name == "Action target").unwrap();
    assert_eq!(copied.interactions.len(), 1, "interaction: {:?}", copied.interactions);
    use figcraft_doc::proto::Action;
    let [Action::SetVariable { variable, value, .. }, Action::SetVariableMode { collection, mode }] = &copied.interactions[0].actions[..] else {
        panic!("unexpected actions: {:?}", copied.interactions[0].actions);
    };
    assert_eq!(value.as_f64(), Some(5.0));
    assert!(doc.variables.get_by_id(variable).is_some(), "localized variable exists");
    let theme = doc.variables.collection("Theme").unwrap();
    assert_eq!(collection, &theme.id);
    assert_eq!(theme.mode_by_id(mode).unwrap().name, "Dark");

    run(&mut s, "variable.bind", json!({"ids": [rect], "field": "width", "variable": "Count"}));
    run(&mut s, "edit.copy", json!({"ids": [rect]}));
    assert!(clipboard_design_html(&s).is_some(), "a bound single-mode variable still copies as editable HTML");
}

#[test]
fn clipboard_keeps_visible_solid_colors_and_inherited_modes() {
    let mut s = Session::new();
    let frame = id(&mut s, "frame.create", json!({}));
    let child = id(&mut s, "shape.rectangle", json!({"parent": frame, "name": "Swatch"}));
    run(&mut s, "variable.createCollection", json!({"name": "Theme", "modes": ["Light", "Dark"]}));
    run(&mut s, "variable.create", json!({"collection": "Theme", "name": "Tint", "type": "color", "value": "#dd4500"}));
    run(&mut s, "variable.set", json!({"variable": "Tint", "mode": "Dark", "value": "#333333"}));
    run(&mut s, "variable.bind", json!({"ids": [child], "field": "fill", "variable": "Tint"}));
    run(&mut s, "variable.bind", json!({"ids": [child], "field": "stroke", "variable": "Tint"}));
    run(&mut s, "variable.setMode", json!({"collection": "Theme", "mode": "Dark", "ids": [frame]}));
    run(&mut s, "edit.copy", json!({"ids": [child]}));

    assert!(clipboard_design_html(&s).is_some(), "multi-mode variables keep the copy editable on desktop");
    let canvas = design_clipboard_buffer(&clipboard_html(&s).unwrap()).unwrap();
    let (back, _) = figcraft_format::fig::try_import_pasted(&canvas, "Clipboard").unwrap().unwrap();
    let theme = back.variables.collection("Theme").unwrap();
    let dark = theme.modes.iter().find(|m| m.name == "Dark").unwrap();
    let swatch = back.nodes().find(|n| n.name == "Swatch").unwrap();
    assert_eq!(swatch.var_modes.get(&theme.id), Some(&dark.id));
    let source = s.doc().unwrap().node(child).unwrap();
    assert_eq!(swatch.fills, source.fills);
    assert_eq!(swatch.strokes, source.strokes);
    assert!(!source.bound.is_empty());
    assert!(swatch.bound.is_empty(), "clipboard paint colors travel as literals");

    let pasted = ids(&run(&mut s, "edit.paste", json!({"parent": frame})));
    assert_eq!(s.doc().unwrap().node(pasted[0]).unwrap().bound.len(), 2, "same-app paste keeps the color bindings");
}

#[test]
fn clipboard_helpers_keep_only_their_explicit_modes() {
    let mut s = Session::new();
    let frame = id(&mut s, "frame.create", json!({}));
    let main = id(&mut s, "frame.create", json!({"parent": frame}));
    let main = id(&mut s, "component.create", json!({"ids": [main]}));
    let instance = id(&mut s, "instance.create", json!({"component": main}));
    run(&mut s, "variable.createCollection", json!({"name": "Theme", "modes": ["Light", "Dark"]}));
    run(&mut s, "variable.create", json!({"collection": "Theme", "name": "Tint", "type": "color", "value": "#dd4500"}));
    run(&mut s, "variable.bind", json!({"ids": [main], "field": "fill", "variable": "Tint"}));
    run(&mut s, "variable.setMode", json!({"collection": "Theme", "mode": "Dark", "ids": [frame]}));

    run(&mut s, "edit.copy", json!({"ids": [instance]}));
    let (scratch, top) = clipboard_design_document(&s).unwrap();
    let NodeKind::Instance { component, .. } = scratch.node(top[0]).unwrap().kind else { panic!("expected an instance") };
    assert!(!s.doc().unwrap().modes_for(main).is_empty(), "source main inherits its frame's mode");
    assert!(scratch.modes_for(top[0]).is_empty(), "copied instance does not inherit the main's former parent mode");
    assert!(scratch.node(component).unwrap().var_modes.is_empty());
}

#[test]
fn clipboard_falls_back_to_svg_for_visible_pattern_paints() {
    let mut s = Session::new();
    let tile = id(&mut s, "shape.rectangle", json!({"width": 10, "height": 10}));
    let target = id(&mut s, "shape.rectangle", json!({"width": 60, "height": 60}));
    let mut paint = figcraft_color::Paint::pattern(tile.0);
    for visible in [false, true] {
        paint.visible = visible;
        s.doc_mut().unwrap().node_mut(target).unwrap().fills = vec![paint.clone()];
        run(&mut s, "edit.copy", json!({"ids": [target]}));
        assert_eq!(clipboard_html(&s).is_some(), !visible);
    }
    let svg = crate::cmd::file::copy_svg(s.doc().unwrap(), &[target]).unwrap();
    assert!(svg.contains("<pattern"), "SVG carries the pattern that native HTML cannot");
}

#[test]
fn clipboard_html_keeps_instance_mains_editable() {
    let mut s = Session::new();
    let tile = id(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 120, "height": 60, "name": "Tile"}));
    let _dot = id(&mut s, "shape.rectangle", json!({"x": 12, "y": 12, "width": 20, "height": 20, "parent": tile, "name": "Dot"}));
    let main = id(&mut s, "component.create", json!({"ids": [tile]}));
    let outer = id(&mut s, "frame.create", json!({"x": 200, "y": 120, "width": 200, "height": 120, "name": "Outer"}));
    let _inst = id(&mut s, "instance.create", json!({"component": main, "parent": outer, "x": 10, "y": 10}));
    run(&mut s, "edit.copy", json!({"ids": [outer]}));

    let html = clipboard_design_html(&s).expect("copying an instance stays editable on desktop");
    let mut p = Session::new();
    let out = run(&mut p, "edit.pasteDesignLayers", json!({"html": html}));
    assert!(out.get("warnings").is_none(), "no paste warnings: {out}");
    let pasted = ids(&out);
    assert_eq!(pasted.len(), 1);
    let doc = p.doc().unwrap();
    let frame = doc.node(pasted[0]).unwrap();
    assert_eq!(frame.name, "Outer");
    let child = frame.children.iter().map(|c| doc.node(*c).unwrap()).find(|n| matches!(n.kind, NodeKind::Instance { .. })).expect("pasted instance");
    let NodeKind::Instance { component, .. } = child.kind else { panic!("expected an instance") };
    let main = doc.node(component).expect("main came along");
    assert_eq!(main.name, "Tile");
    assert!(matches!(main.kind, NodeKind::Component { .. }));
}

#[test]
fn clipboard_html_embeds_image_fills_for_independent_sessions() {
    use base64::Engine as _;
    let bytes = {
        let img = image::RgbaImage::from_pixel(3, 2, image::Rgba([12, 34, 56, 255]));
        let mut out = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
        out
    };
    let data = base64::engine::general_purpose::STANDARD.encode(&bytes);
    let mut s = Session::new();
    let placed = id(&mut s, "image.place", json!({"data": data, "x": 0, "y": 0, "width": 60, "height": 40, "name": "Photo"}));
    run(&mut s, "edit.copy", json!({"ids": [placed]}));

    let html = clipboard_design_html(&s).expect("an image fill copies as editable HTML");
    let mut p = Session::new();
    let out = run(&mut p, "edit.pasteDesignLayers", json!({"html": html}));
    assert!(out.get("missingImages").is_none(), "the image traveled with the canvas: {out}");
    assert!(out.get("warnings").is_none(), "no paste warnings: {out}");
    let pasted = ids(&out);
    let doc = p.doc().unwrap();
    let photo = doc.node(pasted[0]).unwrap();
    assert_eq!(photo.name, "Photo");
    let figcraft_doc::color::PaintKind::Image(img) = &photo.fills[0].kind else { panic!("expected an image fill") };
    let image = doc.images.get(&img.image).expect("image bytes restored");
    assert_eq!(image.bytes().as_deref().map(Vec::as_slice), Some(bytes.as_slice()));
}

#[test]
fn design_clipboard_html_escapes_the_alt_text_and_refuses_an_empty_copy() {
    let mut s = Session::new();
    assert_eq!(clipboard_design_html(&s), None, "nothing copied: no HTML");
    let shape = id(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 10, "height": 10, "name": "Box"}));
    let doc = s.doc().unwrap();
    assert_eq!(design_clipboard_html(doc, &[], "text"), None, "no layers: no canvas");
    let html = design_clipboard_html(doc, &[shape], "a < b & \"c\"").expect("a canvas for the layer");
    assert!(html.contains("<p>a &lt; b &amp; \"c\"</p>"), "{html:.200}");
    assert!(design_clipboard_buffer(&html).is_some());
    assert!(design_clipboard_metadata(&html).is_some_and(|m| m.file.starts_with("figcraft")));
    // The metadata and canvas spans are base64 inside HTML comments, not raw canvas bytes.
    assert!(html.contains("data-buffer=\"<!--"));
    assert!(!html.contains("fig-kiwi"));
}
