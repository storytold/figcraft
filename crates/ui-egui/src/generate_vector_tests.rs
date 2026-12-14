//! Generate a vector from a description in the window: what the model is asked, and how its
//! answer goes back to `vector.generate`.

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::generate_vector::{import_params, placed, request_text};

/// The `stroke-width` the request asks the model for (NaN when it asks for none).
fn asked_weight(text: &str) -> f64 {
    text.split("stroke-width=\"").nth(1).and_then(|rest| rest.split('"').next()).and_then(|w| w.parse().ok()).unwrap_or(f64::NAN)
}

#[test]
fn a_given_stroke_weight_is_asked_for_on_the_drawing_grid() {
    let default = asked_weight(&request_text("a gear", 24.0, None));
    // The same weight on a larger icon is thinner on the grid the model draws on.
    let large = asked_weight(&request_text("a gear", 96.0, Some(2.0)));
    let small = asked_weight(&request_text("a gear", 12.0, Some(2.0)));
    assert!(large < default && default < small, "{large} {default} {small}");
    let text = request_text("a gear", 24.0, None);
    assert!(text.contains("a gear") && text.contains("stroke-linecap=\"round\""), "{text}");
}

#[test]
fn the_answer_goes_back_with_the_place_and_weight_asked_for() {
    let request = json!({"doc": 1, "prompt": "a gear", "size": 48.0, "stroke": 3.0, "parent": 7, "page": 2, "x": 50.0, "y": 20.0});
    let answer = "Sure!\n```svg\n<svg xmlns=\"http://www.w3.org/2000/svg\"><circle r=\"2\"/></svg>\n```";
    let p = import_params(&request, answer, |_| true).unwrap_or(Value::Null);
    assert_eq!(p["svg"], "<svg xmlns=\"http://www.w3.org/2000/svg\"><circle r=\"2\"/></svg>");
    assert_eq!(
        (&p["prompt"], &p["size"], &p["stroke"], &p["parent"], &p["x"]),
        (&json!("a gear"), &json!(48.0), &json!(3.0), &json!(7), &json!(50.0))
    );

    // The frame was deleted meanwhile: the page it was on, at the middle of the view.
    let p = import_params(&request, answer, |id| id == 2).unwrap_or(Value::Null);
    assert!(p["svg"].is_string() && p["parent"] == json!(2) && p.get("x").is_none() && p.get("y").is_none(), "{p}");
    // Its page too: wherever the command puts it now.
    let p = import_params(&request, answer, |_| false).unwrap_or(Value::Null);
    assert!(p["svg"].is_string() && p.get("parent").is_none() && p.get("x").is_none(), "{p}");

    // On the page with no weight given: none goes back, and the page's point does.
    let request = json!({"doc": 1, "prompt": "a gear", "size": 24.0, "stroke": null, "parent": 2, "page": 2, "x": 5.0, "y": 6.0});
    let p = import_params(&request, answer, |_| true).unwrap_or(Value::Null);
    assert!(p.get("stroke").is_none() && p["parent"] == json!(2) && p["x"] == json!(5.0), "{p}");

    assert!(import_params(&request, "I can't draw that.", |_| true).is_err());
    // An answer cut off before `</svg>` still goes to the importer, which says what is wrong.
    let p = import_params(&request, "<svg xmlns=\"http://www.w3.org/2000/svg\"><circle r=\"2\"/>", |_| true).unwrap_or(Value::Null);
    assert!(p["svg"].as_str().is_some_and(|s| s.starts_with("<svg")), "{p}");
}

/// A window connected to a stand-in model that answers `answer`, with `typed` in the composer,
/// after asking for it to be drawn from the composer and waiting for the drawing to be placed or
/// refused.
fn generate_from_the_composer(answer: &str, typed: &str) -> Option<crate::FigApp> {
    generate_ending(answer, "stop", typed)
}

/// [`generate_from_the_composer`] with a model whose answer ends for `finish` ("length": cut off).
fn generate_ending(answer: &str, finish: &'static str, typed: &str) -> Option<crate::FigApp> {
    let mut app = crate::FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
    crate::rename_layers_tests::connect_ending(&mut app, answer.to_string(), finish)?;
    app.chat.draft = typed.to_string();
    app.run("vector.generate", json!({"prompt": typed.trim()}))?;
    let deadline = Instant::now() + Duration::from_secs(20);
    while app.chat.vector_job.is_some() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
        crate::chat::publish_model(&mut app);
    }
    Some(app)
}

fn layers_on_page(app: &crate::FigApp) -> usize {
    app.session.page().ok().and_then(|p| app.session.doc().ok()?.node(p).map(|n| n.children.len())).unwrap_or(0)
}

#[test]
fn a_failed_drawing_leaves_the_description_in_the_composer() {
    let app = generate_from_the_composer("I can't draw that.", "a settings gear").expect("a stand-in model");
    assert!(app.chat.vector_job.is_none(), "the model answered");
    assert_eq!(app.chat.draft, "a settings gear");
    assert_eq!(layers_on_page(&app), 0);
}

#[test]
fn a_placed_drawing_uses_the_description_up() {
    let gear = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"#000\" stroke-width=\"2\"><circle cx=\"12\" cy=\"12\" r=\"3\"/><path d=\"M12 2v3M12 19v3\"/></svg>";
    let app = generate_from_the_composer(gear, " a settings gear ").expect("a stand-in model");
    assert!(app.chat.vector_job.is_none(), "the model answered");
    assert_eq!(layers_on_page(&app), 1, "placed");
    assert!(app.chat.draft.is_empty());
}

#[test]
fn an_answer_cut_off_at_the_length_limit_says_what_the_importer_found_and_places_nothing() {
    let cut = "```svg\n<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"#000\"><circle cx=\"12\" cy=\"12\" r=\"3\"/><path d=\"M12 2v3M1";
    let app = generate_ending(cut, "length", "a settings gear").expect("a stand-in model");
    assert!(app.chat.vector_job.is_none(), "the model answered");
    assert_eq!(layers_on_page(&app), 0, "nothing placed");
    assert_eq!(app.chat.draft, "a settings gear");
    let said = app.ui.toast.as_ref().map(|(m, _)| m.clone()).unwrap_or_default();
    assert!(said.contains(figcraft_agent::CUT_SHORT) && said.contains("can't be imported"), "{said}");
}

#[test]
fn what_the_importer_left_out_is_said_after_placing() {
    let clean = placed(&json!({"id": 3, "notes": []}));
    let partial = placed(&json!({"id": 3, "notes": ["a filter was left out"]}));
    assert!(clean.contains("Enter"), "{clean}");
    assert!(partial.contains("a filter was left out") && partial != clean, "{partial}");
}
