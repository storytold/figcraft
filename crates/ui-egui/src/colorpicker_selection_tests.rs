//! The colour picker of a layer's paint or effect closes when that layer is no longer the
//! selection, so it never keeps editing a layer that was deselected (#396).

use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::json;

use crate::colorpicker::PickerTarget;
use crate::layers_drag_tests::Ui;

fn rect(s: &mut Session, x: f64) -> NodeId {
    let v = s.execute("shape.rectangle", &json!({"x": x, "y": 0, "width": 20, "height": 20})).unwrap();
    NodeId(v["id"].as_u64().unwrap())
}

fn two() -> (Ui, NodeId, NodeId) {
    let mut s = Session::new();
    let a = rect(&mut s, 0.0);
    let b = rect(&mut s, 40.0);
    s.execute("select.set", &json!({"ids": [a]})).unwrap();
    (Ui::new(s), a, b)
}

#[test]
fn picker_closes_when_its_layer_is_deselected() {
    for effect in [false, true] {
        let (mut u, a, _) = two();
        let target = if effect {
            u.app.run("effect.add", json!({"ids": [a], "type": "dropShadow"}));
            PickerTarget::Effect { ids: vec![a], index: 0, secondary: false }
        } else {
            PickerTarget::Paint { fills: true, index: 0, ids: vec![a] }
        };
        u.app.ui.picker = Some(target.clone());
        u.frame(vec![]);
        u.frame(vec![]);
        assert_eq!(u.app.ui.picker, Some(target.clone()), "the picker opens while its layer is selected");
        u.app.run("select.none", json!({}));
        u.frame(vec![]);
        u.frame(vec![]);
        assert!(u.app.ui.picker.is_none(), "deselecting closes {target:?}");
    }
}

#[test]
fn picker_closes_when_another_layer_is_selected() {
    let (mut u, a, b) = two();
    u.app.ui.picker = Some(PickerTarget::Paint { fills: true, index: 0, ids: vec![a] });
    u.frame(vec![]);
    u.app.run("select.set", json!({"ids": [b]}));
    u.frame(vec![]);
    u.frame(vec![]);
    assert!(u.app.ui.picker.is_none(), "selecting another layer closes the picker: {:?}", u.app.ui.picker);
}

#[test]
fn clicking_the_swatch_again_closes_the_picker() {
    let (mut u, a, _) = two();
    u.app.run("fill.add", json!({"ids": [a], "color": "#00FF00"}));
    let target = PickerTarget::Paint { fills: true, index: 0, ids: vec![a] };
    u.app.toggle_picker(target.clone(), Some(egui::Rect::from_min_size(egui::pos2(1250.0, 200.0), egui::vec2(16.0, 16.0))));
    u.frame(vec![]);
    u.frame(vec![]);
    assert_eq!(u.app.ui.picker, Some(target.clone()), "the swatch opens the picker");
    u.app.toggle_picker(target.clone(), Some(egui::Rect::from_min_size(egui::pos2(1250.0, 200.0), egui::vec2(16.0, 16.0))));
    u.frame(vec![]);
    assert!(u.app.ui.picker.is_none(), "the same swatch toggles it shut");
    // Another paint of the same layer opens the picker for that one.
    let second = PickerTarget::Paint { fills: true, index: 1, ids: vec![a] };
    u.app.toggle_picker(second.clone(), Some(egui::Rect::from_min_size(egui::pos2(1250.0, 200.0), egui::vec2(16.0, 16.0))));
    u.frame(vec![]);
    assert_eq!(u.app.ui.picker, Some(second), "another paint opens the picker for it");
}

// Regression test for #237: the "On this page" swatches wrapped onto rows that started at the picker's
// left edge (only the first row was indented) and ran past its right edge.
#[test]
fn wrapped_page_colour_swatches_stay_inset_inside_the_picker() {
    use egui::Shape;
    let mut s = Session::new();
    let mut first = None;
    for i in 0..40 {
        let v = s
            .execute(
                "shape.rectangle",
                &json!({"x": i * 30, "y": 0, "width": 20, "height": 20, "props": {"fill": format!("#{:02X}{:02X}80", i * 6, 255 - i * 6)}}),
            )
            .unwrap();
        first.get_or_insert(NodeId(v["id"].as_u64().unwrap()));
    }
    let a = first.unwrap();
    s.execute("select.set", &json!({"ids": [a]})).unwrap();
    let mut u = Ui::new(s);
    u.app.ui.picker = Some(PickerTarget::Paint { fills: true, index: 0, ids: vec![a] });
    for _ in 0..3 {
        u.frame(vec![]);
    }
    let out = u.frame_output(vec![]);
    // The picker is the only floating window open: its area is the picker's own id, which the style
    // picker also looks up to tell a press in here from one outside.
    let picker = u.ctx.memory(|m| m.area_rect(crate::colorpicker::window_id())).expect("the picker is open");
    // A swatch is a 14 pt square with a 1 pt outline.
    let swatches: Vec<egui::Rect> = out
        .shapes
        .iter()
        .filter_map(|c| match &c.shape {
            Shape::Rect(r) if r.stroke.width == 1.0 && (r.rect.width() - 14.0).abs() < 0.01 && (r.rect.height() - 14.0).abs() < 0.01 => Some(r.rect),
            _ => None,
        })
        .filter(|r| picker.contains_rect(*r))
        .collect();
    let mut rows: Vec<f32> = swatches.iter().map(|r| r.min.y).collect();
    rows.sort_by(f32::total_cmp);
    rows.dedup_by(|a, b| (*a - *b).abs() < 1.0);
    assert!(rows.len() >= 2, "expected the page colours to wrap onto several rows, got {} swatches in {} row(s)", swatches.len(), rows.len());
    for r in &swatches {
        assert!(
            r.min.x >= picker.min.x + 16.0 - 0.5 && r.max.x <= picker.max.x - 16.0 + 0.5,
            "swatch {r:?} is not inset 16 pt from both sides of the picker {picker:?}"
        );
    }
}

#[test]
fn opening_the_first_picker_preserves_the_active_text_undo_interaction() {
    let mut s = Session::new();
    let text = NodeId(s.execute("text.create", &json!({"text": "Hi"})).unwrap()["id"].as_u64().unwrap());
    let mut app = crate::FigApp::new(s, Box::new(crate::NoServices));
    figcraft_engine::textedit::begin(&mut app.session, text, Some(2), false).unwrap();
    figcraft_engine::textedit::insert(&mut app.session, "a").unwrap();
    let depth = app.session.undo_depth();
    app.open_picker(PickerTarget::TextRange { id: text, start: 0, end: 2 }, None);
    assert!(app.session.ds().unwrap().interaction.is_some());
    assert_eq!(app.session.undo_depth(), depth);
    figcraft_engine::textedit::insert(&mut app.session, "b").unwrap();
    figcraft_engine::textedit::end(&mut app.session).unwrap();
    app.session.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(app.session.doc().unwrap().node(text).unwrap().kind.text().unwrap().characters, "Hi");
}

#[test]
fn the_picker_uses_the_fitted_sidebar_edge() {
    use egui::{Pos2, RawInput, Rect, vec2};
    let (mut u, a, _) = two();
    u.app.ui.right_width = 480.0;
    u.app.open_picker(PickerTarget::Paint { fills: true, index: 0, ids: vec![a] }, None);
    for _ in 0..6 {
        u.frame_raw(RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 900.0))), ..Default::default() });
    }
    let sidebar = u.app.ui.right_panel_rect.unwrap();
    assert!(sidebar.width() < u.app.ui.right_width, "the requested width does not fit");
    let pop = u.app.ui.picker_popover.as_ref().unwrap();
    assert!((pop.rect.max.x - (sidebar.min.x - 8.0)).abs() < 1.0, "{:?} beside {sidebar:?}", pop.rect);
}

#[test]
fn moved_page_effect_and_text_range_swatches_still_toggle_the_picker_closed() {
    use egui::{Id, Pos2};
    for kind in ["page", "effect", "text"] {
        let (mut u, a, _) = two();
        let target = match kind {
            "page" => {
                u.app.session.execute("select.none", &json!({})).unwrap();
                PickerTarget::PageBackground
            }
            "effect" => {
                u.app.session.execute("effect.add", &json!({"id":a,"type":"dropShadow"})).unwrap();
                u.ctx.data_mut(|d| d.insert_temp(Id::unique(("fx_open", 0usize)), true));
                PickerTarget::Effect { ids: vec![a], index: 0, secondary: false }
            }
            _ => {
                let text = NodeId(u.app.session.execute("text.create", &json!({"text":"Hello"})).unwrap()["id"].as_u64().unwrap());
                figcraft_engine::textedit::begin(&mut u.app.session, text, None, false).unwrap();
                PickerTarget::TextRange { id: text, start: 0, end: 5 }
            }
        };
        u.app.open_picker(target, None);
        for _ in 0..5 {
            u.frame(vec![]);
        }
        let before = u.app.ui.picker_button.expect(kind);
        u.app.ui.right_width = 360.0;
        for _ in 0..5 {
            u.frame(vec![]);
        }
        let after = u.app.ui.picker_button.expect(kind);
        assert!((after.min.x - before.min.x).abs() > 50.0, "{kind}: swatch moves");
        u.button(after.center(), true);
        u.button(after.center(), false);
        u.frame(vec![egui::Event::PointerMoved(Pos2::new(1430.0, 890.0))]);
        assert!(u.app.ui.picker.is_none(), "{kind}: the moved swatch closes it");
    }
}

#[test]
fn a_press_in_the_gradient_variable_picker_keeps_the_colour_picker_open() {
    use egui::{Pos2, RawInput, Rect, pos2, vec2};
    let (mut u, a, _) = two();
    u.app.session.execute("fill.set", &json!({"id":a,"paint":{"type":"linearGradient","stops":["#ff0000","#0000ff"]}})).unwrap();
    u.app.open_picker(PickerTarget::Paint { fills: true, index: 0, ids: vec![a] }, None);
    for _ in 0..5 {
        u.frame(vec![]);
    }
    // Open the same child picker used by a gradient stop, away from the parent's card.
    let _ = u.ctx.run_ui(RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0))), ..Default::default() }, |ui| {
        crate::variable_ui::open(ui, &[a], "fills/0/stops/0/color", figcraft_doc::VariableType::Color, pos2(500.0, 180.0));
    });
    for _ in 0..5 {
        u.frame(vec![]);
    }
    let child = crate::variable_ui::picker_rect(&u.ctx).unwrap();
    let at = child.min + vec2(30.0, 20.0);
    assert!(!u.app.ui.picker_popover.as_ref().unwrap().rect.contains(at));
    u.button(at, true);
    assert!(u.app.ui.picker.is_some(), "the child variable picker is part of the interaction");
    u.button(at, false);
}

#[test]
fn dragging_a_gradient_handle_on_the_canvas_keeps_the_picker_open() {
    // #1852: the handles belong to the picker, so the press that starts a drag is not a press
    // outside it: the picker and the handles stay, the drag is one undo step, and a press elsewhere
    // on the layer still closes it.
    let mut s = Session::new();
    let a = NodeId(s.execute("shape.rectangle", &json!({"x": 100, "y": 100, "width": 200, "height": 200})).unwrap()["id"].as_u64().unwrap());
    s.execute("fill.set", &json!({"id": a, "paint": {"type": "linearGradient", "stops": ["#ff0000", "#0000ff"]}})).unwrap();
    s.execute("select.set", &json!({"ids": [a]})).unwrap();
    let mut u = Ui::new(s);
    let target = PickerTarget::Paint { fills: true, index: 0, ids: vec![a] };
    u.app.open_picker(target.clone(), None);
    for _ in 0..5 {
        u.frame(vec![]);
    }
    assert_eq!(u.app.ui.picker, Some(target.clone()));
    let depth = u.app.session.undo_depth().0;
    let from_handle = |u: &Ui| match &u.app.session.doc().unwrap().node(a).unwrap().fills[0].kind {
        figcraft_color::PaintKind::Gradient(g) => g.from,
        _ => panic!("the fill is a gradient"),
    };
    assert_eq!(from_handle(&u), (0.5, 0.0), "a linear gradient starts at the top middle");
    // Drag the start handle from the top middle of the layer to its left middle.
    let from = u.app.to_screen(200.0, 100.0);
    let to = u.app.to_screen(100.0, 200.0);
    u.button(from, true);
    assert_eq!(u.app.ui.picker, Some(target.clone()), "the press on the handle keeps the picker open");
    for _ in 0..2 {
        u.frame(vec![egui::Event::PointerMoved(to)]);
    }
    assert_eq!(u.app.ui.picker, Some(target.clone()), "and so does the drag");
    let (x, y) = from_handle(&u);
    assert!(x.abs() < 0.02 && (y - 0.5).abs() < 0.02, "the handle followed the pointer: ({x}, {y})");
    u.button(to, false);
    u.frame(vec![]);
    assert_eq!(u.app.ui.picker, Some(target.clone()), "released, the picker is still open");
    assert_eq!(u.app.session.undo_depth().0, depth + 1, "the drag is one undo step");
    // A press on the layer away from its handles is still a press outside the picker.
    let body = u.app.to_screen(250.0, 250.0);
    u.button(body, true);
    u.button(body, false);
    u.frame(vec![]);
    assert!(u.app.ui.picker.is_none(), "a plain canvas press closes it");
}

#[test]
fn a_gradient_drag_released_off_the_canvas_ends_there() {
    // A handle drag whose button goes up over the sidebar or over the picker itself ends there:
    // the edit commits, the picker stays, and the next press on the canvas is a plain press (it
    // closes the picker) rather than a move of the handle to wherever it landed.
    for over in ["sidebar", "picker"] {
        let mut s = Session::new();
        let a = NodeId(s.execute("shape.rectangle", &json!({"x": 100, "y": 100, "width": 200, "height": 200})).unwrap()["id"].as_u64().unwrap());
        s.execute("fill.set", &json!({"id": a, "paint": {"type": "linearGradient", "stops": ["#ff0000", "#0000ff"]}})).unwrap();
        s.execute("select.set", &json!({"ids": [a]})).unwrap();
        let mut u = Ui::new(s);
        let target = PickerTarget::Paint { fills: true, index: 0, ids: vec![a] };
        u.app.open_picker(target.clone(), None);
        for _ in 0..5 {
            u.frame(vec![]);
        }
        let depth = u.app.session.undo_depth().0;
        let from_handle = |u: &Ui| match &u.app.session.doc().unwrap().node(a).unwrap().fills[0].kind {
            figcraft_color::PaintKind::Gradient(g) => g.from,
            _ => panic!("the fill is a gradient"),
        };
        u.button(u.app.to_screen(200.0, 100.0), true);
        u.frame(vec![egui::Event::PointerMoved(u.app.to_screen(100.0, 200.0))]);
        assert!(crate::handles::gradient_dragging(&u.ctx), "{over}: the handle is being dragged");
        let spot = match over {
            "sidebar" => u.app.ui.right_panel_rect.unwrap().center(),
            _ => u.app.ui.picker_popover.as_ref().unwrap().rect.center(),
        };
        if over == "picker" {
            assert!(u.app.canvas.rect.contains(spot), "the picker lies over the canvas");
        } else {
            assert!(!u.app.canvas.rect.contains(spot), "the sidebar is off the canvas");
        }
        u.button(spot, false);
        u.frame(vec![]);
        assert!(!crate::handles::gradient_dragging(&u.ctx), "{over}: the release ended the drag");
        assert_eq!(u.app.ui.picker, Some(target.clone()), "{over}: the picker is still open");
        assert_eq!(u.app.session.undo_depth().0, depth + 1, "{over}: the drag is one undo step");
        let moved = from_handle(&u);
        assert!(moved.0.abs() < 0.02 && (moved.1 - 0.5).abs() < 0.02, "{over}: the handle stayed where it was dragged: {moved:?}");
        // The next press on the layer is a plain one: the handle stays put and the picker closes.
        let body = u.app.to_screen(250.0, 250.0);
        u.button(body, true);
        u.frame(vec![]);
        assert_eq!(from_handle(&u), moved, "{over}: a later press doesn't move the handle");
        assert!(u.app.ui.picker.is_none(), "{over}: a later press closes the picker as any outside press does");
        u.button(body, false);
    }
}

/// A rectangle with a linear gradient fill, selected, its picker open and the canvas settled; a
/// second layer drawn after it leaves an undo step that isn't the gradient's. Rulers on or off.
fn gradient_ui(rulers: bool) -> Ui {
    let mut s = Session::new();
    if rulers {
        s.execute("view.rulers", &json!({"on": true})).unwrap();
    }
    let a = NodeId(s.execute("shape.rectangle", &json!({"x": 100, "y": 100, "width": 200, "height": 200})).unwrap()["id"].as_u64().unwrap());
    s.execute("fill.set", &json!({"id": a, "paint": {"type": "linearGradient", "stops": ["#ff0000", "#0000ff"]}})).unwrap();
    s.execute("shape.rectangle", &json!({"x": 400, "y": 100, "width": 20, "height": 20})).unwrap();
    s.execute("select.set", &json!({"ids": [a]})).unwrap();
    let mut u = Ui::new(s);
    u.app.open_picker(PickerTarget::Paint { fills: true, index: 0, ids: vec![a] }, None);
    for _ in 0..5 {
        u.frame(vec![]);
    }
    u
}

#[test]
fn a_gradient_drag_released_over_a_ruler_ends_there() {
    // The rulers take the pointer on the canvas before the handles do: the release still ends the
    // drag, as one undo step, instead of leaving it waiting for the next press.
    let mut u = gradient_ui(true);
    let depth = u.app.session.undo_depth().0;
    u.button(u.app.to_screen(200.0, 100.0), true);
    u.frame(vec![egui::Event::PointerMoved(u.app.to_screen(100.0, 200.0))]);
    assert!(crate::handles::gradient_dragging(&u.ctx), "the handle is being dragged");
    let r = u.app.canvas.rect;
    let ruler = egui::Pos2::new(r.min.x + 5.0, r.center().y);
    assert!(!u.app.ui.picker_popover.as_ref().unwrap().rect.contains(ruler), "the ruler is not under the picker");
    u.button(ruler, false);
    assert!(!crate::handles::gradient_dragging(&u.ctx), "the release over the ruler ended the drag");
    assert_eq!(u.app.session.undo_depth().0, depth + 1, "the drag is one undo step");
}

#[test]
fn a_gradient_drag_whose_gesture_closes_under_the_held_button_stops_editing() {
    // Escape (the picker closes and commits) or Undo ends the gesture while the button is still
    // down: moving on edits nothing more, rather than adding an undo step every frame.
    for close in ["escape", "undo"] {
        let mut u = gradient_ui(false);
        u.button(u.app.to_screen(200.0, 100.0), true);
        u.frame(vec![egui::Event::PointerMoved(u.app.to_screen(100.0, 200.0))]);
        assert!(crate::handles::gradient_dragging(&u.ctx), "{close}: the handle is being dragged");
        if close == "escape" {
            crate::colorpicker::close(&mut u.app);
        } else {
            assert!(u.app.session.undo().unwrap(), "{close}: there is a step to undo");
        }
        let depth = u.app.session.undo_depth().0;
        let doc = u.app.session.doc().unwrap().clone();
        for k in 1..=4 {
            u.frame(vec![egui::Event::PointerMoved(u.app.to_screen(100.0 + 20.0 * f64::from(k), 200.0))]);
        }
        assert!(!crate::handles::gradient_dragging(&u.ctx), "{close}: the drag is over");
        assert_eq!(u.app.session.undo_depth().0, depth, "{close}: no undo step a frame");
        assert!(*u.app.session.doc().unwrap() == doc, "{close}: the gradient stays where the gesture left it");
        u.button(u.app.to_screen(180.0, 200.0), false);
    }
}

/// Whether `shape` is painted in `col`, as a fill or a stroke.
fn painted_in(shape: &egui::Shape, col: egui::Color32) -> bool {
    use egui::epaint::ColorMode;
    match shape {
        egui::Shape::Path(p) => p.fill == col || matches!(p.stroke.color, ColorMode::Solid(c) if c == col),
        egui::Shape::Rect(r) => r.fill == col || r.stroke.color == col,
        egui::Shape::LineSegment { stroke, .. } => stroke.color == col,
        egui::Shape::Circle(c) => c.fill == col || c.stroke.color == col,
        egui::Shape::Vec(v) => v.iter().any(|s| painted_in(s, col)),
        _ => false,
    }
}

/// How many shapes painted in `col` this frame draws inside `area`. On the page those are the
/// selection's frame, its handles and a text's coloured selection.
fn painted_around(out: &egui::FullOutput, area: egui::Rect, col: egui::Color32) -> usize {
    out.shapes.iter().filter(|c| painted_in(&c.shape, col) && c.shape.visual_bounding_rect().intersects(area)).count()
}

/// A text layer's box on screen, with room for its handles.
fn text_area(u: &Ui, id: NodeId) -> egui::Rect {
    let b = u.app.session.doc().unwrap().world_bounds(id).unwrap();
    egui::Rect::from_two_pos(u.app.to_screen(b.x0, b.y0), u.app.to_screen(b.x1, b.y1)).expand(20.0)
}

fn selected_text(s: &mut Session) -> NodeId {
    let id =
        NodeId(s.execute("text.create", &json!({"text": "Hello", "x": 300, "y": 200, "props": {"fontSize": 48}})).unwrap()["id"].as_u64().unwrap());
    s.execute("select.set", &json!({"ids": [id]})).unwrap();
    id
}

// The colour picker only hides the selection while it is being used: opening it leaves the frame in
// view, and the press/drag on its controls hides it. A text makes this matter: its frame runs
// through the glyphs and its selection is tinted.
#[test]
fn a_selected_texts_frame_hides_only_while_its_colour_picker_is_used() {
    let mut s = Session::new();
    let text = selected_text(&mut s);
    let mut u = Ui::new(s);
    let area = text_area(&u, text);
    let accent = crate::theme::canvas_accent(&u.ctx);
    assert!(painted_around(&u.frame_output(vec![]), area, accent) > 0, "the selected text's frame shows");

    let target = PickerTarget::Paint { fills: true, index: 0, ids: vec![text] };
    u.app.open_picker(target.clone(), None);
    for _ in 0..3 {
        u.frame(vec![]);
    }
    assert_eq!(u.app.ui.picker, Some(target.clone()), "the picker is open");
    assert!(painted_around(&u.frame_output(vec![]), area, accent) > 0, "an open picker alone leaves the frame in view");

    // A press alone changes nothing; dragging the saturation/value square uses the picker.
    let square = u.ctx.read_response(egui::Id::unique("cp_sv")).expect("the saturation/value square").rect;
    let from = square.center();
    let to = from + egui::vec2(12.0, 8.0);
    u.button(from, true);
    assert!(painted_around(&u.frame_output(vec![]), area, accent) > 0, "holding the palette still leaves the frame");
    u.frame(vec![egui::Event::PointerMoved(to)]);
    assert_eq!(painted_around(&u.frame_output(vec![]), area, accent), 0, "dragging the palette hides the frame");
    u.button(to, false);
    assert_eq!(u.app.ui.picker, Some(target), "releasing does not close the picker");
    assert!(painted_around(&u.frame_output(vec![]), area, accent) > 0, "releasing brings the frame back");

    // A button in the picker (the blend dropdown) is a click, not a value drag.
    let button = egui::pos2(square.center().x, square.min.y - 30.0);
    u.button(button, true);
    assert!(painted_around(&u.frame_output(vec![]), area, accent) > 0, "holding a picker button leaves the frame");
    u.button(button, false);
}

// The picker's header is its drag handle: moving the card is not choosing a colour.
#[test]
fn dragging_the_picker_by_its_header_does_not_hide_the_selection() {
    let mut s = Session::new();
    let text = selected_text(&mut s);
    let mut u = Ui::new(s);
    let area = text_area(&u, text);
    let accent = crate::theme::canvas_accent(&u.ctx);
    u.app.open_picker(PickerTarget::Paint { fills: true, index: 0, ids: vec![text] }, None);
    for _ in 0..3 {
        u.frame(vec![]);
    }
    let header = u.app.ui.picker_popover.as_ref().expect("the picker is open").header.center();
    let before = u.app.ui.picker_popover.as_ref().unwrap().rect;
    u.button(header, true);
    for k in 1..=5 {
        u.frame(vec![egui::Event::PointerMoved(header - egui::vec2(0.0, 6.0 * k as f32))]);
    }
    assert!(u.app.ui.picker_popover.as_ref().unwrap().rect.min.y < before.min.y - 10.0, "the header drag moved the picker");
    assert!(painted_around(&u.frame_output(vec![]), area, accent) > 0, "moving the picker leaves the frame in view");
    u.button(header - egui::vec2(0.0, 30.0), false);
}

#[test]
fn a_texts_coloured_selection_hides_only_while_its_colour_picker_is_used() {
    let mut s = Session::new();
    let text = selected_text(&mut s);
    // Select all of it: the selection highlight the colour picker's own layer would otherwise wear.
    figcraft_engine::textedit::begin(&mut s, text, None, false).unwrap();
    let mut u = Ui::new(s);
    let area = text_area(&u, text);
    let tint = crate::theme::canvas_accent(&u.ctx).gamma_multiply(0.3);
    assert!(painted_around(&u.frame_output(vec![]), area, tint) > 0, "the text selection is tinted");

    u.app.open_picker(PickerTarget::Paint { fills: true, index: 0, ids: vec![text] }, None);
    for _ in 0..3 {
        u.frame(vec![]);
    }
    assert!(painted_around(&u.frame_output(vec![]), area, tint) > 0, "an open picker alone leaves it tinted");

    let square = u.ctx.read_response(egui::Id::unique("cp_sv")).expect("the saturation/value square").rect;
    let from = square.center();
    let to = from + egui::vec2(10.0, 6.0);
    u.button(from, true);
    assert!(painted_around(&u.frame_output(vec![]), area, tint) > 0, "holding the palette still leaves the tint");
    u.frame(vec![egui::Event::PointerMoved(to)]);
    assert_eq!(painted_around(&u.frame_output(vec![]), area, tint), 0, "dragging the palette hides the tint");
    u.button(to, false);
    assert!(painted_around(&u.frame_output(vec![]), area, tint) > 0, "releasing brings the tint back");
}

// Typing a colour value counts as using the picker even when no mouse button is down.
#[test]
fn a_focused_colour_field_hides_the_selection_while_it_is_edited() {
    let mut s = Session::new();
    let text = selected_text(&mut s);
    let mut u = Ui::new(s);
    let area = text_area(&u, text);
    let accent = crate::theme::canvas_accent(&u.ctx);
    u.app.open_picker(PickerTarget::Paint { fills: true, index: 0, ids: vec![text] }, None);
    for _ in 0..3 {
        u.frame(vec![]);
    }
    assert!(painted_around(&u.frame_output(vec![]), area, accent) > 0, "the frame shows while the picker is idle");

    let hex = u.ctx.read_response(egui::Id::unique("cp_hex").with("click")).expect("the Hex field").rect;
    u.button(hex.center(), true);
    u.button(hex.center(), false);
    for _ in 0..2 {
        u.frame(vec![]);
    }
    assert_eq!(painted_around(&u.frame_output(vec![]), area, accent), 0, "a focused value field hides the frame");
    u.frame(vec![egui::Event::Text("0".into())]);
    assert_eq!(painted_around(&u.frame_output(vec![]), area, accent), 0, "and typing in it keeps the frame hidden");
}

// egui gives every clicked control the keyboard, a palette square and a swatch included. Only a
// text field means the picker is being used: a square that keeps focus must not keep the
// selection hidden after its drag ends.
#[test]
fn a_focused_palette_square_does_not_hide_the_selection() {
    let mut s = Session::new();
    let text = selected_text(&mut s);
    let mut u = Ui::new(s);
    let area = text_area(&u, text);
    let accent = crate::theme::canvas_accent(&u.ctx);
    u.app.open_picker(PickerTarget::Paint { fills: true, index: 0, ids: vec![text] }, None);
    for _ in 0..3 {
        u.frame(vec![]);
    }
    // What egui does to a clicked square.
    u.ctx.memory_mut(|m| m.request_focus(egui::Id::unique("cp_sv")));
    for _ in 0..2 {
        u.frame(vec![]);
    }
    assert!(painted_around(&u.frame_output(vec![]), area, accent) > 0, "focus on a palette square leaves the frame in view");
}

// Scrubbing a field changes the layer live (#1319): its frame and handles step aside meanwhile, as
// they do for the colour picker, so the new value shows on the layer itself.
#[test]
fn scrubbing_a_field_hides_the_selections_frame_until_let_go() {
    let mut s = Session::new();
    let text = selected_text(&mut s);
    let mut u = Ui::new(s);
    let area = text_area(&u, text);
    let accent = crate::theme::canvas_accent(&u.ctx);
    u.ctx.enable_accesskit();
    assert!(painted_around(&u.frame_output(vec![]), area, accent) > 0, "the selected text's frame shows");
    let from = crate::field_tests::label(&mut u, "Rotation");
    u.button(from, true);
    assert!(painted_around(&u.frame_output(vec![]), area, accent) > 0, "a press on the label alone leaves the frame");
    let mut to = from;
    for _ in 0..4 {
        to += egui::vec2(6.0, 0.0);
        u.frame(vec![egui::Event::PointerMoved(to)]);
    }
    assert_eq!(painted_around(&u.frame_output(vec![]), area, accent), 0, "scrubbing hides the frame");
    u.button(to, false);
    assert!(painted_around(&u.frame_output(vec![]), area, accent) > 0, "letting go brings the frame back");
}

#[test]
fn kept_color_picker_follows_the_selected_paint_and_waits_without_a_target() {
    let (mut u, a, b) = two();
    u.app.session.execute("pref.keepColorPickerOpen", &json!({"on": true})).unwrap();
    let paint = |id| PickerTarget::Paint { fills: true, index: 0, ids: vec![id] };
    u.app.open_picker(paint(a), None);
    u.frame(vec![]);
    u.frame(vec![]);
    let at = u.app.to_screen(50.0, 10.0);
    u.button(at, true);
    u.button(at, false);
    u.frame(vec![]);
    assert_eq!(u.app.ui.picker, Some(paint(b)));
    u.ctx.enable_accesskit();
    u.app.run("select.none", json!({}));
    let tree = u.frame_output(vec![]).platform_output.accesskit_update.unwrap();
    assert!(tree.nodes.iter().any(|(_, node)| {
        node.role() == egui::accesskit::Role::Status
            && node.live() == Some(egui::accesskit::Live::Polite)
            && node.label() == Some("Select one layer with a matching fill.")
    }));
    assert!(u.app.ui.picker_popover.is_some(), "the window waits for a new selection");
    assert!(!matches!(u.app.ui.picker, Some(PickerTarget::Paint { .. })), "no stale paint target");
    u.app.run("select.set", json!({"ids": [a]}));
    u.frame(vec![]);
    assert_eq!(u.app.ui.picker, Some(paint(a)));
    crate::shortcut_keys_tests::press(&mut u, egui::Key::Escape, egui::Modifiers::NONE);
    assert!(u.app.ui.picker.is_none());
    assert_eq!(u.app.session.selection(), vec![a], "Escape closes the picker first");
}

#[test]
fn a_kept_picker_does_not_follow_the_same_layer_id_into_another_tab() {
    let (mut u, a, _) = two();
    u.app.session.execute("pref.keepColorPickerOpen", &json!({"on": true})).unwrap();
    u.app.open_picker(PickerTarget::Paint { fills: true, index: 0, ids: vec![a] }, None);
    u.frame(vec![]);
    u.app.run("file.new", json!({}));
    assert_eq!(rect(&mut u.app.session, 10.0), a);
    u.frame(vec![]);
    assert!(u.app.ui.picker.is_none());
}

#[test]
fn a_kept_picker_commits_fields_to_their_layer_before_a_canvas_press_selects_another() {
    for (model, field, draft) in
        [(0usize, egui::Id::unique("cp_hex").with("click"), "FF0000"), (1, egui::Id::unique(("cp_f", "r")).with("field"), "255")]
    {
        let (mut u, a, b) = two();
        u.app.session.execute("pref.keepColorPickerOpen", &json!({"on": true})).unwrap();
        let paint = |id| PickerTarget::Paint { fills: true, index: 0, ids: vec![id] };
        let rgba = |u: &Ui, id| u.app.session.doc().unwrap().node(id).unwrap().fills[0].solid_color().unwrap().to_rgba8();
        let original = rgba(&u, b);
        assert_eq!(rgba(&u, a), original);
        u.ctx.data_mut(|d| d.insert_temp(egui::Id::unique("cp_model"), model));
        u.app.open_picker(paint(a), None);
        for _ in 0..3 {
            u.frame(vec![]);
        }
        let p = u.ctx.read_response(field).unwrap().rect.center();
        u.button(p, true);
        u.button(p, false);
        u.frame(vec![egui::Event::Text(draft.into())]);
        u.frame(vec![]);
        let at = u.app.to_screen(50.0, 10.0);
        u.button(at, true);
        u.button(at, false);
        u.frame(vec![]);
        assert_eq!(u.app.ui.picker, Some(paint(b)));
        assert_eq!(rgba(&u, b), original, "the new selection must not receive {draft}");
        assert_eq!(rgba(&u, a), if model == 0 { [255, 0, 0, 255] } else { [255, original[1], original[2], 255] });
    }
}
