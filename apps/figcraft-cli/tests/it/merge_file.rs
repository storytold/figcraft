//! Exercise Git's three temporary paths through the actual binary.
use std::fs;
use std::process::Command;
use std::sync::Arc;

use figcraft_doc::{Document, NodeKind};
use figcraft_format::{Branch, BranchState, Version, load_bytes_with_versions, save_bytes, save_bytes_with_history};

fn merge(base: &[u8], ours: &[u8], theirs: &[u8], case: &str) -> (std::process::Output, Vec<u8>) {
    let dir = std::env::temp_dir().join(format!("figcraft-merge-{}-{case}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    for (name, bytes) in [("base", base), ("ours", ours), ("theirs", theirs)] {
        fs::write(dir.join(name), bytes).unwrap();
    }
    let output = Command::new(env!("CARGO_BIN_EXE_figcraft-cli"))
        .current_dir(&dir)
        .args(["--no-system-fonts", "merge-file", "base", "ours", "theirs"])
        .output()
        .unwrap();
    assert_eq!(fs::read(dir.join("base")).unwrap(), base);
    assert_eq!(fs::read(dir.join("theirs")).unwrap(), theirs);
    let result = fs::read(dir.join("ours")).unwrap();
    fs::remove_dir_all(dir).unwrap();
    (output, result)
}

#[test]
fn concurrent_additions_keep_both_trees_and_history() {
    let base = Document::new("Design");
    let page = base.first_page().unwrap();
    let mut ours = base.clone();
    let mut theirs = base.clone();
    let local = ours.create(page, NodeKind::Frame, "Local", 0., 0., 40., 40.).unwrap();
    let incoming = theirs.create(page, NodeKind::Frame, "Incoming", 0., 0., 40., 40.).unwrap();
    assert_eq!(local, incoming);
    theirs.create(incoming, NodeKind::Frame, "Child", 0., 0., 10., 10.).unwrap();
    let image = figcraft_engine::cmd::file::thumbnail(&theirs).unwrap();
    let (hash, _, _) = figcraft_format::add_image(&mut theirs, image.clone()).unwrap();
    let version = |id: &str, doc: &Document| Version::new(id, id, "", 1, Arc::new(doc.clone()));
    let branch = Branch {
        id: "review".into(),
        name: "Review".into(),
        time: 2,
        client: 1,
        state: BranchState::Active,
        base: Arc::new(base.clone()),
        head: Arc::new(base.clone()),
        versions: vec![],
    };
    let a = save_bytes_with_history(&ours, None, &[version("left", &ours)], &[branch]).unwrap();
    let b = save_bytes_with_history(&theirs, None, &[version("right", &theirs)], &[]).unwrap();
    let (output, result) = merge(&save_bytes(&base, None).unwrap(), &a, &b, "add");
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let file = load_bytes_with_versions(&result).unwrap();
    assert!(figcraft_format::thumbnail::thumbnail_png(std::io::Cursor::new(&result)).is_some());
    assert_eq!(file.doc.images[&hash].bytes().unwrap().as_ref(), &image);
    assert!(file.issues.is_empty(), "{:?}", file.issues);
    assert_eq!(file.branches[0].id, "review");
    assert_eq!(file.versions.len(), 2);
    assert!(file.versions.iter().all(|v| v.document().is_ok()));
    let doc = file.doc;
    assert_eq!(doc.node(local).unwrap().name, "Local");
    let parent = doc.nodes().find(|n| n.name == "Incoming").unwrap();
    let child = doc.nodes().find(|n| n.name == "Child").unwrap();
    assert_eq!(child.parent, Some(parent.id));
    assert!(doc.next_id() > child.id);
}

#[test]
fn edits_to_separate_fields_of_one_layer_both_survive() {
    let mut original = Document::new("Original");
    let page = original.first_page().unwrap();
    let id = original.create(page, NodeKind::Frame, "Before", 0., 0., 40., 40.).unwrap();
    let mut ours = original.clone();
    let mut theirs = original.clone();
    ours.node_mut(id).unwrap().name = "After".into();
    theirs.node_mut(id).unwrap().visible = false;
    let (output, result) = merge(&bytes(&original), &bytes(&ours), &bytes(&theirs), "fields");
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let file = load_bytes_with_versions(&result).unwrap();
    let layer = file.doc.node(id).unwrap();
    assert_eq!(layer.name, "After");
    assert!(!layer.visible);
}

#[test]
fn conflicting_edits_and_invalid_archives_leave_ours_intact() {
    let mut doc = Document::new("Original");
    let base = save_bytes(&doc, None).unwrap();
    doc.name = "Local".into();
    let ours = save_bytes(&doc, None).unwrap();
    doc.name = "Incoming".into();
    let theirs = save_bytes(&doc, None).unwrap();
    for incoming in [theirs.as_slice(), b"broken"] {
        let (output, result) = merge(&base, &ours, incoming, "conflict");
        assert_eq!(output.status.code(), Some(1));
        assert_eq!(result, ours);
    }
}

fn bytes(doc: &Document) -> Vec<u8> {
    save_bytes(doc, None).unwrap()
}

fn clean_merge(base: &Document, ours: &Document, theirs: &Document, case: &str) -> Document {
    let (output, data) = merge(&bytes(base), &bytes(ours), &bytes(theirs), case);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    load_bytes_with_versions(&data).unwrap().doc
}

fn conflict(base: &Document, ours: &Document, theirs: &Document, case: &str, reason: &str) {
    let local = bytes(ours);
    let (output, data) = merge(&bytes(base), &local, &bytes(theirs), case);
    let err = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{err}");
    assert!(err.contains(reason), "{err}");
    assert_eq!(data, local);
}

fn style(n: u32, name: &str) -> figcraft_doc::Style {
    figcraft_doc::Style {
        id: format!("S:{n}"),
        name: name.into(),
        description: String::new(),
        kind: figcraft_doc::StyleKind::Paint { paints: vec![] },
        bound: Default::default(),
    }
}

#[test]
fn adding_a_style_does_not_reuse_a_deleted_style_id() {
    let mut base = Document::new("Styles");
    base.styles = vec![style(1, "Keep"), style(2, "Delete")];
    let mut ours = base.clone();
    ours.styles.pop();
    let mut theirs = base.clone();
    theirs.styles.push(style(3, "Add"));
    let merged = clean_merge(&base, &ours, &theirs, "styles");
    assert_eq!(merged.styles.len(), 2);
    assert_eq!(merged.style("S:1").unwrap().name, "Keep");
    assert!(merged.style("S:2").is_none());
    assert_eq!(merged.style("S:3").unwrap().name, "Add");
}

#[test]
fn a_second_merge_cannot_bind_a_new_layer_to_an_unrelated_style() {
    let base = Document::new("Styles");
    let mut ours = base.clone();
    let mut theirs = base.clone();
    ours.styles.push(style(1, "Local"));
    theirs.styles.push(style(1, "Remote"));
    let merged = clean_merge(&base, &ours, &theirs, "first");
    assert_eq!(merged.styles.len(), 2);
    let mut next = theirs.clone();
    let page = next.first_page().unwrap();
    let node = next.create(page, NodeKind::Frame, "Card", 0., 0., 20., 20.).unwrap();
    next.node_mut(node).unwrap().styles.fill = Some("S:1".into());
    conflict(&theirs, &merged, &next, "second", "ambiguous asset");
}

#[test]
fn an_embedded_branch_still_edits_the_incoming_layer_after_renumbering() {
    let base = Document::new("Branches");
    let page = base.first_page().unwrap();
    let mut ours = base.clone();
    let mut theirs = base.clone();
    let local = ours.create(page, NodeKind::Frame, "Local", 0., 0., 20., 20.).unwrap();
    let remote = theirs.create(page, NodeKind::Frame, "Remote", 0., 0., 20., 20.).unwrap();
    let mut head = theirs.clone();
    head.node_mut(remote).unwrap().name = "Edited".into();
    let branch = Branch {
        id: "edit".into(),
        name: "Edit".into(),
        client: 1,
        state: BranchState::Active,
        time: 2,
        base: Arc::new(theirs.clone()),
        head: Arc::new(head),
        versions: vec![],
    };
    let incoming = save_bytes_with_history(&theirs, None, &[], &[branch]).unwrap();
    let (output, data) = merge(&bytes(&base), &bytes(&ours), &incoming, "embedded");
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let file = load_bytes_with_versions(&data).unwrap();
    let moved = file.doc.nodes().find(|n| n.name == "Remote").unwrap().id;
    assert_ne!(local, moved);
    let mut session = figcraft_engine::Session::with_document(file.doc);
    *session.ds_mut().unwrap().branches_mut() = file.branches;
    let params = serde_json::json!({"id": "edit"});
    let review = session.execute("branch.review", &params).unwrap();
    assert_eq!(review["conflicts"], serde_json::json!([]));
    session.execute("branch.merge", &params).unwrap();
    let edited = session.doc().unwrap();
    assert_eq!(edited.node(moved).unwrap().name, "Edited");
    assert_eq!(edited.node(local).unwrap().name, "Local");
}

#[test]
fn navigation_merges_but_competing_explicit_opening_pages_conflict() {
    let mut base = Document::new("Pages");
    let second = base.add_page("Second");
    let third = base.add_page("Third");
    base.current_page = base.first_page();
    let mut ours = base.clone();
    let mut theirs = base.clone();
    ours.current_page = Some(second);
    theirs.current_page = Some(third);
    ours.node_mut(second).unwrap().name = "Left".into();
    theirs.node_mut(third).unwrap().name = "Right".into();
    let merged = clean_merge(&base, &ours, &theirs, "navigation");
    assert_eq!(merged.node(second).unwrap().name, "Left");
    assert_eq!(merged.node(third).unwrap().name, "Right");
    for (doc, page) in [(&mut ours, second), (&mut theirs, third)] {
        if let NodeKind::Page { opening, .. } = &mut doc.node_mut(page).unwrap().kind {
            *opening = true;
        }
    }
    conflict(&base, &ours, &theirs, "opening", "opening page");
}

#[test]
fn identical_manifests_do_not_hide_different_published_snapshots() {
    let base = Document::new("Library");
    let publish = |name| {
        let mut doc = base.clone();
        let mut snapshot = base.clone();
        snapshot.name = String::from(name);
        doc.published = Some(Arc::new(figcraft_doc::PublishedLibrary {
            manifest: figcraft_doc::LibraryManifest { id: "common".into(), version: 1, ..Default::default() },
            doc: Arc::new(snapshot),
        }));
        doc
    };
    conflict(&base, &publish("Left"), &publish("Right"), "library", "published library");
}

#[test]
fn combined_image_budget_is_checked_before_replacing_ours() {
    let base = Document::new("Images");
    let side = |prefix: &str| {
        let mut doc = base.clone();
        let image = figcraft_doc::ImageData::new(Arc::new(vec![1]), 1, 1);
        for i in 0..=figcraft_format::IMAGE_BUDGET.images / 2 {
            doc.images.insert(format!("{prefix}{i}"), image.clone());
        }
        doc
    };
    conflict(&base, &side("left"), &side("right"), "budget", "merged archive");
}

#[test]
fn identical_shared_additions_are_kept_once() {
    let base = Document::new("Common");
    let page = base.first_page().unwrap();
    let mut ours = base.clone();
    let shared = ours.create(page, NodeKind::Frame, "Shared", 0., 0., 20., 20.).unwrap();
    let mut theirs = ours.clone();
    ours.name = "Local".into();
    theirs.node_mut(page).unwrap().name = "Incoming".into();
    let merged = clean_merge(&base, &ours, &theirs, "common");
    assert_eq!(merged.name, "Local");
    assert_eq!(merged.node(page).unwrap().name, "Incoming");
    assert_eq!(merged.node(shared).unwrap().guid, ours.node(shared).unwrap().guid);
    assert_eq!(merged.node_count(), ours.node_count());
    theirs.node_mut(shared).unwrap().name = "Changed".into();
    conflict(&base, &ours, &theirs, "diverged", "conflicting additions");
}

#[test]
fn output_must_not_alias_an_input_through_a_hard_link() {
    let dir = std::env::temp_dir().join(format!("figcraft-merge-{}-alias", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let original = bytes(&Document::new("Original"));
    fs::write(dir.join("base"), &original).unwrap();
    fs::hard_link(dir.join("base"), dir.join("ours")).unwrap();
    fs::write(dir.join("theirs"), &original).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_figcraft-cli"))
        .current_dir(&dir)
        .args(["merge-file", "base", "ours", "theirs", "--automation-read-root", ".", "--automation-write-root", "."])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("OURS must be separate"));
    assert_eq!(fs::read(dir.join("ours")).unwrap(), original);
    fs::remove_dir_all(dir).unwrap();
}
