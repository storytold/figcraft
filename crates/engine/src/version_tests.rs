//! Version history: save, list, restore (one undo step), rename, delete, duplicate, persistence in
//! the `.figcraft` file and bad parameters.

use serde_json::{Value, json};

use crate::params::id_of;
use crate::{EngineError, Session};

fn rect(s: &mut Session, x: f64) -> figcraft_doc::NodeId {
    id_of(&s.execute("shape.rectangle", &json!({"x": x, "y": 0, "width": 10, "height": 10})).unwrap()["id"]).unwrap()
}

fn count(s: &Session) -> usize {
    s.doc().unwrap().node_count()
}

fn list(s: &mut Session) -> Vec<Value> {
    s.execute("version.list", &json!({})).unwrap().as_array().unwrap().clone()
}

#[test]
fn save_list_restore_and_undo() {
    let mut s = Session::new();
    s.execute("file.rename", &json!({"name": "Shop"})).unwrap();
    rect(&mut s, 0.0);
    let one = count(&s);
    let v = s.execute("file.saveVersion", &json!({"name": "  First  ", "description": "one box"})).unwrap();
    assert_eq!(v["name"], "First");
    assert_eq!(v["description"], "one box");
    assert_eq!(v["index"], 0);
    assert!(s.ds().unwrap().is_dirty(), "a new version is an unsaved change");
    rect(&mut s, 20.0);
    let v2 = s.execute("file.saveVersion", &json!({})).unwrap();
    assert_eq!(v2["name"], "Version 2", "untitled versions are numbered");
    rect(&mut s, 40.0);
    let three = count(&s);
    let l = list(&mut s);
    assert_eq!(l.len(), 2);
    assert_eq!(l[0]["name"], "First");
    assert!(l[0]["time"].as_u64().unwrap() > 0);
    // The panel request comes with the same list.
    assert_eq!(s.execute("file.versionHistory", &json!({})).unwrap(), Value::Array(l.clone()));
    assert!(s.ui_requests.iter().any(|r| r.kind == "panel.versionHistory"));

    // Restore by id: the content goes back, the file name stays; one undo step brings it back.
    s.execute("file.rename", &json!({"name": "Shop v2"})).unwrap();
    let r = s.execute("version.restore", &json!({"id": l[0]["id"]})).unwrap();
    assert_eq!(r["name"], "First");
    assert_eq!(count(&s), one);
    assert_eq!(s.doc().unwrap().name, "Shop v2");
    assert!(s.selection().is_empty());
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(count(&s), three);
    s.execute("edit.redo", &json!({})).unwrap();
    assert_eq!(count(&s), one);
    // By index.
    s.execute("version.restore", &json!({"index": 1})).unwrap();
    assert_eq!(count(&s), one + 1);
    assert_eq!(list(&mut s).len(), 3, "restoring keeps the history (plus a checkpoint of what the first restore replaced)");
}

#[test]
fn rename_delete_duplicate() {
    let mut s = Session::new();
    s.execute("file.rename", &json!({"name": "App"})).unwrap();
    rect(&mut s, 0.0);
    let a = s.execute("file.saveVersion", &json!({"name": "A", "description": "first"})).unwrap();
    rect(&mut s, 20.0);
    s.execute("file.saveVersion", &json!({"name": "B"})).unwrap();
    // Rename keeps the description unless one is given.
    let r = s.execute("version.rename", &json!({"id": a["id"], "name": "Alpha"})).unwrap();
    assert_eq!((r["name"].as_str(), r["description"].as_str()), (Some("Alpha"), Some("first")));
    s.execute("version.rename", &json!({"index": 0, "name": "Alpha", "description": "changed"})).unwrap();
    assert_eq!(list(&mut s)[0]["description"], "changed");
    assert!(s.execute("version.rename", &json!({"index": 0, "name": "   "})).is_err());
    // Long names are clipped.
    s.execute("version.rename", &json!({"index": 1, "name": "x".repeat(5000)})).unwrap();
    assert_eq!(list(&mut s)[1]["name"].as_str().unwrap().chars().count(), figcraft_format::MAX_VERSION_NAME);

    // Duplicate opens the version in a new tab without touching this one.
    let before = count(&s);
    let d = s.execute("version.duplicate", &json!({"id": a["id"]})).unwrap();
    assert_eq!(d["index"], 1);
    assert_eq!(s.active, 1);
    assert_eq!(s.doc().unwrap().name, "App (Alpha)");
    assert_eq!(count(&s), before - 1);
    assert!(s.ds().unwrap().versions.is_empty());
    s.execute("doc.switch", &json!({"index": 0})).unwrap();
    assert_eq!(count(&s), before);

    // Delete.
    s.execute("version.delete", &json!({"id": a["id"]})).unwrap();
    let l = list(&mut s);
    assert_eq!(l.len(), 1);
    assert_eq!(l[0]["index"], 0);
    assert!(s.execute("version.restore", &json!({"id": a["id"]})).is_err());
}

#[test]
fn duplicate_leaves_comments_in_the_source() {
    let dir = std::env::temp_dir().join(format!("figcraft-version-dup-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("copy.figcraft").to_string_lossy().to_string();
    let comments = |s: &mut Session| s.execute("comment.list", &json!({"page": "all"})).unwrap()["comments"].as_array().unwrap().len();
    let mut s = Session::new();
    rect(&mut s, 0.0);
    s.execute("comment.add", &json!({"x": 0, "y": 0, "text": "Open"})).unwrap();
    let done = s.execute("comment.add", &json!({"x": 5, "y": 5, "text": "Done"})).unwrap();
    s.execute("comment.resolve", &json!({"id": done["id"]})).unwrap();
    let v = s.execute("file.saveVersion", &json!({"name": "Review"})).unwrap();
    let design = count(&s);

    s.execute("version.duplicate", &json!({"id": v["id"]})).unwrap();
    assert_eq!(comments(&mut s), 0);
    s.execute("file.save", &json!({"path": path})).unwrap();
    let mut t = Session::empty();
    t.execute("file.open", &json!({"path": path})).unwrap();
    assert_eq!(count(&t), design);
    assert_eq!(comments(&mut t), 0);

    // The source and its snapshot keep both threads.
    s.execute("doc.switch", &json!({"index": 0})).unwrap();
    assert_eq!(comments(&mut s), 2);
    let snapshot = crate::cmd::file::read_version(&s.ds().unwrap().versions[0]).unwrap();
    assert_eq!(snapshot.comments.len(), 2);
    assert!(snapshot.comments.iter().any(|c| c.resolved));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn bad_indexes_and_ids_are_rejected() {
    let mut s = Session::new();
    rect(&mut s, 0.0);
    s.execute("file.saveVersion", &json!({"name": "Only"})).unwrap();
    rect(&mut s, 20.0);
    let n = count(&s);
    for p in [
        json!({"index": -1}),
        json!({"index": 1}),
        json!({"index": 0.5}),
        json!({"index": "NaN"}),
        json!({"index": 1e300}),
        json!({"id": "nope"}),
        json!({}),
        json!(null),
    ] {
        for cmd in ["version.restore", "version.delete", "version.duplicate"] {
            assert!(matches!(s.execute(cmd, &p), Err(EngineError::BadParams { .. })), "{cmd} {p}");
        }
        let mut q = p.as_object().cloned().unwrap_or_default();
        q.insert("name".into(), json!("x"));
        assert!(s.execute("version.rename", &Value::Object(q)).is_err(), "rename {p}");
    }
    // Nothing changed: a negative index never restores version 0.
    assert_eq!(count(&s), n);
    assert_eq!(list(&mut s).len(), 1);
    assert_eq!(s.docs.len(), 1);
}

#[test]
fn history_is_capped() {
    let mut s = Session::new();
    for i in 0..figcraft_format::MAX_VERSIONS {
        s.execute("file.saveVersion", &json!({"name": format!("v{i}")})).unwrap();
    }
    assert!(matches!(s.execute("file.saveVersion", &json!({})), Err(EngineError::Disabled(..))));
    let l = list(&mut s);
    assert_eq!(l.len(), figcraft_format::MAX_VERSIONS);
    // Ids are unique even when saved within the same millisecond.
    let ids: std::collections::BTreeSet<&str> = l.iter().filter_map(|v| v["id"].as_str()).collect();
    assert_eq!(ids.len(), l.len());
}

#[test]
fn versions_persist_in_the_file() {
    let dir = std::env::temp_dir().join(format!("figcraft-versions-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("history.figcraft").to_string_lossy().to_string();
    let mut s = Session::new();
    rect(&mut s, 0.0);
    let one = count(&s);
    s.execute("file.saveVersion", &json!({"name": "Start", "description": "a box"})).unwrap();
    rect(&mut s, 20.0);
    s.execute("file.save", &json!({"path": path})).unwrap();
    assert!(!s.ds().unwrap().is_dirty());

    // Reopen in a fresh session: the history is there and restores.
    let mut t = Session::empty();
    t.execute("file.open", &json!({"path": path})).unwrap();
    let l = list(&mut t);
    assert_eq!(l.len(), 1);
    assert_eq!((l[0]["name"].as_str(), l[0]["description"].as_str()), (Some("Start"), Some("a box")));
    assert!(!t.ds().unwrap().is_dirty());
    t.execute("version.restore", &json!({"index": 0})).unwrap();
    assert_eq!(count(&t), one);
    // Deleting a version is an unsaved change; saving drops it from the file.
    t.execute("edit.undo", &json!({})).unwrap();
    t.execute("version.delete", &json!({"index": 0})).unwrap();
    assert!(t.ds().unwrap().is_dirty());
    t.execute("file.save", &json!({})).unwrap();
    t.execute("file.revert", &json!({})).unwrap();
    // Only the checkpoint the restore made of the file as opened is left.
    assert_eq!(list(&mut t).iter().map(|v| v["auto"] == true).collect::<Vec<_>>(), vec![true]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn restore_preview_and_undo_preserve_snapshot_across_style_and_variable_revisions() {
    let dir = std::env::temp_dir().join(format!("figcraft-version-restore-lossless-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("revisions.figcraft").to_string_lossy().to_string();

    let mut s = Session::new();
    let screen2 =
        id_of(&s.execute("frame.create", &json!({"x": 600, "y": 0, "width": 200, "height": 200, "name": "Screen 2"})).unwrap()["id"]).unwrap();

    // Paint style and color variable that will change between Version A and Version B.
    let swatch =
        id_of(&s.execute("shape.rectangle", &json!({"x": 0, "y": 300, "width": 20, "height": 20, "props": {"fill": "#e03131"}})).unwrap()["id"])
            .unwrap();
    let style_id = s.execute("style.create", &json!({"type": "paint", "name": "Brand", "from": swatch})).unwrap()["id"].as_str().unwrap().to_string();
    s.execute("edit.delete", &json!({"ids": [swatch]})).unwrap();

    let col_id = s.execute("variable.createCollection", &json!({"name": "Theme", "modes": ["Default"]})).unwrap()["id"].as_str().unwrap().to_string();
    let var_id = s.execute("variable.create", &json!({"collection": col_id, "name": "Accent", "type": "color", "value": "#2f9e44"})).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();

    // Inner component Badge + outer component Card containing a styled layer, a variable-bound layer,
    // and a nested Badge instance.
    let badge_frame = id_of(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 60, "height": 24, "name": "Badge"})).unwrap()["id"]).unwrap();
    let badge_bg = id_of(
        &s.execute("shape.rectangle", &json!({"parent": badge_frame, "x": 0, "y": 0, "width": 60, "height": 24, "name": "BadgeBg"})).unwrap()["id"],
    )
    .unwrap();
    s.execute("style.apply", &json!({"ids": [badge_bg], "style": style_id})).unwrap();
    let badge_comp = id_of(&s.execute("component.create", &json!({"ids": [badge_frame]})).unwrap()["id"]).unwrap();

    let card_frame =
        id_of(&s.execute("frame.create", &json!({"x": 120, "y": 0, "width": 200, "height": 120, "name": "Card"})).unwrap()["id"]).unwrap();
    let card_bg = id_of(
        &s.execute("shape.rectangle", &json!({"parent": card_frame, "x": 0, "y": 0, "width": 200, "height": 120, "name": "CardBg"})).unwrap()["id"],
    )
    .unwrap();
    s.execute("style.apply", &json!({"ids": [card_bg], "style": style_id})).unwrap();
    let card_accent =
        id_of(
            &s.execute("shape.rectangle", &json!({"parent": card_frame, "x": 10, "y": 10, "width": 40, "height": 20, "name": "AccentBar"})).unwrap()
                ["id"],
        )
        .unwrap();
    s.execute("variable.bind", &json!({"ids": [card_accent], "field": "fill", "variable": var_id})).unwrap();
    let nested_badge_in_main =
        id_of(&s.execute("instance.create", &json!({"component": badge_comp, "parent": card_frame, "x": 10, "y": 40})).unwrap()["id"]).unwrap();
    let card_comp = id_of(&s.execute("component.create", &json!({"ids": [card_frame]})).unwrap()["id"]).unwrap();

    // Top-level instance of Card with prototype interactions and custom properties.
    let card_inst = id_of(&s.execute("instance.create", &json!({"component": card_comp, "x": 360, "y": 0})).unwrap()["id"]).unwrap();
    let copy_of = |s: &Session, src: figcraft_doc::NodeId| -> figcraft_doc::NodeId {
        s.doc()
            .unwrap()
            .subtree(card_inst)
            .into_iter()
            .find(|id| *id != card_inst && s.doc().unwrap().node(*id).and_then(|n| n.source) == Some(src))
            .unwrap()
    };
    let inst_bg = copy_of(&s, card_bg);
    let inst_badge = copy_of(&s, nested_badge_in_main);

    s.execute("node.set", &json!({"id": card_inst, "props": {"name": "Hero Card A"}})).unwrap();
    s.execute("transform.resize", &json!({"ids": [card_inst], "width": 240, "height": 120})).unwrap();
    s.execute("node.set", &json!({"id": inst_bg, "props": {"name": "CardBg A"}})).unwrap();
    s.execute("proto.interaction.add", &json!({"id": inst_bg, "dest": screen2})).unwrap();
    s.execute("proto.interaction.add", &json!({"id": inst_badge, "dest": screen2})).unwrap();
    // Mirror an imported nested instance rebased from empty overrides (rebase_instance omits
    // `"interactions"` on nested roots, so an unintended rebuild during restore drops them).
    s.doc_mut().unwrap().node_mut(inst_badge).unwrap().overrides.clear();
    crate::components::rebase_instance(s.doc_mut().unwrap(), inst_badge);
    s.doc_mut().unwrap().take_dirty();

    // Save Version A.
    let v_a = s.execute("file.saveVersion", &json!({"name": "A"})).unwrap()["id"].as_str().unwrap().to_string();

    // Revise styles, variables, main components and instance overrides for Version B.
    s.execute("style.update", &json!({"style": style_id, "value": ["#1971c2"]})).unwrap();
    s.execute("variable.set", &json!({"variable": var_id, "value": "#f08c00"})).unwrap();
    s.execute("transform.resize", &json!({"ids": [badge_comp], "width": 84, "height": 24})).unwrap();
    s.execute("node.set", &json!({"id": card_bg, "props": {"name": "CardBg Main B"}})).unwrap();
    s.execute("transform.resize", &json!({"ids": [card_comp], "width": 220, "height": 120})).unwrap();
    s.execute("node.set", &json!({"id": card_inst, "props": {"name": "Hero Card B"}})).unwrap();
    s.execute("node.set", &json!({"id": inst_bg, "props": {"name": "CardBg B", "fill": "#862e9c"}})).unwrap();
    s.execute("proto.interaction.clear", &json!({"ids": [inst_bg]})).unwrap();

    // Save Version B, persist to disk, and reopen (as stored snapshots).
    let v_b = s.execute("file.saveVersion", &json!({"name": "B"})).unwrap()["id"].as_str().unwrap().to_string();
    s.execute("file.saveAs", &json!({"path": path})).unwrap();

    let mut t = Session::empty();
    t.execute("file.open", &json!({"path": path})).unwrap();

    // Capture lossless baseline copies via version.duplicate (the issue's reference workaround).
    let dup_a_idx = t.execute("version.duplicate", &json!({"id": v_a})).unwrap()["index"].as_u64().unwrap() as usize;
    let expected_a = t.docs[dup_a_idx].doc.clone();
    t.execute("doc.switch", &json!({"index": 0})).unwrap();
    let dup_b_idx = t.execute("version.duplicate", &json!({"id": v_b})).unwrap()["index"].as_u64().unwrap() as usize;
    let expected_b = t.docs[dup_b_idx].doc.clone();
    t.execute("doc.switch", &json!({"index": 0})).unwrap();

    let assert_matches = |label: &str, actual: &figcraft_doc::Document, expected: &figcraft_doc::Document| {
        let actual_interactions: usize = actual.nodes().map(|n| n.interactions.len()).sum();
        let expected_interactions: usize = expected.nodes().map(|n| n.interactions.len()).sum();
        assert_eq!(actual_interactions, expected_interactions, "{label}: interaction count changed");
        for id in [card_inst, inst_bg, inst_badge, card_bg, nested_badge_in_main] {
            let a = actual.node(id).unwrap();
            let e = expected.node(id).unwrap();
            assert_eq!(a.name, e.name, "{label}: layer {id:?} name changed");
            assert_eq!(a.interactions, e.interactions, "{label}: layer {id:?} interactions changed");
            assert_eq!(a.overrides, e.overrides, "{label}: layer {id:?} overrides changed");
            assert_eq!(a.width, e.width, "{label}: layer {id:?} width changed");
            assert_eq!(a.fills, e.fills, "{label}: layer {id:?} fills changed");
        }
    };

    // Preview A must show A without mutating it against B, and must remain read-only.
    t.execute("version.preview", &json!({"id": v_a})).unwrap();
    assert_matches("version.preview A", t.doc().unwrap(), &expected_a);
    assert!(t.execute("style.update", &json!({"style": style_id, "value": ["#000000"]})).is_err());
    t.execute("version.exitPreview", &json!({})).unwrap();
    assert_matches("version.exitPreview back to B", t.doc().unwrap(), &expected_b);

    // Restore A, save, and reopen: must match A losslessly.
    t.execute("version.restore", &json!({"id": v_a})).unwrap();
    assert_matches("version.restore A", t.doc().unwrap(), &expected_a);
    t.execute("file.save", &json!({})).unwrap();
    let mut reopened_a = Session::empty();
    reopened_a.execute("file.open", &json!({"path": path})).unwrap();
    assert_matches("reopened after restore A", reopened_a.doc().unwrap(), &expected_a);

    // Restore B, save, and reopen: must match B losslessly.
    t.execute("version.restore", &json!({"id": v_b})).unwrap();
    assert_matches("version.restore B", t.doc().unwrap(), &expected_b);
    t.execute("file.save", &json!({})).unwrap();
    let mut reopened_b = Session::empty();
    reopened_b.execute("file.open", &json!({"path": path})).unwrap();
    assert_matches("reopened after restore B", reopened_b.doc().unwrap(), &expected_b);

    // Undo and redo of version.restore across style/variable revisions must also stay lossless.
    t.execute("edit.undo", &json!({})).unwrap();
    assert_matches("edit.undo back to A", t.doc().unwrap(), &expected_a);
    t.execute("edit.redo", &json!({})).unwrap();
    assert_matches("edit.redo back to B", t.doc().unwrap(), &expected_b);

    // Repeating version.restore via edit.repeat also skips re-normalising against the replaced doc.
    t.execute("version.restore", &json!({"id": v_a})).unwrap();
    t.execute("edit.undo", &json!({})).unwrap();
    assert_matches("before edit.repeat version.restore", t.doc().unwrap(), &expected_b);
    t.execute("edit.repeat", &json!({})).unwrap();
    assert_matches("edit.repeat version.restore A", t.doc().unwrap(), &expected_a);

    // Running version.restore inside command.batch also skips re-normalising against pre-batch state.
    t.execute("version.restore", &json!({"id": v_b})).unwrap();
    assert_matches("before command.batch version.restore A", t.doc().unwrap(), &expected_b);
    t.execute("command.batch", &json!({"commands": [{"command": "version.restore", "params": {"id": v_a}}]})).unwrap();
    assert_matches("command.batch version.restore A", t.doc().unwrap(), &expected_a);

    // Subsequent ordinary style edits still normalize and propagate normally.
    t.execute("style.update", &json!({"style": style_id, "value": ["#0ca678"]})).unwrap();
    assert_eq!(
        t.doc().unwrap().node(card_bg).unwrap().fills[0].solid_color().unwrap().to_hex(),
        "0CA678",
        "ordinary style edits still propagate after restore"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn pure_commands_restore_and_batch_do_not_flag_ready_frame_changed() {
    let mut s = Session::new();
    let swatch =
        id_of(&s.execute("shape.rectangle", &json!({"x": 0, "y": 300, "width": 20, "height": 20, "props": {"fill": "#e03131"}})).unwrap()["id"])
            .unwrap();
    let style_id = s.execute("style.create", &json!({"type": "paint", "name": "Brand", "from": swatch})).unwrap()["id"].as_str().unwrap().to_string();
    s.execute("edit.delete", &json!({"ids": [swatch]})).unwrap();

    let ready_frame =
        id_of(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 200, "height": 120, "name": "Handoff"})).unwrap()["id"]).unwrap();
    let bg = id_of(
        &s.execute("shape.rectangle", &json!({"parent": ready_frame, "x": 0, "y": 0, "width": 200, "height": 120, "name": "Bg"})).unwrap()["id"],
    )
    .unwrap();
    s.execute("style.apply", &json!({"ids": [bg], "style": style_id})).unwrap();
    s.execute("node.set", &json!({"id": ready_frame, "props": {"devStatus": "readyForDev"}})).unwrap();
    assert!(!s.doc().unwrap().node(ready_frame).unwrap().dev_changed);
    assert!(s.doc().unwrap().dev_snapshots.is_empty());

    let v_a = s.execute("file.saveVersion", &json!({"name": "A"})).unwrap()["id"].as_str().unwrap().to_string();

    s.execute("style.update", &json!({"style": style_id, "value": ["#1971c2"]})).unwrap();
    assert!(s.doc().unwrap().node(ready_frame).unwrap().dev_changed, "an actual style edit marks the ready frame changed");
    let v_b = s.execute("file.saveVersion", &json!({"name": "B"})).unwrap()["id"].as_str().unwrap().to_string();

    // Previewing A must show A cleanly without flagging dev_changed against B.
    s.execute("version.preview", &json!({"id": v_a})).unwrap();
    assert!(!s.doc().unwrap().node(ready_frame).unwrap().dev_changed, "version.preview A must not flag dev_changed");
    assert!(s.doc().unwrap().dev_snapshots.is_empty(), "version.preview A must not capture a snapshot from B");
    s.execute("version.exitPreview", &json!({})).unwrap();

    // Restoring A directly, via command.batch, and via edit.undo must keep A's clean dev status.
    s.execute("version.restore", &json!({"id": v_a})).unwrap();
    assert!(!s.doc().unwrap().node(ready_frame).unwrap().dev_changed, "version.restore A must not flag dev_changed");
    assert!(s.doc().unwrap().dev_snapshots.is_empty(), "version.restore A must not capture a snapshot from B");

    s.execute("version.restore", &json!({"id": v_b})).unwrap();
    assert!(s.doc().unwrap().node(ready_frame).unwrap().dev_changed);
    s.execute("command.batch", &json!({"commands": [{"command": "version.restore", "params": {"id": v_a}}]})).unwrap();
    assert!(!s.doc().unwrap().node(ready_frame).unwrap().dev_changed, "command.batch version.restore A must not flag dev_changed");
    assert!(s.doc().unwrap().dev_snapshots.is_empty(), "command.batch version.restore A must not capture a snapshot from B");

    s.execute("edit.undo", &json!({})).unwrap();
    assert!(s.doc().unwrap().node(ready_frame).unwrap().dev_changed);
    s.execute("edit.redo", &json!({})).unwrap();
    assert!(!s.doc().unwrap().node(ready_frame).unwrap().dev_changed, "edit.redo back to A must not flag dev_changed");
    assert!(s.doc().unwrap().dev_snapshots.is_empty());
}
