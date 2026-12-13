//! Rename layers from their content (`object.renameFromContent`): only default names change, in
//! one undo step, and without a model the command says so.

use figcraft_doc::*;
use serde_json::{Value, json};

use crate::agent::AgentModel;
use crate::components::tests::{ex, idv};
use crate::{EngineError, Session};

fn add(s: &mut Session, parent: NodeId, kind: NodeKind, name: &str) -> NodeId {
    s.doc_mut().unwrap().create(parent, kind, name, 0.0, 0.0, 100.0, 100.0).unwrap()
}

fn name(s: &Session, id: NodeId) -> String {
    s.doc().unwrap().node(id).unwrap().name.clone()
}

/// A card frame "Frame 12" holding a default-named rectangle, a text named after its words, a
/// hand-named group and an instance (of a component off to the side) with a default-named child.
struct Card {
    frame: NodeId,
    rect: NodeId,
    text: NodeId,
    hand: NodeId,
    instance: NodeId,
    inside: NodeId,
}

fn card(s: &mut Session) -> Card {
    let page = s.page().unwrap();
    let main_frame = add(s, page, NodeKind::Frame, "Frame 1");
    add(s, main_frame, NodeKind::Rectangle, "Rectangle 1");
    let main = idv(&ex(s, "component.create", json!({"ids": [main_frame]})));
    ex(s, "object.rename", json!({"ids": [main], "name": "Button"}));
    let frame = add(s, page, NodeKind::Frame, "Frame 12");
    let rect = add(s, frame, NodeKind::Rectangle, "Rectangle 3");
    let text = add(s, frame, NodeKind::Text(TextData::new("Sign in").into()), "Sign in");
    let hand = add(s, frame, NodeKind::Frame, "Price row");
    let instance = idv(&ex(s, "instance.create", json!({"component": main, "parent": frame})));
    let inside = s.doc().unwrap().node(instance).unwrap().children[0];
    Card { frame, rect, text, hand, instance, inside }
}

fn listed(v: &Value) -> Vec<(u64, bool)> {
    v["layers"].as_array().unwrap().iter().map(|l| (l["id"].as_u64().unwrap(), l["rename"].as_bool().unwrap())).collect()
}

#[test]
fn default_names_are_told_from_names_given_by_hand() {
    use crate::cmd::edit::rename_content::is_default_name;
    for n in ["Frame", "Frame 12", "Rectangle 3", " Ellipse 1 ", "Text", "Component 4", "Union"] {
        assert!(is_default_name(n), "{n}");
    }
    for n in ["Price row", "Frame twelve", "Frame 12a", "frame 2", "Sign in", "Button", "Frame 12 copy", ""] {
        assert!(!is_default_name(n), "{n}");
    }
}

#[test]
fn the_listing_marks_default_names_only_and_leaves_instance_contents_out() {
    let mut s = Session::new();
    let c = card(&mut s);
    let v = ex(&mut s, "object.renameFromContent", json!({"ids": [c.frame], "list": true}));
    let layers = listed(&v);
    assert!(layers.contains(&(c.frame.0, true)));
    assert!(layers.contains(&(c.rect.0, true)));
    assert!(layers.contains(&(c.text.0, false)));
    assert!(layers.contains(&(c.hand.0, false)));
    assert!(layers.contains(&(c.instance.0, false)));
    assert!(!layers.iter().any(|(id, _)| *id == c.inside.0), "an instance's contents belong to its component");
    let instance = v["layers"].as_array().unwrap().iter().find(|l| l["id"] == json!(c.instance.0)).unwrap();
    assert_eq!(instance["component"], json!("Button"));
    let text = v["layers"].as_array().unwrap().iter().find(|l| l["id"] == json!(c.text.0)).unwrap();
    assert_eq!(text["text"], json!("Sign in"));
}

#[test]
fn without_a_model_the_command_says_so_and_changes_nothing() {
    let mut s = Session::new();
    let c = card(&mut s);
    let depth = s.undo_depth().0;
    let err = s.execute("object.renameFromContent", &json!({"ids": [c.frame]})).unwrap_err();
    assert!(matches!(&err, EngineError::Disabled(_, why) if why.contains("no AI model")), "{err}");
    assert!(s.ui_requests.iter().all(|r| r.kind != "agent.renameLayers"));
    assert_eq!(s.undo_depth().0, depth);

    s.agent_model = AgentModel::Busy;
    let err = s.execute("object.renameFromContent", &json!({"ids": [c.frame]})).unwrap_err();
    assert!(matches!(&err, EngineError::Disabled(_, why) if why.contains("another request")), "{err}");
}

#[test]
fn with_a_model_the_request_goes_to_the_agent_tab() {
    let mut s = Session::new();
    let c = card(&mut s);
    s.agent_model = AgentModel::Ready;
    let v = ex(&mut s, "object.renameFromContent", json!({"ids": [c.frame]}));
    assert_eq!(v["sent"], json!(2));
    let req = s.ui_requests.iter().find(|r| r.kind == "agent.renameLayers").expect("a request for the Agent tab");
    assert_eq!(req.data["ids"], json!([c.frame.0]));
    assert!(listed(&req.data).contains(&(c.rect.0, true)));
}

#[test]
fn a_selection_with_only_hand_given_names_is_refused() {
    let mut s = Session::new();
    let c = card(&mut s);
    s.agent_model = AgentModel::Ready;
    let err = s.execute("object.renameFromContent", &json!({"ids": [c.hand, c.text]})).unwrap_err();
    assert!(matches!(&err, EngineError::Disabled(_, why) if why.contains("default name")), "{err}");
}

#[test]
fn names_apply_to_default_named_layers_in_one_undo_step() {
    let mut s = Session::new();
    let c = card(&mut s);
    let depth = s.undo_depth().0;
    let names = json!({
        c.frame.0.to_string(): "Sign-in card",
        c.rect.0.to_string(): "Card background",
        c.text.0.to_string(): "Title",
        c.hand.0.to_string(): "Row",
        c.instance.0.to_string(): "Submit",
        c.inside.0.to_string(): "Inner",
    });
    let v = ex(&mut s, "object.renameFromContent", json!({"names": names}));
    assert_eq!(name(&s, c.frame), "Sign-in card");
    assert_eq!(name(&s, c.rect), "Card background");
    for (id, kept) in [(c.text, "Sign in"), (c.hand, "Price row"), (c.instance, "Button")] {
        assert_eq!(name(&s, id), kept);
    }
    assert_ne!(name(&s, c.inside), "Inner");
    assert_eq!(v["skipped"].as_array().unwrap().len(), 4);
    assert_eq!(s.undo_depth().0, depth + 1, "one undo step");
    ex(&mut s, "edit.undo", json!({}));
    assert_eq!(name(&s, c.frame), "Frame 12");
    assert_eq!(name(&s, c.rect), "Rectangle 3");
}

#[test]
fn names_for_kept_layers_only_are_refused() {
    let mut s = Session::new();
    let c = card(&mut s);
    let err = s.execute("object.renameFromContent", &json!({"names": [{"id": c.hand.0, "name": "Row"}]})).unwrap_err();
    assert!(matches!(err, EngineError::Disabled(..)));
    assert!(s.execute("object.renameFromContent", &json!({"names": "Row"})).is_err());
    assert_eq!(name(&s, c.hand), "Price row");
}
