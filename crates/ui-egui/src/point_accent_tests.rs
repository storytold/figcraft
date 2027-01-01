//! A white accent on a dark page (#1776): the canvas accent is then white too, so the handles that
//! show a state by being filled (the selected width point, the end of a progressive blur) take a
//! deeper fill than the white of the ones beside them.

use egui::{Color32, Id, Shape};
use figcraft_doc::{BlurType, Effect, NodeId};
use figcraft_engine::Session;
use serde_json::json;

use crate::layers_drag_tests::Ui;
use crate::theme::ratio;

/// A dark page, the dark theme and a white accent, then `s` on screen.
fn on_a_dark_page_in_white(mut s: Session) -> Ui {
    s.execute("page.setBackground", &json!({"color": "#1E1E1E"})).unwrap();
    s.execute("view.themeDark", &json!({})).unwrap();
    s.execute("pref.accentColor", &json!({"color": "#FFFFFF"})).unwrap();
    Ui::new(s)
}

/// The fills of the filled circles drawn of radius `r`.
fn circles(out: &egui::FullOutput, r: f32) -> Vec<Color32> {
    crate::live_tests::flat(&out.shapes)
        .into_iter()
        .filter_map(|s| match s {
            Shape::Circle(c) if (c.radius - r).abs() < 0.01 && c.fill != Color32::TRANSPARENT => Some(c.fill),
            _ => None,
        })
        .collect()
}

#[test]
fn a_selected_width_point_stands_apart_from_white_in_a_white_accent() {
    let mut s = Session::new();
    let v = s.execute("vector.create", &json!({"points": [[0, 50], [100, 50]], "closed": false})).unwrap()["id"].as_u64().unwrap();
    s.execute("node.set", &json!({"id": v, "props": {"strokes": ["#000000"], "strokeWeight": 10, "strokeAlign": "center"}})).unwrap();
    s.execute("vector.edit.begin", &json!({"id": v})).unwrap();
    s.execute("vector.edit.tool", &json!({"tool": "width"})).unwrap();
    s.execute("vector.edit.widthPoint", &json!({"t": 0.5, "width": 20})).unwrap();
    let mut u = on_a_dark_page_in_white(s);
    u.frame(vec![]);
    let out = u.frame_output(vec![]);
    assert!(u.app.session.ds().unwrap().vector_edit.as_ref().is_some_and(|e| e.width_point.is_some()), "a width point is selected");
    let points = circles(&out, 4.0).into_iter().chain(circles(&out, 5.0)).collect::<Vec<_>>();
    assert!(points.iter().any(|c| ratio(*c, Color32::WHITE) >= 1.5), "the selected width point is filled apart from white: {points:?}");
}

// A near-white accent on a black page fills a selected point close to white: its heavier outline
// still tells it from the unselected handles beside it, with the pointer away.
#[test]
fn a_selected_width_point_has_a_heavier_outline_than_the_handles_beside_it() {
    let mut s = Session::new();
    let v = s.execute("vector.create", &json!({"points": [[0, 50], [100, 50]], "closed": false})).unwrap()["id"].as_u64().unwrap();
    s.execute("node.set", &json!({"id": v, "props": {"strokes": ["#000000"], "strokeWeight": 10, "strokeAlign": "center"}})).unwrap();
    s.execute("vector.edit.begin", &json!({"id": v})).unwrap();
    s.execute("vector.edit.tool", &json!({"tool": "width"})).unwrap();
    s.execute("vector.edit.widthPoint", &json!({"t": 0.5, "width": 20})).unwrap();
    s.execute("page.setBackground", &json!({"color": "#000000"})).unwrap();
    s.execute("view.themeDark", &json!({})).unwrap();
    s.execute("pref.accentColor", &json!({"color": "#D0D0D0"})).unwrap();
    let mut u = Ui::new(s);
    u.frame(vec![]);
    let out = u.frame_output(vec![]);
    let outlines = |r: f32| -> Vec<f32> {
        crate::live_tests::flat(&out.shapes)
            .into_iter()
            .filter_map(|s| match s {
                Shape::Circle(c) if (c.radius - r).abs() < 0.01 && c.stroke.width > 0.0 => Some(c.stroke.width),
                _ => None,
            })
            .collect()
    };
    let (point, handles) = (outlines(4.0), outlines(3.5));
    assert!(!handles.is_empty(), "the width point's side handles are drawn");
    let thinnest = handles.iter().copied().fold(f32::INFINITY, f32::min);
    assert!(point.iter().any(|w| *w > thinnest), "the selected point's outline {point:?} is heavier than the handles' {handles:?}");
}

/// A selected rectangle with a progressive blur whose row is open (its two end handles on the
/// canvas), on a `page` in the dark theme with `accent`: the frame drawn.
fn blur_ends(page: &str, accent: &str) -> egui::FullOutput {
    let mut s = Session::new();
    let r = s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 200, "height": 200})).unwrap()["id"].as_u64().unwrap();
    {
        let doc = s.doc_mut().unwrap();
        let mut blur = Effect::layer_blur();
        if let Some(b) = blur.blur_mut() {
            b.blur_type = BlurType::Progressive;
        }
        doc.node_mut(NodeId(r)).unwrap().effects.push(blur);
        doc.mark_dirty([NodeId(r)]);
    }
    s.execute("select.set", &json!({"ids": [r]})).unwrap();
    s.execute("page.setBackground", &json!({"color": page})).unwrap();
    s.execute("view.themeDark", &json!({})).unwrap();
    s.execute("pref.accentColor", &json!({"color": accent})).unwrap();
    let mut u = Ui::new(s);
    // The blur's row is open in the Design panel: its handles show on the canvas.
    u.ctx.data_mut(|d| d.insert_temp(Id::unique(("fx_open", 0usize)), true));
    u.frame(vec![]);
    u.frame_output(vec![])
}

#[test]
fn a_progressive_blurs_filled_end_stands_apart_from_its_hollow_start_in_a_white_accent() {
    let ends = circles(&blur_ends("#1E1E1E", "#FFFFFF"), 5.0);
    assert!(ends.contains(&Color32::WHITE), "the hollow start is white: {ends:?}");
    assert!(ends.iter().any(|c| ratio(*c, Color32::WHITE) >= 1.5), "the filled end is apart from white: {ends:?}");
}

// A near-white accent on a black page fills the blur's end close to white: the two ends still differ
// by the weight of their outlines.
#[test]
fn a_progressive_blurs_ends_differ_by_their_outlines_in_a_near_white_accent() {
    let out = blur_ends("#000000", "#D0D0D0");
    let edges: Vec<f32> = crate::live_tests::flat(&out.shapes)
        .into_iter()
        .filter_map(|s| match s {
            Shape::Circle(c) if (c.radius - 5.0).abs() < 0.01 && c.stroke.width > 0.0 => Some(c.stroke.width),
            _ => None,
        })
        .collect();
    assert_eq!(edges.len(), 2, "the two ends' outlines: {edges:?}");
    assert!((edges[0] - edges[1]).abs() >= 0.5, "one end's outline is heavier: {edges:?}");
}

/// A frame drawn on a bare context with a white accent on a #1E1E1E page: `draw` paints with the
/// painter, the tokens and the page's accent; what it painted is returned.
fn painted_in_white_on_a_dark_page(draw: impl FnOnce(&egui::Painter, &crate::theme::Tokens, Color32)) -> Vec<Shape> {
    let ctx = egui::Context::default();
    crate::theme::apply(&ctx, crate::theme::Tokens::dark().with_accent(Color32::WHITE));
    crate::theme::set_canvas_page(&ctx, Color32::from_rgb(0x1E, 0x1E, 0x1E));
    let accent = crate::theme::canvas_accent(&ctx);
    assert_eq!(accent, Color32::WHITE, "a white accent stays white on the dark page");
    let mut draw = Some(draw);
    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
        let t = crate::theme::Tokens::get(ui.ctx());
        if let Some(d) = draw.take() {
            d(ui.painter(), &t, accent);
        }
    });
    out.textures_delta.clear();
    crate::live_tests::flat(&out.shapes)
}

/// The colours of the line segments drawn.
fn lines(shapes: &[Shape]) -> Vec<Color32> {
    shapes
        .iter()
        .filter_map(|s| match s {
            Shape::LineSegment { stroke, .. } => Some(stroke.color),
            _ => None,
        })
        .collect()
}

#[test]
fn a_prototype_connection_handles_plus_reads_on_a_white_accent() {
    let shapes = painted_in_white_on_a_dark_page(|p, _, _| crate::canvas::proto_canvas::plus_handle(p, egui::pos2(50.0, 50.0), true));
    let plus = lines(&shapes);
    assert_eq!(plus.len(), 2, "the two arms of the +");
    assert!(plus.iter().all(|c| ratio(*c, Color32::WHITE) >= 4.5), "the + reads on the white handle: {plus:?}");
}

#[test]
fn a_hot_board_or_mind_map_handles_glyph_reads_on_a_white_accent() {
    let mut ink = None;
    painted_in_white_on_a_dark_page(|p, t, accent| ink = Some(crate::canvas::board_connect::paint_disc(p, egui::pos2(50.0, 50.0), true, t, accent)));
    let ink = ink.expect("the disc was painted").color;
    assert!(ratio(ink, Color32::WHITE) >= 4.5, "the glyph {ink:?} reads on the white disc");
    // The mind map's fold control takes its ink by the same rule.
    assert_eq!(crate::theme::ink_on(Color32::WHITE), ink);
}

// A mid-grey page and an accent of the same grey: no fill both carries white and stands out from
// the page, so the draft comment's bubble keeps its shape by an edge that does. In the presenter
// the colour under it is not known: over a prototype of that grey it shows all the same.
#[test]
fn the_draft_comment_bubble_shows_on_a_page_of_the_accents_own_grey() {
    let grey = Color32::from_gray(0x50);
    for (tokens, ground) in [(crate::theme::Tokens::dark(), Some(grey)), (crate::theme::Tokens::light(), None)] {
        let ctx = egui::Context::default();
        crate::theme::apply(&ctx, tokens.with_accent(grey));
        crate::theme::set_canvas_page(&ctx, grey);
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            crate::canvas::comments::paint_draft(ui.painter(), egui::Rect::from_min_size(egui::pos2(40.0, 40.0), egui::vec2(28.0, 28.0)), ground);
        });
        out.textures_delta.clear();
        let shapes = crate::live_tests::flat(&out.shapes);
        let shows = shapes.iter().any(|s| match s {
            Shape::Rect(r) => (r.fill.a() == 255 && ratio(r.fill, grey) >= 3.0) || (r.stroke.width > 0.0 && ratio(r.stroke.color, grey) >= 3.0),
            _ => false,
        });
        assert!(shows, "{ground:?}: the bubble's fill or edge stands out from the grey under it: {shapes:?}");
    }
}
