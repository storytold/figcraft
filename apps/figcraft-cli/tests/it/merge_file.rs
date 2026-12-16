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
    let bytes = |doc: &Document| save_bytes(doc, None).unwrap();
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
