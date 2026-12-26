//! Public synthetic native regression: no external design, assets, file, or environment variable.
use super::bound_digital::{BoundDigitalError, resolve_centered_bound_digital_snapshot};
use super::core::{DigitalFormat, Time};
use super::*;
use figcraft_doc::color::{Color, Paint};
use figcraft_doc::{AutoLayout, ChildLayout, CrossAlign, MainAlign, Sizing, TextData, VariableValue, Variables};
use serde_json::json;

const CAPS: Capabilities = Capabilities { seconds: false, aod: true, battery: false, steps: false };

fn key(doc: &Document, id: NodeId) -> NodeKey {
    NodeKey { id, guid: doc.node(id).unwrap().guid }
}

fn fixture() -> (Arc<Document>, NodeId, NodeKey, NodeKey, NodeId) {
    let mut d = Document::new("synthetic centered clock");
    let original = d.clone();
    let page = d.first_page().unwrap();
    let dial = d.create(page, NodeKind::Frame, "dial", 15.0, 25.0, 320.0, 320.0).unwrap();
    let adjacent = d.create(page, NodeKind::Rectangle, "unrelated", 360.0, 10.0, 30.0, 40.0).unwrap();
    let mut td = TextData::new("08:15");
    td.style.font_size = 32.0;
    td.auto_resize = TextAutoResize::WidthAndHeight;
    let clock = d.create(dial, NodeKind::Text(td.into()), "display", 110.0, 140.0, 100.0, 40.0).unwrap();
    d.variables = serde_json::from_value::<Variables>(json!({
        "collections":[
            {"id":"palette","name":"Palette","modes":[{"id":"light","name":"Light"},{"id":"dim","name":"Dim"}]},
            {"id":"extent","name":"Extent","modes":[{"id":"standard","name":"Standard"}]}
        ],
        "variables":[
            {"id":"dialFill","name":"Dial","collection":"palette","resolvedType":"color",
                "values":{"light":{"type":"color","value":"#F0E8D0"},"dim":{"type":"color","value":"#17233F"}}},
            {"id":"displayFill","name":"Display","collection":"palette","resolvedType":"color",
                "values":{"light":{"type":"color","value":"#162544"},"dim":{"type":"color","value":"#C8A170"}}},
            {"id":"diameter","name":"Diameter","collection":"extent","resolvedType":"number",
                "values":{"standard":{"type":"number","value":320.0}}},
            {"id":"radius","name":"Radius","collection":"extent","resolvedType":"number",
                "values":{"standard":{"type":"number","value":160.0}}}
        ]
    }))
    .unwrap();
    d.node_mut(page).unwrap().var_modes.insert("palette".into(), "dim".into());
    {
        let r = d.node_mut(dial).unwrap();
        r.clip = true;
        r.layout =
            Some(AutoLayout { gap: 0.0, padding: [0.0; 4], main_align: MainAlign::Center, cross_align: CrossAlign::Center, ..AutoLayout::default() });
        r.corners.radii = [160.0; 4];
        r.fills = vec![Paint::solid(Color::from_hex("17233F").unwrap())];
        r.bound = [("width", "diameter"), ("height", "diameter"), ("cornerRadius", "radius"), ("fill", "dialFill")]
            .into_iter()
            .map(|(a, b)| (a.into(), b.into()))
            .collect();
    }
    {
        let t = d.node_mut(clock).unwrap();
        t.child_layout = ChildLayout { sizing_h: Sizing::Hug, sizing_v: Sizing::Hug, ..ChildLayout::default() };
        t.fills = vec![Paint::solid(Color::from_hex("C8A170").unwrap())];
        t.bound.insert("fill".into(), "displayFill".into());
    }
    crate::normalize(&mut d, &original);
    assert!(d.validate().is_empty());
    let root = key(&d, dial);
    let text = key(&d, clock);
    (Arc::new(d), page, root, text, adjacent)
}

#[test]
fn synthetic_centered_clock_transitions_preserve_mode_layout_and_source() {
    let (source, page, root, text, adjacent) = fixture();
    let before = serde_json::to_vec(source.as_ref()).unwrap();
    let src_text = source.node(text.id).unwrap();
    for (h, m, expected) in [(23, 59, "23:59"), (0, 0, "00:00"), (8, 15, "08:15")] {
        for mode in [Mode::Active, Mode::Aod] {
            let result = resolve_centered_bound_digital_snapshot(&source, page, root, text, Time::new(h, m, 59, 999).unwrap(), mode).unwrap();
            assert_eq!(result.root, root);
            assert_eq!(result.text, text);
            assert_eq!(result.role, Role::Digital(DigitalFormat::HourMinute));
            assert_eq!(result.mode, mode);
            assert_eq!(result.root_modes.get("palette").map(String::as_str), Some("dim"));
            assert_eq!(result.root_modes.get("extent").map(String::as_str), Some("standard"));
            assert_eq!(result.text_modes.get("palette").map(String::as_str), Some("dim"));
            let shown = result.document;
            let t = shown.node(text.id).unwrap();
            assert_eq!(t.kind.text().unwrap().characters, expected);
            assert_eq!(t.bound, src_text.bound);
            assert_eq!(t.child_layout, src_text.child_layout);
            assert_eq!(t.fills[0].solid_color(), src_text.fills[0].solid_color());
            assert_eq!(shown.node(root.id), source.node(root.id));
            assert_eq!(shown.node(adjacent), source.node(adjacent));
            let m = t.transform.as_coeffs();
            assert!((m[4] + t.width / 2.0 - 160.0).abs() < 0.01);
            assert!((m[5] + t.height / 2.0 - 160.0).abs() < 0.01);
            assert!(t.width.hypot(t.height) <= 320.01);
            assert!(!Arc::ptr_eq(&source, &shown));
        }
    }
    assert_eq!(serde_json::to_vec(source.as_ref()).unwrap(), before);
}

#[test]
fn synthetic_legacy_plan_stays_strict_and_identity_is_explicit() {
    let (source, page, root, text, _) = fixture();
    let spec = LayerSpec {
        key: text,
        role: Role::Digital(DigitalFormat::HourMinute),
        pivot: PointMilli { x: 0, y: 0 },
        anchor: PointMilli { x: 0, y: 0 },
        authored_angle: None,
    };
    assert!(matches!(PreviewPlan::prepare(source.clone(), page, root, &[spec], CAPS, FaceMode::Digital), Err(PreviewError::InvalidRoot)));
    let time = Time::new(12, 34, 0, 0).unwrap();
    assert!(matches!(resolve_centered_bound_digital_snapshot(&source,page,root,NodeKey{guid:NodeGuid::ZERO,..text},time,Mode::Aod),
        Err(BoundDigitalError::Identity(PreviewError::StaleNode(id))) if id==text.id));
    assert!(matches!(
        resolve_centered_bound_digital_snapshot(&source, root.id, root, text, time, Mode::Aod),
        Err(BoundDigitalError::Identity(PreviewError::InvalidRoot))
    ));
}

#[test]
fn synthetic_rejects_missing_mode_wrong_type_stale_cache_and_alias() {
    let (source, page, root, text, _) = fixture();
    let time = Time::new(12, 34, 0, 0).unwrap();
    let check = |d: Document, expected: NodeId, field: &'static str| {
        let d = Arc::new(d);
        let before = serde_json::to_vec(d.as_ref()).unwrap();
        assert!(matches!(resolve_centered_bound_digital_snapshot(&d,page,root,text,time,Mode::Aod),
            Err(BoundDigitalError::InvalidBinding{node,field:f}) if node==expected && f==field));
        assert_eq!(serde_json::to_vec(d.as_ref()).unwrap(), before);
    };
    let mut missing = source.as_ref().clone();
    missing.node_mut(page).unwrap().var_modes.insert("palette".into(), "missing".into());
    check(missing, root.id, "fill");
    let mut wrong_type = source.as_ref().clone();
    wrong_type.variables.variables.iter_mut().find(|v| v.id == "displayFill").unwrap().values.insert("dim".into(), VariableValue::Number(1.0));
    check(wrong_type, text.id, "fill");
    let mut stale = source.as_ref().clone();
    stale.variables.variables.iter_mut().find(|v| v.id == "diameter").unwrap().values.insert("standard".into(), VariableValue::Number(300.0));
    check(stale, root.id, "width");
    let mut alias = source.as_ref().clone();
    alias
        .variables
        .variables
        .iter_mut()
        .find(|v| v.id == "displayFill")
        .unwrap()
        .values
        .insert("dim".into(), VariableValue::Alias("dialFill".into()));
    check(alias, text.id, "fill");
}
// Append to public synthetic test module, after its independent fixture passes.
#[test]
fn synthetic_missing_multi_mode_context_is_not_a_default() {
    let (source, page, root, text, _) = fixture();
    let mut missing = source.as_ref().clone();
    missing.node_mut(page).unwrap().var_modes.remove("palette");
    let missing = Arc::new(missing);
    let before = serde_json::to_vec(missing.as_ref()).unwrap();
    assert!(matches!(resolve_centered_bound_digital_snapshot(&missing,page,root,text,Time::new(12,34,0,0).unwrap(),Mode::Aod),
        Err(BoundDigitalError::InvalidBinding{node,field:"fill"}) if node==root.id));
    assert_eq!(serde_json::to_vec(missing.as_ref()).unwrap(), before);
}

#[test]
fn synthetic_sample_may_change_characters_but_no_other_text_metadata() {
    let (source, page, root, text, _) = fixture();
    let mut expected = source.node(text.id).unwrap().kind.text().unwrap().clone();
    expected.characters = "23:59".into(); // intentionally not replace_range
    let shown = resolve_centered_bound_digital_snapshot(&source, page, root, text, Time::new(23, 59, 0, 0).unwrap(), Mode::Aod).unwrap();
    let actual = shown.document.node(text.id).unwrap().kind.text().unwrap();
    assert_eq!(serde_json::to_vec(actual).unwrap(), serde_json::to_vec(&expected).unwrap());
}
// Add to the independent synthetic fixture module before running RED and GREEN.
#[test]
fn synthetic_missing_multi_mode_with_default_cached_fills_is_rejected() {
    let (source, page, root, text, _) = fixture();
    let mut d = source.as_ref().clone();
    d.node_mut(page).unwrap().var_modes.remove("palette");
    // Deliberately make cached colors agree with the first/default collection mode.
    // This distinguishes explicit context validation from a stale-cache refusal.
    d.node_mut(root.id).unwrap().fills = vec![Paint::solid(Color::from_hex("F0E8D0").unwrap())];
    d.node_mut(text.id).unwrap().fills = vec![Paint::solid(Color::from_hex("162544").unwrap())];
    let source = Arc::new(d);
    let before = serde_json::to_vec(source.as_ref()).unwrap();
    assert!(matches!(resolve_centered_bound_digital_snapshot(&source,page,root,text,Time::new(23,59,0,0).unwrap(),Mode::Aod),
        Err(BoundDigitalError::InvalidBinding{node,field:"fill"}) if node==root.id));
    assert_eq!(serde_json::to_vec(source.as_ref()).unwrap(), before);
}

#[test]
fn synthetic_large_metadata_is_rejected_by_resolver_before_snapshot() {
    let (source, page, root, text, _) = fixture();
    let mut d = source.as_ref().clone();
    d.name = "x".repeat(8 * 1024 * 1024 + 1);
    let source = Arc::new(d);
    assert!(matches!(
        resolve_centered_bound_digital_snapshot(&source, page, root, text, Time::new(23, 59, 0, 0).unwrap(), Mode::Aod),
        Err(BoundDigitalError::Budget)
    ));
}

#[test]
fn synthetic_stale_centered_measure_and_dirty_sibling_keep_source_unchanged() {
    let (source, page, root, text, adjacent) = fixture();
    let mut d = source.as_ref().clone();
    let t = d.node_mut(text.id).unwrap();
    t.width = 80.;
    t.height = 30.;
    t.transform = figcraft_geom::Affine::translate((120., 145.));
    d.node_mut(adjacent).unwrap().name = "unrelated pending edit".into();
    let source = Arc::new(d);
    let before = serde_json::to_vec(source.as_ref()).unwrap();
    // Include the unchanged sample: force fresh native geometry from stale-but-centered cache.
    let shown = resolve_centered_bound_digital_snapshot(&source, page, root, text, Time::new(8, 15, 0, 0).unwrap(), Mode::Aod).unwrap();
    let node = shown.document.node(text.id).unwrap();
    let data = node.kind.text().unwrap();
    let layout = figcraft_text::layout(data, None, None);
    assert!((node.width - layout.width.ceil().max(1.)).abs() <= 1e-6);
    assert!((node.height - layout.height.max(1.)).abs() <= 1e-6);
    assert_eq!(shown.document.node(adjacent), source.node(adjacent));
    assert_eq!(serde_json::to_vec(source.as_ref()).unwrap(), before);
}
