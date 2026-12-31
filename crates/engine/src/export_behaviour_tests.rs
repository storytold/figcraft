//! Export behaviour suite, written from the public documentation of design tools: export settings
//! (scales, fixed widths and heights, suffixes, formats, the advanced options), what an export
//! covers (effects, strokes, hidden layers, masks, slices, clipping, rotation, sub-pixel sizes),
//! exporting several layers, Export frames to PDF and the Copy as actions. Each rule is a table row
//! or an assert with a one-line derivation; where the documentation is silent the row says so and
//! pins today's behaviour.

// The tables read best as tuples.
#![allow(clippy::type_complexity)]

use base64::Engine as _;
use serde_json::{Value, json};

use crate::Session;
use crate::params::id_of;
use figcraft_doc::{Effect, EffectKind, NodeId};

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

fn id(v: &Value) -> NodeId {
    id_of(&v["id"]).unwrap()
}

/// A rectangle filled with `fill` (hex).
fn rect(s: &mut Session, x: f64, y: f64, w: f64, h: f64, fill: &str, parent: Option<NodeId>) -> NodeId {
    let mut p = json!({"x": x, "y": y, "width": w, "height": h});
    if let Some(parent) = parent {
        p["parent"] = json!(parent);
    }
    let r = id(&ex(s, "shape.rectangle", p));
    set(s, &[r], json!({"fills": [fill]}));
    r
}

fn frame(s: &mut Session, x: f64, y: f64, w: f64, h: f64, clip: bool) -> NodeId {
    let f = id(&ex(s, "frame.create", json!({"x": x, "y": y, "width": w, "height": h})));
    set(s, &[f], json!({"clip": clip, "fills": []}));
    f
}

fn set(s: &mut Session, ids: &[NodeId], props: Value) {
    ex(s, "node.set", json!({"ids": ids, "props": props}));
}

fn name(s: &mut Session, id: NodeId, name: &str) {
    set(s, &[id], json!({"name": name}));
}

/// The bytes `file.export` returns for `p`.
fn export(s: &mut Session, p: Value) -> Vec<u8> {
    let r = ex(s, "file.export", p);
    base64::engine::general_purpose::STANDARD.decode(r["data"].as_str().unwrap()).unwrap()
}

fn png_size(b: &[u8]) -> (u32, u32) {
    assert!(b.starts_with(b"\x89PNG"), "not a PNG");
    (u32::from_be_bytes([b[16], b[17], b[18], b[19]]), u32::from_be_bytes([b[20], b[21], b[22], b[23]]))
}

fn pixels(b: &[u8]) -> image::RgbaImage {
    image::load_from_memory(b).unwrap().to_rgba8()
}

fn text(b: &[u8]) -> String {
    String::from_utf8(b.to_vec()).unwrap()
}

/// A drop shadow: offset, blur radius, spread.
fn shadow(s: &mut Session, id: NodeId, offset: (f64, f64), radius: f64, spread: f64) {
    let mut e = Effect::of_type("dropShadow").unwrap();
    if let EffectKind::DropShadow(sh) = &mut e.kind {
        (sh.offset, sh.radius, sh.spread) = (offset, radius, spread);
    }
    s.doc_mut().unwrap().get_mut(id).unwrap().effects.push(e);
}

fn file_names(r: &Value) -> Vec<String> {
    r["files"].as_array().unwrap().iter().map(|f| f["name"].as_str().unwrap().to_string()).collect()
}

#[test]
fn export_sizes_follow_the_scale_or_the_fixed_side() {
    let mut s = Session::new();
    let r = rect(&mut s, 0.0, 0.0, 100.0, 50.0, "#FF0000", None);
    // (size, pixel size, derivation)
    let rows: [(&str, (u32, u32), &str); 10] = [
        ("0.5x", (50, 25), "half scale halves both sides"),
        ("0.75x", (75, 38), "docs silent: a fractional side rounds up (37.5 → 38)"),
        ("1x", (100, 50), "1x is the layer's own size"),
        ("1.5x", (150, 75), "1.5x multiplies both sides"),
        ("2x", (200, 100), "2x doubles both sides"),
        ("3x", (300, 150), "3x triples both sides"),
        ("4x", (400, 200), "4x is the largest preset"),
        ("512w", (512, 256), "a width fixes the width; the height keeps the proportions"),
        ("200h", (400, 200), "a height fixes the height; the width keeps the proportions"),
        ("64w", (64, 32), "a fixed width can also shrink"),
    ];
    for (size, want, why) in rows {
        assert_eq!(png_size(&export(&mut s, json!({"ids": [r], "size": size}))), want, "{size}: {why}");
    }
    assert_eq!(png_size(&export(&mut s, json!({"ids": [r], "scale": 3}))), (300, 150), "`scale` is the same as `3x`");
    let odd = rect(&mut s, 0.0, 100.0, 100.0, 30.0, "#FF0000", None);
    assert_eq!(png_size(&export(&mut s, json!({"ids": [odd], "size": "512w"}))), (512, 154), "docs silent: the other side rounds up (153.6)");
}

#[test]
fn export_file_names_take_the_suffix_and_slashes_make_folders() {
    let mut s = Session::new();
    let icon = rect(&mut s, 0.0, 0.0, 32.0, 32.0, "#FF0000", None);
    name(&mut s, icon, "Icon");
    ex(&mut s, "export.add", json!({"ids": [icon]}));
    ex(&mut s, "export.add", json!({"ids": [icon]}));
    ex(&mut s, "export.add", json!({"ids": [icon], "setting": {"size": "1x", "suffix": "-dark", "format": "svg"}}));
    ex(&mut s, "export.add", json!({"ids": [icon], "setting": {"size": "1x", "format": "png"}}));
    let close = rect(&mut s, 50.0, 0.0, 16.0, 16.0, "#000000", None);
    name(&mut s, close, "icons/close");
    ex(&mut s, "export.add", json!({"ids": [close]}));
    let sneaky = rect(&mut s, 80.0, 0.0, 16.0, 16.0, "#000000", None);
    name(&mut s, sneaky, "../up/./x");
    ex(&mut s, "export.add", json!({"ids": [sneaky]}));
    let r = ex(&mut s, "file.exportLayers", json!({"ids": [icon, close, sneaky]}));
    // (file, derivation)
    let rows: [(&str, &str); 6] = [
        ("Icon.png", "a 1x setting without a suffix is the layer name"),
        ("Icon@2x.png", "a new setting steps the scale up and fills in a matching @2x suffix"),
        ("Icon-dark.svg", "the suffix goes after the layer name (docs silent on a prefix: there is none, names start with the layer name)"),
        ("Icon 2.png", "docs silent: a name used twice gets a number"),
        ("icons/close.png", "a slash in a layer name exports into a folder of that name"),
        ("up/x.png", "docs silent: `.` and `..` segments are dropped, so a name never leaves the export folder"),
    ];
    let names = file_names(&r);
    for (i, (want, why)) in rows.iter().enumerate() {
        assert_eq!(names.get(i).map(String::as_str), Some(*want), "{why}");
    }
    // Into a folder: the slash makes a subfolder.
    let dir = std::env::temp_dir().join(format!("figcraft-export-names-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    ex(&mut s, "file.exportLayers", json!({"ids": [close], "dir": dir.to_string_lossy()}));
    assert!(dir.join("icons").join("close.png").is_file(), "the folder is created");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn export_formats_and_what_each_keeps() {
    let mut s = Session::new();
    let side = 128;
    let e = id(&ex(&mut s, "shape.ellipse", json!({"x": 0, "y": 0, "width": side, "height": side})));
    set(&mut s, &[e], json!({"fills": ["#FF0000"]}));
    let png = export(&mut s, json!({"ids": [e], "format": "png"}));
    let jpg = export(&mut s, json!({"ids": [e], "format": "jpg"}));
    let svg = export(&mut s, json!({"ids": [e], "format": "svg"}));
    let pdf = export(&mut s, json!({"ids": [e], "format": "pdf"}));
    // (bytes, signature, derivation)
    let rows: [(&[u8], &[u8], &str); 4] = [
        (&png, b"\x89PNG", "PNG is a raster image"),
        (&jpg, b"\xFF\xD8\xFF", "JPG is a raster image"),
        (&svg, b"<svg", "SVG is vector markup"),
        (&pdf, b"%PDF", "PDF is a vector document"),
    ];
    for (bytes, sig, why) in rows {
        assert!(bytes.starts_with(sig), "{why}");
    }
    let png = pixels(&png);
    let jpg = pixels(&jpg);
    // Keep the corner block clear of the ellipse so JPEG ringing at the edge does not affect the matte check.
    for y in 0..8 {
        for x in 0..8 {
            assert_eq!(png.get_pixel(x, y)[3], 0, "PNG keeps transparency outside the circle at ({x}, {y})");
            let corner = jpg.get_pixel(x, y);
            assert!(corner.0[..3].iter().all(|&channel| channel > 245), "JPG composites onto white at ({x}, {y}): {corner:?}");
        }
    }
    let mid = *jpg.get_pixel(side / 2, side / 2);
    assert!(mid[0] > 240 && mid[1] < 16 && mid[2] < 16, "docs silent: JPG quality is fixed and high (flat colours come back within a few levels)");
}

#[test]
fn contents_only_leaves_out_overlapping_layers() {
    let mut s = Session::new();
    let a = rect(&mut s, 0.0, 0.0, 100.0, 100.0, "#FF0000", None);
    rect(&mut s, 50.0, 50.0, 100.0, 100.0, "#0000FF", None);
    let own = pixels(&export(&mut s, json!({"ids": [a]})));
    assert_eq!(own.get_pixel(75, 75).0, [255, 0, 0, 255], "by default only the layer's own contents are exported");
    let all = export(&mut s, json!({"ids": [a], "contentsOnly": false}));
    assert_eq!(png_size(&all), (100, 100), "with contents only off the export keeps the layer's bounds");
    assert_eq!(pixels(&all).get_pixel(75, 75).0, [0, 0, 255, 255], "with contents only off, layers overlapping it are included");
    // The setting is kept on the layer and used by its exports.
    ex(&mut s, "export.add", json!({"ids": [a], "setting": {"size": "1x", "contentsOnly": false}}));
    assert!(!s.doc().unwrap().node(a).unwrap().exports[0].contents_only, "the export setting keeps the option");
    let r = ex(&mut s, "file.exportLayers", json!({"ids": [a]}));
    let data = base64::engine::general_purpose::STANDARD.decode(r["files"][0]["data"].as_str().unwrap()).unwrap();
    assert_eq!(pixels(&data).get_pixel(75, 75).0, [0, 0, 255, 255], "a layer's own setting is honoured");
}

#[test]
fn penpot_v20_export_limits_shadows_in_all_directions() {
    let mut session = Session::new();
    for (index, offset, size) in
        [((0.0, 0.0), (-12.0, -7.0), (112, 107)), ((200.0, 0.0), (13.0, -9.0), (113, 109)), ((400.0, 0.0), (-3.0, 14.0), (103, 114))]
    {
        let r = rect(&mut session, index.0, index.1, 100.0, 100.0, "#FF0000", None);
        shadow(&mut session, r, offset, 0.0, 0.0);
        assert_eq!(png_size(&export(&mut session, json!({"ids":[r]}))), size, "a sharp offset shadow must extend only the touched export edges");
        assert_eq!(
            png_size(&export(&mut session, json!({"ids":[r], "includeBoundingBox": true}))),
            (100, 100),
            "explicit bounding-box exports must not grow due to a shadow"
        );
    }
}

#[test]
fn what_an_export_covers() {
    let mut s = Session::new();
    let size = |s: &mut Session, id: NodeId| png_size(&export(s, json!({"ids": [id]})));
    // Strokes: (align, weight, size, derivation)
    let strokes: [(&str, f64, (u32, u32), &str); 3] = [
        ("inside", 4.0, (100, 50), "an inside stroke stays within the layer"),
        ("center", 4.0, (104, 54), "a centre stroke reaches half its weight outside"),
        ("outside", 4.0, (108, 58), "an outside stroke reaches its whole weight outside"),
    ];
    for (k, (align, w, want, why)) in strokes.into_iter().enumerate() {
        let r = rect(&mut s, 0.0, 200.0 * k as f64, 100.0, 50.0, "#FF0000", None);
        set(&mut s, &[r], json!({"strokes": ["#000000"], "strokeWeight": w, "strokeAlign": align}));
        assert_eq!(size(&mut s, r), want, "{why}");
    }
    // A shadow extends the export towards its offset: blur 4 reaches 4 (its radius, as the
    // reference tool's exports measure), moved 10 down, so 4 more on the left and right, 14 more
    // below, none above.
    let r = rect(&mut s, 400.0, 0.0, 100.0, 100.0, "#FF0000", None);
    shadow(&mut s, r, (0.0, 10.0), 4.0, 0.0);
    assert_eq!(size(&mut s, r), (108, 114), "effects extend the bounds, in the direction the shadow falls");
    assert_eq!(pixels(&export(&mut s, json!({"ids": [r]}))).get_pixel(6, 0).0, [255, 0, 0, 255], "the layer's top edge is the image's top edge");
    // Include bounding box: the layer's box, whatever it paints outside it.
    let b = export(&mut s, json!({"ids": [r], "includeBoundingBox": true}));
    assert_eq!(png_size(&b), (100, 100), "include bounding box exports the layer's own box");
    // Frames: clipping frames export their box, others everything they hold.
    let clip = frame(&mut s, 0.0, 800.0, 100.0, 100.0, true);
    rect(&mut s, 50.0, 50.0, 100.0, 100.0, "#00FF00", Some(clip));
    assert_eq!(size(&mut s, clip), (100, 100), "a frame that clips its content exports its own box");
    let open = frame(&mut s, 300.0, 800.0, 100.0, 100.0, false);
    rect(&mut s, 50.0, 50.0, 100.0, 100.0, "#00FF00", Some(open));
    assert_eq!(size(&mut s, open), (150, 150), "a frame that doesn't clip exports the content outside it too");
    // Hidden layers paint nothing and take no room.
    let holder = frame(&mut s, 600.0, 800.0, 100.0, 100.0, false);
    let hidden = rect(&mut s, 50.0, 50.0, 200.0, 200.0, "#00FF00", Some(holder));
    set(&mut s, &[hidden], json!({"visible": false}));
    assert_eq!(size(&mut s, holder), (100, 100), "a hidden layer doesn't make the export larger");
    let lone = export(&mut s, json!({"ids": [hidden]}));
    assert!(pixels(&lone).pixels().all(|p| p[3] == 0), "docs silent: exporting a hidden layer gives an empty image of its size");
    // Rotation: the export is the rotated layer's upright bounding box.
    let rot = rect(&mut s, 0.0, 1200.0, 100.0, 50.0, "#FF0000", None);
    set(&mut s, &[rot], json!({"rotation": 90}));
    assert_eq!(size(&mut s, rot), (50, 100), "a layer turned 90° exports its upright bounds");
    let rot45 = rect(&mut s, 300.0, 1200.0, 100.0, 100.0, "#FF0000", None);
    set(&mut s, &[rot45], json!({"rotation": 45}));
    assert_eq!(size(&mut s, rot45), (142, 142), "a square turned 45° exports its diagonal (141.4, rounded up)");
    // Sub-pixel bounds round outwards to whole pixels at the export scale (docs silent).
    let sub = rect(&mut s, 600.5, 1200.25, 10.2, 10.2, "#FF0000", None);
    assert_eq!(size(&mut s, sub), (11, 11), "docs silent: 10.2 rounds up to 11");
    assert_eq!(png_size(&export(&mut s, json!({"ids": [sub], "scale": 2}))), (21, 21), "docs silent: at 2x 20.4 rounds up to 21");
    assert!(pixels(&export(&mut s, json!({"ids": [sub]}))).get_pixel(0, 0)[3] > 200, "the image starts at the layer's own edge");
}

#[test]
fn masks_and_slices_export_what_shows() {
    let mut s = Session::new();
    // A 50×50 circle masking a 200×200 square: the group exports what the mask shows.
    let m = id(&ex(&mut s, "shape.ellipse", json!({"x": 0, "y": 0, "width": 50, "height": 50})));
    let big = rect(&mut s, 0.0, 0.0, 200.0, 200.0, "#FF0000", None);
    let g = id(&ex(&mut s, "object.mask", json!({"ids": [m, big]})));
    assert_eq!(png_size(&export(&mut s, json!({"ids": [g]}))), (50, 50), "a mask limits what shows, so the export is the mask's area");
    // A slice exports everything visible in its area, from any layer.
    let under = rect(&mut s, 300.0, 0.0, 100.0, 100.0, "#00FF00", None);
    let slice = id(&ex(&mut s, "node.create", json!({"type": "slice", "x": 325, "y": 25, "width": 50, "height": 50})));
    let png = export(&mut s, json!({"ids": [slice]}));
    assert_eq!(png_size(&png), (50, 50), "a slice exports its own area");
    assert_eq!(pixels(&png).get_pixel(25, 25).0, [0, 255, 0, 255], "a slice exports the layers under it");
    let _ = under;
}

/// Ignore overlapping layers (contents only) on a slice: inside a frame or group the slice exports
/// only what is in that container; off, or on the page, everything in its area.
#[test]
fn a_slice_in_a_frame_or_group_exports_only_that_container() {
    let mut s = Session::new();
    let slice_in = |s: &mut Session, parent: Option<NodeId>, x: f64| {
        let mut p = json!({"type": "slice", "x": x, "y": 25, "width": 50, "height": 50});
        if let Some(parent) = parent {
            p["parent"] = json!(parent);
        }
        id(&ex(s, "node.create", p))
    };
    let at = |s: &mut Session, p: Value| pixels(&export(s, p)).get_pixel(40, 40).0;
    // A frame holding a red square and a slice, with a blue square on the page above it.
    let f = frame(&mut s, 0.0, 0.0, 100.0, 100.0, false);
    rect(&mut s, 0.0, 0.0, 100.0, 100.0, "#FF0000", Some(f));
    let in_frame = slice_in(&mut s, Some(f), 25.0);
    rect(&mut s, 50.0, 50.0, 100.0, 100.0, "#0000FF", None);
    assert_eq!(png_size(&export(&mut s, json!({"ids": [in_frame]}))), (50, 50), "the slice still exports its own area");
    assert_eq!(at(&mut s, json!({"ids": [in_frame]})), [255, 0, 0, 255], "on by default: only the frame's content, the blue square left out");
    assert_eq!(at(&mut s, json!({"ids": [in_frame], "contentsOnly": false})), [0, 0, 255, 255], "off: everything in the slice's area");
    // The same in a group.
    let red = rect(&mut s, 300.0, 0.0, 100.0, 100.0, "#FF0000", None);
    let grouped = slice_in(&mut s, None, 325.0);
    let g = id(&ex(&mut s, "object.group", json!({"ids": [red, grouped]})));
    assert_eq!(s.doc().unwrap().node(grouped).unwrap().parent, Some(g));
    rect(&mut s, 350.0, 50.0, 100.0, 100.0, "#0000FF", None);
    assert_eq!(at(&mut s, json!({"ids": [grouped]})), [255, 0, 0, 255], "in a group: only the group's content");
    assert_eq!(at(&mut s, json!({"ids": [grouped], "contentsOnly": false})), [0, 0, 255, 255], "off: everything in its area");
    // On the page the option has no effect.
    rect(&mut s, 600.0, 0.0, 100.0, 100.0, "#FF0000", None);
    let top = slice_in(&mut s, None, 625.0);
    rect(&mut s, 650.0, 50.0, 100.0, 100.0, "#0000FF", None);
    assert_eq!(at(&mut s, json!({"ids": [top]})), [0, 0, 255, 255], "on the page: everything in its area, with the option on");
    assert_eq!(at(&mut s, json!({"ids": [top], "contentsOnly": false})), [0, 0, 255, 255], "on the page: everything in its area, with it off");
}

#[test]
fn several_layers_and_frames_to_pdf() {
    let mut s = Session::new();
    let a = rect(&mut s, 0.0, 0.0, 40.0, 40.0, "#FF0000", None);
    let b = rect(&mut s, 100.0, 0.0, 20.0, 20.0, "#0000FF", None);
    name(&mut s, a, "A");
    name(&mut s, b, "B");
    ex(&mut s, "export.add", json!({"ids": [a, b]}));
    ex(&mut s, "export.add", json!({"ids": [b], "setting": {"size": "1x", "format": "svg"}}));
    let r = ex(&mut s, "file.exportLayers", json!({"ids": [a, b]}));
    assert_eq!(file_names(&r), ["A.png", "B.png", "B.svg"], "several selected layers export one file per layer and setting");
    // docs silent: one-off `file.export` of a selection draws the layers into one file covering them all.
    assert_eq!(png_size(&export(&mut s, json!({"ids": [a, b]}))), (120, 40), "docs silent: a one-off export of several layers is one image");
    // Export frames to PDF: one page per visible top-level frame, in reading order.
    let f1 = frame(&mut s, 0.0, 500.0, 100.0, 100.0, true);
    let f2 = frame(&mut s, 200.0, 500.0, 100.0, 100.0, true);
    let f3 = frame(&mut s, 400.0, 500.0, 100.0, 100.0, true);
    set(&mut s, &[f3], json!({"visible": false}));
    let r = ex(&mut s, "file.exportFramesPdf", json!({}));
    assert_eq!(r["pages"], 2, "every visible top-level frame is one page; other layers and hidden frames are left out");
    // A PDF of several frames from the export settings: one page each.
    let pdf = export(&mut s, json!({"ids": [f1, f2], "format": "pdf"}));
    let raw = String::from_utf8_lossy(&pdf);
    assert_eq!(raw.matches("/Type/Page").count() - raw.matches("/Type/Pages").count(), 2, "frames exported to PDF get a page each");
}

#[test]
fn svg_export_options() {
    let mut s = Session::new();
    let a = rect(&mut s, 0.0, 0.0, 40.0, 40.0, "#FF0000", None);
    let b = rect(&mut s, 50.0, 0.0, 40.0, 40.0, "#FF0000", None);
    name(&mut s, a, "Card");
    name(&mut s, b, "Card");
    let plain = text(&export(&mut s, json!({"ids": [a, b], "format": "svg"})));
    assert!(!plain.contains("id=\"Card"), "the id attribute is off by default");
    let ids = text(&export(&mut s, json!({"ids": [a, b], "format": "svg", "svgIdAttribute": true})));
    assert!(ids.contains("id=\"Card\""), "include id attribute names elements after their layers");
    assert!(ids.contains("id=\"Card_2\""), "docs silent: ids are unique in the file, so a repeated name gets a number");
    // Text: outlined by default; kept as text when outlining is off.
    let t = id(&ex(&mut s, "text.create", json!({"text": "Hello", "x": 0, "y": 100})));
    let outlined = text(&export(&mut s, json!({"ids": [t], "format": "svg"})));
    assert!(!outlined.contains("<text"), "outline text is on by default: text becomes paths");
    let live = text(&export(&mut s, json!({"ids": [t], "format": "svg", "svgOutlineText": false})));
    // Without a font nothing lays out, so there is no text to keep (CI has no fonts).
    let has_glyphs = figcraft_text::layout_node(s.doc().unwrap().node(t).unwrap()).is_some_and(|(l, _)| !l.glyphs.is_empty());
    if has_glyphs {
        assert!(live.contains("<text") && live.contains("Hello"), "with outline text off, text stays text (selectable, needs the font)");
    }
    // Strokes: simplified to stroke attributes by default.
    let st = rect(&mut s, 0.0, 200.0, 40.0, 40.0, "#FF0000", None);
    set(&mut s, &[st], json!({"strokes": ["#000000"], "strokeWeight": 4, "strokeAlign": "center"}));
    let simple = text(&export(&mut s, json!({"ids": [st], "format": "svg"})));
    assert!(simple.contains("stroke-width=\"4\""), "simplify stroke is on by default: a stroke attribute where it can be");
    let exact = text(&export(&mut s, json!({"ids": [st], "format": "svg", "svgSimplifyStroke": false})));
    assert!(!exact.contains("stroke-width"), "with simplify stroke off, strokes are exact outlines");
    let inside = rect(&mut s, 100.0, 200.0, 40.0, 40.0, "#FF0000", None);
    set(&mut s, &[inside], json!({"strokes": ["#000000"], "strokeWeight": 4, "strokeAlign": "inside", "cornerRadius": 8}));
    let svg = text(&export(&mut s, json!({"ids": [inside], "format": "svg"})));
    assert!(svg.contains("stroke-width=\"4\""), "an inside stroke on a rectangle simplifies too (the rectangle inset by half the weight)");
}

#[test]
fn copy_as_png_svg_and_code() {
    let mut s = Session::new();
    let a = rect(&mut s, 0.0, 0.0, 40.0, 20.0, "#FF0000", None);
    let b = rect(&mut s, 60.0, 0.0, 40.0, 20.0, "#0000FF", None);
    let doc = s.doc().unwrap();
    let png = crate::cmd::file::copy_png(doc, &[a, b]).unwrap();
    assert_eq!((png.width(), png.height()), (200, 40), "docs silent: Copy as PNG copies the selection at 2x, all of it in one image");
    let svg = crate::cmd::file::export_bytes(doc, &[a, b], figcraft_doc::ExportFormat::Svg, 1.0).unwrap();
    assert!(text(&svg).starts_with("<svg width=\"100\""), "Copy as SVG is the selection's SVG export");
    let css = crate::codegen::code_for(doc, a, crate::codegen::CodeLang::Css);
    assert!(css.contains("background: #FF0000;"), "Copy as CSS is the layer's CSS from Inspect");
}

/// A red square with a fill-less pane over its right part, holding `effect` (#2213).
fn pane_scene(effect: EffectKind) -> (figcraft_doc::Document, NodeId, NodeId) {
    use figcraft_doc::{Document, NodeKind};
    let mut d = Document::new("blur-export");
    let page = d.first_page().unwrap();
    let under = d.create(page, NodeKind::Rectangle, "Under", 0.0, 0.0, 120.0, 120.0).unwrap();
    d.get_mut(under).unwrap().fills = vec![figcraft_color::Paint::solid(figcraft_color::Color::from_hex("E03030").unwrap())];
    let pane = d.create(page, NodeKind::Rectangle, "Glass", 60.0, 20.0, 120.0, 80.0).unwrap();
    d.get_mut(pane).unwrap().fills = vec![];
    d.get_mut(pane).unwrap().effects = vec![Effect { kind: effect, visible: true }];
    (d, under, pane)
}

/// The PNG export of `ids` as the Export command makes it, and what the canvas draws there.
fn export_vs_canvas(d: &figcraft_doc::Document, ids: &[NodeId]) -> (image::RgbaImage, image::RgbaImage) {
    let setting = figcraft_doc::ExportSetting::default();
    let page = d.first_page().unwrap();
    let area = crate::cmd::file::export_area(d, ids, &setting).unwrap();
    let canvas = figcraft_render::render_area(d, &d.get(page).unwrap().children.clone(), area, 1.0).unwrap();
    let canvas = image::RgbaImage::from_raw(canvas.width(), canvas.height(), figcraft_render::to_rgba8(&canvas)).unwrap();
    let (bytes, _) = crate::cmd::file::export_file(d, ids, &setting, 1.0).unwrap();
    (pixels(&bytes), canvas)
}

/// #2213: a layer with a background blur exported on its own shows the same pixels as the canvas
/// shows for that area: the blur reads what lies under it, so the export must draw the layers
/// beneath it as the backdrop (clipped to the layer) rather than blurring nothing.
#[test]
fn exporting_a_background_blur_layer_keeps_the_blurred_backdrop() {
    let (d, _, pane) = pane_scene(EffectKind::BackgroundBlur(figcraft_doc::Blur::uniform(12.0)));
    let (exported, canvas) = export_vs_canvas(&d, &[pane]);
    // The pane's left half sits over the red square, which ends at x = 120 (60 px into the pane).
    assert_ne!(canvas.get_pixel(60, 40).0, [0, 0, 0, 0], "the canvas draws the blurred backdrop");
    assert_eq!(exported.get_pixel(60, 40), canvas.get_pixel(60, 40), "export lost the backdrop the blur reads");
    assert_eq!(exported.dimensions(), (120, 80), "the pane's own bounds");
}

/// #2213, as reported and as measured in Figma (2026-11-10): the pane inside a frame, exported on
/// its own, keeps the frame's fill and the blurred layer beneath it, opaque.
#[test]
fn a_blurred_pane_inside_a_frame_keeps_the_frame_and_the_layer_beneath() {
    use figcraft_doc::{Document, NodeKind};
    let mut d = Document::new("blur-export-frame");
    let page = d.first_page().unwrap();
    let art = d.create(page, NodeKind::Frame, "Art", 0.0, 0.0, 300.0, 200.0).unwrap();
    d.get_mut(art).unwrap().fills = vec![figcraft_color::Paint::solid(figcraft_color::Color::from_hex("FFFFFF").unwrap())];
    let under = d.create(art, NodeKind::Rectangle, "Under", 0.0, 0.0, 120.0, 120.0).unwrap();
    d.get_mut(under).unwrap().fills = vec![figcraft_color::Paint::solid(figcraft_color::Color::from_hex("E03030").unwrap())];
    let pane = d.create(art, NodeKind::Rectangle, "Glass", 60.0, 20.0, 120.0, 80.0).unwrap();
    d.get_mut(pane).unwrap().fills = vec![];
    d.get_mut(pane).unwrap().effects = vec![Effect { kind: EffectKind::BackgroundBlur(figcraft_doc::Blur::uniform(12.0)), visible: true }];
    let (exported, canvas) = export_vs_canvas(&d, &[pane]);
    assert_eq!(exported.get_pixel(60, 40), canvas.get_pixel(60, 40), "the blurred square under the pane");
    assert_eq!(exported.get_pixel(100, 40).0[3], 255, "the frame's white behind the pane, opaque");
}

/// #2213: the same for Glass.
#[test]
fn exporting_a_glass_layer_keeps_the_backdrop_it_bends() {
    let (d, _, pane) = pane_scene(EffectKind::Glass(figcraft_doc::Glass::default()));
    let (exported, canvas) = export_vs_canvas(&d, &[pane]);
    assert_ne!(canvas.get_pixel(30, 40).0, [0, 0, 0, 0]);
    assert_eq!(exported.get_pixel(30, 40), canvas.get_pixel(30, 40), "export lost the backdrop the glass reads");
    assert_eq!(exported.get_pixel(60, 40), canvas.get_pixel(60, 40));
}

/// Measured in Figma 2026-11-10: inside the pane's bounds the export is opaque where the backdrop
/// is (the blurred red), and the layers over the pane stay out.
#[test]
fn a_blur_export_is_opaque_inside_the_pane_and_leaves_layers_above_out() {
    let (mut d, _, pane) = pane_scene(EffectKind::BackgroundBlur(figcraft_doc::Blur::uniform(12.0)));
    let page = d.first_page().unwrap();
    let above = d.create(page, figcraft_doc::NodeKind::Rectangle, "Above", 0.0, 0.0, 200.0, 200.0).unwrap();
    d.get_mut(above).unwrap().fills = vec![figcraft_color::Paint::solid(figcraft_color::Color::from_hex("0000FF").unwrap())];
    let (exported, _) = export_vs_canvas(&d, &[pane]);
    let left = exported.get_pixel(10, 40).0;
    assert_eq!(left[3], 255, "red under the pane: opaque");
    assert!(left[0] > 150 && left[2] < 60, "red, not the blue layer above: {left:?}");
    // The far right of the pane has no square under it: nothing to read, nothing drawn.
    assert_eq!(exported.get_pixel(110, 40).0[3], 0);
}

/// Guard: a layer without backdrop effects over another still exports alone ("contents only").
#[test]
fn a_layer_without_backdrop_effects_still_leaves_the_layers_below_out() {
    let (mut d, _, pane) = pane_scene(EffectKind::BackgroundBlur(figcraft_doc::Blur::uniform(0.0)));
    d.get_mut(pane).unwrap().effects.clear();
    let (exported, _) = export_vs_canvas(&d, &[pane]);
    assert!(exported.pixels().all(|p| p.0 == [0, 0, 0, 0]), "a fill-less pane alone exports clear");
}

#[test]
fn node_set_takes_back_the_export_settings_node_get_returns() {
    use figcraft_doc::{ExportColorProfile, ExportFormat, ExportSetting, PrintSettings, VdCompat};

    // Every multi-word field (and `quality`) away from its default.
    let expected = ExportSetting {
        format: ExportFormat::Jpg,
        suffix: "@3x".into(),
        print: PrintSettings { bleed: 9.0, crop_marks: true, bleed_marks: true, cmyk: true, output_intent: true },
        contents_only: false,
        include_bounding_box: true,
        svg_outline_text: false,
        svg_id_attribute: true,
        svg_simplify_stroke: false,
        vd_compat: VdCompat::Exact,
        color_profile: ExportColorProfile::DisplayP3,
        quality: 55,
        ..Default::default()
    };
    let default = ExportSetting::default();
    for (field, differs) in [
        ("print", expected.print != default.print),
        ("contents_only", expected.contents_only != default.contents_only),
        ("include_bounding_box", expected.include_bounding_box != default.include_bounding_box),
        ("svg_outline_text", expected.svg_outline_text != default.svg_outline_text),
        ("svg_id_attribute", expected.svg_id_attribute != default.svg_id_attribute),
        ("svg_simplify_stroke", expected.svg_simplify_stroke != default.svg_simplify_stroke),
        ("vd_compat", expected.vd_compat != default.vd_compat),
        ("color_profile", expected.color_profile != default.color_profile),
        ("quality", expected.quality != default.quality),
    ] {
        assert!(differs, "{field} must be non-default in the expected setting");
    }

    let mut s = Session::new();
    let a = rect(&mut s, 0.0, 0.0, 40.0, 20.0, "#FF0000", None);
    let stored = |s: &Session| s.doc().unwrap().node(a).unwrap().exports.clone();
    ex(
        &mut s,
        "export.add",
        json!({"ids": [a], "setting": {
            "format": "jpg", "suffix": "@3x", "bleed": 9, "cropMarks": true, "bleedMarks": true, "cmyk": true, "outputIntent": true,
            "contentsOnly": false, "includeBoundingBox": true, "svgOutlineText": false, "svgIdAttribute": true,
            "svgSimplifyStroke": false, "vdCompat": "exact", "colorProfile": "displayP3", "quality": 55,
        }}),
    );
    assert_eq!(stored(&s), vec![expected.clone()], "export.add stores every field");

    // What node.get returns goes back through node.set unchanged.
    let got = ex(&mut s, "node.get", json!({"id": a}))["exports"].clone();
    set(&mut s, &[a], json!({"exports": []}));
    assert!(stored(&s).is_empty());
    set(&mut s, &[a], json!({"exports": got}));
    assert_eq!(stored(&s), vec![expected.clone()], "node.set stores what node.get returned, unchanged");

    // The snake_case spelling is taken too.
    set(&mut s, &[a], json!({"exports": []}));
    set(
        &mut s,
        &[a],
        json!({"exports": [{
            "format": "jpg", "suffix": "@3x",
            "print": {"bleed": 9, "crop_marks": true, "bleed_marks": true, "cmyk": true, "output_intent": true},
            "contents_only": false, "include_bounding_box": true, "svg_outline_text": false, "svg_id_attribute": true,
            "svg_simplify_stroke": false, "vd_compat": "exact", "color_profile": "displayP3", "quality": 55,
        }]}),
    );
    assert_eq!(stored(&s), vec![expected], "node.set takes the snake_case keys");
}

#[test]
fn export_rejects_an_invalid_layer_id_instead_of_exporting_the_page() {
    let mut s = Session::new();
    let r = rect(&mut s, 0.0, 0.0, 10.0, 10.0, "#ff0000", None);
    ex(&mut s, "export.add", json!({"ids": [r]}));
    for cmd in ["file.export", "file.exportLayers"] {
        for p in [json!({"ids": ["abc"], "format": "svg"}), json!({"id": "abc", "format": "svg"}), json!({"ids": [], "id": "abc", "format": "svg"})] {
            let res = s.execute(cmd, &p);
            assert!(res.is_err(), "{cmd} {p} exported for an invalid id: {res:?}");
        }
    }
    assert!(s.execute("file.export", &json!({"format": "svg"})).is_ok());
}

#[test]
fn a_raster_export_past_the_side_limit_names_the_limit_and_the_size() {
    let mut s = Session::new();
    let f = frame(&mut s, 0.0, 0.0, 200.0, 16_384.0, false);
    set(&mut s, &[f], json!({"fills": ["#336699"]}));
    for format in ["png", "jpg", "webp"] {
        assert!(s.execute("file.export", &json!({"ids": [f], "format": format})).is_ok(), "{format} at the limit");
    }
    set(&mut s, &[f], json!({"height": 16_385.0}));
    for format in ["png", "jpg", "webp"] {
        let e = s.execute("file.export", &json!({"ids": [f], "format": format})).unwrap_err().to_string();
        assert!(e.contains("16384") && e.contains("200 x 16385"), "{format}: {e}");
    }
    for format in ["pdf", "svg"] {
        assert!(s.execute("file.export", &json!({"ids": [f], "format": format})).is_ok(), "{format} has no side limit");
    }
}

/// A frame fill with "show in exports" off stays on the canvas, but every exporter leaves it out:
/// the export is transparent where it was, while the frame's contents still export. The flag is
/// set through `node.set` and `fill.set` and survives a save and reopen.
#[test]
fn a_fill_hidden_from_exports_shows_on_the_canvas_only() {
    let mut s = Session::new();
    let f = frame(&mut s, 0.0, 0.0, 40.0, 40.0, true);
    set(&mut s, &[f], json!({"fills": [{"type": "solid", "color": "#FF0000", "showInExport": false}]}));
    rect(&mut s, 10.0, 10.0, 20.0, 20.0, "#0000FF", Some(f));
    let (exported, canvas) = export_vs_canvas(s.doc().unwrap(), &[f]);
    assert_eq!(canvas.get_pixel(2, 2).0, [255, 0, 0, 255], "the canvas draws the fill");
    assert_eq!(exported.get_pixel(2, 2).0[3], 0, "the export is transparent where the fill was");
    assert_eq!(exported.get_pixel(20, 20).0, canvas.get_pixel(20, 20).0, "the frame's contents still export");
    // JPG has no alpha: where the fill was is its plain white background (JPG is lossy: near).
    let jpg = pixels(&export(&mut s, json!({"ids": [f], "format": "jpg"})));
    assert!(jpg.get_pixel(2, 2).0[..3].iter().all(|c| *c > 230), "the JPG is white where the fill was");
    let [r, _, b, _] = jpg.get_pixel(20, 20).0;
    assert!(b > 200 && r < 60, "the JPG keeps the frame's contents");
    let vectors = |s: &mut Session| ["svg", "pdf"].map(|format| export(s, json!({"ids": [f], "format": format})));
    let hidden = vectors(&mut s);
    assert!(!text(&hidden[0]).to_ascii_lowercase().contains("ff0000"), "the SVG leaves the fill out");
    let bytes = figcraft_format::save_bytes(s.doc().unwrap(), None).unwrap();
    let (back, _) = figcraft_format::load_bytes(&bytes).unwrap();
    assert!(!back.node(f).unwrap().fills[0].show_in_export, "the flag survives a save and reopen");
    ex(&mut s, "fill.set", json!({"ids": [f], "index": 0, "showInExport": true, "visible": false}));
    assert_eq!(vectors(&mut s)[1], hidden[1], "the PDF is the one of a frame with its fill hidden");
    ex(&mut s, "fill.set", json!({"ids": [f], "index": 0, "visible": true}));
    let (exported, _) = export_vs_canvas(s.doc().unwrap(), &[f]);
    assert_eq!(exported.get_pixel(2, 2).0, [255, 0, 0, 255], "turned back on, the fill exports");
    let shown = vectors(&mut s);
    assert!(text(&shown[0]).to_ascii_lowercase().contains("ff0000"), "turned back on, the SVG has the fill");
    assert_ne!(shown[1], hidden[1], "turned back on, the PDF has the fill");
}

/// How many pixels of `img` are opaque red.
fn red_pixels(img: &image::RgbaImage) -> usize {
    img.pixels().filter(|p| p.0[0] > 200 && p.0[1] < 60 && p.0[2] < 60 && p.0[3] > 200).count()
}

/// A vector region's own fill hidden from exports draws on the canvas and stays out of the
/// export, like a layer's own fill (a text's character fills: `figcraft_doc`'s colour tests).
#[test]
fn a_region_fill_hidden_from_exports_stays_out() {
    let mut s = Session::new();
    let f = frame(&mut s, 0.0, 0.0, 100.0, 100.0, true);
    let v = id(&ex(&mut s, "vector.create", json!({"points": [[0, 0], [40, 0], [40, 40], [0, 40]], "closed": true, "parent": f})));
    ex(&mut s, "fill.set", json!({"ids": [v], "regions": [0], "paint": {"type": "solid", "color": "#FF0000", "showInExport": false}}));
    let own = match &s.doc().unwrap().node(v).unwrap().kind {
        figcraft_doc::NodeKind::Vector { network } => network.regions.iter().filter_map(|r| r.fills.as_ref()).flatten().count(),
        _ => 0,
    };
    assert_eq!(own, 1, "the region has a fill of its own");
    let (exported, canvas) = export_vs_canvas(s.doc().unwrap(), &[f]);
    assert!(red_pixels(&canvas) > 0, "the canvas draws the region's fill");
    assert_eq!(red_pixels(&exported), 0, "the export leaves it out");
    let svg = text(&export(&mut s, json!({"ids": [f], "format": "svg"}))).to_ascii_lowercase();
    assert!(!svg.contains("ff0000"), "the SVG leaves it out");
}

/// A width asked for is the width that comes out, when hiding a fill from exports shrinks what
/// the export covers.
#[test]
fn a_fixed_width_export_measures_without_the_hidden_fills() {
    let mut s = Session::new();
    let small = rect(&mut s, 0.0, 0.0, 20.0, 20.0, "#0000FF", None);
    let big = rect(&mut s, 0.0, 0.0, 100.0, 100.0, "#FF0000", None);
    ex(&mut s, "fill.set", json!({"ids": [big], "index": 0, "showInExport": false}));
    let g = id(&ex(&mut s, "object.group", json!({"ids": [small, big]})));
    let d = s.doc().unwrap();
    let setting = figcraft_doc::ExportSetting::default();
    let area = |d: &figcraft_doc::Document| crate::cmd::file::export_area(d, &[g], &setting).map(|b| b.width().round());
    assert_eq!((area(d), area(&d.for_export())), (Some(100.0), Some(20.0)), "the hidden fill is what made the group wider");
    assert_eq!(png_size(&export(&mut s, json!({"ids": [g], "size": "40w"}))), (40, 40));
}

/// An offline prototype shows its screens as the canvas does: a frame fill hidden from exports
/// stays in its screen.
#[test]
fn an_offline_prototype_keeps_fills_hidden_from_exports() {
    let mut s = Session::new();
    let f = frame(&mut s, 0.0, 0.0, 40.0, 40.0, true);
    set(&mut s, &[f], json!({"fills": [{"type": "solid", "color": "#FF0000", "showInExport": false}]}));
    let html = ex(&mut s, "file.exportPrototypeHtml", json!({}));
    let html = text(&base64::engine::general_purpose::STANDARD.decode(html["data"].as_str().unwrap()).unwrap());
    let png = html.split("data:image/png;base64,").nth(1).and_then(|r| r.split('"').next()).unwrap();
    let screen = pixels(&base64::engine::general_purpose::STANDARD.decode(png).unwrap());
    assert_eq!(screen.get_pixel(2, 2).0, [255, 0, 0, 255], "the screen shows the frame's fill");
}

/// Text in two runs, the second hidden from exports and sent as whole paints the way the Fill
/// section's range row sends them: the run keeps the flag, and the export leaves that run out
/// while the other still exports. The pixels are compared where a font lays the text out (CI has
/// no fonts, so nothing draws there).
#[test]
fn a_text_run_hidden_from_exports_stays_out_and_the_other_run_exports() {
    let mut s = Session::new();
    let f = frame(&mut s, 0.0, 0.0, 400.0, 100.0, true);
    let t = id(&ex(&mut s, "text.create", json!({"text": "HHHHHH", "x": 10, "y": 10, "parent": f})));
    ex(&mut s, "text.style", json!({"id": t, "start": 0, "end": 6, "fontSize": 48, "textFills": ["#0000FF"]}));
    let mut red = figcraft_color::Paint::solid(figcraft_color::Color::from_hex("FF0000").unwrap());
    red.show_in_export = false;
    ex(&mut s, "text.style", json!({"id": t, "start": 3, "end": 6, "textFills": [red]}));
    let tx = s.doc().unwrap().node(t).unwrap().kind.text().unwrap().clone();
    let flag = |i: usize| tx.style_at(i).fills.clone().unwrap()[0].show_in_export;
    assert!(flag(0) && !flag(4), "only the second run is hidden from exports");
    if figcraft_text::layout_node(s.doc().unwrap().node(t).unwrap()).is_none_or(|(l, _)| l.glyphs.is_empty()) {
        return;
    }
    let blue = |img: &image::RgbaImage| img.pixels().filter(|p| p.0[2] > 200 && p.0[0] < 60 && p.0[1] < 60 && p.0[3] > 200).count();
    let (exported, canvas) = export_vs_canvas(s.doc().unwrap(), &[f]);
    assert!(red_pixels(&canvas) > 0 && blue(&canvas) > 0, "the canvas draws both runs");
    assert_eq!(red_pixels(&exported), 0, "the export leaves the hidden run out");
    assert_eq!(blue(&exported), blue(&canvas), "the other run exports as it draws");
}

/// Inspecting a layer reports a solid fill hidden from exports, and writing what it reports back
/// keeps the fill out of exports; an ordinary fill reports no such key.
#[test]
fn inspect_reports_a_fill_hidden_from_exports_and_it_writes_back() {
    let mut s = Session::new();
    let a = rect(&mut s, 0.0, 0.0, 20.0, 20.0, "#FF0000", None);
    let b = rect(&mut s, 40.0, 0.0, 20.0, 20.0, "#0000FF", None);
    assert!(crate::inspect::node_json(s.doc().unwrap(), b, 0)["fills"][0].get("showInExport").is_none(), "an ordinary fill");
    ex(&mut s, "fill.set", json!({"ids": [a], "index": 0, "showInExport": false}));
    let reported = crate::inspect::node_json(s.doc().unwrap(), a, 0)["fills"].clone();
    assert_eq!(reported[0]["showInExport"], false, "{reported}");
    set(&mut s, &[b], json!({"fills": reported}));
    assert!(!s.doc().unwrap().node(b).unwrap().fills[0].show_in_export, "written back, it stays out of exports");
}

/// A page's own export settings (set with nothing selected) export the whole page: `file.export`
/// and `file.exportLayers` draw a page as all of its top-level layers, and with nothing named or
/// selected `file.exportLayers` writes the page's settings too (File > Export), each over every
/// layer, with an Android Vector Drawable's warnings.
#[test]
fn a_pages_own_export_settings_export_all_of_its_layers() {
    let mut s = Session::new();
    let page = s.page().unwrap();
    rect(&mut s, 0.0, 0.0, 10.0, 10.0, "#FF0000", None);
    // A faded frame of overlapping shapes 100 px away: a drawable warns about its opacity.
    let f = frame(&mut s, 100.0, 0.0, 20.0, 10.0, false);
    for _ in 0..2 {
        rect(&mut s, 0.0, 0.0, 10.0, 10.0, "#0000FF", Some(f));
    }
    set(&mut s, &[f], json!({"opacity": 0.5}));
    ex(&mut s, "export.add", json!({"ids": [page], "setting": {"size": "2x", "format": "png"}}));
    ex(&mut s, "export.add", json!({"ids": [page], "setting": {"size": "1x", "suffix": "-android", "format": "xml"}}));
    s.set_selection(Vec::new());
    let r = ex(&mut s, "file.exportLayers", json!({}));
    let files = r["files"].as_array().unwrap();
    let names: Vec<&str> = files.iter().filter_map(|f| f["name"].as_str()).collect();
    assert_eq!(names, ["Page 1@2x.png", "Page 1-android.xml"]);
    let png = base64::engine::general_purpose::STANDARD.decode(files[0]["data"].as_str().unwrap()).unwrap();
    assert!(png_size(&png).0 >= 2 * 120, "the 2x PNG spans every layer on the page");
    assert!(files[1]["warnings"].as_array().is_some_and(|w| !w.is_empty()), "the drawable says what it changed: {r}");
    // A one-off export of the page draws the same area.
    let png = export(&mut s, json!({"ids": [page], "scale": 2}));
    assert!(png_size(&png).0 >= 2 * 120);
}

/// An app layout exports layer assets: with nothing named or selected, a page's own SVG setting
/// leaves an iOS layout export as it was, while the flat export writes the page's SVG too.
#[test]
fn a_pages_own_settings_stay_out_of_app_layout_exports() {
    let mut s = Session::new();
    let page = s.page().unwrap();
    let icon = rect(&mut s, 0.0, 0.0, 10.0, 10.0, "#FF0000", None);
    name(&mut s, icon, "Icon");
    ex(&mut s, "export.add", json!({"ids": [icon]}));
    s.set_selection(Vec::new());
    let names = |s: &mut Session, p: Value| -> Vec<String> {
        ex(s, "file.exportLayers", p)["files"].as_array().unwrap().iter().filter_map(|f| f["name"].as_str().map(str::to_string)).collect()
    };
    let ios = names(&mut s, json!({"layout": "ios"}));
    ex(&mut s, "export.add", json!({"ids": [page], "setting": {"size": "1x", "format": "svg"}}));
    assert_eq!(names(&mut s, json!({"layout": "ios"})), ios, "the page makes no image set");
    assert!(names(&mut s, json!({})).iter().any(|n| n == "Page 1.svg"), "the flat export writes the page's SVG");
}

/// One file too large to draw doesn't stop the rest: a page 9,010 units wide has no 2x PNG (past
/// the 16,384-pixel side), but its SVG and a layer's own PNG still export, and the result names
/// the PNG in `failed` with its reason. When every file fails, it is an error.
#[test]
fn a_file_too_large_to_draw_leaves_the_others_to_export() {
    let mut s = Session::new();
    let page = s.page().unwrap();
    let icon = rect(&mut s, 0.0, 0.0, 10.0, 10.0, "#FF0000", None);
    name(&mut s, icon, "Icon");
    rect(&mut s, 9000.0, 0.0, 10.0, 10.0, "#0000FF", None);
    ex(&mut s, "export.add", json!({"ids": [icon], "setting": {"size": "1x", "format": "png"}}));
    ex(&mut s, "export.add", json!({"ids": [page], "setting": {"size": "2x", "format": "png"}}));
    ex(&mut s, "export.add", json!({"ids": [page], "setting": {"size": "1x", "format": "svg"}}));
    s.set_selection(Vec::new());
    let r = ex(&mut s, "file.exportLayers", json!({}));
    let names: Vec<&str> = r["files"].as_array().unwrap().iter().filter_map(|f| f["name"].as_str()).collect();
    assert_eq!(names, ["Page 1.svg", "Icon.png"]);
    let failed = r["failed"].as_array().expect("the oversized PNG is listed");
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0]["name"], "Page 1@2x.png");
    assert!(failed[0]["error"].as_str().is_some_and(|e| !e.is_empty()));
    ex(&mut s, "export.remove", json!({"ids": [page], "index": 1}));
    assert!(s.execute("file.exportLayers", &json!({"ids": [page]})).is_err(), "only the failing file: an error");
}

#[test]
fn a_layer_batch_reports_a_draw_error_even_with_a_valid_output() {
    let mut s = Session::new();
    let wide = rect(&mut s, 0.0, 0.0, 9000.0, 10.0, "#FF0000", None);
    let icon = rect(&mut s, 0.0, 0.0, 10.0, 10.0, "#0000FF", None);
    ex(&mut s, "export.add", json!({"ids": [wide, icon], "setting": {"size": "2x", "format": "png"}}));
    for assets in [false, true] {
        assert!(s.execute("file.exportLayers", &json!({"ids": [wide, icon], "assets": assets})).is_err());
    }
}

/// An app layout's files belong together: when one density can't be drawn (a 6,000-unit layer's
/// iOS 3x passes the 16,384-pixel side), the export is an error and writes no Contents.json naming
/// the missing image.
#[test]
fn an_app_layout_density_too_large_to_draw_fails_the_export() {
    let mut s = Session::new();
    let wide = rect(&mut s, 0.0, 0.0, 6000.0, 10.0, "#FF0000", None);
    name(&mut s, wide, "Banner");
    let dir = std::env::temp_dir().join(format!("figcraft-layout-too-large-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let r = s.execute("file.exportLayers", &json!({"ids": [wide], "layout": "ios", "dir": dir.to_string_lossy()}));
    assert!(r.is_err(), "{r:?}");
    assert!(!dir.join("banner.imageset").join("Contents.json").exists(), "no image set names a missing image");
    let _ = std::fs::remove_dir_all(&dir);
}
