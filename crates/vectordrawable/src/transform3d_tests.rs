//! A 3D transform has no Vector Drawable equivalent: the shape is drawn as its 2D projection and
//! the skip is reported, naming the layer.

use figcraft_doc::{Effect, EffectKind, Transform3D};

use crate::Compat;
use crate::tests::{doc, elements, export, rect, tagged};

#[test]
fn a_3d_transform_is_left_out_with_a_warning_naming_the_layer() {
    let (mut d, p) = doc();
    let r = rect(&mut d, p, "Tilted", 0.0, 0.0, 40.0, 30.0, "FF0000");
    d.get_mut(r).unwrap().effects = vec![Effect {
        kind: EffectKind::Transform3D(Transform3D { rotation: [45.0, 0.0, 0.0], origin: [50.0, 0.0], ..Transform3D::default() }),
        visible: true,
    }];
    let out = export(&d, &[r], Compat::BestEffort);
    assert!(out.warnings.iter().any(|w| w.contains("3D transform") && w.contains("Tilted")), "{:?}", out.warnings);
    // The shape is still drawn; only the 3D effect is missing.
    assert!(!tagged(&elements(&out.xml), "path").is_empty(), "{}", out.xml);
}

#[test]
fn a_plain_rectangle_gets_no_3d_transform_warning() {
    let (mut d, p) = doc();
    let r = rect(&mut d, p, "Plain", 0.0, 0.0, 40.0, 30.0, "FF0000");
    let out = export(&d, &[r], Compat::BestEffort);
    assert!(!out.warnings.iter().any(|w| w.contains("3D transform")), "{:?}", out.warnings);
}
