use super::*;
use figcraft_doc::{NodeGuid, text::TextData};

fn fixture() -> (DocState, NodeId, NodeId) {
    let mut doc = Document::new("watchface");
    let page = doc.pages[0];
    let a = doc.create(page, NodeKind::Frame, "morning", 0., 0., 466., 466.).unwrap();
    let b = doc.create(page, NodeKind::Frame, "moon", 500., 0., 466., 466.).unwrap();
    for root in [a, b] {
        doc.create(root, NodeKind::Text(TextData::new("10:08").into()), "time", 50., 200., 360., 60.).unwrap();
    }
    let mut ds = DocState::new(doc, None);
    ds.selection = vec![a, b];
    (ds, a, b)
}

fn complete(setup: &mut WatchfaceSetup, active: NodeId) {
    setup.assign_active(active).unwrap();
    for mode in [SampleMode::Active, SampleMode::Aod] {
        for (i, role) in ROLES.into_iter().enumerate() {
            setup.set_cell(mode, role, PixelCell { x: 100 + i as u32 * 40, y: 200, width: 40, height: 60 }).unwrap();
        }
    }
}
#[test]
fn raw_selection_empty_duplicate_or_extra_is_not_page_fallback() {
    let (mut ds, a, b) = fixture();
    for raw in [vec![], vec![a], vec![a, a], vec![a, b, a]] {
        ds.selection = raw;
        assert!(matches!(WatchfaceSetup::capture(&ds), Err(SetupError::Pair)));
    }
}
#[test]
fn arbitrary_frame_names_and_explicit_reverse_assignment_are_valid() {
    let (ds, a, b) = fixture();
    let mut s = WatchfaceSetup::capture(&ds).unwrap();
    assert_eq!(s.suggested_active(), None);
    assert!(matches!(s.prepare(&ds), Err(SetupError::Unassigned)));
    complete(&mut s, b);
    let p = s.prepare(&ds).unwrap();
    assert_eq!(p.active.root.id, b);
    assert_eq!(p.aod.root.id, a);
    assert_eq!(p.active.mode, SampleMode::Active);
    assert_eq!(p.aod.mode, SampleMode::Aod);
    assert_eq!(p.active.root.guid, ds.doc.node(b).unwrap().guid);
    assert!(Arc::ptr_eq(&p.source, &ds.doc));
}
#[test]
fn suffix_is_suggestion_only_not_semantics() {
    let (mut ds, a, b) = fixture();
    ds.doc_mut().node_mut(a).unwrap().name = "Design_ACTIVE".into();
    ds.doc_mut().node_mut(b).unwrap().name = "Design_AOD".into();
    let mut s = WatchfaceSetup::capture(&ds).unwrap();
    assert_eq!(s.suggested_active(), Some(a));
    assert!(matches!(s.prepare(&ds), Err(SetupError::Unassigned)));
    complete(&mut s, b);
    assert_eq!(s.prepare(&ds).unwrap().active.root.id, b);
}
#[test]
fn wrong_size_hidden_blank_stale_guid_or_non_page_root_is_refused() {
    let (mut ds, a, _) = fixture();
    ds.doc_mut().node_mut(a).unwrap().width = 465.;
    assert!(matches!(WatchfaceSetup::capture(&ds), Err(SetupError::Frame)));
    ds.doc_mut().node_mut(a).unwrap().width = 466.;
    ds.doc_mut().node_mut(a).unwrap().visible = false;
    assert!(matches!(WatchfaceSetup::capture(&ds), Err(SetupError::Frame)));
    ds.doc_mut().node_mut(a).unwrap().visible = true;
    ds.doc_mut().node_mut(a).unwrap().name = " ".into();
    assert!(matches!(WatchfaceSetup::capture(&ds), Err(SetupError::Frame)));
    ds.doc_mut().node_mut(a).unwrap().name = "A".into();
    ds.doc_mut().node_mut(a).unwrap().guid = NodeGuid::ZERO;
    assert!(matches!(WatchfaceSetup::capture(&ds), Err(SetupError::Frame)));
}
#[test]
fn cells_are_explicit_bounded_and_left_to_right() {
    let (ds, a, _) = fixture();
    let mut s = WatchfaceSetup::capture(&ds).unwrap();
    s.assign_active(a).unwrap();
    assert!(matches!(s.prepare(&ds), Err(SetupError::Cells)));
    complete(&mut s, a);
    s.set_cell(SampleMode::Active, SampleRole::HourHigh, PixelCell { x: 140, y: 200, width: 40, height: 60 }).unwrap();
    assert!(matches!(s.prepare(&ds), Err(SetupError::Cells)));
    assert!(matches!(
        s.set_cell(SampleMode::Active, SampleRole::HourHigh, PixelCell { x: u32::MAX, y: 0, width: 1, height: 1 }),
        Err(SetupError::Cells)
    ));
}
#[test]
fn switching_mode_pair_discards_previous_cells() {
    let (ds, a, b) = fixture();
    let mut s = WatchfaceSetup::capture(&ds).unwrap();
    complete(&mut s, a);
    assert!(s.prepare(&ds).is_ok());
    s.assign_active(b).unwrap();
    assert!(matches!(s.prepare(&ds), Err(SetupError::Cells)));
}
#[test]
fn same_uid_content_change_is_stale_but_readonly_revision_not() {
    let (mut ds, a, _) = fixture();
    let mut s = WatchfaceSetup::capture(&ds).unwrap();
    complete(&mut s, a);
    ds.revision += 1;
    assert!(s.prepare(&ds).is_ok());
    let p = s.prepare(&ds).unwrap();
    ds.doc_mut().node_mut(a).unwrap().name = "edited".into();
    assert!(matches!(s.prepare(&ds), Err(SetupError::Stale)));
    assert!(matches!(p.recheck(&ds), Err(SetupError::Stale)));
}
#[test]
fn current_page_tab_or_live_preview_changes_refuse() {
    let (mut ds, a, b) = fixture();
    let page = ds.page;
    let extra = ds.doc_mut().add_page("other");
    let mut s = WatchfaceSetup::capture(&ds).unwrap();
    complete(&mut s, a);
    let p = s.prepare(&ds).unwrap();
    ds.page = extra;
    assert!(matches!(p.recheck(&ds), Err(SetupError::Stale)));
    ds.page = page;
    ds.uid += 1;
    assert!(matches!(p.recheck(&ds), Err(SetupError::Stale)));
    ds.uid -= 1;
    ds.selection = vec![b]; // selection is capture-only: never replace bound pair.
    assert_eq!(s.prepare(&ds).unwrap().active.root.id, a);
    ds.text_preview = Some(ds.doc.clone());
    assert!(matches!(p.recheck(&ds), Err(SetupError::Transient)));
    assert!(matches!(WatchfaceSetup::capture(&ds), Err(SetupError::Transient)));
}
#[test]
fn nested_or_scaled_selected_frame_is_refused() {
    let (mut ds, a, _) = fixture();
    ds.doc_mut().node_mut(a).unwrap().transform = figcraft_geom::Affine::new([2., 0., 0., 1., 0., 0.]);
    assert!(matches!(WatchfaceSetup::capture(&ds), Err(SetupError::Frame)));
    let (mut ds, a, b) = fixture();
    ds.doc_mut().reparent(a, b, None).unwrap();
    assert!(matches!(WatchfaceSetup::capture(&ds), Err(SetupError::Frame)));
}

#[test]
fn invalid_replacement_never_leaves_previous_valid_cell_exportable() {
    let (ds, a, _) = fixture();
    let mut s = WatchfaceSetup::capture(&ds).unwrap();
    complete(&mut s, a);
    assert!(s.prepare(&ds).is_ok());
    assert!(s.set_cell(SampleMode::Active, SampleRole::HourHigh, PixelCell { x: 100, y: 200, width: 0, height: 60 }).is_err());
    assert!(matches!(s.prepare(&ds), Err(SetupError::Cells)));
}
#[test]
fn all_four_frame_and_text_guids_must_be_distinct() {
    let (mut ds, a, b) = fixture();
    let text = ds.doc.node(a).unwrap().children[0];
    let guid = ds.doc.node(b).unwrap().guid;
    ds.doc_mut().node_mut(text).unwrap().guid = guid;
    assert!(matches!(WatchfaceSetup::capture(&ds), Err(SetupError::Pair)));
}
#[test]
fn prepared_worker_rejects_actual_edit_then_undo_to_same_arc() {
    let (ds, a, _) = fixture();
    let mut session = figcraft_engine::Session::new();
    session.docs[session.active] = ds;
    let mut setup = WatchfaceSetup::capture(session.ds().unwrap()).unwrap();
    complete(&mut setup, a);
    let p = setup.prepare(session.ds().unwrap()).unwrap();
    session.execute("node.set", &serde_json::json!({"id":a,"props":{"name":"Changed"}})).unwrap();
    assert!(!Arc::ptr_eq(&p.source, &session.ds().unwrap().doc));
    assert!(session.undo().unwrap());
    assert!(Arc::ptr_eq(&p.source, &session.ds().unwrap().doc), "native undo returned exact earlier snapshot");
    assert!(matches!(p.recheck(session.ds().unwrap()), Err(SetupError::Stale)));
}
#[test]
fn raw_cell_values_require_every_field_explicit_and_valid() {
    let valid = ["0", "0", "1", "1"].map(String::from);
    assert_eq!(parse_cell(&valid).unwrap(), PixelCell { x: 0, y: 0, width: 1, height: 1 });
    for field in 0..4 {
        for invalid in ["", "-1", "467", "12.5", "4294967296", "x", " 0", "+1"] {
            let mut values = valid.clone();
            values[field] = invalid.into();
            assert!(parse_cell(&values).is_err(), "{field}: {invalid:?}");
        }
    }
}

#[test]
fn prepared_survives_real_readonly_and_automatic_checkpoint_commands() {
    let (ds, a, _) = fixture();
    let mut session = figcraft_engine::Session::new();
    session.docs[session.active] = ds;
    session.execute("node.set", &serde_json::json!({"id":a,"props":{"name":"Edited before capture"}})).unwrap();
    let mut setup = WatchfaceSetup::capture(session.ds().unwrap()).unwrap();
    complete(&mut setup, a);
    let prepared = setup.prepare(session.ds().unwrap()).unwrap();
    let revision = session.ds().unwrap().revision;
    session.execute("doc.list", &serde_json::json!({})).unwrap();
    assert_eq!(session.execute("version.autosave", &serde_json::json!({})).unwrap()["saved"], true);
    assert_eq!(session.execute("version.autosave", &serde_json::json!({})).unwrap()["saved"], false);
    let ds = session.ds().unwrap();
    assert!(ds.revision > revision);
    assert!(Arc::ptr_eq(&prepared.source, &ds.doc));
    assert!(prepared.recheck(ds).is_ok(), "unchanged source must stay exportable");
    assert!(prepared.same_request(&setup.prepare(ds).unwrap()));
}
