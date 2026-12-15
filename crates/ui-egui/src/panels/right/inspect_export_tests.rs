//! The Inspect tab's one-off exports: a layer outside the Assets list exports with settings set up
//! there, every selected layer exports, what an export changed is said, and the file keeps its own
//! settings, also when it is reopened.

use std::path::{Path, PathBuf};

use egui::accesskit::Role;
use egui::{Pos2, vec2};
use figcraft_doc::{ExportFormat, ExportSetting, ExportSize, NodeId};
use figcraft_engine::Session;
use serde_json::json;

use super::export_one_off;
use crate::plugins_browse_tests::{centre, click};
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
    // A 1× and a 2× PNG; the first becomes an SVG.
    for _ in 0..2 {
        let add = at(&mut u, Role::Button, "Add export setting").expect("the Export section's add button");
        click(&mut u, add);
    }
    let format = at(&mut u, Role::ComboBox, "PNG").expect("the first setting's format");
    click(&mut u, format);
    let svg = at(&mut u, Role::MenuItem, "SVG").expect("SVG in the format menu");
    click(&mut u, svg);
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
    export_one_off(&mut app, &ids, &png_and_svg());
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

#[test]
fn a_folder_export_says_what_a_drawable_changed() {
    let dir = folder("warnings");
    let mut s = Session::new();
    // A faded frame over two overlapping rectangles: its opacity goes onto each shape in a drawable.
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 48, "height": 24, "name": "Badge"})).unwrap());
    for x in [0, 12] {
        s.execute("shape.rectangle", &json!({"x": x, "y": 0, "width": 24, "height": 24, "parent": f})).unwrap();
    }
    s.execute("node.set", &json!({"ids": [f], "props": {"opacity": 0.5}})).unwrap();
    let mut app = FigApp::new(s, Box::new(Folder(dir.clone())));
    let xml = ExportSetting { format: ExportFormat::VectorDrawable, ..ExportSetting::default() };
    export_one_off(&mut app, &[f], &[ExportSetting::default(), xml]);
    app.poll_dialog(&egui::Context::default());
    assert!(dir.join("Badge.png").is_file() && dir.join("Badge.xml").is_file());
    let toast = app.ui.toast.as_ref().map(|t| t.0.clone()).unwrap_or_default();
    assert!(toast.contains("changed or left out"), "{toast}");
    let _ = std::fs::remove_dir_all(dir);
}
