use figcraft_color::Paint;
use figcraft_doc::NodeId;
use figcraft_engine::{
    Session,
    selection_colors::{self, SelectionColor, collect},
};
use serde_json::{Value, json};

fn run(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap()
}
fn rectangle(s: &mut Session, color: &str) -> NodeId {
    NodeId(run(s, "shape.rectangle", json!({"width":40,"height":40,"props":{"fill":color}}))["id"].as_u64().unwrap())
}
fn group(s: &Session, ids: &[NodeId], hex: &str) -> SelectionColor {
    collect(s.doc().unwrap(), ids).into_iter().find(|g| g.paint.solid_color().is_some_and(|c| c.to_hex() == hex)).unwrap()
}
fn fill(s: &Session, id: NodeId) -> String {
    s.doc().unwrap().node(id).unwrap().fills[0].solid_color().unwrap().to_hex()
}

#[test]
fn aggregate_descendants_deduplicate_roots_and_ignore_images_and_hidden_paints() {
    let mut s = Session::new();
    let a = rectangle(&mut s, "#ff0000");
    let b = rectangle(&mut s, "#00ff00");
    run(&mut s, "stroke.add", json!({"id":b,"color":"#ff0000"}));
    let parent = NodeId(run(&mut s, "object.group", json!({"ids":[a,b]}))["id"].as_u64().unwrap());
    let colors = collect(s.doc().unwrap(), &[parent, a]);
    assert_eq!(colors.len(), 2);
    assert_eq!(group(&s, &[parent, a], "FF0000").targets.len(), 2);
    run(&mut s, "fill.add", json!({"id":a,"paint":Paint::image("synthetic",figcraft_color::ImageScaleMode::Fill)}));
    run(&mut s, "fill.add", json!({"id":a,"paint":{"type":"solid","color":"#0000ff","visible":false}}));
    assert_eq!(collect(s.doc().unwrap(), &[parent]).len(), 2);
    run(&mut s, "select.set", json!({"ids":[parent]}));
    assert_eq!(run(&mut s, "selection.colors", json!({}))["colors"].as_array().unwrap().len(), 2);
}

#[test]
fn editing_only_matching_slots_is_one_undo_step_and_keeps_selection() {
    let mut s = Session::new();
    let a = rectangle(&mut s, "#ff0000");
    let b = rectangle(&mut s, "#0000ff");
    let c = rectangle(&mut s, "#00ff00");
    run(&mut s, "stroke.add", json!({"id":b,"color":"#ff0000"}));
    run(&mut s, "select.set", json!({"ids":[a,b]}));
    let red = group(&s, &[a, b], "FF0000");
    let before = s.undo_depth();
    run(&mut s, "selection.setPaint", json!({"targets":red.targets,"paint":"#ffff00"}));
    assert_eq!(fill(&s, a), "FFFF00");
    assert_eq!(fill(&s, b), "0000FF");
    assert_eq!(fill(&s, c), "00FF00");
    assert_eq!(s.doc().unwrap().node(b).unwrap().strokes[0].solid_color().unwrap().to_hex(), "FFFF00");
    assert_eq!(s.selection(), vec![a, b]);
    assert_eq!(s.undo_depth().0, before.0 + 1);
    s.undo().unwrap();
    assert_eq!(fill(&s, a), "FF0000");
    s.redo().unwrap();
    assert_eq!(fill(&s, a), "FFFF00");
}

#[test]
fn live_picker_targets_do_not_expand_when_colors_merge() {
    let mut s = Session::new();
    let a = rectangle(&mut s, "#ff0000");
    let b = rectangle(&mut s, "#0000ff");
    let red = group(&s, &[a, b], "FF0000");
    let before = s.undo_depth();
    s.begin_interaction("Color").unwrap();
    for hex in ["#0000ff", "#00ff00"] {
        run(&mut s, "selection.setPaint", json!({"targets":red.targets,"paint":hex}));
    }
    s.commit_interaction().unwrap();
    assert_eq!(fill(&s, a), "00FF00");
    assert_eq!(fill(&s, b), "0000FF");
    assert_eq!(s.undo_depth().0, before.0 + 1);
    s.undo().unwrap();
    assert_eq!(fill(&s, a), "FF0000");
}

#[test]
fn text_range_colors_use_character_offsets_and_preserve_typography() {
    let mut s = Session::new();
    let id = NodeId(run(&mut s, "text.create", json!({"text":"Яab","props":{"fill":"#ff0000"}}))["id"].as_u64().unwrap());
    run(&mut s, "text.style", json!({"id":id,"start":1,"end":2,"fontSize":30,"textFills":["#0000ff"]}));
    let blue = group(&s, &[id], "0000FF");
    assert_eq!(blue.targets[0].range, Some((1, 2)));
    run(&mut s, "selection.setPaint", json!({"targets":blue.targets,"paint":"#00ff00"}));
    let n = s.doc().unwrap().node(id).unwrap();
    let t = n.kind.text().unwrap();
    assert_eq!(t.characters, "Яab");
    assert_eq!(t.style_at(1).font_size, 30.0);
    assert_eq!(t.style_at(1).fills.as_ref().unwrap()[0].solid_color().unwrap().to_hex(), "00FF00");
    assert_eq!(t.style_at(0).fills.as_deref().unwrap_or(&n.fills)[0].solid_color().unwrap().to_hex(), "FF0000");
    assert_eq!(t.style_at(2).fills.as_deref().unwrap_or(&n.fills)[0].solid_color().unwrap().to_hex(), "FF0000");
}

#[test]
fn selecting_color_selects_its_unique_owners_without_document_history() {
    let mut s = Session::new();
    let a = rectangle(&mut s, "#ff0000");
    let b = rectangle(&mut s, "#0000ff");
    run(&mut s, "stroke.add", json!({"id":a,"color":"#ff0000"}));
    let red = group(&s, &[a, b], "FF0000");
    let before = s.undo_depth();
    run(&mut s, "selection.selectColor", json!({"targets":red.targets}));
    assert_eq!(s.selection(), vec![a]);
    assert_eq!(s.undo_depth(), before);
}

#[test]
fn applying_color_styles_links_matching_fill_and_stroke_lists_only() {
    let mut s = Session::new();
    let a = rectangle(&mut s, "#ff0000");
    let b = rectangle(&mut s, "#0000ff");
    run(&mut s, "stroke.add", json!({"id":b,"color":"#ff0000"}));
    let red = group(&s, &[a, b], "FF0000");
    let style = run(&mut s, "style.create", json!({"type":"paint","name":"Brand","value":"#00ff00"}))["id"].clone();
    let before = s.undo_depth();
    run(&mut s, "selection.applyColorStyle", json!({"targets":red.targets,"style":style}));
    assert_eq!(fill(&s, a), "00FF00");
    assert_eq!(fill(&s, b), "0000FF");
    assert_eq!(s.doc().unwrap().node(a).unwrap().styles.fill.as_deref(), style.as_str());
    assert_eq!(s.doc().unwrap().node(b).unwrap().styles.stroke.as_deref(), style.as_str());
    assert_eq!(s.undo_depth().0, before.0 + 1);
    run(&mut s, "style.update", json!({"style":style,"value":"#ffff00"}));
    assert_eq!(fill(&s, a), "FFFF00");
    assert_eq!(fill(&s, b), "0000FF");
}

#[test]
fn explicit_color_detaches_its_binding_but_keeps_other_bindings() {
    let mut s = Session::new();
    let a = rectangle(&mut s, "#ff0000");
    run(&mut s, "variable.createCollection", json!({"name":"Theme"}));
    let v = run(&mut s, "variable.create", json!({"collection":"Theme","name":"Brand","type":"color","value":"#ff0000"}))["id"].clone();
    run(&mut s, "variable.bind", json!({"id":a,"field":"fill","variable":v}));
    let red = group(&s, &[a], "FF0000");
    run(&mut s, "selection.setPaint", json!({"targets":red.targets,"paint":"#0000ff"}));
    assert_eq!(fill(&s, a), "0000FF");
    assert!(s.doc().unwrap().node(a).unwrap().bound.is_empty());
    s.undo().unwrap();
    assert_eq!(fill(&s, a), "FF0000");
    assert!(!s.doc().unwrap().node(a).unwrap().bound.is_empty());
}

#[test]
fn invalid_or_stale_targets_roll_back_atomically() {
    let mut s = Session::new();
    let a = rectangle(&mut s, "#ff0000");
    let mut red = group(&s, &[a], "FF0000");
    let mut bad = red.targets[0].clone();
    bad.index = 999;
    red.targets.push(bad);
    let before = s.undo_depth();
    assert!(s.execute("selection.setPaint", &json!({"targets":red.targets,"paint":"#0000ff"})).is_err());
    assert_eq!(fill(&s, a), "FF0000");
    assert_eq!(s.undo_depth(), before);
    for command in [
        "selection.setPaint",
        "selection.selectColor",
        "selection.applyColorStyle",
        "selection.bindColorVariable",
        "selection.detachColor",
        "selection.createColorStyle",
    ] {
        for params in [json!({}), json!({"targets":[]}), json!({"targets":[{"id":a,"fills":true,"index":0,"range":[0,1]}]})] {
            assert!(s.execute(command, &params).is_err());
        }
    }
}

#[test]
fn equal_resolved_colors_from_different_styles_or_variables_stay_separate() {
    let mut s = Session::new();
    let a = rectangle(&mut s, "#ff0000");
    let b = rectangle(&mut s, "#ff0000");
    let c = rectangle(&mut s, "#ff0000");
    let style = run(&mut s, "style.create", json!({"type":"paint","name":"Brand","value":"#ff0000"}))["id"].clone();
    run(&mut s, "style.apply", json!({"id":a,"style":style,"target":"fill"}));
    run(&mut s, "variable.createCollection", json!({"name":"Theme"}));
    let variable = run(&mut s, "variable.create", json!({"collection":"Theme","name":"Accent","type":"color","value":"#ff0000"}))["id"].clone();
    run(&mut s, "variable.bind", json!({"id":b,"field":"fill","variable":variable}));
    let colors = collect(s.doc().unwrap(), &[a, b, c]);
    assert_eq!(colors.len(), 3);
    assert_eq!(colors[0].style.as_deref(), style.as_str());
    assert_eq!(colors[1].variable.as_deref(), variable.as_str());
    assert!(colors[2].style.is_none() && colors[2].variable.is_none());
}

#[test]
fn gradients_and_multiple_paints_are_edited_without_replacing_other_slots() {
    use figcraft_color::{Color, Gradient, GradientKind};
    let mut s = Session::new();
    let a = rectangle(&mut s, "#ff0000");
    let paint = Paint::gradient(Gradient::default_for(GradientKind::Linear, Color::BLACK));
    run(&mut s, "fill.add", json!({"id":a,"paint":paint}));
    let colors = collect(s.doc().unwrap(), &[a]);
    assert_eq!(colors.len(), 2);
    let gradient = colors.iter().find(|g| g.paint == paint).unwrap();
    run(&mut s, "selection.setPaint", json!({"targets":gradient.targets,"paint":"#00ff00"}));
    let paints = &s.doc().unwrap().node(a).unwrap().fills;
    assert_eq!(paints.len(), 2);
    assert_eq!(paints[0].solid_color().unwrap().to_hex(), "FF0000");
    assert_eq!(paints[1].solid_color().unwrap().to_hex(), "00FF00");
}

#[test]
fn masks_and_boolean_operands_are_not_selection_colors() {
    let mut s = Session::new();
    let a = rectangle(&mut s, "#ff0000");
    let b = rectangle(&mut s, "#00ff00");
    let boolean = NodeId(run(&mut s, "bool.union", json!({"ids":[a,b]}))["id"].as_u64().unwrap());
    run(&mut s, "fill.set", json!({"id":boolean,"color":"#0000ff"}));
    let colors = collect(s.doc().unwrap(), &[boolean]);
    assert_eq!(colors.len(), 1);
    assert_eq!(colors[0].paint.solid_color().unwrap().to_hex(), "0000FF");
    s.doc_mut().unwrap().get_mut(boolean).unwrap().is_mask = true;
    assert!(collect(s.doc().unwrap(), &[boolean]).is_empty());
}

#[test]
fn range_edit_keeps_a_node_binding_that_other_characters_inherit() {
    let mut s = Session::new();
    let id = NodeId(run(&mut s, "text.create", json!({"text":"abc","props":{"fill":"#ff0000"}}))["id"].as_u64().unwrap());
    run(&mut s, "variable.createCollection", json!({"name":"Theme"}));
    let v = run(&mut s, "variable.create", json!({"collection":"Theme","name":"Brand","type":"color","value":"#ff0000"}))["id"].clone();
    run(&mut s, "variable.bind", json!({"id":id,"field":"fill","variable":v}));
    run(&mut s, "text.style", json!({"id":id,"start":1,"end":2,"textFills":["#0000ff"]}));
    let blue = group(&s, &[id], "0000FF");
    run(&mut s, "selection.setPaint", json!({"targets":blue.targets,"paint":"#00ff00"}));
    assert!(!s.doc().unwrap().node(id).unwrap().bound.is_empty());
    assert_eq!(fill(&s, id), "FF0000");
    assert_eq!(
        s.doc().unwrap().node(id).unwrap().kind.text().unwrap().style_at(1).fills.as_ref().unwrap()[0].solid_color().unwrap().to_hex(),
        "00FF00"
    );
}

#[test]
fn selection_color_edits_respect_read_only_version_previews() {
    let mut s = Session::new();
    let a = rectangle(&mut s, "#ff0000");
    run(&mut s, "file.saveVersion", json!({"name":"Before"}));
    run(&mut s, "version.preview", json!({"index":0}));
    let red = group(&s, &[a], "FF0000");
    let before = s.undo_depth();
    assert!(s.execute("selection.setPaint", &json!({"targets":red.targets,"paint":"#0000ff"})).is_err());
    assert_eq!(fill(&s, a), "FF0000");
    assert_eq!(s.undo_depth(), before);
}

#[test]
fn opacity_edits_keep_the_color_variable_binding() {
    let mut s = Session::new();
    let a = rectangle(&mut s, "#ff0000");
    run(&mut s, "variable.createCollection", json!({"name":"Theme"}));
    let v = run(&mut s, "variable.create", json!({"collection":"Theme","name":"Brand","type":"color","value":"#ff0000"}))["id"].clone();
    run(&mut s, "variable.bind", json!({"id":a,"field":"fill","variable":v}));
    let mut red = group(&s, &[a], "FF0000");
    red.paint.opacity = 0.5;
    run(&mut s, "selection.setPaint", json!({"targets":red.targets,"paint":red.paint}));
    let n = s.doc().unwrap().node(a).unwrap();
    assert_eq!(n.fills[0].opacity, 0.5);
    assert!(!n.bound.is_empty());
}

#[test]
fn whole_text_fill_keeps_a_color_style_link() {
    let mut s = Session::new();
    let id = NodeId(run(&mut s, "text.create", json!({"text":"Text","props":{"fill":"#ff0000"}}))["id"].as_u64().unwrap());
    let red = group(&s, &[id], "FF0000");
    assert_eq!(red.targets[0].range, None);
    let style = run(&mut s, "style.create", json!({"type":"paint","name":"Brand","value":"#0000ff"}))["id"].clone();
    run(&mut s, "selection.applyColorStyle", json!({"targets":red.targets,"style":style}));
    assert_eq!(s.doc().unwrap().node(id).unwrap().styles.fill.as_deref(), style.as_str());
    run(&mut s, "style.update", json!({"style":style,"value":"#00ff00"}));
    assert_eq!(fill(&s, id), "00FF00");
}

fn theme_variable(s: &mut Session, name: &str, hex: &str) -> Value {
    if s.doc().unwrap().variables.collection("Theme").is_none() {
        run(s, "variable.createCollection", json!({"name":"Theme"}));
    }
    run(s, "variable.create", json!({"collection":"Theme","name":name,"type":"color","value":hex}))["id"].clone()
}

#[test]
fn applying_a_color_variable_binds_matching_fill_and_stroke_slots_only() {
    let mut s = Session::new();
    let a = rectangle(&mut s, "#ff0000");
    let b = rectangle(&mut s, "#0000ff");
    run(&mut s, "stroke.add", json!({"id":b,"color":"#ff0000"}));
    let v = theme_variable(&mut s, "Brand", "#00ff00");
    let red = group(&s, &[a, b], "FF0000");
    let before = s.undo_depth();
    run(&mut s, "selection.bindColorVariable", json!({"targets":red.targets,"variable":"Brand"}));
    assert_eq!(fill(&s, a), "00FF00");
    assert_eq!(fill(&s, b), "0000FF");
    assert_eq!(s.doc().unwrap().node(b).unwrap().strokes[0].solid_color().unwrap().to_hex(), "00FF00");
    assert_eq!(s.doc().unwrap().node(a).unwrap().bound.get("fills/0/color").map(String::as_str), v.as_str());
    assert_eq!(s.doc().unwrap().node(b).unwrap().bound.get("strokes/0/color").map(String::as_str), v.as_str());
    assert_eq!(s.undo_depth().0, before.0 + 1);
    run(&mut s, "variable.set", json!({"variable":v,"value":"#ffff00"}));
    assert_eq!(fill(&s, a), "FFFF00");
    assert_eq!(fill(&s, b), "0000FF");
    let bound = collect(s.doc().unwrap(), &[a, b]).into_iter().find(|g| g.variable.is_some()).unwrap();
    assert_eq!(bound.targets.len(), 2);
    s.undo().unwrap();
    s.undo().unwrap();
    assert_eq!(fill(&s, a), "FF0000");
    assert!(s.doc().unwrap().node(a).unwrap().bound.is_empty());
}

#[test]
fn a_color_variable_replaces_a_style_link_and_an_earlier_binding() {
    let mut s = Session::new();
    let a = rectangle(&mut s, "#ff0000");
    let b = rectangle(&mut s, "#ff0000");
    let style = run(&mut s, "style.create", json!({"type":"paint","name":"Brand","value":"#ff0000"}))["id"].clone();
    run(&mut s, "style.apply", json!({"id":a,"style":style,"target":"fill"}));
    let old = theme_variable(&mut s, "Old", "#ff0000");
    run(&mut s, "variable.bind", json!({"id":b,"field":"fill","variable":old}));
    let new = theme_variable(&mut s, "New", "#0000ff");
    let targets: Vec<_> = collect(s.doc().unwrap(), &[a, b]).into_iter().flat_map(|g| g.targets).collect();
    run(&mut s, "selection.bindColorVariable", json!({"targets":targets,"variable":new}));
    for id in [a, b] {
        let n = s.doc().unwrap().node(id).unwrap();
        assert!(n.styles.fill.is_none());
        assert_eq!(n.bound.len(), 1, "one binding for the slot: {:?}", n.bound);
        assert_eq!(n.bound.values().next().map(String::as_str), new.as_str());
        assert_eq!(fill(&s, id), "0000FF");
    }
    assert_eq!(collect(s.doc().unwrap(), &[a, b]).len(), 1);
}

#[test]
fn a_color_variable_on_a_text_range_with_its_own_fills_takes_its_value() {
    let mut s = Session::new();
    let id = NodeId(run(&mut s, "text.create", json!({"text":"abc","props":{"fill":"#ff0000"}}))["id"].as_u64().unwrap());
    run(&mut s, "text.style", json!({"id":id,"start":1,"end":2,"fontSize":30,"textFills":["#0000ff"]}));
    theme_variable(&mut s, "Brand", "#00ff0080");
    let blue = group(&s, &[id], "0000FF");
    run(&mut s, "selection.bindColorVariable", json!({"targets":blue.targets,"variable":"Brand"}));
    let n = s.doc().unwrap().node(id).unwrap();
    let t = n.kind.text().unwrap();
    let paint = &t.style_at(1).fills.as_ref().unwrap()[0];
    assert_eq!(paint.solid_color().unwrap().to_css_hex(), "#00FF0080");
    assert_eq!(t.style_at(1).font_size, 30.0);
    assert!(n.bound.is_empty());
    assert_eq!(fill(&s, id), "FF0000");
}

#[test]
fn detaching_a_selection_color_keeps_its_value() {
    let mut s = Session::new();
    let a = rectangle(&mut s, "#ff0000");
    let b = rectangle(&mut s, "#ff0000");
    let c = rectangle(&mut s, "#0000ff");
    let style = run(&mut s, "style.create", json!({"type":"paint","name":"Brand","value":"#00ff00"}))["id"].clone();
    run(&mut s, "style.apply", json!({"id":a,"style":style,"target":"fill"}));
    let v = theme_variable(&mut s, "Accent", "#ffff0080");
    run(&mut s, "variable.bind", json!({"id":b,"field":"fill","variable":v}));
    run(&mut s, "variable.bind", json!({"id":c,"field":"fill","variable":v}));
    let colors = collect(s.doc().unwrap(), &[a, b]);
    assert_eq!(colors.len(), 2);
    let before = s.undo_depth();
    for g in &colors {
        run(&mut s, "selection.detachColor", json!({"targets":g.targets}));
    }
    assert_eq!(s.undo_depth().0, before.0 + 2);
    assert!(s.doc().unwrap().node(a).unwrap().styles.fill.is_none());
    assert!(s.doc().unwrap().node(b).unwrap().bound.is_empty());
    assert!(!s.doc().unwrap().node(c).unwrap().bound.is_empty());
    assert_eq!(fill(&s, a), "00FF00");
    assert_eq!(s.doc().unwrap().node(b).unwrap().fills[0].solid_color().unwrap().to_css_hex(), "#FFFF0080");
    run(&mut s, "variable.set", json!({"variable":v,"value":"#000000"}));
    assert_eq!(fill(&s, b), "FFFF00");
    assert!(collect(s.doc().unwrap(), &[a, b]).iter().all(|g| g.style.is_none() && g.variable.is_none()));
}

#[test]
fn color_variables_refuse_gradients_other_types_and_unknown_names() {
    use figcraft_color::{Color, Gradient, GradientKind};
    let mut s = Session::new();
    let a = rectangle(&mut s, "#ff0000");
    let gradient = Paint::gradient(Gradient::default_for(GradientKind::Linear, Color::BLACK));
    run(&mut s, "fill.add", json!({"id":a,"paint":gradient}));
    theme_variable(&mut s, "Brand", "#00ff00");
    run(&mut s, "variable.create", json!({"collection":"Theme","name":"Gap","type":"number","value":8}));
    let colors = collect(s.doc().unwrap(), &[a]);
    let solid = colors.iter().find(|g| g.paint.solid_color().is_some()).unwrap();
    let ramp = colors.iter().find(|g| g.paint.solid_color().is_none()).unwrap();
    let before = s.undo_depth();
    for (targets, variable) in [(&ramp.targets, "Brand"), (&solid.targets, "Gap"), (&solid.targets, "Missing")] {
        assert!(s.execute("selection.bindColorVariable", &json!({"targets":targets,"variable":variable})).is_err());
    }
    assert!(s.execute("selection.bindColorVariable", &json!({"targets":solid.targets})).is_err());
    assert!(s.doc().unwrap().node(a).unwrap().bound.is_empty());
    assert_eq!(s.undo_depth(), before);
    run(&mut s, "selection.bindColorVariable", json!({"targets":solid.targets,"variable":"Brand"}));
    assert_eq!(s.doc().unwrap().node(a).unwrap().bound.len(), 1);
    assert_eq!(s.undo_depth().0, before.0 + 1);
}

#[test]
fn scopes_filter_the_menu_but_the_command_binds_anyway() {
    let mut s = Session::new();
    let a = rectangle(&mut s, "#ff0000");
    run(&mut s, "stroke.add", json!({"id":a,"color":"#ff0000"}));
    theme_variable(&mut s, "Line", "#00ff00");
    theme_variable(&mut s, "Hidden", "#0000ff");
    run(&mut s, "variable.update", json!({"variable":"Line","scopes":["STROKE_COLOR"]}));
    run(&mut s, "variable.update", json!({"variable":"Hidden","scopes":[]}));
    let red = group(&s, &[a], "FF0000");
    let fill_slot: Vec<_> = red.targets.iter().filter(|t| t.fills).cloned().collect();
    let stroke_slot: Vec<_> = red.targets.iter().filter(|t| !t.fills).cloned().collect();
    let doc = s.doc().unwrap();
    let offered = |targets: &[figcraft_engine::selection_colors::PaintTarget], v: &str| figcraft_engine::selection_colors::in_scope(doc, targets, v);
    assert!(offered(&stroke_slot, "Line"));
    assert!(!offered(&red.targets, "Line") && !offered(&fill_slot, "Line") && !offered(&stroke_slot, "Hidden"));
    run(&mut s, "selection.bindColorVariable", json!({"targets":stroke_slot,"variable":"Line"}));
    assert_eq!(s.doc().unwrap().node(a).unwrap().strokes[0].solid_color().unwrap().to_hex(), "00FF00");
    assert_eq!(fill(&s, a), "FF0000");
    // As with `variable.bind`, the command itself binds outside the scopes.
    run(&mut s, "selection.bindColorVariable", json!({"targets":fill_slot,"variable":"Line"}));
    assert_eq!(fill(&s, a), "00FF00");
}

#[test]
fn a_style_created_from_a_row_links_its_fills_and_strokes_in_one_undo_step() {
    let mut s = Session::new();
    let a = rectangle(&mut s, "#ff0000");
    let b = rectangle(&mut s, "#0000ff");
    run(&mut s, "stroke.add", json!({"id":b,"color":"#ff0000"}));
    let red = group(&s, &[a, b], "FF0000");
    let before = s.undo_depth();
    let id = run(&mut s, "selection.createColorStyle", json!({"targets":red.targets,"name":"Brand/Red"}))["id"].clone();
    let doc = s.doc().unwrap();
    let style = doc.style(id.as_str().unwrap()).unwrap();
    assert_eq!(style.name, "Brand/Red");
    assert!(matches!(&style.kind, figcraft_doc::StyleKind::Paint { paints } if paints.len() == 1 && paints[0] == red.paint));
    assert_eq!(doc.node(a).unwrap().styles.fill.as_deref(), id.as_str());
    assert_eq!(doc.node(b).unwrap().styles.stroke.as_deref(), id.as_str());
    assert_eq!(doc.node(b).unwrap().styles.fill, None);
    assert_eq!(fill(&s, b), "0000FF");
    assert_eq!(s.undo_depth().0, before.0 + 1);
    run(&mut s, "style.update", json!({"style":id,"value":"#00ff00"}));
    assert_eq!(fill(&s, a), "00FF00");
    assert_eq!(s.doc().unwrap().node(b).unwrap().strokes[0].solid_color().unwrap().to_hex(), "00FF00");
    s.undo().unwrap();
    s.undo().unwrap();
    assert!(s.doc().unwrap().style("Brand/Red").is_none());
    assert_eq!(s.doc().unwrap().node(a).unwrap().styles.fill, None);
    assert_eq!(fill(&s, a), "FF0000");
    s.redo().unwrap();
    assert_eq!(s.doc().unwrap().node(a).unwrap().styles.fill.as_deref(), id.as_str());
}

#[test]
fn a_created_style_keeps_the_rows_gradient_opacity_and_blend_mode() {
    use figcraft_color::{BlendMode, Color, Gradient, GradientKind};
    let mut s = Session::new();
    let a = rectangle(&mut s, "#ff0000");
    let b = rectangle(&mut s, "#0000ff");
    let mut paint = Paint::gradient(Gradient::default_for(GradientKind::Radial, Color::BLACK));
    paint.opacity = 0.5;
    paint.blend = BlendMode::Multiply;
    for id in [a, b] {
        run(&mut s, "fill.set", json!({"id":id,"paint":paint}));
    }
    let row = collect(s.doc().unwrap(), &[a, b]).into_iter().find(|g| g.paint == paint).unwrap();
    assert_eq!(row.targets.len(), 2);
    let id = run(&mut s, "selection.createColorStyle", json!({"targets":row.targets,"name":"Shade"}))["id"].clone();
    let doc = s.doc().unwrap();
    assert!(matches!(&doc.style("Shade").unwrap().kind, figcraft_doc::StyleKind::Paint { paints } if paints == &vec![paint.clone()]));
    for n in [a, b] {
        assert_eq!(doc.node(n).unwrap().fills, vec![paint.clone()]);
        assert_eq!(doc.node(n).unwrap().styles.fill.as_deref(), id.as_str());
    }
}

#[test]
fn creating_a_style_refuses_taken_or_empty_names_and_stale_rows_and_changes_nothing() {
    let mut s = Session::new();
    let a = rectangle(&mut s, "#ff0000");
    let b = rectangle(&mut s, "#ff0000");
    run(&mut s, "style.create", json!({"type":"paint","name":"Brand","value":"#00ff00"}));
    let red = group(&s, &[a, b], "FF0000");
    let before = s.undo_depth();
    let styles = s.doc().unwrap().styles.len();
    for name in ["Brand", " Brand ", "", "   "] {
        assert!(s.execute("selection.createColorStyle", &json!({"targets":red.targets,"name":name})).is_err(), "{name:?}");
    }
    assert!(s.execute("selection.createColorStyle", &json!({"targets":red.targets})).is_err());
    // One slot of the row changed since it was listed: the row no longer stands for one paint.
    run(&mut s, "fill.set", json!({"id":b,"color":"#0000ff"}));
    let before_stale = s.undo_depth();
    assert!(s.execute("selection.createColorStyle", &json!({"targets":red.targets,"name":"Red"})).is_err());
    assert_eq!(s.undo_depth(), before_stale);
    assert_eq!(s.undo_depth().0, before.0 + 1);
    let doc = s.doc().unwrap();
    assert_eq!(doc.styles.len(), styles);
    assert_eq!(doc.node(a).unwrap().styles.fill, None);
    assert_eq!(fill(&s, a), "FF0000");
}

#[test]
fn creating_a_style_refuses_a_row_whose_list_holds_other_paints() {
    let mut s = Session::new();
    let a = rectangle(&mut s, "#ff0000");
    let b = rectangle(&mut s, "#ff0000");
    run(&mut s, "fill.add", json!({"id":a,"paint":"#0000ff"}));
    let red = group(&s, &[a, b], "FF0000");
    let before = s.undo_depth();
    let styles = s.doc().unwrap().styles.len();
    let err = s.execute("selection.createColorStyle", &json!({"targets":red.targets,"name":"Red"})).unwrap_err();
    assert!(err.to_string().contains("holds this one paint"), "{err}");
    assert!(selection_colors::create_refusal(s.doc().unwrap(), &red.targets).is_some());
    assert_eq!(s.undo_depth(), before);
    let doc = s.doc().unwrap();
    assert_eq!(doc.styles.len(), styles);
    assert_eq!(doc.node(a).unwrap().fills.len(), 2, "the layer keeps its other fill");
    assert!(doc.node(b).unwrap().styles.fill.is_none());
    // The single-paint layer alone still makes a style.
    let b_only: Vec<_> = red.targets.iter().filter(|t| t.id == b).cloned().collect();
    assert!(selection_colors::create_refusal(s.doc().unwrap(), &b_only).is_none());
    run(&mut s, "selection.createColorStyle", json!({"targets":b_only,"name":"Red"}));
    assert!(s.doc().unwrap().node(b).unwrap().styles.fill.is_some());
}

#[test]
fn a_style_created_from_a_variable_bound_row_keeps_following_the_variable() {
    let mut s = Session::new();
    let a = rectangle(&mut s, "#ff0000");
    let b = rectangle(&mut s, "#ff0000");
    let v = theme_variable(&mut s, "Brand", "#ff0000");
    for id in [a, b] {
        run(&mut s, "variable.bind", json!({"id":id,"field":"fill","variable":v}));
    }
    let red = group(&s, &[a, b], "FF0000");
    assert_eq!(red.targets.len(), 2);
    run(&mut s, "selection.createColorStyle", json!({"targets":red.targets,"name":"Brand"}));
    let style = s.doc().unwrap().style("Brand").unwrap();
    assert_eq!(style.bound.get("fills/0/color").map(String::as_str), v.as_str());
    run(&mut s, "variable.set", json!({"variable":v,"value":"#00ff00"}));
    assert_eq!(fill(&s, a), "00FF00");
    assert_eq!(fill(&s, b), "00FF00");
}

#[test]
fn a_style_created_from_a_gradient_keeps_its_stop_variables() {
    use figcraft_color::{Color, Gradient, GradientKind, PaintKind};
    let mut s = Session::new();
    let a = rectangle(&mut s, "#ff0000");
    let paint = Paint::gradient(Gradient::default_for(GradientKind::Linear, Color::BLACK));
    run(&mut s, "fill.set", json!({"id":a,"paint":paint}));
    let v = theme_variable(&mut s, "Brand", "#ff0000");
    run(&mut s, "variable.bind", json!({"id":a,"field":"fills/0/stops/0/color","variable":v}));
    let row = collect(s.doc().unwrap(), &[a]).into_iter().next().unwrap();
    run(&mut s, "selection.createColorStyle", json!({"targets":row.targets,"name":"Shade"}));
    assert!(s.doc().unwrap().style("Shade").unwrap().bound.contains_key("fills/0/stops/0/color"));
    run(&mut s, "variable.set", json!({"variable":v,"value":"#00ff00"}));
    let PaintKind::Gradient(g) = &s.doc().unwrap().node(a).unwrap().fills[0].kind else { panic!("not a gradient") };
    assert_eq!(g.stops[0].color.to_hex(), "00FF00");
}

#[test]
fn creating_a_style_refuses_targets_bound_to_different_variables() {
    let mut s = Session::new();
    let a = rectangle(&mut s, "#ff0000");
    let b = rectangle(&mut s, "#ff0000");
    let v = theme_variable(&mut s, "Brand", "#ff0000");
    run(&mut s, "variable.bind", json!({"id":a,"field":"fill","variable":v}));
    let targets: Vec<_> = collect(s.doc().unwrap(), &[a, b]).into_iter().flat_map(|g| g.targets).collect();
    assert_eq!(targets.len(), 2);
    assert!(selection_colors::create_refusal(s.doc().unwrap(), &targets).is_some());
    let before = s.undo_depth();
    let styles = s.doc().unwrap().styles.len();
    let err = s.execute("selection.createColorStyle", &json!({"targets":targets,"name":"Red"})).unwrap_err();
    assert!(err.to_string().contains("different variables"), "{err}");
    assert_eq!(s.undo_depth(), before);
    let doc = s.doc().unwrap();
    assert_eq!(doc.styles.len(), styles);
    assert!(!doc.node(a).unwrap().bound.is_empty());
    assert!(doc.node(b).unwrap().styles.fill.is_none());
}

#[test]
fn a_linked_row_switches_to_another_style() {
    let mut s = Session::new();
    let a = rectangle(&mut s, "#ff0000");
    let b = rectangle(&mut s, "#0000ff");
    run(&mut s, "style.create", json!({"type":"paint","name":"Brand","value":"#ff0000"}));
    let accent = run(&mut s, "style.create", json!({"type":"paint","name":"Accent","value":"#00ff00"}))["id"].clone();
    run(&mut s, "style.apply", json!({"id":a,"style":"Brand","target":"fill"}));
    let linked = collect(s.doc().unwrap(), &[a, b]).into_iter().find(|g| g.style.is_some()).unwrap();
    run(&mut s, "selection.applyColorStyle", json!({"targets":linked.targets,"style":"Accent"}));
    assert_eq!(s.doc().unwrap().node(a).unwrap().styles.fill.as_deref(), accent.as_str());
    assert_eq!(fill(&s, a), "00FF00");
    assert_eq!(fill(&s, b), "0000FF");
}

struct Fixture(std::path::PathBuf);

impl Drop for Fixture {
    #[allow(clippy::disallowed_methods)]
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A saved library file publishing the color style "Brand" (#0000ff) and the text style "Heading",
/// with the color style "_Draft" left unpublished; the fixture, the file and the library's id.
#[allow(clippy::disallowed_methods)]
fn color_library(tag: &str) -> (Fixture, std::path::PathBuf, Value) {
    let fixture = Fixture(std::env::temp_dir().join(format!("figcraft-selection-colors-{tag}-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&fixture.0);
    std::fs::create_dir(&fixture.0).unwrap();
    let path = fixture.0.join("library.figcraft");
    let mut publisher = Session::new();
    run(&mut publisher, "style.create", json!({"type":"paint","name":"Brand","value":"#0000ff"}));
    run(&mut publisher, "style.create", json!({"type":"paint","name":"_Draft","value":"#00ff00"}));
    let text = run(&mut publisher, "text.create", json!({"text":"Title"}))["id"].clone();
    run(&mut publisher, "style.create", json!({"type":"text","name":"Heading","from":text}));
    let published = run(&mut publisher, "library.publish", json!({}));
    assert_eq!(published["styles"], 2);
    run(&mut publisher, "file.saveAs", json!({"path":path}));
    (fixture, path, published["id"].clone())
}

#[test]
fn a_row_applies_a_published_library_style_as_a_linked_copy_in_one_undo_step() {
    let (_fixture, path, library) = color_library("apply");
    let mut s = Session::new();
    let a = rectangle(&mut s, "#ff0000");
    let b = rectangle(&mut s, "#00ff00");
    run(&mut s, "stroke.add", json!({"id":b,"color":"#ff0000"}));
    run(&mut s, "library.add", json!({"path":path}));
    let red = group(&s, &[a, b], "FF0000");
    let before = s.undo_depth();
    run(&mut s, "selection.applyColorStyle", json!({"targets":red.targets,"style":"Brand","library":library}));
    let doc = s.doc().unwrap();
    let copy = doc.node(a).unwrap().styles.fill.clone().unwrap();
    assert!(figcraft_engine::library::is_remote_style(doc, &copy));
    assert_eq!(doc.node(b).unwrap().styles.stroke.as_deref(), Some(copy.as_str()));
    assert_eq!(fill(&s, a), "0000FF");
    assert_eq!(fill(&s, b), "00FF00");
    assert_eq!(s.undo_depth().0, before.0 + 1);
    s.undo().unwrap();
    let doc = s.doc().unwrap();
    assert!(doc.style(&copy).is_none());
    assert_eq!(doc.node(a).unwrap().styles.fill, None);
    assert_eq!(fill(&s, a), "FF0000");
    // Choosing it again reuses the one copy.
    s.redo().unwrap();
    let blue = group(&s, &[a, b], "0000FF");
    run(&mut s, "selection.applyColorStyle", json!({"targets":blue.targets,"style":"Brand","library":library}));
    assert_eq!(s.doc().unwrap().styles.len(), 1);
}

#[test]
fn library_styles_that_are_unpublished_not_colors_or_not_enabled_are_refused() {
    let (_fixture, path, library) = color_library("refuse");
    let mut s = Session::new();
    let a = rectangle(&mut s, "#ff0000");
    rectangle(&mut s, "#00ff00");
    let red = group(&s, &[a], "FF0000");
    assert!(s.execute("selection.applyColorStyle", &json!({"targets":red.targets,"style":"Brand","library":library})).is_err());
    run(&mut s, "library.add", json!({"path":path}));
    let before = s.undo_depth();
    for (style, lib) in [("_Draft", library.clone()), ("Heading", library.clone()), ("Missing", library.clone()), ("Brand", json!("Elsewhere"))] {
        assert!(s.execute("selection.applyColorStyle", &json!({"targets":red.targets,"style":style,"library":lib})).is_err(), "{style}");
    }
    assert_eq!(s.undo_depth(), before);
    assert!(s.doc().unwrap().styles.is_empty());
    assert_eq!(s.doc().unwrap().node(a).unwrap().styles.fill, None);
}

#[test]
fn a_library_that_is_not_a_string_is_refused_rather_than_linking_a_local_style() {
    let mut s = Session::new();
    let a = rectangle(&mut s, "#ff0000");
    run(&mut s, "style.create", json!({"type":"paint","name":"Brand","value":"#0000ff"}));
    let red = group(&s, &[a], "FF0000");
    let before = s.undo_depth();
    for lib in [json!({}), json!([]), json!({"id":"Brand"})] {
        let err = s.execute("selection.applyColorStyle", &json!({"targets":red.targets,"style":"Brand","library":lib})).unwrap_err();
        assert!(err.to_string().contains("`library` must be a string"), "{lib}: {err}");
    }
    assert_eq!(s.undo_depth(), before);
    assert_eq!(s.doc().unwrap().node(a).unwrap().styles.fill, None);
    assert_eq!(fill(&s, a), "FF0000");
}

#[test]
#[allow(clippy::disallowed_methods)]
fn a_row_binds_a_published_library_color_variable_copied_in_in_one_undo_step() {
    let fixture = Fixture(std::env::temp_dir().join(format!("figcraft-selection-colors-variable-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&fixture.0);
    std::fs::create_dir(&fixture.0).unwrap();
    let path = fixture.0.join("library.figcraft");
    let mut publisher = Session::new();
    run(&mut publisher, "variable.createCollection", json!({"name":"Palette"}));
    run(&mut publisher, "variable.create", json!({"collection":"Palette","name":"Sea","type":"color","value":"#008080"}));
    run(&mut publisher, "variable.create", json!({"collection":"Palette","name":"Gap","type":"number","value":8}));
    let library = run(&mut publisher, "library.publish", json!({}))["id"].clone();
    run(&mut publisher, "file.saveAs", json!({"path":path}));
    let mut s = Session::new();
    let a = rectangle(&mut s, "#ff0000");
    let b = rectangle(&mut s, "#00ff00");
    run(&mut s, "library.add", json!({"path":path}));
    let red = group(&s, &[a, b], "FF0000");
    let before = s.undo_depth();
    run(&mut s, "selection.bindColorVariable", json!({"targets":red.targets,"variable":"Sea","library":library}));
    let doc = s.doc().unwrap();
    let bound = doc.node(a).unwrap().bound.get("fills/0/color").cloned().expect("the fill is bound");
    assert!(figcraft_engine::library::is_remote_variable(doc, &bound), "a linked copy of the library's variable");
    assert_eq!(fill(&s, a), "008080");
    assert_eq!(fill(&s, b), "00FF00");
    assert_eq!(s.undo_depth().0, before.0 + 1);
    s.undo().unwrap();
    assert!(s.doc().unwrap().variables.get(&bound).is_none(), "undo takes the copy back");
    assert_eq!(fill(&s, a), "FF0000");
    // A variable the library doesn't publish as a color is refused, changing nothing.
    let before = s.undo_depth();
    for variable in ["Gap", "Missing"] {
        assert!(
            s.execute("selection.bindColorVariable", &json!({"targets":red.targets,"variable":variable,"library":library})).is_err(),
            "{variable}"
        );
    }
    assert_eq!(s.undo_depth(), before);
    assert!(s.doc().unwrap().node(a).unwrap().bound.is_empty());
}

#[test]
fn a_variable_created_from_a_row_binds_its_fills_and_strokes_in_one_undo_step() {
    let mut s = Session::new();
    let a = rectangle(&mut s, "#ff0000");
    let b = rectangle(&mut s, "#0000ff");
    run(&mut s, "stroke.add", json!({"id":b,"color":"#ff0000"}));
    theme_variable(&mut s, "Color 1", "#123456");
    let red = group(&s, &[a, b], "FF0000");
    let before = s.undo_depth();
    let made = run(&mut s, "selection.createColorVariable", json!({"targets":red.targets}));
    let doc = s.doc().unwrap();
    let v = doc.variables.get_by_id(made["id"].as_str().unwrap()).unwrap();
    assert_eq!(v.kind, figcraft_doc::VariableType::Color);
    assert_eq!(doc.variables.collection("Theme").map(|c| c.id.as_str()), made["collection"].as_str(), "the first local collection");
    assert_eq!(v.name, "Color 2", "the next free name in the collection");
    assert_eq!(doc.node(a).unwrap().bound.get("fills/0/color").map(String::as_str), made["id"].as_str());
    assert_eq!(doc.node(b).unwrap().bound.get("strokes/0/color").map(String::as_str), made["id"].as_str());
    assert!(!doc.node(b).unwrap().bound.contains_key("fills/0/color"));
    assert_eq!(fill(&s, a), "FF0000");
    assert_eq!(s.undo_depth().0, before.0 + 1);
    run(&mut s, "variable.set", json!({"variable":made["id"],"value":"#00ff00"}));
    assert_eq!(fill(&s, a), "00FF00");
    assert_eq!(s.doc().unwrap().node(b).unwrap().strokes[0].solid_color().unwrap().to_hex(), "00FF00");
    assert_eq!(fill(&s, b), "0000FF");
    s.undo().unwrap();
    s.undo().unwrap();
    let doc = s.doc().unwrap();
    assert!(doc.variables.get_by_id(made["id"].as_str().unwrap()).is_none());
    assert!(doc.node(a).unwrap().bound.is_empty() && doc.node(b).unwrap().bound.is_empty());
    s.redo().unwrap();
    assert_eq!(s.doc().unwrap().node(a).unwrap().bound.get("fills/0/color").map(String::as_str), made["id"].as_str());
}

#[test]
fn a_created_variable_takes_a_typed_colors_alpha_and_the_layer_looks_the_same() {
    let mut s = Session::new();
    let a = rectangle(&mut s, "#ff000080");
    let b = rectangle(&mut s, "#0000ff");
    let shown = |s: &Session| s.doc().unwrap().node(a).unwrap().fills[0].clone();
    let before = shown(&s);
    let row = collect(s.doc().unwrap(), &[a, b]).into_iter().find(|g| g.paint == before).unwrap();
    run(&mut s, "selection.createColorVariable", json!({"targets":row.targets}));
    let after = shown(&s);
    let (was, now) = (before.solid_color().unwrap(), after.solid_color().unwrap());
    assert!((was.a - now.a).abs() < 1e-3 && was.to_hex() == now.to_hex(), "the layer looks the same: {was:?} vs {now:?}");
    let doc = s.doc().unwrap();
    let id = doc.node(a).unwrap().bound.get("fills/0/color").cloned().unwrap();
    let Some(figcraft_doc::VariableValue::Color(c)) = doc.variables.get_by_id(&id).unwrap().values.values().next().cloned() else { panic!() };
    assert!(c.a < 1.0, "the typed alpha is the variable's");
}

#[test]
fn a_created_variable_goes_in_a_chosen_or_a_new_collection_with_a_value_in_every_mode() {
    let mut s = Session::new();
    let a = rectangle(&mut s, "#ff0000");
    let b = rectangle(&mut s, "#0000ff");
    let red = group(&s, &[a, b], "FF0000");
    // No collection yet: one is made, in the same undo step.
    let before = s.undo_depth();
    let made = run(&mut s, "selection.createColorVariable", json!({"targets":red.targets,"name":"Brand/Red"}));
    assert_eq!(s.undo_depth().0, before.0 + 1);
    assert_eq!(s.doc().unwrap().variables.collections.len(), 1);
    assert_eq!(s.doc().unwrap().variables.get_by_id(made["id"].as_str().unwrap()).unwrap().name, "Brand/Red");
    s.undo().unwrap();
    assert!(s.doc().unwrap().variables.collections.is_empty());
    run(&mut s, "variable.createCollection", json!({"name":"First"}));
    run(&mut s, "variable.createCollection", json!({"name":"Theme","modes":["Light","Dark"]}));
    let blue = group(&s, &[a, b], "0000FF");
    let made = run(&mut s, "selection.createColorVariable", json!({"targets":blue.targets,"collection":"Theme"}));
    let doc = s.doc().unwrap();
    let theme = doc.variables.collection("Theme").unwrap();
    assert_eq!(made["collection"].as_str(), Some(theme.id.as_str()));
    let v = doc.variables.get_by_id(made["id"].as_str().unwrap()).unwrap();
    assert_eq!(v.values.len(), 2);
    assert!(v.values.values().all(|x| matches!(x, figcraft_doc::VariableValue::Color(c) if c.to_hex() == "0000FF")));
}

#[test]
fn creating_a_variable_refuses_gradients_stale_rows_taken_names_and_unknown_collections() {
    use figcraft_color::{Color, Gradient, GradientKind};
    let mut s = Session::new();
    let a = rectangle(&mut s, "#ff0000");
    let b = rectangle(&mut s, "#ff0000");
    let c = rectangle(&mut s, "#00ff00");
    let ramp = Paint::gradient(Gradient::default_for(GradientKind::Linear, Color::BLACK));
    run(&mut s, "fill.set", json!({"id":c,"paint":ramp}));
    theme_variable(&mut s, "Taken", "#000000");
    let doc = s.doc().unwrap();
    let gradient = collect(doc, &[c]).into_iter().next().unwrap();
    let red = group(&s, &[a, b], "FF0000");
    assert!(selection_colors::create_variable_refusal(s.doc().unwrap(), &gradient.targets).is_some());
    assert!(selection_colors::create_variable_refusal(s.doc().unwrap(), &red.targets).is_none());
    let before = s.undo_depth();
    let variables = s.doc().unwrap().variables.variables.len();
    let refused = [
        json!({"targets":gradient.targets}),
        json!({"targets":red.targets,"name":"Taken"}),
        json!({"targets":red.targets,"name":"  "}),
        json!({"targets":red.targets,"collection":"Missing"}),
        json!({"targets":[]}),
    ];
    for p in &refused {
        assert!(s.execute("selection.createColorVariable", p).is_err(), "{p}");
    }
    run(&mut s, "fill.set", json!({"id":b,"color":"#0000ff"}));
    let before_stale = s.undo_depth();
    assert!(s.execute("selection.createColorVariable", &json!({"targets":red.targets})).is_err());
    assert_eq!(s.undo_depth(), before_stale);
    assert_eq!(s.undo_depth().0, before.0 + 1);
    let doc = s.doc().unwrap();
    assert_eq!(doc.variables.variables.len(), variables);
    assert!([a, b, c].iter().all(|id| doc.node(*id).unwrap().bound.is_empty()));
}

#[test]
fn a_variable_created_from_a_translucent_bound_row_keeps_its_alpha() {
    let mut s = Session::new();
    let a = rectangle(&mut s, "#ff0000");
    let b = rectangle(&mut s, "#0000ff");
    let old = theme_variable(&mut s, "Glass", "#00ff0080");
    run(&mut s, "variable.bind", json!({"id":a,"field":"fill","variable":old}));
    let shown = |s: &Session| s.doc().unwrap().node(a).unwrap().fills[0].solid_color().unwrap();
    let before = shown(&s);
    assert!(before.a < 1.0);
    let row = collect(s.doc().unwrap(), &[a, b]).into_iter().find(|g| g.variable.is_some()).unwrap();
    let made = run(&mut s, "selection.createColorVariable", json!({"targets":row.targets}));
    let doc = s.doc().unwrap();
    assert_eq!(doc.node(a).unwrap().bound.get("fills/0/color").map(String::as_str), made["id"].as_str());
    let Some(figcraft_doc::VariableValue::Color(c)) = doc.variables.get_by_id(made["id"].as_str().unwrap()).unwrap().values.values().next().cloned()
    else {
        panic!("a color value")
    };
    assert!((c.a - before.a).abs() < 1e-3, "the variable keeps the bound color's alpha: {c:?} vs {before:?}");
    let after = shown(&s);
    assert!((after.a - before.a).abs() < 1e-3 && after.to_hex() == before.to_hex(), "the layer looks the same: {before:?} vs {after:?}");
}

#[test]
fn a_text_range_with_its_own_fills_is_refused_and_one_inheriting_the_layers_fills_is_bound() {
    let mut s = Session::new();
    let id = NodeId(run(&mut s, "text.create", json!({"text":"abc","props":{"fill":"#ff0000"}}))["id"].as_u64().unwrap());
    run(&mut s, "text.style", json!({"id":id,"start":1,"end":2,"textFills":["#0000ff"]}));
    let blue = group(&s, &[id], "0000FF");
    assert!(blue.targets.iter().all(|t| t.range.is_some()));
    assert!(selection_colors::create_variable_refusal(s.doc().unwrap(), &blue.targets).is_some());
    let before = s.undo_depth();
    assert!(s.execute("selection.createColorVariable", &json!({"targets":blue.targets})).is_err());
    assert_eq!(s.undo_depth(), before);
    assert!(s.doc().unwrap().variables.variables.is_empty(), "no unused variable is left behind");
    // The ranges showing the layer's own fills hold its binding.
    let red = group(&s, &[id], "FF0000");
    assert!(selection_colors::create_variable_refusal(s.doc().unwrap(), &red.targets).is_none());
    let made = run(&mut s, "selection.createColorVariable", json!({"targets":red.targets}));
    assert_eq!(s.doc().unwrap().node(id).unwrap().bound.get("fills/0/color").map(String::as_str), made["id"].as_str());
}
