//! Video fills in `.fig` files (#856): a video paint comes in as an image fill of its video, which
//! the canvas shows by its first frame and the presenter plays; a video the file doesn't carry, or
//! one that can't play, shows the still frame the file keeps with it. Built in code: the shared
//! fixture schema plus the video paint fields.

use std::io::Write;

use figcraft_doc::Document;
use figcraft_doc::color::PaintKind;

use super::kiwi::{Kv, Schema};
use super::tests::{SCHEMA, arr, canvas, e, g, node, o, png, u, xy};
use super::try_import;

const VIDEO: [u8; 20] = [0x1d; 20];
const STILL: [u8; 20] = [0x2e; 20];

fn hex(hash: &[u8]) -> String {
    hash.iter().map(|b| format!("{b:02x}")).collect()
}

fn schema() -> Schema {
    let text =
        SCHEMA.replace("enum PaintType SOLID GRADIENT_LINEAR IMAGE EMOJI\n", "enum PaintType SOLID GRADIENT_LINEAR IMAGE EMOJI VIDEO\n").replace(
            "ImageScaleMode imageScaleMode\n",
            "ImageScaleMode imageScaleMode, Video video\nmessage Video byte[] hash, string name, uint dataBlob\n",
        );
    Schema::parse(&text).unwrap()
}

/// A video paint: its video (embedded in blob `blob` when given) and the still frame.
fn video_fill(blob: Option<u64>) -> Kv<'static> {
    let mut video = vec![("hash", Kv::Bytes(VIDEO.to_vec()))];
    if let Some(b) = blob {
        video.push(("dataBlob", u(b)));
    }
    o(vec![("type", e("VIDEO")), ("image", o(vec![("hash", Kv::Bytes(STILL.to_vec()))])), ("video", o(video)), ("imageScaleMode", e("FIT"))])
}

/// A page with a video-filled rectangle, and a component holding one with an instance of it.
fn message(blob: Option<(u64, Vec<u8>)>) -> Kv<'static> {
    let at = blob.as_ref().map(|(i, _)| *i);
    let filled =
        |id, par, name| node(id, Some((par, "!")), "RECTANGLE", name, vec![("size", xy(64.0, 64.0)), ("fillPaints", arr(vec![video_fill(at)]))]);
    let nodes = vec![
        node(0, None, "DOCUMENT", "Document", vec![]),
        node(1, Some((0, "!")), "CANVAS", "Page", vec![]),
        filled(10, 1, "Clip"),
        node(20, Some((1, "\"")), "SYMBOL", "Card", vec![("size", xy(64.0, 64.0))]),
        filled(21, 20, "Card clip"),
        node(30, Some((1, "#")), "INSTANCE", "Card copy", vec![("size", xy(64.0, 64.0)), ("symbolData", o(vec![("symbolID", g(20))]))]),
    ];
    let mut fields = vec![("nodeChanges", arr(nodes))];
    if let Some((_, bytes)) = blob {
        fields.push(("blobs", arr(vec![o(vec![("bytes", Kv::Bytes(bytes))])])));
    }
    o(fields)
}

/// A `.fig` zip of `message` with these `images/` members.
fn zipped(message: &Kv, images: &[(&[u8], Vec<u8>)]) -> Vec<u8> {
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let stored = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    z.start_file("canvas.fig", stored).unwrap();
    z.write_all(&canvas(&schema(), message)).unwrap();
    for (hash, bytes) in images {
        z.start_file(format!("images/{}", hex(hash)), stored).unwrap();
        z.write_all(bytes).unwrap();
    }
    z.finish().unwrap().into_inner()
}

fn clip() -> Vec<u8> {
    crate::video::test_clip(&[40, 200, 120]).unwrap()
}

/// The bytes behind each fill of the layers named `name`.
fn fills(doc: &Document, name: &str) -> Vec<Vec<u8>> {
    let layers: Vec<_> = doc.nodes().filter(|n| n.name == name).collect();
    assert!(!layers.is_empty(), "no layer {name}");
    layers
        .iter()
        .map(|n| {
            let Some(PaintKind::Image(img)) = n.fills.first().map(|p| &p.kind) else { panic!("{name}: {:?}", n.fills) };
            doc.images.get(&img.image).unwrap_or_else(|| panic!("{name}: no image {}", img.image)).bytes().unwrap().to_vec()
        })
        .collect()
}

fn no_skipped_paints(warnings: &[String]) {
    assert!(!warnings.iter().any(|w| w.contains("VIDEO") || w.contains("not supported")), "{warnings:?}");
}

#[test]
fn a_video_fill_comes_in_as_the_video_it_plays() {
    let video = clip();
    let file = zipped(&message(None), &[(&VIDEO, video.clone()), (&STILL, png())]);
    let (doc, warnings) = try_import(&file, "Videos").unwrap().unwrap();
    no_skipped_paints(&warnings);
    assert!(!warnings.iter().any(|w| w.contains("still frame")), "{warnings:?}");
    for name in ["Clip", "Card clip"] {
        for bytes in fills(&doc, name) {
            assert_eq!(bytes, video, "{name}: the fill holds the video");
        }
    }
    // The instance's copy carries it too.
    assert_eq!(fills(&doc, "Card clip").len(), 2);
    let clip_layer = doc.nodes().find(|n| n.name == "Clip").unwrap();
    let Some(PaintKind::Image(img)) = clip_layer.fills.first().map(|p| &p.kind) else { panic!("{:?}", clip_layer.fills) };
    assert_eq!(img.scale_mode, figcraft_doc::color::ImageScaleMode::Fit, "the paint's scale mode is kept");
    let data = doc.images.get(&img.image).unwrap();
    assert_eq!((data.width, data.height), (32, 32), "sized as the video's picture");
}

#[test]
fn a_video_that_travels_in_the_message_plays_too() {
    let video = clip();
    // A bare canvas, as the clipboard carries: no `images/`.
    let bytes = canvas(&schema(), &message(Some((0, video.clone()))));
    let (doc, warnings) = try_import(&bytes, "Pasted").unwrap().unwrap();
    no_skipped_paints(&warnings);
    assert_eq!(fills(&doc, "Clip"), vec![video]);
}

#[test]
fn a_missing_video_shows_its_still_frame() {
    let still = png();
    let file = zipped(&message(None), &[(&STILL, still.clone())]);
    let (doc, warnings) = try_import(&file, "Videos").unwrap().unwrap();
    no_skipped_paints(&warnings);
    assert_eq!(fills(&doc, "Clip"), vec![still]);
    assert_eq!(warnings.iter().filter(|w| w.contains("still frame")).count(), 1, "{warnings:?}");
}

#[test]
fn a_video_that_cant_play_shows_its_still_frame() {
    let still = png();
    // A movie with no picture that plays (a HEVC or damaged film reads the same).
    let film = b"\0\0\0\x18ftypisom\0\0\x02\0isomiso2".to_vec();
    let file = zipped(&message(None), &[(&VIDEO, film), (&STILL, still.clone())]);
    let (doc, warnings) = try_import(&file, "Videos").unwrap().unwrap();
    assert_eq!(fills(&doc, "Clip"), vec![still]);
    assert!(warnings.iter().any(|w| w.contains("still frame")), "{warnings:?}");
}

#[test]
fn a_video_with_neither_file_keeps_its_name_as_a_missing_image() {
    let file = zipped(&message(None), &[]);
    let (doc, warnings) = try_import(&file, "Videos").unwrap().unwrap();
    no_skipped_paints(&warnings);
    let layer = doc.nodes().find(|n| n.name == "Clip").unwrap();
    let Some(PaintKind::Image(img)) = layer.fills.first().map(|p| &p.kind) else { panic!("{:?}", layer.fills) };
    assert_eq!(img.image, hex(&VIDEO), "the video's own name, so it can be put back");
    assert!(doc.images.get(&img.image).is_some_and(crate::rest::is_missing_image));
}
