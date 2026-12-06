//! The Export dialog's app project layouts (#1689): the files land in the folder picked, and a
//! layout export the file limit cut short says so.

use std::path::PathBuf;

use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::json;

use crate::export_panel::export_files;
use crate::variables_export_ui_tests::{Browser, Downloads};
use crate::{DialogFuture, FigApp, Services};

/// The folder picker answers `self.0`.
struct Folder(PathBuf);

impl Services for Folder {
    fn pick_folder(&mut self, _title: &str) -> DialogFuture {
        Box::pin(std::future::ready(Some(self.0.clone())))
    }
}

fn rectangles(s: &mut Session, n: usize) -> Vec<NodeId> {
    (0..n)
        .map(|i| {
            let r = s.execute("shape.rectangle", &json!({"x": i * 12, "y": 0, "width": 10, "height": 10})).unwrap();
            serde_json::from_value(r["id"].clone()).unwrap()
        })
        .collect()
}

fn toast(app: &FigApp) -> String {
    app.ui.toast.as_ref().map(|t| t.0.clone()).unwrap_or_default()
}

#[test]
fn an_ios_layout_writes_its_image_set_into_the_folder_picked() {
    let dir = std::env::temp_dir().join(format!("figcraft-layout-ui-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut s = Session::new();
    let ids = rectangles(&mut s, 1);
    let mut app = FigApp::new(s, Box::new(Folder(dir.clone())));
    export_files(&mut app, json!({"ids": ids, "layout": "ios"}));
    app.poll_dialog(&egui::Context::default());
    let set = dir.join("rectangle.imageset");
    assert!(set.join("Contents.json").is_file() && set.join("rectangle@3x.png").is_file(), "{set:?}");
    assert_eq!(toast(&app), "Exported 4 files");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_android_switch_picks_drawables_or_pngs_for_vector_layers() {
    let dir = std::env::temp_dir().join(format!("figcraft-layout-vd-ui-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut s = Session::new();
    let r = s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 24, "height": 24, "name": "Icon"})).unwrap();
    let icon: NodeId = serde_json::from_value(r["id"].clone()).unwrap();
    s.execute("shape.star", &json!({"x": 2, "y": 2, "width": 20, "height": 20, "parent": icon})).unwrap();
    let mut app = FigApp::new(s, Box::new(Folder(dir.clone())));
    for (drawables, written) in [(true, dir.join("drawable/icon.xml")), (false, dir.join("drawable-xxxhdpi/icon.png"))] {
        app.ui.export_vector_drawables = drawables;
        let params = crate::export_panel::layout_params(&app, &[icon], "android");
        export_files(&mut app, params);
        app.poll_dialog(&egui::Context::default());
        assert!(written.is_file(), "{written:?}");
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_layout_export_past_the_file_limit_says_how_many_layers_it_left_out() {
    // Five PNGs per layer for Android: one export holds 200 layers.
    let mut s = Session::new();
    let ids = rectangles(&mut s, 201);
    let got = Downloads::default();
    let mut app = FigApp::new(s, Box::new(Browser { got: got.clone(), deliver: true }));
    export_files(&mut app, json!({"ids": ids, "layout": "android"}));
    assert_eq!(got.lock().unwrap().len(), 1, "one zip");
    assert_eq!(toast(&app), "1 layer was left out: too many files for one export");
}
