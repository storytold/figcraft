#![allow(clippy::unwrap_used)]
use super::*;
use figcraft_engine::Session;
fn host() -> Host {
    let h = Host::default();
    h.set_session("0123456789abcdef0123456789abcdef".into()).unwrap();
    h.connect("test".into(), "Test storage".into(), "account-a".into()).unwrap();
    h
}
fn capture(h: &Host, save_as: bool) -> (String, u64) {
    let mut session = Session::new();
    session.execute("file.new", &json!({})).unwrap();
    let doc = session.ds().unwrap().clone();
    let uid = doc.uid;
    (h.begin(vec![doc.clone()], uid, doc.revision, "example.figcraft".into(), vec![1, 2, 3], save_as).unwrap(), uid)
}
#[test]
fn off_until_explicit_registration_and_session_is_single_use() {
    let h = Host::default();
    assert!(!h.enabled());
    assert!(!h.connected());
    assert!(h.connect("test".into(), "Test".into(), "a".into()).is_err());
    assert!(host().set_session("0123456789abcdef".into()).is_err());
}
#[test]
fn each_save_has_a_choice_and_cancel_never_acknowledges_a_document() {
    let h = host();
    let (request, uid) = capture(&h, false);
    assert_eq!(h.take_events()[0].metadata["type"], "saveDialog");
    assert!(h.pending_for(uid));
    h.resolve_dialog(&request, "cancel", "").unwrap();
    let actions = h.take_actions();
    assert!(matches!(&actions[..],[Action::Save { status, .. }] if status == "cancel"));
    assert!(h.state().bindings.is_empty());
    assert!(h.result(request, "saved".into(), "file".into()).is_err());
}
#[test]
fn durable_ack_owns_its_capture_and_is_single_use() {
    let h = host();
    let (request, uid) = capture(&h, false);
    h.take_events();
    assert!(h.disconnect().is_err());
    h.resolve_dialog(&request, "provider", "durable.figcraft").unwrap();
    let event = h.take_events().remove(0);
    assert_eq!(event.metadata["type"], "save");
    assert_eq!(event.bytes, Some(vec![1, 2, 3]));
    h.result(request.clone(), "saved".into(), "file-1".into()).unwrap();
    assert!(h.result(request, "saved".into(), "file-1".into()).is_err());
    assert!(matches!(h.take_actions().as_slice(),[Action::Save { capture,resource,.. }] if capture.doc==uid && resource=="file-1"));
}
#[test]
fn replies_preserve_destination_and_admit_a_durable_resource_overwrite() {
    let h = host();
    let (request, uid) = capture(&h, false);
    h.resolve_dialog(&request, "device", "local.figcraft").unwrap();
    assert!(h.result(request.clone(), "saved".into(), "remote".into()).is_err());
    h.result(request, "download".into(), String::new()).unwrap();
    h.take_actions();
    h.take_events();
    let (request, new_owner) = capture(&h, false);
    h.state().bindings.insert(uid, "already-open".into());
    h.state().names.insert(uid, "old.figcraft".into());
    h.resolve_dialog(&request, "provider", "new.figcraft").unwrap();
    h.result(request, "saved".into(), "already-open".into()).unwrap();
    assert_eq!(h.unbind_resource_aliases(Some(new_owner), "already-open"), vec![uid]);
    assert!(h.bound_document("already-open").is_none());
    assert!(h.bound_filename(uid).is_none());
}
#[test]
fn save_ack_must_name_the_resource_it_overwrote() {
    let h = host();
    let (request, uid) = capture(&h, false);
    h.state().bindings.insert(uid, "file-a".into());
    h.resolve_dialog(&request, "provider", "a.figcraft").unwrap();
    assert!(h.result(request.clone(), "saved".into(), "file-b".into()).is_err());
    assert!(h.take_actions().is_empty());
    h.result(request, "saved".into(), "file-a".into()).unwrap();
    assert!(matches!(h.take_actions().as_slice(), [Action::Save { resource, .. }] if resource == "file-a"));
}
#[test]
fn unregister_clears_cached_account_documents_before_reconnect() {
    let h = host();
    h.state().bindings.insert(42, "account-a-resource".into());
    h.state().names.insert(42, "Account A.figcraft".into());
    h.refresh(vec![(42, 1, "Account A.figcraft".into(), false)]);
    assert_eq!(h.snapshot()["documents"][0]["resourceId"], "account-a-resource");
    h.disconnect().unwrap();
    let disconnected = h.snapshot();
    assert!(disconnected["documents"].is_null());
    assert!(disconnected["resources"].as_array().unwrap().is_empty());
    assert!(h.state().bindings.is_empty());
    assert!(h.state().names.is_empty());
    h.connect("test".into(), "Test storage".into(), "account-b".into()).unwrap();
    assert!(h.snapshot()["documents"].is_null());
}
#[test]
fn resource_reads_and_lists_are_scoped_to_current_account_connection() {
    let h = host();
    let connection = h.snapshot()["connectionId"].as_str().unwrap().to_string();
    let rows = vec![Resource { id: "file-1".into(), name: "remote.figcraft".into(), updated_at: String::new() }];
    assert!(h.set_resources("another-connection", rows.clone()).is_err());
    h.set_resources(&connection, rows).unwrap();
    assert!(h.request_open("unknown").is_err());
    let request = h.request_open("file-1").unwrap();
    assert!(h.open("forged".into(), "remote.figcraft".into(), vec![1]).is_err());
    h.open(request.clone(), "remote.figcraft".into(), vec![1]).unwrap();
    assert!(h.open(request.clone(), "remote.figcraft".into(), vec![1]).is_err());
    assert!(h.cancel_open(request.clone(), String::new()).is_err());
    assert!(h.disconnect().is_err());
    h.take_actions();
    h.finish_open(&request, "file-1", "remote.figcraft", Err("invalid archive".into()));
    assert!(h.disconnect().is_err());
    assert!(h.take_events().iter().any(|event| event.metadata["type"] == "openFailed" && event.metadata["requestId"] == request));
    h.disconnect().unwrap();
    let next = h.connect("test".into(), "Test storage".into(), "account-b".into()).unwrap();
    assert_ne!(connection, next);
    assert!(h.set_resources(&connection, Vec::new()).is_err());
    assert!(h.snapshot()["resources"].as_array().unwrap().is_empty());
}
#[test]
fn names_are_native_filenames_and_resource_ids_are_opaque() {
    assert!(valid_native_name("with accents áé.figcraft"));
    assert!(!valid_native_name("../project.figcraft"));
    assert!(!valid_native_name("project.svg"));
    assert!(!valid_id("../../project"));
    assert!(!valid_native_name("project.figcraft\0"));
}
#[test]
fn disabled_provider_does_not_discard_a_capture_already_awaiting_ack() {
    let h = host();
    let (request, uid) = capture(&h, false);
    h.set_enabled(false).unwrap();
    assert!(!h.enabled());
    assert!(h.pending_for(uid));
    h.resolve_dialog(&request, "provider", "in-flight.figcraft").unwrap();
    h.result(request, "saved".into(), "file-1".into()).unwrap();
    assert!(matches!(h.take_actions().as_slice(),[Action::Save { status,.. }] if status=="saved"));
}

fn provider_recent_frame(h: &Host, ctx: &egui::Context, events: Vec<egui::Event>) -> (egui::FullOutput, bool) {
    let mut selected = false;
    let input =
        egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(480.0, 560.0))), events, ..Default::default() };
    let mut output = ctx.run_ui(input, |ui| selected = h.recent_ui(ui));
    // Shape-only fixtures do not render textures; the separate PNG harness consumes its own uploads.
    output.textures_delta.clear();
    (output, selected)
}

fn visible_recent_text(output: &egui::FullOutput, name: &str) -> Option<egui::Rect> {
    fn collect(shape: &egui::Shape, clip: egui::Rect, found: &mut Vec<(String, egui::Rect)>) {
        match shape {
            egui::Shape::Text(text) if clip.contains_rect(text.visual_bounding_rect()) => {
                found.push((text.galley.text().to_string(), text.visual_bounding_rect()));
            }
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| collect(shape, clip, found)),
            _ => {}
        }
    }
    let mut found = Vec::new();
    for shape in &output.shapes {
        collect(&shape.shape, shape.clip_rect, &mut found);
    }
    found.into_iter().find(|(text, _)| text == name).map(|(_, rect)| rect)
}

fn click_provider_recent(h: &Host, ctx: &egui::Context, at: egui::Pos2) -> bool {
    let press = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    let _ = provider_recent_frame(h, ctx, vec![egui::Event::PointerMoved(at), press(true)]);
    provider_recent_frame(h, ctx, vec![press(false)]).1
}

#[test]
fn provider_recent_error_survives_repaint_and_success_reports_selection() {
    let h = host();
    let connection = h.snapshot()["connectionId"].as_str().unwrap().to_string();
    h.set_resources(&connection, vec![Resource { id: "file-1".into(), name: "Remote.figcraft".into(), updated_at: String::new() }]).unwrap();
    let requests: Vec<_> = (0..MAX_PENDING).map(|_| h.request_open("file-1").unwrap()).collect();
    let ctx = egui::Context::default();
    let _ = provider_recent_frame(&h, &ctx, vec![]);
    let output = provider_recent_frame(&h, &ctx, vec![]).0;
    let at = visible_recent_text(&output, "Remote.figcraft").unwrap().center();
    assert!(!click_provider_recent(&h, &ctx, at));
    let error = h.state().open_error.clone().unwrap();
    let output = provider_recent_frame(&h, &ctx, vec![]).0;
    assert!(visible_recent_text(&output, &error).is_some(), "the error must remain visible after the click frame");
    for request in requests {
        h.cancel_open(request, String::new()).unwrap();
    }
    h.take_events();
    assert!(click_provider_recent(&h, &ctx, at), "a successful provider pick lets the enclosing menu close");
    assert!(h.state().open_error.is_none());
    assert!(h.take_events().iter().any(|event| event.metadata["type"] == "openRequested"));
}

#[test]
fn provider_recent_list_scrolls_to_its_last_resource_without_hiding_device_heading() {
    let h = host();
    let connection = h.snapshot()["connectionId"].as_str().unwrap().to_string();
    h.set_resources(
        &connection,
        (0..MAX_RESOURCES)
            .map(|index| Resource { id: format!("file-{index}"), name: format!("Project {index}.figcraft"), updated_at: String::new() })
            .collect(),
    )
    .unwrap();
    let ctx = egui::Context::default();
    let _ = provider_recent_frame(&h, &ctx, vec![]);
    let mut output = provider_recent_frame(&h, &ctx, vec![]).0;
    let at = visible_recent_text(&output, "Project 0.figcraft").unwrap().center();
    assert!(visible_recent_text(&output, "Recent files on this device").is_some());
    assert!(visible_recent_text(&output, "Project 99.figcraft").is_none());
    let _ = provider_recent_frame(&h, &ctx, vec![egui::Event::PointerMoved(at)]);
    let _ = provider_recent_frame(
        &h,
        &ctx,
        vec![egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -10000.0),
            phase: egui::TouchPhase::Move,
            modifiers: Default::default(),
            source: egui::MouseWheelSource::Unknown,
        }],
    );
    for _ in 0..30 {
        output = provider_recent_frame(&h, &ctx, vec![]).0;
    }
    let last = visible_recent_text(&output, "Project 99.figcraft").unwrap().center();
    assert!(visible_recent_text(&output, "Recent files on this device").is_some());
    assert!(click_provider_recent(&h, &ctx, last));
    assert!(h.take_events().iter().any(|event| event.metadata["resourceId"] == "file-99"));
}

fn fill_transport_event_queue(h: &Host) {
    let mut state = h.state();
    for ordinal in state.events.len()..MAX_EVENTS {
        state.event(json!({"type":"queued","ordinal":ordinal}), None);
    }
}

fn terminal_resource(h: &Host) -> String {
    let connection = h.snapshot()["connectionId"].as_str().unwrap().to_string();
    let filename = format!("Remote{EXTENSION}");
    h.set_resources(&connection, vec![Resource { id: "file-1".into(), name: filename.clone(), updated_at: String::new() }]).unwrap();
    filename
}

#[test]
fn full_event_queue_retains_open_terminals_until_ordered_drain() {
    let h = host();
    let filename = terminal_resource(&h);
    let connection = h.snapshot()["connectionId"].as_str().unwrap().to_string();
    let success = h.request_open("file-1").unwrap();
    h.open(success.clone(), filename.clone(), vec![1]).unwrap();
    let failure = h.request_open("file-1").unwrap();
    h.open(failure.clone(), filename.clone(), vec![1]).unwrap();
    h.take_actions();
    fill_transport_event_queue(&h);
    h.finish_open(&success, "file-1", &filename, Ok(42));
    h.finish_open(&failure, "file-1", &filename, Err("é\n".repeat(1000)));
    h.finish_open(&success, "file-1", &filename, Err("duplicate".into()));
    h.finish_open("unowned", "file-1", &filename, Ok(99));
    assert_eq!(h.state().events.len(), MAX_EVENTS);
    assert_eq!(h.state().finished.len(), 2);
    assert!(h.disconnect().is_err());
    let first = h.take_events();
    assert_eq!(first.len(), MAX_EVENTS);
    assert!(!first.iter().any(|event| matches!(event.metadata["type"].as_str(), Some("opened" | "openFailed"))));
    let terminals = h.take_events();
    assert_eq!(terminals.len(), 2);
    assert_eq!(terminals[0].metadata["type"], "opened");
    assert_eq!(terminals[1].metadata["type"], "openFailed");
    assert_eq!(terminals.iter().map(|event| event.metadata["requestId"].as_str().unwrap()).collect::<Vec<_>>(), [success.as_str(), failure.as_str()]);
    for event in &terminals {
        assert_eq!(event.metadata["connectionId"], connection);
        assert_eq!(event.metadata["namespace"], "account-a");
    }
    let error = terminals[1].metadata["error"].as_str().unwrap();
    assert!(error.len() <= 1024 && error.chars().all(|ch| !ch.is_control()));
    assert_eq!(h.bound_document("file-1"), Some(42));
    assert!(!h.busy());
    assert!(h.take_events().is_empty());
}

#[test]
fn full_event_queue_retains_save_failure_without_duplicate_or_unowned_terminals() {
    let h = host();
    let (request, uid) = capture(&h, false);
    h.resolve_dialog(&request, "provider", &format!("Failed{EXTENSION}")).unwrap();
    h.result(request.clone(), "failed".into(), String::new()).unwrap();
    let Action::Save { capture, .. } = h.take_actions().remove(0) else { panic!("expected save action") };
    fill_transport_event_queue(&h);
    h.finish_save(&request, &capture, "failed", "", true);
    h.finish_save(&request, &capture, "failed", "", true);
    h.finish_save("unowned", &capture, "failed", "", true);
    assert_eq!(h.state().events.len(), MAX_EVENTS);
    assert_eq!(h.state().finished.len(), 1);
    assert!(h.pending_for(uid));
    assert_eq!(h.take_events().len(), MAX_EVENTS);
    let terminals = h.take_events();
    assert_eq!(terminals.len(), 1);
    assert_eq!(terminals[0].metadata["type"], "saveFailed");
    assert_eq!(terminals[0].metadata["requestId"], request);
    assert!(!h.pending_for(uid));
    assert!(!h.busy());
    assert!(h.take_events().is_empty());
}

#[test]
fn retained_terminals_are_bounded_by_admitted_reads_and_saves() {
    let h = host();
    let filename = terminal_resource(&h);
    let connection = h.snapshot()["connectionId"].as_str().unwrap().to_string();
    for _ in 0..MAX_PENDING {
        let (request, _) = capture(&h, false);
        h.resolve_dialog(&request, "provider", &format!("Failed{EXTENSION}")).unwrap();
        h.result(request, "failed".into(), String::new()).unwrap();
    }
    let saves: Vec<_> = h
        .take_actions()
        .into_iter()
        .map(|action| match action {
            Action::Save { request, capture, .. } => (request, capture),
            _ => panic!("expected save action"),
        })
        .collect();
    assert!(h.state().events.len() < MAX_EVENTS);
    let mut extra = saves[0].1.snapshots.clone();
    extra[0].uid = u64::MAX;
    assert!(h.begin(extra, u64::MAX, 1, format!("Extra{EXTENSION}"), vec![1], false).is_err());
    let mut reads = Vec::new();
    for _ in 0..MAX_PENDING {
        let request = h.request_open("file-1").unwrap();
        h.open(request.clone(), filename.clone(), vec![1]).unwrap();
        reads.push(request);
    }
    h.take_actions();
    fill_transport_event_queue(&h);
    for (request, capture) in &saves {
        h.finish_save(request, capture, "failed", "", true);
    }
    for request in &reads {
        h.finish_open(request, "file-1", &filename, Err("read failed".into()));
    }
    assert_eq!(h.state().finished.len(), 2 * MAX_PENDING);
    assert_eq!(h.state().finishing_saves.len(), MAX_PENDING);
    assert_eq!(h.state().opens.len(), MAX_PENDING);
    assert!(h.request_open("file-1").is_err());
    assert!(h.disconnect().is_err());
    assert_eq!(h.take_events().len(), MAX_EVENTS);
    let terminals = h.take_events();
    assert_eq!(terminals.len(), 2 * MAX_PENDING);
    let expected: Vec<_> = saves.iter().map(|(request, _)| request.as_str()).chain(reads.iter().map(String::as_str)).collect();
    assert_eq!(terminals.iter().map(|event| event.metadata["requestId"].as_str().unwrap()).collect::<Vec<_>>(), expected);
    for event in &terminals {
        assert_eq!(event.metadata["connectionId"], connection);
        assert_eq!(event.metadata["namespace"], "account-a");
    }
    assert!(!h.busy());
    assert!(h.take_events().is_empty());
}

#[test]
fn capture_target_must_belong_to_its_snapshot_aliases() {
    let h = host();
    let (request, _) = capture(&h, false);
    let snapshots = h.state().dialogs.get(&request).unwrap().snapshots.clone();
    assert!(h.begin(snapshots, u64::MAX, 1, format!("Other{EXTENSION}"), vec![1], false).is_err());
    assert!(!h.pending_for(u64::MAX));
}

#[test]
fn failed_save_delivery_bypasses_a_full_action_queue_without_acknowledging() {
    let h = host();
    let filename = terminal_resource(&h);
    let (request, uid) = capture(&h, false);
    h.resolve_dialog(&request, "provider", "Captured.figcraft").unwrap();
    for _ in 0..MAX_PENDING {
        let read = h.request_open("file-1").unwrap();
        h.open(read, filename.clone(), vec![1]).unwrap();
    }
    assert_eq!(h.state().actions.len(), MAX_PENDING);
    let mut errors = 0;
    assert!(h.publish_events_with(
        |metadata, bytes| {
            if metadata["type"] == "save" {
                assert_eq!(metadata["requestId"], request);
                assert_eq!(bytes.unwrap(), [1, 2, 3]);
                Err("synthetic copy failure")
            } else {
                Ok(())
            }
        },
        |_| errors += 1,
    ));
    assert_eq!(errors, 1);
    assert_eq!(h.state().failed_deliveries.len(), 1);
    assert!(h.pending_for(uid));
    assert!(h.result(request.clone(), "saved".into(), "late".into()).is_err());
    assert!(h.bound_document("late").is_none());
    let actions = h.take_actions();
    assert_eq!(actions.len(), MAX_PENDING + 1);
    let (failed_request, captured) = actions
        .into_iter()
        .find_map(|action| match action {
            Action::Save { request, capture, status, resource } => {
                assert_eq!(status, "failed");
                assert!(resource.is_empty() && capture.bytes.is_none());
                Some((request, capture))
            }
            _ => None,
        })
        .unwrap();
    assert_eq!((failed_request.as_str(), captured.doc, captured.name.as_str()), (request.as_str(), uid, "Captured.figcraft"));
    h.finish_save(&failed_request, &captured, "failed", "", true);
    let events = h.take_events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].metadata["type"], "saveFailed");
    assert_eq!(events[0].metadata["requestId"], request);
    assert!(!h.pending_for(uid));
}

#[test]
fn synchronous_accepted_choice_and_save_result_survive_dispatch_failure() {
    for fails_after_callback in [false, true] {
        let h = host();
        let (request, uid) = capture(&h, false);
        assert!(h.publish_events_with(
            |metadata, _| {
                match metadata["type"].as_str() {
                    Some("saveDialog") => h.resolve_dialog(&request, "provider", "Accepted.figcraft").unwrap(),
                    Some("save") => h.result(request.clone(), "saved".into(), "accepted-resource".into()).unwrap(),
                    _ => panic!("unexpected publication"),
                }
                assert!(h.disconnect().is_err());
                if fails_after_callback { Err("after accepted callback") } else { Ok(()) }
            },
            |_| {},
        ));
        assert!(h.state().failed_deliveries.is_empty());
        let mut actions = h.take_actions();
        assert_eq!(actions.len(), 1);
        let Action::Save { request: accepted, capture, status, resource } = actions.remove(0) else { panic!("expected accepted save") };
        assert_eq!((accepted.as_str(), capture.doc, status.as_str(), resource.as_str()), (request.as_str(), uid, "saved", "accepted-resource"));
        h.finish_save(&accepted, &capture, &status, &resource, true);
        assert_eq!(h.bound_document("accepted-resource"), Some(uid));
        assert_eq!(h.take_events()[0].metadata["type"], "saved");
    }
}

#[test]
fn failed_open_is_settled_before_a_later_batch_callback_despite_full_transport() {
    let h = host();
    let filename = terminal_resource(&h);
    let failed = h.request_open("file-1").unwrap();
    let later = h.request_open("file-1").unwrap();
    h.cancel_open(later.clone(), String::new()).unwrap();
    let mut late_callback_rejected = false;
    assert!(h.publish_events_with(
        |metadata, _| {
            if metadata["type"] == "openRequested" && metadata["requestId"] == failed {
                fill_transport_event_queue(&h);
                return Err("failed read dispatch");
            }
            if metadata["type"] == "openRequested" && metadata["requestId"] == later {
                assert!(h.state().opens.contains_key(&failed));
                assert!(h.state().queued_opens.contains(&failed));
                assert_eq!(h.state().finished.len(), 1);
                assert!(h.open(failed.clone(), filename.clone(), vec![1]).is_err());
                assert!(h.cancel_open(failed.clone(), String::new()).is_err());
                late_callback_rejected = true;
            }
            Ok(())
        },
        |_| {},
    ));
    assert!(late_callback_rejected);
    assert!(h.take_actions().is_empty());
    let terminals = h.take_events();
    assert_eq!(terminals.len(), 1);
    assert_eq!(terminals[0].metadata["type"], "openFailed");
    assert_eq!(terminals[0].metadata["requestId"], failed);
    assert_eq!(terminals[0].metadata["resourceId"], "file-1");
    let retry = h.request_open("file-1").unwrap();
    h.open(retry.clone(), filename.clone(), vec![1]).unwrap();
    assert!(matches!(h.take_actions().as_slice(), [Action::Open { request, .. }] if request == &retry));
    h.finish_open(&retry, "file-1", &filename, Ok(99));
    assert_eq!(h.bound_document("file-1"), Some(99));
}

#[test]
fn queued_and_taken_terminals_preserve_connection_and_reject_nested_publication() {
    let h = host();
    terminal_resource(&h);
    let old_connection = h.snapshot()["connectionId"].clone();
    let request = h.request_open("file-1").unwrap();
    h.cancel_open(request.clone(), String::new()).unwrap();
    assert!(h.state().opens.is_empty());
    assert!(h.disconnect().is_err());
    let mut kinds = Vec::new();
    h.publish_events_with(
        |metadata, _| {
            assert!(h.disconnect().is_err());
            assert!(h.connect("other".into(), "Other".into(), "other-account".into()).is_err());
            assert!(!h.publish_events_with(|_, _| -> Result<(), ()> { panic!("nested dispatch") }, |_| {}));
            assert_eq!(metadata["connectionId"], old_connection);
            kinds.push(metadata["type"].as_str().unwrap().to_string());
            Ok::<_, ()>(())
        },
        |_| {},
    );
    assert_eq!(kinds, ["openRequested", "openCancelled"]);
    assert!(!h.busy());
    h.disconnect().unwrap();
    let new_connection = h.connect("other".into(), "Other".into(), "other-account".into()).unwrap();
    assert_ne!(new_connection, old_connection.as_str().unwrap());
    assert!(h.cancel_open(request, String::new()).is_err());
}

#[test]
fn failed_chooser_and_already_admitted_read_keep_their_distinct_owners() {
    let h = host();
    let filename = terminal_resource(&h);
    let (choice, uid) = capture(&h, false);
    let read = h.request_open("file-1").unwrap();
    h.publish_events_with(
        |metadata, _| {
            if metadata["type"] == "openRequested" {
                h.open(read.clone(), filename.clone(), vec![1]).unwrap();
            }
            Err("dispatch failure")
        },
        |_| {},
    );
    assert!(h.pending_for(uid));
    assert!(h.resolve_dialog(&choice, "provider", "Late.figcraft").is_err());
    let actions = h.take_actions();
    assert_eq!(actions.len(), 2);
    assert!(matches!(actions.first(), Some(Action::Open { request, .. }) if request == &read));
    assert!(matches!(actions.last(), Some(Action::Save { request, status, .. }) if request == &choice && status == "failed"));
    assert!(!h.state().finished.iter().any(|terminal| terminal.request == read));
}

#[test]
fn failed_delivery_snapshots_are_bounded_by_admitted_save_ownership() {
    let h = host();
    let mut last_uid = 0;
    for _ in 0..MAX_PENDING {
        let (_, uid) = capture(&h, false);
        last_uid = uid;
    }
    h.publish_events_with(|_, _| Err("choice dispatch failed"), |_| {});
    assert_eq!(h.state().failed_deliveries.len(), MAX_PENDING);
    assert_eq!(h.state().finishing_saves.len(), MAX_PENDING);
    assert!(h.pending_for(last_uid));
    let mut session = Session::new();
    session.execute("file.new", &json!({})).unwrap();
    let snapshot = session.ds().unwrap().clone();
    assert!(h.begin(vec![snapshot.clone()], snapshot.uid, snapshot.revision, "Extra.figcraft".into(), vec![1], false).is_err());
    assert!(h.state().failed_deliveries.iter().all(|action| matches!(action, Action::Save { capture, .. } if capture.bytes.is_none())));
}
