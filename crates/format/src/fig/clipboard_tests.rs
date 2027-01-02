//! The clipboard's `canvas.fig` (#1917): the paste fields Figma reads, the glyph outlines a text
//! layer needs to arrive editable, and helper pages (main components of copied instances) that
//! travel as hidden internal-only canvases instead of being pasted themselves.

use std::collections::BTreeMap;

use figcraft_doc::color::{ImageScaleMode, Paint, PaintKind};
use figcraft_doc::*;

use super::kiwi::Kv;
use super::{Archive, debug_json, decode_canvas, export, export_clipboard, try_import_pasted};

fn titled_doc() -> (Document, TextData) {
    let mut doc = Document::new("Clipboard");
    let page = doc.first_page().unwrap();
    let card = doc.create(page, NodeKind::Frame, "Card", 0.0, 0.0, 240.0, 120.0).unwrap();
    let mut text = TextData::new("Hi there\nnext");
    text.style.font_size = 20.0;
    text.auto_resize = TextAutoResize::WidthAndHeight;
    doc.create(card, NodeKind::Text(text.clone().into()), "Title", 10.0, 10.0, 200.0, 60.0).unwrap();
    (doc, text)
}

fn png() -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(3, 2, image::Rgba([12, 34, 56, 255]));
    let mut out = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
    out
}

fn clip(doc: &Document, key: &str, paste_id: u32) -> Vec<u8> {
    let export = export_clipboard(doc, key, paste_id).unwrap();
    assert!(export.warnings.is_empty(), "clipboard export warned: {:?}", export.warnings);
    export.canvas
}

#[test]
fn clipboard_export_writes_the_paste_fields_figma_reads() {
    let (mut doc, _) = titled_doc();
    doc.color_profile = color::ColorProfile::DisplayP3;
    let background = color::Color::new(0.18, 0.36, 0.72, 0.9);
    let page = doc.first_page().unwrap();
    if let Some(NodeKind::Page { background: bg, .. }) = doc.node_mut(page).map(|n| &mut n.kind) {
        *bg = background;
    }
    let card = doc.nodes().find(|n| n.name == "Card").unwrap().id;
    let fill = color::Color::new(0.92, 0.24, 0.47, 0.8);
    doc.node_mut(card).unwrap().fills = vec![color::Paint::solid(fill)];
    let export = export_clipboard(&doc, "testFileKey", 42).unwrap();
    assert!(export.canvas.starts_with(b"fig-kiwie\0\0\0"), "clipboard stays on fig-kiwi v101");
    let (schema, body) = decode_canvas(&export.canvas).unwrap();
    let msg = schema.decode_message(schema.find("Message").unwrap(), &body).unwrap();
    assert_eq!(msg.get("type").and_then(Kv::str), Some("NODE_CHANGES"));
    assert!(matches!(msg.get("pasteID"), Some(Kv::Int(42))), "{:?}", msg.get("pasteID"));
    assert_eq!(msg.get("pasteFileKey").and_then(Kv::str), Some("testFileKey"));
    assert_eq!(msg.get("pasteIsPartiallyOutsideEnclosingFrame").and_then(Kv::bool), Some(false));
    assert_eq!(msg.get("isCut").and_then(Kv::bool), Some(false));
    assert_eq!(msg.get("pasteEditorType").and_then(Kv::str), Some("DESIGN"));
    assert_eq!(msg.get("pasteAssetType").and_then(Kv::str), Some("UNKNOWN"));
    assert_eq!(msg.get("ackID"), Some(&Kv::Uint(0)));
    assert_eq!(msg.get("nodeChangeOrder").and_then(Kv::str), Some("GUID"));
    assert_eq!(msg.get("publishedAssetGuids").map(Kv::list), Some(&[][..]));

    let nodes = msg.get("nodeChanges").unwrap().list();
    let root = nodes.iter().find(|n| n.get("type").and_then(Kv::str) == Some("DOCUMENT")).unwrap();
    assert_eq!(root.get("documentColorProfile").and_then(Kv::str), Some("DISPLAY_P3"));
    let page = nodes.iter().find(|n| n.get("type").and_then(Kv::str) == Some("CANVAS")).unwrap();
    assert_eq!(page.get("name").and_then(Kv::str), Some("Page 1"));
    assert_eq!(page.get("visible").and_then(Kv::bool), Some(true));
    assert_eq!(page.get("internalOnly"), None);
    // The page background keeps its Display P3 components, not just the profile label.
    let bg = page.get("backgroundColor").unwrap();
    let near = |field: &str, want: f32| (bg.get(field).and_then(Kv::f64).unwrap() - f64::from(want)).abs() < 1e-5;
    assert!(near("r", background.r) && near("g", background.g) && near("b", background.b) && near("a", background.a), "{:?}", debug_json(bg));
    assert!((page.get("backgroundOpacity").and_then(Kv::f64).unwrap() - f64::from(background.a)).abs() < 1e-5);
    let page_guid = page.get("guid").unwrap();
    assert_eq!(debug_json(page_guid), serde_json::json!({"sessionID": 0, "localID": 1}));
    assert_eq!(debug_json(msg.get("pastePageId").unwrap()), debug_json(page_guid));

    let regions = msg.get("clipboardSelectionRegions").unwrap().list();
    assert_eq!(regions.len(), 1);
    assert_eq!(debug_json(regions[0].get("parent").unwrap()), debug_json(page_guid));
    assert_eq!(regions[0].get("focusType").and_then(Kv::str), Some("NONE"));
    let roots = regions[0].get("nodes").unwrap().list();
    assert_eq!(roots.len(), 1, "only the copied top-level layer is selected");
    let root_id = |key| roots[0].get(key).and_then(Kv::f64).unwrap();
    assert_eq!(export.selected_node_data, format!("{}:{}|4|0|0", root_id("sessionID"), root_id("localID")));
    let card = nodes.iter().find(|n| n.get("name").and_then(Kv::str) == Some("Card")).unwrap();
    let paint = card.get("fillPaints").unwrap().list()[0].clone();
    let pc = paint.get("color").unwrap();
    let near_paint = |field: &str, want: f32| (pc.get(field).and_then(Kv::f64).unwrap() - f64::from(want)).abs() < 1e-5;
    assert!(near_paint("r", fill.r) && near_paint("g", fill.g) && near_paint("b", fill.b) && near_paint("a", 1.0), "{:?}", debug_json(pc));
    assert!((paint.get("opacity").and_then(Kv::f64).unwrap() - f64::from(fill.a)).abs() < 1e-5, "{:?}", debug_json(&paint));
    assert_eq!(debug_json(&roots[0]), debug_json(card.get("guid").unwrap()));
    let card_parent = card.get("parentIndex").and_then(|p| p.get("guid")).unwrap();
    assert_eq!(debug_json(card_parent), debug_json(page_guid));
    // The paste fields are on the message itself, not written as a layer.
    assert!(nodes.iter().all(|n| n.get("pasteID").is_none() && n.get("pasteFileKey").is_none()));

    for id in [0, 0x8000_0000] {
        let clamped = clip(&doc, "testFileKey", id);
        let (schema, body) = decode_canvas(&clamped).unwrap();
        let msg = schema.decode_message(schema.find("Message").unwrap(), &body).unwrap();
        assert!(msg.get("pasteID").and_then(Kv::f64).is_some_and(|id| id > 0.0));
    }
    assert_ne!(super::clipboard_paste_id(), super::clipboard_paste_id());
}

#[test]
fn clipboard_export_writes_laid_out_glyphs_for_text_layers() {
    figcraft_text::scan_system_fonts();
    let (doc, td) = titled_doc();
    let layout = figcraft_text::layout(&td, None, None);
    let canvas = clip(&doc, "testFileKey", 7);
    let (schema, body) = decode_canvas(&canvas).unwrap();
    let msg = schema.decode_message(schema.find("Message").unwrap(), &body).unwrap();
    let nodes = msg.get("nodeChanges").unwrap().list();
    let title = nodes.iter().find(|n| n.get("name").and_then(Kv::str) == Some("Title")).unwrap();
    let text_data = title.get("textData").unwrap();
    assert_eq!(text_data.get("characters").and_then(Kv::str), Some("Hi there\nnext"));
    if layout.glyphs.is_empty() {
        // No font to lay the text out with: the layer stays plain text, as in a `.fig` file.
        assert_eq!(title.get("derivedTextData"), None);
        return;
    }
    let derived = title.get("derivedTextData").expect("laid-out text carries its clipboard glyph data");
    let size = derived.get("layoutSize").unwrap();
    assert!(size.get("x").and_then(Kv::f64).is_some_and(|x| x > 0.0));
    assert!(size.get("y").and_then(Kv::f64).is_some_and(|y| y > 0.0));

    let baselines = derived.get("baselines").unwrap().list();
    assert_eq!(baselines.len(), 2);
    assert_eq!(baselines[0].get("firstCharacter").and_then(Kv::f64), Some(0.0));
    assert_eq!(baselines[0].get("endCharacter").and_then(Kv::f64), Some(8.0));
    assert_eq!(baselines[1].get("firstCharacter").and_then(Kv::f64), Some(9.0));
    assert_eq!(baselines[1].get("endCharacter").and_then(Kv::f64), Some(13.0));
    for line in baselines {
        assert!(line.get("lineHeight").and_then(Kv::f64).is_some_and(|h| h > 0.0));
        assert!(line.get("lineY").and_then(Kv::f64).is_some());
        assert!(line.get("lineAscent").and_then(Kv::f64).is_some_and(|a| a > 0.0));
    }
    let lines = derived.get("derivedLines").unwrap().list();
    assert_eq!(lines.len(), 2);
    assert!(lines.iter().all(|l| l.get("directionality").and_then(Kv::str) == Some("LTR")));
    assert_eq!(derived.get("truncationStartIndex").and_then(Kv::f64), Some(-1.0));
    assert_eq!(derived.get("truncatedHeight").and_then(Kv::f64), Some(-1.0));

    let blobs = msg.get("blobs").unwrap().list();
    let glyphs = derived.get("glyphs").unwrap().list();
    let mut firsts: Vec<u32> = glyphs.iter().map(|g| g.get("firstCharacter").and_then(Kv::f64).unwrap() as u32).collect();
    assert!(firsts.windows(2).all(|w| w[0] < w[1]), "glyphs are sorted by character: {firsts:?}");
    firsts.sort_unstable();
    for g in glyphs {
        let blob = g.get("commandsBlob").and_then(Kv::f64).unwrap() as usize;
        assert!(blob < blobs.len(), "glyph blob {blob} out of range");
        let commands = blobs[blob].get("bytes").and_then(Kv::bytes).unwrap();
        assert!(!commands.is_empty());
        assert!(g.get("fontSize").and_then(Kv::f64).is_some_and(|s| s > 0.0));
        assert!(g.get("advance").and_then(Kv::f64).is_some_and(|a| a >= 0.0));
        assert!(g.get("rotation").and_then(Kv::f64).is_some());
        let pos = g.get("position").unwrap();
        assert!(pos.get("x").and_then(Kv::f64).is_some() && pos.get("y").and_then(Kv::f64).is_some());
    }

    // The space has no outline in the font: it still gets a glyph entry with an empty 1-byte path
    // blob and its real advance, or `there` would land at the wrong index.
    let space = glyphs.iter().find(|g| g.get("firstCharacter").and_then(Kv::f64) == Some(2.0)).expect("space glyph");
    let space_blob = space.get("commandsBlob").and_then(Kv::f64).unwrap() as usize;
    assert_eq!(blobs[space_blob].get("bytes").and_then(Kv::bytes), Some(&[0u8][..]));
    assert!(space.get("advance").and_then(Kv::f64).is_some_and(|a| a > 0.0), "the space keeps its real advance");
    let letter = glyphs.iter().find(|g| g.get("firstCharacter").and_then(Kv::f64) == Some(3.0)).expect("letter glyph");
    let letter_blob = letter.get("commandsBlob").and_then(Kv::f64).unwrap() as usize;
    assert!(blobs[letter_blob].get("bytes").and_then(Kv::bytes).unwrap().len() > 1, "a letter has an outline");

    let offsets = derived.get("logicalIndexToCharacterOffsetMap").unwrap().list();
    assert_eq!(offsets.len(), 13, "one offset per UTF-16 unit");
    let xs: Vec<f64> = offsets.iter().map(|o| o.f64().unwrap()).collect();
    assert!(xs.iter().all(|x| x.is_finite()));
    let space_x = space.get("position").and_then(|p| p.get("x")).and_then(Kv::f64).unwrap();
    assert!((xs[2] - space_x).abs() < 1e-3, "the space's offset is its pen position: {} vs {space_x}", xs[2]);
    assert!(xs[0] < xs[1] && xs[1] < xs[2] && xs[2] < xs[3], "LTR offsets advance: {xs:?}");

    let fonts = derived.get("fontMetaData").unwrap().list();
    assert!(!fonts.is_empty());
    for f in fonts {
        let key = f.get("key").unwrap();
        assert!(!key.get("family").and_then(Kv::str).unwrap_or_default().is_empty());
        assert!(key.get("style").and_then(Kv::str).is_some());
        assert!(key.get("postscript").and_then(Kv::str).is_some());
        assert!(f.get("fontLineHeight").and_then(Kv::f64).is_some_and(|r| r > 0.0));
        assert_eq!(f.get("fontDigest").and_then(Kv::bytes).map(<[u8]>::len), Some(20), "SHA-1 of the font");
        assert!(f.get("fontWeight").and_then(Kv::f64).is_some_and(|w| w > 0.0));
        assert!(matches!(f.get("fontStyle").and_then(Kv::str), Some("NORMAL" | "ITALIC")));
    }
}

#[test]
fn clipboard_export_embeds_image_fills_in_blobs() {
    let mut doc = Document::new("Clipboard");
    let page = doc.first_page().unwrap();
    let bytes = png();
    let (hash, _, _) = crate::add_image(&mut doc, bytes.clone()).unwrap();
    let id = doc.create(page, NodeKind::Rectangle, "Photo", 0.0, 0.0, 60.0, 40.0).unwrap();
    doc.node_mut(id).unwrap().fills = vec![Paint::image(hash.clone(), ImageScaleMode::Fill)];

    let canvas = clip(&doc, "testFileKey", 13);
    let (schema, body) = decode_canvas(&canvas).unwrap();
    let msg = schema.decode_message(schema.find("Message").unwrap(), &body).unwrap();
    let nodes = msg.get("nodeChanges").unwrap().list();
    let photo = nodes.iter().find(|n| n.get("name").and_then(Kv::str) == Some("Photo")).unwrap();
    let image = photo.get("fillPaints").unwrap().list()[0].get("image").unwrap();
    let want_hash: Vec<u8> = (0..20).filter_map(|i| u8::from_str_radix(super::image_reference(&bytes).get(2 * i..2 * i + 2)?, 16).ok()).collect();
    assert_eq!(image.get("hash").and_then(Kv::bytes), Some(want_hash.as_slice()));
    let blob = image.get("dataBlob").and_then(|v| match v {
        Kv::Uint(i) => Some(*i as usize),
        _ => None,
    });
    let blob = blob.expect("embedded image points at a blob");
    let blobs = msg.get("blobs").unwrap().list();
    assert_eq!(blobs[blob].get("bytes").and_then(Kv::bytes), Some(bytes.as_slice()));

    let (back, warnings) = try_import_pasted(&canvas, "Clipboard").unwrap().unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    let photo = back.nodes().find(|n| n.name == "Photo").unwrap();
    let PaintKind::Image(img) = &photo.fills[0].kind else { panic!("expected an image fill") };
    let image = back.images.get(&img.image).expect("image bytes restored");
    assert_eq!(image.bytes().as_deref().map(Vec::as_slice), Some(bytes.as_slice()));
}

#[test]
fn clipboard_export_keeps_text_and_hierarchy_through_paste_import() {
    let (doc, _) = titled_doc();
    let canvas = clip(&doc, "testFileKey", 9);
    let (back, warnings) = try_import_pasted(&canvas, "Clipboard").expect("a canvas").expect("imports");
    assert!(warnings.is_empty(), "{warnings:?}");
    let card = back.nodes().find(|n| n.name == "Card").expect("card");
    assert_eq!((card.width, card.height), (240.0, 120.0));
    let title = back.node(*card.children.first().unwrap()).unwrap();
    assert_eq!(title.name, "Title");
    let text = title.kind.text().expect("text layer");
    assert_eq!(text.characters, "Hi there\nnext");
    assert_eq!(text.style.font_size, 20.0);
}

#[test]
fn later_pages_of_a_clipboard_export_are_hidden_internal_only_helpers() {
    let mut doc = Document::new("Components");
    let page = doc.first_page().unwrap();
    doc.create(page, NodeKind::Rectangle, "Shape", 0.0, 0.0, 40.0, 20.0).unwrap();
    let helper = doc.add_page("Internal Only Canvas");
    let component = NodeKind::Component { description: String::new(), props: BTreeMap::new(), prop_order: Vec::new() };
    let chip = doc.create(helper, component, "Chip", 0.0, 0.0, 80.0, 32.0).unwrap();
    // A copied instance of `Chip` on the page, with its main on the helper page.
    let inst = doc.alloc_id();
    let mut root = doc.node(chip).unwrap().clone();
    (root.id, root.kind, root.parent, root.source) = (inst, NodeKind::Instance { component: chip, props: BTreeMap::new() }, None, Some(chip));
    root.children.clear();
    root.name = "Copy".into();
    doc.insert(root, page, None).unwrap();

    let canvas = clip(&doc, "testFileKey", 11);
    let (schema, body) = decode_canvas(&canvas).unwrap();
    let msg = schema.decode_message(schema.find("Message").unwrap(), &body).unwrap();
    let nodes = msg.get("nodeChanges").unwrap().list();
    let canvases: Vec<&Kv> = nodes.iter().filter(|n| n.get("type").and_then(Kv::str) == Some("CANVAS")).collect();
    assert_eq!(canvases.len(), 2);
    assert_eq!(canvases[0].get("name").and_then(Kv::str), Some("Page 1"));
    assert_eq!(canvases[0].get("visible").and_then(Kv::bool), Some(true));
    assert_eq!(canvases[0].get("internalOnly"), None);
    assert_eq!(canvases[1].get("name").and_then(Kv::str), Some("Internal Only Canvas"));
    assert_eq!(canvases[1].get("visible").and_then(Kv::bool), Some(false));
    assert_eq!(canvases[1].get("internalOnly").and_then(Kv::bool), Some(true));
    let helper_guid = debug_json(canvases[1].get("guid").unwrap());
    let chip_node = nodes.iter().find(|n| n.get("name").and_then(Kv::str) == Some("Chip")).unwrap();
    assert_eq!(debug_json(chip_node.get("parentIndex").and_then(|p| p.get("guid")).unwrap()), helper_guid);
    assert!(matches!(chip_node.get("type").and_then(Kv::str), Some("SYMBOL")));

    // Only the copied layers are in the selection region, not the helper page or its component.
    let regions = msg.get("clipboardSelectionRegions").unwrap().list();
    assert_eq!(regions.len(), 1);
    let selected: Vec<String> = regions[0].get("nodes").unwrap().list().iter().map(|g| debug_json(g).to_string()).collect();
    let mut expected = Vec::new();
    for name in ["Shape", "Copy"] {
        let n = nodes.iter().find(|n| n.get("name").and_then(Kv::str) == Some(name)).unwrap();
        expected.push(debug_json(n.get("guid").unwrap()).to_string());
    }
    assert_eq!(selected, expected);
    assert!(selected.iter().all(|g| g != &helper_guid.to_string()));

    // A paste of the payload brings the layers onto the page and the main as the instance's
    // library store entry, never as a second pasted layer.
    let (back, _) = try_import_pasted(&canvas, "Clipboard").expect("a canvas").expect("imports");
    let pasted_page = back.first_page().unwrap();
    let children: Vec<&str> = back.node(pasted_page).unwrap().children.iter().map(|c| back.node(*c).unwrap().name.as_str()).collect();
    assert_eq!(children, ["Shape", "Copy"]);
    let copy = back.nodes().find(|n| n.name == "Copy").expect("the pasted instance");
    let NodeKind::Instance { component, .. } = &copy.kind else { panic!("Copy must stay an instance: {:?}", copy.kind) };
    let main = back.node(*component).expect("its main came along");
    assert_eq!(main.name, "Chip");
    assert!(matches!(main.kind, NodeKind::Component { .. }));
    assert_ne!(main.parent, Some(pasted_page));
    assert!(back.is_remote(*component), "the internal-only main lands in the library store");

    // A normal `.fig` export still writes later pages as ordinary visible pages.
    let (bytes, _) = export(&doc, None).unwrap();
    let archive = Archive::open(&bytes).unwrap();
    let (schema, body) = decode_canvas(&archive.canvas).unwrap();
    let msg = schema.decode_message(schema.find("Message").unwrap(), &body).unwrap();
    let nodes = msg.get("nodeChanges").unwrap().list();
    let helper = nodes.iter().find(|n| n.get("name").and_then(Kv::str) == Some("Internal Only Canvas")).unwrap();
    assert_eq!(helper.get("type").and_then(Kv::str), Some("CANVAS"));
    assert_eq!(helper.get("visible").and_then(Kv::bool), Some(true));
    assert_eq!(helper.get("internalOnly"), None);
    let chip = nodes.iter().find(|n| n.get("name").and_then(Kv::str) == Some("Chip")).unwrap();
    assert_eq!(chip.get("parentIndex").and_then(|p| p.get("guid")).map(debug_json), Some(debug_json(helper.get("guid").unwrap())));
}
