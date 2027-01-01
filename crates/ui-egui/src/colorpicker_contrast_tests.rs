//! The colour picker's contrast section (#2779), drawn headless: the ratio of the edited fill
//! against what is behind its layer, a pass or fail mark for AA or AAA, nothing made up when there
//! is no single colour behind, and, open, the level's choice and the lines on the colour area.
//! Also the picker's Libraries tab and the dropdown over its swatches.

use egui::accesskit::Node;
use egui::{Pos2, Rect, Shape, pos2};
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::json;

use crate::colorpicker::PickerTarget;
use crate::layers_drag_tests::Ui;

fn id(v: serde_json::Value) -> NodeId {
    NodeId(v["id"].as_u64().unwrap())
}

/// Grey (#777) text in a white frame, or one filled with `frame_fills`, selected, with the
/// picker open on `target` (the text's fill when `None`).
fn picker_on_grey_text(frame_fills: Option<serde_json::Value>, target: Option<fn(NodeId) -> PickerTarget>) -> Ui {
    let mut s = Session::new();
    let f =
        id(s.execute("node.create", &json!({"type": "frame", "x": 0, "y": 0, "width": 300, "height": 200, "props": {"fill": "#FFFFFF"}})).unwrap());
    if let Some(fills) = frame_fills {
        s.execute("node.set", &json!({"id": f, "fills": fills})).unwrap();
    }
    let t = id(s
        .execute(
            "text.create",
            &json!({"text": "Grey", "x": 20, "y": 20, "parent": f, "props": {"fontSize": 16, "fill": "#777777", "stroke": "#000000"}}),
        )
        .unwrap());
    s.execute("select.set", &json!({"ids": [t]})).unwrap();
    let mut u = Ui::new(s);
    u.app.ui.picker = Some(target.map_or(PickerTarget::Paint { fills: true, index: 0, ids: vec![t] }, |f| f(t)));
    u
}

fn nodes(u: &mut Ui) -> Vec<Node> {
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    u.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update").nodes.into_iter().map(|(_, n)| n).collect()
}

/// The contrast the section reports ("Contrast 4.4:1, fails AA"), not its "Contrast" header or
/// its category menu.
fn contrast_names(u: &mut Ui) -> Vec<String> {
    nodes(u).iter().filter_map(|n| n.label().filter(|l| l.starts_with("Contrast") && l.contains(':')).map(str::to_string)).collect()
}

fn center_of(n: &Node) -> Pos2 {
    let b = n.bounds().unwrap();
    pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32)
}

/// Click the accessible control named `label`, or the dropdown showing it.
fn click(u: &mut Ui, label: &str) {
    let all = nodes(u);
    let found = all.iter().find(|n| n.label() == Some(label) || n.value() == Some(label));
    let control = found.unwrap_or_else(|| panic!("no control named {label}"));
    let bounds = control.bounds().unwrap();
    assert!(bounds.y0 >= 0.0 && bounds.y1 <= f64::from(u.screen.y), "{label} must fit vertically in the window: {bounds:?}");
    let at = center_of(control);
    u.button(at, true);
    u.button(at, false);
    u.frame(vec![]);
}

/// Lines drawn over the colour area: the 1.5 pt paths inside the saturation/brightness square
/// (once the picker has settled: a taller picker is lifted to fit the screen).
fn lines_on_the_area(u: &mut Ui) -> usize {
    u.frame(vec![]);
    u.frame(vec![]);
    let square: Rect = u.ctx.read_response(egui::Id::unique("cp_sv")).expect("the saturation/brightness square").rect;
    u.frame_output(vec![])
        .shapes
        .iter()
        .filter(|c| match &c.shape {
            Shape::Path(p) => p.points.len() > 2 && p.stroke.width == 1.5 && p.points.iter().all(|q| square.expand(1.0).contains(*q)),
            Shape::Mesh(m) => {
                !m.vertices.is_empty() && m.vertices.iter().all(|v| v.color == egui::Color32::WHITE && square.expand(1.0).contains(v.pos))
            }
            _ => false,
        })
        .count()
}

#[test]
fn contrast_stays_reachable_at_minimum_height_and_after_reopening() {
    let mut u = picker_on_grey_text(None, None);
    u.screen.y = 500.0;
    let target = u.app.ui.picker.clone();
    for open in [true, false, true] {
        click(&mut u, "Contrast");
        assert_eq!(u.app.session.prefs.contrast_open, open);
    }
    crate::colorpicker::close(&mut u.app);
    u.frame(vec![]);
    u.app.ui.picker = target;
    click(&mut u, "Contrast");
    assert!(!u.app.session.prefs.contrast_open);
}

fn focus_contrast(u: &mut Ui) -> egui::accesskit::NodeId {
    use egui::accesskit::{Action, ActionRequest, TreeId};

    nodes(u);
    let update = u.frame_output(vec![]).platform_output.accesskit_update.unwrap();
    let (toggle, _) = update.nodes.into_iter().find(|(_, n)| n.label() == Some("Contrast")).unwrap();
    u.frame(vec![egui::Event::AccessKitActionRequest(ActionRequest {
        action: Action::Focus,
        target_tree: TreeId::ROOT,
        target_node: toggle,
        data: None,
    })]);
    toggle
}

#[test]
fn enter_toggles_contrast_twice_without_moving_focus() {
    let mut u = picker_on_grey_text(None, None);
    let toggle = focus_contrast(&mut u);
    for open in [true, false] {
        crate::component_swap_search_tests::key(&mut u, egui::Key::Enter);
        assert_eq!(u.app.session.prefs.contrast_open, open);
        assert_eq!(u.frame_output(vec![]).platform_output.accesskit_update.unwrap().focus, toggle);
    }
}

#[test]
fn contrast_toggle_sits_to_the_right_of_blend_mode_and_details_above_sv_square() {
    let mut u = picker_on_grey_text(None, None);
    let all = nodes(&mut u);
    let blend = all.iter().find(|n| n.label() == Some("Blend mode: Normal")).expect("Blend mode button").bounds().unwrap();
    let contrast = all.iter().find(|n| n.label() == Some("Contrast")).expect("Contrast toggle").bounds().unwrap();
    assert!((contrast.y0 - blend.y0).abs() <= 2.0, "Contrast shares the tab row with Blend mode");
    assert!(contrast.x0 > blend.x0, "Contrast sits to the right of Blend mode");
    click(&mut u, "Contrast");
    let sv = u.ctx.read_response(egui::Id::unique("cp_sv")).expect("SV square").rect;
    let settings = nodes(&mut u).into_iter().find(|n| n.label() == Some("Contrast settings")).expect("Contrast settings button").bounds().unwrap();
    assert!(settings.y1 <= f64::from(sv.min.y) + 1.0, "Contrast details bar sits above the SV square");
}

#[test]
fn tab_reveals_the_contrast_level_at_minimum_height() {
    use crate::component_swap_search_tests::key;

    let mut u = picker_on_grey_text(None, None);
    u.screen.y = 500.0;
    focus_contrast(&mut u);
    key(&mut u, egui::Key::Enter);
    assert!(u.app.session.prefs.contrast_open);

    // Tab reaches the Contrast settings button and opens the level/category menu.
    for _ in 0..16 {
        key(&mut u, egui::Key::Tab);
        let tree = u.frame_output(vec![]).platform_output.accesskit_update.unwrap();
        if tree.nodes.iter().any(|(id, n)| *id == tree.focus && n.label() == Some("Contrast settings")) {
            let id = u.ctx.memory(|m| m.focused()).unwrap();
            let settings = u.ctx.read_response(id).unwrap();
            assert!(settings.interact_rect.contains_rect(settings.rect), "the whole focused settings button must be visible");
            key(&mut u, egui::Key::Enter);
            click(&mut u, "AAA · Highest (7 : 1)");
            assert!(u.app.session.prefs.contrast_aaa);
            return;
        }
    }
    panic!("Tab did not reach Contrast settings");
}

#[test]
fn grey_text_fails_aa_and_the_level_switches_to_aaa() {
    let mut u = picker_on_grey_text(None, None);
    assert!(contrast_names(&mut u).is_empty(), "the ratio starts hidden");
    assert!(!nodes(&mut u).iter().any(|n| n.label() == Some("Contrast settings")), "closed, the bar has no settings button");
    click(&mut u, "Contrast");
    assert!(u.app.session.prefs.contrast_open, "opening the section is kept in the preferences");
    assert_eq!(contrast_names(&mut u), ["Contrast 4.4:1, fails AA"], "#777 on white is just short of 4.5:1");
    click(&mut u, "Contrast settings");
    click(&mut u, "AAA · Highest (7 : 1)");
    assert_eq!(contrast_names(&mut u), ["Contrast 4.4:1, fails AAA"]);
    assert!(u.app.session.prefs.contrast_aaa, "the level is kept in the preferences");
}

#[test]
fn a_category_picked_by_hand_changes_what_passes() {
    let mut u = picker_on_grey_text(None, None);
    click(&mut u, "Contrast");
    let shows = |u: &mut Ui, text: &str| nodes(u).iter().any(|n| n.label() == Some(text) || n.value() == Some(text));
    click(&mut u, "Contrast settings");
    assert!(shows(&mut u, "AA · Essential (4.5 : 1)"), "normal text by its size");
    click(&mut u, "Graphics");
    assert_eq!(u.app.session.prefs.contrast_category, Some(figcraft_engine::contrast::Category::Graphics), "kept in the preferences");
    click(&mut u, "Contrast settings");
    assert!(shows(&mut u, "AA · Essential (3 : 1)"), "graphics need less");
    assert_eq!(contrast_names(&mut u), ["Contrast 4.4:1, passes AA"]);
}

#[test]
fn a_click_on_a_failing_result_moves_the_colour_to_one_that_passes() {
    let mut u = picker_on_grey_text(None, None);
    click(&mut u, "Contrast");
    let before = u.app.session.doc().unwrap().clone();
    click(&mut u, "Contrast 4.4:1, fails AA");
    let names = contrast_names(&mut u);
    assert!(names.len() == 1 && names[0].ends_with("passes AA"), "{names:?}");
    assert_ne!(u.app.session.doc().unwrap(), &before, "the fill changed");
    u.app.session.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(contrast_names(&mut u), ["Contrast 4.4:1, fails AA"], "one undo step puts it back");
}

#[test]
fn the_fix_keeps_a_translucent_fills_opacity() {
    let mut u = picker_on_grey_text(None, None);
    let Some(PickerTarget::Paint { ids, .. }) = &u.app.ui.picker else { panic!("the picker edits the text's fill") };
    let t = ids[0];
    // Light grey at 90% alpha in its colour and 90% paint opacity: failing on white, while darker
    // greys at that alpha pass.
    let paint = json!({"type": "solid", "color": "#AAAAAAE6", "opacity": 0.9});
    u.app.session.execute("node.set", &json!({"id": t, "fills": [paint]})).unwrap();
    let fill = |u: &Ui| u.app.session.doc().unwrap().node(t).unwrap().fills[0].clone();
    let colour_alpha = |p: &figcraft_color::Paint| match &p.kind {
        figcraft_color::PaintKind::Solid { color } => color.a,
        _ => 1.0,
    };
    assert!(colour_alpha(&fill(&u)) < 1.0 && fill(&u).opacity < 1.0, "the alpha is in both the colour and the paint: {:?}", fill(&u));
    // The alpha that shows: the paint's opacity folded into its colour's.
    let alpha = |u: &Ui| fill(u).solid_color().unwrap().a;
    click(&mut u, "Contrast");
    let before = alpha(&u);
    let names = contrast_names(&mut u);
    assert!(names.len() == 1 && names[0].ends_with("fails AA"), "{names:?}");
    click(&mut u, &names[0]);
    assert!((alpha(&u) - before).abs() < 1e-3, "the fill's opacity is kept: {} vs {before}", alpha(&u));
    let names = contrast_names(&mut u);
    assert!(names.len() == 1 && names[0].ends_with("passes AA"), "{names:?}");
}

#[test]
fn an_open_section_draws_where_colours_pass_on_the_colour_area() {
    let mut u = picker_on_grey_text(None, None);
    nodes(&mut u);
    assert_eq!(lines_on_the_area(&mut u), 0, "closed, the area has no lines");
    click(&mut u, "Contrast");
    assert!(lines_on_the_area(&mut u) > 0, "open, a line parts the darker colours that pass on white");
    click(&mut u, "Contrast");
    assert_eq!(lines_on_the_area(&mut u), 0, "closing it takes the lines away");
    assert!(contrast_names(&mut u).is_empty(), "closing it also hides the ratio");
}

#[test]
fn no_ratio_over_a_gradient_and_no_row_for_a_stroke() {
    let gradient = json!([{"type": "linearGradient", "stops": ["#ff0000", "#0000ff"]}]);
    let mut u = picker_on_grey_text(Some(gradient), None);
    click(&mut u, "Contrast");
    assert_eq!(contrast_names(&mut u), ["Contrast: no solid color behind"], "a gradient behind has no single ratio");
    nodes(&mut u);
    assert_eq!(lines_on_the_area(&mut u), 0, "nor any line");
    let mut u = picker_on_grey_text(None, Some(|t| PickerTarget::Paint { fills: false, index: 0, ids: vec![t] }));
    assert!(!nodes(&mut u).iter().any(|n| n.label() == Some("Contrast")));
    assert!(contrast_names(&mut u).is_empty(), "a stroke's picker has no contrast row");
}

#[test]
fn libraries_opens_the_style_browser_in_the_pickers_place() {
    let mut u = picker_on_grey_text(None, Some(|t| PickerTarget::Paint { fills: false, index: 0, ids: vec![t] }));
    click(&mut u, "Libraries");
    assert!(u.app.ui.picker.is_none(), "the colour picker gives way");
    let styles = u.app.ui.style_picker.as_ref().expect("the style browser opens");
    assert_eq!(styles.slot(), crate::style_picker::StyleSlot::Stroke, "for the paints the picker edited");
    // A page background takes no style: no Libraries.
    let mut u = picker_on_grey_text(None, Some(|_| PickerTarget::PageBackground));
    assert!(!nodes(&mut u).iter().any(|n| n.label() == Some("Libraries")));
}

// A colour variable picked in Libraries goes on the paint the colour picker edited, not the first.
#[test]
fn a_variable_from_libraries_binds_the_paint_the_picker_edited() {
    let mut s = Session::new();
    let r = id(s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 100, "height": 100})).unwrap());
    s.execute("node.set", &json!({"id": r, "fills": ["#FF0000", "#0000FF"]})).unwrap();
    s.execute("variable.createCollection", &json!({"name": "Theme"})).unwrap();
    s.execute("variable.create", &json!({"collection": "Theme", "name": "accent", "type": "color", "value": "#F24822"})).unwrap();
    s.execute("select.set", &json!({"ids": [r]})).unwrap();
    let mut u = Ui::new(s);
    u.app.ui.style_grid = false;
    u.app.ui.picker = Some(PickerTarget::Paint { fills: true, index: 1, ids: vec![r] });
    click(&mut u, "Libraries");
    let library = nodes(&mut u);
    let control = |label| library.iter().find(|n| n.label() == Some(label)).unwrap_or_else(|| panic!("missing {label}"));
    let search = control("Search color styles and variables").bounds().unwrap();
    let view = control("Show as grid").bounds().unwrap();
    assert!(search.x1 <= view.x0 && search.y0 < view.y1 && search.y1 > view.y0, "search and view share a row");
    assert!(!library.iter().flat_map(|n| [n.label(), n.value()]).flatten().any(|s| s.starts_with("No styles yet")));
    click(&mut u, "accent");
    let doc = u.app.session.doc().unwrap();
    let n = doc.node(r).unwrap();
    let bound = |paint| figcraft_engine::cmd::lists::paint_binding_key(n, true, paint).and_then(|k| n.bound.get(k));
    assert!(bound(1).is_some(), "the second fill, the one edited, is bound: {:?}", n.bound);
    assert!(bound(0).is_none(), "the first fill is left alone: {:?}", n.bound);
}

// A text whose characters all share fills of their own: the picker edits those, so a variable
// picked in Libraries binds the paint the characters show, not one the layer doesn't have.
#[test]
fn a_variable_from_libraries_binds_a_texts_character_fill() {
    use figcraft_engine::cmd::lists::{character_fills, paint_binding_key};
    let mut s = Session::new();
    let t = id(s.execute("text.create", &json!({"text": "Grey", "x": 20, "y": 20, "props": {"fill": "#777777"}})).unwrap());
    s.execute("text.style", &json!({"id": t, "start": 0, "end": 4, "textFills": ["#FF0000", "#0000FF"]})).unwrap();
    s.execute("variable.createCollection", &json!({"name": "Theme"})).unwrap();
    s.execute("variable.create", &json!({"collection": "Theme", "name": "accent", "type": "color", "value": "#F24822"})).unwrap();
    s.execute("select.set", &json!({"ids": [t]})).unwrap();
    let mut u = Ui::new(s);
    u.app.ui.style_grid = false;
    u.app.ui.picker = Some(PickerTarget::Paint { fills: true, index: 1, ids: vec![t] });
    click(&mut u, "Libraries");
    nodes(&mut u);
    click(&mut u, "accent");
    let doc = u.app.session.doc().unwrap();
    let n = doc.node(t).unwrap();
    assert_eq!(character_fills(n).as_ref(), Some(&n.fills), "the characters show the layer's fills, the bound ones");
    assert_eq!(n.fills.len(), 2, "the two paints the characters showed: {:?}", n.fills);
    assert!(paint_binding_key(n, true, 1).and_then(|k| n.bound.get(k)).is_some(), "the second paint is bound: {:?}", n.bound);
    assert!(paint_binding_key(n, true, 0).is_none(), "the first is left alone: {:?}", n.bound);
}

// The same text: a colour style picked in Libraries is what its characters show.
#[test]
fn a_colour_style_from_libraries_shows_on_a_texts_characters() {
    use figcraft_engine::cmd::lists::character_fills;
    let mut s = Session::new();
    let t = id(s.execute("text.create", &json!({"text": "Grey", "x": 20, "y": 20, "props": {"fill": "#777777"}})).unwrap());
    s.execute("text.style", &json!({"id": t, "start": 0, "end": 4, "textFills": ["#FF0000", "#0000FF"]})).unwrap();
    s.execute("style.create", &json!({"type": "paint", "name": "Brand", "value": [{"type": "solid", "color": "#00FF00"}]})).unwrap();
    s.execute("select.set", &json!({"ids": [t]})).unwrap();
    let mut u = Ui::new(s);
    u.app.ui.style_grid = false;
    u.app.ui.picker = Some(PickerTarget::Paint { fills: true, index: 1, ids: vec![t] });
    click(&mut u, "Libraries");
    nodes(&mut u);
    click(&mut u, "Brand");
    let doc = u.app.session.doc().unwrap();
    let n = doc.node(t).unwrap();
    let green = figcraft_color::Color::from_hex("#00FF00").unwrap();
    let shown = character_fills(n).unwrap_or_default();
    assert!(n.styles.fill.is_some(), "the layer links to the style");
    assert_eq!(shown.len(), 1, "the characters show the style's one paint: {shown:?}");
    assert_eq!(shown.first().and_then(|p| p.solid_color()).map(|c| c.to_rgba8()), Some(green.to_rgba8()));
}

/// Swatches drawn in the picker: 14 pt squares with a 1 pt outline.
fn swatches(u: &mut Ui) -> usize {
    let picker = u.ctx.memory(|m| m.area_rect(crate::colorpicker::window_id())).expect("the picker is open");
    u.frame_output(vec![])
        .shapes
        .iter()
        .filter(|c| match &c.shape {
            Shape::Rect(r) => {
                r.stroke.width == 1.0 && (r.rect.width() - 14.0).abs() < 0.01 && (r.rect.height() - 14.0).abs() < 0.01 && picker.contains_rect(r.rect)
            }
            _ => false,
        })
        .count()
}

#[test]
fn the_dropdown_shows_the_pages_colours_or_the_recent_ones() {
    let mut u = picker_on_grey_text(None, None);
    let recent = ["#FF0000", "#00FF00", "#0000FF", "#FFFF00", "#00FFFF", "#FF00FF", "#123456"];
    for hex in recent {
        u.app.session.recent_colors.push(figcraft_color::Color::from_hex(hex).unwrap());
    }
    nodes(&mut u);
    let page = swatches(&mut u);
    assert!(page > 0 && page < recent.len(), "the page's few colours show first: {page}");
    click(&mut u, "On this page");
    click(&mut u, "Recent colors");
    nodes(&mut u);
    assert_eq!(swatches(&mut u), recent.len(), "then only the recent ones");
    // Without recent colours the dropdown falls back to the page's.
    u.app.session.recent_colors.clear();
    nodes(&mut u);
    assert_eq!(swatches(&mut u), page);
}
