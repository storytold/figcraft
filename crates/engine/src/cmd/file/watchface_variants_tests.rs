use super::*;
use image::Rgba;

fn slots() -> [PixelCell; 5] {
    std::array::from_fn(|i| PixelCell { x: 100 + i as u32 * 10, y: 200, width: 10, height: 20 })
}
fn background() -> RgbaImage {
    RgbaImage::from_pixel(466, 466, Rgba([10, 20, 30, 255]))
}
fn synthetic_sample(minute: u16) -> RgbaImage {
    let mut img = background();
    for (i, value) in values(minute).into_iter().enumerate() {
        let c = slots()[i];
        img.put_pixel(c.x + 1, c.y + 1, Rgba([value + 100, 0, 0, 255]));
    }
    img
}
#[test]
fn complete_synthetic_matrix_verifies_variants_and_contexts_without_native_claim() {
    let inputs: Vec<u16> = (0..1440).collect();
    validate_inputs(&slots(), &inputs).unwrap();
    let mut collector = Collector::new(slots(), background());
    for minute in inputs {
        collector.observe(minute, &synthetic_sample(minute)).unwrap();
    }
    let result = collector.finish().unwrap();
    assert_eq!(result.len(), 30); // 3 + 10 + 1 + 6 + 10
    assert_eq!(result.iter().map(|x| x.samples as usize).sum::<usize>(), 1440 * 5);
}
#[test]
fn rejects_missing_and_duplicate_times_or_invalid_geometry() {
    let all: Vec<u16> = (0..1440).collect();
    assert!(validate_inputs(&slots(), &[0, 1]).is_err());
    assert!(validate_inputs(&slots(), &[0, 0]).is_err());
    assert!(validate_inputs(&slots(), &[1440]).is_err());
    let mut bad = slots();
    bad[1].x -= 1;
    assert!(validate_inputs(&bad, &all).is_err());
    bad = slots();
    bad[3].width = u32::MAX;
    assert!(validate_inputs(&bad, &all).is_err());
    bad = slots();
    bad.swap(0, 1);
    assert!(validate_inputs(&bad, &all).is_err());
}
#[test]
fn rejects_context_dependent_pixels_outside_cells_invisible_variants_and_alpha() {
    let mut c = Collector::new(slots(), background());
    c.observe(0, &synthetic_sample(0)).unwrap();
    let mut changed = synthetic_sample(1);
    changed.put_pixel(101, 201, Rgba([255, 0, 0, 255]));
    assert!(matches!(c.observe(1, &changed), Err(VariantError::VariantParity(SampleRole::HourHigh, 0))));
    let mut c = Collector::new(slots(), background());
    let mut changed = synthetic_sample(0);
    changed.put_pixel(0, 0, Rgba([255, 0, 0, 255]));
    assert!(matches!(c.observe(0, &changed), Err(VariantError::FrameParity)));
    let mut c = Collector::new(slots(), background());
    let mut changed = synthetic_sample(0);
    changed.put_pixel(101, 201, Rgba([10, 20, 30, 255]));
    assert!(matches!(c.observe(0, &changed), Err(VariantError::Invisible(SampleRole::HourHigh, 0))));
    let mut c = Collector::new(slots(), background());
    let mut changed = synthetic_sample(0);
    changed.put_pixel(101, 201, Rgba([100, 0, 0, 220]));
    assert!(matches!(c.observe(0, &changed), Err(VariantError::Transparent(SampleRole::HourHigh))));
}
#[test]
fn rejects_visually_indistinguishable_digits_even_if_sample_coverage_is_complete() {
    let mut c = Collector::new(slots(), background());
    for minute in 0..1440 {
        let mut img = synthetic_sample(minute);
        if values(minute)[4] == 1 {
            img.put_pixel(141, 201, Rgba([100, 0, 0, 255]));
        }
        c.observe(minute, &img).unwrap();
    }
    assert!(matches!(c.finish(), Err(VariantError::Ambiguous(SampleRole::MinuteLow))));
}

// Explicit synthetic fixture; no user content, font downloads or vendor tool. The ignored test
// requires an already-installed exact Liberation Mono Regular face and intentionally fails if
// it is absent or any actual native pixel fails the specified fixed cells.
fn native_fixture(family: &str) -> (Arc<Document>, NodeId, NodeKey, NodeKey) {
    use figcraft_doc::NodeKind;
    use figcraft_doc::color::{Color, Paint};
    use figcraft_doc::{AutoLayout, ChildLayout, CrossAlign, MainAlign, Sizing, TextAutoResize, TextData, Variables};
    let mut d = Document::new("synthetic 466 dial");
    let original = d.clone();
    let page = d.pages[0];
    let dial = d.create(page, NodeKind::Frame, "dial", 15., 25., 466., 466.).unwrap();
    let mut t = TextData::new("08:15");
    t.style.font_family = family.into();
    t.style.font_style = "Regular".into();
    t.style.font_size = 40.;
    t.auto_resize = TextAutoResize::WidthAndHeight;
    let clock = d.create(dial, NodeKind::Text(t.into()), "display", 172., 206., 122., 54.).unwrap();
    d.variables = serde_json::from_value::<Variables>(serde_json::json!({
        "collections":[{"id":"one","name":"One","modes":[{"id":"mode","name":"Mode"}]}],
        "variables":[
            {"id":"bg","name":"BG","collection":"one","resolvedType":"color","values":{"mode":{"type":"color","value":"#17233F"}}},
            {"id":"fg","name":"FG","collection":"one","resolvedType":"color","values":{"mode":{"type":"color","value":"#C8A170"}}},
            {"id":"extent","name":"Extent","collection":"one","resolvedType":"number","values":{"mode":{"type":"number","value":466.0}}},
            {"id":"r","name":"Radius","collection":"one","resolvedType":"number","values":{"mode":{"type":"number","value":233.0}}}
        ]
    }))
    .unwrap();
    {
        let n = d.node_mut(dial).unwrap();
        n.clip = true;
        n.layout =
            Some(AutoLayout { gap: 0., padding: [0.; 4], main_align: MainAlign::Center, cross_align: CrossAlign::Center, ..Default::default() });
        n.corners.radii = [233.; 4];
        n.fills = vec![Paint::solid(Color::from_hex("17233F").unwrap())];
        n.bound = [("width", "extent"), ("height", "extent"), ("cornerRadius", "r"), ("fill", "bg")]
            .into_iter()
            .map(|(a, b)| (a.into(), b.into()))
            .collect();
    }
    {
        let n = d.node_mut(clock).unwrap();
        n.child_layout = ChildLayout { sizing_h: Sizing::Hug, sizing_v: Sizing::Hug, ..Default::default() };
        n.fills = vec![Paint::solid(Color::from_hex("C8A170").unwrap())];
        n.bound.insert("fill".into(), "fg".into());
    }
    crate::normalize(&mut d, &original);
    let root = NodeKey { id: dial, guid: d.node(dial).unwrap().guid };
    let text = NodeKey { id: clock, guid: d.node(clock).unwrap().guid };
    (Arc::new(d), page, root, text)
}
fn real_slots() -> [TimeSlot; 5] {
    std::array::from_fn(|i| TimeSlot { role: ROLES[i], cell: PixelCell { x: 172 + i as u32 * 24, y: 195, width: 24, height: 76 } })
}
fn sampled_minutes() -> Vec<u16> {
    (0..120).map(|i| (i % 24) * 60 + i % 60).collect()
}

#[test]
fn collector_rejects_unavailable_font_using_actual_document() {
    let (doc, page, root, text) = native_fixture("__Nonexistent FigCraft Watchface QA Family__");
    assert!(matches!(
        collect_native_hhmm_variants(&doc, page, root, text, SampleMode::Active, &real_slots(), &sampled_minutes()),
        Err(VariantError::Font)
    ));
}
#[test]
#[ignore = "Requires installed exact Liberation Mono Regular and native raster QA; run explicitly, no fallback"]
fn installed_mono_native_120_sample_pixels() {
    figcraft_text::scan_system_fonts();
    let (doc, page, root, text) = native_fixture("Liberation Mono");
    let before = serde_json::to_vec(&*doc).unwrap();
    let result = collect_native_hhmm_variants(&doc, page, root, text, SampleMode::Active, &real_slots(), &sampled_minutes()).unwrap();
    assert_eq!(result.variants.len(), 30);
    assert_eq!(result.observed_minutes.len(), 120);
    assert!(!result.exhaustive_hhmm);
    assert_eq!(serde_json::to_vec(&*doc).unwrap(), before);
}

#[test]
fn rejected_observation_never_commits_partial_variants_or_counts() {
    let mut c = Collector::new(slots(), background());
    let mut bad = synthetic_sample(0);
    bad.put_pixel(0, 0, Rgba([255, 0, 0, 255]));
    assert!(matches!(c.observe(0, &bad), Err(VariantError::FrameParity)));
    assert!(c.variants.is_empty(), "failed observation must not commit fresh variants");
    c.observe(0, &synthetic_sample(0)).unwrap();
    let before = c.variants.clone();
    let mut bad_next = synthetic_sample(1);
    bad_next.put_pixel(0, 0, Rgba([255, 0, 0, 255]));
    assert!(matches!(c.observe(1, &bad_next), Err(VariantError::FrameParity)));
    assert!(c.variants == before, "failed observation must not change counts or variants");
}

#[test]
fn correlated_sample_set_misses_cross_role_parity_which_extra_context_rejects() {
    let injected = |minute| {
        let mut img = synthetic_sample(minute);
        let v = values(minute);
        if v[1] % 2 != v[4] % 2 {
            let cell = slots()[1];
            img.put_pixel(cell.x + 1, cell.y + 1, Rgba([250, 0, 0, 255]));
        }
        img
    };
    let mut c = Collector::new(slots(), background());
    for minute in sampled_minutes() {
        c.observe(minute, &injected(minute)).unwrap();
    }
    // The old 120-set pairs HourLow/MinuteLow parity; 00:01 was not observed.
    assert!(matches!(c.observe(1, &injected(1)), Err(VariantError::VariantParity(SampleRole::HourLow, 0))));
}

#[test]
#[ignore = "Requires installed exact Liberation Mono Regular; actual exhaustive 1440 native render sample test"]
fn installed_mono_native_exhaustive_1440_minute_pixels() {
    figcraft_text::scan_system_fonts();
    let (doc, page, root, text) = native_fixture("Liberation Mono");
    let before = serde_json::to_vec(doc.as_ref()).unwrap();
    let minutes: Vec<u16> = (0..1440).collect();
    let result = collect_native_hhmm_variants(&doc, page, root, text, SampleMode::Active, &real_slots(), &minutes).unwrap();
    assert_eq!(result.variants.len(), 30);
    assert_eq!(result.observed_minutes, minutes);
    assert!(result.exhaustive_hhmm);
    assert_eq!(result.variants.iter().map(|v| usize::from(v.samples)).sum::<usize>(), 1440 * 5);
    assert_eq!(serde_json::to_vec(doc.as_ref()).unwrap(), before);
}
