//! The colour picker's image well (#1682), as the help center describes it: choosing Image shows a
//! checkered placeholder and Upload from computer rather than a file dialog at once, and a file
//! dropped on the picker replaces the image, keeping the fill mode, crop and position.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use base64::Engine as _;
use egui::{Event, Pos2, RawInput};
use figcraft_color::{ImageScaleMode, PaintKind};
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::json;

use super::{PickerTarget, set_image_pending, window_id};
use crate::layers_drag_tests::Ui;
use crate::live_tests::{flat, has_text, text_center};
use crate::services::{ContentsFuture, DialogFuture};

fn png(r: u8) -> Vec<u8> {
    let image = image::RgbaImage::from_pixel(8, 4, image::Rgba([r, 0, 0, 255]));
    let mut bytes = std::io::Cursor::new(Vec::new());
    image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    bytes.into_inner()
}

/// A dropped file whose contents arrive from memory, as in the browser (no file at its path).
#[derive(Debug)]
struct Dropped(std::path::PathBuf, Vec<u8>);

impl egui::DroppedFile for Dropped {
    fn path(&self) -> &Path {
        &self.0
    }

    fn bytes(&self) -> Result<Vec<u8>, String> {
        Ok(self.1.clone())
    }
}

/// A rectangle with an image fill in Fit mode, or a solid one.
fn layer(with_image: bool) -> (Ui, NodeId) {
    layer_in(Session::new(), with_image)
}

fn layer_in(mut s: Session, with_image: bool) -> (Ui, NodeId) {
    let r = s.execute("shape.rectangle", &json!({"x": 100, "y": 100, "width": 80, "height": 80, "props": {"fill": "#00ff00"}})).unwrap();
    let id = crate::present_tests::id(&r);
    if with_image {
        let data = base64::engine::general_purpose::STANDARD.encode(png(1));
        s.execute("image.place", &json!({"data": data, "target": id, "mode": "fit"})).unwrap();
    }
    (Ui::new(s), id)
}

fn open_picker(u: &mut Ui, id: NodeId, index: usize) -> PickerTarget {
    let target = PickerTarget::Paint { fills: true, index, ids: vec![id] };
    u.app.ui.picker = Some(target.clone());
    for _ in 0..4 {
        u.frame(vec![]);
    }
    target
}

/// Drop a PNG with the pointer at `at` (`None`: the platform doesn't say), and let it go through.
fn drop_png(u: &mut Ui, at: Option<Pos2>, bytes: Vec<u8>) {
    drop_file(u, at, "new.png", bytes);
}

fn drop_file(u: &mut Ui, at: Option<Pos2>, name: &str, bytes: Vec<u8>) {
    let events: Vec<Event> = at.map_or(vec![Event::PointerGone], |p| vec![Event::PointerMoved(p)]);
    u.frame_raw(RawInput { events: events.clone(), ..Default::default() });
    let file = Arc::new(Dropped(Path::new("figcraft-picker-drop").join(name), bytes)) as egui::DroppedFileHandle;
    u.frame_raw(RawInput { events, dropped_files: vec![file], ..Default::default() });
    for _ in 0..6 {
        u.frame(vec![]);
    }
}

fn top_image(u: &Ui, id: NodeId, index: usize) -> figcraft_color::ImagePaint {
    let paint = u.app.session.doc().unwrap().node(id).unwrap().fills[index].clone();
    let PaintKind::Image(img) = paint.kind else { panic!("not an image: {paint:?}") };
    img
}

fn layers(u: &Ui) -> usize {
    u.app.session.doc().unwrap().node(u.app.session.page().unwrap()).unwrap().children.len()
}

#[test]
fn a_file_dropped_on_the_picker_replaces_the_image_and_keeps_its_settings() {
    let (mut u, id) = layer(true);
    let target = open_picker(&mut u, id, 1);
    let before = top_image(&u, id, 1);
    assert_eq!(before.scale_mode, ImageScaleMode::Fit);
    assert!(has_text(&flat(&u.frame_output(vec![]).shapes), "Upload from computer"));
    // Where the file is isn't known during the drag: the picker says it takes it.
    let hovered = vec![egui::HoveredFile { path: Some("new.png".into()), mime: String::new() }];
    let out = u.frame_raw(RawInput { events: vec![Event::PointerGone], hovered_files: hovered, ..Default::default() });
    assert!(has_text(&flat(&out.shapes), "Drop to use this image"));
    assert!(!has_text(&flat(&out.shapes), "Drop to import"));

    let count = layers(&u);
    drop_png(&mut u, None, png(2));
    let after = top_image(&u, id, 1);
    assert_ne!(after.image, before.image, "a new image");
    assert_eq!(after.scale_mode, ImageScaleMode::Fit, "the fill mode stays");
    assert_eq!(layers(&u), count, "no new layer");
    assert_eq!(u.app.ui.picker, Some(target), "the picker stays open");
    u.app.session.undo().unwrap();
    assert_eq!(top_image(&u, id, 1).image, before.image, "one undo step");
}

#[test]
fn choosing_image_shows_the_placeholder_until_a_file_arrives() {
    let (mut u, id) = layer(false);
    let target = open_picker(&mut u, id, 0);
    assert!(!has_text(&flat(&u.frame_output(vec![]).shapes), "Upload from computer"), "a solid paint has no well");
    let fills = |u: &Ui| u.app.session.doc().unwrap().node(id).unwrap().fills.clone();
    let before = fills(&u);
    // The Image tab, as its click does: nothing changes yet, and no dialog opens.
    set_image_pending(&u.ctx, Some(&target));
    assert!(has_text(&flat(&u.frame_output(vec![]).shapes), "Upload from computer"));
    assert_eq!(fills(&u), before);
    // A drop fills the placeholder: an image filling the layer, and the placeholder is done.
    drop_png(&mut u, None, png(3));
    assert_eq!(top_image(&u, id, 0).scale_mode, ImageScaleMode::Fill);
    u.frame(vec![]);
    assert!(!super::image_pending(&u.ctx, &target));
}

#[test]
fn a_drop_goes_to_the_canvas_when_the_picker_shows_no_image_or_the_pointer_is_elsewhere() {
    // A solid paint's picker takes nothing.
    let (mut u, id) = layer(false);
    open_picker(&mut u, id, 0);
    let count = layers(&u);
    drop_png(&mut u, None, png(4));
    assert_eq!(layers(&u), count + 1, "imported to the canvas");
    // Over the canvas, with the picker elsewhere: the canvas too.
    let (mut u, id) = layer(true);
    open_picker(&mut u, id, 1);
    let before = top_image(&u, id, 1).image;
    let count = layers(&u);
    let picker = u.ctx.memory(|m| m.area_rect(window_id())).unwrap();
    let canvas = u.app.canvas.rect;
    let at = Pos2::new(canvas.min.x + 20.0, canvas.min.y + 20.0);
    assert!(!picker.contains(at));
    drop_png(&mut u, Some(at), png(5));
    assert_eq!(layers(&u), count + 1);
    assert_eq!(top_image(&u, id, 1).image, before);
}

#[test]
fn a_csv_dropped_while_the_picker_shows_an_image_becomes_a_table_on_the_board() {
    let mut s = Session::new();
    s.execute("file.newBoard", &json!({})).unwrap();
    let (mut u, id) = layer_in(s, true);
    open_picker(&mut u, id, 1);
    let (before, count) = (top_image(&u, id, 1).image, layers(&u));
    // No pointer position: the picker would take a picture, but not a CSV.
    drop_file(&mut u, None, "people.csv", b"name,role\nAda,lead\n".to_vec());
    assert_eq!(top_image(&u, id, 1).image, before, "the image stays");
    assert_eq!(layers(&u), count + 1, "the table is on the board");
}

/// What the platform's picker does with Upload from computer, counting the times it is asked.
struct Picker {
    asked: Arc<AtomicUsize>,
    /// The browser: a name and contents; the desktop: a path. `None`: cancelled.
    file: Option<(PathBuf, Vec<u8>)>,
    browser: bool,
}

impl crate::Services for Picker {
    fn pick_open(&mut self, _title: &str, exts: &[&str]) -> DialogFuture {
        assert!(!self.browser, "a platform that picks contents is never asked for a path");
        assert!(exts.contains(&"png"), "{exts:?}");
        self.asked.fetch_add(1, Ordering::SeqCst);
        let path = self.file.as_ref().map(|f| f.0.clone());
        Box::pin(std::future::ready(path))
    }

    fn pick_open_contents(&mut self, _title: &str, exts: &[&str]) -> Option<ContentsFuture> {
        if !self.browser {
            return None;
        }
        assert!(exts.contains(&"png"), "{exts:?}");
        self.asked.fetch_add(1, Ordering::SeqCst);
        let file = self.file.as_ref().map(|(p, bytes)| Ok((p.to_string_lossy().into_owned(), bytes.clone())));
        Some(Box::pin(std::future::ready(file)))
    }
}

/// Put the picker in `u` that answers with `bytes` (`None`: cancelled), as the desktop or the
/// browser does; returns how many times it has been asked.
fn fake_picker(u: &mut Ui, bytes: Option<Vec<u8>>, browser: bool, dir: &Path) -> Arc<AtomicUsize> {
    let asked = Arc::new(AtomicUsize::new(0));
    let file = bytes.map(|b| {
        let path = dir.join("picked.png");
        std::fs::write(&path, &b).unwrap();
        (path, b)
    });
    u.app.services = Box::new(Picker { asked: asked.clone(), file, browser });
    asked
}

fn press(u: &mut Ui, at: Pos2) {
    click_button(u, at, egui::PointerButton::Primary);
}

fn click_button(u: &mut Ui, at: Pos2, button: egui::PointerButton) {
    u.frame(vec![Event::PointerMoved(at)]);
    u.frame(vec![Event::PointerMoved(at)]);
    for pressed in [true, false] {
        u.frame(vec![Event::PointerButton { pos: at, button, pressed, modifiers: egui::Modifiers::NONE }]);
    }
    for _ in 0..4 {
        u.frame(vec![]);
    }
}

/// Click the picker's Image tab.
fn click_image_tab(u: &mut Ui) {
    let at = crate::panel_width_tests::control(u, egui::accesskit::Role::Button, "Image").expect("the Image tab");
    press(u, at);
}

fn click_upload(u: &mut Ui) {
    let at = text_center(&flat(&u.frame_output(vec![]).shapes), "Upload from computer");
    press(u, at);
}

#[test]
fn double_click_resets_only_the_selected_image_adjustment() {
    let (mut u, id) = layer(true);
    u.app.session.execute("image.adjust", &json!({"ids": [id], "filters": {"exposure": 0.4, "contrast": 0.7}})).unwrap();
    open_picker(&mut u, id, 1);
    let shapes = flat(&u.frame_output(vec![]).shapes);
    let track = text_center(&shapes, "Contrast") + egui::vec2(90.0, 0.0);
    let adjusted = top_image(&u, id, 1).filters;
    let depth = u.app.session.undo_depth().0;
    press(&mut u, track);
    assert_ne!(top_image(&u, id, 1).filters.contrast, adjusted.contrast);
    press(&mut u, track);
    assert_eq!(top_image(&u, id, 1).filters, figcraft_color::ImageFilters { contrast: 0.0, ..adjusted });
    assert_eq!(u.app.session.undo_depth().0, depth + 1);
    u.app.session.undo().unwrap();
    assert_eq!(top_image(&u, id, 1).filters, adjusted);
}

#[test]
fn double_click_on_neutral_exposure_preserves_the_fill_style_and_history() {
    let (mut u, id) = layer(true);
    let style = u.app.session.execute("style.create", &json!({"type": "paint", "name": "Image", "from": id})).unwrap();
    open_picker(&mut u, id, 1);
    let track = text_center(&flat(&u.frame_output(vec![]).shapes), "Exposure") + egui::vec2(90.0, 0.0);
    let depth = u.app.session.undo_depth();
    let repeat = u.app.session.last_command.clone();
    press(&mut u, track);
    assert_ne!(top_image(&u, id, 1).filters.exposure, 0.0);
    press(&mut u, track);
    assert_eq!(top_image(&u, id, 1).filters.exposure, 0.0);
    assert_eq!(u.app.session.doc().unwrap().node(id).unwrap().styles.fill.as_deref(), Some(style["id"].as_str().unwrap()));
    assert_eq!(u.app.session.undo_depth(), depth);
    assert_eq!(u.app.session.last_command, repeat);
    u.app.session.execute("edit.repeat", &json!({})).unwrap();
    assert_eq!(top_image(&u, id, 1).filters.exposure, 0.0);
}

#[test]
fn resetting_a_text_ranges_image_adjustment_preserves_typing() {
    use figcraft_engine::textedit;
    let mut s = Session::new();
    let paint = fit_image(&mut s);
    let text = crate::present_tests::id(&s.execute("text.create", &json!({"text": "Hi", "x": 0, "y": 0})).unwrap());
    s.execute("text.style", &json!({"id": text, "start": 0, "end": 2, "textFills": [paint]})).unwrap();
    textedit::begin(&mut s, text, Some(2), false).unwrap();
    textedit::insert(&mut s, "!").unwrap();
    textedit::set_caret(&mut s, 1, true).unwrap();
    let target = PickerTarget::TextRange { id: text, start: 1, end: 3 };
    let mut u = Ui::new(s);
    open(&mut u, &target);
    let track = text_center(&flat(&u.frame_output(vec![]).shapes), "Tint") + egui::vec2(90.0, 0.0);
    let tint = |u: &Ui| image_of(super::current_paint(&u.app, &target)).filters.tint;
    let before = tint(&u);
    press(&mut u, track);
    press(&mut u, track);
    assert_eq!(textedit::selected_text(&u.app.session).as_deref(), Some("i!"));
    assert_eq!(tint(&u), 0.0);
    assert_eq!(u.app.session.ds().unwrap().interaction.as_ref().unwrap().label, "Edit text");
    u.app.session.undo().unwrap();
    assert_eq!(tint(&u), before);
    assert_eq!(u.app.session.doc().unwrap().node(text).unwrap().kind.text().unwrap().characters, "Hi!");

    // Typing after a single click keeps the track edit as a separate undo step.
    textedit::begin(&mut u.app.session, text, Some(3), false).unwrap();
    textedit::set_caret(&mut u.app.session, 1, true).unwrap();
    press(&mut u, track);
    let clicked = tint(&u);
    assert_ne!(clicked, before);
    textedit::insert(&mut u.app.session, "ey").unwrap();
    textedit::end(&mut u.app.session).unwrap();
    u.app.session.undo().unwrap();
    assert_eq!(tint(&u), clicked);
    assert_eq!(u.app.session.doc().unwrap().node(text).unwrap().kind.text().unwrap().characters, "Hi!");
}

#[test]
fn double_click_in_one_input_batch_resets_only_contrast_in_one_undo_step() {
    let (mut u, id) = layer(true);
    u.app.session.execute("image.adjust", &json!({"ids": [id], "filters": {"exposure": 0.4, "contrast": 0.7}})).unwrap();
    open_picker(&mut u, id, 1);
    let track = text_center(&flat(&u.frame_output(vec![]).shapes), "Contrast") + egui::vec2(90.0, 0.0);
    u.frame(vec![Event::PointerMoved(track)]);
    let before = top_image(&u, id, 1).filters;
    let depth = u.app.session.undo_depth().0;
    let button = |pressed| Event::PointerButton { pos: track, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    u.frame(vec![button(true), button(false), button(true), button(false)]);
    // The runtime holds events after each press for the next repaint.
    u.frame(vec![]);
    u.frame(vec![]);
    assert_eq!(top_image(&u, id, 1).filters, figcraft_color::ImageFilters { contrast: 0.0, ..before });
    assert_eq!(u.app.session.undo_depth().0, depth + 1);
    u.app.session.undo().unwrap();
    assert_eq!(top_image(&u, id, 1).filters, before);
}

#[test]
fn double_click_on_contrast_after_an_exposure_click_resets_contrast_in_one_step() {
    let (mut u, id) = layer(true);
    u.app.session.execute("image.adjust", &json!({"ids": [id], "filters": {"contrast": 0.7}})).unwrap();
    open_picker(&mut u, id, 1);
    let shapes = flat(&u.frame_output(vec![]).shapes);
    let track = |label| text_center(&shapes, label) + egui::vec2(90.0, 0.0);
    press(&mut u, track("Exposure"));
    let before = top_image(&u, id, 1).filters;
    press(&mut u, track("Contrast"));
    assert_ne!(top_image(&u, id, 1).filters.contrast, before.contrast);
    press(&mut u, track("Contrast"));
    assert_eq!(top_image(&u, id, 1).filters, figcraft_color::ImageFilters { contrast: 0.0, ..before });
    u.app.session.undo().unwrap();
    assert_eq!(top_image(&u, id, 1).filters, before);
}

#[test]
fn right_then_left_click_on_an_adjustment_is_a_single_track_edit() {
    let (mut u, id) = layer(true);
    open_picker(&mut u, id, 1);
    let track = text_center(&flat(&u.frame_output(vec![]).shapes), "Exposure") + egui::vec2(90.0, 0.0);
    let before = top_image(&u, id, 1).filters;
    click_button(&mut u, track, egui::PointerButton::Secondary);
    press(&mut u, track);
    assert_ne!(top_image(&u, id, 1).filters.exposure, 0.0);
    u.app.session.undo().unwrap();
    assert_eq!(top_image(&u, id, 1).filters, before);
}

#[test]
fn quick_clicks_on_different_adjustments_commit_independently() {
    let (mut u, id) = layer(true);
    open_picker(&mut u, id, 1);
    let shapes = flat(&u.frame_output(vec![]).shapes);
    let track = |label| text_center(&shapes, label) + egui::vec2(90.0, 0.0);
    let exposure = track("Exposure");
    let contrast = track("Contrast");
    // Put both rows within egui's double-click distance.
    u.ctx.memory_mut(|m| m.options.input_options.max_click_dist = exposure.distance(contrast) + 1.0);
    let depth = u.app.session.undo_depth().0;
    press(&mut u, exposure);
    let first = top_image(&u, id, 1).filters;
    press(&mut u, contrast);
    assert_ne!(top_image(&u, id, 1).filters.contrast, first.contrast);
    u.advance_clock(2.0);
    u.frame(vec![]);
    assert_eq!(u.app.session.undo_depth().0, depth + 2);
    u.app.session.undo().unwrap();
    assert_eq!(top_image(&u, id, 1).filters, first);
}

#[test]
fn fast_slider_drag_commits_the_release_position_in_one_undo_step() {
    let (mut u, id) = layer(true);
    open_picker(&mut u, id, 1);
    let track = text_center(&flat(&u.frame_output(vec![]).shapes), "Exposure") + egui::vec2(90.0, 0.0);
    let end = egui::pos2(u.ctx.memory(|m| m.area_rect(window_id())).unwrap().right(), track.y);
    let before = top_image(&u, id, 1).filters;
    let depth = u.app.session.undo_depth().0;
    let button = |pos, pressed| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    u.frame(vec![Event::PointerMoved(track), button(track, true)]);
    u.frame(vec![Event::PointerMoved(end), button(end, false)]);
    assert_eq!(top_image(&u, id, 1).filters.exposure, 1.0);
    assert_eq!(u.app.session.undo_depth().0, depth + 1);
    u.app.session.undo().unwrap();
    assert_eq!(top_image(&u, id, 1).filters, before);
}

#[test]
fn dragging_after_a_track_click_keeps_two_undo_steps() {
    let (mut u, id) = layer(true);
    open_picker(&mut u, id, 1);
    let track = text_center(&flat(&u.frame_output(vec![]).shapes), "Exposure") + egui::vec2(90.0, 0.0);
    let before = top_image(&u, id, 1).filters;
    press(&mut u, track);
    let clicked = top_image(&u, id, 1).filters;
    let end = track + egui::vec2(20.0, 0.0);
    let button = |pos, pressed| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    u.frame(vec![button(track, true)]);
    u.frame(vec![Event::PointerMoved(end)]);
    u.frame(vec![button(end, false)]);
    assert_ne!(top_image(&u, id, 1).filters.exposure, clicked.exposure);
    u.app.session.undo().unwrap();
    assert_eq!(top_image(&u, id, 1).filters, clicked);
    u.app.session.undo().unwrap();
    assert_eq!(top_image(&u, id, 1).filters, before);
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("figcraft-upload-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The Image tab opens nothing; its button asks the platform, and the file becomes the paint.
#[test]
fn upload_from_computer_fills_the_placeholder_on_the_desktop_and_in_the_browser() {
    for browser in [false, true] {
        let dir = temp_dir(&format!("placeholder-{browser}"));
        let (mut u, id) = layer(false);
        open_picker(&mut u, id, 0);
        let asked = fake_picker(&mut u, Some(png(6)), browser, &dir);
        click_image_tab(&mut u);
        assert_eq!(asked.load(Ordering::SeqCst), 0, "the tab opens no dialog");
        click_upload(&mut u);
        assert_eq!(asked.load(Ordering::SeqCst), 1, "the button asks the platform once");
        assert_eq!(top_image(&u, id, 0).scale_mode, ImageScaleMode::Fill, "browser: {browser}");
        assert!(u.app.ui.last_error.is_none(), "{:?}", u.app.ui.last_error);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Upload on an existing image replaces it and keeps its fill mode and crop, one undo step.
#[test]
fn upload_from_computer_replaces_an_image_keeping_its_fill_mode_and_crop() {
    for browser in [false, true] {
        let dir = temp_dir(&format!("replace-{browser}"));
        let (mut u, id) = layer(true);
        u.app.session.execute("image.crop", &json!({"ids": [id], "index": 1})).unwrap();
        let target = PickerTarget::Paint { fills: true, index: 1, ids: vec![id] };
        u.app.ui.picker = Some(target);
        for _ in 0..4 {
            u.frame(vec![]);
        }
        let before = top_image(&u, id, 1);
        assert_eq!(before.scale_mode, ImageScaleMode::Crop);
        let (asked, steps) = (fake_picker(&mut u, Some(png(7)), browser, &dir), u.app.session.undo_depth().0);
        click_upload(&mut u);
        assert_eq!(asked.load(Ordering::SeqCst), 1);
        let after = top_image(&u, id, 1);
        assert_ne!(after.image, before.image, "browser: {browser}");
        assert_eq!((after.scale_mode, after.crop), (ImageScaleMode::Crop, before.crop));
        assert_eq!(u.app.session.undo_depth().0, steps + 1, "one undo step");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Cancelling the picker changes nothing: no paint, no undo step, and the placeholder stays.
#[test]
fn cancelling_the_upload_changes_nothing() {
    let dir = temp_dir("cancel");
    for browser in [false, true] {
        let (mut u, id) = layer(false);
        open_picker(&mut u, id, 0);
        let asked = fake_picker(&mut u, None, browser, &dir);
        let fills = |u: &Ui| u.app.session.doc().unwrap().node(id).unwrap().fills.clone();
        let (before, steps) = (fills(&u), u.app.session.undo_depth());
        click_image_tab(&mut u);
        click_upload(&mut u);
        assert_eq!(asked.load(Ordering::SeqCst), 1);
        assert_eq!(fills(&u), before, "browser: {browser}");
        assert_eq!(u.app.session.undo_depth(), steps);
        assert!(has_text(&flat(&u.frame_output(vec![]).shapes), "Upload from computer"), "the placeholder stays");

        let (mut u, id) = layer(true);
        open_picker(&mut u, id, 1);
        fake_picker(&mut u, None, browser, &dir);
        let (before, steps) = (top_image(&u, id, 1), u.app.session.undo_depth());
        click_upload(&mut u);
        assert_eq!(top_image(&u, id, 1), before);
        assert_eq!(u.app.session.undo_depth(), steps);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A region of a vector selected in edit mode (#1875): Upload from computer puts the image in the
/// region's own fill the picker shows, the layer's fills untouched; a file dropped on the picker
/// isn't taken for a region's paint (it goes to the canvas, as without the picker).
#[test]
fn upload_from_computer_on_a_regions_fill_puts_the_image_in_the_region() {
    let dir = temp_dir("region");
    let mut s = Session::new();
    let id = crate::region_fill_rows_tests::two_region_vector(&mut s);
    s.execute("vector.edit.begin", &json!({"id": id.0})).unwrap();
    s.execute("vector.edit.select", &json!({"regions": [1]})).unwrap();
    s.execute("fill.set", &json!({"ids": [id.0], "color": "#FF0000"})).unwrap();
    let layer_fills = s.doc().unwrap().node(id).unwrap().fills.clone();
    let mut u = Ui::new(s);
    open_picker(&mut u, id, 0);
    let asked = fake_picker(&mut u, Some(png(5)), false, &dir);
    click_image_tab(&mut u);
    assert!(super::image_drop_target(&u.app, &u.ctx).is_none(), "a drop isn't taken for a region's paint");
    click_upload(&mut u);
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    let doc = u.app.session.doc().unwrap();
    let n = doc.node(id).unwrap();
    assert_eq!(n.fills, layer_fills, "the layer's fills are untouched");
    let figcraft_doc::NodeKind::Vector { network } = &n.kind else { panic!("not a vector") };
    let region = network.regions[1].fills.clone().unwrap();
    assert!(matches!(region.last().map(|p| &p.kind), Some(PaintKind::Image(_))), "{region:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// An image paint in Fit mode with an adjustment, its image held by `s`'s document.
fn fit_image(s: &mut Session) -> figcraft_color::Paint {
    let r = s.execute("shape.rectangle", &json!({"x": 0, "y": 400, "width": 20, "height": 20})).unwrap();
    let id = crate::present_tests::id(&r);
    let data = base64::engine::general_purpose::STANDARD.encode(png(1));
    s.execute("image.place", &json!({"data": data, "target": id, "mode": "fit"})).unwrap();
    s.execute("image.adjust", &json!({"ids": [id], "filters": {"tint": 0.5}})).unwrap();
    let mut fills = s.doc().unwrap().node(id).unwrap().fills.clone();
    fills.pop().unwrap()
}

fn image_of(paint: Option<figcraft_color::Paint>) -> figcraft_color::ImagePaint {
    match paint.map(|p| p.kind) {
        Some(PaintKind::Image(img)) => img,
        other => panic!("not an image: {other:?}"),
    }
}

/// Whether the open picker shows the well's asset preview: a textured mesh inside it (the
/// checkers, swatches and icons are drawn untextured).
fn shows_preview(u: &mut Ui) -> bool {
    let shapes = flat(&u.frame_output(vec![]).shapes);
    let Some(picker) = u.ctx.memory(|m| m.area_rect(window_id())) else { return false };
    shapes.iter().any(|s| match s {
        egui::Shape::Mesh(m) => m.texture_id != egui::TextureId::default() && picker.contains_rect(m.calc_bounds()),
        _ => false,
    })
}

fn open(u: &mut Ui, target: &PickerTarget) {
    u.app.ui.picker = Some(target.clone());
    for _ in 0..4 {
        u.frame(vec![]);
    }
}

/// The open picker on `target`'s solid paint: choosing Image shows the placeholder (Upload from
/// computer, no preview) and changes nothing; a file dropped on it becomes the paint, filling,
/// and the well previews it, with the picker still open.
fn placeholder_fills(u: &mut Ui, target: &PickerTarget, read: &impl Fn(&Ui) -> Option<figcraft_color::Paint>) {
    let before = read(u);
    assert!(matches!(before.as_ref().map(|p| &p.kind), Some(PaintKind::Solid { .. })), "{target:?}: {before:?}");
    assert!(!has_text(&flat(&u.frame_output(vec![]).shapes), "Upload from computer"), "{target:?}: a solid paint has no well");
    click_image_tab(u);
    assert!(has_text(&flat(&u.frame_output(vec![]).shapes), "Upload from computer"), "{target:?}: the placeholder");
    assert!(!shows_preview(u), "{target:?}: no preview until there is a file");
    assert_eq!(read(u), before, "{target:?}: nothing changes yet");
    // A file dragged over the picker where it is now (it can move as its content changes).
    let picker = u.ctx.memory(|m| m.area_rect(window_id())).unwrap();
    u.frame(vec![Event::PointerMoved(picker.center())]);
    assert!(super::image_drop_target(&u.app, &u.ctx).is_some(), "{target:?}: the placeholder takes a drop");
    drop_png(u, None, png(3));
    assert_eq!(image_of(read(u)).scale_mode, ImageScaleMode::Fill, "{target:?}: the image fills");
    assert!(shows_preview(u), "{target:?}: the well previews the image");
    assert_eq!(u.app.ui.picker.as_ref(), Some(target), "{target:?}: the picker stays open");
}

/// The picker for `target` shows the image well like a layer's: its asset preview, and a file
/// dropped on it replaces the image keeping the fill mode and adjustments, as one undo step, with
/// the picker still open; and Upload from computer does the same.
fn image_well_replaces(name: &str, u: &mut Ui, target: PickerTarget, read: impl Fn(&Ui) -> Option<figcraft_color::Paint>) {
    open(u, &target);
    let before = image_of(read(u));
    assert_eq!(before.scale_mode, ImageScaleMode::Fit);
    assert!(has_text(&flat(&u.frame_output(vec![]).shapes), "Upload from computer"), "{target:?}: the well shows");
    assert!(shows_preview(u), "{target:?}: the asset preview");
    let (count, steps) = (layers(u), u.app.session.undo_depth().0);
    drop_png(u, None, png(2));
    let dropped = image_of(read(u));
    assert_ne!(dropped.image, before.image, "{target:?}: a new image");
    assert_eq!((dropped.scale_mode, dropped.filters), (before.scale_mode, before.filters), "{target:?}: its settings stay");
    assert_eq!(layers(u), count, "{target:?}: no new layer");
    assert_eq!(u.app.session.undo_depth().0, steps + 1, "{target:?}: one undo step");
    assert_eq!(u.app.ui.picker, Some(target.clone()), "the picker stays open");

    let dir = temp_dir(name);
    let asked = fake_picker(u, Some(png(8)), false, &dir);
    click_upload(u);
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    let uploaded = image_of(read(u));
    assert_ne!(uploaded.image, dropped.image, "{target:?}: uploaded");
    assert_eq!((uploaded.scale_mode, uploaded.filters), (before.scale_mode, before.filters));
    assert!(u.app.ui.last_error.is_none(), "{:?}", u.app.ui.last_error);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_text_ranges_image_tab_fills_its_placeholder_and_replaces_the_image() {
    let mut s = Session::new();
    let text = NodeId(s.execute("text.create", &json!({"text": "Hello", "x": 0, "y": 0})).unwrap()["id"].as_u64().unwrap());
    s.execute("text.style", &json!({"id": text, "start": 0, "end": 3, "textFills": ["#3366ff"]})).unwrap();
    s.execute("select.set", &json!({"ids": [text]})).unwrap();
    let mut u = Ui::new(s);
    let target = PickerTarget::TextRange { id: text, start: 0, end: 3 };
    let read = move |u: &Ui| super::range_fills(u.app.session.doc().unwrap(), text, 0).and_then(|f| f.into_iter().next());
    open(&mut u, &target);
    placeholder_fills(&mut u, &target, &read);
    let rest = super::range_fills(u.app.session.doc().unwrap(), text, 4).unwrap_or_default();
    assert!(!rest.iter().any(|p| matches!(p.kind, PaintKind::Image(_))), "only the range: {rest:?}");
    let paint = fit_image(&mut u.app.session);
    u.app.session.execute("text.style", &json!({"id": text, "start": 0, "end": 3, "textFills": [paint]})).unwrap();
    u.app.session.execute("select.set", &json!({"ids": [text]})).unwrap();
    image_well_replaces("text-range", &mut u, target, read);
}

#[test]
fn a_paint_styles_image_tab_fills_its_placeholder_and_replaces_the_image() {
    let mut s = Session::new();
    let style =
        s.execute("style.create", &json!({"type": "paint", "name": "Photo", "value": ["#3366ff"]})).unwrap()["id"].as_str().unwrap().to_string();
    let mut u = Ui::new(s);
    let target = PickerTarget::Style { id: style.clone(), index: 0 };
    let key = style.clone();
    let read = move |u: &Ui| super::style_paints(u.app.session.doc().unwrap(), &key).and_then(|p| p.into_iter().next());
    open(&mut u, &target);
    placeholder_fills(&mut u, &target, &read);
    let paint = fit_image(&mut u.app.session);
    u.app.session.execute("style.update", &json!({"style": style, "value": [paint]})).unwrap();
    image_well_replaces("style", &mut u, target, read);
}

/// The middle left of the last text `s` painted.
fn text_left(shapes: &[egui::Shape], s: &str) -> Option<Pos2> {
    shapes.iter().rev().find_map(|shape| match shape {
        egui::Shape::Text(t) if t.galley.text() == s => Some(Pos2::new(t.pos.x, t.pos.y + t.galley.size().y / 2.0)),
        _ => None,
    })
}

/// A Selection colors row of two differently coloured layers: its swatch opens the picker, whose
/// Image tab shows the placeholder a file fills; from then on the row's slot holds an image the
/// well previews and replaces like a layer's.
#[test]
fn a_selection_colors_rows_image_tab_fills_its_placeholder_and_replaces_the_image() {
    let (mut u, green) = layer(false);
    let r = u.app.session.execute("shape.rectangle", &json!({"x": 300, "y": 100, "width": 80, "height": 80, "props": {"fill": "#ff0000"}})).unwrap();
    let red = crate::present_tests::id(&r);
    u.app.session.execute("select.set", &json!({"ids": [green, red]})).unwrap();
    for _ in 0..4 {
        u.frame(vec![]);
    }
    let shapes = flat(&u.frame_output(vec![]).shapes);
    assert!(has_text(&shapes, "Selection colors"), "the section shows for two colours");
    let hex = text_left(&shapes, "00FF00").expect("the green row");
    // The row's swatch: 16 points wide, 8 left of its hex.
    press(&mut u, Pos2::new(hex.x - 16.0, hex.y));
    let target = u.app.ui.picker.clone().expect("the row's swatch opens the picker");
    let PickerTarget::SelectionColor { targets, .. } = &target else { panic!("a Selection colors picker: {target:?}") };
    assert_eq!(targets.iter().map(|t| t.id).collect::<Vec<_>>(), [green]);
    let targets = targets.clone();
    let read = move |u: &Ui| u.app.session.doc().unwrap().node(green).unwrap().fills.first().cloned();
    placeholder_fills(&mut u, &target, &read);
    assert!(matches!(u.app.session.doc().unwrap().node(red).unwrap().fills[0].kind, PaintKind::Solid { .. }), "only the row's slots");
    // Its settings, as the picker's own controls would change them, stay with the next image.
    let mut fills = u.app.session.doc().unwrap().node(green).unwrap().fills.clone();
    if let PaintKind::Image(img) = &mut fills[0].kind {
        img.scale_mode = ImageScaleMode::Fit;
    }
    u.app.session.execute("selection.setPaint", &json!({"targets": targets, "paint": fills[0]})).unwrap();
    image_well_replaces("selection-colors", &mut u, target, read);
}

#[test]
fn image_adjustment_numeric_field_maps_minus_10_to_plus_10_and_clamps() {
    let (mut u, id) = layer(true);
    open_picker(&mut u, id, 1);
    let field_id = egui::Id::unique(("cp_img_num", "Exposure")).with("field");
    let field_center = u.ctx.read_response(field_id).expect("Exposure numeric field").rect.center();
    let type_and_enter = |u: &mut Ui, s: &str| {
        press(u, field_center);
        u.frame(vec![Event::Text(s.to_string())]);
        u.frame(vec![Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }]);
        u.frame(vec![Event::Key { key: egui::Key::Enter, physical_key: None, pressed: false, repeat: false, modifiers: egui::Modifiers::NONE }]);
        for _ in 0..3 {
            u.frame(vec![]);
        }
    };
    type_and_enter(&mut u, "-4.5");
    assert!((top_image(&u, id, 1).filters.exposure - (-0.45)).abs() < 1e-4);
    assert!(has_text(&flat(&u.frame_output(vec![]).shapes), "-4.5"));
    type_and_enter(&mut u, "4.56");
    assert!((top_image(&u, id, 1).filters.exposure - 0.46).abs() < 1e-4);
    assert!(has_text(&flat(&u.frame_output(vec![]).shapes), "4.6"));
    type_and_enter(&mut u, "15");
    assert!((top_image(&u, id, 1).filters.exposure - 1.0).abs() < 1e-4);
}

#[test]
fn image_adjustment_keyboard_slider_and_fixed_decimal_draft() {
    let (mut u, id) = layer(true);
    u.app.session.execute("select.set", &json!({"ids": [id]})).unwrap();
    open_picker(&mut u, id, 1);

    let key = |u: &mut Ui, k: egui::Key| {
        u.frame(vec![Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }]);
        u.frame(vec![Event::Key { key: k, physical_key: None, pressed: false, repeat: false, modifiers: egui::Modifiers::NONE }]);
        u.frame(vec![]);
    };

    let slider_id = egui::Id::unique(("cp_img_slider", "Exposure"));
    let field_id = egui::Id::unique(("cp_img_num", "Exposure"));
    let field_te_id = field_id.with("te");
    let field_center = u.ctx.read_response(field_id.with("field")).expect("Exposure numeric field").rect.center();

    // Move focus onto the Exposure slider via Shift+Tab from its adjacent numeric field and send
    // ArrowRight on the immediate next frame (zero idle frames) before any focus-lock frame elapses.
    let transform_before = u.app.session.doc().unwrap().node(id).unwrap().transform;
    u.ctx.memory_mut(|m| m.request_focus(field_id.with("field")));
    u.frame(vec![]);
    u.frame(vec![Event::Key { key: egui::Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::SHIFT }]);
    assert_eq!(u.ctx.memory(|m| m.focused()), Some(slider_id), "Shift+Tab from the Exposure field should focus the Exposure slider");
    u.frame(vec![
        Event::Key { key: egui::Key::Tab, physical_key: None, pressed: false, repeat: false, modifiers: egui::Modifiers::SHIFT },
        Event::Key { key: egui::Key::ArrowRight, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE },
    ]);
    u.frame(vec![Event::Key { key: egui::Key::ArrowRight, physical_key: None, pressed: false, repeat: false, modifiers: egui::Modifiers::NONE }]);
    assert_eq!(u.ctx.memory(|m| m.focused()), Some(slider_id), "immediate ArrowRight after Shift+Tab must keep focus on the slider");
    assert!((top_image(&u, id, 1).filters.exposure - 0.01).abs() < 1e-4);
    assert_eq!(u.app.session.doc().unwrap().node(id).unwrap().transform, transform_before, "immediate ArrowRight must not nudge canvas selection");

    // Repeated arrow keys adjust the slider, keep focus on it, and never nudge the canvas selection.
    key(&mut u, egui::Key::ArrowRight);
    assert_eq!(u.ctx.memory(|m| m.focused()), Some(slider_id), "repeated ArrowRight must stay on the slider");
    assert!((top_image(&u, id, 1).filters.exposure - 0.02).abs() < 1e-4);

    key(&mut u, egui::Key::ArrowDown);
    assert_eq!(u.ctx.memory(|m| m.focused()), Some(slider_id), "ArrowDown must not move focus to the next adjustment");
    assert!((top_image(&u, id, 1).filters.exposure - 0.01).abs() < 1e-4);

    assert_eq!(u.app.session.doc().unwrap().node(id).unwrap().transform, transform_before, "slider arrow keys must not nudge canvas selection");

    // Fixed-decimal adoption: arrow-stepping an active draft keeps focus and preserves one-decimal
    // formatting across non-zero tenths, `.0`, zero (`0.0`), and both endpoints (`-10.0` / `10.0`).
    let step_draft = |u: &mut Ui, draft: &str, k: egui::Key, expected_val: f32, expected_text: &str| {
        press(u, field_center);
        u.frame(vec![Event::Text(draft.to_string())]);
        key(u, k);
        u.frame(vec![]);
        assert_eq!(u.ctx.memory(|m| m.focused()), Some(field_te_id), "active numeric edit should stay focused for {draft} -> {expected_text}");
        assert!(
            (top_image(u, id, 1).filters.exposure - expected_val).abs() < 1e-4,
            "expected exposure {expected_val} for {draft}, got {}",
            top_image(u, id, 1).filters.exposure
        );
        assert!(has_text(&flat(&u.frame_output(vec![]).shapes), expected_text), "adopted active draft should display {expected_text} for {draft}");
    };

    step_draft(&mut u, "0.95", egui::Key::ArrowUp, 0.11, "1.1");
    key(&mut u, egui::Key::ArrowDown);
    u.frame(vec![]);
    assert_eq!(u.ctx.memory(|m| m.focused()), Some(field_te_id), "active numeric edit should remain focused when stepping to 1.0");
    assert!((top_image(&u, id, 1).filters.exposure - 0.1).abs() < 1e-4);
    assert!(has_text(&flat(&u.frame_output(vec![]).shapes), "1.0"), "adopted active draft should keep trailing .0");

    step_draft(&mut u, "0.1", egui::Key::ArrowDown, 0.0, "0.0");
    step_draft(&mut u, "9.9", egui::Key::ArrowUp, 1.0, "10.0");
    key(&mut u, egui::Key::ArrowUp);
    u.frame(vec![]);
    assert_eq!(u.ctx.memory(|m| m.focused()), Some(field_te_id), "clamping at +10.0 must keep focus");
    assert!((top_image(&u, id, 1).filters.exposure - 1.0).abs() < 1e-4);
    assert!(has_text(&flat(&u.frame_output(vec![]).shapes), "10.0"), "clamped upper endpoint should display 10.0");

    step_draft(&mut u, "-9.9", egui::Key::ArrowDown, -1.0, "-10.0");
    key(&mut u, egui::Key::ArrowDown);
    u.frame(vec![]);
    assert_eq!(u.ctx.memory(|m| m.focused()), Some(field_te_id), "clamping at -10.0 must keep focus");
    assert!((top_image(&u, id, 1).filters.exposure - (-1.0)).abs() < 1e-4);
    assert!(has_text(&flat(&u.frame_output(vec![]).shapes), "-10.0"), "clamped lower endpoint should display -10.0");

    // Decimal-comma locale ("de"): fixed-decimal draft adoption formats and parses with `,`.
    let _de = crate::i18n::scoped_test_language("de");
    for _ in 0..2 {
        u.frame(vec![]);
    }
    step_draft(&mut u, "0,95", egui::Key::ArrowUp, 0.11, "1,1");
    key(&mut u, egui::Key::ArrowDown);
    u.frame(vec![]);
    assert_eq!(u.ctx.memory(|m| m.focused()), Some(field_te_id), "de locale should keep focus when stepping to 1,0");
    assert!((top_image(&u, id, 1).filters.exposure - 0.1).abs() < 1e-4);
    assert!(has_text(&flat(&u.frame_output(vec![]).shapes), "1,0"), "de locale should keep trailing ,0");
    step_draft(&mut u, "0,1", egui::Key::ArrowDown, 0.0, "0,0");
    step_draft(&mut u, "9,9", egui::Key::ArrowUp, 1.0, "10,0");
    step_draft(&mut u, "-9,9", egui::Key::ArrowDown, -1.0, "-10,0");
}
