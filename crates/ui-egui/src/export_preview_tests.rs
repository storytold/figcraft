//! The Export section's Preview row: a slice paints nothing itself, so its preview must show the
//! page content under it — the same thing exporting the slice writes — and not a blank
//! transparency checkerboard next to a correct export. And its setting rows: a size only for
//! images, and advanced options named as the reference app names them.

use figcraft_doc::{Document, NodeId};
use figcraft_engine::Session;
use serde_json::{Value, json};

use crate::assets_panel::thumbnail_pixmap;

/// Run `commands`, returning the document and the id each one made.
fn doc_after(commands: &[(&str, Value)]) -> (Document, Vec<NodeId>) {
    let mut s = Session::new();
    let ids = commands.iter().map(|(cmd, params)| NodeId(s.execute(cmd, params).unwrap()["id"].as_u64().unwrap())).collect();
    (s.doc().unwrap().clone(), ids)
}

/// Whether the pixmap paints anything (any pixel not fully transparent).
fn paints(pix: &figcraft_render::Pixmap) -> bool {
    figcraft_render::to_rgba8(pix).as_chunks::<4>().0.iter().any(|p| p.get(3).copied().unwrap_or(0) > 0)
}

#[test]
fn a_slice_previews_the_content_under_it() {
    let (doc, ids) = doc_after(&[
        ("shape.rectangle", json!({"x": 0, "y": 0, "width": 200, "height": 100})),
        ("node.create", json!({"type": "slice", "x": 0, "y": 0, "width": 200, "height": 100})),
    ]);
    let slice = ids[1];
    let pix = thumbnail_pixmap(&doc, slice, 200.0).expect("the slice previews");
    assert_eq!([pix.width(), pix.height()], [200, 100], "the slice's area, not an empty node");
    assert!(paints(&pix), "the rectangle under the slice shows");
}

/// The preview follows the slice's first export setting: with Ignore overlapping layers (contents
/// only) on, a slice in a frame shows only the frame's content, as its export does.
#[test]
fn a_slice_in_a_frame_previews_only_the_frame() {
    let mut s = Session::new();
    let new = |s: &mut Session, p: Value| NodeId(s.execute("node.create", &p).unwrap()["id"].as_u64().unwrap());
    let f = new(&mut s, json!({"type": "frame", "x": 0, "y": 0, "width": 200, "height": 100, "props": {"fills": []}}));
    let slice = new(&mut s, json!({"type": "slice", "x": 0, "y": 0, "width": 200, "height": 100, "parent": f}));
    new(&mut s, json!({"type": "rectangle", "x": 0, "y": 0, "width": 200, "height": 100}));
    let pix = thumbnail_pixmap(s.doc().unwrap(), slice, 200.0).expect("the slice previews");
    assert_eq!([pix.width(), pix.height()], [200, 100]);
    assert!(!paints(&pix), "the rectangle on the page above the empty frame is left out");
    s.execute("export.add", &json!({"ids": [slice], "setting": {"size": "1x", "contentsOnly": false}})).unwrap();
    let pix = thumbnail_pixmap(s.doc().unwrap(), slice, 200.0).expect("the slice previews");
    assert!(paints(&pix), "with the option off, the rectangle shows");
}

#[test]
fn a_slice_with_nothing_under_it_is_blank() {
    let (doc, ids) = doc_after(&[("node.create", json!({"type": "slice", "x": 0, "y": 0, "width": 200, "height": 100}))]);
    let pix = thumbnail_pixmap(&doc, ids[0], 200.0).expect("the preview still has the slice's area");
    assert_eq!([pix.width(), pix.height()], [200, 100]);
    assert!(!paints(&pix), "nothing under it stays transparent");
}

#[test]
fn other_layers_preview_themselves() {
    let (doc, ids) = doc_after(&[
        ("shape.rectangle", json!({"x": 0, "y": 0, "width": 200, "height": 100})),
        ("node.create", json!({"type": "slice", "x": 0, "y": 0, "width": 200, "height": 100})),
    ]);
    let pix = thumbnail_pixmap(&doc, ids[0], 200.0).expect("the rectangle previews");
    assert_eq!([pix.width(), pix.height()], [200, 100], "the layer's own area");
    assert!(paints(&pix));
}

/// SVG and PDF are vector: their export rows offer no size, which their export ignores (#256).
#[test]
fn export_rows_offer_a_size_for_images_only() {
    let mut s = Session::new();
    let r = crate::present_tests::id(&s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 100, "height": 80})).unwrap());
    s.execute("select.set", &json!({"ids": [r]})).unwrap();
    s.execute("export.add", &json!({"ids": [r]})).unwrap();
    let mut u = crate::layers_drag_tests::Ui::new(s);
    let size_menu = |u: &crate::layers_drag_tests::Ui| u.ctx.read_response(egui::Id::unique(("export_size", 0)).with("menu")).is_some();
    u.frame(vec![]);
    assert!(size_menu(&u), "PNG has sizes");
    for format in ["svg", "pdf", "xml"] {
        u.app.run("export.update", json!({"ids": [r], "index": 0, "format": format}));
        u.frame(vec![]);
        u.frame(vec![]);
        assert!(!size_menu(&u), "{format} is vector: no size");
    }
    for format in ["jpg", "webp"] {
        u.app.run("export.update", json!({"ids": [r], "index": 0, "format": format}));
        u.frame(vec![]);
        u.frame(vec![]);
        assert!(size_menu(&u), "{format} has sizes again");
    }
}

/// The text painted this frame, with the centre of each piece.
pub(crate) fn labelled(u: &mut crate::layers_drag_tests::Ui) -> Vec<(String, egui::Pos2)> {
    fn walk(shape: &egui::Shape, out: &mut Vec<(String, egui::Pos2)>) {
        match shape {
            egui::Shape::Text(t) => out.push((t.galley.text().to_string(), t.pos + t.galley.rect.center().to_vec2())),
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
            _ => {}
        }
    }
    u.frame(vec![]);
    let frame = u.frame_output(vec![]);
    let mut out = Vec::new();
    for c in &frame.shapes {
        walk(&c.shape, &mut out);
    }
    out
}

pub(crate) fn click(u: &mut crate::layers_drag_tests::Ui, p: egui::Pos2) {
    u.frame(vec![egui::Event::PointerMoved(p)]);
    u.button(p, true);
    u.button(p, false);
    u.frame(vec![]);
}

/// Android Vector Drawable is in the format dropdown as "XML", and choosing it sets the format.
#[test]
fn the_format_dropdown_offers_android_vector_drawable() {
    assert!(figcraft_doc::ExportFormat::ALL.contains(&figcraft_doc::ExportFormat::VectorDrawable));
    let mut s = Session::new();
    let r = crate::present_tests::id(&s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 100, "height": 80})).unwrap());
    s.execute("select.set", &json!({"ids": [r]})).unwrap();
    s.execute("export.add", &json!({"ids": [r]})).unwrap();
    let mut u = crate::layers_drag_tests::Ui::new(s);
    u.frame(vec![]);
    let nodes = labelled(&mut u);
    let field = nodes.iter().find(|(l, _)| l == "PNG").map(|n| n.1).unwrap_or_else(|| panic!("no PNG dropdown in {nodes:?}"));
    click(&mut u, field);
    let nodes = labelled(&mut u);
    let xml = nodes.iter().find(|(l, _)| l == "XML").map(|n| n.1).unwrap_or_else(|| panic!("no XML row in {nodes:?}"));
    click(&mut u, xml);
    let doc = u.app.session.doc().unwrap();
    assert_eq!(doc.node(r).unwrap().exports[0].format, figcraft_doc::ExportFormat::VectorDrawable);
}

/// The File > Export dialog has an XML preset.
#[test]
fn the_export_dialog_has_an_xml_preset() {
    let mut s = Session::new();
    let r = crate::present_tests::id(&s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 100, "height": 80})).unwrap());
    s.execute("select.set", &json!({"ids": [r]})).unwrap();
    let mut u = crate::layers_drag_tests::Ui::new(s);
    u.frame(vec![]);
    crate::menus::invoke(&mut u.app, "file.export");
    let nodes = labelled(&mut u);
    assert!(nodes.iter().any(|(l, _)| l == "XML"), "no XML preset in {nodes:?}");
}

/// The files a test platform was handed: each one's name and bytes.
type Handed = std::rc::Rc<std::cell::RefCell<Vec<(String, Vec<u8>)>>>;

/// A platform that saves by downloads, keeping each file it is handed.
struct Downloads(Handed);

impl crate::Services for Downloads {
    fn downloads(&self) -> bool {
        true
    }
    fn download(&mut self, name: &str, bytes: &[u8]) -> bool {
        self.0.borrow_mut().push((name.to_string(), bytes.to_vec()));
        true
    }
}

/// On a board in a short window, File > Export scrolls down to the CSV row, which a screen reader
/// finds by its label, and a click on it exports the selected sticky as CSV.
#[test]
fn the_csv_row_is_reachable_in_a_short_window() {
    let mut s = Session::new();
    s.execute("file.newBoard", &json!({})).unwrap();
    s.execute("board.sticky", &json!({"x": 0, "y": 0, "text": "Idea"})).unwrap();
    let mut u = crate::layers_drag_tests::Ui::new(s);
    let files = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    u.app.services = Box::new(Downloads(files.clone()));
    u.screen = egui::vec2(1280.0, 360.0);
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    crate::menus::invoke(&mut u.app, "file.export");
    let label = "Stickies or table as CSV";
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, u.screen);
    let rect = |b: egui::accesskit::Rect| egui::Rect::from_min_max(egui::pos2(b.x0 as f32, b.y0 as f32), egui::pos2(b.x1 as f32, b.y1 as f32));
    // The CSV row, and the dialog's scroll bar: the part of the dialog that shows in the window.
    let row = |u: &mut crate::layers_drag_tests::Ui| {
        u.frame(vec![]);
        let out = u.frame_output(vec![]);
        let nodes: Vec<_> = out.platform_output.accesskit_update.expect("an AccessKit update").nodes.into_iter().map(|(_, n)| n).collect();
        let r = rect(nodes.iter().find(|n| n.label() == Some(label)).and_then(|n| n.bounds()).expect("the CSV row is a named control"));
        let bar = nodes
            .iter()
            .filter(|n| n.role() == egui::accesskit::Role::ScrollBar)
            .filter_map(|n| n.bounds().map(rect))
            .find(|b| b.min.x >= r.min.x - 1.0 && b.max.x <= r.max.x + 1.0)
            .expect("the dialog scrolls in a short window");
        (r, bar)
    };
    let (mut r, mut bar) = row(&mut u);
    assert!(!screen.contains_rect(r), "the dialog is taller than this window, so the row starts below it");
    // The board's own floating bars may cover the lower part of the dialog: the row is reached once
    // it is in the upper half of what shows, where the wheel turns (over the scroll bar's top).
    let reached = |r: egui::Rect, bar: egui::Rect| r.min.y >= bar.min.y && r.max.y <= bar.center().y;
    for _ in 0..60 {
        if reached(r, bar) {
            break;
        }
        let at = egui::pos2(bar.center().x, bar.min.y + 8.0);
        u.frame(vec![egui::Event::PointerMoved(at)]);
        u.frame(vec![
            egui::Event::PointerMoved(at),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                source: egui::MouseWheelSource::Unknown,
                delta: egui::vec2(0.0, -60.0),
                phase: egui::TouchPhase::Move,
                modifiers: Default::default(),
            },
        ]);
        (r, bar) = row(&mut u);
    }
    assert!(reached(r, bar) && screen.contains_rect(r), "scrolling brings the CSV row into view ({r:?}, dialog body {bar:?})");
    click(&mut u, r.center());
    assert!(!u.app.ui.export_preview, "the click chose an export, which closes the dialog");
    let files = files.borrow();
    let [(name, bytes)] = files.as_slice() else { panic!("one file is handed over, not {}", files.len()) };
    assert!(name.ends_with(".csv"), "{name}");
    let text = String::from_utf8_lossy(bytes);
    assert!(text.starts_with("Text,Color,Author,Stamps\r\n") && text.contains("Idea"), "{text:?}");
}

/// On a page with an animation, File > Export offers its timeline as JSON and, on the desktop,
/// as a WebM video.
#[test]
fn the_export_dialog_offers_the_timeline_as_json_and_webm() {
    let mut s = Session::new();
    let r = crate::present_tests::id(&s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 100, "height": 80})).unwrap());
    s.execute("motion.keyframe", &json!({"ids": [r.0], "property": "Opacity", "time": 0, "value": {"Scalar": 0.0}})).unwrap();
    s.execute("motion.keyframe", &json!({"ids": [r.0], "property": "Opacity", "time": 500, "value": {"Scalar": 1.0}})).unwrap();
    let mut u = crate::layers_drag_tests::Ui::new(s);
    u.frame(vec![]);
    crate::menus::invoke(&mut u.app, "file.export");
    let nodes = labelled(&mut u);
    for label in ["Motion timeline as JSON", "Motion timeline as WebM video"] {
        assert!(nodes.iter().any(|(l, _)| l == label), "no {label} in {nodes:?}");
    }
}

/// The advanced options: Ignore overlapping layers (the `contentsOnly` setting), and Include
/// bounding box for text layers only. A setting that already has the bounding box on keeps it, and
/// the option stays so it can be turned off.
#[test]
fn advanced_options_offer_the_bounding_box_for_text_layers() {
    let mut s = Session::new();
    let r = crate::present_tests::id(&s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 100, "height": 80})).unwrap());
    let t = crate::present_tests::id(&s.execute("text.create", &json!({"text": "Hi", "x": 200, "y": 0})).unwrap());
    s.execute("export.add", &json!({"ids": [r]})).unwrap();
    s.execute("export.add", &json!({"ids": [t]})).unwrap();
    let mut u = crate::layers_drag_tests::Ui::new(s);
    let options = |u: &mut crate::layers_drag_tests::Ui, id: NodeId| {
        u.app.run("select.set", json!({"ids": [id]}));
        u.frame(vec![]);
        egui::Popup::open_id(&u.ctx, egui::Id::unique(("export_more", 0)));
        u.frame(vec![]);
        crate::import_report_tests::shown_texts(u.frame_output(vec![]).shapes)
    };
    let shown = options(&mut u, r);
    assert!(shown.iter().any(|s| s == "Ignore overlapping layers"), "the reference app's name: {shown:?}");
    assert!(!shown.iter().any(|s| s == "Contents only"));
    assert!(!shown.iter().any(|s| s == "Include bounding box"), "a rectangle has no bounding box option");
    let shown = options(&mut u, t);
    assert!(shown.iter().any(|s| s == "Include bounding box"), "a text layer has it: {shown:?}");
    u.app.run("export.update", json!({"ids": [r], "index": 0, "includeBoundingBox": true}));
    let shown = options(&mut u, r);
    assert!(shown.iter().any(|s| s == "Include bounding box"), "a rectangle that has it on shows it: {shown:?}");
    assert!(u.app.session.doc().unwrap().node(r).unwrap().exports[0].include_bounding_box, "the setting is kept");
}

/// The advanced options of a PNG, JPG or WebP setting list its color profile: same as the file
/// (naming the document's profile), sRGB or Display P3. SVG, PDF and XML settings list none.
#[test]
fn advanced_options_offer_a_color_profile_for_images() {
    let mut s = Session::new();
    let r = crate::present_tests::id(&s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 100, "height": 80})).unwrap());
    s.execute("export.add", &json!({"ids": [r]})).unwrap();
    s.execute("select.set", &json!({"ids": [r]})).unwrap();
    let mut u = crate::layers_drag_tests::Ui::new(s);
    let options = |u: &mut crate::layers_drag_tests::Ui| {
        u.frame(vec![]);
        egui::Popup::open_id(&u.ctx, egui::Id::unique(("export_more", 0)));
        u.frame(vec![]);
        crate::import_report_tests::shown_texts(u.frame_output(vec![]).shapes)
    };
    for f in ["png", "jpg", "webp"] {
        u.app.run("export.update", json!({"ids": [r], "index": 0, "format": f}));
        let shown = options(&mut u);
        for label in ["Color profile", "Same as file (sRGB)", "sRGB", "Display P3"] {
            assert!(shown.iter().any(|s| s == label), "{f}: no {label:?} in {shown:?}");
        }
    }
    u.app.run("file.colorProfile", json!({"profile": "displayP3"}));
    let shown = options(&mut u);
    assert!(shown.iter().any(|s| s == "Same as file (Display P3)"), "{shown:?}");
    for f in ["svg", "pdf", "xml"] {
        u.app.run("export.update", json!({"ids": [r], "index": 0, "format": f}));
        let shown = options(&mut u);
        assert!(!shown.iter().any(|s| s == "Color profile" || s.starts_with("Same as file")), "{f}: {shown:?}");
    }
}

/// When a slice has two export settings with opposite `contentsOnly`, each setting previews what
/// it actually exports, and the Export panel lets the user switch between them.
#[test]
fn a_slice_previews_each_setting_independently_in_the_panel() {
    let mut s = Session::new();
    let new = |s: &mut Session, p: Value| NodeId(s.execute("node.create", &p).unwrap()["id"].as_u64().unwrap());
    let f = new(&mut s, json!({"type": "frame", "x": 0, "y": 0, "width": 200, "height": 100, "props": {"fills": []}}));
    let slice = new(&mut s, json!({"type": "slice", "x": 0, "y": 0, "width": 200, "height": 100, "parent": f}));
    new(&mut s, json!({"type": "rectangle", "x": 0, "y": 0, "width": 200, "height": 100}));
    s.execute("export.add", &json!({"ids": [slice], "setting": {"size": "1x", "contentsOnly": true}})).unwrap();
    s.execute("export.add", &json!({"ids": [slice], "setting": {"size": "1x", "contentsOnly": false}})).unwrap();
    let doc = s.doc().unwrap();
    let exports = &doc.node(slice).unwrap().exports;
    assert!(!paints(&crate::assets_panel::thumbnail_pixmap_for_setting(doc, slice, &exports[0], 200.0).unwrap()));
    assert!(paints(&crate::assets_panel::thumbnail_pixmap_for_setting(doc, slice, &exports[1], 200.0).unwrap()));

    s.execute("select.set", &json!({"ids": [slice]})).unwrap();
    let mut u = crate::layers_drag_tests::Ui::new(s);
    u.app.ui.export_thumb = true;
    u.frame(vec![]);
    let nodes = labelled(&mut u);
    let sel = nodes.iter().find(|(l, _)| l == "1: 1x PNG").map(|n| n.1).unwrap_or_else(|| panic!("no setting selector in {nodes:?}"));
    click(&mut u, sel);
    let nodes = labelled(&mut u);
    let second = nodes.iter().find(|(l, _)| l.trim() == "2: 1x PNG").map(|n| n.1).unwrap_or_else(|| panic!("no second setting in {nodes:?}"));
    click(&mut u, second);
    let idx: usize = u.ctx.data(|d| d.get_temp(egui::Id::unique("export_preview_index"))).unwrap_or(0);
    assert_eq!(idx, 1, "preview switched to setting 2");
}

/// A layer that exports with Ignore overlapping layers off previews the page around it in the
/// Export section, but its own thumbnail (Assets panel, prototype ghosts, Dev Mode) still shows
/// only the layer.
#[test]
fn a_layers_export_setting_changes_its_preview_but_not_its_thumbnail() {
    let mut s = Session::new();
    let new = |s: &mut Session, p: Value| NodeId(s.execute("node.create", &p).unwrap()["id"].as_u64().unwrap());
    let f = new(&mut s, json!({"type": "frame", "x": 0, "y": 0, "width": 200, "height": 100, "props": {"fills": []}}));
    new(&mut s, json!({"type": "rectangle", "x": 0, "y": 0, "width": 200, "height": 100}));
    s.execute("export.add", &json!({"ids": [f], "setting": {"size": "1x", "contentsOnly": false}})).unwrap();
    let doc = s.doc().unwrap();
    let setting = &doc.node(f).unwrap().exports[0];
    assert!(paints(&crate::assets_panel::thumbnail_pixmap_for_setting(doc, f, setting, 200.0).unwrap()), "the export preview shows the rectangle");
    assert!(!paints(&thumbnail_pixmap(doc, f, 200.0).unwrap()), "the empty frame's thumbnail stays empty");
}

/// The textures painted this frame other than the font atlas.
fn painted_textures(u: &mut crate::layers_drag_tests::Ui) -> std::collections::HashSet<egui::TextureId> {
    fn walk(shape: &egui::Shape, out: &mut std::collections::HashSet<egui::TextureId>) {
        match shape {
            egui::Shape::Mesh(m) if m.texture_id != egui::TextureId::default() => {
                out.insert(m.texture_id);
            }
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
            _ => {}
        }
    }
    u.frame(vec![]);
    let mut out = std::collections::HashSet::new();
    for c in &u.frame_output(vec![]).shapes {
        walk(&c.shape, &mut out);
    }
    out
}

/// A transparent frame previews with its transparency as a PNG and on white as a JPG, as each
/// format exports it, and switching the format redraws the preview at once.
#[test]
fn a_jpg_previews_on_white_and_a_png_keeps_transparency() {
    let mut s = Session::new();
    let new = |s: &mut Session, p: Value| NodeId(s.execute("node.create", &p).unwrap()["id"].as_u64().unwrap());
    let f = new(&mut s, json!({"type": "frame", "x": 0, "y": 0, "width": 200, "height": 100, "props": {"fills": []}}));
    let r = new(&mut s, json!({"type": "rectangle", "x": 50, "y": 25, "width": 100, "height": 50, "parent": f}));
    s.execute("node.set", &json!({"ids": [r], "props": {"fills": [{"type": "solid", "color": "#000000"}], "opacity": 0.5}})).unwrap();
    s.execute("export.add", &json!({"ids": [f], "setting": {"format": "png"}})).unwrap();
    s.execute("export.add", &json!({"ids": [f], "setting": {"format": "jpg"}})).unwrap();
    let doc = s.doc().unwrap();
    // The empty corner and the middle of the half-transparent black rectangle.
    let pixels = |i: usize| {
        let pix = crate::assets_panel::thumbnail_pixmap_for_setting(doc, f, &doc.node(f).unwrap().exports[i], 200.0).unwrap();
        let rgba = figcraft_render::to_rgba8(&pix);
        let at = |x: u32, y: u32| rgba[((y * pix.width() + x) * 4) as usize..][..4].to_vec();
        (at(0, 0), at(pix.width() / 2, pix.height() / 2))
    };
    let (png_corner, png_mid) = pixels(0);
    let (jpg_corner, jpg_mid) = pixels(1);
    assert_eq!(png_corner[3], 0, "the PNG's empty corner is transparent");
    assert!(png_mid[3] > 0 && png_mid[3] < 255, "the PNG keeps the rectangle translucent: {png_mid:?}");
    assert_eq!(jpg_corner, [255, 255, 255, 255], "the JPG's empty corner is white");
    assert_eq!(jpg_mid[3], 255, "the JPG is opaque: {jpg_mid:?}");
    assert!(jpg_mid[..3].iter().all(|c| *c > 0 && *c < 255), "the translucent black shows grey over white: {jpg_mid:?}");

    s.execute("select.set", &json!({"ids": [f]})).unwrap();
    let mut u = crate::layers_drag_tests::Ui::new(s);
    u.app.ui.export_thumb = true;
    let before = painted_textures(&mut u);
    u.app.run("export.update", json!({"ids": [f], "index": 0, "format": "jpg"}));
    let after = painted_textures(&mut u);
    assert!(after.difference(&before).next().is_some(), "the preview is drawn again for the new format ({before:?} → {after:?})");
}

/// The preview is of one asset: two selected frames with export settings show none, and both
/// still export.
#[test]
fn a_multi_selection_has_no_preview_but_still_exports() {
    let mut s = Session::new();
    let new = |s: &mut Session, p: Value| NodeId(s.execute("node.create", &p).unwrap()["id"].as_u64().unwrap());
    let a = new(&mut s, json!({"type": "frame", "x": 0, "y": 0, "width": 100, "height": 100}));
    let b = new(&mut s, json!({"type": "frame", "x": 200, "y": 0, "width": 100, "height": 100}));
    s.execute("export.add", &json!({"ids": [a, b]})).unwrap();
    s.execute("select.set", &json!({"ids": [a]})).unwrap();
    let mut u = crate::layers_drag_tests::Ui::new(s);
    u.app.ui.export_thumb = true;
    let shown = labelled(&mut u);
    assert!(shown.iter().any(|(l, _)| l == "Preview"), "one frame previews: {shown:?}");
    u.app.run("select.set", json!({"ids": [a, b]}));
    let shown = labelled(&mut u);
    assert!(!shown.iter().any(|(l, _)| l == "Preview"), "two frames don't: {shown:?}");
    assert!(shown.iter().any(|(l, _)| l == "Export 2 layers"), "both still export: {shown:?}");
}

/// A JPG setting has a Quality field under it (90 unless the setting says otherwise): typing
/// sets it, clamped to 1–100, as one undo step; it changes the file the setting exports and
/// is saved with the file. PNG, SVG and PDF settings have no such field.
#[test]
fn a_jpg_setting_has_a_quality_field() {
    use crate::field_tests::{field, type_into, undo_steps};
    use egui::accesskit::Role;
    let mut s = Session::new();
    let r = crate::present_tests::id(&s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 200, "height": 120})).unwrap());
    let fill = json!({"type": "linearGradient", "stops": ["#FF0000", "#00FF88", "#2040FF"]});
    s.execute("node.set", &json!({"ids": [r], "props": {"fills": [fill]}})).unwrap();
    s.execute("export.add", &json!({"ids": [r], "setting": {"format": "jpg"}})).unwrap();
    s.execute("select.set", &json!({"ids": [r]})).unwrap();
    let mut u = crate::layers_drag_tests::Ui::new(s);
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let has_field = |u: &mut crate::layers_drag_tests::Ui| {
        u.frame(vec![]);
        let nodes = u.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update").nodes;
        nodes.iter().any(|(_, n)| n.role() == Role::SpinButton && n.label() == Some("Quality"))
    };
    let quality = |u: &crate::layers_drag_tests::Ui| u.app.session.doc().unwrap().node(r).unwrap().exports[0].quality;
    let exported = |u: &mut crate::layers_drag_tests::Ui| {
        let files = u.app.session.execute("file.exportLayers", &json!({"ids": [r]})).unwrap()["files"].clone();
        base64::Engine::decode(&base64::engine::general_purpose::STANDARD, files[0]["data"].as_str().unwrap()).unwrap().len()
    };
    assert_eq!(field(&mut u, "Quality").1, "90", "the default shows");
    let at_90 = exported(&mut u);

    let steps = undo_steps(&u);
    type_into(&mut u, "Quality", "20", egui::Key::Enter);
    assert_eq!(quality(&u), 20);
    assert_eq!(undo_steps(&u), steps + 1, "one undo step");
    assert_eq!(field(&mut u, "Quality").1, "20");
    assert!(exported(&mut u) < at_90, "a lower quality makes a smaller file");
    type_into(&mut u, "Quality", "500", egui::Key::Enter);
    assert_eq!(quality(&u), 100, "clamped to 100");
    assert!(exported(&mut u) > at_90, "a higher quality makes a larger file");
    type_into(&mut u, "Quality", "0", egui::Key::Enter);
    assert_eq!(quality(&u), 1, "clamped to 1");
    type_into(&mut u, "Quality", "64.4", egui::Key::Enter);
    assert_eq!(quality(&u), 64, "a whole number");
    u.app.run("edit.undo", json!({}));
    assert_eq!(quality(&u), 1, "undo takes it back");
    u.app.run("edit.redo", json!({}));

    // Saved with the file and read back.
    let path = std::env::temp_dir().join(format!("figcraft-jpg-quality-{}.figcraft", std::process::id()));
    u.app.session.execute("file.save", &json!({"path": path.to_string_lossy()})).unwrap();
    let mut t = Session::new();
    t.execute("file.open", &json!({"path": path.to_string_lossy()})).unwrap();
    let _ = std::fs::remove_file(&path);
    assert_eq!(t.doc().unwrap().node(r).unwrap().exports[0].quality, 64);

    for format in ["png", "svg", "pdf"] {
        u.app.run("export.update", json!({"ids": [r], "index": 0, "format": format}));
        assert!(!has_field(&mut u), "{format}: no quality");
    }
    u.app.run("export.update", json!({"ids": [r], "index": 0, "format": "jpg"}));
    assert!(has_field(&mut u), "JPG again");
    assert_eq!(field(&mut u, "Quality").1, "64", "the setting kept its quality");
}

/// The preview of a setting that trims leaves out what the exported image does.
#[test]
fn a_trimmed_export_is_previewed_trimmed() {
    let mut s = Session::new();
    let f = crate::present_tests::id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 100, "height": 100})).unwrap());
    s.execute("node.set", &json!({"ids": [f], "props": {"fills": []}})).unwrap();
    s.execute("shape.rectangle", &json!({"x": 20, "y": 30, "width": 40, "height": 10, "parent": f})).unwrap();
    let doc = s.doc().unwrap();
    for (format, trim, size) in [("png", false, (200, 200)), ("png", true, (80, 20)), ("svg", true, (200, 200))] {
        let setting: figcraft_doc::ExportSetting = serde_json::from_value(json!({"format": format, "trim": trim})).unwrap();
        let pix = crate::assets_panel::thumbnail_pixmap_for_setting(doc, f, &setting, 200.0).unwrap();
        assert_eq!((pix.width(), pix.height()), size, "{format}, trim {trim}");
    }
}
