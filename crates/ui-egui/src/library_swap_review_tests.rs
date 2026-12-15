//! The libraries view's swap button opens a review of the component matches: an unchecked match
//! stays on the old library, and the swap is one undo step.

use egui::accesskit::Role;
use figcraft_doc::{Document, NodeId, NodeKind};
use figcraft_engine::Session;
use figcraft_engine::library::library_of;
use serde_json::json;

use crate::component_swap_default_tests::{centre, click, id, tree};
use crate::layers_drag_tests::Ui;
use crate::live_tests::{flat, text_center};

/// A library file "`name`" at `path` publishing "Button" and "Badge"; returns its id.
fn library(name: &str, path: &std::path::Path) -> String {
    let mut s = Session::new();
    s.execute("file.rename", &json!({"name": name})).unwrap();
    for (k, c) in ["Button", "Badge"].iter().enumerate() {
        let f = id(s.execute("frame.create", &json!({"x": k * 120, "y": 0, "width": 100, "height": 40, "name": c})).unwrap());
        s.execute("component.create", &json!({"ids": [f]})).unwrap();
    }
    let lib = s.execute("library.publish", &json!({})).unwrap()["id"].as_str().unwrap().to_string();
    s.execute("file.saveAs", &json!({"path": path})).unwrap();
    lib
}

fn lib_of(doc: &Document, inst: NodeId) -> Option<String> {
    match doc.node(inst).map(|n| &n.kind) {
        Some(NodeKind::Instance { component, .. }) => library_of(doc, *component).map(str::to_string),
        _ => None,
    }
}

/// Click the control whose accessible name starts with `label` (and has `role`, if given).
fn click_named(u: &mut Ui, label: &str, role: Option<Role>) {
    let n = tree(u)
        .into_iter()
        .find(|n| n.label().is_some_and(|l| l.starts_with(label)) && n.bounds().is_some() && role.is_none_or(|r| n.role() == r))
        .unwrap_or_else(|| panic!("no control {label:?}"));
    click(u, centre(&n));
    u.frame(vec![]);
}

fn click_text(u: &mut Ui, text: &str) {
    let at = text_center(&flat(&u.frame_output(vec![]).shapes), text);
    click(u, at);
    u.frame(vec![]);
}

#[test]
fn an_unchecked_match_stays_on_the_old_library() {
    let dir = std::env::temp_dir().join(format!("figcraft-swap-review-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let a = library("Kit A", &dir.join("a.figcraft"));
    let b = library("Kit B", &dir.join("b.figcraft"));
    let mut s = Session::new();
    s.execute("library.add", &json!({"path": dir.join("a.figcraft")})).unwrap();
    s.execute("library.add", &json!({"path": dir.join("b.figcraft")})).unwrap();
    let place = |s: &mut Session, c: &str| id(s.execute("library.place", &json!({"library": a, "component": c, "x": 0, "y": 0})).unwrap());
    let (button, badge) = (place(&mut s, "Button"), place(&mut s, "Badge"));
    let mut u = Ui::new(s);
    u.ctx.enable_accesskit();
    u.app.ui.left_tab = crate::LeftTab::Assets;
    u.app.ui.libraries = true;
    u.frame(vec![]);

    // Kit A's swap button, then Kit B in its menu: a review, nothing swapped yet.
    click_named(&mut u, "Swap library", None);
    click_text(&mut u, "Swap to Kit B");
    let doc = u.app.session.doc().unwrap().clone();
    assert_eq!((lib_of(&doc, button), lib_of(&doc, badge)), (Some(a.clone()), Some(a.clone())), "the review changes nothing");
    click_named(&mut u, "Badge", Some(Role::CheckBox));
    click_text(&mut u, "Swap");
    let _ = std::fs::remove_dir_all(&dir);

    let doc = u.app.session.doc().unwrap().clone();
    assert_eq!(lib_of(&doc, button), Some(b), "the checked match moved");
    assert_eq!(lib_of(&doc, badge), Some(a.clone()), "the unchecked match stayed");
    u.app.session.undo().unwrap();
    let doc = u.app.session.doc().unwrap();
    assert_eq!(lib_of(doc, button), Some(a), "one undo brings Button back");
}
