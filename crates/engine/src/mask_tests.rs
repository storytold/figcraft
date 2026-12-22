//! Mask types through the session: the prop, inspection, undo, junk.

use serde_json::json;

use crate::Session;
use crate::params::id_of;

#[test]
fn mask_type_prop_inspects_and_undoes() {
    let mut s = Session::new();
    let m = id_of(&s.execute("shape.ellipse", &json!({"x": 0, "y": 0, "width": 50, "height": 50})).unwrap()["id"]).unwrap();
    let r = id_of(&s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 100, "height": 100})).unwrap()["id"]).unwrap();
    s.execute("object.mask", &json!({"ids": [m, r]})).unwrap();
    s.execute("node.set", &json!({"id": m, "props": {"maskType": "luminance"}})).unwrap();
    assert_eq!(s.doc().unwrap().node(m).unwrap().mask_type, figcraft_doc::MaskType::Luminance);
    let v = s.execute("node.get", &json!({"id": m})).unwrap();
    assert_eq!(v["maskType"], json!("luminance"), "{v}");
    s.undo().unwrap();
    assert_eq!(s.doc().unwrap().node(m).unwrap().mask_type, figcraft_doc::MaskType::Alpha);
    for bad in [json!("sparkly"), json!(3), json!(null)] {
        assert!(s.execute("node.set", &json!({"id": m, "props": {"maskType": bad}})).is_err());
    }
    // Old documents (no field) load as alpha masks; alpha isn't written back out.
    let json = serde_json::to_string(s.doc().unwrap().node(m).unwrap()).unwrap();
    assert!(!json.contains("maskType"));
}

#[test]
fn show_mask_prop_inspects_and_undoes() {
    let mut s = Session::new();
    let m = id_of(&s.execute("shape.ellipse", &json!({"x": 0, "y": 0, "width": 50, "height": 50})).unwrap()["id"]).unwrap();
    let r = id_of(&s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 100, "height": 100})).unwrap()["id"]).unwrap();
    s.execute("object.mask", &json!({"ids": [m, r]})).unwrap();
    assert_eq!(s.execute("node.get", &json!({"id": m})).unwrap()["showMask"], json!(false));
    s.execute("node.set", &json!({"id": m, "props": {"showMask": true}})).unwrap();
    assert!(s.doc().unwrap().node(m).unwrap().show_mask);
    assert_eq!(s.execute("node.get", &json!({"id": m})).unwrap()["showMask"], json!(true));
    s.undo().unwrap();
    assert!(!s.doc().unwrap().node(m).unwrap().show_mask);
    assert!(s.execute("node.set", &json!({"id": m, "props": {"showMask": "yes"}})).is_err());
}

#[test]
fn a_shown_mask_inside_a_mask_takes_clicks_for_it() {
    // A mask group (a shown mask at 0..50 over a rectangle at 25..100) masking a green layer: at
    // x = 10 only the shown mask draws in it, so the green shows and is picked there, unless the
    // shown mask is fully transparent and draws nothing.
    for opacity in [1.0, 0.0] {
        shown_mask_inside_a_mask_picks(opacity);
    }
}

fn shown_mask_inside_a_mask_picks(opacity: f64) {
    let mut s = Session::new();
    let page = s.page().unwrap();
    let rect = |s: &mut Session, x: f64, w: f64| {
        id_of(&s.execute("shape.rectangle", &json!({"x": x, "y": 0, "width": w, "height": 100})).unwrap()["id"]).unwrap()
    };
    let k = rect(&mut s, 0.0, 50.0);
    let r = rect(&mut s, 25.0, 75.0);
    let g = id_of(&s.execute("object.mask", &json!({"ids": [k, r]})).unwrap()["id"]).unwrap();
    s.execute("node.set", &json!({"id": k, "props": {"showMask": true, "opacity": opacity}})).unwrap();
    let green = rect(&mut s, 0.0, 100.0);
    s.execute("object.mask", &json!({"ids": [g, green]})).unwrap();
    // At x = 80 the rectangle is masked out of the mask group: nothing shows the green there.
    for (x, shows) in [(10.0, opacity > 0.0), (80.0, false)] {
        let hit = s.doc().unwrap().hit_test(page, figcraft_geom::Point::new(x, 50.0), 0.0, None);
        assert_eq!(hit == Some(green), shows, "opacity {opacity}, x = {x}: {hit:?}");
        let layers = s.execute("select.layersAt", &json!({"x": x, "y": 50})).unwrap();
        let picked = layers["layers"].as_array().unwrap().iter().any(|l| id_of(&l["id"]) == Some(green));
        assert_eq!(picked, shows, "opacity {opacity}, x = {x}: {layers}");
    }
}
