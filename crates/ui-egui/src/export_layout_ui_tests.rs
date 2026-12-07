//! The Export dialog's app project layouts (#1689): the files land in the folder picked, and a
//! layout export the file limit cut short says so.

use std::path::PathBuf;

use egui::accesskit::Role;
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
    let (xml, png) = (dir.join("drawable/icon.xml"), dir.join("drawable-xxxhdpi/icon.png"));
    // Each switch replaces the resource's old form in the folder, which Android could keep using.
    for (drawables, written, gone, toast_text) in [
        (true, &xml, &png, "Exported 1 file"),
        (false, &png, &xml, "Exported 5 files; removed 1 outdated file of the same resource"),
        (true, &xml, &png, "Exported 1 file; removed 5 outdated files of the same resources"),
    ] {
        app.ui.export_vector_drawables = drawables;
        let params = crate::export_panel::layout_params(&app, &[icon], "android");
        export_files(&mut app, params);
        app.poll_dialog(&egui::Context::default());
        assert!(written.is_file(), "{written:?}");
        assert!(!gone.exists(), "{gone:?} is replaced");
        assert_eq!(toast(&app), toast_text);
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// The window's controls as (role, name, value), from the AccessKit tree.
fn controls(u: &mut crate::layers_drag_tests::Ui) -> Vec<(Role, String, String)> {
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let out = u.frame_output(vec![]);
    let nodes = out.platform_output.accesskit_update.expect("an AccessKit update").nodes;
    nodes.iter().map(|(_, n)| (n.role(), n.label().unwrap_or_default().to_string(), n.value().unwrap_or_default().to_string())).collect()
}

#[test]
fn a_layer_without_export_settings_can_still_pick_a_layout_in_the_design_panel() {
    let mut s = Session::new();
    let ids = rectangles(&mut s, 1);
    s.execute("select.set", &json!({"ids": ids})).unwrap();
    let mut u = crate::layers_drag_tests::Ui::new(s);
    let shown = controls(&mut u);
    let layout = shown.iter().find(|(role, name, _)| *role == Role::ComboBox && name == "Layout");
    assert!(layout.is_some_and(|(.., value)| value == "Each layer's own settings"), "the layout choice shows: {shown:?}");
    // With no settings there's nothing to export the layers' own way...
    let export = |shown: &[(Role, String, String)]| shown.iter().any(|(role, name, _)| *role == Role::Button && name.starts_with("Export "));
    assert!(!export(&shown), "{shown:?}");
    // ...but an app layout writes the layer as it is.
    u.app.ui.export_layout = Some("ios");
    let shown = controls(&mut u);
    assert!(shown.iter().any(|(role, name, _)| *role == Role::Button && name == "Export 1 layer"), "{shown:?}");
    assert!(export(&shown));
}

/// Whether the button named `name` is shown, and enabled.
fn button(u: &mut crate::layers_drag_tests::Ui, name: &str) -> Option<bool> {
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let out = u.frame_output(vec![]);
    let nodes = out.platform_output.accesskit_update.expect("an AccessKit update").nodes;
    nodes.iter().find(|(_, n)| n.role() == Role::Button && n.label() == Some(name)).map(|(_, n)| !n.is_disabled())
}

#[test]
fn a_chosen_layout_disables_the_export_settings_it_overrides() {
    let mut s = Session::new();
    let ids = rectangles(&mut s, 1);
    s.execute("export.add", &json!({"ids": ids})).unwrap();
    s.execute("select.set", &json!({"ids": ids})).unwrap();
    let mut u = crate::layers_drag_tests::Ui::new(s);
    assert_eq!(button(&mut u, "Export settings"), Some(true), "the layers' own settings apply");
    assert_eq!(button(&mut u, "Add export setting"), Some(true));
    u.app.ui.export_layout = Some("android");
    assert_eq!(button(&mut u, "Export settings"), Some(false), "the layout picks its own scales and formats");
    assert_eq!(button(&mut u, "Add export setting"), Some(false), "no setting is added that the layout would ignore");
    assert_eq!(button(&mut u, "Export 1 layer"), Some(true));
    u.app.ui.export_layout = None;
    assert_eq!(button(&mut u, "Export settings"), Some(true));
    assert_eq!(button(&mut u, "Add export setting"), Some(true));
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
