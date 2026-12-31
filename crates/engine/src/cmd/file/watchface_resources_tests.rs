use super::*;
use figcraft_doc::color::{Color, Paint};
use figcraft_geom::Affine;

// All tests in this module wait for its bundled-font initialization. Other engine tests may
// still add a different font (or race the same load), so generation-sensitive successful
// renders below also retry only the explicit FontChanged refusal.
fn bundled_font() -> &'static str {
    static FAMILY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    FAMILY.get_or_init(|| {
        figcraft_text::scan_system_fonts();
        figcraft_text::load_font_bytes(epaint_default_fonts::HACK_REGULAR.to_vec()).into_iter().next().expect("bundled Hack font")
    })
}

// A native render refuses if a concurrent test changes the process-wide font generation.
// Start a fresh complete render, at most three more times; never accept a stale result or
// retry any geometry, font availability, or pixel-parity failure.
fn retry_font_change<T>(mut render: impl FnMut() -> Result<T>) -> Result<T> {
    let mut retries = 3;
    loop {
        match render() {
            Err(ResourceRenderError::FontChanged) if retries > 0 => retries -= 1,
            result => return result,
        }
    }
}

#[test]
fn test_render_retries_only_font_change_and_is_bounded() {
    let mut calls = 0;
    assert_eq!(
        retry_font_change(|| {
            calls += 1;
            if calls < 4 { Err(ResourceRenderError::FontChanged) } else { Ok(7) }
        }),
        Ok(7)
    );
    assert_eq!(calls, 4);
    calls = 0;
    assert_eq!(
        retry_font_change(|| {
            calls += 1;
            Err::<(), _>(ResourceRenderError::FontChanged)
        }),
        Err(ResourceRenderError::FontChanged)
    );
    assert_eq!(calls, 4);
    calls = 0;
    assert_eq!(
        retry_font_change(|| {
            calls += 1;
            Err::<(), _>(ResourceRenderError::FrameParity)
        }),
        Err(ResourceRenderError::FrameParity)
    );
    assert_eq!(calls, 1);
}

fn fixture() -> (Document, NodeId, NodeId, NodeId, NodeId) {
    bundled_font();
    let mut doc = Document::new("synthetic watchface");
    let page = doc.pages[0];
    // Fractional page placement must not move the pixel grid of the 466x466 dial.
    let frame = doc.create(page, NodeKind::Frame, "not a semantic role", 30.25, -12.75, 466., 466.).unwrap();
    doc.node_mut(frame).unwrap().fills = vec![Paint::solid(Color::new(0.1, 0.2, 0.3, 1.))];
    let glyph = doc.create(frame, NodeKind::Rectangle, "arbitrary", 100., 200., 20., 30.).unwrap();
    doc.node_mut(glyph).unwrap().fills = vec![Paint::solid(Color::new(1., 0., 0., 1.))];
    let second = doc.create(frame, NodeKind::Rectangle, "other arbitrary", 140., 200., 20., 30.).unwrap();
    doc.node_mut(second).unwrap().fills = vec![Paint::solid(Color::new(0., 1., 0., 1.))];
    let other = doc.create(page, NodeKind::Frame, "other mode", 30.25, -12.75, 466., 466.).unwrap();
    doc.node_mut(other).unwrap().fills = vec![Paint::solid(Color::new(0., 0., 1., 1.))];
    (doc, page, frame, glyph, second)
}

fn binding(doc: &Document, id: NodeId, role: SampleRole, x: u32) -> CellBinding {
    CellBinding { role, node: LayerIdentity { id, guid: doc.node(id).unwrap().guid }, cell: PixelCell { x, y: 195, width: 30, height: 40 } }
}

fn frame_key(doc: &Document, id: NodeId) -> LayerIdentity {
    LayerIdentity { id, guid: doc.node(id).unwrap().guid }
}

fn decode(bytes: &[u8]) -> RgbaImage {
    image::load_from_memory_with_format(bytes, image::ImageFormat::Png).unwrap().to_rgba8()
}

#[test]
fn full_frame_native_export_excludes_overlapping_other_page_layer_and_does_not_mutate_source() {
    let (doc, page, frame, _, _) = fixture();
    let before = serde_json::to_vec(&doc).unwrap();
    let sample = retry_font_change(|| render_watchface_frame(&doc, page, frame_key(&doc, frame), SampleMode::Active)).unwrap();
    assert_eq!(sample.mode, SampleMode::Active);
    let img = decode(&sample.png);
    assert_eq!(img.dimensions(), (466, 466));
    assert_eq!(img.get_pixel(105, 205).0, [255, 0, 0, 255]);
    assert_eq!(img.get_pixel(145, 205).0, [0, 255, 0, 255]);
    // Other page layer is blue, but must not enter the selected frame.
    assert_ne!(img.get_pixel(1, 1).0, [0, 0, 255, 255]);
    assert_eq!(serde_json::to_vec(&doc).unwrap(), before);
}

#[test]
fn portrait_reference_frame_renders_without_square_clipping() {
    let (mut doc, page, frame, glyph, _) = fixture();
    {
        let root = doc.node_mut(frame).unwrap();
        root.width = 408.;
        root.height = 480.;
        root.transform = Affine::translate((30.25, 32.2));
    }
    // A marker below row 466 detects accidental square clipping or scaling.
    let marker = doc.create(frame, NodeKind::Rectangle, "portrait marker", 390., 460., 14., 18.).unwrap();
    doc.node_mut(marker).unwrap().fills = vec![Paint::solid(Color::new(1., 1., 0., 1.))];
    let before = serde_json::to_vec(&doc).unwrap();
    let key = frame_key(&doc, frame);
    let sample = retry_font_change(|| render_watchface_frame(&doc, page, key, SampleMode::Aod)).unwrap();
    assert_eq!(sample.mode, SampleMode::Aod);
    let img = decode(&sample.png);
    assert_eq!(img.dimensions(), (408, 480));
    assert_eq!(img.get_pixel(400, 470).0, [255, 255, 0, 255]);
    assert_eq!(img.get_pixel(105, 205).0, [255, 0, 0, 255]);
    assert_ne!(img.get_pixel(1, 1).0, [0, 0, 255, 255]);
    assert_eq!(serde_json::to_vec(&doc).unwrap(), before);

    // Single-frame portrait support does not imply a portrait cell export.
    let cell = binding(&doc, glyph, SampleRole::HourHigh, 95);
    assert!(matches!(render_opaque_watchface_cells(&doc, page, key, SampleMode::Aod, &[cell]), Err(ResourceRenderError::FrameGeometry)));
}

#[test]
fn role_cells_match_native_source_and_exact_recomposition_with_opaque_backing() {
    let (doc, page, frame, glyph, second) = fixture();
    let before = serde_json::to_vec(&doc).unwrap();
    let bindings = [binding(&doc, glyph, SampleRole::HourHigh, 95), binding(&doc, second, SampleRole::HourLow, 135)];
    let sample = retry_font_change(|| render_opaque_watchface_cells(&doc, page, frame_key(&doc, frame), SampleMode::Aod, &bindings)).unwrap();
    assert_eq!(sample.preview.mode, SampleMode::Aod);
    assert_eq!(sample.cells.len(), 2);
    let mut reconstructed = decode(&sample.background_png);
    assert_ne!(reconstructed.get_pixel(105, 205).0, [255, 0, 0, 255]);
    for item in &sample.cells {
        let patch = decode(&item.png);
        assert_eq!(patch.dimensions(), (item.binding.cell.width, item.binding.cell.height));
        assert!(patch.pixels().all(|p| p.0[3] == 255));
        image::imageops::overlay(&mut reconstructed, &patch, i64::from(item.binding.cell.x), i64::from(item.binding.cell.y));
    }
    assert_eq!(reconstructed, decode(&sample.preview.png));
    assert_eq!(serde_json::to_vec(&doc).unwrap(), before);
}

#[test]
fn rejects_missing_or_duplicate_roles_nodes_stale_guids_and_invalid_rectangles() {
    let (doc, page, frame, glyph, second) = fixture();
    let key = frame_key(&doc, frame);
    let a = binding(&doc, glyph, SampleRole::HourHigh, 95);
    let b = binding(&doc, second, SampleRole::HourLow, 135);
    let assert_error = |bindings: &[CellBinding]| {
        assert!(render_opaque_watchface_cells(&doc, page, key, SampleMode::Active, bindings).is_err());
    };
    assert_error(&[]);
    assert_error(&[a, a]);
    assert_error(&[a, CellBinding { role: a.role, ..b }]);
    assert_error(&[a, CellBinding { node: a.node, ..b }]);
    assert_error(&[CellBinding { node: LayerIdentity { id: glyph, guid: doc.node(second).unwrap().guid }, ..a }]);
    assert_error(&[CellBinding { node: LayerIdentity { id: NodeId(u64::MAX), guid: a.node.guid }, ..a }]);
    assert_error(&[CellBinding { cell: PixelCell { x: u32::MAX, ..a.cell }, ..a }]);
    assert_error(&[CellBinding { cell: PixelCell { width: 0, ..a.cell }, ..a }]);
    assert_error(&[CellBinding { cell: PixelCell { width: 10, ..a.cell }, ..a }]);
    assert_error(&[CellBinding { cell: PixelCell { width: 80, ..a.cell }, ..a }, b]);
}

#[test]
fn rejects_wrong_size_rotated_frame_and_hidden_role() {
    let (mut doc, page, frame, glyph, _) = fixture();
    let key = frame_key(&doc, frame);
    for (width, height) in [(465., 466.), (480., 408.), (408., 481.), (408., 408.)] {
        let root = doc.node_mut(frame).unwrap();
        root.width = width;
        root.height = height;
        assert!(matches!(render_watchface_frame(&doc, page, key, SampleMode::Aod), Err(ResourceRenderError::FrameGeometry)));
    }
    let root = doc.node_mut(frame).unwrap();
    root.width = 466.;
    root.height = 466.;
    let transform = doc.node(frame).unwrap().transform;
    doc.node_mut(frame).unwrap().transform = Affine::rotate(0.1) * transform;
    assert!(render_watchface_frame(&doc, page, key, SampleMode::Active).is_err());
    doc.node_mut(frame).unwrap().transform = transform;
    let a = binding(&doc, glyph, SampleRole::HourHigh, 95);
    doc.node_mut(glyph).unwrap().visible = false;
    assert!(render_opaque_watchface_cells(&doc, page, key, SampleMode::Active, &[a]).is_err());
}

#[test]
fn rejects_translucent_cell_because_replacement_would_not_match_vendor_overlay() {
    let (mut doc, page, frame, glyph, _) = fixture();
    doc.node_mut(frame).unwrap().fills.clear();
    let a = binding(&doc, glyph, SampleRole::HourHigh, 95);
    assert!(render_opaque_watchface_cells(&doc, page, frame_key(&doc, frame), SampleMode::Active, &[a]).is_err());
}

#[test]
fn hidden_from_export_glyph_paint_is_not_a_real_cell() {
    let (mut doc, page, frame, glyph, _) = fixture();
    doc.node_mut(glyph).unwrap().fills[0].show_in_export = false;
    let a = binding(&doc, glyph, SampleRole::HourHigh, 95);
    assert!(render_opaque_watchface_cells(&doc, page, frame_key(&doc, frame), SampleMode::Active, &[a]).is_err());
}

#[test]
fn actual_native_text_sample_produces_visible_pixels_and_opaque_cell_parity() {
    use figcraft_doc::{TextAutoResize, TextData};
    let family = bundled_font();
    let mut doc = Document::new("synthetic text resource");
    let page = doc.pages[0];
    let frame = doc.create(page, NodeKind::Frame, "dial", 10.0, 20.0, 466.0, 466.0).unwrap();
    doc.node_mut(frame).unwrap().fills = vec![Paint::solid(Color::new(0.1, 0.2, 0.3, 1.0))];
    // Same pinned bundled font used by upstream PDF quality tests; does not depend on OS fonts.
    let mut t = TextData::new("8");
    t.style.font_family = family.to_owned();
    t.style.font_size = 48.0;
    t.auto_resize = TextAutoResize::None;
    let glyph = doc.create(frame, NodeKind::Text(t.into()), "explicit-digit-role", 100.0, 130.0, 80.0, 90.0).unwrap();
    doc.node_mut(glyph).unwrap().fills = vec![Paint::solid(Color::new(1.0, 1.0, 1.0, 1.0))];
    let (layout, _) = figcraft_text::layout_node(doc.node(glyph).unwrap()).expect("actual native text layout");
    assert!(!layout.glyphs.is_empty());
    let expected = figcraft_text::find_face(family, "Regular").expect("actual bundled face");
    assert!(layout.glyphs.iter().all(|g| g.face.id == expected.id && g.gid != 0));
    let before = serde_json::to_vec(&doc).unwrap();
    let binding =
        CellBinding { role: SampleRole::HourHigh, node: frame_key(&doc, glyph), cell: PixelCell { x: 90, y: 120, width: 110, height: 120 } };
    let sample = retry_font_change(|| render_opaque_watchface_cells(&doc, page, frame_key(&doc, frame), SampleMode::Active, &[binding])).unwrap();
    let mut reconstructed = decode(&sample.background_png);
    let image = decode(&sample.cells[0].png);
    assert!(image.pixels().all(|p| p.0[3] == 255));
    image::imageops::overlay(&mut reconstructed, &image, 90, 120);
    assert_eq!(reconstructed, decode(&sample.preview.png));
    assert_eq!(serde_json::to_vec(&doc).unwrap(), before);
    // No requested physical font identity claim; optional craft-fonts may be absent.
}

#[test]
fn visible_text_missing_requested_face_fails_closed_even_when_background_renders() {
    use figcraft_doc::{TextAutoResize, TextData};
    let (mut doc, page, frame, _, _) = fixture();
    let mut t = TextData::new("8");
    t.style.font_family = "FigCraft Watchface QA Missing Exact Face 59".into();
    t.style.font_size = 32.0;
    t.auto_resize = TextAutoResize::None;
    let glyph = doc.create(frame, NodeKind::Text(t.into()), "explicit text", 100.0, 120.0, 80.0, 80.0).unwrap();
    assert!(matches!(render_watchface_frame(&doc,page,frame_key(&doc,frame),SampleMode::Active),
        Err(ResourceRenderError::FontUnavailable(id)) if id==glyph));
}
