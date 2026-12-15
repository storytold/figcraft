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
/// The imported layer's page position.
fn drop_file(u: &mut Ui, name: &str, bytes: Vec<u8>, events: Vec<Event>) -> (f64, f64) {
    let file = std::sync::Arc::new(DroppedBytes(std::path::Path::new("figcraft-drop-position").join(name), bytes)) as egui::DroppedFileHandle;
    u.frame_raw(RawInput { events, dropped_files: vec![file], ..Default::default() });
    for _ in 0..4 {
        u.frame(vec![]);
    }
    let doc = u.app.session.doc().unwrap();
    let page = doc.node(u.app.session.page().unwrap()).unwrap();
    let id = *page.children.last().expect("the file is imported");
    let b = doc.world_bounds(id).unwrap();
    (b.x0, b.y0)
}

#[test]
fn a_file_dropped_with_no_pointer_position_lands_in_the_middle_of_the_view() {
    let mut u = Ui::new(Session::new());
    u.app.session.ds_mut().unwrap().view.cx = 5000.0;
    u.app.session.ds_mut().unwrap().view.cy = 3000.0;
    u.frame(vec![Event::PointerGone]);
    let middle = u.app.to_page(u.app.canvas.rect.center());
    assert_eq!(drop_file(&mut u, "Photo.png", png(), vec![]), (middle.x.round(), middle.y.round()), "not at the page's 0, 0, out of view");

    // With the pointer over the canvas, the file lands under it.
    let at = u.app.canvas.rect.min + egui::vec2(100.0, 80.0);
    let under = u.app.to_page(at);
    assert_eq!(drop_file(&mut u, "Photo.png", png(), vec![Event::PointerMoved(at)]), (under.x.round(), under.y.round()));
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
    assert_eq!(position, (pos.x, pos.y));
    assert!(u.app.ui.import_report.is_some(), "the extra column is reported");
}

#[test]
fn a_file_dropped_after_a_pdf_lands_past_all_its_pages() {
    let mut u = Ui::new(Session::new());
    u.app.run("file.newBoard", serde_json::json!({})).unwrap();
    let deck = crate::place_queue_tests::pdf(&[(200, 100), (200, 100), (200, 100)]);
    let files = vec![
        std::sync::Arc::new(DroppedBytes("figcraft-drop-position/Deck.pdf".into(), deck)) as egui::DroppedFileHandle,
        std::sync::Arc::new(DroppedBytes("figcraft-drop-position/Photo.png".into(), png())) as egui::DroppedFileHandle,
    ];
    let at = u.app.canvas.rect.min + egui::vec2(100.0, 80.0);
    u.frame_raw(RawInput { events: vec![Event::PointerMoved(at)], dropped_files: files, ..Default::default() });
    for _ in 0..6 {
        u.frame(vec![]);
    }
    let doc = u.app.session.doc().unwrap();
    let page = doc.node(u.app.session.page().unwrap()).unwrap();
    let bounds: Vec<_> = page.children.iter().map(|c| doc.world_bounds(*c).unwrap()).collect();
    let (photo, pages) = bounds.split_last().expect("everything placed");
    assert_eq!(pages.len(), 3, "a layer per page, then the photo");
    assert!(pages.iter().all(|p| photo.x0 >= p.x1), "the photo clears the whole row: {photo:?} {pages:?}");
}
