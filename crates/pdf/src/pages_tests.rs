//! A PDF's pages as pictures (`pages::page_pictures`): one per page in order, at the page's size,
//! up to a cap; damaged and password-protected files refused with their reason.

use super::*;
use crate::pages::{PagesError, is_pdf, page_pictures};
use figcraft_color::{Color, Paint};

/// A PDF of one page per `(width, height, colour)`, exported from frames filled with the colour.
fn pdf_of(pages: &[(f64, f64, &str)]) -> Vec<u8> {
    let mut d = Document::new("pages");
    let p = d.first_page().unwrap_or(NodeId(0));
    let frames: Vec<NodeId> = pages
        .iter()
        .enumerate()
        .map(|(i, (w, h, hex))| {
            let f = d.create(p, figcraft_doc::NodeKind::Frame, "F", i as f64 * 1000.0, 0.0, *w, *h).unwrap();
            d.get_mut(f).unwrap().fills = vec![Paint::solid(Color::from_hex(hex).unwrap())];
            f
        })
        .collect();
    export_pdf(&d, &frames, &PdfOptions::default()).unwrap()
}

/// The middle pixel of a PNG.
fn middle(png: &[u8]) -> [u8; 4] {
    let p = figcraft_render::Pixmap::decode_png(png).unwrap();
    let c = p.pixel(p.width() / 2, p.height() / 2).unwrap();
    [c.red(), c.green(), c.blue(), c.alpha()]
}

#[test]
fn every_page_comes_in_order_at_its_size() {
    let pdf = pdf_of(&[(200.0, 100.0, "ff0000"), (120.0, 300.0, "00ff00"), (50.0, 50.0, "0000ff")]);
    assert!(is_pdf(&pdf));
    let got = page_pictures(&pdf, 10).unwrap();
    assert_eq!(got.total, 3);
    let sizes: Vec<(f64, f64)> = got.pages.iter().map(|p| (p.width.round(), p.height.round())).collect();
    assert_eq!(sizes, [(200.0, 100.0), (120.0, 300.0), (50.0, 50.0)]);
    let colours: Vec<[u8; 4]> = got.pages.iter().map(|p| middle(&p.png)).collect();
    assert_eq!(colours, [[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255]]);
    // Drawn finer than one pixel a point, so a page stays sharp zoomed in.
    let first = figcraft_render::Pixmap::decode_png(&got.pages[0].png).unwrap();
    assert!(f64::from(first.width()) > got.pages[0].width);
}

#[test]
fn pages_past_the_cap_are_counted_not_drawn() {
    let pdf = pdf_of(&[(40.0, 40.0, "ff0000"), (40.0, 40.0, "00ff00"), (40.0, 40.0, "0000ff")]);
    let got = page_pictures(&pdf, 2).unwrap();
    assert_eq!((got.pages.len(), got.total), (2, 3));
    assert_eq!(middle(&got.pages[1].png), [0, 255, 0, 255]);
}

#[test]
fn a_huge_page_is_drawn_smaller_than_its_points() {
    let pdf = pdf_of(&[(10_000.0, 500.0, "ff0000")]);
    let page = &page_pictures(&pdf, 1).unwrap().pages[0];
    let p = figcraft_render::Pixmap::decode_png(&page.png).unwrap();
    assert!(p.width() <= crate::pages::MAX_SIDE_PX as u32 && page.width.round() == 10_000.0);
}

#[test]
fn damaged_files_are_refused() {
    let pdf = pdf_of(&[(40.0, 40.0, "ff0000")]);
    for bad in [&b"not a pdf at all"[..], b"", &pdf[..pdf.len() / 3]] {
        assert_eq!(page_pictures(bad, 5).unwrap_err(), PagesError::Damaged);
    }
    assert!(!is_pdf(b"\x89PNG\r\n"));
}

/// A one-page PDF under the standard security handler whose user password isn't empty.
fn password_protected() -> Vec<u8> {
    let hex = |b: &str| b.repeat(32);
    let objects = [
        "<</Type/Catalog/Pages 2 0 R>>".to_string(),
        "<</Type/Pages/Kids[3 0 R]/Count 1>>".to_string(),
        "<</Type/Page/Parent 2 0 R/MediaBox[0 0 10 10]>>".to_string(),
        format!("<</Filter/Standard/V 1/R 2/O<{}>/U<{}>/P -4>>", hex("11"), hex("22")),
    ];
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (i, o) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend(format!("{} 0 obj\n{o}\nendobj\n", i + 1).bytes());
    }
    let xref = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).bytes());
    for o in offsets {
        out.extend(format!("{o:010} 00000 n \n").bytes());
    }
    let id = "33".repeat(16);
    out.extend(format!("trailer\n<</Size {}/Root 1 0 R/Encrypt 4 0 R/ID[<{id}><{id}>]>>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1).bytes());
    out
}

#[test]
fn a_password_protected_file_is_refused_as_such() {
    let err = page_pictures(&password_protected(), 5).unwrap_err();
    assert_eq!(err, PagesError::Encrypted);
    assert!(err.to_string().contains("password"));
}
