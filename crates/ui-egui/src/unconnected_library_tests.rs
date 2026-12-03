//! A library enabled in a file that can't be read (its file no longer publishes one): the style
//! and variable pickers say it isn't connected, and why, instead of leaving its styles and
//! variables out silently.

use egui::{Pos2, RawInput, Rect, pos2, vec2};
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::json;

use crate::layers_drag_tests::Ui;
use crate::style_picker::StyleSlot;

/// A selected rectangle in a file that enabled the library "Kit", whose file no longer publishes
/// one; the library's folder (one per `tag`, as tests run in parallel), to remove afterwards.
fn file_with_a_gone_library(tag: &str) -> (Ui, NodeId, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("figcraft-unconnected-library-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("kit.figcraft");
    let mut kit = Session::new();
    kit.execute("file.rename", &json!({"name": "Kit"})).ok();
    kit.execute("style.create", &json!({"type": "paint", "name": "Ocean", "value": "#00ffff"})).unwrap();
    kit.execute("library.publish", &json!({})).unwrap();
    kit.execute("file.saveAs", &json!({"path": path})).unwrap();
    let mut s = Session::new();
    let r = NodeId(s.execute("shape.rectangle", &json!({"width": 40, "height": 40})).unwrap()["id"].as_u64().unwrap());
    s.execute("library.add", &json!({"path": path})).unwrap();
    // The library's file is saved over without its library, and read again.
    Session::new().execute("file.saveAs", &json!({"path": path})).unwrap();
    let _ = s.execute("library.list", &json!({}));
    s.execute("select.set", &json!({"ids": [r]})).unwrap();
    let mut u = Ui::new(s);
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    (u, r, dir)
}

/// The accessible labels on screen that say a library isn't connected.
fn warnings(u: &mut Ui) -> Vec<String> {
    u.frame(vec![]);
    let out = u.frame_output(vec![]);
    let nodes = out.platform_output.accesskit_update.expect("an AccessKit update").nodes;
    nodes.iter().filter_map(|(_, n)| n.label().map(str::to_string)).filter(|l| l.contains("isn't connected")).collect()
}

#[test]
fn the_style_picker_says_a_library_isnt_connected() {
    let (mut u, _, dir) = file_with_a_gone_library("style");
    assert!(warnings(&mut u).is_empty(), "nothing is said until a picker opens");
    crate::style_picker::open_for_selection(&mut u.app, StyleSlot::Fill, None);
    let said = warnings(&mut u);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].starts_with("Kit isn't connected, so its styles and variables aren't listed: "), "{}", said[0]);
    assert!(said[0].contains("no published library"), "and why: {}", said[0]);
}

#[test]
fn the_variable_picker_says_a_library_isnt_connected() {
    let (mut u, r, dir) = file_with_a_gone_library("variable");
    let screen = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0))), ..Default::default() };
    let _ = u.ctx.run_ui(screen, |ui| crate::variable_ui::open(ui, &[r], "fills/0/color", figcraft_doc::VariableType::Color, pos2(500.0, 180.0)));
    let said = warnings(&mut u);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].starts_with("Kit isn't connected"), "{}", said[0]);
}

#[test]
fn many_unconnected_libraries_leave_room_for_the_list() {
    let missing: Vec<(String, String)> = (0..20).map(|i| (format!("Kit {i}"), "The file now holds another library".to_string())).collect();
    let (mut one, mut all) = (0.0, 0.0);
    let mut out = egui::Context::default().run_ui(RawInput::default(), |ui| {
        one = ui.scope(|ui| crate::variable_ui::unconnected_rows(ui, &missing[..1], 224.0)).response.rect.height();
        all = ui.scope(|ui| crate::variable_ui::unconnected_rows(ui, &missing, 224.0)).response.rect.height();
    });
    out.textures_delta.clear();
    assert!(one > 0.0 && all < one * 5.0, "twenty warnings take {all} pt, one {one} pt");
}
