//! A PDF placed on a board (`board.placePdf`, `file.import`): one image layer per page in order,
//! in a row; capped with a note; damaged files and other files than boards refused; the pages
//! save and reach everyone in a live session.

use base64::Engine as _;
use figcraft_color::{Color, Paint, PaintKind};
use figcraft_doc::{Document, NodeId, NodeKind};
use serde_json::{Value, json};

use crate::batch::BatchStep;
use crate::board_tests::board;
use crate::collab_live_tests::Room;
use crate::params::id_of;
use crate::{EngineError, Session};

/// A PDF of one page per `(width, height)`, exported from frames, each a different grey.
fn pdf(pages: &[(f64, f64)]) -> String {
    let mut d = Document::new("deck");
    let page = d.first_page().unwrap();
    let frames: Vec<NodeId> = pages
        .iter()
        .enumerate()
        .map(|(i, (w, h))| {
            let f = d.create(page, NodeKind::Frame, "F", i as f64 * 1000.0, 0.0, *w, *h).unwrap();
            d.get_mut(f).unwrap().fills = vec![Paint::solid(Color::new(i as f32 * 0.1, 0.2, 0.3, 1.0))];
            f
        })
        .collect();
    let bytes = figcraft_pdf::export_pdf(&d, &frames, &figcraft_pdf::PdfOptions::default()).unwrap();
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// The image a layer's first fill shows.
fn image_of(doc: &Document, id: NodeId) -> String {
    let PaintKind::Image(i) = &doc.node(id).unwrap().fills[0].kind else { panic!("{id:?} has no image fill") };
    i.image.clone()
}

fn ids(v: &Value) -> Vec<NodeId> {
    v["ids"].as_array().unwrap().iter().filter_map(id_of).collect()
}

/// Each layer's box on the page: x, y, width, height.
fn boxes(s: &Session, ids: &[NodeId]) -> Vec<(f64, f64, f64, f64)> {
    let doc = s.doc().unwrap();
    ids.iter()
        .map(|i| {
            let b = doc.world_bounds(*i).unwrap();
            (b.x0, b.y0, b.width().round(), b.height().round())
        })
        .collect()
}

#[test]
fn each_page_becomes_an_image_layer_in_order_in_a_row() {
    let mut s = board();
    let before = s.doc().unwrap().clone();
    let out = s
        .execute("board.placePdf", &json!({"data": pdf(&[(300.0, 200.0), (100.0, 400.0), (50.0, 50.0)]), "name": "deck.pdf", "x": 10, "y": 20}))
        .unwrap();
    let placed = ids(&out);
    assert_eq!((placed.len(), out["total"].as_u64()), (3, Some(3)));
    assert!(out.get("warnings").is_none());
    let b = boxes(&s, &placed);
    assert_eq!(b.iter().map(|b| (b.2, b.3)).collect::<Vec<_>>(), [(300.0, 200.0), (100.0, 400.0), (50.0, 50.0)]);
    assert_eq!((b[0].0, b[0].1), (10.0, 20.0));
    assert!(b.windows(2).all(|w| w[0].0 + w[0].2 < w[1].0 && w[0].1 == w[1].1), "left to right, top-aligned: {b:?}");
    let doc = s.doc().unwrap();
    let names: Vec<String> = placed.iter().map(|i| doc.node(*i).unwrap().name.clone()).collect();
    assert_eq!(names, ["deck – page 1", "deck – page 2", "deck – page 3"]);
    let hashes: Vec<String> = placed.iter().map(|i| image_of(doc, *i)).collect();
    assert!(hashes.iter().all(|h| doc.images.contains_key(h)) && hashes[0] != hashes[1]);
    assert_eq!(s.selection(), placed);
    // One undo step takes them all off.
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc().unwrap().node(s.page().unwrap()).unwrap().children, before.node(before.first_page().unwrap()).unwrap().children);
}

#[test]
fn an_imported_or_dropped_pdf_places_its_pages_where_it_lands() {
    let mut s = board();
    let out = s.execute("file.import", &json!({"data": pdf(&[(80.0, 60.0), (80.0, 60.0)]), "name": "notes.pdf", "x": 500, "y": 400})).unwrap();
    let placed = ids(&out);
    assert_eq!(placed.len(), 2);
    assert_eq!((boxes(&s, &placed)[0].0, boxes(&s, &placed)[0].1), (500.0, 400.0));
    // Among other files placed at once, its pages are among the placed layers, after the picture.
    let png = base64::engine::general_purpose::STANDARD.encode(figcraft_render::encode_png(&figcraft_render::Pixmap::new(8, 8).unwrap()).unwrap());
    let files = json!([{"data": png, "name": "a.png"}, {"data": pdf(&[(40.0, 40.0), (40.0, 40.0)]), "name": "b.pdf"}]);
    let all = ids(&s.execute("file.import", &json!({"files": files, "x": 0, "y": 0})).unwrap());
    assert_eq!(all.len(), 3);
    let b = boxes(&s, &all);
    assert!(b.windows(2).all(|w| w[0].0 + w[0].2 <= w[1].0), "{b:?}");
    // A PDF can't fill a layer.
    let err = s.execute("file.import", &json!({"data": pdf(&[(40.0, 40.0)]), "name": "c.pdf", "target": all[0]}));
    assert!(err.is_err());
}

#[test]
fn a_plugin_places_a_pdf_it_passes_but_reads_no_file() {
    use crate::plugins_tests::{OnRefusal, install, manifest, run_err, script};
    let mut s = board();
    let data = pdf(&[(40.0, 40.0)]);
    let file = std::env::temp_dir().join(format!("figcraft-plugin-pdf-{}.pdf", std::process::id()));
    std::fs::write(&file, base64::engine::general_purpose::STANDARD.decode(&data).unwrap()).unwrap();
    let before = s.doc().unwrap().clone();
    let reader = script(&[("board.placePdf", json!({"path": file.to_string_lossy()}))], OnRefusal::Fail, "");
    install(&mut s, manifest("org.test.pdf", "write", &["board.placePdf"]), &reader);
    let err = run_err(&mut s, "org.test.pdf");
    let _ = std::fs::remove_file(&file);
    assert!(err.contains("plugins can't read files"), "{err}");
    assert_eq!(s.doc().unwrap().node(s.page().unwrap()).unwrap().children, before.node(before.first_page().unwrap()).unwrap().children);
    // Passed as data, the same PDF places.
    install(
        &mut s,
        manifest("org.test.pdf", "write", &["board.placePdf"]),
        &script(&[("board.placePdf", json!({"data": data}))], OnRefusal::Fail, ""),
    );
    s.execute("plugin.run", &json!({"id": "org.test.pdf"})).unwrap();
    assert_eq!(s.doc().unwrap().images.len(), 1);
}

#[test]
fn pages_past_the_cap_are_left_out_with_a_note() {
    let mut s = board();
    let n = crate::board_pdf::MAX_PAGES + 2;
    let out = s.execute("board.placePdf", &json!({"data": pdf(&vec![(20.0, 20.0); n])})).unwrap();
    assert_eq!((ids(&out).len(), out["total"].as_u64()), (crate::board_pdf::MAX_PAGES, Some(n as u64)));
    let note = out["warnings"][0].as_str().unwrap();
    assert!(note.contains(&n.to_string()), "{note}");
}

#[test]
fn damaged_files_and_design_files_are_refused_and_change_nothing() {
    let mut s = board();
    let before = s.doc().unwrap().subtree(s.page().unwrap()).len();
    let good = base64::engine::general_purpose::STANDARD.decode(pdf(&[(40.0, 40.0)])).unwrap();
    let cut = base64::engine::general_purpose::STANDARD.encode(&good[..good.len() / 3]);
    for data in [cut, base64::engine::general_purpose::STANDARD.encode(b"hello")] {
        let err = s.execute("board.placePdf", &json!({"data": data})).unwrap_err().to_string();
        assert!(err.contains("damaged"), "{err}");
        let err = s.execute("file.import", &json!({"data": data, "name": "x.pdf"})).unwrap_err().to_string();
        assert!(err.contains("damaged"), "{err}");
    }
    assert_eq!(s.doc().unwrap().subtree(s.page().unwrap()).len(), before);
    // Beside a page that reads: a page tree with a branch leading back to its root, a catalog
    // naming a page tree the file lacks, a second page drawing a picture the file lacks, and a
    // second page drawing a form whose picture only the first page's resources hold.
    let page = "<</Type/Page/Parent 2 0 R/MediaBox[0 0 10 10]/Resources<</XObject<</Fm0 7 0 R/Im0 8 0 R>>>>/Contents 5 0 R>>";
    let content = "<</Length 23>>\nstream\n1 0 0 rg 0 0 10 10 re f\nendstream";
    let looped = "<</Type/Pages/Parent 2 0 R/Kids[2 0 R]/Count 1>>";
    let blank_scan = "<</Type/Page/Parent 2 0 R/MediaBox[0 0 10 10]/Resources<</XObject<</Im0 9 0 R>>>>/Contents 6 0 R>>";
    let shares_form = "<</Type/Page/Parent 2 0 R/MediaBox[0 0 10 10]/Resources<</XObject<</Fm0 7 0 R>>>>/Contents 6 0 R>>";
    let draws = "<</Length 7>>\nstream\n/Im0 Do\nendstream";
    let draws_form = "<</Length 7>>\nstream\n/Fm0 Do\nendstream";
    let form = "<</Type/XObject/Subtype/Form/BBox[0 0 10 10]/Length 7>>\nstream\n/Im0 Do\nendstream";
    let grey = "<</Type/XObject/Subtype/Image/Width 1/Height 1/ColorSpace/DeviceGray/BitsPerComponent 8/Length 1>>\nstream\nA\nendstream";
    for (catalog, fourth, sixth) in
        [("2 0 R", looped, draws), ("9 0 R", looped, draws), ("2 0 R", blank_scan, draws), ("2 0 R", shares_form, draws_form)]
    {
        let catalog = format!("<</Type/Catalog/Pages {catalog}>>");
        let objects = [catalog.as_str(), "<</Type/Pages/Kids[3 0 R 4 0 R]/Count 2>>", page, fourth, content, sixth, form, grey];
        let mut damaged = String::from("%PDF-1.4\n");
        let mut offsets = Vec::new();
        for (i, o) in objects.iter().enumerate() {
            offsets.push(damaged.len());
            damaged += &format!("{} 0 obj\n{o}\nendobj\n", i + 1);
        }
        let (xref, size) = (damaged.len(), objects.len() + 1);
        damaged += &format!("xref\n0 {size}\n0000000000 65535 f \n{}", offsets.iter().map(|o| format!("{o:010} 00000 n \n")).collect::<String>());
        damaged += &format!("trailer\n<</Size {size}/Root 1 0 R>>\nstartxref\n{xref}\n%%EOF\n");
        let err = s.execute("board.placePdf", &json!({"data": base64::engine::general_purpose::STANDARD.encode(damaged)})).unwrap_err().to_string();
        assert!(err.contains("damaged"), "{catalog} {fourth}: {err}");
        assert_eq!(s.doc().unwrap().subtree(s.page().unwrap()).len(), before);
    }
    let mut design = Session::new();
    design.execute("file.new", &json!({})).unwrap();
    let err = design.execute("board.placePdf", &json!({"data": pdf(&[(40.0, 40.0)])})).unwrap_err();
    assert!(matches!(err, EngineError::Disabled(..)), "{err}");
    assert!(design.execute("file.import", &json!({"data": pdf(&[(40.0, 40.0)]), "name": "x.pdf"})).is_err());
}

#[test]
fn placed_pages_save_and_reach_everyone_in_a_live_session() {
    let mut s = board();
    let saved = ids(&s.execute("board.placePdf", &json!({"data": pdf(&[(60.0, 40.0), (40.0, 60.0)])})).unwrap());
    let bytes = figcraft_format::save_bytes(s.doc().unwrap(), None).unwrap();
    let (back, _) = figcraft_format::load_bytes(&bytes).unwrap();
    for id in &saved {
        let hash = image_of(&back, *id);
        assert!(back.images.get(&hash).and_then(|d| d.bytes()).is_some(), "page {id:?} saved with its picture");
    }
    let mut room = Room::new(s.doc().unwrap().clone(), 2, 31);
    let placed = ids(&room.s(0).execute("board.placePdf", &json!({"data": pdf(&[(70.0, 30.0), (30.0, 70.0), (50.0, 50.0)])})).unwrap());
    room.settle();
    room.check();
    let sent = room.s(0).doc().unwrap().clone();
    for doc in [room.server.document().clone(), room.s(1).doc().unwrap().clone()] {
        for id in &placed {
            let hash = image_of(&sent, *id);
            assert_eq!(doc.node(*id).map(|n| (n.width, n.height)), sent.node(*id).map(|n| (n.width, n.height)));
            assert_eq!(doc.images.get(&hash).and_then(|d| d.bytes()), sent.images.get(&hash).and_then(|d| d.bytes()), "the page's picture arrived");
        }
    }
}

#[test]
fn the_pdf_bytes_are_kept_out_of_the_command_log() {
    let mut s = board();
    let data = pdf(&[(40.0, 40.0)]);
    s.execute("board.placePdf", &json!({"data": data})).unwrap();
    let step = json!({"command": "board.placePdf", "params": {"data": data, "x": 100}});
    s.execute("command.batch", &json!({"commands": [step]})).unwrap();
    assert!(!s.journal.iter().any(|(_, p)| p.to_string().contains(&data)), "the journal keeps no copy of the file");
}

#[test]
fn a_file_larger_than_a_pdf_may_be_is_refused_before_it_is_read() {
    let dir = std::env::temp_dir().join(format!("figcraft-pdf-limit-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("huge.pdf");
    // Sized past the limit without writing it: a read would take the whole of it.
    std::fs::File::create(&path).unwrap().set_len(figcraft_pdf::pages::MAX_INPUT_BYTES as u64 + 1).unwrap();
    let mut s = board();
    for cmd in ["board.placePdf", "file.import"] {
        let err = s.execute(cmd, &json!({"path": path.to_string_lossy()})).unwrap_err().to_string();
        assert!(err.contains("more than"), "{cmd}: {err}");
    }
    std::fs::remove_dir_all(&dir).ok();
}

/// A PNG `side` pixels square of noise (which no compression shrinks), `seed` picking it.
fn noise_png(side: u32, seed: u64) -> Vec<u8> {
    let mut p = figcraft_render::Pixmap::new(side, side).unwrap();
    let mut x = (seed + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    for px in p.data_mut().chunks_exact_mut(4) {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        px.copy_from_slice(&[x as u8, (x >> 8) as u8, (x >> 16) as u8, 255]);
    }
    figcraft_render::encode_png(&p).unwrap()
}

/// A PDF of `n` pages 560 points square, each showing a different picture of noise (which no
/// compression shrinks) at the pixels it is drawn at: about 3.5 MB of picture a page, so two fit in
/// what one edit of a session on a public server adds and three don't.
fn heavy_pdf(n: u64, seed: u64) -> String {
    let mut d = Document::new("scans");
    let page = d.first_page().unwrap();
    let frames: Vec<NodeId> = (0..n)
        .map(|i| {
            let (hash, _, _) = figcraft_format::add_image(&mut d, noise_png(1120, seed * 1000 + i)).unwrap();
            let f = d.create(page, NodeKind::Frame, "F", i as f64 * 600.0, 0.0, 560.0, 560.0).unwrap();
            d.get_mut(f).unwrap().fills = vec![Paint::image(hash, figcraft_color::ImageScaleMode::Fill)];
            f
        })
        .collect();
    let bytes = figcraft_pdf::export_pdf(&d, &frames, &figcraft_pdf::PdfOptions::default()).unwrap();
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// The largest message a public server takes with its default settings.
const OPEN_SERVER_MESSAGE: usize = 17 << 20;

#[test]
fn an_image_heavy_pdf_places_no_more_than_one_live_message_carries() {
    let mut room = Room::new(board().doc().unwrap().clone(), 2, 32);
    let out = room.s(0).execute("board.placePdf", &json!({"data": heavy_pdf(6, 0)})).unwrap();
    let placed = ids(&out);
    assert!(!placed.is_empty() && placed.len() < 6, "stopped at the budget: {out}");
    assert!(out["warnings"][0].as_str().unwrap().contains("MB"), "{out}");
    let largest = room.largest_unsent();
    assert!(largest > 0 && largest <= OPEN_SERVER_MESSAGE, "{largest} bytes against a public server's {OPEN_SERVER_MESSAGE}");
    room.settle();
    room.check();
    let doc = room.server.document();
    assert!(placed.iter().all(|id| doc.images.get(&image_of(doc, *id)).and_then(|d| d.bytes()).is_some()), "every page's picture arrived");
}

#[test]
fn place_all_shares_one_picture_budget_across_its_pdfs() {
    // The first PDF's one page leaves room for one of the second's three.
    let mut room = Room::new(board().doc().unwrap().clone(), 2, 33);
    let files = json!([{"data": heavy_pdf(1, 1), "name": "a.pdf"}, {"data": heavy_pdf(3, 2), "name": "b.pdf"}]);
    let out = room.s(0).execute("file.import", &json!({"files": files, "x": 0, "y": 0})).unwrap();
    assert_eq!(ids(&out).len(), 2, "{out}");
    assert!(out["warnings"][0].as_str().unwrap().contains("1 of 3"), "{out}");
    let added: usize = room.s(0).doc().unwrap().images.values().filter_map(|d| d.bytes()).map(|b| b.len()).sum();
    let budget = crate::board_pdf::picture_budget(room.s(0));
    assert!(added <= budget, "{added} bytes of pictures in one edit");
    let largest = room.largest_unsent();
    assert!(largest > 0 && largest <= OPEN_SERVER_MESSAGE, "{largest} bytes against a public server's {OPEN_SERVER_MESSAGE}");
    room.settle();
    room.check();
    // Two pages first leave too little for any page of the next: the whole edit is refused.
    let before = room.s(0).doc().unwrap().clone();
    let files = json!([{"data": heavy_pdf(2, 3), "name": "c.pdf"}, {"data": heavy_pdf(1, 4), "name": "d.pdf"}]);
    let err = room.s(0).execute("file.import", &json!({"files": files, "x": 0, "y": 0})).unwrap_err().to_string();
    assert!(err.contains("place fewer at a time"), "{err}");
    assert!(*room.s(0).doc().unwrap() == before, "nothing placed");
}

#[test]
fn pdfs_placed_in_one_batch_share_its_live_message() {
    // A batch sends its edits together at its end: the second PDF gets what the first left.
    let mut room = Room::new(board().doc().unwrap().clone(), 2, 35);
    let step = |data: String| json!({"command": "board.placePdf", "params": {"data": data, "x": 0, "y": 0}});
    let out = room.s(0).execute("command.batch", &json!({"commands": [step(heavy_pdf(1, 5)), step(heavy_pdf(3, 6))]})).unwrap();
    assert_eq!((ids(&out[0]).len(), ids(&out[1]).len()), (1, 1), "{out}");
    assert!(out[1]["warnings"][0].as_str().unwrap().contains("1 of 3"), "{out}");
    let largest = room.largest_unsent();
    assert!(largest > 0 && largest <= OPEN_SERVER_MESSAGE, "{largest} bytes against a public server's {OPEN_SERVER_MESSAGE}");
    room.settle();
    room.check();
    // Two pages first leave too little for any page of the next: the whole batch is refused.
    let before = room.s(0).doc().unwrap().clone();
    let err = room.s(0).execute("command.batch", &json!({"commands": [step(heavy_pdf(2, 7)), step(heavy_pdf(1, 8))]})).unwrap_err().to_string();
    assert!(err.contains("same edit"), "{err}");
    assert!(*room.s(0).doc().unwrap() == before, "nothing placed");
}

#[test]
fn an_image_placed_after_a_pdf_in_one_batch_stays_within_its_live_message() {
    let mut room = Room::new(board().doc().unwrap().clone(), 2, 36);
    let pdf = |seed| json!({"command": "board.placePdf", "params": {"data": heavy_pdf(1, seed), "x": 0, "y": 0}});
    let image = |side, seed| json!({"command": "file.import", "params": noise_import(side, seed)});
    // A picture too large for what the PDF's page left: the whole batch is refused.
    let before = room.s(0).doc().unwrap().clone();
    let err = room.s(0).execute("command.batch", &json!({"commands": [pdf(9), image(1400, 10)]})).unwrap_err().to_string();
    assert!(err.contains("same edit"), "{err}");
    assert!(*room.s(0).doc().unwrap() == before, "nothing placed");
    // One that fits goes out with the page.
    let out = room.s(0).execute("command.batch", &json!({"commands": [pdf(11), image(600, 12)]})).unwrap();
    assert_eq!(ids(&out[0]).len(), 1, "{out}");
    let largest = room.largest_unsent();
    assert!(largest > 0 && largest <= OPEN_SERVER_MESSAGE, "{largest} bytes against a public server's {OPEN_SERVER_MESSAGE}");
    room.settle();
    room.check();
    // Once that edit went out, a large picture on its own is no business of the PDF's.
    room.s(0).execute("file.import", &image(1400, 13)["params"]).unwrap();
}

#[test]
fn a_pdf_placed_on_a_shared_branch_stays_within_the_servers_message() {
    let mut room = Room::new(board().doc().unwrap().clone(), 2, 37);
    room.settle();
    let main = room.s(0).active;
    let branch = room.s(0).execute("branch.create", &json!({"name": "Scans"})).unwrap()["id"].as_str().unwrap().to_string();
    room.settle();
    let main_uid = room.s(0).docs[main].uid;
    assert!(room.s(0).live_branch_shared(main_uid, &branch), "on a shared branch's tab");
    assert!(crate::board_pdf::picture_budget(room.s(0)) < crate::board_pdf::MAX_PICTURE_BYTES, "the server's budget");
    let out = room.s(0).execute("board.placePdf", &json!({"data": heavy_pdf(6, 14)})).unwrap();
    let placed = ids(&out);
    assert!(!placed.is_empty() && placed.len() < 6, "stopped at the budget: {out}");
    // A branch's edits go out at the next live sync.
    let largest = room.largest_unsent();
    assert!(largest > 0 && largest <= OPEN_SERVER_MESSAGE, "{largest} bytes against a public server's {OPEN_SERVER_MESSAGE}");
    room.settle();
    assert!(room.s(0).live_branch_shared(main_uid, &branch), "the server took the edit");
    room.s(0).execute("doc.switch", &json!({"index": main})).unwrap();
    room.check();
}

/// `file.import` of a noise picture `side` pixels square at the PDF pages' right.
fn noise_import(side: u32, seed: u64) -> Value {
    let data = base64::engine::general_purpose::STANDARD.encode(noise_png(side, seed));
    json!({"data": data, "name": "noise.png", "x": 0, "y": 700})
}

/// The head of branch `id` as person `s` has it, once they know the branch.
fn branch_head(s: &Session, id: &str) -> Option<std::sync::Arc<Document>> {
    s.docs.iter().flat_map(|d| &d.branches).find(|b| b.id == id).map(|b| b.head.clone())
}

#[test]
fn a_pdf_on_a_branch_already_holding_pages_fits_what_the_server_keeps_of_branches() {
    // The server keeps every shared branch's changes and sends them in one message of 17 MiB.
    let limits = figcraft_collab::Limits { max_message_bytes: OPEN_SERVER_MESSAGE, ..Default::default() };
    let mut room = Room::new_with_limits(board().doc().unwrap().clone(), 2, 39, limits);
    room.settle();
    let id = room.s(0).execute("branch.create", &json!({"name": "Scans"})).unwrap()["id"].as_str().unwrap().to_string();
    room.settle();
    let first = room.s(0).execute("board.placePdf", &json!({"data": heavy_pdf(2, 19)})).unwrap();
    assert_eq!(ids(&first).len(), 2, "{first}");
    room.settle();
    // Two more pages fit one edit, but not beside the two the branch holds.
    let out = room.s(0).execute("board.placePdf", &json!({"data": heavy_pdf(2, 20), "x": 0, "y": 700})).unwrap();
    assert_eq!(ids(&out).len(), 1, "{out}");
    assert!(out["warnings"][0].as_str().unwrap().contains("shared branches"), "{out}");
    room.settle();
    assert!(!room.s(0).message.as_deref().unwrap_or_default().contains("refused"), "{:?}", room.s(0).message);
    let placed = room.s(0).doc().unwrap().images.keys().cloned().collect::<Vec<_>>();
    assert_eq!(placed.len(), 3);
    let theirs = branch_head(room.s(1), &id).unwrap();
    assert!(placed.iter().all(|k| theirs.images.contains_key(k)), "everyone has the pages");
}

#[test]
fn a_picture_after_a_pdf_on_a_branch_holding_pages_stays_within_what_the_server_keeps() {
    let limits = figcraft_collab::Limits { max_message_bytes: OPEN_SERVER_MESSAGE, ..Default::default() };
    let mut room = Room::new_with_limits(board().doc().unwrap().clone(), 2, 41, limits);
    room.settle();
    let id = room.s(0).execute("branch.create", &json!({"name": "Scans"})).unwrap()["id"].as_str().unwrap().to_string();
    room.settle();
    room.s(0).execute("board.placePdf", &json!({"data": heavy_pdf(2, 24)})).unwrap();
    room.settle();
    // A third page fits; a picture as large after it, before the sync, fits one edit but not
    // what the server keeps of the branches.
    let out = room.s(0).execute("board.placePdf", &json!({"data": heavy_pdf(1, 25), "x": 0, "y": 700})).unwrap();
    assert_eq!(ids(&out).len(), 1, "{out}");
    let err = room.s(0).execute("file.import", &noise_import(1120, 26)).unwrap_err().to_string();
    assert!(err.contains("shared branches"), "{err}");
    room.settle();
    assert!(!room.s(0).message.as_deref().unwrap_or_default().contains("refused"), "{:?}", room.s(0).message);
    let placed = room.s(0).doc().unwrap().images.keys().cloned().collect::<Vec<_>>();
    assert_eq!(placed.len(), 3);
    let theirs = branch_head(room.s(1), &id).unwrap();
    assert!(placed.iter().all(|k| theirs.images.contains_key(k)), "everyone has the pages");
}

#[test]
fn branches_showing_an_older_version_still_count_their_pages() {
    let limits = figcraft_collab::Limits { max_message_bytes: OPEN_SERVER_MESSAGE, ..Default::default() };
    let mut room = Room::new_with_limits(board().doc().unwrap().clone(), 2, 43, limits);
    room.settle();
    let main = room.s(0).active;
    let first = room.s(0).execute("branch.create", &json!({"name": "Scans"})).unwrap();
    room.settle();
    let out = room.s(0).execute("board.placePdf", &json!({"data": heavy_pdf(2, 29)})).unwrap();
    assert_eq!(ids(&out).len(), 2, "{out}");
    room.settle();
    // The first branch's tab shows the version from before its pages.
    room.s(0).execute("version.preview", &json!({"index": 0})).unwrap();
    assert!(room.s(0).doc().unwrap().images.is_empty(), "the older version shows");
    room.s(0).execute("doc.switch", &json!({"index": main})).unwrap();
    let second = room.s(0).execute("branch.create", &json!({"name": "More scans"})).unwrap();
    room.settle();
    // Two pages fit one edit, but not beside the two the first branch holds.
    let out = room.s(0).execute("board.placePdf", &json!({"data": heavy_pdf(2, 30), "x": 0, "y": 700})).unwrap();
    assert_eq!(ids(&out).len(), 1, "{out}");
    assert!(out["warnings"][0].as_str().unwrap().contains("shared branches"), "{out}");
    // While the second tab previews its empty version, its unsent page still limits an ordinary
    // image import on the first branch.
    room.s(0).execute("version.preview", &json!({"index": 0})).unwrap();
    room.s(0).execute("doc.switch", &json!({"index": first["index"]})).unwrap();
    room.s(0).execute("version.exitPreview", &json!({})).unwrap();
    let err = room.s(0).execute("file.import", &noise_import(1120, 33)).unwrap_err().to_string();
    assert!(err.contains("shared branches"), "{err}");
    room.s(0).execute("doc.switch", &json!({"index": second["index"]})).unwrap();
    room.s(0).execute("version.exitPreview", &json!({})).unwrap();
    room.settle();
    assert!(!room.s(0).message.as_deref().unwrap_or_default().contains("refused"), "{:?}", room.s(0).message);
    for (branch, pages) in [(first, 2), (second, 1)] {
        let id = branch["id"].as_str().unwrap();
        let mine = branch_head(room.s(0), id).unwrap();
        assert_eq!(mine.images.len(), pages);
        let theirs = branch_head(room.s(1), id).unwrap();
        assert!(mine.images.keys().eq(theirs.images.keys()), "everyone has the pages");
    }
}

#[test]
fn archived_branches_still_count_their_pages() {
    let limits = figcraft_collab::Limits { max_message_bytes: OPEN_SERVER_MESSAGE, ..Default::default() };
    let mut room = Room::new_with_limits(board().doc().unwrap().clone(), 2, 47, limits);
    room.settle();
    let first = room.s(0).execute("branch.create", &json!({"name": "Scans"})).unwrap()["id"].as_str().unwrap().to_string();
    room.settle();
    let out = room.s(0).execute("board.placePdf", &json!({"data": heavy_pdf(2, 49)})).unwrap();
    assert_eq!(ids(&out).len(), 2, "{out}");
    room.settle();
    // The server keeps the archived branch's pages.
    room.s(0).execute("branch.archive", &json!({"id": first})).unwrap();
    room.settle();
    let second = room.s(0).execute("branch.create", &json!({"name": "More scans"})).unwrap()["id"].as_str().unwrap().to_string();
    room.settle();
    // Two pages fit one edit, but not beside the two the archived branch holds.
    let out = room.s(0).execute("board.placePdf", &json!({"data": heavy_pdf(2, 50), "x": 0, "y": 700})).unwrap();
    assert_eq!(ids(&out).len(), 1, "{out}");
    assert!(out["warnings"][0].as_str().unwrap().contains("shared branches"), "{out}");
    room.settle();
    assert!(!room.s(0).message.as_deref().unwrap_or_default().contains("refused"), "{:?}", room.s(0).message);
    let mine = branch_head(room.s(0), &second).unwrap();
    assert_eq!(mine.images.len(), 1);
    let theirs = branch_head(room.s(1), &second).unwrap();
    assert!(mine.images.keys().eq(theirs.images.keys()), "everyone has the page");
}

#[test]
fn a_failed_session_batch_leaves_no_pdf_pages_marked() {
    check_rolled_back_pages(|s, steps| s.batch("Place scans", &steps).unwrap_err());
}

#[test]
fn a_failed_batch_leaves_no_pdf_pages_marked() {
    check_rolled_back_pages(|s, steps| {
        let commands = steps.map(|step| json!({"command": step.command, "params": step.params}));
        s.execute("command.batch", &json!({"commands": commands})).unwrap_err()
    });
}

fn check_rolled_back_pages(run_batch: impl FnOnce(&mut Session, [BatchStep; 2]) -> EngineError) {
    let pdf = heavy_pdf(1, 27);
    // The page's picture, placed off line.
    let mut off = board();
    off.execute("board.placePdf", &json!({"data": pdf})).unwrap();
    let page = off.doc().unwrap().images.values().next().and_then(|d| d.bytes()).unwrap().to_vec();
    let mut room = Room::new(board().doc().unwrap().clone(), 2, 42);
    let steps = [BatchStep::new("board.placePdf", json!({"data": pdf})), BatchStep::new("missing.command", json!({}))];
    let err = run_batch(room.s(0), steps);
    assert!(matches!(err, EngineError::UnknownCommand(_)), "{err}");
    assert!(room.s(0).doc().unwrap().images.is_empty(), "nothing placed");
    // The same picture placed as an ordinary one, with another past what a PDF's pages may
    // take beside it: ordinary pictures are not held to it.
    let same = json!({"data": base64::engine::general_purpose::STANDARD.encode(page), "name": "scan.png", "x": 0, "y": 0});
    let batch = json!({"commands": [{"command": "file.import", "params": same}, {"command": "file.import", "params": noise_import(1400, 28)}]});
    room.s(0).execute("command.batch", &batch).unwrap();
    room.settle();
    room.check();
    assert_eq!(room.s(1).doc().unwrap().images.len(), 2, "both ordinary pictures synced");
}

#[test]
fn pdf_pages_brought_back_unsent_still_count() {
    let mut room = Room::new(board().doc().unwrap().clone(), 2, 40);
    room.settle();
    room.s(0).execute("branch.create", &json!({"name": "Scans"})).unwrap();
    room.settle();
    // Placed, taken back and put back again before the branch's next sync.
    room.s(0).execute("board.placePdf", &json!({"data": heavy_pdf(1, 21)})).unwrap();
    room.s(0).execute("edit.undo", &json!({})).unwrap();
    room.s(0).execute("edit.redo", &json!({})).unwrap();
    let err = room.s(0).execute("file.import", &noise_import(1400, 22)).unwrap_err().to_string();
    assert!(err.contains("same edit"), "{err}");
    // A batch that takes them back and then fails puts them back as they were.
    let batch = json!({"commands": [
        {"command": "edit.undo", "params": {}},
        {"command": "node.set", "params": {"id": 999_999, "props": {"name": "nobody"}}},
    ]});
    room.s(0).execute("command.batch", &batch).unwrap_err();
    assert_eq!(room.s(0).doc().unwrap().images.len(), 1, "the page is back");
    let err = room.s(0).execute("file.import", &noise_import(1400, 23)).unwrap_err().to_string();
    assert!(err.contains("same edit"), "{err}");
    let largest = room.largest_unsent();
    assert!(largest > 0 && largest <= OPEN_SERVER_MESSAGE, "{largest} bytes against a public server's {OPEN_SERVER_MESSAGE}");
    room.settle();
}

#[test]
fn a_redo_refused_for_unsent_pages_keeps_its_step_to_retry() {
    let mut room = Room::new(board().doc().unwrap().clone(), 2, 45);
    room.settle();
    let id = room.s(0).execute("branch.create", &json!({"name": "Scans"})).unwrap()["id"].as_str().unwrap().to_string();
    room.settle();
    // Two edits that each went out, three pages in all: more than one edit carries.
    room.s(0).execute("board.placePdf", &json!({"data": heavy_pdf(2, 51)})).unwrap();
    room.settle();
    room.s(0).execute("board.placePdf", &json!({"data": heavy_pdf(1, 52), "x": 0, "y": 700})).unwrap();
    room.settle();
    for _ in 0..2 {
        room.s(0).execute("edit.undo", &json!({})).unwrap();
    }
    room.settle();
    // Both back before the next sync: the second is refused and stays to redo.
    room.s(0).execute("edit.redo", &json!({})).unwrap();
    let depths = |s: &Session| (s.ds().unwrap().history.undo.len(), s.ds().unwrap().history.redo.len());
    let before = depths(room.s(0));
    let err = room.s(0).execute("edit.redo", &json!({})).unwrap_err().to_string();
    assert!(err.contains("same edit"), "{err}");
    assert_eq!(depths(room.s(0)), before);
    assert_eq!(room.s(0).doc().unwrap().images.len(), 2);
    // Once the first is sent, it goes again.
    room.settle();
    room.s(0).execute("edit.redo", &json!({})).unwrap();
    room.settle();
    let mine = branch_head(room.s(0), &id).unwrap();
    assert_eq!(mine.images.len(), 3);
    let theirs = branch_head(room.s(1), &id).unwrap();
    assert!(mine.images.keys().eq(theirs.images.keys()), "everyone has the pages");
}

#[test]
fn a_pdfs_pages_count_until_they_go_out_on_a_branch_and_across_tabs() {
    let mut room = Room::new(board().doc().unwrap().clone(), 2, 38);
    room.settle();
    let main = room.s(0).active;
    room.s(0).execute("branch.create", &json!({"name": "Scans"})).unwrap();
    room.settle();
    let branch = room.s(0).active;
    // On the branch, separate commands wait for the next sync together: a picture imported after
    // the PDF, before that sync, that its message can't carry is refused.
    room.s(0).execute("board.placePdf", &json!({"data": heavy_pdf(1, 15)})).unwrap();
    let err = room.s(0).execute("file.import", &noise_import(1400, 16)).unwrap_err().to_string();
    assert!(err.contains("same edit"), "{err}");
    let largest = room.largest_unsent();
    assert!(largest > 0 && largest <= OPEN_SERVER_MESSAGE, "{largest} bytes against a public server's {OPEN_SERVER_MESSAGE}");
    room.settle();
    // Once the pages went out, the picture is no business of theirs.
    room.s(0).execute("file.import", &noise_import(1400, 16)).unwrap();
    room.settle();
    // On main, a batch that places a PDF, looks at the clean branch and comes back: the picture
    // after it is still counted with the pages.
    room.s(0).execute("doc.switch", &json!({"index": main})).unwrap();
    let before = room.s(0).doc().unwrap().clone();
    let step = |command: &str, params: Value| json!({"command": command, "params": params});
    let batch = json!({"commands": [
        step("board.placePdf", json!({"data": heavy_pdf(1, 17), "x": 0, "y": 0})),
        step("doc.switch", json!({"index": branch})),
        step("doc.switch", json!({"index": main})),
        step("file.import", noise_import(1400, 18)),
    ]});
    let err = room.s(0).execute("command.batch", &batch).unwrap_err().to_string();
    assert!(err.contains("same edit"), "{err}");
    room.s(0).execute("doc.switch", &json!({"index": main})).unwrap();
    assert!(*room.s(0).doc().unwrap() == before, "nothing placed");
    room.settle();
    room.check();
}

#[test]
fn the_picture_budget_follows_what_the_server_takes() {
    use crate::board_pdf::{MAX_PICTURE_BYTES, picture_budget};
    use figcraft_collab::message::HostInfo;
    let mut room = Room::new(board().doc().unwrap().clone(), 1, 34);
    let unknown = picture_budget(room.s(0));
    let mut with = |hosting: HostInfo| {
        room.s(0).live_mut().unwrap().hosting = Some(hosting);
        picture_budget(room.s(0))
    };
    let public = with(HostInfo { open: true, max_file_mb: 16, ..Default::default() });
    let small = with(HostInfo { open: true, max_file_mb: 4, ..Default::default() });
    let private = with(HostInfo { open: false, max_file_mb: 16, ..Default::default() });
    assert!(small < public && public == unknown && public < private, "{small} {public} {unknown} {private}");
    assert!(public * 2 <= OPEN_SERVER_MESSAGE && private <= MAX_PICTURE_BYTES);
    assert_eq!(picture_budget(&board()), MAX_PICTURE_BYTES, "not live: what the core carries");
}

#[test]
fn the_size_limit_counts_what_base64_decodes_to() {
    use crate::board_pdf::decoded_len;
    for n in 0..12 {
        let b64 = base64::engine::general_purpose::STANDARD.encode(vec![7u8; n]);
        assert_eq!(decoded_len(&b64), n, "{b64}");
        assert_eq!(decoded_len(b64.trim_end_matches('=')), n, "unpadded {b64}");
    }
}
