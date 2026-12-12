//! A PDF placed on a board (`board.placePdf`, `file.import`): one image layer per page in order,
//! in a row; capped with a note; damaged files and other files than boards refused; the pages
//! save and reach everyone in a live session.

use base64::Engine as _;
use figcraft_color::{Color, Paint, PaintKind};
use figcraft_doc::{Document, NodeId, NodeKind};
use serde_json::{Value, json};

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
