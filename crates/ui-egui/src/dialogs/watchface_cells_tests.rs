//! Native egui interactions with the real geometry worker. No rendering, picker or writes.
use super::*;
use crate::export_preview_tests::{click, labelled};
use crate::layers_drag_tests::Ui;

fn fixture() -> (Ui, NodeId, NodeId) {
    figcraft_text::scan_system_fonts();
    let (mut s, a, b) = real_pair_session();
    let before = s.ds().unwrap().doc.clone();
    let clock = before.node(b).unwrap().children[0];
    s.doc_mut().unwrap().node_mut(clock).unwrap().kind.text_mut().unwrap().style.font_size = 32.;
    figcraft_engine::normalize(s.doc_mut().unwrap(), &before);
    let mut u = Ui::new(s);
    u.screen.y = 1200.;
    u.ctx.enable_accesskit();
    assert!(begin(&mut u.app));
    (u, a, b)
}

fn setup(app: &mut FigApp) -> &mut WatchfaceSetup {
    let Some(Phase::Setup(setup)) = app.watchface_export.as_mut().map(|s| &mut s.phase) else { panic!("expected setup") };
    setup
}

fn start(u: &mut Ui, a: NodeId) {
    setup(&mut u.app).assign_active(a).unwrap();
    let state = u.app.watchface_export.as_mut().unwrap();
    let scope = state.stamp.scope(&u.app.windows).unwrap();
    let Phase::Setup(form) = &mut state.phase else { panic!() };
    form.start_suggestion(&u.ctx, u.app.session.ds().unwrap(), scope).unwrap();
    assert!(form.suggesting());
}

fn no_suggestion(u: &mut Ui) {
    poll(&mut u.app);
    assert!(!setup(&mut u.app).suggesting());
    assert!(u.app.pending_dialog.is_none());
}

fn button(u: &mut Ui, name: &str) {
    let p = labelled(u).into_iter().find(|(label, _)| label == name).unwrap_or_else(|| panic!("no {name}")).1;
    click(u, p);
}

fn wait_preview(u: &mut Ui) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while !labelled(u).iter().any(|(label, _)| label == "Apply suggested cells") {
        assert!(setup(&mut u.app).suggesting(), "worker did not produce a preview");
        assert!(std::time::Instant::now() < deadline, "worker timeout");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

fn prepared(u: &Ui) -> Option<PreparedWatchface> {
    let Some(Phase::Setup(form)) = u.app.watchface_export.as_ref().map(|s| &s.phase) else { panic!("left setup") };
    form.prepare(u.app.session.ds().unwrap()).ok()
}

fn pixel_fields(u: &mut Ui) -> std::collections::BTreeMap<String, egui::Pos2> {
    let mut fields = std::collections::BTreeMap::new();
    for _ in 0..4 {
        for (_, node) in u.frame_output(vec![]).platform_output.accesskit_update.unwrap().nodes {
            if let (Some(label), Some(b)) = (node.label(), node.bounds())
                && (label.starts_with("ACTIVE ") || label.starts_with("AOD "))
            {
                fields.insert(label.to_owned(), egui::pos2((b.x0 + b.x1) as f32 / 2., (b.y0 + b.y1) as f32 / 2.));
            }
        }
    }
    assert_eq!(fields.len(), 40);
    fields
}

#[test]
fn a_person_must_start_suggestions_in_the_current_modal() {
    let (s, a, _) = session();
    let mut u = Ui::new(s);
    assert!(begin(&mut u.app));
    setup(&mut u.app).assign_active(a).unwrap();
    let state = u.app.watchface_export.as_mut().unwrap();
    let scope = state.stamp.scope(&u.app.windows).unwrap();
    let Phase::Setup(form) = &mut state.phase else { panic!() };
    let request = file_access::from_automation(|| form.start_suggestion(&u.ctx, u.app.session.ds().unwrap(), scope));
    assert_eq!(request, Err(tr("Watchface resource export requires native user input.")));
    no_suggestion(&mut u);
}

#[test]
#[ignore = "Exact Liberation Mono Regular and an isolated font generation"]
fn editable_ten_cell_preview_needs_a_real_apply_click_and_never_builds() {
    let (mut u, a, b) = fixture();
    let source = u.app.session.ds().unwrap().doc.clone();
    let text = source.node(a).unwrap().children[0];
    button(&mut u, &format!("Synthetic Dial ({}) · Time ({})", a.0, text.0));
    button(&mut u, "Suggest cells");
    wait_preview(&mut u);
    assert!(prepared(&u).is_none(), "nothing applied yet");
    let fields = pixel_fields(&mut u);
    click(&mut u, fields["AOD Minute ones Height"]);
    let all = egui::Modifiers::COMMAND;
    u.frame_with(vec![egui::Event::Key { key: egui::Key::A, physical_key: None, pressed: true, repeat: false, modifiers: all }], all);
    let out = u.frame_output(vec![egui::Event::Text("0".into())]);
    let update = out.platform_output.accesskit_update.expect("AccessKit update after editing a suggested cell");
    let error = tr("Enter every integer pixel field explicitly; cells must fit and be ordered left to right.");
    assert!(
        update.nodes.iter().any(|(_, n)| {
            n.role() == egui::accesskit::Role::Status && n.live() == Some(egui::accesskit::Live::Polite) && n.label() == Some(error)
        }),
        "invalid suggested cell must announce its error without taking focus"
    );
    button(&mut u, "Apply suggested cells");
    assert!(prepared(&u).is_none(), "invalid final field must block both modes");
    assert!(setup(&mut u.app).suggesting());
    click(&mut u, fields["AOD Minute ones Height"]);
    u.frame_with(vec![egui::Event::Key { key: egui::Key::A, physical_key: None, pressed: true, repeat: false, modifiers: all }], all);
    u.frame(vec![egui::Event::Text("42".into())]);
    button(&mut u, "Apply suggested cells");
    no_suggestion(&mut u);
    let p = prepared(&u).unwrap();
    assert_eq!((p.active.root.id, p.active.text.id, p.aod.root.id), (a, text, b));
    assert_eq!((p.active.slots.len(), p.aod.slots.len()), (5, 5));
    assert!(p.active.slots[0].cell.height > p.aod.slots[0].cell.height, "distinct mode geometry");
    assert_eq!(p.aod.slots[4].cell.height, 42);
    assert!(Arc::ptr_eq(&source, &u.app.session.ds().unwrap().doc));
    assert!(u.app.ui.watchface_open);
    button(&mut u, "Suggest cells");
    no_suggestion(&mut u);
    assert!(prepared(&u).unwrap().same_request(&p), "manual fields must survive");
}

#[test]
#[ignore = "Exact Liberation Mono Regular and an isolated font generation"]
fn cancel_close_reopen_and_switch_tab_back_retire_the_request() {
    let (mut u, a, _) = fixture();
    start(&mut u, a);
    button(&mut u, "Cancel suggestion");
    no_suggestion(&mut u);
    start(&mut u, a);
    let old = u.app.watchface_export.as_ref().unwrap().stamp.token;
    watchface_escape(&mut u);
    assert!(u.app.watchface_export.is_none());
    assert!(begin(&mut u.app));
    assert_ne!(old, u.app.watchface_export.as_ref().unwrap().stamp.token);
    no_suggestion(&mut u);
    start(&mut u, a);
    let active = u.app.session.active;
    u.app.session.execute("file.new", &serde_json::json!({})).unwrap();
    u.app.observe_presentation();
    u.app.session.active = active;
    u.app.observe_presentation();
    poll(&mut u.app);
    assert!(u.app.watchface_export.is_none());
    assert!(!u.app.ui.watchface_open);
}

#[test]
#[ignore = "Exact Liberation Mono Regular and an isolated font generation"]
fn focus_selection_mode_edits_and_undo_restore_cannot_revive_a_request() {
    let (mut u, a, b) = fixture();
    start(&mut u, a);
    let other = crate::windows::push(&mut u.app, Default::default(), Default::default());
    crate::windows::focus(&mut u.app, &u.ctx, other).unwrap();
    crate::windows::focus(&mut u.app, &u.ctx, 0).unwrap();
    no_suggestion(&mut u);
    start(&mut u, a);
    u.app.session.set_selection(vec![b]);
    u.app.session.set_selection(vec![a, b]);
    no_suggestion(&mut u);
    start(&mut u, a);
    setup(&mut u.app).assign_active(b).unwrap();
    setup(&mut u.app).assign_active(a).unwrap();
    no_suggestion(&mut u);
    start(&mut u, a);
    setup(&mut u.app).set_cell(SampleMode::Active, SampleRole::HourHigh, PixelCell { x: 100, y: 190, width: 22, height: 50 }).unwrap();
    no_suggestion(&mut u);
    setup(&mut u.app).assign_active(b).unwrap();
    start(&mut u, a);
    let original = u.app.session.ds().unwrap().doc.clone();
    u.app.session.execute("node.set", &serde_json::json!({"id":a,"props":{"name":"changed"}})).unwrap();
    assert!(u.app.session.undo().unwrap());
    assert!(u.app.session.redo().unwrap());
    assert!(u.app.session.undo().unwrap());
    assert!(Arc::ptr_eq(&original, &u.app.session.ds().unwrap().doc));
    no_suggestion(&mut u);
}

#[test]
#[ignore = "Clears the global font cache, run separately with exact Liberation Mono Regular"]
fn new_request_discards_old_preview_and_font_change_blocks_the_new_one() {
    let (mut u, a, _) = fixture();
    start(&mut u, a);
    wait_preview(&mut u);
    start(&mut u, a);
    assert!(labelled(&mut u).iter().any(|(label, _)| label == "Cancel suggestion"));
    wait_preview(&mut u);
    figcraft_text::clear_layout_cache();
    no_suggestion(&mut u);
    assert!(prepared(&u).is_none());
    start(&mut u, a);
    figcraft_text::clear_layout_cache();
    no_suggestion(&mut u);
}

#[test]
#[ignore = "Exact Liberation Mono Regular and an isolated font generation"]
fn typing_then_erasing_cancels_and_discard_never_populates_manual_fields() {
    let (mut u, a, _) = fixture();
    start(&mut u, a);
    let fields = pixel_fields(&mut u);
    click(&mut u, fields["ACTIVE Hour tens X"]);
    let field = u.ctx.memory(|m| m.focused()).expect("manual field focused");
    u.frame(vec![egui::Event::Text("8".into())]);
    no_suggestion(&mut u);
    assert!(labelled(&mut u).iter().any(|(label, _)| label.starts_with("Suggestions require empty fields.")));
    assert_eq!(u.ctx.memory(|m| m.focused()), Some(field), "keep focus after the manual edit cancels the request");
    u.frame(vec![egui::Event::Key { key: egui::Key::Backspace, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }]);
    no_suggestion(&mut u);
    assert!(!labelled(&mut u).iter().any(|(label, _)| label.starts_with("Suggestions require empty fields.")));
    button(&mut u, "Suggest cells");
    wait_preview(&mut u);
    button(&mut u, "Discard suggestion");
    no_suggestion(&mut u);
    assert!(prepared(&u).is_none());
    start(&mut u, a);
    u.frame(vec![egui::Event::WindowFocused(false), egui::Event::WindowFocused(true)]);
    no_suggestion(&mut u);
}

#[test]
#[ignore = "Exact Liberation Mono Regular and an isolated font generation"]
fn ready_result_does_not_replace_a_focused_manual_editor() {
    for (event, expected, idle) in [(egui::Event::Text("8".into()), "8", false), (egui::Event::Paste("9".into()), "9", true)] {
        let (mut u, a, _) = fixture();
        start(&mut u, a);
        // Hold a real, successful result until the empty manual editor owns focus.
        let release = setup(&mut u.app).hold_ready_suggestion_for_test();
        let fields = pixel_fields(&mut u);
        click(&mut u, fields["ACTIVE Hour tens X"]);
        let field = u.ctx.memory(|m| m.focused()).expect("manual field focused");
        release();
        if idle {
            u.frame(vec![]);
            assert!(setup(&mut u.app).suggesting());
            assert_eq!(u.ctx.memory(|m| m.focused()), Some(field), "waiting must preserve the editor");
        }
        u.frame(vec![event]);
        no_suggestion(&mut u);
        assert_eq!(setup(&mut u.app).first_manual_x_for_test(), expected);
        assert_eq!(u.ctx.memory(|m| m.focused()), Some(field));
        assert!(prepared(&u).is_none(), "do not apply or build");
        assert!(u.app.pending_dialog.is_none());
    }
}

#[test]
#[ignore = "Exact Liberation Mono Regular and an isolated font generation"]
fn waiting_result_becomes_applicable_after_untouched_manual_editor_loses_focus() {
    let (mut u, a, b) = fixture();
    start(&mut u, a);
    let source = u.app.session.ds().unwrap().doc.clone();
    let text = source.node(a).unwrap().children[0];
    let release = setup(&mut u.app).hold_ready_suggestion_for_test();
    let ds = u.app.session.ds().unwrap();
    let revision = ds.revision;
    let source_revision = ds.source_revision();
    u.app.session.execute("doc.list", &serde_json::json!({})).unwrap();
    let ds = u.app.session.ds().unwrap();
    assert!(ds.revision > revision);
    assert_eq!(ds.source_revision(), source_revision);
    assert!(Arc::ptr_eq(&source, &ds.doc));
    poll(&mut u.app);
    assert!(setup(&mut u.app).suggesting(), "read-only command must preserve a pending suggestion");
    let fields = pixel_fields(&mut u);
    click(&mut u, fields["ACTIVE Hour tens X"]);
    let field = u.ctx.memory(|m| m.focused()).expect("manual field focused");
    release();
    u.frame(vec![]);
    assert_eq!(u.ctx.memory(|m| m.focused()), Some(field));
    assert!(setup(&mut u.app).suggesting());
    assert!(setup(&mut u.app).first_manual_x_for_test().is_empty());
    assert!(prepared(&u).is_none());

    // Clicking the already-assigned ACTIVE pair leaves assignments unchanged.
    button(&mut u, &format!("Synthetic Dial ({}) · Time ({})", a.0, text.0));
    assert_ne!(u.ctx.memory(|m| m.focused()), Some(field), "the manual editor must lose focus");
    wait_preview(&mut u);
    assert!(setup(&mut u.app).first_manual_x_for_test().is_empty());
    assert!(prepared(&u).is_none(), "preview alone must not apply");
    assert!(u.app.pending_dialog.is_none());

    u.app.session.execute("doc.list", &serde_json::json!({})).unwrap();
    poll(&mut u.app);
    assert!(setup(&mut u.app).suggesting(), "read-only command must preserve the editable draft");
    button(&mut u, "Apply suggested cells");
    no_suggestion(&mut u);
    let p = prepared(&u).expect("explicitly accepted preview");
    assert_eq!((p.active.root.id, p.active.text.id, p.aod.root.id), (a, text, b));
    assert_eq!((p.active.slots.len(), p.aod.slots.len()), (5, 5));
    assert!(Arc::ptr_eq(&source, &u.app.session.ds().unwrap().doc));
    assert!(u.app.pending_dialog.is_none());
}

#[test]
fn manual_cell_input_keeps_its_name_through_tab_and_resets_on_mode_change() {
    use crate::component_swap_search_tests::{key, typed};
    use egui::{Key, accesskit::Role};
    for theme in ["light", "dark"] {
        let (mut s, a, b) = session();
        s.prefs.theme = theme.into();
        let source = s.ds().unwrap().doc.clone();
        let label = |name: &str, id: NodeId| format!("{name} ({}) · Time ({})", id.0, source.node(id).unwrap().children[0].0);
        let mut u = Ui::new(s);
        u.screen.y = 1200.;
        u.ctx.enable_accesskit();
        assert!(begin(&mut u.app));
        button(&mut u, &label("Day", a));
        let fields = pixel_fields(&mut u);
        click(&mut u, fields["ACTIVE Hour tens X"]);
        let assert_focus = |u: &mut Ui, name: &str, value: &str| {
            let update = u.frame_output(vec![]).platform_output.accesskit_update.unwrap();
            let (_, node) = update.nodes.iter().find(|(id, _)| *id == update.focus).expect("focused cell");
            assert_eq!(node.role(), Role::TextInput);
            assert_eq!(node.label(), Some(name));
            assert_eq!(node.value().unwrap_or_default(), value);
        };
        typed(&mut u, "17");
        assert_focus(&mut u, "ACTIVE Hour tens X", "17");
        key(&mut u, Key::Tab);
        assert_focus(&mut u, "ACTIVE Hour tens Y", "");
        typed(&mut u, "42");
        assert_focus(&mut u, "ACTIVE Hour tens Y", "42");
        button(&mut u, &label("Day", a));
        assert_eq!(setup(&mut u.app).first_manual_x_for_test(), "17");
        button(&mut u, &label("Night", b));
        assert!(setup(&mut u.app).first_manual_x_for_test().is_empty());
        assert!(Arc::ptr_eq(&source, &u.app.session.ds().unwrap().doc));
        assert!(u.app.pending_dialog.is_none());
    }
}

#[test]
fn running_export_announces_what_the_progress_indicator_is_doing() {
    let (s, a, _) = session();
    let mut u = Ui::new(s);
    u.ctx.enable_accesskit();
    assert!(begin(&mut u.app));
    let prepared = Arc::new(prepared_pair(&mut u.app, a));
    let (_sender, result) = mpsc::channel();
    u.app.watchface_export.as_mut().unwrap().phase = Phase::Running { prepared, roots: None, result };
    let message = tr("Rendering both modes for all 1440 clock minutes. This may take several minutes.");
    let _ = labelled(&mut u);
    let update = u.frame_output(vec![]).platform_output.accesskit_update.unwrap();
    assert!(
        update
            .nodes
            .iter()
            .any(|(_, node)| { node.role() == egui::accesskit::Role::ProgressIndicator && node.is_busy() && node.label() == Some(message) })
    );
}

/// The status message is beside the indicator, so resting the pointer on the indicator opens no
/// tooltip that repeats it.
#[test]
fn resting_on_the_export_progress_indicator_repeats_no_message() {
    let (s, a, _) = session();
    let mut u = Ui::new(s);
    u.ctx.enable_accesskit();
    assert!(begin(&mut u.app));
    let prepared = Arc::new(prepared_pair(&mut u.app, a));
    let (_sender, result) = mpsc::channel();
    u.app.watchface_export.as_mut().unwrap().phase = Phase::Running { prepared, roots: None, result };
    let message = tr("Rendering both modes for all 1440 clock minutes. This may take several minutes.");
    let _ = labelled(&mut u);
    let update = u.frame_output(vec![]).platform_output.accesskit_update.unwrap();
    let bounds = update
        .nodes
        .iter()
        .find(|(_, node)| node.role() == egui::accesskit::Role::ProgressIndicator)
        .and_then(|(_, node)| node.bounds())
        .expect("a progress indicator with bounds");
    let shown = |u: &mut Ui| labelled(u).iter().filter(|(text, _)| text == message).count();
    let before = shown(&mut u);
    u.frame(vec![egui::Event::PointerMoved(egui::pos2(((bounds.x0 + bounds.x1) / 2.) as f32, ((bounds.y0 + bounds.y1) / 2.) as f32))]);
    for _ in 0..150 {
        u.frame(vec![]);
    }
    assert_eq!(shown(&mut u), before, "resting on the indicator must not show its message a second time");
}

/// While cells are being suggested the row says so beside a named, busy indicator, and its Cancel
/// button retires the request.
#[test]
fn waiting_suggestion_names_its_progress_indicator_and_cancel_retires_it() {
    let (s, a, _) = session();
    let mut u = Ui::new(s);
    u.screen.y = 1200.;
    u.ctx.enable_accesskit();
    assert!(begin(&mut u.app));
    setup(&mut u.app).assign_active(a).unwrap();
    let state = u.app.watchface_export.as_mut().unwrap();
    let scope = state.stamp.scope(&u.app.windows).unwrap();
    let Phase::Setup(form) = &mut state.phase else { panic!() };
    let _waiting = form.wait_for_suggestion_for_test(u.app.session.ds().unwrap(), scope);
    let message = tr("Checking all 1,440 minutes in both modes…");
    let _ = labelled(&mut u);
    let update = u.frame_output(vec![]).platform_output.accesskit_update.unwrap();
    assert!(
        update
            .nodes
            .iter()
            .any(|(_, node)| { node.role() == egui::accesskit::Role::ProgressIndicator && node.is_busy() && node.label() == Some(message) }),
        "the waiting row must expose a busy progress indicator named by its message"
    );
    assert!(setup(&mut u.app).suggesting(), "drawing the row must not end the request");
    button(&mut u, "Cancel suggestion");
    no_suggestion(&mut u);
    assert!(!labelled(&mut u).iter().any(|(label, _)| label == message), "the waiting row must go with the request");
}
