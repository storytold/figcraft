//! Generate a vector from a description in the window: what the model is asked, and how its
//! answer goes back to `vector.generate`.

use serde_json::{Value, json};

use crate::generate_vector::{import_params, request_text};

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
    let request = json!({"doc": 1, "prompt": "a gear", "size": 48.0, "stroke": 3.0, "parent": 7, "x": 50.0, "y": 20.0});
    let answer = "Sure!\n```svg\n<svg xmlns=\"http://www.w3.org/2000/svg\"><circle r=\"2\"/></svg>\n```";
    let p = import_params(&request, answer, true).unwrap_or(Value::Null);
    assert_eq!(p["svg"], "<svg xmlns=\"http://www.w3.org/2000/svg\"><circle r=\"2\"/></svg>");
    assert_eq!(
        (&p["prompt"], &p["size"], &p["stroke"], &p["parent"], &p["x"]),
        (&json!("a gear"), &json!(48.0), &json!(3.0), &json!(7), &json!(50.0))
    );

    // The frame was deleted meanwhile: no place is given, so the command uses the view.
    let p = import_params(&request, answer, false).unwrap_or(Value::Null);
    assert!(p["svg"].is_string() && p.get("parent").is_none() && p.get("x").is_none() && p.get("y").is_none(), "{p}");

    // On the page with no weight given: none goes back.
    let request = json!({"doc": 1, "prompt": "a gear", "size": 24.0, "stroke": null, "parent": null, "x": 5.0, "y": 6.0});
    let p = import_params(&request, answer, false).unwrap_or(Value::Null);
    assert!(p.get("stroke").is_none() && p.get("parent").is_none() && p["x"] == json!(5.0), "{p}");

    assert!(import_params(&request, "I can't draw that.", false).is_err());
}
