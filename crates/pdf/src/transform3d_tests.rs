//! 3D transform effects in the PDF export: the vector path draws the projected affine, so a
//! rectangle tilted 45° about X comes out shorter than the same rectangle without the effect.

use super::*;
use crate::tests::inflated;
use figcraft_color::{Color, Paint};
use figcraft_doc::{Effect, EffectKind, NodeKind, Transform3D};

/// A 300 × 300 red square at the page origin, with a visible 3D rotation about X when asked.
fn scene(rotation: [f64; 3]) -> (Document, NodeId) {
    let mut d = Document::new("pdf 3d");
    let p = d.first_page().unwrap();
    let r = d.create(p, NodeKind::Rectangle, "Square", 0.0, 0.0, 300.0, 300.0).unwrap();
    d.get_mut(r).unwrap().fills = vec![Paint::solid(Color::from_hex("FF0000").unwrap())];
    if rotation != [0.0; 3] {
        d.get_mut(r).unwrap().effects =
            vec![Effect { kind: EffectKind::Transform3D(Transform3D { rotation, ..Transform3D::default() }), visible: true }];
    }
    (d, r)
}

/// The first page's MediaBox height from the PDF's plain text.
fn media_box_height(pdf: &[u8]) -> Option<f64> {
    let s = String::from_utf8_lossy(pdf);
    let rest = s.get(s.find("/MediaBox[")? + "/MediaBox[".len()..)?;
    let box_text = rest.get(..rest.find(']')?)?;
    box_text.split_whitespace().nth(3)?.parse().ok()
}

/// Every `cm` matrix in the content stream (a, b, c, d, e, f).
fn cm_matrices(content: &str) -> Vec<[f64; 6]> {
    let tokens: Vec<&str> = content.split_whitespace().collect();
    tokens
        .iter()
        .enumerate()
        .filter(|(i, t)| **t == "cm" && *i >= 6)
        .filter_map(|(i, _)| {
            let numbers: Vec<f64> = tokens.get(i - 6..i)?.iter().map(|v| v.parse().ok()).collect::<Option<Vec<f64>>>()?;
            <[f64; 6]>::try_from(numbers).ok()
        })
        .collect()
}

#[test]
fn a_3d_rotation_exports_a_foreshortened_vector_shape() {
    let (plain, p) = scene([0.0; 3]);
    let (tilted, t) = scene([45.0, 0.0, 0.0]);
    let plain_pdf = export_pdf(&plain, &[p], &PdfOptions::default()).unwrap();
    let tilted_pdf = export_pdf(&tilted, &[t], &PdfOptions::default()).unwrap();
    let plain_h = media_box_height(&plain_pdf).expect("plain page box");
    let tilted_h = media_box_height(&tilted_pdf).expect("tilted page box");
    assert!((plain_h - 300.0).abs() < 0.01, "the plain square's page is its 300-unit height: {plain_h}");
    assert!(tilted_h < plain_h * 0.8, "45° about X makes the exported height visibly shorter: {tilted_h} vs {plain_h}");
    assert!(tilted_h > 200.0, "the projected height is still most of the square: {tilted_h}");
    // The projection is in the content stream's transform, not a raster fallback.
    let content = inflated(&tilted_pdf);
    let cos45 = std::f64::consts::FRAC_1_SQRT_2;
    assert!(
        cm_matrices(&content).iter().any(|m| (m[0] - 1.0).abs() < 1e-3 && (m[3].abs() - cos45).abs() < 1e-3),
        "the vector path carries the cosine foreshortening: {content}"
    );
    assert!(!String::from_utf8_lossy(&tilted_pdf).contains("/Subtype/Image"), "the tilted square stays a vector drawing");
}

#[test]
fn a_preserved_parent_composes_its_childs_3d_in_pdf() {
    let scene = |preserve: bool| {
        let mut d = Document::new("pdf nested 3d");
        let p = d.first_page().unwrap();
        let parent = d.create(p, NodeKind::Frame, "Parent", 0.0, 0.0, 300.0, 300.0).unwrap();
        let child = d.create(parent, NodeKind::Rectangle, "Child", 0.0, 0.0, 300.0, 300.0).unwrap();
        d.get_mut(child).unwrap().fills = vec![Paint::solid(Color::from_hex("FF0000").unwrap())];
        d.get_mut(parent).unwrap().effects =
            vec![Effect { kind: EffectKind::Transform3D(Transform3D { rotation: [45.0, 0.0, 0.0], ..Transform3D::default() }), visible: true }];
        d.get_mut(child).unwrap().effects =
            vec![Effect { kind: EffectKind::Transform3D(Transform3D { rotation: [0.0, 45.0, 0.0], ..Transform3D::default() }), visible: true }];
        d.get_mut(parent).unwrap().preserve_3d = preserve;
        (d, p)
    };
    let (preserved, pp) = scene(true);
    let (flat, fp) = scene(false);
    let preserved_pdf = export_pdf(&preserved, &[pp], &PdfOptions::default()).unwrap();
    let flat_pdf = export_pdf(&flat, &[fp], &PdfOptions::default()).unwrap();
    let a = inflated(&preserved_pdf);
    let b = inflated(&flat_pdf);
    assert_ne!(a, b, "preserving 3D projects the composed child, not the flattened one");
    assert!(!String::from_utf8_lossy(&preserved_pdf).contains("/Subtype/Image"), "the preserved child stays vector");
}
