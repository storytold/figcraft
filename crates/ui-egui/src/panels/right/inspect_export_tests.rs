//! The Inspect tab's one-off exports: a layer outside the Assets list exports with settings set up
//! there, every selected layer exports, what an export changed is said, and the file keeps its own
//! settings, also when it is reopened.

use std::path::{Path, PathBuf};

use egui::accesskit::Role;
use egui::{Pos2, vec2};
use figcraft_doc::{ExportFormat, ExportSetting, ExportSize, NodeId};
use figcraft_engine::Session;
use serde_json::json;

use super::{MAX_ZIP_BYTES, export_one_off};
use crate::plugins_browse_tests::centre;
use crate::present_tests::{Ui, id};
use crate::variables_export_ui_tests::{Browser, Downloads};
use crate::{DialogFuture, FigApp, Services};

/// The folder picker answers `self.0`.
struct Folder(PathBuf);

impl Services for Folder {
    fn pick_folder(&mut self, _title: &str) -> DialogFuture {
        Box::pin(std::future::ready(Some(self.0.clone())))
    }
}

/// An empty folder of the system's temporary folder.
fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("figcraft-inspect-export-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A large text layer with no export settings.
fn text_layer(s: &mut Session, text: &str) -> NodeId {
    id(&s.execute("text.create", &json!({"x": 0, "y": 0, "text": text, "props": {"fontSize": 96}})).unwrap())
}

fn name(app: &FigApp, id: NodeId) -> String {
    app.session.doc().unwrap().node(id).unwrap().name.clone()
}

/// A 2× PNG and an SVG.
fn png_and_svg() -> Vec<ExportSetting> {
    let png = ExportSetting { size: ExportSize::Scale { value: 2.0 }, ..ExportSetting::default() };
    vec![png, ExportSetting { format: ExportFormat::Svg, ..ExportSetting::default() }]
}

/// A PNG's width, from its header.
fn png_width(bytes: &[u8]) -> u32 {
    u32::from_be_bytes(bytes[16..20].try_into().unwrap())
}

/// The layer exported straight through `file.export` in `format`.
fn exported(app: &mut FigApp, id: NodeId, format: &str) -> Vec<u8> {
    use base64::Engine as _;
    let r = app.session.execute("file.export", &json!({"ids": [id], "format": format})).unwrap();
    base64::engine::general_purpose::STANDARD.decode(r["data"].as_str().unwrap()).unwrap()
}

/// `dir` holds the layer as a 2× PNG and as an SVG.
fn assert_png_and_svg(app: &mut FigApp, dir: &Path, id: NodeId) {
    let name = name(app, id);
    let png = std::fs::read(dir.join(format!("{name}@2x.png"))).unwrap();
    let svg = std::fs::read(dir.join(format!("{name}.svg"))).unwrap();
    assert!(png_width(&png).abs_diff(2 * png_width(&exported(app, id, "png"))) <= 2, "the PNG is the layer at twice its size");
    assert_eq!(svg, exported(app, id, "svg"), "the SVG is the layer");
}

/// The layer kept no export settings and the file stayed saved.
fn assert_untouched(app: &FigApp, id: NodeId) {
    let ds = app.session.ds().unwrap();
    assert!(ds.doc.node(id).unwrap().exports.is_empty());
    assert!(!ds.is_dirty());
}

/// The middle of the first control with `role` named or showing `text` (a dropdown shows its value).
fn at(u: &mut Ui, role: Role, text: &str) -> Option<Pos2> {
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let nodes = u.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update").nodes;
    nodes.iter().map(|(_, n)| n).find(|n| n.role() == role && (n.label() == Some(text) || n.value() == Some(text))).map(centre)
}

/// Press and release the primary button at `at`.
fn click(u: &mut Ui, at: Pos2) {
    u.button(at, true);
    u.button(at, false);
}

/// What the Export section says while it has no settings.
const EMPTY: &str = "Add a setting to export this layer. It isn't saved to the file.";

#[test]
fn inspect_exports_a_layer_with_settings_the_reopened_file_does_not_have() {
    let dir = folder("ui");
    let path = dir.join("design.figcraft");
    let mut s = Session::new();
    let text = text_layer(&mut s, "Headline");
    s.execute("file.save", &json!({"path": path.to_string_lossy()})).unwrap();
    let mut u = Ui::new(s);
    // Tall enough that the whole Inspect tab shows.
    u.size = vec2(1440.0, 3000.0);
    u.app.services = Box::new(Folder(dir.clone()));
    u.app.ui.right_tab = crate::RightTab::Inspect;
    u.run("select.set", json!({"ids": [text]}));
    assert!(at(&mut u, Role::Label, "No assets: no export settings, icons or images. Export the layer below.").is_some(), "not an asset");
    assert!(at(&mut u, Role::Label, EMPTY).is_some());
    // A 1× PNG made an SVG while it is the only setting, then the next setting: a 2× PNG.
    let add = at(&mut u, Role::Button, "Add export setting").expect("the Export section's add button");
    click(&mut u, add);
    let format = at(&mut u, Role::ComboBox, "PNG").expect("the setting's format");
    click(&mut u, format);
    let svg = at(&mut u, Role::MenuItem, "SVG").expect("SVG in the format menu");
    click(&mut u, svg);
    assert!(at(&mut u, Role::ComboBox, "PNG").is_none(), "the setting is an SVG");
    let add = at(&mut u, Role::Button, "Add export setting").expect("the Export section's add button");
    click(&mut u, add);
    let label = format!("Export {}", name(&u.app, text));
    let export = at(&mut u, Role::Button, &label).expect("the export button");
    click(&mut u, export);
    u.app.poll_dialog(&u.ctx);
    assert_png_and_svg(&mut u.app, &dir, text);
    // Saved and reopened, the layer has the file's own settings (none), and the section starts empty.
    u.run("file.save", json!({"path": path.to_string_lossy()}));
    u.run("file.close", json!({}));
    u.run("file.open", json!({"path": path.to_string_lossy()}));
    u.run("select.set", json!({"ids": [text]}));
    assert!(u.app.session.doc().unwrap().node(text).unwrap().exports.is_empty());
    assert!(at(&mut u, Role::Label, EMPTY).is_some(), "a reopened file starts without one-off settings");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn every_selected_layer_arrives_in_one_zip_in_the_browser() {
    let mut s = Session::new();
    let ids = [text_layer(&mut s, "Title"), text_layer(&mut s, "Subtitle")];
    s.ds_mut().unwrap().mark_saved();
    let got = Downloads::default();
    let mut app = FigApp::new(s, Box::new(Browser { got: got.clone(), deliver: true }));
    export_one_off(&mut app, &ids, &png_and_svg(), MAX_ZIP_BYTES);
    let got = got.lock().unwrap();
    let [(_, zip)] = got.as_slice() else { panic!("one download, got {}", got.len()) };
    // A zip stores its members' names as written.
    let holds = |member: &str| zip.windows(member.len()).any(|w| w == member.as_bytes());
    for id in ids {
        let name = name(&app, id);
        assert!(holds(&format!("{name}@2x.png")) && holds(&format!("{name}.svg")), "{name}");
        assert_untouched(&app, id);
    }
}

fn toast(app: &FigApp) -> String {
    app.ui.toast.as_ref().map(|t| t.0.clone()).unwrap_or_default()
}

/// A faded frame "Badge" over two overlapping rectangles: in a drawable its opacity goes onto each
/// shape, which it says.
fn badge(s: &mut Session) -> NodeId {
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 48, "height": 24, "name": "Badge"})).unwrap());
    for x in [0, 12] {
        s.execute("shape.rectangle", &json!({"x": x, "y": 0, "width": 24, "height": 24, "parent": f})).unwrap();
    }
    s.execute("node.set", &json!({"ids": [f], "props": {"opacity": 0.5}})).unwrap();
    f
}

fn xml() -> ExportSetting {
    ExportSetting { format: ExportFormat::VectorDrawable, ..ExportSetting::default() }
}

fn svg() -> ExportSetting {
    ExportSetting { format: ExportFormat::Svg, ..ExportSetting::default() }
}

#[test]
fn a_folder_export_says_what_a_drawable_changed() {
    let dir = folder("warnings");
    let mut s = Session::new();
    let f = badge(&mut s);
    let mut app = FigApp::new(s, Box::new(Folder(dir.clone())));
    export_one_off(&mut app, &[f], &[ExportSetting::default(), xml()], MAX_ZIP_BYTES);
    app.poll_dialog(&egui::Context::default());
    assert!(dir.join("Badge.png").is_file() && dir.join("Badge.xml").is_file());
    assert!(toast(&app).contains("changed or left out"), "{}", toast(&app));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_single_drawable_downloaded_in_the_browser_says_what_it_changed() {
    let mut s = Session::new();
    let f = badge(&mut s);
    let got = Downloads::default();
    let mut app = FigApp::new(s, Box::new(Browser { got: got.clone(), deliver: true }));
    export_one_off(&mut app, &[f], &[xml()], MAX_ZIP_BYTES);
    assert_eq!(got.lock().unwrap().len(), 1);
    assert!(toast(&app).contains("changed or left out"), "{}", toast(&app));
}

#[test]
fn a_file_that_cannot_be_written_keeps_its_error_on_screen() {
    let dir = folder("failed");
    // A file where the second layer's folder would go: its PNG fails, the first layer's is written.
    std::fs::write(dir.join("Blocked"), b"").unwrap();
    let mut s = Session::new();
    let ids = [badge(&mut s), badge(&mut s)];
    s.execute("node.set", &json!({"ids": [ids[1]], "props": {"name": "Blocked/Badge"}})).unwrap();
    let mut app = FigApp::new(s, Box::new(Folder(dir.clone())));
    export_one_off(&mut app, &ids, &[ExportSetting::default()], MAX_ZIP_BYTES);
    app.poll_dialog(&egui::Context::default());
    assert!(dir.join("Badge.png").is_file());
    let error = app.ui.last_error.clone().expect("the failed write's error");
    assert_eq!(toast(&app), error, "not covered by a count of the files written");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn files_already_in_the_folder_are_kept() {
    let dir = folder("kept");
    std::fs::write(dir.join("Badge.svg"), b"edited by hand").unwrap();
    let mut s = Session::new();
    let f = badge(&mut s);
    let mut app = FigApp::new(s, Box::new(Folder(dir.clone())));
    export_one_off(&mut app, &[f], &[ExportSetting::default(), svg()], MAX_ZIP_BYTES);
    app.poll_dialog(&egui::Context::default());
    assert_eq!(std::fs::read(dir.join("Badge.svg")).unwrap(), b"edited by hand");
    assert!(!dir.join("Badge.png").exists(), "nothing written");
    assert_eq!(toast(&app), "1 file with one of these names is already in that folder: pick another folder");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_file_never_stands_where_another_layers_folder_goes() {
    for flipped in [false, true] {
        let dir = folder("folders");
        let mut s = Session::new();
        let mut ids: Vec<NodeId> = ["a", "a.png/b", "Icons/Star"]
            .iter()
            .map(|name| {
                let r = id(&s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap());
                s.execute("node.set", &json!({"ids": [r], "props": {"name": name}})).unwrap();
                r
            })
            .collect();
        if flipped {
            ids.reverse();
        }
        let mut app = FigApp::new(s, Box::new(Folder(dir.clone())));
        export_one_off(&mut app, &ids, &[ExportSetting::default()], MAX_ZIP_BYTES);
        app.poll_dialog(&egui::Context::default());
        for file in ["a.png/b.png", "a 2.png", "Icons/Star.png"] {
            assert!(dir.join(file).is_file(), "{file} (flipped: {flipped})");
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[test]
fn the_size_and_format_controls_are_named() {
    let mut s = Session::new();
    let text = text_layer(&mut s, "Hero");
    let mut u = Ui::new(s);
    u.size = vec2(1440.0, 3000.0);
    u.app.ui.right_tab = crate::RightTab::Inspect;
    u.run("select.set", json!({"ids": [text]}));
    let add = at(&mut u, Role::Button, "Add export setting").expect("the Export section's add button");
    click(&mut u, add);
    u.ctx.enable_accesskit();
    let nodes = u.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update").nodes;
    let shows = |name: &str, value: &str| nodes.iter().any(|(_, n)| n.label() == Some(name) && n.value() == Some(value));
    assert!(shows("Size", "1x") && shows("Format", "PNG"));
    // Typing into Size: the editor that has the keyboard goes by the same name, with what is typed.
    let size = nodes.iter().map(|(_, n)| n).find(|n| n.label() == Some("Size")).map(centre).expect("the Size field");
    click(&mut u, size);
    u.frames(2, Vec::new);
    u.frame(vec![egui::Event::Text("3x".into())]);
    let tree = u.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update");
    let focused = tree.nodes.iter().find(|(id, _)| *id == tree.focus).map(|(_, n)| n).expect("the focused node");
    assert_eq!(focused.label(), Some("Size"));
    assert!(focused.value().is_some_and(|v| v.contains("3x")), "{:?}", focused.value());
}

#[test]
fn a_focused_key_field_stays_a_password_input() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut time = 0.0;
    let mut frame = |events: Vec<egui::Event>| {
        time += 1.0 / 60.0;
        let screen = egui::Rect::from_min_size(Pos2::ZERO, vec2(400.0, 200.0));
        let input = egui::RawInput { screen_rect: Some(screen), time: Some(time), events, ..Default::default() };
        ctx.run_ui(input, |ui| {
            crate::widgets::secret_field_named(ui, egui::Id::new("key"), "sk-secret", 200.0, "API key");
        })
        .platform_output
        .accesskit_update
        .expect("an AccessKit update")
    };
    let field = frame(vec![]).nodes.iter().map(|(_, n)| n).find(|n| n.label() == Some("API key")).map(centre).expect("the key field");
    let press = |pressed| egui::Event::PointerButton { pos: field, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    frame(vec![egui::Event::PointerMoved(field), press(true)]);
    frame(vec![press(false)]);
    frame(vec![]);
    let tree = frame(vec![]);
    let focused = tree.nodes.iter().find(|(id, _)| *id == tree.focus).map(|(_, n)| n).expect("the focused node");
    assert_eq!(focused.role(), Role::PasswordInput);
    assert_eq!(focused.label(), Some("API key"));
    assert!(focused.value().is_none_or(|v| !v.contains("sk-secret")), "{:?}", focused.value());
}

#[test]
fn a_file_already_there_is_never_written_over() {
    let dir = folder("write-new");
    let path = dir.join("Badge.svg");
    std::fs::write(&path, b"edited by hand").unwrap();
    // As a file that appears after the first look: the write leaves it as it was.
    let e = super::write_new(&path, b"<svg/>").unwrap_err();
    assert_eq!(e.kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(std::fs::read(&path).unwrap(), b"edited by hand");
    super::write_new(&dir.join("Badge.png"), b"png").unwrap();
    assert_eq!(std::fs::read(dir.join("Badge.png")).unwrap(), b"png");
    // A write that can't finish (no folder to stage in) leaves nothing at the path.
    assert!(super::write_new(&dir.join("missing").join("Badge.png"), b"png").is_err());
    assert!(!dir.join("missing").join("Badge.png").exists());
    // Only the two files: no staging file is left behind, whether the write was kept out or done.
    let mut left: Vec<String> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    left.sort();
    assert_eq!(left, ["Badge.png", "Badge.svg"]);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_name_near_the_file_name_limit_still_exports() {
    // 240 bytes of name: the 2× PNG's file name is 247 bytes, inside the common 255-byte limit,
    // so the staging file beside it must not carry that name too.
    let dir = folder("long-name");
    let mut s = Session::new();
    let f = badge(&mut s);
    s.execute("node.set", &json!({"ids": [f], "props": {"name": "é".repeat(120)}})).unwrap();
    let mut app = FigApp::new(s, Box::new(Folder(dir.clone())));
    export_one_off(&mut app, &[f], &png_and_svg(), MAX_ZIP_BYTES);
    app.poll_dialog(&egui::Context::default());
    assert_eq!(app.ui.last_error, None);
    assert_png_and_svg(&mut app, &dir, f);
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2, "only the two files, no staging file left");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_path_past_260_characters_still_exports_and_keeps_what_is_there() {
    // Each folder of the layer's name fits, the whole path doesn't fit in the old 260 limit.
    let dir = folder("long-path");
    let deep = ["d".repeat(60).as_str(); 6].join("/");
    let mut s = Session::new();
    let f = badge(&mut s);
    s.execute("node.set", &json!({"ids": [f], "props": {"name": format!("{deep}/Badge")}})).unwrap();
    let mut app = FigApp::new(s, Box::new(Folder(dir.clone())));
    export_one_off(&mut app, &[f], &png_and_svg(), MAX_ZIP_BYTES);
    app.poll_dialog(&egui::Context::default());
    let svg = dir.join(&deep).join("Badge.svg");
    assert!(svg.as_os_str().len() > 300, "{}", svg.display());
    assert_eq!(app.ui.last_error, None);
    assert_png_and_svg(&mut app, &dir, f);
    // A file there already, at that length, is kept.
    assert_eq!(super::write_new(&svg, b"<svg/>").unwrap_err().kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(std::fs::read(&svg).unwrap(), exported(&mut app, f, "svg"));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_long_layer_name_keeps_the_zip_extension() {
    let mut s = Session::new();
    let f = badge(&mut s);
    s.execute("node.set", &json!({"ids": [f], "props": {"name": "x".repeat(200)}})).unwrap();
    let got = Downloads::default();
    let mut app = FigApp::new(s, Box::new(Browser { got: got.clone(), deliver: true }));
    export_one_off(&mut app, &[f], &[ExportSetting::default(), svg()], MAX_ZIP_BYTES);
    let got = got.lock().unwrap();
    let [(name, _)] = got.as_slice() else { panic!("one download, got {}", got.len()) };
    assert!(name.ends_with(".zip"), "{name}");
}

#[test]
fn a_batch_past_the_file_limit_is_refused_before_anything_is_written() {
    const TOO_MANY: &str = "Too many files for one export: select fewer layers or remove settings";
    let rectangles = |s: &mut Session, n: usize| -> Vec<NodeId> {
        (0..n).map(|i| id(&s.execute("shape.rectangle", &json!({"x": i * 12, "y": 0, "width": 10, "height": 10})).unwrap())).collect()
    };
    // Three files a layer for 334 layers; and one layer with more settings than files allowed.
    let three = vec![ExportSetting::default(), svg(), xml()];
    for (layers, settings) in [(334, three), (1, vec![ExportSetting::default(); 1001])] {
        // In the browser: no download.
        let mut s = Session::new();
        let ids = rectangles(&mut s, layers);
        let got = Downloads::default();
        let mut app = FigApp::new(s, Box::new(Browser { got: got.clone(), deliver: true }));
        export_one_off(&mut app, &ids, &settings, MAX_ZIP_BYTES);
        assert!(got.lock().unwrap().is_empty(), "{layers} layers: no download");
        assert_eq!(toast(&app), TOO_MANY);
        // On the desktop: no folder asked for, no file written.
        let dir = folder("limit");
        let mut s = Session::new();
        let ids = rectangles(&mut s, layers);
        let mut app = FigApp::new(s, Box::new(Folder(dir.clone())));
        export_one_off(&mut app, &ids, &settings, MAX_ZIP_BYTES);
        app.poll_dialog(&egui::Context::default());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0, "{layers} layers: nothing written");
        assert_eq!(toast(&app), TOO_MANY);
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[test]
fn a_browser_zip_past_its_byte_budget_is_refused_before_it_is_built() {
    let mut s = Session::new();
    let f = badge(&mut s);
    let got = Downloads::default();
    let mut app = FigApp::new(s, Box::new(Browser { got: got.clone(), deliver: true }));
    // A budget smaller than the files.
    export_one_off(&mut app, &[f], &[ExportSetting::default(), svg()], 16);
    assert!(got.lock().unwrap().is_empty(), "no download");
    assert_eq!(toast(&app), "The files are too large for one zip: select fewer layers or remove settings");
}

#[test]
fn the_export_button_is_named_with_the_whole_layer_name() {
    let mut s = Session::new();
    let text = text_layer(&mut s, "Hero");
    s.execute("node.set", &json!({"ids": [text], "props": {"name": "Hero  Large"}})).unwrap();
    let mut u = Ui::new(s);
    u.size = vec2(1440.0, 3000.0);
    u.app.ui.right_tab = crate::RightTab::Inspect;
    u.run("select.set", json!({"ids": [text]}));
    let add = at(&mut u, Role::Button, "Add export setting").expect("the Export section's add button");
    click(&mut u, add);
    // Two spaces in a name are not a shortcut.
    assert!(at(&mut u, Role::Button, "Export Hero  Large").is_some());
}
