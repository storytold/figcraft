//! 3D transform effects in SVG export. SVG has no 3D layer transform, so the exporter writes the
//! layer with its ordinary 2D transform only: the projection contributes no geometry to the file.
//! The reference product's observed SVG for a 3D-rotated layer was blank; our contract keeps the
//! flat layer instead and `file.export` warns that the effect was left out (engine test).

use super::*;
use figcraft_color::{Color, Paint};
use figcraft_doc::{Effect, EffectKind, NodeKind, Transform3D};

/// A plain green square and a red duplicate with a visible 45° rotation about X.
fn scene() -> (Document, NodeId, NodeId) {
    let mut d = Document::new("svg 3d");
    let p = d.first_page().unwrap();
    let plain = d.create(p, NodeKind::Rectangle, "Plain", 0.0, 0.0, 300.0, 300.0).unwrap();
    d.get_mut(plain).unwrap().fills = vec![Paint::solid(Color::from_hex("00FF00").unwrap())];
    let rotated = d.create(p, NodeKind::Rectangle, "Rotated", 0.0, 0.0, 300.0, 300.0).unwrap();
    let n = d.get_mut(rotated).unwrap();
    n.fills = vec![Paint::solid(Color::from_hex("FF0000").unwrap())];
    n.effects = vec![Effect { kind: EffectKind::Transform3D(Transform3D { rotation: [45.0, 0.0, 0.0], ..Transform3D::default() }), visible: true }];
    (d, plain, rotated)
}

/// The `d` of the first `<path>` (our exports write one per fill here).
fn first_path_d(svg: &str) -> Option<&str> {
    svg.split("d=\"").nth(1)?.split('"').next()
}

/// The root `<svg>`'s width and height.
fn svg_size(svg: &str) -> (f64, f64) {
    let attr = |name: &str| -> Option<f64> {
        let rest = svg.split(&format!("{name}=\"")).nth(1)?;
        rest.split('"').next()?.parse().ok()
    };
    (attr("width").unwrap_or_default(), attr("height").unwrap_or_default())
}

#[test]
fn a_3d_rotation_leaves_the_svg_geometry_flat() {
    let (d, plain, rotated) = scene();
    let plain_svg = export_svg(&d, &[plain], &SvgOptions::default()).unwrap();
    let rotated_svg = export_svg(&d, &[rotated], &SvgOptions::default()).unwrap();
    // The plain duplicate exports its normal 300 × 300 shape.
    assert_eq!(svg_size(&plain_svg), (300.0, 300.0), "{plain_svg}");
    assert_eq!(first_path_d(&plain_svg), Some("M0 0L300 0L300 300L0 300Z"), "{plain_svg}");
    // The rotated layer's page area follows the projected bounds (300 × 300·cos 45°), but the path
    // itself is the ordinary, uninclined rectangle: the 3D projection never appears in the file.
    let (w, h) = svg_size(&rotated_svg);
    assert!((w - 300.0).abs() < 0.01 && h < 300.0 * 0.8, "the page area follows the projected shape: {w} × {h}\n{rotated_svg}");
    assert_eq!(first_path_d(&rotated_svg), Some("M0 0L300 0L300 300L0 300Z"), "no 3D geometry is written: {rotated_svg}");
    assert!(!rotated_svg.contains("0.707"), "the foreshortening matrix is absent: {rotated_svg}");
    assert!(rotated_svg.contains("fill=\"#FF0000\""), "the flat layer is still exported, not left blank: {rotated_svg}");
}
