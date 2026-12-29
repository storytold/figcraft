//! The `export` tool passes a PDF's image quality on to the export.

use crate::common::Client;
use serde_json::json;

#[test]
fn pdf_quality_reaches_the_export() {
    let mut c = Client::new();
    let id = c.create(json!({"type": "rectangle", "x": 0, "y": 0, "width": 24, "height": 16}));
    for quality in ["low", "medium", "high"] {
        let r = c.call("export", json!({"ids": [id], "format": "pdf", "pdfQuality": quality}));
        assert_eq!(r["isError"], false, "{quality}: {r}");
    }
    // A value the export refuses: dropped on the way, it would export at the default instead.
    assert!(c.err("export", json!({"ids": [id], "format": "pdf", "pdfQuality": "best"})).contains("pdfQuality"));
}
