use super::*;
use crate::cmd::file::watchface_resources::{PixelCell, SampleRole};
use figcraft_doc::color::{Color, Paint};
use figcraft_doc::{AutoLayout, ChildLayout, CrossAlign, MainAlign, NodeKind, Sizing, TextAutoResize, TextData, Variables};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::io::{Cursor, Read};

const ROLES: [SampleRole; 5] = [SampleRole::HourHigh, SampleRole::HourLow, SampleRole::Colon, SampleRole::MinuteHigh, SampleRole::MinuteLow];
fn key(d: &Document, id: NodeId) -> NodeKey {
    NodeKey { id, guid: d.node(id).unwrap().guid }
}
pub(super) fn fixture(family: &str) -> (Arc<Document>, NodeId, WatchfaceKitFace, WatchfaceKitFace) {
    let mut d = Document::new("synthetic pair only");
    let original = d.clone();
    let page = d.pages[0];
    d.variables = serde_json::from_value::<Variables>(json!({
        "collections":[
            {"id":"extent","name":"Extent","modes":[{"id":"one","name":"One"}]},
            {"id":"palette","name":"Palette","modes":[{"id":"day","name":"Day"},{"id":"night","name":"Night"}]}
        ],
        "variables":[
            {"id":"extent","name":"Extent","collection":"extent","resolvedType":"number","values":{"one":{"type":"number","value":466.0}}},
            {"id":"radius","name":"Radius","collection":"extent","resolvedType":"number","values":{"one":{"type":"number","value":233.0}}},
            {"id":"bg","name":"BG","collection":"palette","resolvedType":"color",
                "values":{"day":{"type":"color","value":"#17233F"},"night":{"type":"color","value":"#08090B"}}},
            {"id":"fg","name":"FG","collection":"palette","resolvedType":"color",
                "values":{"day":{"type":"color","value":"#C8A170"},"night":{"type":"color","value":"#5E665D"}}}
        ]
    }))
    .unwrap();
    let mut make = |mode, x, theme: &str, bg: &str, fg: &str| {
        let dial = d.create(page, NodeKind::Frame, "explicit dial", x, 25., 466., 466.).unwrap();
        let mut t = TextData::new("08:15");
        t.style.font_family = family.into();
        t.style.font_style = "Regular".into();
        t.style.font_size = 40.;
        t.auto_resize = TextAutoResize::WidthAndHeight;
        let clock = d.create(dial, NodeKind::Text(t.into()), "explicit time", 172., 206., 122., 54.).unwrap();
        {
            let n = d.node_mut(dial).unwrap();
            n.clip = true;
            n.layout =
                Some(AutoLayout { gap: 0., padding: [0.; 4], main_align: MainAlign::Center, cross_align: CrossAlign::Center, ..Default::default() });
            n.corners.radii = [233.; 4];
            n.fills = vec![Paint::solid(Color::from_hex(bg).unwrap())];
            n.var_modes.insert("palette".into(), theme.into());
            n.bound = [("width", "extent"), ("height", "extent"), ("cornerRadius", "radius"), ("fill", "bg")]
                .into_iter()
                .map(|(a, b)| (a.into(), b.into()))
                .collect();
        }
        {
            let n = d.node_mut(clock).unwrap();
            n.child_layout = ChildLayout { sizing_h: Sizing::Hug, sizing_v: Sizing::Hug, ..Default::default() };
            n.fills = vec![Paint::solid(Color::from_hex(fg).unwrap())];
            n.bound.insert("fill".into(), "fg".into());
        }
        let slots = ROLES
            .into_iter()
            .enumerate()
            .map(|(i, role)| TimeSlot { role, cell: PixelCell { x: 172 + i as u32 * 24, y: 195, width: 24, height: 76 } })
            .collect();
        WatchfaceKitFace { mode, root: key(&d, dial), text: key(&d, clock), slots }
    };
    let active = make(SampleMode::Active, 15., "day", "17233F", "C8A170");
    let aod = make(SampleMode::Aod, 500., "night", "08090B", "5E665D");
    crate::normalize(&mut d, &original);
    (Arc::new(d), page, active, aod)
}

#[test]
fn preflight_rejects_unknown_target_stale_source_wrong_mode_and_reused_identity_without_changes() {
    let (source, page, mut active, aod) = fixture("missing font deliberately");
    let before = serde_json::to_vec(source.as_ref()).unwrap();
    assert!(matches!(build_watchface_kit_bytes(&source, &source, page, "HWHD13", &active, &aod), Err(WatchfaceKitError::UnknownTarget)));
    let stale = Arc::new(source.as_ref().clone());
    assert!(matches!(build_watchface_kit_bytes(&source, &stale, page, "HWHD09", &active, &aod), Err(WatchfaceKitError::StaleSource)));
    active.mode = SampleMode::Aod;
    assert!(matches!(build_watchface_kit_bytes(&source, &source, page, "HWHD09", &active, &aod), Err(WatchfaceKitError::Mode)));
    active.mode = SampleMode::Active;
    active.text = aod.text;
    assert!(matches!(build_watchface_kit_bytes(&source, &source, page, "HWHD09", &active, &aod), Err(WatchfaceKitError::Identity)));
    assert_eq!(serde_json::to_vec(source.as_ref()).unwrap(), before);
}

#[test]
fn preflight_rejects_duplicate_persistent_guids_with_matching_keys() {
    let (mut source, page, active, mut aod) = fixture("FigCraft Kit Missing Font 829");
    // Different node IDs, but the supplied keys exactly match a malformed shared GUID.
    assert_ne!(active.text.id, aod.text.id);
    aod.text.guid = active.text.guid;
    Arc::make_mut(&mut source).node_mut(aod.text.id).unwrap().guid = aod.text.guid;
    assert_eq!(source.node(aod.text.id).unwrap().guid, aod.text.guid);
    assert!(source.validate().is_empty());
    let before = serde_json::to_vec(source.as_ref()).unwrap();
    assert!(matches!(build_watchface_kit_bytes(&source, &source, page, "HWHD09", &active, &aod), Err(WatchfaceKitError::Identity)));
    assert_eq!(serde_json::to_vec(source.as_ref()).unwrap(), before);
}

#[test]
fn preflight_rejects_bad_slots_and_missing_font_before_any_package() {
    let (source, page, mut active, aod) = fixture("FigCraft Kit Missing Font 829");
    let before = serde_json::to_vec(source.as_ref()).unwrap();
    active.slots[1].cell.x = active.slots[0].cell.x;
    assert!(matches!(build_watchface_kit_bytes(&source, &source, page, "HWHD09", &active, &aod), Err(WatchfaceKitError::Geometry)));
    active.slots[1].cell.x = active.slots[0].cell.x + 24;
    assert!(matches!(build_watchface_kit_bytes(&source, &source, page, "HWHD09", &active, &aod), Err(WatchfaceKitError::Font)));
    assert_eq!(serde_json::to_vec(source.as_ref()).unwrap(), before);
}

#[test]
#[ignore = "Requires installed exact Liberation Mono Regular; exhaustive native two-mode 2880-minute export integration"]
fn native_pair_exhaustive_zip_has_exact_hashes_dimensions_roles_and_source_provenance() {
    figcraft_text::scan_system_fonts();
    let (source, page, active, aod) = fixture("Liberation Mono");
    let before = serde_json::to_vec(source.as_ref()).unwrap();
    let result = build_watchface_kit_bytes(&source, &source, page, "HWHD09", &active, &aod).unwrap();
    assert_eq!(result.source_sha256, format!("{:x}", Sha256::digest(&before)));
    let mut zip = zip::ZipArchive::new(Cursor::new(result.bytes)).unwrap();
    assert_eq!(zip.len(), 63);
    let mut meta = String::new();
    zip.by_name("manifest.json").unwrap().read_to_string(&mut meta).unwrap();
    let manifest: serde_json::Value = serde_json::from_str(&meta).unwrap();
    assert_eq!(manifest["target"], "HWHD09");
    assert_eq!(manifest["stage"], "A_NATIVE_REFERENCE");
    assert_eq!(manifest["vendor_hwt"], false);
    assert_eq!(manifest["source_document_sha256"], result.source_sha256);
    let modes = manifest["modes"].as_array().unwrap();
    assert_eq!(modes.len(), 2);
    assert_eq!(modes[0]["mode"], "active");
    assert_eq!(modes[1]["mode"], "aod");
    for mode in modes {
        assert_eq!(mode["observed_minutes"], 1440);
        assert_eq!(mode["exhaustive_hhmm"], true);
        let items = mode["resources"].as_array().unwrap();
        assert_eq!(items.len(), 31);
        for item in items {
            let path = item["path"].as_str().unwrap();
            let mut bytes = Vec::new();
            zip.by_name(path).unwrap().read_to_end(&mut bytes).unwrap();
            assert_eq!(item["sha256"], format!("{:x}", Sha256::digest(&bytes)));
            assert_eq!(item["bytes"], bytes.len());
            let img = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png).unwrap();
            assert_eq!(u64::from(img.width()), item["width"].as_u64().unwrap());
            assert_eq!(u64::from(img.height()), item["height"].as_u64().unwrap());
        }
    }
    assert_eq!(serde_json::to_vec(source.as_ref()).unwrap(), before);
}
