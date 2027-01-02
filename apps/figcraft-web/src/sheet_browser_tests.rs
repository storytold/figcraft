//! `design.sheet` in a browser (`packaging/web/README.md`), where `std`'s clock panics.

use base64::Engine as _;
use figcraft_engine::Session;
use serde_json::json;
use wasm_bindgen_test::wasm_bindgen_test;

#[wasm_bindgen_test]
fn a_contact_sheet_has_a_picture_and_the_problems() {
    // A build without craft-fonts has no others: egui's, as the page has no installed ones.
    let families: Vec<String> =
        egui::FontDefinitions::default().font_data.values().flat_map(|f| figcraft_text::load_font_bytes((*f.font).as_ref().to_vec())).collect();
    let family = families.iter().find(|f| f.starts_with("Ubuntu")).unwrap();
    let mut s = Session::new();
    let frame = s.execute("node.create", &json!({"type": "frame", "name": "Cover", "x": 0, "y": 0, "width": 300, "height": 200})).unwrap();
    let text = json!({"text": "This line is far too long for the frame it is in", "parent": frame["id"], "x": 200, "y": 20, "props": {"fontFamily": family}});
    s.execute("text.create", &text).unwrap();
    let r = s.execute("design.sheet", &json!({})).unwrap();
    let png = base64::engine::general_purpose::STANDARD.decode(r["data"].as_str().unwrap()).unwrap();
    assert!(png.starts_with(b"\x89PNG"));
    assert_eq!(r["checked"], 1);
    assert!(r["findings"].as_array().unwrap().iter().any(|f| f["rule"] == "layout.text-outside"), "{}", r["findings"]);
}
