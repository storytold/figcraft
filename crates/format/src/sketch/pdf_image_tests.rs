//! Image fills whose picture is a PDF: they show its first page instead of the missing-image
//! placeholder.

use figcraft_doc::Document;
use figcraft_doc::color::{ImagePaint, PaintKind};
use serde_json::{Value, json};

use super::fixture::*;
use super::import;

/// A board with one 100 × 50 layer per fill, "L0" on, in a file whose picture `v1.pdf` is `pdf`.
fn open(pdf: &[u8], fills: &[Value]) -> (Document, Vec<String>) {
    let layers = fills.iter().enumerate().map(|(i, f)| styled(rect(&format!("L{i}"), 0.0, 0.0, 100.0, 50.0), "fills", json!([f]))).collect();
    let board = artboard("A", "Board", 0.0, 0.0, 400.0, 400.0, layers);
    import(&sketch_zip("50.2", 103, document(&["P"]), &[page("P", "Page", vec![board])], &[("images/v1.pdf", pdf)]), "f").unwrap()
}

fn picture<'d>(doc: &'d Document, name: &str) -> &'d ImagePaint {
    let layer = doc.nodes().find(|n| n.name == name).unwrap();
    match &layer.fills[0].kind {
        PaintKind::Image(paint) => paint,
        other => panic!("{other:?}"),
    }
}

/// A one-page PDF, 40 × 20 points: the left half red, the right half blue at half opacity in its
/// lower half and empty in its upper half.
fn half_red_pdf() -> Vec<u8> {
    let content = "1 0 0 rg 0 0 20 20 re f /G gs 0 0 1 rg 20 0 20 10 re f";
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 40 20] /Contents 4 0 R /Resources << /ExtGState << /G << /ca 0.5 >> >> >> >>".to_owned(),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()),
    ];
    let mut pdf = b"%PDF-1.4\n".to_vec();
    let mut starts = Vec::new();
    for (i, object) in objects.iter().enumerate() {
        starts.push(pdf.len());
        pdf.extend(format!("{} 0 obj\n{object}\nendobj\n", i + 1).bytes());
    }
    let table = pdf.len();
    pdf.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).bytes());
    for start in starts {
        pdf.extend(format!("{start:010} 00000 n \n").bytes());
    }
    pdf.extend(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{table}\n%%EOF\n", objects.len() + 1).bytes());
    pdf
}

fn fill(mode: i64) -> serde_json::Value {
    json!({"_class": "fill", "isEnabled": true, "fillType": 4, "patternFillType": mode, "patternTileScale": 1.5,
        "image": {"_class": "MSJSONFileReference", "_ref": "images/v1.pdf"}})
}

#[test]
fn a_pdf_picture_shows_its_page() {
    let (doc, _) = open(&half_red_pdf(), &[fill(1)]);
    let data = &doc.images[&picture(&doc, "L0").image];
    // A small page is drawn large enough for a 3x export, and keeps its shape.
    assert_eq!((data.width, data.height), (1024, 512));
    let picture = image::load_from_memory(&data.bytes().unwrap()).unwrap().to_rgba8();
    assert_eq!(picture.get_pixel(256, 256).0, [255, 0, 0, 255]);
    assert_eq!(picture.get_pixel(768, 128).0, [0, 0, 0, 0]);
    let [red, green, blue, alpha] = picture.get_pixel(768, 384).0;
    assert!(red <= 1 && green <= 1 && blue >= 254 && alpha.abs_diff(128) <= 1, "{red} {green} {blue} {alpha}");
}

/// A repeating picture keeps its size: the page's points times the fill's own scale.
#[test]
fn a_repeating_pdf_picture_keeps_its_size() {
    let (doc, _) = open(&half_red_pdf(), &[fill(0), fill(1)]);
    let paint = picture(&doc, "L0");
    let tile = f64::from(doc.images[&paint.image].width) * paint.scale;
    assert!((tile - 60.0).abs() < 1e-9, "{tile}");
}

/// A PDF that can't be read shows the placeholder, as any other broken picture does.
#[test]
fn a_broken_pdf_picture_shows_the_placeholder() {
    let (doc, warnings) = open(b"%PDF-1.4\n nothing", &[fill(1)]);
    assert!(doc.images.contains_key(&picture(&doc, "L0").image));
    assert!(warnings.iter().any(|w| w.contains("placeholder") || w.contains("missing")), "{warnings:?}");
}
