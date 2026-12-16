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
    let key = merged.plugin_data["figcraft.merge"].keys().next().unwrap();
    let mut session = figcraft_engine::Session::with_document(merged.clone());
    for value in [serde_json::Value::Null, serde_json::json!("replacement")] {
        assert!(session.execute("document.setPluginData", &serde_json::json!({"plugin":"figcraft.merge","key":key,"value":value})).is_err());
    }
    let v = Version::new("v1", "v1", "", 1, Arc::new(ours.clone()));
    let past = restored(&save_bytes_with_history(&merged, None, &[v], &[]).unwrap());
    assert_eq!(past.plugin_data.get("figcraft.merge"), merged.plugin_data.get("figcraft.merge"));
    assert!(past.next_id().0 >= merged.next_id().0);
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

fn named(doc: &Document, name: &str) -> figcraft_doc::NodeId {
    doc.nodes().find(|n| n.name == name).unwrap().id
}

fn frame(doc: &mut Document, name: &str) -> figcraft_doc::NodeId {
    let page = doc.first_page().unwrap();
    doc.create(page, NodeKind::Frame, name, 0., 0., 20., 20.).unwrap()
}

fn branch(base: &Document, head: &Document) -> Branch {
    Branch {
        id: "work".into(),
        name: "Work".into(),
        time: 2,
        client: 1,
        state: BranchState::Active,
        base: Arc::new(base.clone()),
        head: Arc::new(head.clone()),
        versions: vec![],
    }
}

#[test]
fn a_style_added_under_the_same_name_does_not_block_editing_the_first() {
    let mut base = Document::new("Styles");
    base.styles = vec![style(1, "Accent")];
    let mut ours = base.clone();
    ours.styles[0].description = "Edited".into();
    ours.styles.push(style(2, "Accent"));
    let mut theirs = base.clone();
    frame(&mut theirs, "Card");
    let merged = clean_merge(&base, &ours, &theirs, "same-name");
    assert_eq!(merged.style("S:1").unwrap().description, "Edited");
    assert_eq!(merged.styles.len(), 2);
}

#[test]
fn a_moved_style_stays_identified_after_it_is_renamed() {
    let base = Document::new("Styles");
    let mut ours = base.clone();
    let mut theirs = base.clone();
    ours.styles.push(style(1, "Local"));
    theirs.styles.push(style(1, "Remote"));
    let mut merged = clean_merge(&base, &ours, &theirs, "moved-first");
    merged.styles.iter_mut().find(|s| s.name == "Remote").unwrap().name = "Renamed".into();

    // The line that kept its id can still be merged again.
    let mut local_line = ours.clone();
    let card = frame(&mut local_line, "Local card");
    local_line.node_mut(card).unwrap().styles.fill = Some("S:1".into());
    let again = clean_merge(&ours, &merged, &local_line, "moved-kept-line");
    assert_eq!(again.node(named(&again, "Local card")).unwrap().styles.fill.as_deref(), Some("S:1"));

    // The line whose style moved can't: its S:1 is no longer the merged file's.
    let mut next = theirs.clone();
    let card = frame(&mut next, "Remote card");
    next.node_mut(card).unwrap().styles.fill = Some("S:1".into());
    conflict(&theirs, &merged, &next, "moved-renamed", "ambiguous asset");
}

#[test]
fn a_saved_branch_version_keeps_every_layer_when_ids_are_replaced() {
    let base = Document::new("Versions");
    let mut ours = base.clone();
    let mut theirs = base.clone();
    frame(&mut ours, "Local");
    frame(&mut theirs, "Remote");
    let mut earlier = theirs.clone();
    frame(&mut earlier, "Only in the version");
    let mut work = branch(&theirs, &theirs);
    work.versions = vec![Version::new("v1", "v1", "", 1, Arc::new(earlier))];
    let incoming = save_bytes_with_history(&theirs, None, &[], &[work]).unwrap();
    let (output, data) = merge(&bytes(&base), &bytes(&ours), &incoming, "version-ids");
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let file = load_bytes_with_versions(&data).unwrap();
    let kept = file.branches[0].versions[0].document().unwrap();
    assert_ne!(named(&kept, "Remote"), named(&kept, "Only in the version"));
}

#[test]
fn a_sticker_mark_follows_its_renumbered_page() {
    let base = Document::new("Stickers");
    let mut ours = base.clone();
    let mut theirs = base.clone();
    let local = ours.add_page("Local");
    let remote = theirs.add_page("Remote");
    assert_eq!(local, remote);
    Arc::make_mut(&mut theirs.libraries).stickers.pages.insert(remote);
    let merged = clean_merge(&base, &ours, &theirs, "stickers");
    assert_eq!(merged.libraries.stickers.pages.iter().copied().collect::<Vec<_>>(), [named(&merged, "Remote")]);
}

#[test]
fn a_publication_of_a_renumbered_component_is_not_attached_to_another() {
    let base = Document::new("Library");
    let side = |name: &str| {
        let mut doc = base.clone();
        let page = doc.first_page().unwrap();
        doc.create(page, NodeKind::Component { description: String::new(), props: Default::default(), prop_order: vec![] }, name, 0., 0., 20., 20.)
            .unwrap();
        doc
    };
    let mut session = figcraft_engine::Session::with_document(side("Remote"));
    session.execute("library.publish", &serde_json::json!({})).unwrap();
    let published = session.doc().unwrap().clone();
    conflict(&base, &side("Local"), &published, "publication", "published library");
}

#[test]
fn an_embedded_branch_that_shares_new_ids_with_main_is_refused() {
    let base = Document::new("Branches");
    let in_space = |name: &str| {
        let mut doc = base.clone();
        doc.set_client_id(1);
        frame(&mut doc, name);
        doc
    };
    // Ours already merged a branch that made its layers in space 1.
    let ours = in_space("Merged branch work");
    let incoming = save_bytes_with_history(&base, None, &[], &[branch(&base, &in_space("Open branch work"))]).unwrap();
    let local = bytes(&ours);
    let (output, data) = merge(&bytes(&base), &local, &incoming, "branch-collision");
    assert_eq!(output.status.code(), Some(1), "{}", String::from_utf8_lossy(&output.stderr));
    assert_eq!(data, local);
}

#[test]
fn an_untouched_embedded_branch_moves_off_an_id_space_main_uses() {
    let base = Document::new("Branches");
    let mut ours = base.clone();
    ours.set_client_id(1);
    frame(&mut ours, "Merged branch work");
    let incoming = save_bytes_with_history(&base, None, &[], &[branch(&base, &base)]).unwrap();
    let (output, data) = merge(&bytes(&base), &bytes(&ours), &incoming, "branch-space");
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let mut file = load_bytes_with_versions(&data).unwrap();
    // What opening the branch and drawing in it does.
    let mut head = (*file.branches[0].head).clone();
    head.set_client_id(file.branches[0].client);
    frame(&mut head, "New branch work");
    file.branches[0].head = Arc::new(head);
    let mut session = figcraft_engine::Session::with_document(file.doc);
    *session.ds_mut().unwrap().branches_mut() = file.branches;
    session.execute("branch.merge", &serde_json::json!({"id": "work"})).unwrap();
    let merged = session.doc().unwrap();
    assert_ne!(named(merged, "Merged branch work"), named(merged, "New branch work"));
}

#[test]
fn a_shared_layer_is_kept_once_when_one_side_adds_a_neighbour() {
    let mut base = Document::new("Order");
    frame(&mut base, "First");
    frame(&mut base, "Last");
    let mut plain = base.clone();
    let shared = frame(&mut plain, "Shared");
    plain.reorder(shared, 1).unwrap();
    let mut extended = plain.clone();
    let second = frame(&mut extended, "Second");
    extended.reorder(second, 2).unwrap();
    plain.name = "Renamed".into();
    for (ours, theirs, case) in [(&extended, &plain, "order-ours"), (&plain, &extended, "order-theirs")] {
        let merged = clean_merge(&base, ours, theirs, case);
        let page = merged.first_page().unwrap();
        let names: Vec<_> = merged.node(page).unwrap().children.iter().map(|c| merged.node(*c).unwrap().name.clone()).collect();
        assert_eq!(names, ["First", "Shared", "Second", "Last"], "{case}");
        assert_eq!(merged.name, "Renamed");
    }
}

#[test]
fn a_shared_layer_placed_differently_on_each_side_is_a_conflict() {
    let mut base = Document::new("Order");
    frame(&mut base, "First");
    let mut after = base.clone();
    let shared = frame(&mut after, "Shared");
    let mut before = after.clone();
    before.reorder(shared, 0).unwrap();
    for (ours, theirs, case) in [(&after, &before, "placed-after"), (&before, &after, "placed-before")] {
        let local = bytes(ours);
        let (output, data) = merge(&bytes(&base), &local, &bytes(theirs), case);
        assert_eq!(output.status.code(), Some(1), "{case}: {}", String::from_utf8_lossy(&output.stderr));
        assert_eq!(data, local);
    }
}

fn ran(doc: &Document, commands: &[(&str, serde_json::Value)]) -> Document {
    let mut session = figcraft_engine::Session::with_document(doc.clone());
    for (command, params) in commands {
        session.execute(command, params).unwrap();
    }
    session.doc().unwrap().clone()
}

#[test]
fn identical_styles_added_on_both_sides_stay_one_style() {
    let base = Document::new("Styles");
    let mut ours = base.clone();
    ours.styles.push(style(1, "Same"));
    let mut theirs = base.clone();
    theirs.styles.push(style(1, "Same"));
    theirs.name = "Renamed".into();
    let mut merged = clean_merge(&base, &ours, &theirs, "identical-styles");
    assert_eq!(merged.styles.len(), 1);
    merged.styles[0].name = "Kept".into();

    let mut next = theirs.clone();
    let card = frame(&mut next, "Card");
    next.node_mut(card).unwrap().styles.fill = Some("S:1".into());
    let again = clean_merge(&theirs, &merged, &next, "identical-styles-again");
    assert_eq!(again.styles.len(), 1);
    assert_eq!(again.node(named(&again, "Card")).unwrap().styles.fill.as_deref(), Some("S:1"));
}

#[test]
fn identical_variables_of_different_collections_stay_apart() {
    let base = Document::new("Variables");
    let side = |collection: &str| {
        ran(
            &base,
            &[
                ("variable.createCollection", serde_json::json!({"name": collection, "modes": ["Only"]})),
                ("variable.create", serde_json::json!({"collection": collection, "name": "size", "type": "number", "value": 4})),
            ],
        )
    };
    let merged = clean_merge(&base, &side("Left"), &side("Right"), "variables");
    let collections: std::collections::BTreeSet<_> = merged.variables.variables.iter().map(|v| v.collection.clone()).collect();
    assert_eq!(collections.len(), 2);
}

#[test]
fn an_incoming_version_does_not_reuse_the_id_of_a_local_layer() {
    let base = Document::new("History");
    let mut ours = base.clone();
    let mut theirs = base.clone();
    frame(&mut ours, "Local");
    frame(&mut theirs, "Remote");
    let version = Version::new("v1", "v1", "", 1, Arc::new(theirs.clone()));
    let incoming = save_bytes_with_history(&theirs, None, &[version], &[]).unwrap();
    let (output, data) = merge(&bytes(&base), &bytes(&ours), &incoming, "history-ids");
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let file = load_bytes_with_versions(&data).unwrap();
    let saved = file.versions[0].document().unwrap();
    assert_ne!(named(&saved, "Remote"), named(&file.doc, "Local"));
}

#[test]
fn a_publication_of_a_deleted_component_cannot_claim_the_other_sides_layer() {
    let base = Document::new("Library");
    let component = |name: &str| {
        let mut doc = base.clone();
        let page = doc.first_page().unwrap();
        let kind = NodeKind::Component { description: String::new(), props: Default::default(), prop_order: vec![] };
        let id = doc.create(page, kind, name, 0., 0., 20., 20.).unwrap();
        (doc, id)
    };
    let (remote, id) = component("Remote");
    let mut published = ran(&remote, &[("library.publish", serde_json::json!({}))]);
    published.remove(id).unwrap();
    let (local, _) = component("Local");
    conflict(&base, &local, &published, "claims-theirs", "published library");
    conflict(&base, &published, &local, "claims-ours", "published library");
    // A publication that claims nothing of the other side's is kept.
    let kept = ran(&remote, &[("library.publish", serde_json::json!({}))]);
    let mut renamed = base.clone();
    renamed.name = "Renamed".into();
    assert!(clean_merge(&base, &renamed, &kept, "kept-publication").published.is_some());
}

#[test]
fn recording_a_renumbering_never_drops_plugin_data() {
    let mut base = Document::new("Plugins");
    for i in 0..figcraft_doc::plugin_store::MAX_PLUGIN_STORES {
        base.plugin_data.insert(format!("plugin-{i:03}"), [("key".to_string(), "value".to_string())].into());
    }
    let mut ours = base.clone();
    ours.styles.push(style(1, "Local"));
    let mut theirs = base.clone();
    theirs.styles.push(style(1, "Remote"));
    conflict(&base, &ours, &theirs, "plugins", "plugin");
}

#[test]
fn a_shared_layer_is_kept_once_when_one_side_deletes_its_neighbour() {
    let mut base = Document::new("Order");
    let first = frame(&mut base, "First");
    frame(&mut base, "Last");
    let mut plain = base.clone();
    let shared = frame(&mut plain, "Shared");
    plain.reorder(shared, 1).unwrap();
    let mut pruned = plain.clone();
    pruned.remove(first).unwrap();
    plain.name = "Renamed".into();
    for (ours, theirs, case) in [(&pruned, &plain, "deleted-ours"), (&plain, &pruned, "deleted-theirs")] {
        let merged = clean_merge(&base, ours, theirs, case);
        let page = merged.first_page().unwrap();
        let names: Vec<_> = merged.node(page).unwrap().children.iter().map(|c| merged.node(*c).unwrap().name.clone()).collect();
        assert_eq!(names, ["Shared", "Last"], "{case}");
        assert_eq!(merged.name, "Renamed");
    }
}

#[test]
fn two_first_branches_both_survive_and_stay_mergeable() {
    let mut base = Document::new("Branches");
    let left = frame(&mut base, "Left");
    let right = frame(&mut base, "Right");
    let side = |id: &str, layer: figcraft_doc::NodeId| {
        let mut head = base.clone();
        head.node_mut(layer).unwrap().name = format!("{id} edit");
        let mut work = branch(&base, &head);
        work.id = id.into();
        save_bytes_with_history(&base, None, &[], &[work]).unwrap()
    };
    let (output, data) = merge(&bytes(&base), &side("a", left), &side("b", right), "two-branches");
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let mut file = load_bytes_with_versions(&data).unwrap();
    assert_eq!(file.branches.len(), 2);
    for work in &mut file.branches {
        let mut head = (*work.head).clone();
        head.set_client_id(work.client);
        let added = format!("{} layer", work.id);
        frame(&mut head, &added);
        work.head = Arc::new(head);
    }
    let mut session = figcraft_engine::Session::with_document(file.doc);
    *session.ds_mut().unwrap().branches_mut() = file.branches;
    for id in ["a", "b"] {
        session.execute("branch.merge", &serde_json::json!({"id": id})).unwrap();
    }
    let merged = session.doc().unwrap();
    for name in ["a edit", "b edit", "a layer", "b layer"] {
        named(merged, name);
    }
}

#[test]
fn a_version_containing_a_deleted_layer_does_not_reuse_a_local_id() {
    let base = Document::new("History");
    let mut ours = base.clone();
    let mut theirs = base.clone();
    let local = frame(&mut ours, "Local");
    let remote = frame(&mut theirs, "Remote");
    assert_eq!(local, remote);
    let version = Version::new("v1", "v1", "", 1, Arc::new(theirs.clone()));
    theirs.remove(remote).unwrap();
    let incoming = save_bytes_with_history(&theirs, None, &[version], &[]).unwrap();
    let (output, data) = merge(&bytes(&base), &bytes(&ours), &incoming, "historical-only");
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let file = load_bytes_with_versions(&data).unwrap();
    let saved = file.versions[0].document().unwrap();
    assert_eq!(file.doc.node(local).unwrap().name, "Local");
    assert_ne!(named(&saved, "Remote"), local);
}

#[test]
fn a_new_component_never_inherits_a_deleted_publication_id() {
    let base = Document::new("Library");
    let mut ours = base.clone();
    let mut theirs = base.clone();
    let page = base.first_page().unwrap();
    let create = |doc: &mut Document, name| {
        let kind = NodeKind::Component { description: String::new(), props: Default::default(), prop_order: vec![] };
        doc.create(page, kind, name, 0., 0., 20., 20.).unwrap()
    };
    frame(&mut ours, "Local");
    let moved = create(&mut theirs, "Unpublished");
    let published = create(&mut theirs, "Published");
    let mut snapshot = theirs.clone();
    snapshot.remove(moved).unwrap();
    theirs.published = ran(&snapshot, &[("library.publish", serde_json::json!({}))]).published;
    theirs.remove(published).unwrap();
    let merged = clean_merge(&base, &ours, &theirs, "publication-id");
    assert_ne!(named(&merged, "Unpublished"), published);
    assert!(merged.node(published).is_none());
    assert!(merged.published.unwrap().manifest.component(published).is_some());
}

#[test]
fn shared_layers_keep_their_order_across_a_deleted_base_sibling() {
    let mut base = Document::new("Order");
    let middle = frame(&mut base, "Middle");
    let mut ours = base.clone();
    let first = frame(&mut ours, "First");
    frame(&mut ours, "Last");
    ours.reorder(first, 0).unwrap();
    let mut theirs = ours.clone();
    ours.remove(middle).unwrap();
    theirs.name = "Renamed".into();
    for (left, right, case) in [(&ours, &theirs, "prune-left"), (&theirs, &ours, "prune-right")] {
        let merged = clean_merge(&base, left, right, case);
        let page = merged.first_page().unwrap();
        assert_eq!(merged.node(page).unwrap().children.as_slice(), &[named(&merged, "First"), named(&merged, "Last")]);
    }
}

#[test]
fn active_branches_with_disjoint_ids_in_one_client_space_both_merge() {
    let base = Document::new("Branches");
    let side = |id: &str, skip: bool| {
        let mut head = base.clone();
        head.set_client_id(1);
        if skip {
            let discarded = frame(&mut head, "Discarded");
            frame(&mut head, id);
            head.remove(discarded).unwrap();
        } else {
            frame(&mut head, id);
        }
        let mut work = branch(&base, &head);
        work.id = id.into();
        save_bytes_with_history(&base, None, &[], &[work]).unwrap()
    };
    let (output, data) = merge(&bytes(&base), &side("left", false), &side("right", true), "disjoint-branches");
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let mut file = load_bytes_with_versions(&data).unwrap();
    for work in &mut file.branches {
        let mut head = (*work.head).clone();
        head.set_client_id(work.client);
        frame(&mut head, &format!("{} future", work.id));
        work.head = Arc::new(head);
    }
    let mut session = figcraft_engine::Session::with_document(file.doc);
    *session.ds_mut().unwrap().branches_mut() = file.branches;
    for id in ["left", "right"] {
        session.execute("branch.merge", &serde_json::json!({"id": id})).unwrap();
        named(session.doc().unwrap(), id);
        named(session.doc().unwrap(), &format!("{id} future"));
    }
}

#[test]
fn markdown_links_follow_layers_that_are_renumbered() {
    let base = Document::new("Markdown");
    let mut ours = base.clone();
    let mut theirs = base.clone();
    let local = frame(&mut ours, "Local");
    let remote = frame(&mut theirs, "Remote");
    assert_eq!(remote, local);
    let literal = format!("[example]({})", remote.link());
    let source = format!("**[target](<{}> \"open\")** and `{literal}`\n\n```md\n{literal}\n```", remote.link());
    let md = frame(&mut theirs, "Document");
    theirs.node_mut(md).unwrap().markdown = Some(source.into());
    let merged = clean_merge(&base, &ours, &theirs, "markdown");
    let target = named(&merged, "Remote").link();
    let text = merged.node(named(&merged, "Document")).unwrap().markdown.as_ref().unwrap();
    assert_eq!(text.as_str(), format!("**[target](<{target}> \"open\")** and `{literal}`\n\n```md\n{literal}\n```"));
}

#[test]
fn ambiguous_pattern_style_lineage_stops_a_later_merge() {
    let base = Document::new("Styles");
    let side = |name: &str| {
        let mut doc = base.clone();
        let pattern = frame(&mut doc, name);
        let mut fill = style(1, "Pattern");
        fill.kind = figcraft_doc::StyleKind::Paint { paints: vec![figcraft_doc::color::Paint::pattern(pattern.0)] };
        doc.styles.push(fill);
        (doc, pattern)
    };
    let (ours, local) = side("Local");
    let (theirs, _) = side("Remote");
    let mut merged = clean_merge(&base, &ours, &theirs, "pattern-first");
    assert_eq!(merged.styles.len(), 2);
    merged.styles[0] = style(1, "Unrelated");
    merged.remove(local).unwrap();
    let mut next = theirs.clone();
    let card = frame(&mut next, "Card");
    next.node_mut(card).unwrap().styles.fill = Some("S:1".into());
    conflict(&theirs, &merged, &next, "pattern-again", "ambiguous asset");
}

#[test]
fn markdown_links_follow_variables_that_are_renumbered() {
    let base = Document::new("Markdown");
    let side = |name: &str| {
        ran(
            &base,
            &[
                ("variable.createCollection", serde_json::json!({"name": "Tokens", "modes": ["Default"]})),
                ("variable.create", serde_json::json!({"collection": "Tokens", "name": name, "type": "number", "value": 4})),
            ],
        )
    };
    let ours = side("Local");
    let mut theirs = side("Remote");
    let remote = &theirs.variables.variables[0].id;
    assert_eq!(remote, &ours.variables.variables[0].id);
    let source = format!("[value]({}{remote})", figcraft_doc::MD_VARIABLE_LINK);
    let md = frame(&mut theirs, "Document");
    theirs.node_mut(md).unwrap().markdown = Some(source.into());
    let merged = clean_merge(&base, &ours, &theirs, "markdown-variable");
    let variable = merged.variables.variables.iter().find(|v| v.name == "Remote").unwrap();
    let markdown = merged.node(named(&merged, "Document")).unwrap().markdown.as_ref().unwrap();
    assert_eq!(markdown.as_str(), format!("[value]({}{})", figcraft_doc::MD_VARIABLE_LINK, variable.id));
}

fn restored(data: &[u8]) -> Document {
    let file = load_bytes_with_versions(data).unwrap();
    let mut session = figcraft_engine::Session::with_document(file.doc);
    *session.ds_mut().unwrap().versions_mut() = file.versions;
    session.execute("version.restore", &serde_json::json!({"id":"v1"})).unwrap();
    session.doc().unwrap().clone()
}

#[test]
fn restoring_either_history_cannot_move_a_comment_to_an_unrelated_layer() {
    let base = Document::new("Restore");
    let mut past = base.clone();
    let old = frame(&mut past, "Past");
    let v = Version::new("v1", "v1", "", 1, Arc::new(past.clone()));
    past.remove(old).unwrap();
    let history = save_bytes_with_history(&past, None, &[v], &[]).unwrap();
    let mut live = base.clone();
    let id = frame(&mut live, "Live");
    assert_eq!(id, old);
    let pinned = bytes(&ran(&live, &[("comment.add", serde_json::json!({"x":1,"y":1,"anchor":id,"text":"Live"}))]));
    for (left, right, case) in [(&history, &pinned, "restore-local"), (&pinned, &history, "restore-incoming")] {
        let (output, data) = merge(&bytes(&base), left, right, case);
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        let doc = load_bytes_with_versions(&data).unwrap().doc;
        assert_eq!(doc.comments[0].anchor, Some(named(&doc, "Live")));
        let past = restored(&data);
        assert_ne!(past.comments[0].anchor, Some(named(&past, "Past")));
    }
}

#[test]
fn reopening_reserves_deleted_published_ids_without_a_collision() {
    let base = Document::new("Library");
    let mut local = base.clone();
    local.name = "Renamed".into();
    let mut remote = base.clone();
    let kind = NodeKind::Component { description: String::new(), props: Default::default(), prop_order: vec![] };
    let id = remote.create(base.first_page().unwrap(), kind, "Published", 0., 0., 20., 20.).unwrap();
    remote = ran(&remote, &[("library.publish", serde_json::json!({}))]);
    remote.remove(id).unwrap();
    let mut merged = clean_merge(&base, &local, &remote, "next-published");
    assert!(merged.published.as_ref().unwrap().manifest.component(id).is_some());
    assert_ne!(frame(&mut merged, "Next"), id);
}

#[test]
fn newly_published_assets_can_have_unpublished_edits_on_their_own_side() {
    let base = Document::new("Styles");
    let mut local = base.clone();
    local.name = "Renamed".into();
    let mut remote = base.clone();
    remote.styles.push(style(20, "Ink"));
    remote = ran(
        &remote,
        &[
            ("variable.createCollection", serde_json::json!({"name":"Tokens","modes":["Default"]})),
            ("variable.create", serde_json::json!({"collection":"Tokens","name":"Size","type":"number","value":4})),
            ("library.publish", serde_json::json!({})),
        ],
    );
    remote.variables.variables[0].description = "Draft".into();
    remote.variables.collections[0].name = "Draft tokens".into();
    remote.styles[0].description = "Draft".into();
    for (left, right, case) in [(&local, &remote, "draft-incoming"), (&remote, &local, "draft-local")] {
        let merged = clean_merge(&base, left, right, case);
        assert_eq!(merged.styles[0].description, "Draft");
        assert_eq!(merged.variables.variables[0].description, "Draft");
        assert_eq!(merged.variables.collections[0].name, "Draft tokens");
        let snapshot = &merged.published.unwrap().doc;
        assert_eq!(snapshot.styles[0].description, "");
        assert_eq!(snapshot.variables.variables[0].description, "");
        assert_eq!(snapshot.variables.collections[0].name, "Tokens");
    }
}

#[test]
fn restored_and_branch_markdown_runs_follow_the_renamed_layer() {
    let base = Document::new("Links");
    let mut local = base.clone();
    frame(&mut local, "Local");
    let mut remote = base.clone();
    let id = frame(&mut remote, "Remote");
    let remote = ran(&remote, &[("node.create", serde_json::json!({"type":"document","markdown":format!("[go]({})",id.link())}))]);
    let v = Version::new("v1", "v1", "", 1, Arc::new(remote.clone()));
    let mut work = branch(&remote, &remote);
    work.versions.push(v.clone());
    let incoming = save_bytes_with_history(&remote, None, &[v], &[work]).unwrap();
    let (output, data) = merge(&bytes(&base), &bytes(&local), &incoming, "saved-links");
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let file = load_bytes_with_versions(&data).unwrap();
    let work = &file.branches[0];
    let target = named(&file.doc, "Remote").link();
    assert_ne!(target, id.link());
    for doc in [&restored(&data), &*work.base, &*work.head, &*work.versions[0].document().unwrap()] {
        let url = doc.nodes().filter_map(|n| n.kind.text()).flat_map(|t| &t.runs).find_map(|r| r.style.link.as_ref()).unwrap();
        assert_eq!(url, &target);
    }
}

#[test]
fn restoring_a_component_cannot_inherit_another_publication() {
    let base = Document::new("Components");
    let make = |name| {
        let mut doc = base.clone();
        let kind = NodeKind::Component { description: String::new(), props: Default::default(), prop_order: vec![] };
        doc.create(base.first_page().unwrap(), kind, name, 0., 0., 20., 20.).unwrap();
        doc
    };
    let mut local = make("Past");
    let v = Version::new("v1", "v1", "", 1, Arc::new(local.clone()));
    local.remove(named(&local, "Past")).unwrap();
    let ours = save_bytes_with_history(&local, None, &[v], &[]).unwrap();
    let theirs = bytes(&ran(&make("Published"), &[("library.publish", serde_json::json!({}))]));
    let (out, data) = merge(&bytes(&base), &ours, &theirs, "historic-publication");
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("published library"));
    assert_eq!(data, ours);
    let (out, data) = merge(&bytes(&base), &theirs, &ours, "historic-publication-reverse");
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let past = restored(&data);
    assert!(past.published.as_ref().unwrap().manifest.component(named(&past, "Past")).is_none());
    // Neither identity is live. Only the retained version and publication
    // reveal that restoring would publish an unrelated component.
    let mut deleted = load_bytes_with_versions(&theirs).unwrap().doc;
    deleted.remove(named(&deleted, "Published")).unwrap();
    let deleted = bytes(&deleted);
    for (left, right, case) in [(&ours, &deleted, "deleted-incoming"), (&deleted, &ours, "deleted-local")] {
        let (out, data) = merge(&bytes(&base), left, right, case);
        assert_eq!(out.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&out.stderr).contains("restoring a version"));
        assert_eq!(&data, left);
    }
}

#[test]
fn unrelated_rename_merges_with_a_reused_number_after_undo() {
    let base = Document::new("Undo");
    let mut past = base.clone();
    let mut live = base.clone();
    assert_eq!(frame(&mut past, "Past"), frame(&mut live, "Live"));
    let v = Version::new("v1", "v1", "", 1, Arc::new(past));
    let history = save_bytes_with_history(&live, None, &[v], &[]).unwrap();
    let mut other = base.clone();
    other.name = "Renamed".into();
    let rename = bytes(&other);
    for (left, right, case) in [(&history, &rename, "undo-local"), (&rename, &history, "undo-remote")] {
        let (out, data) = merge(&bytes(&base), left, right, case);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let doc = load_bytes_with_versions(&data).unwrap().doc;
        assert_eq!(doc.name, "Renamed");
        assert_eq!(named(&doc, "Live"), named(&restored(&data), "Past"));
    }
}

#[test]
fn higher_client_publication_keeps_its_number_after_reopening() {
    let base = Document::new("Library");
    let mut local = base.clone();
    local.name = "Renamed".into();
    let mut remote = base.clone();
    remote.set_client_id(1);
    frame(&mut remote, "From branch");
    let kind = NodeKind::Component { description: String::new(), props: Default::default(), prop_order: vec![] };
    let id = remote.create(base.first_page().unwrap(), kind, "Published", 0., 0., 20., 20.).unwrap();
    remote.set_client_id(0);
    remote = ran(&remote, &[("library.publish", serde_json::json!({}))]);
    remote.remove(id).unwrap();
    let mut merged = clean_merge(&base, &local, &remote, "higher-client");
    assert!(merged.published.as_ref().unwrap().manifest.component(id).is_some());
    assert!(frame(&mut merged, "Next").0 > id.0);
}

#[test]
fn board_attachments_follow_renumbered_layers() {
    use figcraft_doc::BoardItem;
    use serde_json::json;
    let base = ran(&Document::new("Start"), &[("file.newBoard", json!({"name":"Ideas"}))]);
    let remote = ran(
        &base,
        &[
            ("board.sticky", json!({"x":0,"y":0})),
            ("board.sticker", json!({"name":"rocket","x":60,"y":80})),
            ("board.tape", json!({"x1":300,"y1":0,"x2":500,"y2":80,"pattern":"dots"})),
        ],
    );
    let mut local = base.clone();
    while local.next_id().0 < remote.next_id().0 {
        frame(&mut local, "Local");
    }
    let merged = clean_merge(&base, &local, &remote, "board-attachments");
    let sticky = merged.nodes().find(|n| matches!(n.board, Some(BoardItem::Sticky { .. }))).unwrap();
    let on = merged.nodes().find_map(|n| match n.board {
        Some(BoardItem::Sticker { on, .. }) => on,
        _ => None,
    });
    assert_eq!(on, Some(sticky.id));
    let tape = merged.nodes().find(|n| matches!(n.board, Some(BoardItem::Tape { .. }))).unwrap();
    let Some(BoardItem::Tape { outline: Some(a), print: Some(b), .. }) = tape.board else { panic!("missing tape parts") };
    assert!(tape.children.contains(&a) && tape.children.contains(&b));
}
