//! A PDF placed on a board in a file shared on a server open to the public, with its default
//! settings: its pages come in only as far as one message the server takes carries them, and the
//! others in the session get every page's picture.

use serde_json::json;

use crate::config::Config;
use crate::test_util::{TempDir, config, join, live, pump, session};

/// A PDF of `n` pages 560 points square, each showing its own picture of noise (no compression
/// shrinks it) at the pixels a page is drawn at: several MB of picture a page.
fn noisy_pdf(n: usize) -> Vec<u8> {
    const SIDE: usize = 1120;
    let mut objects: Vec<Vec<u8>> = vec![
        b"<</Type/Catalog/Pages 2 0 R>>".to_vec(),
        format!("<</Type/Pages/Count {n}/Kids[{}]>>", (0..n).map(|i| format!("{} 0 R", 3 + i * 3)).collect::<Vec<_>>().join(" ")).into_bytes(),
    ];
    let mut x = 0x9E37_79B9_7F4A_7C15u64;
    for i in 0..n {
        let (content, image) = (4 + i * 3, 5 + i * 3);
        objects.push(
            format!("<</Type/Page/Parent 2 0 R/MediaBox[0 0 560 560]/Resources<</XObject<</Im {image} 0 R>>>>/Contents {content} 0 R>>").into_bytes(),
        );
        let draw = b"q 560 0 0 560 0 0 cm /Im Do Q";
        objects.push([format!("<</Length {}>>stream\n", draw.len()).as_bytes(), draw, b"\nendstream"].concat());
        let pixels: Vec<u8> = (0..SIDE * SIDE * 3)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                x as u8
            })
            .collect();
        let head = format!(
            "<</Type/XObject/Subtype/Image/Width {SIDE}/Height {SIDE}/ColorSpace/DeviceRGB/BitsPerComponent 8/Length {}>>stream\n",
            pixels.len()
        );
        objects.push([head.as_bytes(), &pixels, b"\nendstream"].concat());
    }
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::with_capacity(objects.len());
    for (i, body) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes());
    for o in offsets {
        out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(format!("trailer\n<</Size {}/Root 1 0 R>>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1).as_bytes());
    out
}

#[test]
fn an_image_heavy_pdf_placed_on_a_public_server_reaches_everyone() {
    let dir = TempDir::new("pdf-place");
    let cfg = Config {
        open_publish: true,
        operator_contact: "abuse@example.com".into(),
        terms_url: "https://example.com/terms".into(),
        ..config(dir.path())
    };
    let mut server = crate::start(&cfg).unwrap();
    let mut a = session("Ada");
    a.execute("file.newBoard", &json!({})).unwrap();
    a.execute("collab.publish", &json!({"server": format!("ws://{}/", server.addr()), "name": "Scans"})).unwrap();
    pump(&mut [&mut a], "the publish", |s| live(s[0]) && s[0].live().hosting.is_some());
    let link = a.live().published.clone().unwrap().edit;
    let mut b = join(&link, "Bo");
    pump(&mut [&mut a, &mut b], "Bo in", |s| live(s[1]));

    let path = dir.path().join("scans.pdf");
    std::fs::write(&path, noisy_pdf(4)).unwrap();
    let out = a.execute("board.placePdf", &json!({"path": path.to_string_lossy()})).unwrap();
    let placed = out["ids"].as_array().unwrap().len();
    assert!(placed > 0 && placed < 4, "stopped at what the server takes: {out}");
    assert!(out["warnings"][0].as_str().unwrap().contains("MB"), "{out}");

    // Every picture arrives, and the session that placed them is still in it.
    let pictures: Vec<String> = a.doc().unwrap().images.keys().cloned().collect();
    assert_eq!(pictures.len(), placed);
    pump(&mut [&mut a, &mut b], "the pages at Bo's", |s| {
        let theirs = &s[1].doc().unwrap().images;
        pictures.iter().all(|k| theirs.get(k).and_then(|d| d.bytes()).is_some())
    });
    assert!(live(&a) && live(&b), "{} {}", a.live_summary(), b.live_summary());
    server.stop();
}
