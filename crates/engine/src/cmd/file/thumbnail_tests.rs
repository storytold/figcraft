use super::*;
use figcraft_color::{Color, Paint};
use figcraft_geom::Affine;

const RED: Color = Color::from_rgb8_const(255, 0, 0);
const GREEN: Color = Color::from_rgb8_const(0, 255, 0);
const BLUE: Color = Color::from_rgb8_const(0, 0, 255);

fn scene() -> (Session, NodeId, NodeId) {
    let mut doc = Document::new("Thumbnail");
    let page = doc.first_page().unwrap();
    let cover = doc.create(page, NodeKind::Frame, "Cover", 0.0, 600.0, 100.0, 100.0).unwrap();
    let wide = doc.create(page, NodeKind::Frame, "Wide", 700.0, 600.0, 600.0, 100.0).unwrap();
    doc.get_mut(cover).unwrap().fills = vec![Paint::solid(RED)];
    doc.get_mut(wide).unwrap().fills = vec![Paint::solid(BLUE)];
    (Session::with_document(doc), cover, wide)
}

fn choose(s: &mut Session, id: NodeId) {
    s.execute("object.setThumbnail", &json!({"id": id})).unwrap();
}

fn picture(doc: &Document) -> image::RgbaImage {
    image::load_from_memory(&thumbnail(doc).unwrap()).unwrap().to_rgba8()
}

#[test]
fn chosen_frame_draws_its_children_without_siblings_or_document_changes() {
    let (mut s, cover, _) = scene();
    let doc = s.doc_mut().unwrap();
    let page = doc.first_page().unwrap();
    let child = doc.create(cover, NodeKind::Rectangle, "Child", 20.0, 20.0, 20.0, 20.0).unwrap();
    doc.get_mut(child).unwrap().fills = vec![Paint::solid(GREEN)];
    // Cropping the whole page to Cover's bounds would still draw this overlapping sibling.
    let sibling = doc.create(page, NodeKind::Rectangle, "Overlap", 0.0, 600.0, 100.0, 100.0).unwrap();
    doc.get_mut(sibling).unwrap().fills = vec![Paint::solid(BLUE)];
    choose(&mut s, cover);
    let before = s.doc().unwrap().clone();
    let png = picture(s.doc().unwrap());
    assert_eq!(png.dimensions(), (200, 200));
    assert_eq!(png.get_pixel(10, 10).0, [255, 0, 0, 255]);
    assert_eq!(png.get_pixel(60, 60).0, [0, 255, 0, 255]);
    assert!(!png.pixels().any(|p| p.0 == [0, 0, 255, 255]), "neither blue sibling is drawn");
    assert_eq!(s.doc().unwrap(), &before);
    s.doc_mut().unwrap().set_world_transform(cover, Affine::translate((4200.0, -3600.0))).unwrap();
    assert_eq!(picture(s.doc().unwrap()), png, "moving the frame changes neither size nor contents");
}

#[test]
fn no_thumbnail_choice_keeps_the_first_page_content_bounds() {
    let (s, _, _) = scene();
    let png = picture(s.doc().unwrap());
    assert_eq!(png.dimensions(), (1024, 79));
    assert_eq!(png.get_pixel(10, 15).0, [255, 0, 0, 255]);
    assert_eq!(png.get_pixel(800, 15).0, [0, 0, 255, 255]);
}

#[test]
fn invalid_flags_and_non_frames_keep_the_default_thumbnail() {
    let (mut s, cover, wide) = scene();
    let default = thumbnail(s.doc().unwrap()).unwrap();
    for value in ["false", "TRUE", ""] {
        s.doc_mut().unwrap().get_mut(cover).unwrap().plugin_data.insert("figcraft.thumbnail".into(), value.into());
        assert_eq!(thumbnail(s.doc().unwrap()).unwrap(), default, "flag {value:?}");
    }
    choose(&mut s, wide);
    s.doc_mut().unwrap().get_mut(wide).unwrap().kind = NodeKind::Rectangle;
    assert_eq!(thumbnail(s.doc().unwrap()).unwrap(), default, "only frames can be thumbnails");
    s.doc_mut().unwrap().get_mut(wide).unwrap().kind =
        NodeKind::Component { description: String::new(), props: Default::default(), prop_order: Vec::new() };
    assert_ne!(thumbnail(s.doc().unwrap()).unwrap(), default, "a component counts as a frame");
}

#[test]
fn deleting_the_chosen_frame_falls_back_to_the_remaining_page_content() {
    let (mut s, cover, _) = scene();
    choose(&mut s, cover);
    s.doc_mut().unwrap().remove(cover).unwrap();
    let png = picture(s.doc().unwrap());
    assert_eq!(png.dimensions(), (1024, 171));
    assert_eq!(png.get_pixel(200, 30).0, [0, 0, 255, 255]);
}

#[test]
fn a_chosen_board_section_is_the_cover_until_it_is_deleted() {
    let mut doc = Document::new("Board");
    doc.kind = FileKind::Board;
    let page = doc.first_page().unwrap();
    let section = NodeKind::Section { contents_hidden: false };
    let first = doc.create(page, section.clone(), "First", 0.0, 0.0, 100.0, 100.0).unwrap();
    let second = doc.create(page, section, "Second", 300.0, 0.0, 200.0, 100.0).unwrap();
    doc.get_mut(first).unwrap().fills = vec![Paint::solid(RED)];
    doc.get_mut(second).unwrap().fills = vec![Paint::solid(BLUE)];
    let mut s = Session::with_document(doc);
    let overview = picture(s.doc().unwrap());
    choose(&mut s, second);
    let cover = picture(s.doc().unwrap());
    assert!(cover.width() > cover.height(), "the cover has the second section's shape");
    assert!(cover.pixels().any(|p| p.0 == [0, 0, 255, 255]));
    assert!(!cover.pixels().any(|p| p.0 == [255, 0, 0, 255]), "the other section is left out");
    let native = file_bytes(s.ds().unwrap()).unwrap();
    let embedded = figcraft_format::thumbnail::thumbnail_png(std::io::Cursor::new(native)).unwrap();
    assert_eq!(image::load_from_memory(&embedded).unwrap().to_rgba8(), cover, "the saved file embeds the cover");
    s.doc_mut().unwrap().remove(second).unwrap();
    assert_ne!(overview, cover);
    let restored = picture(s.doc().unwrap());
    assert!(restored.pixels().any(|p| p.0 == [255, 0, 0, 255]), "the board overview is back");
}

#[test]
fn a_copy_of_the_cover_section_is_not_the_cover() {
    let mut doc = Document::new("Board");
    doc.kind = FileKind::Board;
    let page = doc.first_page().unwrap();
    let section = NodeKind::Section { contents_hidden: false };
    let first = doc.create(page, section.clone(), "First", 0.0, 0.0, 100.0, 100.0).unwrap();
    let second = doc.create(page, section, "Second", 300.0, 0.0, 200.0, 100.0).unwrap();
    doc.get_mut(first).unwrap().fills = vec![Paint::solid(RED)];
    doc.get_mut(second).unwrap().fills = vec![Paint::solid(BLUE)];
    let mut s = Session::with_document(doc);
    choose(&mut s, second);
    let cover = picture(s.doc().unwrap());
    let (reopened, _) = figcraft_format::load_bytes(&file_bytes(s.ds().unwrap()).unwrap()).unwrap();
    assert_eq!(picture(&reopened), cover, "the choice survives saving and opening");
    s.execute("edit.duplicate", &json!({"ids": [second]})).unwrap();
    s.doc_mut().unwrap().remove(second).unwrap();
    assert!(s.execute("object.restoreThumbnail", &json!({})).is_err(), "a copy has no custom cover to restore");
    let native = file_bytes(s.ds().unwrap()).unwrap();
    let embedded = figcraft_format::thumbnail::thumbnail_png(std::io::Cursor::new(native)).unwrap();
    let saved = image::load_from_memory(&embedded).unwrap().to_rgba8();
    assert_ne!(saved, cover);
    assert!(saved.pixels().any(|p| p.0 == [255, 0, 0, 255]), "the overview shows the remaining sections");
}

#[test]
fn a_cover_section_pasted_into_another_board_under_the_same_id_is_not_its_cover() {
    let board = || {
        let mut doc = Document::new("Board");
        doc.kind = FileKind::Board;
        doc
    };
    let section = NodeKind::Section { contents_hidden: false };
    let mut source = board();
    let page = source.first_page().unwrap();
    source.create(page, section.clone(), "First", 0.0, 0.0, 100.0, 100.0).unwrap();
    let second = source.create(page, section.clone(), "Second", 300.0, 0.0, 200.0, 100.0).unwrap();
    source.get_mut(second).unwrap().fills = vec![Paint::solid(BLUE)];
    let mut s = Session::with_document(source);
    choose(&mut s, second);
    let copied = s.doc().unwrap().node(second).unwrap().clone();
    let mut dest = board();
    let page = dest.first_page().unwrap();
    let own = dest.create(page, section, "Own", 0.0, 0.0, 100.0, 100.0).unwrap();
    dest.get_mut(own).unwrap().fills = vec![Paint::solid(GREEN)];
    assert!(dest.node(second).is_none(), "the pasted copy can take the source's id");
    let pasted = dest.paste_nodes(&[copied], &[(second, second)].into(), second, page, None).unwrap();
    assert_eq!(pasted, second);
    let mut s = Session::with_document(dest);
    let native = file_bytes(s.ds().unwrap()).unwrap();
    let embedded = figcraft_format::thumbnail::thumbnail_png(std::io::Cursor::new(native)).unwrap();
    let saved = image::load_from_memory(&embedded).unwrap().to_rgba8();
    assert!(saved.pixels().any(|p| p.0 == [0, 255, 0, 255]), "the destination's own section is in the overview");
    assert!(saved.pixels().any(|p| p.0 == [0, 0, 255, 255]), "and so is the pasted one");
    choose(&mut s, second);
    assert!(!picture(s.doc().unwrap()).pixels().any(|p| p.0 == [0, 255, 0, 255]), "choosing it there makes it the cover");
}

#[test]
fn a_design_file_refuses_a_section_cover_and_keeps_its_frame() {
    let (mut s, cover, _) = scene();
    choose(&mut s, cover);
    let chosen = thumbnail(s.doc().unwrap()).unwrap();
    let doc = s.doc_mut().unwrap();
    let page = doc.first_page().unwrap();
    let section = doc.create(page, NodeKind::Section { contents_hidden: false }, "Section", 0.0, 0.0, 300.0, 100.0).unwrap();
    assert!(s.execute("object.setThumbnail", &json!({"id": section})).is_err());
    assert_eq!(thumbnail(s.doc().unwrap()).unwrap(), chosen, "the frame stays the cover");
    let doc = s.doc_mut().unwrap();
    doc.get_mut(cover).unwrap().plugin_data.remove("figcraft.thumbnail");
    let default = thumbnail(doc).unwrap();
    doc.get_mut(section).unwrap().plugin_data.insert("figcraft.thumbnail".into(), "true".into());
    assert_eq!(thumbnail(doc).unwrap(), default, "a flagged section is no cover in a design file");
}

#[test]
fn invalid_thumbnail_ranges_and_pages_fall_back() {
    let (mut s, _, _) = scene();
    let default = thumbnail(s.doc().unwrap()).unwrap();
    let doc = s.doc_mut().unwrap();
    let page = doc.add_page("Invalid cover");
    let cover = doc.create(page, NodeKind::Frame, "Cover", 0.0, 0.0, 100.0, 100.0).unwrap();
    choose(&mut s, cover);
    for (width, height) in [(0.0, 100.0), (100.0, 0.0), (f64::INFINITY, 100.0), (f64::NAN, 100.0)] {
        let n = s.doc_mut().unwrap().get_mut(cover).unwrap();
        n.width = width;
        n.height = height;
        assert_eq!(thumbnail(s.doc().unwrap()).unwrap(), default, "invalid range {width} x {height}");
    }
    let doc = s.doc_mut().unwrap();
    let n = doc.get_mut(cover).unwrap();
    n.width = 100.0;
    n.height = 100.0;
    n.parent = Some(NodeId(u64::MAX));
    assert_eq!(thumbnail(doc).unwrap(), default, "missing parent page");
    doc.get_mut(cover).unwrap().parent = Some(page);
    doc.pages.retain(|p| *p != page);
    assert_eq!(thumbnail(doc).unwrap(), default, "page outside the document's page list");
}

#[test]
fn a_nested_frame_on_another_page_uses_its_page_background() {
    let (mut s, _, _) = scene();
    let doc = s.doc_mut().unwrap();
    let page = doc.add_page("Cover page");
    if let NodeKind::Page { background, .. } = &mut doc.get_mut(page).unwrap().kind {
        *background = GREEN;
    }
    let section = doc.create(page, NodeKind::Section { contents_hidden: false }, "Section", 700.0, 900.0, 300.0, 200.0).unwrap();
    let cover = doc.create(section, NodeKind::Frame, "Cover", -50.0, 80.0, 80.0, 40.0).unwrap();
    doc.get_mut(cover).unwrap().fills.clear();
    let child = doc.create(cover, NodeKind::Rectangle, "Child", 10.0, 10.0, 20.0, 10.0).unwrap();
    doc.get_mut(child).unwrap().fills = vec![Paint::solid(RED)];
    choose(&mut s, cover);
    let png = picture(s.doc().unwrap());
    assert_eq!(png.dimensions(), (160, 80));
    assert_eq!(png.get_pixel(10, 10).0, [0, 255, 0, 255]);
    assert_eq!(png.get_pixel(30, 30).0, [255, 0, 0, 255]);
}

#[test]
fn custom_thumbnails_keep_the_size_limit_and_aspect_ratio() {
    let (mut s, cover, _) = scene();
    choose(&mut s, cover);
    for (width, height, want) in [(100.0, 100.0, (200, 200)), (800.0, 200.0, (1024, 256)), (200.0, 800.0, (256, 1024))] {
        let n = s.doc_mut().unwrap().get_mut(cover).unwrap();
        n.width = width;
        n.height = height;
        assert_eq!(picture(s.doc().unwrap()).dimensions(), want);
    }
}

#[test]
fn restoring_the_default_thumbnail_keeps_the_frame_and_undoes() {
    let (mut s, _, _) = scene();
    let default = picture(s.doc().unwrap());
    assert!(s.execute("object.restoreThumbnail", &json!({})).is_err(), "nothing to restore");
    let doc = s.doc_mut().unwrap();
    let page = doc.add_page("Cover page");
    let cover = doc.create(page, NodeKind::Frame, "Cover", 0.0, 0.0, 100.0, 100.0).unwrap();
    doc.get_mut(cover).unwrap().fills = vec![Paint::solid(GREEN)];
    // The editor works on the cover's page, where undo takes its steps back.
    s.ds_mut().unwrap().page = page;
    choose(&mut s, cover);
    let custom = picture(s.doc().unwrap());
    assert_ne!(custom, default);
    s.execute("object.restoreThumbnail", &json!({})).unwrap();
    let saved = file_bytes(s.ds().unwrap()).unwrap();
    let png = figcraft_format::thumbnail::thumbnail_png(std::io::Cursor::new(&saved)).unwrap();
    assert_eq!(image::load_from_memory(&png).unwrap().to_rgba8(), default, "the saved cover is the first page");
    let (reopened, _) = super::load::load_bytes(&saved, "cover.figcraft").unwrap();
    assert!(reopened.node(cover).is_some_and(|n| n.name == "Cover"), "the chosen frame stays in the file");
    assert_eq!(picture(&reopened), default);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(picture(s.doc().unwrap()), custom, "undo brings the custom cover back");
    s.execute("edit.redo", &json!({})).unwrap();
    assert_eq!(picture(s.doc().unwrap()), default);
}

#[test]
fn native_save_and_fig_export_embed_the_same_chosen_thumbnail() {
    let (mut s, cover, _) = scene();
    choose(&mut s, cover);
    let before = s.doc().unwrap().clone();
    let expected = picture(s.doc().unwrap());
    let native = file_bytes(s.ds().unwrap()).unwrap();
    let (fig, _) = super::export::fig_bytes(s.doc().unwrap()).unwrap();
    for bytes in [native, fig] {
        let png = figcraft_format::thumbnail::thumbnail_png(std::io::Cursor::new(bytes)).unwrap();
        let actual = image::load_from_memory(&png).unwrap().to_rgba8();
        assert_eq!(actual.dimensions(), (200, 200));
        assert_eq!(actual, expected);
    }
    assert_eq!(s.doc().unwrap(), &before);
}
