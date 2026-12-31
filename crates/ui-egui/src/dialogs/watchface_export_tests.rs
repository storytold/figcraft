use super::*;
use figcraft_doc::{Document, NodeId, NodeKind, TextData};
use figcraft_engine::{
    DocState, Session,
    cmd::file::watchface_resources::{PixelCell, SampleMode, SampleRole},
};
use std::path::PathBuf;
struct Pick(Option<PathBuf>);
impl crate::Services for Pick {
    fn pick_save(&mut self, _: &str, name: &str, exts: &[&str]) -> crate::DialogFuture {
        assert_eq!(name, "watchface-resources.zip");
        assert_eq!(exts, &["zip"]);
        Box::pin(std::future::ready(self.0.clone()))
    }
}
fn session() -> (Session, NodeId, NodeId) {
    let mut d = Document::new("synthetic pair");
    let page = d.pages[0];
    let a = d.create(page, NodeKind::Frame, "Day", 0., 0., 466., 466.).unwrap();
    let b = d.create(page, NodeKind::Frame, "Night", 500., 0., 466., 466.).unwrap();
    for root in [a, b] {
        d.create(root, NodeKind::Text(TextData::new("10:08").into()), "Time", 172., 206., 120., 54.).unwrap();
    }
    let mut ds = DocState::new(d, None);
    ds.selection = vec![a, b];
    let mut s = Session::new();
    s.docs[s.active] = ds;
    (s, a, b)
}
fn ready(app: &mut FigApp, a: NodeId) -> Vec<u8> {
    let ds = app.session.ds().unwrap();
    let mut setup = WatchfaceSetup::capture(ds).unwrap();
    setup.assign_active(a).unwrap();
    for mode in [SampleMode::Active, SampleMode::Aod] {
        for (i, role) in
            [SampleRole::HourHigh, SampleRole::HourLow, SampleRole::Colon, SampleRole::MinuteHigh, SampleRole::MinuteLow].into_iter().enumerate()
        {
            setup.set_cell(mode, role, PixelCell { x: 172 + i as u32 * 24, y: 195, width: 24, height: 76 }).unwrap();
        }
    }
    let prepared = Arc::new(setup.prepare(ds).unwrap());
    let origin = app.windows.current;
    let (uid, presentation) = app.windows.presentation(&app.session, origin);
    let stamp = ExportStamp { token: 1, origin, uid, presentation, selection_revision: app.windows.selection_revision(&app.session, origin) };
    let bytes = figcraft_format::zip_files([("manifest.json", b"synthetic test only".as_slice())]).unwrap();
    app.watchface_export = Some(WatchfaceExportState {
        stamp,
        phase: Phase::Ready { prepared, roots: None, archive: WatchfaceKitArchive { bytes: bytes.clone(), source_sha256: "test-only".into() } },
    });
    app.ui.watchface_open = true;
    bytes
}
struct Temp(PathBuf);
impl Temp {
    fn new(tag: &str) -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        for _ in 0..16 {
            let p = std::env::temp_dir().join(format!(
                "figcraft-watchface-ui-{tag}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
            match std::fs::create_dir(&p) {
                Ok(()) => return Self(p),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("private test directory: {e}"),
            }
        }
        panic!("no unused private test directory")
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
#[test]
fn native_export_dialog_has_real_watchface_row_and_click_opens_setup() {
    let (s, _, _) = session();
    let mut u = crate::layers_drag_tests::Ui::new(s);
    u.app.ui.export_preview = true;
    let labels = crate::export_preview_tests::labelled(&mut u);
    let row = labels.iter().find(|(s, _)| s == "Watchface resource ZIP (HWHD09)").expect("watchface export row").1;
    crate::export_preview_tests::click(&mut u, row);
    assert!(u.app.ui.watchface_open);
    assert!(matches!(u.app.watchface_export.as_ref().map(|s| &s.phase), Some(Phase::Setup(_))));
    assert!(!u.app.ui.export_preview);
}
#[test]
fn direct_person_launch_allowed_synthetic_not_allowed_and_no_duplicate() {
    let (s, _, _) = session();
    let mut app = FigApp::new(s, Box::new(Pick(None)));
    assert!(!figcraft_engine::file_access::from_automation(|| begin(&mut app)));
    assert!(app.watchface_export.is_none());
    assert!(begin(&mut app));
    assert!(app.ui.watchface_open);
    assert!(!begin(&mut app));
}
#[test]
fn ready_save_uses_native_picker_and_exact_bytes_without_editing_source() {
    let f = Temp::new("save");
    let path = f.0.join("kit.zip");
    let (s, a, _) = session();
    let mut app = FigApp::new(s, Box::new(Pick(Some(path.clone()))));
    let source = app.session.ds().unwrap().doc.clone();
    let bytes = ready(&mut app, a);
    assert!(queue_save(&mut app));
    assert!(app.pending_dialog.is_some());
    app.poll_dialog(&egui::Context::default());
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    assert!(Arc::ptr_eq(&source, &app.session.ds().unwrap().doc));
}
#[test]
fn cancellation_and_edit_during_picker_are_no_write() {
    let f = Temp::new("cancel-edit");
    let path = f.0.join("kit.zip");
    let (s, a, _) = session();
    let mut app = FigApp::new(s, Box::new(Pick(None)));
    ready(&mut app, a);
    assert!(queue_save(&mut app));
    app.poll_dialog(&egui::Context::default());
    poll(&mut app);
    assert!(matches!(app.watchface_export.as_ref().map(|s| &s.phase), Some(Phase::Ready { .. })));
    assert!(!path.exists());
    let (s, a, _) = session();
    let mut app = FigApp::new(s, Box::new(Pick(Some(path.clone()))));
    ready(&mut app, a);
    assert!(queue_save(&mut app));
    app.session.execute("node.set", &serde_json::json!({"id":a,"props":{"name":"edited"}})).unwrap();
    assert!(app.session.undo().unwrap());
    app.poll_dialog(&egui::Context::default());
    assert!(!path.exists());
}
#[test]
fn switch_front_while_picker_open_refuses_forced_pin_and_occupied_file_stays() {
    let f = Temp::new("switch-existing");
    let path = f.0.join("kit.zip");
    let (s, a, _) = session();
    let mut app = FigApp::new(s, Box::new(Pick(Some(path.clone()))));
    app.session.execute("file.new", &serde_json::json!({})).unwrap();
    app.session.active = 0;
    app.observe_presentation();
    ready(&mut app, a);
    assert!(queue_save(&mut app));
    app.session.active = 1;
    app.observe_presentation();
    app.poll_dialog(&egui::Context::default());
    assert!(!path.exists());
    assert_eq!(app.session.active, 1);
    let (s, a, _) = session();
    let mut app = FigApp::new(s, Box::new(Pick(Some(path.clone()))));
    std::fs::write(&path, b"unrelated").unwrap();
    ready(&mut app, a);
    assert!(queue_save(&mut app));
    app.poll_dialog(&egui::Context::default());
    assert_eq!(std::fs::read(&path).unwrap(), b"unrelated");
}

fn prepared_pair(app: &mut FigApp, a: NodeId) -> PreparedWatchface {
    let ds = app.session.ds().unwrap();
    let Some(Phase::Setup(setup)) = app.watchface_export.as_mut().map(|s| &mut s.phase) else {
        panic!("actual setup expected");
    };
    setup.assign_active(a).unwrap();
    for mode in [SampleMode::Active, SampleMode::Aod] {
        for (i, role) in
            [SampleRole::HourHigh, SampleRole::HourLow, SampleRole::Colon, SampleRole::MinuteHigh, SampleRole::MinuteLow].into_iter().enumerate()
        {
            setup.set_cell(mode, role, PixelCell { x: 172 + i as u32 * 24, y: 195, width: 24, height: 76 }).unwrap();
        }
    }
    setup.prepare(ds).unwrap()
}
#[test]
fn stale_prepared_state_is_refused_before_worker_launch() {
    let (s, a, _) = session();
    let mut app = FigApp::new(s, Box::new(Pick(None)));
    assert!(begin(&mut app));
    let prepared = prepared_pair(&mut app, a);
    app.session.execute("node.set", &serde_json::json!({"id":a,"props":{"name":"edited"}})).unwrap();
    assert!(app.session.undo().unwrap());
    start_worker(&mut app, &egui::Context::default(), prepared);
    assert!(!app.watchface_export.as_ref().is_some_and(|s| matches!(s.phase, Phase::Running { .. })));
}
#[test]
fn abandoned_worker_cannot_publish_or_start_duplicate_and_late_result_is_discarded() {
    let (s, a, _) = session();
    let mut app = FigApp::new(s, Box::new(Pick(None)));
    assert!(begin(&mut app));
    let prepared = Arc::new(prepared_pair(&mut app, a));
    let (tx, result) = mpsc::channel();
    app.watchface_export.as_mut().unwrap().phase = Phase::Running { prepared, roots: None, result };
    app.ui.watchface_open = false;
    poll(&mut app);
    assert!(matches!(app.watchface_export.as_ref().map(|s| &s.phase), Some(Phase::Abandoned { .. })));
    assert!(!begin(&mut app));
    assert!(!queue_save(&mut app));
    tx.send(Ok(WatchfaceKitArchive { bytes: vec![], source_sha256: "late".into() })).unwrap();
    poll(&mut app);
    assert!(app.watchface_export.is_none());
    assert!(app.pending_dialog.is_none());
    assert!(begin(&mut app));
}
fn real_pair_session() -> (Session, NodeId, NodeId) {
    use figcraft_doc::color::{Color, Paint};
    use figcraft_doc::{AutoLayout, ChildLayout, CrossAlign, MainAlign, Sizing, TextAutoResize, Variables};
    use serde_json::json;
    let mut d = Document::new("public synthetic digital pair");
    let original = d.clone();
    let page = d.pages[0];
    d.variables=serde_json::from_value::<Variables>(json!({
        "collections":[
            {"id":"extent","name":"Extent","modes":[{"id":"one","name":"One"}]},
            {"id":"palette","name":"Palette","modes":[{"id":"day","name":"Day"},{"id":"night","name":"Night"}]}
        ],
        "variables":[
            {"id":"extent","name":"Extent","collection":"extent","resolvedType":"number","values":{"one":{"type":"number","value":466.0}}},
            {"id":"radius","name":"Radius","collection":"extent","resolvedType":"number","values":{"one":{"type":"number","value":233.0}}},
            {"id":"bg","name":"BG","collection":"palette","resolvedType":"color","values":{"day":{"type":"color","value":"#17233F"},"night":{"type":"color","value":"#08090B"}}},
            {"id":"fg","name":"FG","collection":"palette","resolvedType":"color","values":{"day":{"type":"color","value":"#C8A170"},"night":{"type":"color","value":"#5E665D"}}}
        ]
    })).unwrap();
    let mut make = |x, theme: &str, bg: &str, fg: &str| {
        let root = d.create(page, NodeKind::Frame, "Synthetic Dial", x, 25., 466., 466.).unwrap();
        let mut t = TextData::new("08:15");
        t.style.font_family = "Liberation Mono".into();
        t.style.font_style = "Regular".into();
        t.style.font_size = 40.;
        t.auto_resize = TextAutoResize::WidthAndHeight;
        let clock = d.create(root, NodeKind::Text(t.into()), "Time", 172., 206., 122., 54.).unwrap();
        let n = d.node_mut(root).unwrap();
        n.clip = true;
        n.layout =
            Some(AutoLayout { gap: 0., padding: [0.; 4], main_align: MainAlign::Center, cross_align: CrossAlign::Center, ..Default::default() });
        n.corners.radii = [233.; 4];
        n.fills = vec![Paint::solid(Color::from_hex(bg).unwrap())];
        n.var_modes.insert("palette".into(), theme.into());
        n.bound = [("width", "extent"), ("height", "extent"), ("cornerRadius", "radius"), ("fill", "bg")]
            .into_iter()
            .map(|(a, b)| (a.into(), b.into()))
            .collect();
        let n = d.node_mut(clock).unwrap();
        n.child_layout = ChildLayout { sizing_h: Sizing::Hug, sizing_v: Sizing::Hug, ..Default::default() };
        n.fills = vec![Paint::solid(Color::from_hex(fg).unwrap())];
        n.bound.insert("fill".into(), "fg".into());
        root
    };
    let a = make(15., "day", "17233F", "C8A170");
    let b = make(500., "night", "08090B", "5E665D");
    figcraft_engine::normalize(&mut d, &original);
    let mut ds = DocState::new(d, None);
    ds.selection = vec![a, b];
    let mut s = Session::new();
    s.docs[s.active] = ds;
    (s, a, b)
}

fn assert_watchface_resource(mode: &str, name: &str, item: &serde_json::Value) {
    let kind = item["role"].as_str().unwrap();
    if kind == "background" {
        assert_eq!(name, format!("{mode}/background.png"));
        assert!(item["value"].is_null());
        assert_eq!(item["samples"], 1440);
        assert_eq!(item["x"], 0);
        assert_eq!(item["y"], 0);
        assert_eq!(item["width"], 466);
        assert_eq!(item["height"], 466);
        assert_eq!(item["opaque_cell"], false);
    } else {
        let slot = ["hour_high", "hour_low", "colon", "minute_high", "minute_low"].iter().position(|&k| k == kind).unwrap();
        let value = item["value"].as_u64().unwrap();
        assert!(value < [3, 10, 1, 6, 10][slot]);
        let count = match slot {
            0 => {
                if value < 2 {
                    600
                } else {
                    240
                }
            }
            1 => {
                if value < 4 {
                    180
                } else {
                    120
                }
            }
            2 => 1440,
            3 => 240,
            _ => 144,
        };
        assert_eq!(item["samples"], count);
        assert_eq!(name, format!("{mode}/{kind}/{value:02}.png"));
        assert_eq!(item["x"], 172 + slot as u64 * 24);
        assert_eq!(item["y"], 195);
        assert_eq!(item["width"], 24);
        assert_eq!(item["height"], 76);
        assert_eq!(item["opaque_cell"], true);
    }
}

#[test]
#[ignore = "Exact installed Liberation Mono; actual native 2880-minute background worker to picker ZIP"]
fn native_ui_worker_rendered_2880_minutes_then_writes_verified_archive() {
    use std::io::Read;
    use std::time::{Duration, Instant};
    figcraft_text::scan_system_fonts();
    let f = Temp::new("native-worker");
    let path = f.0.join("native.zip");
    let (s, a, _) = real_pair_session();
    let mut app = FigApp::new(s, Box::new(Pick(Some(path.clone()))));
    let source = app.session.ds().unwrap().doc.clone();
    let before = serde_json::to_vec(source.as_ref()).unwrap();
    assert!(begin(&mut app));
    let prepared = prepared_pair(&mut app, a);
    let ctx = egui::Context::default();
    let start = Instant::now();
    start_worker(&mut app, &ctx, prepared);
    assert!(matches!(app.watchface_export.as_ref().map(|s| &s.phase), Some(Phase::Running { .. })));
    loop {
        poll(&mut app);
        match app.watchface_export.as_ref().map(|s| &s.phase) {
            Some(Phase::Ready { .. }) => break,
            Some(Phase::Failed(e)) => panic!("native worker rejected: {e}"),
            Some(Phase::Running { .. }) => {}
            _ => panic!("native worker state disappeared"),
        }
        assert!(start.elapsed() < Duration::from_secs(420), "native worker timed out");
        std::thread::sleep(Duration::from_millis(100));
    }
    let Some(Phase::Ready { archive, .. }) = app.watchface_export.as_ref().map(|s| &s.phase) else {
        panic!("expected ready");
    };
    let bytes = archive.bytes.clone();
    let source_hash = archive.source_sha256.clone();
    assert!(queue_save(&mut app));
    app.poll_dialog(&ctx);
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    assert!(Arc::ptr_eq(&source, &app.session.ds().unwrap().doc));
    assert_eq!(serde_json::to_vec(source.as_ref()).unwrap(), before);
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    assert_eq!(zip.len(), 63);
    let mut meta = String::new();
    zip.by_name("manifest.json").unwrap().read_to_string(&mut meta).unwrap();
    let m: serde_json::Value = serde_json::from_str(&meta).unwrap();
    assert_eq!(m["stage"], "A_NATIVE_REFERENCE");
    assert_eq!(m["vendor_hwt"], false);
    assert_eq!(m["source_document_sha256"], source_hash);
    let mut expected = std::collections::BTreeSet::new();
    expected.insert("manifest.json".to_string());
    for (mode, role) in [("active", &m["modes"][0]), ("aod", &m["modes"][1])] {
        assert_eq!(role["mode"], mode);
        assert_eq!(role["observed_minutes"], 1440);
        assert_eq!(role["exhaustive_hhmm"], true);
        let items = role["resources"].as_array().unwrap();
        assert_eq!(items.len(), 31);
        for item in items {
            let name = item["path"].as_str().unwrap();
            assert!(expected.insert(name.to_string()));
            assert_watchface_resource(mode, name, item);
            let mut data = Vec::new();
            zip.by_name(name).unwrap().read_to_end(&mut data).unwrap();
            assert_eq!(item["bytes"], data.len());
            let img = image::load_from_memory_with_format(&data, image::ImageFormat::Png).unwrap();
            assert_eq!(item["width"], img.width());
            assert_eq!(item["height"], img.height());
        }
    }
    let actual = (0..zip.len()).map(|i| zip.by_index(i).unwrap().name().unwrap().into_owned()).collect::<std::collections::BTreeSet<_>>();
    assert_eq!(actual, expected);
    eprintln!("native UI background worker + actual ZIP save completed {} bytes in {:?}", std::fs::metadata(&path).unwrap().len(), start.elapsed());
}

#[test]
fn stale_other_pane_modal_flag_clears_while_real_owner_stays_open() {
    let (s, _, _) = session();
    let mut app = FigApp::new(s, Box::new(Pick(None)));
    let (mut other, _, _) = session();
    let ds = other.docs.remove(other.active);
    let uid = ds.uid;
    app.session.docs.push(ds);
    let window = crate::windows::push(&mut app, crate::UiState::default(), crate::restore::Geometry::default());
    crate::windows::take_tabs(&mut app, window, &[uid], Some(uid));
    assert_eq!(crate::windows::as_window(&mut app, window, begin), Some(true));
    app.ui.watchface_open = true; // stale flag in the previous pane, not the new global owner
    show(&mut app, &egui::Context::default());
    assert!(!app.ui.watchface_open);
    assert!(app.watchface_export.as_ref().is_some_and(|s| s.stamp.origin == window));
}

#[test]
fn stale_configuration_is_refused_before_launch() {
    let (s, a, _) = session();
    let mut app = FigApp::new(s, Box::new(Pick(None)));
    assert!(begin(&mut app));
    let prepared = prepared_pair(&mut app, a);
    let Some(Phase::Setup(setup)) = app.watchface_export.as_mut().map(|s| &mut s.phase) else { panic!() };
    setup.set_cell(SampleMode::Active, SampleRole::HourHigh, PixelCell { x: 172, y: 195, width: 23, height: 76 }).unwrap();
    start_worker(&mut app, &egui::Context::default(), prepared);
    assert!(matches!(app.watchface_export.as_ref().map(|s| &s.phase), Some(Phase::Setup(_))));
}

#[test]
fn actual_accesskit_has_40_distinct_named_watchface_pixel_fields() {
    let (s, a, _) = session();
    let mut u = crate::layers_drag_tests::Ui::new(s);
    assert!(begin(&mut u.app));
    let Some(Phase::Setup(setup)) = u.app.watchface_export.as_mut().map(|s| &mut s.phase) else { panic!() };
    setup.assign_active(a).unwrap();
    u.ctx.enable_accesskit();
    let mut names = std::collections::BTreeSet::new();
    let mut widths = std::collections::BTreeMap::new();
    for _ in 0..4 {
        let out = u.frame_output(vec![]);
        if let Some(update) = out.platform_output.accesskit_update {
            for (_, node) in update.nodes {
                if let Some(name) = node.label() {
                    names.insert(name.to_owned());
                    if let Some(bounds) = node.bounds() {
                        widths.insert(name.to_owned(), bounds.x1 - bounds.x0);
                    }
                }
            }
        }
    }
    assert!(u.app.ui.watchface_open, "setup dialog stayed open");
    for mode in ["ACTIVE", "AOD"] {
        for role in ["Hour tens", "Hour ones", "Colon", "Minute tens", "Minute ones"] {
            for field in ["X", "Y", "Width", "Height"] {
                let name = format!("{mode} {role} {field}");
                assert!(names.contains(&name), "missing accessible name {name}; observed labels {names:?}");
                let width = widths.get(&name).expect("named pixel field has bounds");
                assert!(*width >= 53.0, "pixel field {name} too narrow: {width} points");
            }
        }
    }
}
#[test]
fn clicking_watchface_export_while_abandoned_work_drains_keeps_dialog_open() {
    let (s, a, _) = session();
    let mut u = crate::layers_drag_tests::Ui::new(s);
    assert!(begin(&mut u.app));
    let prepared = Arc::new(prepared_pair(&mut u.app, a));
    let (_tx, result) = mpsc::channel();
    u.app.watchface_export.as_mut().unwrap().phase = Phase::Running { prepared, roots: None, result };
    u.app.ui.watchface_open = false;
    poll(&mut u.app);
    u.app.ui.export_preview = true;
    let labels = crate::export_preview_tests::labelled(&mut u);
    let row = labels.iter().find(|(s, _)| s == "Watchface resource ZIP (HWHD09)").expect("watchface export row").1;
    crate::export_preview_tests::click(&mut u, row);
    assert!(u.app.ui.export_preview);
    assert!(matches!(u.app.watchface_export.as_ref().map(|s| &s.phase), Some(Phase::Abandoned { .. })));
}
#[test]
fn permission_change_during_picker_never_writes() {
    let f = Temp::new("scope");
    let path = f.0.join("kit.zip");
    let roots = Arc::new(Roots::new(&[], &[f.0.to_string_lossy().into_owned()]).unwrap());
    let (s, a, _) = session();
    let mut app = FigApp::new(s, Box::new(Pick(Some(path.clone()))));
    ready(&mut app, a);
    assert!(queue_save(&mut app));
    file_access::confined(Some(&roots), || file_access::by_person(|| app.poll_dialog(&egui::Context::default())));
    assert!(!path.exists());
}

fn ready_dirty_watchface_for_escape() -> (crate::layers_drag_tests::Ui, Vec<u8>, u64) {
    let (mut s, a, b) = session();
    s.execute("pref.keepUnsaved", &serde_json::json!({"on":false})).unwrap();
    s.execute("node.set", &serde_json::json!({"id":a,"props":{"name":"Day edited"}})).unwrap();
    assert!(s.ds().unwrap().is_dirty());
    assert_eq!(s.ds().unwrap().selection, vec![a, b]);
    let mut u = crate::layers_drag_tests::Ui::new(s);
    let bytes = ready(&mut u.app, a);
    let uid = u.app.session.ds().unwrap().uid;
    u.frame(vec![]);
    assert_ready_watchface_after_escape(&u, &bytes, uid);
    (u, bytes, uid)
}

fn assert_ready_watchface_after_escape(u: &crate::layers_drag_tests::Ui, bytes: &[u8], uid: u64) {
    assert!(u.app.ui.watchface_open, "the ready export stays open");
    let Some(Phase::Ready { archive, .. }) = u.app.watchface_export.as_ref().map(|s| &s.phase) else {
        panic!("the ready export was lost");
    };
    assert_eq!(archive.bytes.as_slice(), bytes, "exact ZIP bytes are retained");
    assert_eq!(u.app.session.ds().unwrap().uid, uid);
    assert!(u.app.session.ds().unwrap().is_dirty());
    assert!(!u.app.ui.quit);
}

fn watchface_escape(u: &mut crate::layers_drag_tests::Ui) {
    u.frame(vec![egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }]);
}

#[test]
fn escape_window_close_confirmation_preserves_ready_watchface() {
    let (mut u, bytes, uid) = ready_dirty_watchface_for_escape();
    crate::windows::request_close(&mut u.app, &u.ctx);
    assert!(u.app.ui.confirm_close, "dirty window close asks");
    u.frame(vec![]);
    assert!(u.app.ui.confirm_close);
    assert_ready_watchface_after_escape(&u, &bytes, uid);
    watchface_escape(&mut u);
    assert!(!u.app.ui.confirm_close, "Escape cancels foreground window close");
    assert_ready_watchface_after_escape(&u, &bytes, uid);
}

#[test]
fn escape_tab_close_confirmation_preserves_ready_watchface() {
    let (mut u, bytes, uid) = ready_dirty_watchface_for_escape();
    let active = u.app.session.active;
    crate::windows::ask_close_tab(&mut u.app, active);
    assert_eq!(u.app.ui.close_tab, Some(crate::windows::TabClose::Ask(uid)), "dirty tab close asks");
    u.frame(vec![]);
    assert_eq!(u.app.ui.close_tab, Some(crate::windows::TabClose::Ask(uid)));
    assert_ready_watchface_after_escape(&u, &bytes, uid);
    watchface_escape(&mut u);
    assert_eq!(u.app.ui.close_tab, None, "Escape cancels foreground tab close");
    assert_ready_watchface_after_escape(&u, &bytes, uid);
}

#[test]
fn running_and_ready_survive_readonly_and_checkpoint_then_save_exact_bytes() {
    let f = Temp::new("readonly-autosave");
    let path = f.0.join("kit.zip");
    let (s, a, _) = session();
    let mut app = FigApp::new(s, Box::new(Pick(Some(path.clone()))));
    app.session.execute("node.set", &serde_json::json!({"id":a,"props":{"name":"Edited before capture"}})).unwrap();
    assert!(begin(&mut app));
    let prepared = Arc::new(prepared_pair(&mut app, a));
    let bytes = figcraft_format::zip_files([("manifest.json", b"synthetic test only".as_slice())]).unwrap();
    let (tx, result) = mpsc::channel();
    app.watchface_export.as_mut().unwrap().phase = Phase::Running { prepared, roots: None, result };
    app.session.execute("doc.list", &serde_json::json!({})).unwrap();
    assert_eq!(app.session.execute("version.autosave", &serde_json::json!({})).unwrap()["saved"], true);
    poll(&mut app);
    assert!(matches!(app.watchface_export.as_ref().map(|s| &s.phase), Some(Phase::Running { .. })));
    tx.send(Ok(WatchfaceKitArchive { bytes: bytes.clone(), source_sha256: "test-only".into() })).unwrap();
    poll(&mut app);
    assert!(matches!(app.watchface_export.as_ref().map(|s| &s.phase), Some(Phase::Ready { .. })));
    assert_eq!(app.session.execute("version.autosave", &serde_json::json!({})).unwrap()["saved"], false);
    poll(&mut app);
    assert!(queue_save(&mut app));
    app.session.execute("doc.list", &serde_json::json!({})).unwrap();
    app.poll_dialog(&egui::Context::default());
    assert_eq!(std::fs::read(path).unwrap(), bytes);
}

fn other_window_with_two_tabs(app: &mut FigApp) -> (u64, usize) {
    let origin = app.session.ds().unwrap().uid;
    for _ in 0..2 {
        app.session.execute("file.new", &serde_json::json!({})).unwrap();
    }
    let uids: Vec<u64> = app.session.docs.iter().filter(|d| d.uid != origin).map(|d| d.uid).collect();
    let second = app.session.docs.iter().position(|d| d.uid == uids[1]).unwrap();
    let window = crate::windows::push(app, crate::UiState::default(), crate::restore::Geometry::default());
    crate::windows::take_tabs(app, window, &uids, Some(uids[0]));
    app.session.active = app.session.docs.iter().position(|d| d.uid == origin).unwrap();
    app.observe_presentation();
    (window, second)
}

#[test]
fn ready_export_keeps_origin_while_other_window_really_switches_tabs() {
    let f = Temp::new("unrelated-window-navigation");
    let path = f.0.join("kit.zip");
    let (s, a, _) = session();
    let mut app = FigApp::new(s, Box::new(Pick(Some(path.clone()))));
    let (window, second) = other_window_with_two_tabs(&mut app);
    let bytes = ready(&mut app, a);
    let global = app.session.document_selection_revision();
    crate::windows::as_window(&mut app, window, |other| {
        other.run("doc.switch", serde_json::json!({"index": second})).unwrap();
        assert_eq!(other.session.active, second);
        poll(other);
    })
    .unwrap();
    assert_ne!(app.session.document_selection_revision(), global);
    poll(&mut app);
    assert!(queue_save(&mut app), "unrelated window must not discard origin ZIP");
    app.poll_dialog(&egui::Context::default());
    assert_eq!(std::fs::read(path).unwrap(), bytes);
}

#[test]
fn returning_to_origin_between_observations_still_refuses_old_picker() {
    let f = Temp::new("same-window-return");
    let path = f.0.join("kit.zip");
    let (s, a, _) = session();
    let mut app = FigApp::new(s, Box::new(Pick(Some(path.clone()))));
    app.session.execute("file.new", &serde_json::json!({})).unwrap();
    app.session.active = 0;
    app.observe_presentation();
    ready(&mut app, a);
    assert!(queue_save(&mut app));
    app.session.execute("doc.switch", &serde_json::json!({"index":1})).unwrap();
    app.session.execute("doc.switch", &serde_json::json!({"index":0})).unwrap();
    assert_eq!(app.session.active, 0);
    app.poll_dialog(&egui::Context::default());
    assert!(!path.exists());
}

#[test]
fn picker_keeps_origin_bytes_after_unrelated_window_navigation() {
    let f = Temp::new("picker-unrelated-window");
    let path = f.0.join("kit.zip");
    let (s, a, _) = session();
    let mut app = FigApp::new(s, Box::new(Pick(Some(path.clone()))));
    let (window, second) = other_window_with_two_tabs(&mut app);
    let bytes = ready(&mut app, a);
    assert!(queue_save(&mut app));
    crate::windows::as_window(&mut app, window, |other| {
        other.run("doc.switch", serde_json::json!({"index": second})).unwrap();
        assert_eq!(other.session.active, second);
        poll(other);
    })
    .unwrap();
    assert!(app.pending_dialog.is_some());
    app.poll_dialog(&egui::Context::default());
    assert_eq!(std::fs::read(path).unwrap(), bytes);
}

#[test]
fn inactive_origin_explicitly_switched_away_and_back_invalidates_export() {
    let (mut s, a, _) = session();
    let origin = s.ds().unwrap().uid;
    for _ in 0..2 {
        s.execute("file.new", &serde_json::json!({})).unwrap();
    }
    let other_tab = s.docs.iter().find(|d| d.uid != origin).unwrap().uid;
    let mut app = FigApp::new(s, Box::new(Pick(None)));
    let window = crate::windows::push(&mut app, crate::UiState::default(), crate::restore::Geometry::default());
    crate::windows::take_tabs(&mut app, window, &[origin, other_tab], Some(origin));
    crate::windows::as_window(&mut app, window, |other| {
        ready(other, a);
    })
    .unwrap();
    let ctx = egui::Context::default();
    crate::windows::focus_doc(&mut app, &ctx, other_tab);
    crate::windows::focus_doc(&mut app, &ctx, origin);
    // The owner did not draw between the two explicit focus operations.
    assert!(app.watchface_export.as_ref().is_some_and(|state| !state.stamp.live(&app)));
    poll(&mut app);
    assert!(app.watchface_export.is_none());
}

#[test]
fn suggest_cells_requires_explicit_assignment_and_has_an_accessible_action() {
    let (s, a, _) = session();
    let mut u = crate::layers_drag_tests::Ui::new(s);
    assert!(begin(&mut u.app));
    u.ctx.enable_accesskit();
    let has_action = |u: &mut crate::layers_drag_tests::Ui| {
        (0..4).any(|_| {
            u.frame_output(vec![]).platform_output.accesskit_update.is_some_and(|update| {
                update.nodes.into_iter().any(|(_, n)| n.role() == egui::accesskit::Role::Button && n.label() == Some("Suggest cells"))
            })
        })
    };
    assert!(!has_action(&mut u));
    let Some(Phase::Setup(setup)) = u.app.watchface_export.as_mut().map(|s| &mut s.phase) else { panic!() };
    setup.assign_active(a).unwrap();
    assert!(has_action(&mut u), "missing Suggest cells button after explicit assignment");
}

#[test]
fn failed_watchface_export_error_is_announced_and_selectable() {
    use egui::accesskit::{Live, Role};
    use egui::{Event, OutputCommand, PointerButton};

    let (s, _, _) = session();
    let mut u = crate::layers_drag_tests::Ui::new(s);
    u.ctx.enable_accesskit();
    let origin = u.app.windows.current;
    let (uid, presentation) = u.app.windows.presentation(&u.app.session, origin);
    let stamp = ExportStamp { token: 1, origin, uid, presentation, selection_revision: u.app.windows.selection_revision(&u.app.session, origin) };
    u.app.watchface_export = Some(WatchfaceExportState { stamp, phase: Phase::Failed("disk full while writing archive".into()) });
    u.app.ui.watchface_open = true;
    for _ in 0..3 {
        u.frame(vec![]);
    }
    let out = u.frame_output(vec![]);
    let tree = out.platform_output.accesskit_update.expect("AccessKit tree");
    let (_, alert) = tree
        .nodes
        .iter()
        .find(|(_, n)| n.role() == Role::Alert && n.label().is_some_and(|l| l.contains("disk full while writing archive")))
        .expect("failed watchface export must expose an Alert node with the failure message");
    assert_eq!(alert.live(), Some(Live::Assertive));

    // Drag across the failure text and copy to prove users can select and copy the error into a report.
    let shapes = crate::live_tests::flat(&out.shapes);
    let shape = shapes
        .iter()
        .find_map(|s| match s {
            egui::Shape::Text(t) if t.galley.text().contains("disk full while writing archive") => Some(t),
            _ => None,
        })
        .expect("painted failure notice text");
    let full = shape.galley.text();
    let part = "disk full";
    let start_byte = full.find(part).unwrap();
    let start = full[..start_byte].chars().count();
    let end = start + part.chars().count();
    let at = |i| shape.pos + shape.galley.pos_from_cursor(egui::text::CCursor::new(i)).center().to_vec2();
    let (from, to) = (at(start), at(end));
    let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    u.frame(vec![Event::PointerMoved(from)]);
    u.frame(vec![button(from, true)]);
    u.frame(vec![Event::PointerMoved(to)]);
    u.frame(vec![button(to, false)]);
    let copied: Vec<_> = u
        .frame_output(vec![Event::Copy])
        .platform_output
        .commands
        .into_iter()
        .filter_map(|cmd| match cmd {
            OutputCommand::CopyText(text) => Some(text),
            _ => None,
        })
        .collect();
    assert_eq!(copied, [part], "watchface export failure error must be selectable and copyable");
}

#[path = "watchface_cells_tests.rs"]
mod cells;
