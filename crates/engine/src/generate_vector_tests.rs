//! Generate a vector from a description (`vector.generate`): without a model the command says one
//! is needed; with one the window is asked, with where the drawing goes; the drawing comes back as
//! editable vector layers with their strokes, in one undo step.

use figcraft_doc::*;
use serde_json::{Value, json};

use crate::agent::AgentModel;
use crate::cmd::edit::generate_vector::{import_problem, svg_markup};
use crate::components::tests::{ex, idv};
use crate::{EngineError, Session};

/// A settings gear drawn with round-capped, round-joined strokes on a 24 grid.
const GEAR: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="24" height="24" fill="none" stroke="#000000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
  <circle cx="12" cy="12" r="3"/>
  <path d="M12 2v3M12 19v3M2 12h3M19 12h3M4.9 4.9l2.1 2.1M17 17l2.1 2.1M4.9 19.1L7 17M17 7l2.1-2.1"/>
  <path d="M12 6a6 6 0 1 0 0.01 0z"/>
</svg>"##;

fn node(s: &Session, id: NodeId) -> Node {
    s.doc().unwrap().node(id).unwrap().clone()
}

/// The layers in `id` that draw (not frames or groups), deepest included.
fn drawn(s: &Session, id: NodeId) -> Vec<NodeId> {
    let doc = s.doc().unwrap();
    doc.subtree(id).into_iter().filter(|i| !doc.node(*i).unwrap().kind.is_container()).collect()
}

fn is_vector(s: &Session, id: NodeId) -> bool {
    matches!(node(s, id).kind, NodeKind::Vector { .. })
}

fn points(s: &Session, id: NodeId) -> Vec<(f64, f64)> {
    match &node(s, id).kind {
        NodeKind::Vector { network } => network.vertices.iter().map(|v| (v.x, v.y)).collect(),
        _ => panic!("not a vector"),
    }
}

fn request(s: &Session) -> Option<Value> {
    s.ui_requests.iter().rev().find(|r| r.kind == "agent.generateVector").map(|r| r.data.clone())
}

#[test]
fn without_a_model_the_command_says_one_is_needed() {
    let mut s = Session::new();
    let depth = s.undo_depth().0;
    let err = s.execute("vector.generate", &json!({"prompt": "a settings gear"})).unwrap_err();
    assert!(matches!(&err, EngineError::Disabled(_, why) if why.contains("no AI model")), "{err}");
    // Asked from the Actions palette with no description, the missing model is still what is said.
    let err = s.execute("vector.generate", &json!({})).unwrap_err();
    assert!(matches!(&err, EngineError::Disabled(_, why) if why.contains("no AI model")), "{err}");

    s.agent_model = AgentModel::ToolsOnly;
    let err = s.execute("vector.generate", &json!({"prompt": "a settings gear"})).unwrap_err();
    assert!(matches!(&err, EngineError::Disabled(_, why) if why.contains("command-line agent")), "{err}");

    s.agent_model = AgentModel::Ready;
    s.vector_generating = true;
    let err = s.execute("vector.generate", &json!({"prompt": "a settings gear"})).unwrap_err();
    assert!(matches!(&err, EngineError::Disabled(_, why) if why.contains("already being generated")), "{err}");

    assert!(request(&s).is_none());
    assert_eq!(s.undo_depth().0, depth);
}

#[test]
fn the_window_is_asked_with_the_place_the_drawing_goes() {
    let mut s = Session::new();
    s.agent_model = AgentModel::Ready;
    assert!(s.execute("vector.generate", &json!({"prompt": "  "})).is_err(), "an empty description is refused");

    // Nothing selected: the middle of the view, on the page.
    let page = s.page().unwrap();
    ex(&mut s, "vector.generate", json!({"prompt": "a settings gear", "size": 48}));
    let r = request(&s).unwrap();
    let view = s.ds().unwrap().view.clone();
    assert_eq!((r["x"].as_f64(), r["y"].as_f64()), (Some(view.cx), Some(view.cy)));
    assert_eq!((r["parent"].as_u64(), r["page"].as_u64()), (Some(page.0), Some(page.0)));
    assert_eq!(r["prompt"], "a settings gear");

    // A frame selected: its middle, inside it.
    let frame = s.doc_mut().unwrap().create(page, NodeKind::Frame, "Frame 1", 500.0, 500.0, 200.0, 100.0).unwrap();
    s.set_selection(vec![frame]);
    ex(&mut s, "vector.generate", json!({"prompt": "a settings gear"}));
    let r = request(&s).unwrap();
    assert_eq!((r["parent"].as_u64(), r["page"].as_u64()), (Some(frame.0), Some(page.0)));
    assert_eq!((r["x"].as_f64(), r["y"].as_f64()), (Some(100.0), Some(50.0)));

    // A selected rectangle isn't a place for it: the view.
    let rect = s.doc_mut().unwrap().create(page, NodeKind::Rectangle, "Rectangle 1", 0.0, 0.0, 10.0, 10.0).unwrap();
    s.set_selection(vec![rect]);
    ex(&mut s, "vector.generate", json!({"prompt": "a settings gear"}));
    assert_eq!(request(&s).unwrap()["parent"].as_u64(), Some(page.0));
}

/// The window's answer: the request's place with the drawing, as `generate_vector::import_params`
/// sends it when that place still exists.
fn answer(r: &Value) -> Value {
    json!({"prompt": r["prompt"], "svg": GEAR, "size": r["size"], "parent": r["parent"], "x": r["x"], "y": r["y"]})
}

#[test]
fn the_drawing_goes_where_it_was_asked_for_whatever_is_selected_or_shown_meanwhile() {
    let mut s = Session::new();
    s.agent_model = AgentModel::Ready;
    let page = s.page().unwrap();
    let frame = s.doc_mut().unwrap().create(page, NodeKind::Frame, "Frame 1", 500.0, 500.0, 200.0, 100.0).unwrap();

    // Asked on the page; a frame is selected before the answer: it stays on the page.
    ex(&mut s, "vector.generate", json!({"prompt": "gear"}));
    let on_page = request(&s).unwrap();
    s.set_selection(vec![frame]);
    let id = idv(&ex(&mut s, "vector.generate", answer(&on_page)));
    assert_eq!(node(&s, id).parent, Some(page));

    // Asked in the frame; another page is shown before the answer: it goes in the frame, and what
    // is selected on the page shown stays selected.
    s.set_selection(vec![frame]);
    ex(&mut s, "vector.generate", json!({"prompt": "gear"}));
    let in_frame = request(&s).unwrap();
    ex(&mut s, "page.add", json!({}));
    let other = s.page().unwrap();
    assert_ne!(other, page);
    let rect = s.doc_mut().unwrap().create(other, NodeKind::Rectangle, "Rectangle 1", 0.0, 0.0, 10.0, 10.0).unwrap();
    s.set_selection(vec![rect]);
    let v = ex(&mut s, "vector.generate", answer(&in_frame));
    let id = idv(&v);
    assert_eq!(node(&s, id).parent, Some(frame));
    assert_eq!(v["page"].as_u64(), Some(page.0));
    assert_eq!(s.page().unwrap(), other);
    assert_eq!(s.selection(), vec![rect]);
}

#[test]
fn a_stroked_gear_comes_in_as_editable_vectors_with_its_strokes_in_one_undo_step() {
    let mut s = Session::new();
    let depth = s.undo_depth().0;
    // No model is needed when the drawing is given.
    let v = ex(&mut s, "vector.generate", json!({"prompt": "a settings gear", "svg": format!("```svg\n{GEAR}\n```"), "size": 48}));
    let id = idv(&v);
    assert_eq!(s.undo_depth().0, depth + 1, "one undo step");
    assert_eq!(s.selection(), vec![id]);
    let frame = node(&s, id);
    assert!((frame.width.max(frame.height) - 48.0).abs() < 1e-6, "sized to its longer side");
    assert_eq!(frame.name, "a settings gear");

    // One step takes the whole drawing away, and brings it back.
    ex(&mut s, "edit.undo", json!({}));
    assert!(s.doc().unwrap().node(id).is_none());
    ex(&mut s, "edit.redo", json!({}));
    assert!(s.doc().unwrap().node(id).is_some());

    let layers = drawn(&s, id);
    assert!(layers.len() >= 3 && layers.iter().any(|l| is_vector(&s, *l)), "{layers:?}");
    let stroke_of = |s: &Session, l: NodeId| {
        let n = node(s, l);
        assert!(!n.strokes.is_empty() && n.fills.is_empty(), "stroked, not outlined: {}", n.name);
        (n.stroke.cap_start, n.stroke.cap_end, n.stroke.join, n.stroke.weight)
    };
    let strokes: Vec<_> = layers.iter().map(|l| stroke_of(&s, *l)).collect();
    for (start, end, join, weight) in &strokes {
        assert_eq!((*start, *end, *join), (StrokeCap::Round, StrokeCap::Round, StrokeJoin::Round));
        assert!(*weight > 2.0, "the weight grew with the drawing: {weight}");
    }

    // Every layer opens in vector edit mode (circles become vectors there) with its stroke as it
    // was, and the points move.
    let ids: Vec<u64> = layers.iter().map(|l| l.0).collect();
    ex(&mut s, "vector.edit.begin", json!({"ids": ids}));
    let first = layers[0];
    let before = points(&s, first);
    ex(&mut s, "vector.edit.moveVertices", json!({"vertices": [0], "dx": 3, "dy": 0}));
    ex(&mut s, "vector.edit.end", json!({}));
    assert_ne!(points(&s, first)[0], before[0]);
    assert!(layers.iter().all(|l| is_vector(&s, *l)));
    assert_eq!(layers.iter().map(|l| stroke_of(&s, *l)).collect::<Vec<_>>(), strokes, "the strokes stay");
}

#[test]
fn a_given_stroke_weight_and_a_selected_frame_place_and_draw_it() {
    let mut s = Session::new();
    let page = s.page().unwrap();
    let frame = s.doc_mut().unwrap().create(page, NodeKind::Frame, "Frame 1", 100.0, 100.0, 200.0, 120.0).unwrap();
    s.set_selection(vec![frame]);
    let id = idv(&ex(&mut s, "vector.generate", json!({"prompt": "gear", "svg": GEAR, "size": 32, "stroke": 1.5})));
    let n = node(&s, id);
    assert_eq!(n.parent, Some(frame));
    let (x, y) = (n.transform.as_coeffs()[4], n.transform.as_coeffs()[5]);
    assert_eq!((x + n.width / 2.0, y + n.height / 2.0), (100.0, 60.0), "in the frame's middle");
    for l in drawn(&s, id) {
        assert_eq!(node(&s, l).stroke.weight, 1.5);
    }
}

#[test]
fn a_fill_only_drawing_is_refused_when_a_stroke_width_is_requested() {
    let mut s = Session::new();
    let page = s.page().unwrap();
    let count = node(&s, page).children.len();
    let depth = s.undo_depth().0;
    let filled = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24">
        <circle cx="12" cy="12" r="3"/><path d="M11 2h2v3h-2z"/>
    </svg>"#;
    let err = s.execute("vector.generate", &json!({"prompt": "gear", "svg": filled, "stroke": 1.5})).unwrap_err();
    assert!(matches!(&err, EngineError::BadParams { msg, .. } if msg.contains("no strokes") && msg.contains("Try again")), "{err}");
    assert_eq!(node(&s, page).children.len(), count);
    assert_eq!(s.undo_depth().0, depth);
    let result = ex(&mut s, "vector.generate", json!({"prompt": "gear", "svg": filled}));
    assert_eq!(result["shapes"], 2);
}

#[test]
fn a_requested_stroke_width_preserves_fill_only_details() {
    let mut s = Session::new();
    let mixed = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="2">
        <path d="M12 2v3"/><circle cx="12" cy="12" r="1" fill="black" stroke="none"/>
    </svg>"#;
    let id = idv(&ex(&mut s, "vector.generate", json!({"prompt": "gear", "svg": mixed, "stroke": 1.5})));
    let layers: Vec<Node> = drawn(&s, id).into_iter().map(|l| node(&s, l)).collect();
    assert!(layers.iter().any(|n| n.strokes.is_empty() && !n.fills.is_empty()), "the dot stays filled");
    assert!(layers.iter().any(|n| !n.strokes.is_empty() && n.stroke.weight == 1.5), "the path takes the requested width");
}

#[test]
fn markup_the_importer_cant_read_is_refused_with_its_reason() {
    let mut s = Session::new();
    let page = s.page().unwrap();
    let count = node(&s, page).children.len();
    let depth = s.undo_depth().0;
    for svg in [
        "<svg xmlns=\"http://www.w3.org/2000/svg\"><path d=\"M0 0 L10 10\"</svg>",
        "a gear, as asked",
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\"></svg>",
    ] {
        let err = s.execute("vector.generate", &json!({"prompt": "gear", "svg": svg})).unwrap_err();
        assert!(matches!(&err, EngineError::BadParams { .. }), "{svg}: {err}");
    }
    let err = s.execute("vector.generate", &json!({"prompt": "gear", "svg": "<svg><path d=\"M0 0</svg>"})).unwrap_err();
    assert!(err.to_string().contains("can't be imported"), "{err}");
    // An answer cut off before `</svg>` reaches the importer, which says what is wrong with it.
    let unclosed = "```svg\n<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\"><circle cx=\"12\" cy=\"12\" r=\"3\" stroke=\"#000\"/>";
    let err = s.execute("vector.generate", &json!({"prompt": "gear", "svg": unclosed})).unwrap_err();
    assert!(err.to_string().contains("can't be imported"), "{err}");
    assert_eq!(node(&s, page).children.len(), count);
    assert_eq!(s.undo_depth().0, depth);
    assert!(s.execute("vector.generate", &json!({"prompt": "gear", "svg": GEAR, "size": 0})).is_err());
    assert!(s.execute("vector.generate", &json!({"prompt": "gear", "svg": GEAR, "stroke": -1})).is_err());
}

#[test]
fn a_drawing_for_a_page_not_shown_goes_to_the_middle_of_that_pages_own_view() {
    let mut s = Session::new();
    let first = s.page().unwrap();
    {
        let v = &mut s.ds_mut().unwrap().view;
        (v.cx, v.cy) = (1000.0, 800.0);
    }
    ex(&mut s, "page.add", json!({}));
    let other = s.page().unwrap();
    assert_ne!(other, first);
    {
        let v = &mut s.ds_mut().unwrap().view;
        (v.cx, v.cy) = (-500.0, -300.0);
    }
    // As the window sends it when the frame it was asked for is gone: that frame's page, no point.
    let id = idv(&ex(&mut s, "vector.generate", json!({"prompt": "gear", "svg": GEAR, "parent": first.0})));
    let n = node(&s, id);
    assert_eq!(n.parent, Some(first));
    let (x, y) = (n.transform.as_coeffs()[4] + n.width / 2.0, n.transform.as_coeffs()[5] + n.height / 2.0);
    assert!((x - 1000.0).abs() <= 1.0 && (y - 800.0).abs() <= 1.0, "in the middle of the first page's view: {x}, {y}");
}

#[test]
fn the_importer_says_what_is_wrong_with_cut_off_markup_without_placing_it() {
    let s = Session::new();
    let count = node(&s, s.page().unwrap()).children.len();
    let cut = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\"><circle cx=\"12\" cy=\"12\" r=\"3\"/><path d=\"M1";
    assert!(import_problem(cut).is_some_and(|why| why.contains("can't be imported")));
    assert_eq!(import_problem(GEAR), None);
    assert_eq!(node(&s, s.page().unwrap()).children.len(), count);
}

#[test]
fn text_and_images_are_refused_as_they_have_no_editable_points() {
    let mut s = Session::new();
    let page = s.page().unwrap();
    let count = node(&s, page).children.len();
    let depth = s.undo_depth().0;
    let text = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><text x="2" y="16" font-size="12">Gear</text></svg>"#;
    let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
    let image = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><image width="24" height="24" href="data:image/png;base64,{png}"/></svg>"#
    );
    // Text comes in only where a font draws it; with none, nothing is drawn, which is refused too.
    let text_said = if figcraft_text::fontdb::find_face("Inter", "Regular").is_some() { "text" } else { "no shapes" };
    for (svg, said) in [(text.to_string(), text_said), (image, "image")] {
        let err = s.execute("vector.generate", &json!({"prompt": "gear", "svg": svg})).unwrap_err();
        assert!(matches!(&err, EngineError::BadParams { msg, .. } if msg.contains(said)), "{said}: {err}");
    }
    assert_eq!(node(&s, page).children.len(), count);
    assert_eq!(s.undo_depth().0, depth);
}

#[test]
fn the_svg_is_found_in_an_answer_with_words_around_it() {
    assert_eq!(svg_markup("Here it is:\n```svg\n<svg a=\"1\"><path/></svg>\n```\nEnjoy"), Some("<svg a=\"1\"><path/></svg>"));
    assert_eq!(svg_markup("no drawing"), None);
    // Never closed: the rest of the answer, for the importer to judge.
    assert_eq!(svg_markup("Here:\n<svg a=\"1\"><path/>\n"), Some("<svg a=\"1\"><path/>"));
    assert_eq!(svg_markup("</svg> then <svg>"), Some("<svg>"));
}
