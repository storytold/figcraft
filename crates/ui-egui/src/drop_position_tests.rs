//! Where a file dropped on the canvas lands. A dragged file from another app comes with no pointer
//! position on macOS until the window has had the pointer (a quick drop from Finder): the file then
//! lands in the middle of the view, where it can be seen, instead of at the page's 0, 0.

use egui::{Event, RawInput};
use figcraft_engine::Session;

use crate::devmode_tail_tests::DroppedBytes;
use crate::layers_drag_tests::Ui;

/// A 4×4 red PNG.
fn png() -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(4, 4, image::Rgba([255, 0, 0, 255])).write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

/// Drops a file on the window with `events` in the same frame, then lets the import run.
/// The imported layer's box on the page.
fn drop_file(u: &mut Ui, name: &str, bytes: Vec<u8>, events: Vec<Event>) -> figcraft_geom::Rect {
    let file = std::sync::Arc::new(DroppedBytes(std::path::Path::new("figcraft-drop-position").join(name), bytes)) as egui::DroppedFileHandle;
    u.frame_raw(RawInput { events, dropped_files: vec![file], ..Default::default() });
    for _ in 0..4 {
        u.frame(vec![]);
    }
    let doc = u.app.session.doc().unwrap();
    let page = doc.node(u.app.session.page().unwrap()).unwrap();
    let id = *page.children.last().expect("the file is imported");
    doc.world_bounds(id).unwrap()
}

const SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><rect width="40" height="20"/></svg>"#;

#[test]
fn a_dropped_file_is_centred_under_the_pointer_or_in_the_view() {
    for zoom in [1.0, 128.0] {
        for (name, bytes) in [("Photo.png", png()), ("Mark.svg", SVG.to_vec())] {
            let mut u = Ui::new(Session::new());
            let view = &mut u.app.session.ds_mut().unwrap().view;
            (view.cx, view.cy, view.zoom) = (5000.3, 3000.4, zoom);
            u.frame(vec![Event::PointerGone]);
            let middle = u.app.to_page(u.app.canvas.rect.center());
            let at = drop_file(&mut u, name, bytes.clone(), vec![]).center();
            assert!(at.distance(middle) * zoom < 1.0, "{name} at {zoom}: at {at:?}, not in the middle of the view, {middle:?}");

            // With the pointer over the canvas, the file lands under it.
            let pointer = u.app.canvas.rect.min + egui::vec2(100.0, 80.0);
            let under = u.app.to_page(pointer);
            let at = drop_file(&mut u, name, bytes, vec![Event::PointerMoved(pointer)]).center();
            assert_eq!(u.app.session.ds().unwrap().view.zoom, zoom);
            assert!(at.distance(under) * zoom < 1.0, "{name} at {zoom}: at {at:?}, not under the pointer, {under:?}");
        }
    }
}

#[test]
fn csv_dropped_on_a_board_lands_at_the_pointer_and_reports_truncation() {
    let mut session = Session::new();
    session.execute("file.newBoard", &serde_json::json!({})).unwrap();
    let mut u = Ui::new(session);
    let at = u.app.canvas.rect.center();
    let pos = u.app.to_page(at);
    let csv = vec!["cell"; figcraft_engine::board_table::MAX_COLUMNS + 1].join(",");
    let position = drop_file(&mut u, "example.csv", csv.into_bytes(), vec![Event::PointerMoved(at)]);
    assert_eq!((position.x0, position.y0), (pos.x, pos.y));
    assert!(u.app.ui.import_report.is_some(), "the extra column is reported");
}
