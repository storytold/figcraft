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
fn a_document_named_by_the_app_is_renamed() {
    let mut s = Session::new();
    let doc = idv(&ex(&mut s, "node.create", json!({"type": "document", "markdown": "# Release notes"})));
    assert!(name(&s, doc).starts_with("Document"), "{}", name(&s, doc));
    s.agent_model = AgentModel::Ready;
    let v = ex(&mut s, "object.renameFromContent", json!({"ids": [doc]}));
    assert_eq!(v["sent"], json!(1));
    ex(&mut s, "object.renameFromContent", json!({"ids": [doc], "names": {doc.0.to_string(): "Release notes"}}));
    assert_eq!(name(&s, doc), "Release notes");
}

#[test]
fn a_document_name_given_by_the_caller_and_other_layers_called_document_are_kept() {
    let mut s = Session::new();
    let page = s.page().unwrap();
    let holder = add(&mut s, page, NodeKind::Frame, "Frame 1");
    let named = idv(&ex(&mut s, "node.create", json!({"type": "document", "name": "Document 3", "parent": holder})));
    let frames: Vec<NodeId> = ["Document", "Document 1"]
        .into_iter()
        .map(|n| idv(&ex(&mut s, "node.create", json!({"type": "frame", "name": n, "parent": holder}))))
        .collect();
    let layers = listed(&ex(&mut s, "object.renameFromContent", json!({"ids": [holder], "list": true})));
    for kept in [named, frames[0], frames[1]] {
        assert!(layers.contains(&(kept.0, false)), "{kept:?} must be kept: {layers:?}");
    }
    assert!(layers.contains(&(holder.0, true)));
}

#[test]
fn the_listing_marks_default_names_only_and_lists_instance_contents_as_context() {
    let mut s = Session::new();
    let c = card(&mut s);
    let v = ex(&mut s, "object.renameFromContent", json!({"ids": [c.frame], "list": true}));
    let layers = listed(&v);
    assert!(layers.contains(&(c.frame.0, true)));
    assert!(layers.contains(&(c.rect.0, true)));
    assert!(layers.contains(&(c.text.0, false)));
    assert!(layers.contains(&(c.hand.0, false)));
    assert!(layers.contains(&(c.instance.0, false)));
    assert!(layers.contains(&(c.inside.0, false)), "an instance's contents are context, never renamed: they follow its component");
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
    assert!(matches!(&err, EngineError::Disabled(_, why) if why.contains("already being renamed")), "{err}");

    s.agent_model = AgentModel::ToolsOnly;
    let err = s.execute("object.renameFromContent", &json!({"ids": [c.frame]})).unwrap_err();
    assert!(matches!(&err, EngineError::Disabled(_, why) if why.contains("command-line agent")), "{err}");
    assert!(s.ui_requests.iter().all(|r| r.kind != "agent.renameLayers"));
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
    let guid = s.doc().unwrap().node(c.rect).unwrap().guid.to_string();
    assert_eq!(req.data["guids"][c.rect.0.to_string()], json!(guid), "each layer to rename by its lasting token");
}

#[test]
fn a_file_behind_the_tab_in_front_is_not_sent_to_the_model() {
    let mut s = Session::new();
    let c = card(&mut s);
    let back = s.ds().unwrap().uid;
    ex(&mut s, "file.new", json!({}));
    let front = s.ds().unwrap().uid;
    s.agent_model = AgentModel::Ready;
    let forward = s.bring_forward(&json!(back)).unwrap();
    let err = s.execute("object.renameFromContent", &json!({"ids": [c.frame]})).unwrap_err();
    // Names of the caller's own still apply there.
    let named = s.execute("object.renameFromContent", &json!({"ids": [c.frame], "names": {c.rect.0.to_string(): "Card background"}}));
    s.put_back(forward);
    assert!(matches!(&err, EngineError::Disabled(_, why) if why.contains("file in front")), "{err}");
    assert!(s.ui_requests.iter().all(|r| r.kind != "agent.renameLayers"), "nothing sent");
    assert!(named.is_ok(), "{named:?}");
    assert_eq!(s.ds().unwrap().uid, front, "the user's tab is back");

    // The file in front, brought forward by name, is sent.
    let forward = s.bring_forward(&json!(front)).unwrap();
    let page = s.page().unwrap();
    let frame = add(&mut s, page, NodeKind::Frame, "Frame 4");
    let sent = s.execute("object.renameFromContent", &json!({"ids": [frame]}));
    s.put_back(forward);
    assert!(sent.is_ok(), "{sent:?}");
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
    let v = ex(&mut s, "object.renameFromContent", json!({"ids": [c.frame], "names": names}));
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
fn a_name_reaches_only_its_own_layer_while_variants_are_edited_together() {
    let mut s = Session::new();
    let mut variants = Vec::new();
    for (k, size) in ["S", "L"].into_iter().enumerate() {
        let f = idv(&ex(&mut s, "frame.create", json!({"x": k as f64 * 200.0, "y": 0, "width": 120, "height": 40, "name": format!("Size={size}")})));
        ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 120, "height": 40, "parent": f}));
        variants.push(idv(&ex(&mut s, "component.create", json!({"ids": [f]}))));
    }
    ex(&mut s, "component.combineVariants", json!({"ids": variants.clone()}));
    let bg = |s: &Session, v: NodeId| s.doc().unwrap().node(v).unwrap().children[0];
    let (bg_s, bg_l) = (bg(&s, variants[0]), bg(&s, variants[1]));
    // The small one keeps the default name; the large one's layer was named the same by hand.
    s.doc_mut().unwrap().get_mut(bg_s).unwrap().name = "Rectangle 1".into();
    ex(&mut s, "object.rename", json!({"ids": [bg_l], "name": "Rectangle 1"}));
    assert_eq!(ex(&mut s, "component.multiEditVariants", json!({}))["on"], true);
    let depth = s.undo_depth().0;

    let v = ex(&mut s, "object.renameFromContent", json!({"ids": [variants[0]], "names": {bg_s.0.to_string(): "Background"}}));
    assert_eq!(v["renamed"], json!([bg_s.0]));
    assert_eq!(name(&s, bg_s), "Background");
    assert_eq!(name(&s, bg_l), "Rectangle 1", "the other variant's layer keeps the name given by hand");
    assert_eq!(s.undo_depth().0, depth + 1, "one undo step");
}

#[test]
fn names_that_reach_an_earlier_version_on_screen_leave_the_file_and_its_history_alone() {
    let mut s = Session::new();
    let c = card(&mut s);
    ex(&mut s, "file.saveVersion", json!({"name": "Before"}));
    // Something to redo, and something to undo.
    let page = s.page().unwrap();
    ex(&mut s, "shape.rectangle", json!({"x": 400, "y": 0, "width": 10, "height": 10, "parent": page}));
    ex(&mut s, "shape.rectangle", json!({"x": 500, "y": 0, "width": 10, "height": 10, "parent": page}));
    ex(&mut s, "edit.undo", json!({}));
    let history = |s: &Session| {
        let h = &s.ds().unwrap().history;
        (h.undo.len(), h.redo.len())
    };
    let before = history(&s);
    assert!(before.1 > 0);

    ex(&mut s, "version.preview", json!({"index": 0}));
    let shown = s.ds().unwrap().doc.clone();
    let err = s.execute("object.renameFromContent", &json!({"ids": [c.frame], "names": {c.rect.0.to_string(): "Card background"}})).unwrap_err();
    assert!(matches!(&err, EngineError::Disabled(_, why) if why.contains("earlier version")), "{err}");
    assert!(std::sync::Arc::ptr_eq(&s.ds().unwrap().doc, &shown), "the version shown is as it was");
    assert_eq!(history(&s), before, "no undo step, and redo kept");

    // Nor is the model asked while the version is shown: its names couldn't be applied.
    s.agent_model = AgentModel::Ready;
    let err = s.execute("object.renameFromContent", &json!({"ids": [c.frame]})).unwrap_err();
    assert!(matches!(&err, EngineError::Disabled(_, why) if why.contains("earlier version")), "{err}");
    assert!(s.ui_requests.iter().all(|r| r.kind != "agent.renameLayers"), "nothing sent");
    assert_eq!(history(&s), before);

    ex(&mut s, "version.exitPreview", json!({}));
    assert_eq!(name(&s, c.rect), "Rectangle 3");
    assert_eq!(history(&s), before);
    ex(&mut s, "edit.undo", json!({}));
    assert_eq!(name(&s, c.rect), "Rectangle 3", "undo takes back the user's own last edit only");
}

#[test]
fn a_name_the_layer_already_has_is_skipped_and_keeps_it_renameable() {
    let mut s = Session::new();
    let c = card(&mut s);
    let depth = s.undo_depth().0;
    let echoed = json!({"ids": [c.frame], "names": {c.rect.0.to_string(): " Rectangle 3 "}});
    assert!(matches!(s.execute("object.renameFromContent", &echoed), Err(EngineError::Disabled(..))));
    assert_eq!(s.undo_depth().0, depth, "no undo step");
    let layers = listed(&ex(&mut s, "object.renameFromContent", json!({"ids": [c.frame], "list": true})));
    assert!(layers.contains(&(c.rect.0, true)), "still a default name, not one given by hand");

    let names = json!({c.rect.0.to_string(): "Rectangle 3", c.frame.0.to_string(): "Sign-in card"});
    let v = ex(&mut s, "object.renameFromContent", json!({"ids": [c.frame], "names": names}));
    assert_eq!(v["renamed"], json!([c.frame.0]));
    assert_eq!(v["skipped"], json!([c.rect.0]));
}

#[test]
fn undo_on_the_page_of_an_instance_takes_back_a_rename_of_its_component() {
    let mut s = Session::new();
    let p1 = s.page().unwrap();
    let main_frame = add(&mut s, p1, NodeKind::Frame, "Frame 1");
    let rect = add(&mut s, main_frame, NodeKind::Rectangle, "Rectangle 1");
    let main = idv(&ex(&mut s, "component.create", json!({"ids": [main_frame]})));
    let p2 = idv(&ex(&mut s, "page.add", json!({"name": "Two"})));
    ex(&mut s, "page.select", json!({"id": p2}));
    let instance = idv(&ex(&mut s, "instance.create", json!({"component": main, "parent": p2})));
    let copy = s.doc().unwrap().node(instance).unwrap().children[0];
    // An older edit on the instance's page.
    let older = idv(&ex(&mut s, "shape.rectangle", json!({"x": 400, "y": 0, "width": 10, "height": 10, "parent": p2})));
    ex(&mut s, "page.select", json!({"id": p1}));

    ex(&mut s, "object.renameFromContent", json!({"ids": [main], "names": {rect.0.to_string(): "Background"}}));
    assert_eq!(name(&s, copy), "Background", "the instance follows its component");

    ex(&mut s, "page.select", json!({"id": p2}));
    ex(&mut s, "edit.undo", json!({}));
    assert_eq!(name(&s, copy), "Rectangle 1", "undo there takes back the rename");
    assert_eq!(name(&s, rect), "Rectangle 1");
    assert!(s.doc().unwrap().node(older).is_some(), "not the older edit");
}

#[test]
fn text_overridden_in_an_instance_is_listed_as_context_and_never_renamed() {
    let mut s = Session::new();
    let page = s.page().unwrap();
    let button = add(&mut s, page, NodeKind::Frame, "Frame 1");
    ex(&mut s, "text.create", json!({"text": "Button", "x": 0, "y": 0, "parent": button}));
    let main = idv(&ex(&mut s, "component.create", json!({"ids": [button]})));
    let screen = add(&mut s, page, NodeKind::Frame, "Frame 3");
    let instance = idv(&ex(&mut s, "instance.create", json!({"component": main, "parent": screen})));
    let label = s.doc().unwrap().node(instance).unwrap().children[0];
    ex(&mut s, "node.set", json!({"id": label, "props": {"characters": "Place order"}}));
    let v = ex(&mut s, "object.renameFromContent", json!({"ids": [screen], "list": true}));
    let listed = v["layers"].as_array().unwrap();
    let text = listed.iter().find(|l| l["id"] == json!(label.0)).expect("the instance's label is listed");
    assert_eq!(text["text"], json!("Place order"));
    assert_eq!(text["rename"], json!(false), "it follows its component");
    assert_eq!(text["parent"], json!(instance.0));
    let renamed = ex(
        &mut s,
        "object.renameFromContent",
        json!({"ids": [screen], "names": {label.0.to_string(): "Order label", screen.0.to_string(): "Checkout"}}),
    );
    assert_eq!(renamed["skipped"], json!([label.0]));
}

#[test]
fn a_child_selected_before_its_frame_keeps_its_parent_link() {
    let mut s = Session::new();
    let page = s.page().unwrap();
    let frame = add(&mut s, page, NodeKind::Frame, "Frame 1");
    let text = idv(&ex(&mut s, "text.create", json!({"text": "Order summary", "x": 0, "y": 0, "parent": frame})));
    let v = ex(&mut s, "object.renameFromContent", json!({"ids": [text, frame], "list": true}));
    let listed = v["layers"].as_array().unwrap();
    let t = listed.iter().find(|l| l["id"] == json!(text.0)).unwrap();
    assert_eq!(t["parent"], json!(frame.0), "{listed:?}");
    assert_eq!(listed.iter().filter(|l| l["id"] == json!(text.0)).count(), 1, "listed once");
}

#[test]
fn a_library_copy_named_by_id_is_left_alone() {
    let dir = std::env::temp_dir().join(format!("figcraft-rename-library-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("kit.figcraft").to_string_lossy().into_owned();
    let mut lib = Session::new();
    let f = idv(&ex(&mut lib, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 40, "name": "Button"})));
    ex(&mut lib, "shape.rectangle", json!({"x": 0, "y": 0, "width": 100, "height": 40, "parent": f}));
    ex(&mut lib, "component.create", json!({"ids": [f]}));
    let lid = ex(&mut lib, "library.publish", json!({"description": "Kit"}))["id"].as_str().unwrap().to_string();
    ex(&mut lib, "file.saveAs", json!({"path": path}));

    let mut s = Session::new();
    ex(&mut s, "library.add", json!({"path": path}));
    let placed = idv(&ex(&mut s, "library.place", json!({"library": lid, "component": "Button", "x": 300, "y": 300})));
    let main = match s.doc().unwrap().node(placed).unwrap().kind {
        NodeKind::Instance { component, .. } => component,
        _ => panic!("not an instance"),
    };
    let copy = s.doc().unwrap().node(main).unwrap().children[0];
    let inside = s.doc().unwrap().node(placed).unwrap().children[0];
    assert!(s.doc().unwrap().is_remote(copy));
    let (before, depth) = (name(&s, copy), s.undo_depth().0);
    assert!(is_default(&before), "{before}");

    let listed = listed(&ex(&mut s, "object.renameFromContent", json!({"ids": [main], "list": true})));
    assert!(listed.contains(&(copy.0, false)), "a library's copy is not renamed");
    let err = s.execute("object.renameFromContent", &json!({"ids": [main], "names": {copy.0.to_string(): "Background"}})).unwrap_err();
    assert!(matches!(err, EngineError::Disabled(..)), "{err}");
    assert_eq!(name(&s, copy), before);
    assert_eq!(name(&s, inside), before, "its instances keep the name too");
    assert_eq!(s.undo_depth().0, depth);
    let _ = std::fs::remove_dir_all(&dir);
}

fn is_default(n: &str) -> bool {
    crate::cmd::edit::rename_content::is_default_name(n)
}

#[test]
fn an_instance_layer_renamed_back_to_its_mains_name_follows_the_main_again() {
    let mut s = Session::new();
    let page = s.page().unwrap();
    let main_frame = add(&mut s, page, NodeKind::Frame, "Frame 1");
    let rect = add(&mut s, main_frame, NodeKind::Rectangle, "Rectangle 1");
    let main = idv(&ex(&mut s, "component.create", json!({"ids": [main_frame]})));
    let instance = idv(&ex(&mut s, "instance.create", json!({"component": main, "x": 300, "y": 0})));
    let copy = s.doc().unwrap().node(instance).unwrap().children[0];

    ex(&mut s, "object.rename", json!({"ids": [copy], "name": "Bg"}));
    assert!(s.doc().unwrap().node(copy).unwrap().overrides.contains("name"));
    // Renamed by hand back to the main's name: no longer an override.
    ex(&mut s, "object.rename", json!({"ids": [copy], "name": "Rectangle 1"}));
    assert!(!s.doc().unwrap().node(copy).unwrap().overrides.contains("name"), "the override is cleared");

    ex(&mut s, "object.rename", json!({"ids": [rect], "name": "Background"}));
    assert_eq!(name(&s, copy), "Background", "it follows the main's next rename");
}

#[test]
fn names_for_kept_layers_only_are_refused() {
    let mut s = Session::new();
    let c = card(&mut s);
    let err = s.execute("object.renameFromContent", &json!({"ids": [c.frame], "names": [{"id": c.hand.0, "name": "Row"}]})).unwrap_err();
    assert!(matches!(err, EngineError::Disabled(..)));
    assert!(s.execute("object.renameFromContent", &json!({"ids": [c.frame], "names": "Row"})).is_err());
    assert_eq!(name(&s, c.hand), "Price row");
}

#[test]
fn names_for_layers_outside_the_request_are_skipped() {
    let mut s = Session::new();
    let c = card(&mut s);
    let page = s.page().unwrap();
    let elsewhere = add(&mut s, page, NodeKind::Rectangle, "Rectangle 9");
    let names = json!({c.rect.0.to_string(): "Card background", elsewhere.0.to_string(): "Hijacked"});
    let v = ex(&mut s, "object.renameFromContent", json!({"ids": [c.frame], "names": names}));
    assert_eq!(name(&s, c.rect), "Card background");
    assert_eq!(name(&s, elsewhere), "Rectangle 9", "a layer outside the selection keeps its name");
    assert_eq!(v["skipped"], json!([elsewhere.0]));
}

#[test]
fn text_named_after_its_words_and_names_given_by_hand_are_kept_even_when_they_look_default() {
    let mut s = Session::new();
    let page = s.page().unwrap();
    let frame = add(&mut s, page, NodeKind::Frame, "Frame 1");
    let text = idv(&ex(&mut s, "text.create", json!({"x": 0, "y": 0, "text": "Rectangle 3\nsecond line", "parent": frame})));
    assert_eq!(name(&s, text), "Rectangle 3", "text.create names the layer after its first line");
    let typed = add(&mut s, frame, NodeKind::Frame, "Frame 7");
    ex(&mut s, "object.rename", json!({"ids": [typed], "name": "Frame 12"}));
    let batch = add(&mut s, frame, NodeKind::Rectangle, "Rectangle 1");
    ex(&mut s, "object.batchRename", json!({"ids": [batch], "name": "Rectangle 5"}));
    let set = add(&mut s, frame, NodeKind::Ellipse { start: 0.0, sweep: std::f64::consts::TAU, inner: 0.0 }, "Ellipse 1");
    ex(&mut s, "node.set", json!({"ids": [set], "name": "Ellipse 2"}));
    // A layer from before names were marked: its default-looking name alone decides.
    let older = add(&mut s, frame, NodeKind::Rectangle, "Rectangle 8");
    let layers = listed(&ex(&mut s, "object.renameFromContent", json!({"ids": [frame], "list": true})));
    for kept in [text, typed, batch, set] {
        assert!(layers.contains(&(kept.0, false)), "{kept:?} must be kept: {layers:?}");
    }
    assert!(layers.contains(&(older.0, true)));
    assert!(layers.contains(&(frame.0, true)));
}

#[test]
fn without_a_model_a_selection_of_custom_names_still_hears_about_the_model() {
    let mut s = Session::new();
    let c = card(&mut s);
    let err = s.execute("object.renameFromContent", &json!({"ids": [c.hand, c.text]})).unwrap_err();
    assert!(matches!(&err, EngineError::Disabled(_, why) if why.contains("no AI model")), "{err}");
}

#[test]
fn every_default_named_layer_of_a_large_selection_is_sent_and_a_larger_one_refused() {
    use crate::cmd::edit::rename_content::MAX_RENAMED;
    let mut s = Session::new();
    let page = s.page().unwrap();
    let frame = add(&mut s, page, NodeKind::Frame, "Frame 1");
    let rects: Vec<NodeId> = (0..400).map(|i| add(&mut s, frame, NodeKind::Rectangle, &format!("Rectangle {i}"))).collect();
    s.agent_model = AgentModel::Ready;
    ex(&mut s, "object.renameFromContent", json!({"ids": [frame]}));
    let req = s.ui_requests.iter().find(|r| r.kind == "agent.renameLayers").unwrap();
    let sent = listed(&req.data);
    assert!(rects.iter().all(|r| sent.contains(&(r.0, true))), "the last layers are sent too");

    let big = add(&mut s, page, NodeKind::Frame, "Frame 2");
    for i in 0..=MAX_RENAMED {
        add(&mut s, big, NodeKind::Rectangle, &format!("Rectangle {i}"));
    }
    let depth = s.undo_depth().0;
    let err = s.execute("object.renameFromContent", &json!({"ids": [big]})).unwrap_err();
    assert!(matches!(&err, EngineError::Disabled(_, why) if why.contains(&MAX_RENAMED.to_string())), "{err}");
    assert_eq!(s.undo_depth().0, depth);
    assert!(s.ui_requests.iter().filter(|r| r.kind == "agent.renameLayers").count() == 1, "nothing was sent for the refused one");
}
