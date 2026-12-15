//! The libraries view's swap button opens a review of the matching components, styles and
//! variables: an unchecked match stays on the old library, and the swap is one undo step.

use egui::accesskit::Role;
use figcraft_doc::{Document, NodeId, NodeKind};
use figcraft_engine::Session;
use figcraft_engine::library::library_of;
use serde_json::json;

use crate::component_swap_default_tests::{centre, click, id, tree};
use crate::layers_drag_tests::Ui;
use crate::live_tests::{flat, text_center};

/// A library file "`name`" at `path` publishing "Button", "Badge" and a "Brand" fill style;
/// returns its id.
fn library(name: &str, path: &std::path::Path) -> String {
    let mut s = Session::new();
    s.execute("file.rename", &json!({"name": name})).unwrap();
    s.execute("style.create", &json!({"type": "paint", "name": "Brand", "value": "#0d99ff"})).unwrap();
    s.execute("variable.createCollection", &json!({"name": "Theme", "modes": ["Light", "Dark"]})).unwrap();
    s.execute("variable.create", &json!({"collection": "Theme", "name": "accent", "type": "color", "value": "#0d99ff"})).unwrap();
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

/// Libraries "Kit A" and "Kit B" (in a folder named by `tag`, to remove afterwards) enabled in a
/// file with instances of Kit A's `placed` components, and the libraries view reviewing the swap
/// of Kit A to Kit B. Returns the ui, the folder, both library ids and the instances.
fn reviewing(tag: &str, placed: &[&str]) -> (Ui, std::path::PathBuf, String, String, Vec<NodeId>) {
    let dir = std::env::temp_dir().join(format!("figcraft-swap-review-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let a = library("Kit A", &dir.join("a.figcraft"));
    let b = library("Kit B", &dir.join("b.figcraft"));
    let mut s = Session::new();
    s.execute("library.add", &json!({"path": dir.join("a.figcraft")})).unwrap();
    s.execute("library.add", &json!({"path": dir.join("b.figcraft")})).unwrap();
    let instances = placed.iter().map(|c| place(&mut s, &a, c)).collect();
    let mut u = Ui::new(s);
    u.ctx.enable_accesskit();
    u.app.ui.left_tab = crate::LeftTab::Assets;
    u.app.ui.libraries = true;
    u.frame(vec![]);
    // Kit A's swap button (both rows have one, in no set order: the one on Kit A's row), then Kit
    // B in its menu.
    let row = text_center(&flat(&u.frame_output(vec![]).shapes), "Kit A").y;
    let off_row = |n: &egui::accesskit::Node| (centre(n).y - row).abs();
    let swap = tree(&mut u)
        .into_iter()
        .filter(|n| n.label().is_some_and(|l| l.starts_with("Swap library")) && n.bounds().is_some())
        .min_by(|x, y| off_row(x).total_cmp(&off_row(y)))
        .expect("Kit A's swap button");
    assert!(off_row(&swap) < 22.0, "on Kit A's row");
    click(&mut u, centre(&swap));
    u.frame(vec![]);
    click_text(&mut u, "Swap to Kit B");
    (u, dir, a, b, instances)
}

fn place(s: &mut Session, library: &str, component: &str) -> NodeId {
    id(s.execute("library.place", &json!({"library": library, "component": component, "x": 0, "y": 0})).unwrap())
}

#[test]
fn an_unchecked_match_stays_on_the_old_library() {
    let (mut u, dir, a, b, placed) = reviewing("unchecked", &["Button", "Badge"]);
    let (button, badge) = (placed[0], placed[1]);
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

/// A match that appears after the review opened isn't swapped unseen: Swap shows the matches
/// again, and only the next Swap moves them.
#[test]
fn matches_changed_since_the_review_are_shown_again() {
    let (mut u, dir, a, b, placed) = reviewing("changed", &["Button"]);
    let badge = place(&mut u.app.session, &a, "Badge");
    u.frame(vec![]);
    click_text(&mut u, "Swap");
    let doc = u.app.session.doc().unwrap().clone();
    assert_eq!((lib_of(&doc, placed[0]), lib_of(&doc, badge)), (Some(a.clone()), Some(a.clone())), "nothing swapped unseen");
    click_named(&mut u, "Badge", Some(Role::CheckBox));
    click_text(&mut u, "Swap");
    let _ = std::fs::remove_dir_all(&dir);
    let doc = u.app.session.doc().unwrap();
    assert_eq!((lib_of(doc, placed[0]), lib_of(doc, badge)), (Some(b), Some(a)), "the reviewed choice");
}

/// The review lists the styles the file links too: Button can move while a rectangle keeps the
/// old library's fill style.
#[test]
fn an_unchecked_style_stays_on_the_old_library() {
    let (mut u, dir, a, b, placed) = reviewing("style", &["Button"]);
    let rect = id(u.app.session.execute("shape.rectangle", &json!({"x": 0, "y": 200, "width": 10, "height": 10})).unwrap());
    u.app.session.execute("library.applyStyle", &json!({"library": a, "style": "Brand", "ids": [rect]})).unwrap();
    u.frame(vec![]);
    // The review opened before the rectangle took the style: Swap shows it first.
    click_text(&mut u, "Swap");
    assert_eq!(lib_of(u.app.session.doc().unwrap(), placed[0]), Some(a.clone()), "nothing swapped unseen");
    click_named(&mut u, "Brand", Some(Role::CheckBox));
    click_text(&mut u, "Swap");
    let _ = std::fs::remove_dir_all(&dir);
    let doc = u.app.session.doc().unwrap();
    assert_eq!(lib_of(doc, placed[0]), Some(b), "Button moved");
    let style = doc.node(rect).unwrap().styles.fill.clone().unwrap();
    assert_eq!(doc.libraries.style_import(&style).map(|r| r.library.clone()), Some(a), "the unchecked style stayed");
}

/// A collection the file uses only for a frame's mode has a row of its own: with every row
/// checked, the frame's mode moves to the other library's collection along with Button.
#[test]
fn a_collection_used_only_for_a_mode_moves_with_everything_checked() {
    let (mut u, dir, a, b, placed) = reviewing("modes", &["Button"]);
    let frame = id(u.app.session.execute("frame.create", &json!({"x": 0, "y": 200, "width": 100, "height": 100})).unwrap());
    u.app.session.execute("library.setVariableMode", &json!({"library": a, "collection": "Theme", "mode": "Dark", "ids": [frame]})).unwrap();
    u.frame(vec![]);
    // The review opened before the frame chose the mode: Swap shows the collection first.
    click_text(&mut u, "Swap");
    assert!(crate::live_tests::has_text(&flat(&u.frame_output(vec![]).shapes), "Theme"), "the collection's row");
    click_text(&mut u, "Swap");
    let _ = std::fs::remove_dir_all(&dir);
    let doc = u.app.session.doc().unwrap();
    assert_eq!(lib_of(doc, placed[0]), Some(b.clone()), "Button moved");
    let modes = &doc.node(frame).unwrap().var_modes;
    let owners: Vec<Option<String>> = modes.keys().map(|c| doc.libraries.collection_import(c).map(|r| r.library.clone())).collect();
    assert_eq!(owners, [Some(b)], "the frame's mode moved");
}

/// A paint and a text style of the same name read differently in the review.
#[test]
fn same_named_styles_are_told_apart_by_type() {
    let label = |t: &str| crate::panels::assets_panel::swap_label("styles", &json!({"name": "Brand", "type": t}));
    assert_ne!(label("paint"), label("text"));
    assert!(label("paint").starts_with("Brand"), "{}", label("paint"));
    assert_eq!(crate::panels::assets_panel::swap_label("components", &json!({"name": "Brand"})), "Brand");
}

/// A swap that fails (the other library can't be read) keeps the review and what was unchecked,
/// to swap again once the library is back.
#[test]
fn a_failed_swap_keeps_the_review() {
    let (mut u, dir, a, b, placed) = reviewing("failed", &["Button", "Badge"]);
    click_named(&mut u, "Badge", Some(Role::CheckBox));
    let (file, away) = (dir.join("b.figcraft"), dir.join("b.away"));
    std::fs::rename(&file, &away).unwrap();
    click_text(&mut u, "Swap");
    assert_eq!(lib_of(u.app.session.doc().unwrap(), placed[0]), Some(a.clone()), "nothing swapped");
    std::fs::rename(&away, &file).unwrap();
    click_text(&mut u, "Swap");
    let _ = std::fs::remove_dir_all(&dir);
    let doc = u.app.session.doc().unwrap();
    assert_eq!((lib_of(doc, placed[0]), lib_of(doc, placed[1])), (Some(b), Some(a)), "Badge still unchecked");
}
