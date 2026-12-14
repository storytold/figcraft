//! A PDF placed on a board in a file shared on a server open to the public, with its default
//! settings: its pages come in only as far as one message the server takes carries them, and the
//! others in the session get every page's picture.

use figcraft_engine::Session;
use serde_json::json;

use crate::config::Config;
use crate::test_util::{TempDir, config, join, live, pump, session};

/// A PDF of `n` pages 560 points square, each showing its own picture of noise (no compression
/// shrinks it, and `seed` picks it) at the pixels a page is drawn at: several MB of picture a page.
fn noisy_pdf(n: usize, seed: u64) -> Vec<u8> {
    const SIDE: usize = 1120;
    let mut objects: Vec<Vec<u8>> = vec![
        b"<</Type/Catalog/Pages 2 0 R>>".to_vec(),
        format!("<</Type/Pages/Count {n}/Kids[{}]>>", (0..n).map(|i| format!("{} 0 R", 3 + i * 3)).collect::<Vec<_>>().join(" ")).into_bytes(),
    ];
    let mut x = (seed + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15);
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

/// A board Ada published on a server open to the public, with its default settings, and Bo in
/// its session.
fn public_board(dir: &TempDir) -> (crate::Running, Session, Session) {
    let cfg = Config {
        open_publish: true,
        operator_contact: "abuse@example.com".into(),
        terms_url: "https://example.com/terms".into(),
        ..config(dir.path())
    };
    let server = crate::start(&cfg).unwrap();
    let mut a = session("Ada");
    a.execute("file.newBoard", &json!({})).unwrap();
    a.execute("collab.publish", &json!({"server": format!("ws://{}/", server.addr()), "name": "Scans"})).unwrap();
    pump(&mut [&mut a], "the publish", |s| live(s[0]) && s[0].live().hosting.is_some());
    let link = a.live().published.clone().unwrap().edit;
    let mut b = join(&link, "Bo");
    pump(&mut [&mut a, &mut b], "Bo in", |s| live(s[1]));
    (server, a, b)
}

/// Every picture of Ada's board reaches Bo, and both are still in the session.
fn all_pictures_arrive(a: &mut Session, b: &mut Session) {
    let pictures: Vec<String> = a.doc().unwrap().images.keys().cloned().collect();
    pump(&mut [a, b], "the pages at Bo's", |s| {
        let theirs = &s[1].doc().unwrap().images;
        pictures.iter().all(|k| theirs.get(k).and_then(|d| d.bytes()).is_some())
    });
    assert!(live(a) && live(b), "{} {}", a.live_summary(), b.live_summary());
}

#[test]
fn an_image_heavy_pdf_placed_on_a_public_server_reaches_everyone() {
    let dir = TempDir::new("pdf-place");
    let (mut server, mut a, mut b) = public_board(&dir);
    let path = dir.path().join("scans.pdf");
    std::fs::write(&path, noisy_pdf(4, 0)).unwrap();
    let out = a.execute("board.placePdf", &json!({"path": path.to_string_lossy()})).unwrap();
    let placed = out["ids"].as_array().unwrap().len();
    assert!(placed > 0 && placed < 4, "stopped at what the server takes: {out}");
    assert!(out["warnings"][0].as_str().unwrap().contains("MB"), "{out}");
    assert_eq!(a.doc().unwrap().images.len(), placed);
    all_pictures_arrive(&mut a, &mut b);
    server.stop();
}

#[test]
fn image_heavy_pdfs_placed_in_one_batch_on_a_public_server_reach_everyone() {
    let dir = TempDir::new("pdf-batch");
    let (mut server, mut a, mut b) = public_board(&dir);
    // The batch's edits go out in one message: the second PDF gets what the first left.
    let step = |n: usize, seed: u64| {
        let path = dir.path().join(format!("scans-{seed}.pdf"));
        std::fs::write(&path, noisy_pdf(n, seed)).unwrap();
        json!({"command": "board.placePdf", "params": {"path": path.to_string_lossy(), "x": 0, "y": 0}})
    };
    let out = a.execute("command.batch", &json!({"commands": [step(1, 1), step(3, 2)]})).unwrap();
    let placed: Vec<usize> = (0..2).map(|i| out[i]["ids"].as_array().unwrap().len()).collect();
    // Alone, the second PDF would place two pages.
    assert_eq!(placed, [1, 1], "stopped at what the server takes: {out}");
    assert!(out[1]["warnings"][0].as_str().unwrap().contains("MB"), "{out}");
    assert_eq!(a.doc().unwrap().images.len(), placed.iter().sum::<usize>());
    all_pictures_arrive(&mut a, &mut b);
    server.stop();
}

/// The head of branch `id` of the file `s` has open (its first tab), once `s` knows the branch.
fn branch_head(s: &Session, id: &str) -> Option<std::sync::Arc<figcraft_doc::Document>> {
    s.docs.iter().flat_map(|d| &d.branches).find(|b| b.id == id).map(|b| b.head.clone())
}

#[test]
fn a_picture_imported_after_a_pdf_on_a_shared_branch_waits_for_its_pages_to_go_out() {
    let dir = TempDir::new("pdf-branch");
    let (mut server, mut a, mut b) = public_board(&dir);
    let main = a.active;
    let id = a.execute("branch.create", &json!({"name": "Scans"})).unwrap()["id"].as_str().unwrap().to_string();
    pump(&mut [&mut a, &mut b], "the branch at Bo's", |s| branch_head(s[1], &id).is_some());
    // On the branch's tab: the PDF's page and then a picture, before the branch's next sync, would
    // go out in one message the server can't take.
    let pdf = dir.path().join("scans.pdf");
    std::fs::write(&pdf, noisy_pdf(1, 10)).unwrap();
    a.execute("board.placePdf", &json!({"path": pdf.to_string_lossy()})).unwrap();
    let images = |s: &Session| s.doc().unwrap().images.keys().cloned().collect::<Vec<_>>();
    let page = images(&a);
    let big = |seed: u64| json!({"path": noisy_png(&dir, seed).to_string_lossy(), "x": 0, "y": 700});
    let (fits, too_many) = (big(11), big(12));
    a.execute("file.import", &fits).unwrap();
    let waiting = images(&a);
    let err = a.execute("file.import", &too_many).unwrap_err().to_string();
    assert!(err.contains("same edit"), "{err}");
    assert_eq!(images(&a), waiting, "the second picture isn't placed");
    // The page and the first picture reach Bo, and Ada is still in the session.
    assert!(page.iter().all(|k| waiting.contains(k)));
    pump(&mut [&mut a, &mut b], "the page at Bo's", |s| branch_head(s[1], &id).is_some_and(|h| waiting.iter().all(|k| h.images.contains_key(k))));
    a.execute("doc.switch", &json!({"index": main})).unwrap();
    assert!(live(&a) && live(&b), "{} {}", a.live_summary(), b.live_summary());
    server.stop();
}

/// A PNG of noise, several MB: the picture of a page of [`noisy_pdf`], placed off line.
fn noisy_png(dir: &TempDir, seed: u64) -> std::path::PathBuf {
    let pdf = dir.path().join(format!("page-{seed}.pdf"));
    std::fs::write(&pdf, noisy_pdf(1, seed)).unwrap();
    let mut s = Session::new();
    s.execute("file.newBoard", &json!({})).unwrap();
    s.execute("board.placePdf", &json!({"path": pdf.to_string_lossy()})).unwrap();
    let png = dir.path().join(format!("noise-{seed}.png"));
    std::fs::write(&png, s.doc().unwrap().images.values().next().and_then(|d| d.bytes()).unwrap().as_slice()).unwrap();
    png
}

#[test]
fn pictures_placed_after_a_pdf_in_one_batch_on_a_public_server_reach_everyone() {
    let dir = TempDir::new("pdf-images");
    let (mut server, mut a, mut b) = public_board(&dir);
    let pdf = |seed: u64| {
        let path = dir.path().join(format!("scans-{seed}.pdf"));
        std::fs::write(&path, noisy_pdf(1, seed)).unwrap();
        json!({"command": "board.placePdf", "params": {"path": path.to_string_lossy(), "x": 0, "y": 0}})
    };
    let image = |seed: u64| json!({"command": "file.import", "params": {"path": noisy_png(&dir, seed).to_string_lossy(), "x": 0, "y": 700}});
    // Pictures after the PDF's page that its edit's one message can't carry: refused, and nothing
    // placed.
    let err = a.execute("command.batch", &json!({"commands": [pdf(3), image(4), image(5), image(6), image(7)]})).unwrap_err().to_string();
    assert!(err.contains("same edit"), "{err}");
    assert!(a.doc().unwrap().images.is_empty(), "nothing placed");
    // One that fits goes out with the page.
    a.execute("command.batch", &json!({"commands": [pdf(8), image(9)]})).unwrap();
    assert_eq!(a.doc().unwrap().images.len(), 2);
    all_pictures_arrive(&mut a, &mut b);
    server.stop();
}
