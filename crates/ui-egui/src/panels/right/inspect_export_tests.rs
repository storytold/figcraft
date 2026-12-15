//! The Inspect tab's one-off exports: a layer without export settings exports with settings set up
//! there, and the file keeps its own settings.

use std::path::PathBuf;

use figcraft_doc::{ExportFormat, ExportSetting, ExportSize, NodeId};
use figcraft_engine::Session;
use serde_json::json;

use super::export_one_off;
use crate::variables_export_ui_tests::{Browser, Downloads};
use crate::{DialogFuture, FigApp, Services};

/// The folder picker answers `self.0`.
struct Folder(PathBuf);

impl Services for Folder {
    fn pick_folder(&mut self, _title: &str) -> DialogFuture {
        Box::pin(std::future::ready(Some(self.0.clone())))
    }
}

/// A large text layer with no export settings, saved, and the 2× PNG and SVG settings to export it with.
fn text_layer() -> (Session, NodeId, Vec<ExportSetting>) {
    let mut s = Session::new();
    let r = s.execute("text.create", &json!({"x": 0, "y": 0, "text": "Headline", "props": {"fontSize": 96}})).unwrap();
    let id: NodeId = serde_json::from_value(r["id"].clone()).unwrap();
    s.ds_mut().unwrap().mark_saved();
    let png = ExportSetting { size: ExportSize::Scale { value: 2.0 }, ..ExportSetting::default() };
    let svg = ExportSetting { format: ExportFormat::Svg, ..ExportSetting::default() };
    (s, id, vec![png, svg])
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

/// The layer kept no export settings and the file stayed saved.
fn assert_untouched(app: &FigApp, id: NodeId) {
    let ds = app.session.ds().unwrap();
    assert!(ds.doc.node(id).unwrap().exports.is_empty());
    assert!(!ds.is_dirty());
}

#[test]
fn one_off_settings_export_a_layer_into_the_folder_picked_without_changing_it() {
    let dir = std::env::temp_dir().join(format!("figcraft-inspect-export-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let (s, id, settings) = text_layer();
    let mut app = FigApp::new(s, Box::new(Folder(dir.clone())));
    export_one_off(&mut app, id, &settings);
    app.poll_dialog(&egui::Context::default());
    let png = std::fs::read(dir.join("Headline@2x.png")).unwrap();
    let svg = std::fs::read(dir.join("Headline.svg")).unwrap();
    assert!(png_width(&png).abs_diff(2 * png_width(&exported(&mut app, id, "png"))) <= 2, "the PNG is the layer at twice its size");
    assert_eq!(svg, exported(&mut app, id, "svg"), "the SVG is the layer");
    assert_untouched(&app, id);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn one_off_settings_arrive_as_one_zip_in_the_browser() {
    let (s, id, settings) = text_layer();
    let got = Downloads::default();
    let mut app = FigApp::new(s, Box::new(Browser { got: got.clone(), deliver: true }));
    export_one_off(&mut app, id, &settings);
    let got = got.lock().unwrap();
    let [(name, zip)] = got.as_slice() else { panic!("one download, got {}", got.len()) };
    assert_eq!(name, "Headline.zip");
    // A zip stores its members' names as written.
    let holds = |member: &str| zip.windows(member.len()).any(|w| w == member.as_bytes());
    assert!(holds("Headline@2x.png") && holds("Headline.svg"));
    assert_untouched(&app, id);
}
