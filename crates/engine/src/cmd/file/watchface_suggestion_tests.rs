use super::super::tests::fixture;
use super::super::{SampleRole, VariantError};
use super::*;
use crate::watchface_preview::{
    bound_digital::resolve_centered_bound_digital_snapshot,
    core::{Mode, Time},
};
use std::time::Instant;

fn pair(family: &str) -> (DocState, [WatchfaceKitFace; 2]) {
    let (doc, page, mut active, mut aod) = fixture(family);
    let mut changed = doc.as_ref().clone();
    changed.node_mut(aod.text.id).unwrap().kind.text_mut().unwrap().style.font_size = 32.;
    crate::normalize(&mut changed, &doc);
    let mut ds = DocState::new(changed, None);
    assert_eq!(ds.page, page);
    ds.selection = vec![aod.root.id, active.root.id];
    active.slots.clear();
    aod.slots.clear();
    (ds, [active, aod])
}

fn row() -> [Rect; 5] {
    std::array::from_fn(|i| {
        let x = 10. + 20. * i as f64;
        Rect::new(x + 0.5, 10.1, x + 10.01, 20.8)
    })
}

#[test]
fn rounds_outward_and_rejects_invalid_bounds_clipping_and_column_collisions() {
    let mut b = row();
    assert_eq!(cells(b, Padding::None).unwrap()[0].cell, PixelCell { x: 10, y: 10, width: 11, height: 11 });
    assert_eq!(cells(b, Padding::One).unwrap()[0].cell, PixelCell { x: 9, y: 9, width: 13, height: 13 });
    for bad in [
        Rect::new(f64::NAN, 1., 4., 5.),
        Rect::new(1., 1., 4., f64::INFINITY),
        Rect::new(-0.1, 1., 4., 5.),
        Rect::new(1., 1., 1., 5.),
        Rect::new(1., 5., 4., 3.),
        Rect::new(1., 1., 4., 466.1),
    ] {
        b[0] = bad;
        assert_eq!(cells(b, Padding::None), Err(WatchfaceKitError::Geometry));
    }
    b[0] = Rect::new(0., 0., 30., 466.);
    assert!(cells(b, Padding::None).is_ok());
    assert_eq!(cells(b, Padding::One), Err(WatchfaceKitError::Geometry));
    b[0] = Rect::new(10., 100., 30.1, 110.);
    assert_eq!(cells(b, Padding::None), Err(WatchfaceKitError::Geometry));
    b[0].x1 = 29.;
    assert_eq!(cells(b, Padding::One), Err(WatchfaceKitError::Geometry));
    assert!(cells(b, Padding::None).is_ok());
}

#[test]
fn capture_rejects_ambiguous_assignments_and_existing_manual_cells_before_fonts() {
    let (mut ds, mut pair) = pair("FigCraft Missing Face 419");
    let mut requests = Requests::default();
    assert!(matches!(requests.capture(&ds, &pair, Padding::None), Err(WatchfaceKitError::Font)));
    pair.swap(0, 1);
    assert!(matches!(requests.capture(&ds, &pair, Padding::None), Err(WatchfaceKitError::Mode)));
    pair.swap(0, 1);
    let key = pair[1].text;
    pair[1].text.guid = pair[0].text.guid;
    assert!(matches!(requests.capture(&ds, &pair, Padding::None), Err(WatchfaceKitError::Identity)));
    pair[1].text = key;
    ds.selection.pop();
    assert!(matches!(requests.capture(&ds, &pair, Padding::None), Err(WatchfaceKitError::StaleSource)));
    ds.selection.push(pair[0].root.id);
    pair[1].slots.push(TimeSlot { role: ROLES[0], cell: PixelCell { x: 0, y: 0, width: 1, height: 1 } });
    assert!(matches!(requests.capture(&ds, &pair, Padding::None), Err(WatchfaceKitError::StaleSource)));
}

#[test]
fn selection_round_trip_retires_only_selection_bound_work() {
    let (ds, _) = pair("FigCraft Missing Face 419");
    let (a, b) = (ds.selection[0], ds.selection[1]);
    let source = ds.source_revision();
    let initial = ds.source_and_selection_revision();
    let mut session = crate::Session::new();
    session.docs[session.active] = ds;
    session.set_selection(vec![a, b, a]); // Cleaned back to the same selection.
    session.execute("doc.list", &serde_json::json!({})).unwrap();
    assert_eq!(session.ds().unwrap().source_and_selection_revision(), initial);

    session.set_selection(vec![b]);
    session.set_selection(vec![a, b]);
    let restored = session.ds().unwrap().source_and_selection_revision();
    assert_ne!(restored, initial);

    // Selection-only rollbacks can restore the very same source Arc.
    session.begin_interaction("Select").unwrap();
    session.ds_mut().unwrap().selection = vec![b];
    session.cancel_interaction().unwrap();
    assert_eq!(session.selection(), [a, b]);
    let cancelled = session.ds().unwrap().source_and_selection_revision();
    assert_ne!(cancelled, restored);
    let failed = session.grouped("Select", |s| {
        s.ds_mut()?.selection = vec![b];
        Err::<(), _>(crate::EngineError::Other("roll back".into()))
    });
    assert!(failed.is_err());
    assert_eq!(session.selection(), [a, b]);
    let rolled_back = session.ds().unwrap().source_and_selection_revision();
    assert_ne!(rolled_back, cancelled);

    // This command assigns the selection directly, without going through set_selection.
    session.execute("view.nextFrame", &serde_json::json!({})).unwrap();
    assert_ne!(session.ds().unwrap().source_and_selection_revision(), rolled_back);
    assert_eq!(session.ds().unwrap().source_revision(), source);
}

#[test]
#[ignore = "Requires installed exact Liberation Mono Regular and an isolated font generation"]
fn native_both_modes_cover_each_minute_with_and_without_padding() {
    figcraft_text::scan_system_fonts();
    let (ds, specs) = pair("Liberation Mono");
    let before = serde_json::to_vec(ds.doc.as_ref()).unwrap();
    let mut requests = Requests::default();
    let mut results = Vec::new();
    for pad in [Padding::None, Padding::One] {
        let t = Instant::now();
        let job = requests.capture(&ds, &specs, pad).unwrap();
        let pending = std::thread::spawn(move || job.run()).join().unwrap().unwrap();
        let preview = requests.preview(&pending, &ds, &specs, pad).unwrap();
        let slots = requests.take(pending, &ds, &specs, pad).unwrap();
        assert_eq!(preview, slots);
        eprintln!("padding={pad:?} elapsed_ms={}", t.elapsed().as_millis());
        assert_ne!(slots[0], slots[1]);
        for (index, mode) in [Mode::Active, Mode::Aod].into_iter().enumerate() {
            let spec = &specs[index];
            let face = exact_face(&ds.doc, spec.text).unwrap();
            assert_eq!((face.family.as_str(), face.style.as_str()), ("Liberation Mono", "Regular"));
            assert_eq!(slots[index].map(|s| s.role), ROLES);
            let pixels = slots[index].map(|s| s.cell);
            eprintln!("mode={mode:?} xywh={:?}", pixels.map(|c| [c.x, c.y, c.width, c.height]));
            for (h, m, expected) in [(0, 0, "00:00"), (23, 59, "23:59")] {
                let time = Time::new(h, m, 0, 0).unwrap();
                let shown = resolve_centered_bound_digital_snapshot(&ds.doc, ds.page, spec.root, spec.text, time, mode).unwrap();
                variants::verify_layout(&shown.document, spec.text, &pixels, expected, &face).unwrap();
                let mut wrong = pixels;
                wrong[2].x = 0;
                assert_eq!(
                    variants::verify_layout(&shown.document, spec.text, &wrong, expected, &face),
                    Err(VariantError::Geometry(SampleRole::Colon))
                );
            }
        }
        results.push(slots);
    }
    for (small, large) in results[0].iter().flatten().zip(results[1].iter().flatten()) {
        assert_eq!((large.cell.x + 1, large.cell.y + 1), (small.cell.x, small.cell.y));
        assert_eq!((small.cell.width + 2, small.cell.height + 2), (large.cell.width, large.cell.height));
    }
    assert_eq!(before, serde_json::to_vec(ds.doc.as_ref()).unwrap());
    assert!(specs.iter().all(|s| s.slots.is_empty()));
}

#[test]
#[ignore = "Requires installed exact Liberation Mono Regular and an isolated font generation"]
fn native_current_request_rejects_replaced_source_revision_page_selection_keys_and_edits() {
    figcraft_text::scan_system_fonts();
    let (mut ds, mut specs) = pair("Liberation Mono");
    let mut requests = Requests::default();
    let job = requests.capture(&ds, &specs, Padding::None).unwrap();
    let stale = |ds: &DocState, specs: &[WatchfaceKitFace; 2], pad| {
        assert_eq!(job.check_live(ds, specs, pad), Err(WatchfaceKitError::StaleSource));
    };
    let mut other = ds.clone();
    other.doc = Arc::new(ds.doc.as_ref().clone());
    stale(&other, &specs, Padding::None);
    other = ds.clone();
    other.uid += 1;
    stale(&other, &specs, Padding::None);
    other = ds.clone();
    other.page = specs[0].root.id;
    stale(&other, &specs, Padding::None);
    other = ds.clone();
    other.selection.clear();
    stale(&other, &specs, Padding::None);
    let mut session = crate::Session::new();
    session.docs[session.active] = ds.clone();
    session.set_selection(vec![ds.selection[0]]);
    session.set_selection(ds.selection.clone());
    stale(session.ds().unwrap(), &specs, Padding::None);
    stale(&ds, &specs, Padding::One);
    let text = specs[0].text;
    specs[0].text.guid = specs[1].text.guid;
    stale(&ds, &specs, Padding::None);
    specs[0].text = text;
    specs[0].slots.push(TimeSlot { role: ROLES[0], cell: PixelCell { x: 1, y: 2, width: 3, height: 4 } });
    stale(&ds, &specs, Padding::None);
    specs[0].slots.clear();
    for s in &mut specs {
        s.mode = if s.mode == SampleMode::Active { SampleMode::Aod } else { SampleMode::Active };
    }
    specs.swap(0, 1);
    stale(&ds, &specs, Padding::None);
    specs.swap(0, 1);
    specs[0].mode = SampleMode::Active;
    specs[1].mode = SampleMode::Aod;
    let result = job.run().unwrap();
    // A neutral bookkeeping revision must not retire a source-bound request.
    ds.revision += 1;
    assert!(requests.preview(&result, &ds, &specs, Padding::None).is_ok());
    // A preview round trip can restore the exact same source Arc, but must retire the request.
    let original = ds.doc.clone();
    ds.start_preview("same", "Same source", 0, original.clone());
    assert!(ds.end_preview());
    assert!(Arc::ptr_eq(&ds.doc, &original));
    assert_eq!(requests.take(result, &ds, &specs, Padding::None), Err(WatchfaceKitError::StaleSource));
}

#[test]
#[ignore = "Requires installed exact Liberation Mono Regular and an isolated font generation"]
fn native_cancel_drop_and_late_completion_cannot_supersede_an_identical_request() {
    figcraft_text::scan_system_fonts();
    let (ds, specs) = pair("Liberation Mono");
    let mut requests = Requests::default();
    let cancelled = requests.capture(&ds, &specs, Padding::None).unwrap();
    requests.cancel();
    assert!(matches!(cancelled.run(), Err(WatchfaceKitError::StaleSource)));
    let late = requests.capture(&ds, &specs, Padding::None).unwrap().run().unwrap();
    let new_job = requests.capture(&ds, &specs, Padding::None).unwrap();
    assert_eq!(requests.preview(&late, &ds, &specs, Padding::None), Err(WatchfaceKitError::StaleSource));
    assert_eq!(requests.take(late, &ds, &specs, Padding::None), Err(WatchfaceKitError::StaleSource));
    new_job.check_live(&ds, &specs, Padding::None).unwrap();
    drop(requests);
    assert!(matches!(new_job.run(), Err(WatchfaceKitError::StaleSource)));
}

#[test]
#[ignore = "Clears the global font cache, run separately with exact Liberation Mono Regular"]
fn native_generation_changes_before_work_and_after_computation_are_refused() {
    figcraft_text::scan_system_fonts();
    let (ds, specs) = pair("Liberation Mono");
    let mut requests = Requests::default();
    let stale = requests.capture(&ds, &specs, Padding::One).unwrap();
    figcraft_text::clear_layout_cache();
    assert!(matches!(stale.run(), Err(WatchfaceKitError::Font)));
    let pending = requests.capture(&ds, &specs, Padding::One).unwrap().run().unwrap();
    figcraft_text::clear_layout_cache();
    assert_eq!(requests.preview(&pending, &ds, &specs, Padding::One), Err(WatchfaceKitError::Font));
    assert_eq!(requests.take(pending, &ds, &specs, Padding::One), Err(WatchfaceKitError::Font));
}

#[test]
fn rejects_duplicate_source_guids_even_when_both_supplied_keys_match() {
    let (mut ds, mut specs) = pair("FigCraft Missing Face 419");
    // Match the malformed document exactly. A stale-key check alone cannot catch this.
    let shared = specs[0].text.guid;
    specs[1].text.guid = shared;
    Arc::make_mut(&mut ds.doc).node_mut(specs[1].text.id).unwrap().guid = shared;
    let mut requests = Requests::default();
    let error = requests.capture(&ds, &specs, Padding::None).err();
    assert_eq!(error, Some(WatchfaceKitError::Identity));
}

fn verify_suggested_resources<'a, R: std::io::Read + std::io::Seek>(
    name: &str,
    resources: &'a [serde_json::Value],
    slots: &Slots,
    archive: &mut zip::ZipArchive<R>,
    paths: &mut BTreeSet<&'a str>,
    total: &mut usize,
) -> [u64; 5] {
    use super::super::role_name;
    use sha2::{Digest, Sha256};
    use std::io::Read;

    let mut samples = [0u64; 5];
    for item in resources {
        let path = item["path"].as_str().unwrap();
        assert!(path.starts_with(&format!("{name}/")) && paths.insert(path));
        let mut png = Vec::new();
        archive.by_name(path).unwrap().read_to_end(&mut png).unwrap();
        assert_eq!(item["bytes"], png.len());
        *total += png.len();
        assert_eq!(item["sha256"], format!("{:x}", Sha256::digest(&png)));
        let image = image::load_from_memory_with_format(&png, image::ImageFormat::Png).unwrap().into_rgba8();
        let c = if item["role"] == "background" {
            assert_eq!(path, format!("{name}/background.png"));
            PixelCell { x: 0, y: 0, width: SIDE, height: SIDE }
        } else {
            let j = ROLES.iter().position(|&r| item["role"] == role_name(r)).unwrap();
            samples[j] += item["samples"].as_u64().unwrap();
            assert!(image.pixels().all(|p| p.0[3] == 255));
            slots[j].cell
        };
        assert_eq!(image.dimensions(), (c.width, c.height));
        assert_eq!(item["x"], c.x);
        assert_eq!(item["y"], c.y);
        assert_eq!(item["width"], c.width);
        assert_eq!(item["height"], c.height);
    }
    assert_eq!(samples, [1440; 5]);
    samples
}

fn verify_suggested_zip(
    kit: &super::super::WatchfaceKitArchive,
    source: &figcraft_doc::Document,
    ds: &DocState,
    specs: &[WatchfaceKitFace; 2],
    suggested: &[Slots; 2],
) {
    use sha2::{Digest, Sha256};
    use std::io::Cursor;

    let mut archive = zip::ZipArchive::new(Cursor::new(&kit.bytes)).unwrap();
    assert_eq!(archive.len(), 63);
    let manifest: serde_json::Value = serde_json::from_reader(archive.by_name("manifest.json").unwrap()).unwrap();
    assert_eq!(manifest["source_document_sha256"], kit.source_sha256);
    assert_eq!(manifest["page_id"], ds.page.0);
    assert_eq!(manifest["vendor_hwt"], false);
    let modes = manifest["modes"].as_array().unwrap();
    assert_eq!(modes.len(), 2);
    let mut paths = BTreeSet::new();
    let mut total = 0;
    for (i, name) in ["active", "aod"].into_iter().enumerate() {
        let spec = &specs[i];
        let mode = &modes[i];
        assert_eq!(mode["mode"], name);
        assert_eq!(mode["frame_guid"], spec.root.guid.to_string());
        assert_eq!(mode["text_guid"], spec.text.guid.to_string());
        assert_eq!(mode["observed_minutes"], 1440);
        assert_eq!(mode["exhaustive_hhmm"], true);
        let font = exact_face(source, spec.text).unwrap();
        let hash = format!("{:x}", Sha256::digest(font.bytes.data()));
        assert_eq!(mode["font"]["file_sha256"], hash);
        let resources = mode["resources"].as_array().unwrap();
        assert_eq!(resources.len(), 31);
        let samples = verify_suggested_resources(name, resources, &suggested[i], &mut archive, &mut paths, &mut total);
        eprintln!("mode={name} role_samples={samples:?} pngs={} font_sha256={hash}", resources.len());
    }
    assert_eq!(manifest["resource_bytes"], total);
}

// Slow end-to-end acceptance. Always build both modes in memory from the cells returned
// by the guarded request. The unmodified collector replays each of 0..1440, including
// the hidden-text backing and exact per-patch and full-frame pixel checks.
fn suggested_native_zip(padding: Padding) {
    use super::super::build_watchface_kit_bytes;
    use sha2::{Digest, Sha256};

    figcraft_text::scan_system_fonts();
    let (ds, mut specs) = pair("Liberation Mono");
    let source = ds.doc.clone();
    let before = serde_json::to_vec(source.as_ref()).unwrap();
    let generation = figcraft_text::layout_generation();
    let mut requests = Requests::default();
    let pending = requests.capture(&ds, &specs, padding).unwrap().run().unwrap();
    let suggested = requests.take(pending, &ds, &specs, padding).unwrap();
    assert_ne!(suggested[0], suggested[1]);
    for (spec, slots) in specs.iter_mut().zip(suggested) {
        assert!(spec.slots.is_empty());
        spec.slots = slots.to_vec();
        eprintln!("padding={padding:?} mode={:?} xywh={:?}", spec.mode, slots.map(|s| [s.cell.x, s.cell.y, s.cell.width, s.cell.height]));
    }

    // A misplaced colon can still be a well-ordered, in-bounds slot. Require the
    // actual glyph containment failure, then restore the exact suggested slot.
    let prev = specs[0].slots[1].cell;
    specs[0].slots[2].cell.x = prev.x + prev.width;
    assert_eq!(
        build_watchface_kit_bytes(&source, &ds.doc, ds.page, "HWHD09", &specs[0], &specs[1]).err(),
        Some(WatchfaceKitError::Native(VariantError::Geometry(SampleRole::Colon)))
    );
    specs[0].slots[2] = suggested[0][2];
    eprintln!("misplaced colon refused with Geometry(Colon); starting native pair");

    let kit = build_watchface_kit_bytes(&source, &ds.doc, ds.page, "HWHD09", &specs[0], &specs[1]).unwrap();
    assert_eq!(generation, figcraft_text::layout_generation());
    assert_eq!(before, serde_json::to_vec(ds.doc.as_ref()).unwrap());
    assert_eq!(kit.source_sha256, format!("{:x}", Sha256::digest(&before)));
    verify_suggested_zip(&kit, source.as_ref(), &ds, &specs, &suggested);
    eprintln!("source_sha256={} zip_bytes={} zip_sha256={:x}", kit.source_sha256, kit.bytes.len(), Sha256::digest(&kit.bytes));
}

#[test]
#[ignore = "Exact Liberation Mono Regular, exhaustive 2 x 1440 native renders with unpadded suggestions"]
fn suggested_native_zip_no_padding() {
    suggested_native_zip(Padding::None);
}

#[test]
#[ignore = "Exact Liberation Mono Regular, exhaustive 2 x 1440 native renders with one-pixel suggestions"]
fn suggested_native_zip_one_pixel() {
    suggested_native_zip(Padding::One);
}
