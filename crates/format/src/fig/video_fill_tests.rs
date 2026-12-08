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

/// A video paint naming `video` (in blob `video_blob` when given) and, when given, a still frame
/// (in blob `still_blob` when given).
fn paint(video: Option<(&[u8], Option<u64>)>, still: Option<Option<u64>>) -> Kv<'static> {
    let named = |hash: &[u8], blob: Option<u64>| {
        let mut fields = vec![("hash", Kv::Bytes(hash.to_vec()))];
        if let Some(b) = blob {
            fields.push(("dataBlob", u(b)));
        }
        o(fields)
    };
    let mut fields = vec![("type", e("VIDEO"))];
    if let Some(blob) = still {
        fields.push(("image", named(&STILL, blob)));
    }
    if let Some((hash, blob)) = video {
        fields.push(("video", named(hash, blob)));
    }
    fields.push(("imageScaleMode", e("FILL")));
    o(fields)
}

/// A page with one rectangle per `(name, paint)`, and these blobs.
fn page(layers: Vec<(&str, Kv<'static>)>, blobs: Vec<Vec<u8>>) -> Kv<'static> {
    let mut nodes = vec![node(0, None, "DOCUMENT", "Document", vec![]), node(1, Some((0, "!")), "CANVAS", "Page", vec![])];
    let positions = ["!", "\"", "#", "$"];
    for (i, (name, fill)) in layers.into_iter().enumerate() {
        nodes.push(node(10 + i as u64, Some((1, positions[i])), "RECTANGLE", name, vec![("size", xy(64.0, 64.0)), ("fillPaints", arr(vec![fill]))]));
    }
    let blobs = blobs.into_iter().map(|b| o(vec![("bytes", Kv::Bytes(b))])).collect();
    o(vec![("nodeChanges", arr(nodes)), ("blobs", arr(blobs))])
}

/// A movie with no picture that plays.
fn film() -> Vec<u8> {
    b"\0\0\0\x18ftypisom\0\0\x02\0isomiso2".to_vec()
}

#[test]
fn a_still_frame_that_travels_in_the_message_stands_in_for_a_missing_video() {
    let still = png();
    // A bare canvas, as the clipboard carries: the still frame is embedded, the video isn't there.
    let bytes = canvas(&schema(), &page(vec![("Clip", paint(Some((&VIDEO, None)), Some(Some(0))))], vec![still.clone()]));
    let (doc, warnings) = try_import(&bytes, "Pasted").unwrap().unwrap();
    no_skipped_paints(&warnings);
    assert_eq!(fills(&doc, "Clip"), vec![still]);
    assert!(warnings.iter().any(|w| w.contains("still frame")), "{warnings:?}");
}

#[test]
fn a_video_whose_frames_dont_decode_shows_its_still_frame() {
    // A well-formed H.264 film whose samples are garbage: it describes a picture it can't show.
    let mut video = clip();
    let at = video.windows(4).position(|w| w == b"mdat").unwrap();
    let size = u32::from_be_bytes(video[at - 4..at].try_into().unwrap()) as usize;
    video[at + 4..at - 4 + size].fill(0xFF);
    assert!(crate::video::size(&video).is_some(), "the container still reads");
    assert!(crate::video::poster(&video).is_none(), "its first frame doesn't decode");
    let still = png();
    let file = zipped(&message(None), &[(&VIDEO, video), (&STILL, still.clone())]);
    let (doc, warnings) = try_import(&file, "Videos").unwrap().unwrap();
    assert_eq!(fills(&doc, "Clip"), vec![still]);
    assert!(warnings.iter().any(|w| w.contains("still frame")), "{warnings:?}");
}

#[test]
fn a_video_named_by_two_hashes_keeps_its_still_frame() {
    // Two hashes name one embedded film that can't play; the first (which has no still frame)
    // gives the blob its name, the second keeps the still frame.
    const OTHER: [u8; 20] = [0x3f; 20];
    let message = page(vec![("Bare", paint(Some((&VIDEO, Some(0))), None)), ("Clip", paint(Some((&OTHER, Some(0))), Some(None)))], vec![film()]);
    let still = png();
    let file = zipped(&message, &[(&STILL, still.clone())]);
    let (doc, warnings) = try_import(&file, "Videos").unwrap().unwrap();
    no_skipped_paints(&warnings);
    assert_eq!(fills(&doc, "Clip"), vec![still]);
}

/// The fixture schema with video paints and the video trigger and action types.
fn media_schema() -> Schema {
    let text = SCHEMA
        .replace("enum PaintType SOLID GRADIENT_LINEAR IMAGE EMOJI\n", "enum PaintType SOLID GRADIENT_LINEAR IMAGE EMOJI VIDEO\n")
        .replace(
            "ImageScaleMode imageScaleMode\n",
            "ImageScaleMode imageScaleMode, Video video\nmessage Video byte[] hash, string name, uint dataBlob\n",
        )
        .replace("enum InteractionType ON_CLICK ON_HOVER\n", "enum InteractionType ON_CLICK ON_HOVER ON_MEDIA_HIT ON_MEDIA_END\n")
        .replace("CONDITIONAL SET_VARIABLE_MODE\n", "CONDITIONAL SET_VARIABLE_MODE UPDATE_MEDIA_RUNTIME\n")
        .replace("message Event InteractionType interactionType\n", "message Event InteractionType interactionType, float mediaHitTime\n");
    Schema::parse(&text).unwrap()
}

#[test]
fn video_triggers_come_in_from_fig_files_through_the_rest_importer() {
    use figcraft_doc::proto::{Action, Trigger};
    let on = |event: Vec<(&'static str, Kv<'static>)>, action: Kv<'static>| o(vec![("event", o(event)), ("actions", arr(vec![action]))]);
    let back = || o(vec![("connectionType", e("BACK"))]);
    let interactions = arr(vec![
        on(vec![("interactionType", e("ON_MEDIA_END"))], back()),
        on(vec![("interactionType", e("ON_MEDIA_HIT")), ("mediaHitTime", super::tests::f(0.2))], back()),
        on(vec![("interactionType", e("ON_CLICK"))], o(vec![("connectionType", e("UPDATE_MEDIA_RUNTIME")), ("transitionNodeID", g(10))])),
    ]);
    let layer =
        vec![("size", xy(64.0, 64.0)), ("fillPaints", arr(vec![paint(Some((&VIDEO, Some(0))), None)])), ("prototypeInteractions", interactions)];
    let nodes = vec![
        node(0, None, "DOCUMENT", "Document", vec![]),
        node(1, Some((0, "!")), "CANVAS", "Page", vec![]),
        node(10, Some((1, "!")), "RECTANGLE", "Clip", layer),
    ];
    let message = o(vec![("nodeChanges", arr(nodes)), ("blobs", arr(vec![o(vec![("bytes", Kv::Bytes(clip()))])]))]);
    let (doc, warnings) = try_import(&canvas(&media_schema(), &message), "Pasted").unwrap().unwrap();
    assert_eq!(fills(&doc, "Clip"), vec![clip()], "the layer holds the video");
    let its = &doc.nodes().find(|n| n.name == "Clip").unwrap().interactions;
    assert_eq!(its.iter().map(|i| i.trigger.clone()).collect::<Vec<_>>(), [Trigger::AfterVideoEnds], "{warnings:?}");
    assert_eq!(its[0].actions, [Action::Back]);
    assert!(!warnings.iter().any(|w| w.contains("not supported")), "{warnings:?}");
    // The pinned shared `.fig` mapper passes on neither a hit time nor video actions: both are
    // reported, not guessed.
    assert!(warnings.iter().any(|w| w.contains("video time triggers without a time")), "{warnings:?}");
    assert!(warnings.iter().any(|w| w.contains("update media runtime")), "{warnings:?}");
}

#[test]
fn a_video_paint_with_only_its_still_frame_shows_it() {
    let still = png();
    let file = zipped(&page(vec![("Clip", paint(None, Some(None)))], vec![]), &[(&STILL, still.clone())]);
    let (doc, warnings) = try_import(&file, "Videos").unwrap().unwrap();
    no_skipped_paints(&warnings);
    assert_eq!(fills(&doc, "Clip"), vec![still]);
}
