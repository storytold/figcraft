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

/// A frame named Icon holding a star: written as a Vector Drawable on Android.
fn vector_icon(s: &mut Session) -> NodeId {
    let r = s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 24, "height": 24, "name": "Icon"})).unwrap();
    let icon: NodeId = serde_json::from_value(r["id"].clone()).unwrap();
    s.execute("shape.star", &json!({"x": 2, "y": 2, "width": 20, "height": 20, "parent": icon})).unwrap();
    icon
}

/// Export `icon` for Android into the folder `app` picks, drawables on or off.
fn export_android(app: &mut FigApp, icon: NodeId, drawables: bool) {
    app.ui.export_vector_drawables = drawables;
    let params = crate::export_panel::layout_params(app, &[icon], "android");
    export_files(app, params);
    app.poll_dialog(&egui::Context::default());
}

#[test]
fn the_android_switch_picks_drawables_or_pngs_for_vector_layers() {
    let dir = std::env::temp_dir().join(format!("figcraft-layout-vd-ui-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut s = Session::new();
    let icon = vector_icon(&mut s);
    let mut app = FigApp::new(s, Box::new(Folder(dir.clone())));
    let (xml, png) = (dir.join("drawable/icon.xml"), dir.join("drawable-xxxhdpi/icon.png"));
    // Into an empty folder each form is written without a question.
    export_android(&mut app, icon, true);
    assert!(xml.is_file() && app.ui.export_replace.is_none());
    assert_eq!(toast(&app), "Exported 1 file");
    let _ = std::fs::remove_dir_all(&dir);
    export_android(&mut app, icon, false);
    assert!(png.is_file() && app.ui.export_replace.is_none());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn replacing_the_other_form_of_a_resource_asks_first() {
    let dir = std::env::temp_dir().join(format!("figcraft-layout-replace-ui-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut s = Session::new();
    let icon = vector_icon(&mut s);
    let mut app = FigApp::new(s, Box::new(Folder(dir.clone())));
    let xml = dir.join("drawable/icon.xml");
    let pngs: Vec<PathBuf> = ["mdpi", "hdpi", "xhdpi", "xxhdpi", "xxxhdpi"].iter().map(|d| dir.join(format!("drawable-{d}/icon.png"))).collect();
    // Files the project keeps itself: another resource, and a density this layout doesn't write.
    let own = [dir.join("drawable-hdpi/logo.png"), dir.join("drawable-ldpi/icon.png")];
    for f in &own {
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, b"keep").unwrap();
    }
    let kept = || own.iter().all(|f| std::fs::read(f).is_ok_and(|b| b == b"keep"));
    export_android(&mut app, icon, false);
    assert!(pngs.iter().all(|p| p.is_file()));
    // The drawable would leave the PNGs behind: the export waits for an answer, writing nothing.
    export_android(&mut app, icon, true);
    let asked = app.ui.export_replace.as_ref().map(|q| q.files.keys().cloned().collect::<Vec<_>>()).unwrap_or_default();
    assert_eq!(asked.len(), 5, "{asked:?}");
    assert!(asked.iter().all(|f| f.ends_with("/icon.png") && f.starts_with("drawable-")), "{asked:?}");
    assert!(!xml.exists() && pngs.iter().all(|p| p.is_file()));
    // Cancel: nothing written, nothing removed.
    crate::export_panel::answer_replace(&mut app, false);
    assert!(app.ui.export_replace.is_none());
    assert!(!xml.exists() && pngs.iter().all(|p| p.is_file()) && kept());
    // Replace: the drawable is written and only the files listed are removed.
    export_android(&mut app, icon, true);
    crate::export_panel::answer_replace(&mut app, true);
    assert!(xml.is_file() && pngs.iter().all(|p| !p.exists()) && kept());
    assert_eq!(toast(&app), "Exported 1 file; removed 5 outdated files of the same resources");
    // And back: the drawable is the one asked about.
    export_android(&mut app, icon, false);
    let asked = app.ui.export_replace.as_ref().map(|q| q.files.keys().cloned().collect::<Vec<_>>()).unwrap_or_default();
    assert_eq!(asked, ["drawable/icon.xml"]);
    crate::export_panel::answer_replace(&mut app, true);
    assert!(!xml.exists() && pngs.iter().all(|p| p.is_file()) && kept());
    assert_eq!(toast(&app), "Exported 5 files; removed 1 outdated file of the same resource");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_file_that_appears_while_replace_is_asked_is_asked_about_before_anything_is_removed() {
    let dir = std::env::temp_dir().join(format!("figcraft-layout-replace-late-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut s = Session::new();
    let icon = vector_icon(&mut s);
    let mut app = FigApp::new(s, Box::new(Folder(dir.clone())));
    let xml = dir.join("drawable/icon.xml");
    let png = |d: &str| dir.join(format!("drawable-{d}/icon.png"));
    let write = |p: PathBuf| {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, b"old").unwrap();
    };
    write(png("mdpi"));
    export_android(&mut app, icon, true);
    let asked = |app: &FigApp| app.ui.export_replace.as_ref().map(|q| q.files.keys().cloned().collect::<Vec<_>>()).unwrap_or_default();
    assert_eq!(asked(&app), ["drawable-mdpi/icon.png"]);
    // An atomic save under the same name also requires a new answer.
    let saved = dir.join("saved.png");
    std::fs::write(&saved, b"new generation").unwrap();
    std::fs::rename(saved, png("mdpi")).unwrap();
    crate::export_panel::answer_replace(&mut app, true);
    assert_eq!(asked(&app), ["drawable-mdpi/icon.png"]);
    assert_eq!(std::fs::read(png("mdpi")).unwrap(), b"new generation");
    assert!(!xml.exists());
    // While the question is open, another file of the resource lands in the folder.
    write(png("xxhdpi"));
    crate::export_panel::answer_replace(&mut app, true);
    // Nothing was written or removed: the question comes back naming both files.
    assert!(!xml.exists() && png("mdpi").is_file() && png("xxhdpi").is_file());
    assert_eq!(asked(&app), ["drawable-mdpi/icon.png", "drawable-xxhdpi/icon.png"]);
    crate::export_panel::answer_replace(&mut app, true);
    assert!(xml.is_file() && !png("mdpi").exists() && !png("xxhdpi").exists());
    assert_eq!(toast(&app), "Exported 1 file; removed 2 outdated files of the same resources");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_layer_renamed_while_replace_is_asked_cancels_the_export() {
    let dir = std::env::temp_dir().join(format!("figcraft-layout-replace-rename-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut s = Session::new();
    let icon = vector_icon(&mut s);
    let mut app = FigApp::new(s, Box::new(Folder(dir.clone())));
    let png = dir.join("drawable-mdpi/icon.png");
    // A resource of the project's own, under the name the layer is about to get.
    let theirs = dir.join("drawable/logo.xml");
    for f in [&png, &theirs] {
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, b"old").unwrap();
    }
    export_android(&mut app, icon, true);
    assert!(app.ui.export_replace.is_some());
    // Renamed while the question is open: nothing would conflict any more, but the files written
    // would be others than the ones the question was about.
    app.run("node.set", json!({"id": icon, "props": {"name": "Logo"}}));
    crate::export_panel::answer_replace(&mut app, true);
    assert!(app.ui.export_replace.is_none());
    assert!(std::fs::read(&theirs).is_ok_and(|b| b == b"old"), "the project's own drawable is not overwritten");
    assert!(std::fs::read(&png).is_ok_and(|b| b == b"old") && !dir.join("drawable/icon.xml").exists());
    assert_eq!(toast(&app), "Export cancelled: the layers changed while it was asked");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_replace_answered_while_another_file_is_open_is_cancelled() {
    let dir = std::env::temp_dir().join(format!("figcraft-layout-replace-tab-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut s = Session::new();
    let icon = vector_icon(&mut s);
    let mut app = FigApp::new(s, Box::new(Folder(dir.clone())));
    let (xml, png) = (dir.join("drawable/icon.xml"), dir.join("drawable-mdpi/icon.png"));
    std::fs::create_dir_all(png.parent().unwrap()).unwrap();
    std::fs::write(&png, b"old").unwrap();
    export_android(&mut app, icon, true);
    assert!(app.ui.export_replace.is_some());
    // Another file with a layer of the same id and name: the same files would be asked about.
    app.run("file.new", json!({}));
    let other = vector_icon(&mut app.session);
    assert_eq!(other, icon, "the same node id in both files");
    crate::export_panel::answer_replace(&mut app, true);
    assert!(app.ui.export_replace.is_none());
    assert!(!xml.exists() && std::fs::read(&png).is_ok_and(|b| b == b"old"), "nothing written or removed");
    assert_eq!(toast(&app), "Export cancelled: another file is open now");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_replace_question_lists_the_files_and_escape_cancels_it() {
    let dir = std::env::temp_dir().join(format!("figcraft-layout-replace-window-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut s = Session::new();
    let icon = vector_icon(&mut s);
    let mut u = crate::layers_drag_tests::Ui::new(s);
    let png = dir.join("drawable-mdpi/icon.png");
    std::fs::create_dir_all(png.parent().unwrap()).unwrap();
    std::fs::write(&png, b"keep").unwrap();
    let mut params = crate::export_panel::layout_params(&u.app, &[icon], "android");
    params["dir"] = json!(dir.to_string_lossy());
    u.app.run("select.set", json!({"ids": [icon]}));
    u.app.ui.export_replace = Some(crate::export_panel::ExportReplace {
        params,
        files: [("drawable-mdpi/icon.png".into(), figcraft_engine::file_access::stamp(&png).unwrap().to_text())].into(),
        doc: u.app.session.ds().unwrap().uid,
        plan: vec!["drawable/icon.xml".into()],
    });
    let shown = controls(&mut u);
    assert!(shown.iter().any(|(role, name, _)| *role == Role::Button && name == "Replace"), "{shown:?}");
    assert!(shown.iter().any(|(_, name, value)| name == "drawable-mdpi/icon.png" || value == "drawable-mdpi/icon.png"), "{shown:?}");
    u.frame(vec![egui::Event::Key { key: egui::Key::Delete, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }]);
    assert!(u.app.session.doc().unwrap().node(icon).is_some());
    u.frame(vec![egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }]);
    assert!(u.app.ui.export_replace.is_none(), "Escape answers Cancel");
    assert_eq!(u.app.session.selection(), [icon]);
    assert!(std::fs::read(&png).is_ok_and(|b| b == b"keep") && !dir.join("drawable/icon.xml").exists());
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
