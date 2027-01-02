//! `.sketch` files through the file commands. The importer's own tests (fixtures built in code)
//! are in `figcraft_format::sketch`.

use std::io::Write;

use base64::Engine;
use serde_json::{Value, json};

use figcraft_doc::NodeKind;

use crate::Session;

/// A minimal `.sketch` zip with one page per `(id, name)`, saved by `app_version`.
fn sketch(app_version: &str, pages: &[(&str, &str)]) -> Vec<u8> {
    sketch_with(app_version, pages, &[])
}

/// [`sketch`] with `layers` on the first page.
fn sketch_with(app_version: &str, pages: &[(&str, &str)], layers: &[Value]) -> Vec<u8> {
    sketch_with_doc(app_version, pages, layers, json!({}))
}

/// [`sketch_with`] with the fields of `extra` added to `document.json` (shared styles…).
fn sketch_with_doc(app_version: &str, pages: &[(&str, &str)], layers: &[Value], extra: Value) -> Vec<u8> {
    let refs: Vec<Value> = pages.iter().map(|(id, _)| json!({"_class": "MSJSONFileReference", "_ref": format!("pages/{id}")})).collect();
    let mut document = json!({"_class": "document", "pages": refs});
    for (k, v) in extra.as_object().into_iter().flatten() {
        document[k] = v.clone();
    }
    let mut out = Vec::new();
    {
        let mut z = zip::ZipWriter::new(std::io::Cursor::new(&mut out));
        let o = zip::write::SimpleFileOptions::default();
        z.start_file("document.json", o).unwrap();
        z.write_all(document.to_string().as_bytes()).unwrap();
        z.start_file("meta.json", o).unwrap();
        // The format version that Sketch writes (103 for 50; 110 and up from 52).
        let version = if app_version.split('.').next().and_then(|v| v.parse::<u32>().ok()).is_some_and(|v| v >= 52) { 125 } else { 103 };
        z.write_all(json!({"app": "com.bohemiancoding.sketch3", "appVersion": app_version, "version": version}).to_string().as_bytes()).unwrap();
        for (i, (id, name)) in pages.iter().enumerate() {
            let ls = if i == 0 { layers.to_vec() } else { Vec::new() };
            z.start_file(format!("pages/{id}.json"), o).unwrap();
            z.write_all(json!({"_class": "page", "do_objectID": id, "name": name, "layers": ls}).to_string().as_bytes()).unwrap();
        }
        z.finish().unwrap();
    }
    out
}

fn temp(name: &str, bytes: &[u8]) -> (std::path::PathBuf, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("figcraft-sketch-test-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    (dir, path)
}

fn page_names(s: &Session) -> Vec<String> {
    let doc = s.doc().unwrap();
    doc.pages.iter().map(|p| doc.node(*p).unwrap().name.clone()).collect()
}

/// The colours of the pages from the `from`th on are those of a new file in the same theme (#4265).
fn assert_themed(s: &Session, from: usize) {
    let doc = s.doc().unwrap();
    for p in &doc.pages[from..] {
        let NodeKind::Page { background, .. } = doc.node(*p).unwrap().kind else { panic!("{p} is not a page") };
        assert_eq!(background, s.new_page_background(), "{p}");
    }
}

#[test]
fn opened_sketch_files_have_their_pages_and_no_path() {
    let (dir, path) = temp("design.sketch", &sketch("50.2", &[("A", "Screens"), ("B", "Symbols")]));
    let mut s = Session::new();
    s.set_ui_dark(true);
    let r = s.execute("file.open", &json!({"path": path.to_string_lossy()})).unwrap();
    assert!(r.get("summary").is_some());
    assert_eq!(page_names(&s), ["Screens", "Symbols"]);
    assert_themed(&s, 0);
    // Never saved over: the document has no path, so Save asks for one.
    assert!(s.docs[s.active].path.is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn sketch_import_appends_pages() {
    let (dir, path) = temp("more.sketch", &sketch("83.2", &[("A", "Imported")]));
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s.set_ui_dark(true);
    let before = page_names(&s).len();
    s.execute("file.import", &json!({"path": path.to_string_lossy()})).unwrap();
    let names = page_names(&s);
    assert_eq!(names.len(), before + 1);
    assert_eq!(names.last().unwrap(), "Imported");
    assert_themed(&s, before);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn sketch_data_opens_with_a_summary() {
    let data = base64::engine::general_purpose::STANDARD.encode(sketch("50.2", &[("A", "Page")]));
    let mut s = Session::new();
    s.set_ui_dark(true);
    let r = s.execute("file.open", &json!({"data": data, "name": "x.sketch"})).unwrap();
    assert!(r.get("summary").is_some());
    assert_eq!(page_names(&s), ["Page"]);
    assert_themed(&s, 0);
}

/// The three ways a file comes in, each in a dark session: by path, as data and appended to a new
/// file. With where the file's own pages start.
fn ways_in(name: &str, bytes: &[u8]) -> Vec<(Session, usize)> {
    let (dir, path) = temp(name, bytes);
    let data = base64::engine::general_purpose::STANDARD.encode(bytes);
    let path = path.to_string_lossy();
    let ways = [("file.open", json!({"path": path})), ("file.open", json!({"data": data, "name": name})), ("file.import", json!({"path": path}))];
    let opened = ways.into_iter().map(|(cmd, p)| {
        let mut s = Session::empty();
        s.set_ui_dark(true);
        s.execute("file.new", &json!({})).unwrap();
        let before = if cmd == "file.import" { page_names(&s).len() } else { 0 };
        s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {name}: {e}"));
        (s, before)
    });
    let opened = opened.collect();
    let _ = std::fs::remove_dir_all(&dir);
    opened
}

/// The format read decides whether the pages take the theme's colour, not the file's name.
#[test]
fn page_colours_follow_the_format_read_not_the_name() {
    let mut src = Session::new();
    src.execute("page.setBackground", &json!({"color": "#336699"})).unwrap();
    let fig = src.execute("file.export", &json!({"format": "fig"})).unwrap();
    let fig = base64::engine::general_purpose::STANDARD.decode(fig["data"].as_str().unwrap()).unwrap();
    for (s, from) in ways_in("really-a-fig.sketch", &fig) {
        let doc = s.doc().unwrap();
        let NodeKind::Page { background, .. } = doc.node(doc.pages[from]).unwrap().kind else { panic!("not a page") };
        assert_eq!(background.to_css_hex().to_uppercase(), "#336699", "a page colour the file has is kept");
    }
    for (s, from) in ways_in("really-a-sketch.fig", &sketch("83.2", &[("A", "One"), ("B", "Two")])) {
        assert_themed(&s, from);
    }
}

/// The app opens the files it is started with before its first frame tells the engine the theme.
#[test]
fn a_file_opened_before_the_theme_is_known_takes_it() {
    let layer = shape("rectangle", "Box", [0.0, 0.0, 10.0, 10.0], json!({"points": []}));
    let bytes = sketch_with("83.2", &[("A", "One"), ("B", "Two")], &[layer]);
    let (dir, path) = temp("startup.sketch", &bytes);
    let data = base64::engine::general_purpose::STANDARD.encode(&bytes);
    for p in [json!({"path": path.to_string_lossy()}), json!({"data": data, "name": "startup.sketch"})] {
        let mut s = Session::new();
        s.execute("file.open", &p).unwrap();
        s.set_ui_dark(true);
        assert_themed(&s, 0);
        assert!(!s.docs[s.active].is_dirty(), "still a file without changes");
    }
    let _ = std::fs::remove_dir_all(&dir);
    // A file with page colours of its own keeps them, though one is a new file's light colour.
    let mut src = Session::new();
    src.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap();
    let light = src.new_page_background();
    let fig = src.execute("file.export", &json!({"format": "fig"})).unwrap();
    let mut s = Session::new();
    s.execute("file.open", &json!({"data": fig["data"], "name": "light.fig"})).unwrap();
    s.set_ui_dark(true);
    let doc = s.doc().unwrap();
    let NodeKind::Page { background, .. } = doc.node(doc.pages[0]).unwrap().kind else { panic!("not a page") };
    assert_eq!(background, light);
}

#[test]
fn old_and_damaged_sketch_files_fail_cleanly() {
    let mut s = Session::new();
    let (dir, path) = temp("old.sketch", &sketch("47.1", &[("A", "P")]));
    let e = s.execute("file.open", &json!({"path": path.to_string_lossy()})).unwrap_err().to_string();
    assert!(e.contains("older than 48"), "{e}");
    let mut broken = sketch("50.2", &[("A", "P")]);
    broken.truncate(broken.len() / 2);
    std::fs::write(&path, &broken).unwrap();
    assert!(s.execute("file.open", &json!({"path": path.to_string_lossy()})).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

fn shape(class: &str, name: &str, frame: [f64; 4], extra: Value) -> Value {
    let mut l = json!({"_class": class, "do_objectID": name, "name": name, "isVisible": true, "resizingConstraint": 63,
        "frame": {"x": frame[0], "y": frame[1], "width": frame[2], "height": frame[3]}, "style": {"fills": []}});
    for (k, v) in extra.as_object().unwrap() {
        l[k] = v.clone();
    }
    l
}

fn fill(grey: f64) -> Value {
    json!({"style": {"fills": [{"isEnabled": true, "fillType": 0, "color": {"red": grey, "green": grey, "blue": grey, "alpha": 1}}]}})
}

/// A third of a turn carries red to green before the editable image filters run.
/// The same turn on a linear PNG must not darken a neutral sample (#4267).
#[test]
fn bitmap_hue_renders_with_the_other_adjustments_and_the_png_colour_space() {
    let bitmap = |name, hue, mixed| {
        let mut controls = json!({"_class": "colorControls", "isEnabled": true, "hue": hue});
        if mixed {
            controls["saturation"] = json!(0.5);
            controls["contrast"] = json!(0.8);
            controls["brightness"] = json!(0.1);
        }
        shape(
            "bitmap",
            name,
            [0.0, 0.0, 16.0, 16.0],
            json!({
                "image": {"_class": "MSJSONFileReference", "_ref": format!("images/{name}")},
                "style": {"colorControls": controls}
            }),
        )
    };
    let turn = std::f64::consts::TAU / 3.0;
    let layers = [bitmap("Shifted", turn, true), bitmap("Green", 0.0, true), bitmap("Linear", turn, false), bitmap("LinearGreen", 0.0, false)];
    let archive = sketch_with("50.2", &[("A", "Page")], &layers);
    let mut zip = zip::ZipWriter::new_append(std::io::Cursor::new(archive)).unwrap();
    for (name, rgb) in [("Shifted", [255, 0, 0]), ("Green", [0, 255, 0]), ("Linear", [128, 64, 32]), ("LinearGreen", [32, 128, 64])] {
        let source = image::RgbImage::from_fn(16, 16, |x, _| image::Rgb(if x < 8 { rgb } else { [128; 3] }));
        let mut png = Vec::new();
        source.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        if name.starts_with("Linear") {
            // Linear light with non-sRGB primaries. Both declarations affect the displayed RGB.
            let primaries: Vec<u8> = [31270u32, 32900, 64000, 33000, 21000, 71000, 15000, 6000].into_iter().flat_map(u32::to_be_bytes).collect();
            png = figcraft_render::png_insert_chunk(png, b"cHRM", &primaries);
            png = figcraft_render::png_insert_chunk(png, b"gAMA", &100_000u32.to_be_bytes());
        }
        zip.start_file(format!("images/{name}"), zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(&png).unwrap();
    }
    let data = base64::engine::general_purpose::STANDARD.encode(zip.finish().unwrap().into_inner());
    let mut s = Session::new();
    s.execute("file.open", &json!({"data": data, "name": "hue.sketch"})).unwrap();
    let doc = s.doc().unwrap();
    let render = |name: &str| {
        let id = doc.nodes().find(|n| n.name == name).unwrap().id;
        figcraft_render::render_node(doc, id, 1.0).unwrap()
    };
    let mixed = render("Shifted").pixel(4, 8).unwrap();
    assert_eq!(mixed, render("Green").pixel(4, 8).unwrap());
    assert!(mixed.green() > mixed.red() && mixed.red() > 0, "{mixed:?}");
    let linear = render("Linear");
    assert_eq!(linear.pixel(4, 8), render("LinearGreen").pixel(4, 8));
    let grey = linear.pixel(12, 8).unwrap();
    // Linear 128/255 encodes as about 188 in sRGB.
    assert!([grey.red(), grey.green(), grey.blue()].iter().all(|v| v.abs_diff(188) <= 2), "{grey:?}");
}

/// Sketch draws a mask's own fill under what it clips; the clipped layers show inside it.
#[test]
fn sketch_masks_show_their_content() {
    let oval = shape("oval", "Ring", [0.0, 0.0, 60.0, 60.0], json!({"booleanOperation": -1, "points": []}));
    let mut mask = shape("shapeGroup", "Circle", [0.0, 0.0, 60.0, 60.0], fill(0.8));
    mask["hasClippingMask"] = json!(true);
    mask["layers"] = json!([oval]);
    let pts = ["{0, 0}", "{1, 0}", "{1, 1}", "{0, 1}"].map(|p| json!({"point": p, "curveFrom": p, "curveTo": p, "curveMode": 1}));
    let body = shape("shapePath", "Square", [0.0, 0.0, 20.0, 20.0], json!({"points": pts, "isClosed": true, "booleanOperation": -1}));
    let mut content = shape("shapeGroup", "Body", [20.0, 20.0, 20.0, 20.0], fill(0.2));
    content["layers"] = json!([body]);
    let icon = shape("group", "Icon", [0.0, 0.0, 60.0, 60.0], json!({"layers": [mask, content]}));
    let data = base64::engine::general_purpose::STANDARD.encode(sketch_with("50.2", &[("A", "Page")], &[icon]));
    let mut s = Session::new();
    s.execute("file.open", &json!({"data": data, "name": "x.sketch"})).unwrap();
    let doc = s.doc().unwrap();
    let icon = doc.nodes().find(|n| n.name == "Icon").unwrap().id;
    let pix = figcraft_render::render_node(doc, icon, 1.0).unwrap();
    let px = |x: u32, y: u32| pix.pixel(x, y).unwrap();
    // The square in the middle, dark grey.
    let c = px(30, 30);
    assert!(c.alpha() > 200 && c.red() < 100, "content: {c:?}");
    // The mask's own fill around it, light grey; outside the circle nothing.
    let m = px(30, 8);
    assert!(m.alpha() > 200 && m.red() > 150, "mask fill: {m:?}");
    assert!(px(2, 2).alpha() < 50);
}

/// A layer with two borders of different widths and positions draws both, as Sketch does: a thin
/// one inside its edge and a thick one outside it.
#[test]
fn sketch_borders_of_different_widths_all_draw() {
    let border = |pos: i64, t: f64, rgb: [f64; 3]| {
        json!({"isEnabled": true, "fillType": 0, "position": pos, "thickness": t,
            "color": {"red": rgb[0], "green": rgb[1], "blue": rgb[2], "alpha": 1}})
    };
    let card = shape(
        "rectangle",
        "Card",
        [20.0, 20.0, 40.0, 40.0],
        json!({"style": {"fills": [], "borders": [border(1, 2.0, [1.0, 0.0, 0.0]), border(2, 8.0, [0.0, 0.0, 1.0])]}}),
    );
    let board = shape("artboard", "Board", [0.0, 0.0, 80.0, 80.0], json!({"layers": [card]}));
    let data = base64::engine::general_purpose::STANDARD.encode(sketch_with("50.2", &[("A", "Page")], &[board]));
    let mut s = Session::new();
    s.execute("file.open", &json!({"data": data, "name": "x.sketch"})).unwrap();
    let doc = s.doc().unwrap();
    let board = doc.nodes().find(|n| n.name == "Board").unwrap().id;
    let pix = figcraft_render::render_node(doc, board, 1.0).unwrap();
    let px = |x: u32, y: u32| pix.pixel(x, y).unwrap();
    // The thin border inside the edge (x 20–22), the thick one outside it (x 12–20).
    let inside = px(21, 40);
    assert!(inside.red() > 200 && inside.blue() < 60, "inside border: {inside:?}");
    let outside = px(15, 40);
    assert!(outside.blue() > 200 && outside.red() < 60, "outside border: {outside:?}");
    // The middle and well outside show the board's white.
    for (x, y) in [(40, 40), (4, 40)] {
        let c = px(x, y);
        assert!(c.red() > 200 && c.blue() > 200, "({x}, {y}): {c:?}");
    }
}

/// A layer's imported export setting exports what it draws: all its borders.
#[test]
fn sketch_bordered_layers_export_all_their_borders() {
    let border = |pos: i64, t: f64, rgb: [f64; 3]| {
        json!({"isEnabled": true, "fillType": 0, "position": pos, "thickness": t,
            "color": {"red": rgb[0], "green": rgb[1], "blue": rgb[2], "alpha": 1}})
    };
    let card = shape(
        "rectangle",
        "Card",
        [20.0, 20.0, 40.0, 40.0],
        json!({"style": {"fills": [], "borders": [border(1, 2.0, [1.0, 0.0, 0.0]), border(2, 8.0, [0.0, 0.0, 1.0])]},
            "exportOptions": {"exportFormats": [{"fileFormat": "png", "scale": 1, "name": "", "namingScheme": 0, "absoluteSize": 0, "visibleScaleType": 0}]}}),
    );
    let board = shape("artboard", "Board", [0.0, 0.0, 80.0, 80.0], json!({"layers": [card]}));
    let data = base64::engine::general_purpose::STANDARD.encode(sketch_with("50.2", &[("A", "Page")], &[board]));
    let mut s = Session::new();
    s.execute("file.open", &json!({"data": data, "name": "x.sketch"})).unwrap();
    let r = s.execute("file.exportLayers", &json!({})).unwrap();
    let files = r["files"].as_array().unwrap();
    assert_eq!(files.len(), 1, "{r}");
    let png = base64::engine::general_purpose::STANDARD.decode(files[0]["data"].as_str().unwrap()).unwrap();
    let img = image::load_from_memory(&png).unwrap().to_rgba8();
    let has = |f: &dyn Fn(&image::Rgba<u8>) -> bool| img.pixels().any(f);
    assert!(has(&|p| p[3] > 200 && p[0] > 200 && p[2] < 60), "the inside border");
    assert!(has(&|p| p[3] > 200 && p[2] > 200 && p[0] < 60), "the outside border");
}

/// A translucent layer's borders of different widths are faded together, as one layer: where they
/// overlap the top one shows at the layer's opacity, not mixed with the one under it.
#[test]
fn sketch_translucent_layers_fade_their_borders_together() {
    let border = |pos: i64, t: f64, rgb: [f64; 3]| {
        json!({"isEnabled": true, "fillType": 0, "position": pos, "thickness": t,
            "color": {"red": rgb[0], "green": rgb[1], "blue": rgb[2], "alpha": 1}})
    };
    let card = shape(
        "rectangle",
        "Card",
        [20.0, 20.0, 40.0, 40.0],
        json!({"style": {"fills": [], "borders": [border(1, 4.0, [1.0, 0.0, 0.0]), border(0, 4.0, [0.0, 0.0, 1.0])],
            "contextSettings": {"blendMode": 0, "opacity": 0.5}}}),
    );
    let board = shape("artboard", "Board", [0.0, 0.0, 80.0, 80.0], json!({"layers": [card]}));
    let data = base64::engine::general_purpose::STANDARD.encode(sketch_with("50.2", &[("A", "Page")], &[board]));
    let mut s = Session::new();
    s.execute("file.open", &json!({"data": data, "name": "x.sketch"})).unwrap();
    let doc = s.doc().unwrap();
    let board = doc.nodes().find(|n| n.name == "Board").unwrap().id;
    let pix = figcraft_render::render_node(doc, board, 1.0).unwrap();
    // x 20–22: the inside red border under the centred blue one. As one layer at half opacity:
    // half blue over white (about 128, 128, 255); faded one by one, red would tint it and green
    // fall to about a quarter.
    let c = pix.pixel(21, 40).unwrap();
    assert!(c.green() > 100 && c.blue() > 200 && (i32::from(c.red()) - i32::from(c.green())).abs() < 20, "overlap: {c:?}");
}

/// A blurred layer's borders are blurred as one, as Sketch blurs the drawn layer: a red border
/// wholly under a wider blue one never shows, even at the soft edges of the blur.
#[test]
fn sketch_blurred_layers_blur_their_borders_together() {
    let border = |pos: i64, t: f64, rgb: [f64; 3]| {
        json!({"isEnabled": true, "fillType": 0, "position": pos, "thickness": t,
            "color": {"red": rgb[0], "green": rgb[1], "blue": rgb[2], "alpha": 1}})
    };
    let card = shape(
        "rectangle",
        "Card",
        [20.0, 20.0, 40.0, 40.0],
        json!({"style": {"fills": [], "borders": [border(1, 2.0, [1.0, 0.0, 0.0]), border(0, 8.0, [0.0, 0.0, 1.0])],
            "blur": {"isEnabled": true, "radius": 3, "type": 0}}}),
    );
    let board = shape("artboard", "Board", [0.0, 0.0, 80.0, 80.0], json!({"layers": [card]}));
    let data = base64::engine::general_purpose::STANDARD.encode(sketch_with("50.2", &[("A", "Page")], &[board]));
    let mut s = Session::new();
    s.execute("file.open", &json!({"data": data, "name": "x.sketch"})).unwrap();
    let doc = s.doc().unwrap();
    let board = doc.nodes().find(|n| n.name == "Board").unwrap().id;
    let pix = figcraft_render::render_node(doc, board, 1.0).unwrap();
    // Blue over white has as much red as green; red blurred on its own would show through the
    // blurred blue's soft edges.
    let mut bluest = 255;
    for x in 0..40 {
        let c = pix.pixel(x, 40).unwrap();
        assert!(i32::from(c.red()) - i32::from(c.green()) < 8, "x {x}: {c:?}");
        bluest = bluest.min(c.red());
    }
    assert!(bluest < 100, "the border draws");
}

/// A layer's drop shadow is cast by all its borders, with its spread too: a thick outside border
/// casts one past the thin inside border's.
#[test]
fn sketch_bordered_layers_cast_shadows_from_all_their_borders() {
    let border = |pos: i64, t: f64, rgb: [f64; 3]| {
        json!({"isEnabled": true, "fillType": 0, "position": pos, "thickness": t,
            "color": {"red": rgb[0], "green": rgb[1], "blue": rgb[2], "alpha": 1}})
    };
    // The outside border's right side (x 60–68), 20 px to the right, grown by the spread; the
    // inside border's (58–60) ends at 80 plus the spread.
    for (spread, x) in [(0.0, 84), (4.0, 90)] {
        let shadow = json!({"_class": "shadow", "isEnabled": true, "blurRadius": 0, "offsetX": 20, "offsetY": 0, "spread": spread,
            "color": {"red": 0, "green": 0, "blue": 0, "alpha": 1}, "contextSettings": {"blendMode": 0, "opacity": 1}});
        let card = shape(
            "rectangle",
            "Card",
            [20.0, 20.0, 40.0, 40.0],
            json!({"style": {"fills": [], "borders": [border(1, 2.0, [1.0, 0.0, 0.0]), border(2, 8.0, [0.0, 0.0, 1.0])], "shadows": [shadow]}}),
        );
        let board = shape("artboard", "Board", [0.0, 0.0, 120.0, 80.0], json!({"layers": [card]}));
        let data = base64::engine::general_purpose::STANDARD.encode(sketch_with("50.2", &[("A", "Page")], &[board]));
        let mut s = Session::new();
        s.execute("file.open", &json!({"data": data, "name": "x.sketch"})).unwrap();
        let doc = s.doc().unwrap();
        let board = doc.nodes().find(|n| n.name == "Board").unwrap().id;
        let pix = figcraft_render::render_node(doc, board, 1.0).unwrap();
        let c = pix.pixel(x, 40).unwrap();
        assert!(c.red() < 60 && c.blue() < 60, "spread {spread}: the outside border's shadow at {x}: {c:?}");
        // The layer itself still draws over its shadow: its inside border is red.
        let inside = pix.pixel(59, 40).unwrap();
        assert!(inside.red() > 200 && inside.blue() < 60, "spread {spread}: {inside:?}");
    }
}

/// An alpha mask clips by everything it draws: all its borders, a thick outside one too.
#[test]
fn sketch_alpha_masks_clip_by_all_their_borders() {
    let border = |pos: i64, t: f64| json!({"isEnabled": true, "fillType": 0, "position": pos, "thickness": t, "color": {"red": 1, "green": 0, "blue": 0, "alpha": 1}});
    let mut mask = shape("rectangle", "Mask", [20.0, 20.0, 40.0, 40.0], json!({"style": {"fills": [], "borders": [border(1, 2.0), border(2, 8.0)]}}));
    mask["hasClippingMask"] = json!(true);
    mask["clippingMaskMode"] = json!(1);
    let under = shape("rectangle", "Under", [0.0, 0.0, 80.0, 80.0], fill(0.0));
    let group = shape("group", "Masked", [0.0, 0.0, 80.0, 80.0], json!({"layers": [mask, under]}));
    let board = shape("artboard", "Board", [0.0, 0.0, 80.0, 80.0], json!({"layers": [group]}));
    let data = base64::engine::general_purpose::STANDARD.encode(sketch_with("50.2", &[("A", "Page")], &[board]));
    let mut s = Session::new();
    s.execute("file.open", &json!({"data": data, "name": "x.sketch"})).unwrap();
    let doc = s.doc().unwrap();
    let board = doc.nodes().find(|n| n.name == "Board").unwrap().id;
    let pix = figcraft_render::render_node(doc, board, 1.0).unwrap();
    let px = |x: u32| pix.pixel(x, 40).unwrap();
    // The black layer shows through the inside border (x 20–22) and the outside one (x 12–20).
    for x in [15, 21] {
        assert!(px(x).red() < 60, "x {x}: {:?}", px(x));
    }
    // The middle and well outside show the board's white.
    for x in [40, 4] {
        assert!(px(x).red() > 200, "x {x}: {:?}", px(x));
    }
}

/// A shape group that is an alpha mask clips by all the group's borders too, a thick outside one as
/// well as the thin inside one, in its place in the mask chain.
#[test]
fn sketch_shape_group_alpha_masks_clip_by_all_their_borders() {
    let border = |pos: i64, t: f64| json!({"isEnabled": true, "fillType": 0, "position": pos, "thickness": t, "color": {"red": 1, "green": 0, "blue": 0, "alpha": 1}});
    let pts = ["{0, 0}", "{1, 0}", "{1, 1}", "{0, 1}"].map(|p| json!({"point": p, "curveFrom": p, "curveTo": p, "curveMode": 1}));
    let path = shape("shapePath", "Square", [0.0, 0.0, 40.0, 40.0], json!({"points": pts, "isClosed": true, "booleanOperation": -1}));
    let mut mask = shape(
        "shapeGroup",
        "Mask",
        [20.0, 20.0, 40.0, 40.0],
        json!({"layers": [path], "style": {"fills": [], "borders": [border(1, 2.0), border(2, 8.0)]}}),
    );
    mask["hasClippingMask"] = json!(true);
    mask["clippingMaskMode"] = json!(1);
    let under = shape("rectangle", "Under", [0.0, 0.0, 80.0, 80.0], fill(0.0));
    let group = shape("group", "Masked", [0.0, 0.0, 80.0, 80.0], json!({"layers": [mask, under]}));
    let board = shape("artboard", "Board", [0.0, 0.0, 80.0, 80.0], json!({"layers": [group]}));
    let data = base64::engine::general_purpose::STANDARD.encode(sketch_with("50.2", &[("A", "Page")], &[board]));
    let mut s = Session::new();
    s.execute("file.open", &json!({"data": data, "name": "x.sketch"})).unwrap();
    let doc = s.doc().unwrap();
    let board = doc.nodes().find(|n| n.name == "Board").unwrap().id;
    let pix = figcraft_render::render_node(doc, board, 1.0).unwrap();
    let px = |x: u32| pix.pixel(x, 40).unwrap();
    // The black layer shows through the inside border (x 20–22) and the outside one (x 12–20).
    for x in [15, 21] {
        assert!(px(x).red() < 60, "x {x}: {:?}", px(x));
    }
    for x in [40, 4] {
        assert!(px(x).red() > 200, "x {x}: {:?}", px(x));
    }
}

/// A stack whose borders count in its layout keeps its inside border's room around its layers
/// when its other borders are copies: an instance laid out at its own size keeps them off the
/// border and hugs them with it, whether the symbol clips or not.
#[test]
fn sketch_symbol_stacks_keep_their_inside_border_inset() {
    let border = |pos: i64, t: f64| json!({"isEnabled": true, "fillType": 0, "position": pos, "thickness": t, "color": {"red": 0, "green": 0, "blue": 0, "alpha": 1}});
    for clips in [false, true] {
        let item = shape("rectangle", "Item", [14.0, 14.0, 20.0, 20.0], json!({"points": []}));
        let layout = json!({"_class": "MSImmutableFlexGroupLayout", "flexDirection": 0, "justifyContent": 0, "alignItems": 0, "allGuttersGap": 0,
            "stackingOrder": 0, "bordersAffectLayout": true});
        let master = shape(
            "symbolMaster",
            "Box",
            [0.0, 0.0, 48.0, 48.0],
            json!({"symbolID": "S", "groupBehavior": 1, "clippingBehavior": if clips { 1 } else { 2 }, "groupLayout": layout,
                "horizontalSizing": 1, "verticalSizing": 1, "leftPadding": 10, "rightPadding": 10, "topPadding": 10, "bottomPadding": 10,
                "layers": [item], "style": {"fills": [], "borders": [border(1, 4.0), border(2, 8.0)]}}),
        );
        let inst = shape(
            "symbolInstance",
            "Wide",
            [0.0, 100.0, 100.0, 48.0],
            json!({"symbolID": "S", "overrideValues": [], "horizontalSizing": 0, "verticalSizing": 1}),
        );
        let data = base64::engine::general_purpose::STANDARD.encode(sketch_with("2026.3.1", &[("A", "Page")], &[master, inst]));
        let mut s = Session::new();
        s.execute("file.open", &json!({"data": data, "name": "x.sketch"})).unwrap();
        let doc = s.doc().unwrap();
        let inst = doc.nodes().find(|n| n.name == "Wide").unwrap().id;
        let item = doc.subtree(inst).into_iter().find(|id| doc.node(*id).is_some_and(|n| n.name == "Item")).unwrap();
        let (i, b) = (doc.world_bounds(inst).unwrap(), doc.world_bounds(item).unwrap());
        assert!((b.x0 - i.x0 - 14.0).abs() < 0.5 && (b.y0 - i.y0 - 14.0).abs() < 0.5, "clips {clips}: padding and border before {b:?} in {i:?}");
        assert!((i.height() - 48.0).abs() < 0.5, "clips {clips}: hugs with the border: {i:?}");
    }
}

/// A bordered text in a stack whose string an override changed is measured again: the stack makes
/// room for it, and its borders of other widths follow its new size.
#[test]
fn sketch_overridden_bordered_text_reflows_its_stack() {
    let font = json!({"name": "Helvetica", "size": 12});
    let run = json!({"location": 0, "length": 2, "attributes": {"MSAttributedStringFontAttribute": {"attributes": font}}});
    let border = |pos: i64, t: f64| json!({"isEnabled": true, "fillType": 0, "position": pos, "thickness": t, "color": {"red": 1, "green": 0, "blue": 0, "alpha": 1}});
    // A spread shadow too, which a layout can't measure through a group.
    let shadow = json!({"_class": "shadow", "isEnabled": true, "blurRadius": 0, "offsetX": 2, "offsetY": 2, "spread": 3,
        "color": {"red": 0, "green": 0, "blue": 0, "alpha": 1}, "contextSettings": {"blendMode": 0, "opacity": 1}});
    let label = shape(
        "text",
        "Label",
        [8.0, 4.0, 14.0, 16.0],
        json!({"attributedString": {"string": "Go", "attributes": [run]}, "horizontalSizing": 1, "verticalSizing": 1,
            "style": {"fills": [], "borders": [border(1, 1.0), border(2, 3.0)], "shadows": [shadow]}}),
    );
    let dot = shape("oval", "Dot", [28.0, 9.0, 6.0, 6.0], json!({"points": []}));
    let layout = json!({"_class": "MSImmutableFlexGroupLayout", "flexDirection": 0, "justifyContent": 0, "alignItems": 1, "allGuttersGap": 6, "stackingOrder": 0});
    // Sketch lists a stack's first item last: the label, then the dot.
    let master = shape(
        "symbolMaster",
        "Chip",
        [0.0, 0.0, 44.0, 24.0],
        json!({"symbolID": "S", "groupBehavior": 1, "groupLayout": layout, "horizontalSizing": 1, "verticalSizing": 1,
            "leftPadding": 8, "rightPadding": 10, "topPadding": 4, "bottomPadding": 4, "layers": [dot, label]}),
    );
    let ov = json!([{"_class": "overrideValue", "overrideName": "Label_stringValue", "value": "A much longer label here"}]);
    let inst = shape(
        "symbolInstance",
        "Long",
        [0.0, 100.0, 160.0, 24.0],
        json!({"symbolID": "S", "overrideValues": ov, "horizontalSizing": 1, "verticalSizing": 1}),
    );
    let data = base64::engine::general_purpose::STANDARD.encode(sketch_with("2026.3.1", &[("A", "Page")], &[master, inst]));
    let mut s = Session::new();
    s.execute("file.open", &json!({"data": data, "name": "x.sketch"})).unwrap();
    let doc = s.doc().unwrap();
    let inst = doc.nodes().find(|n| n.name == "Long").unwrap().id;
    let under = doc.subtree(inst);
    let find = |name: &str, text: bool| {
        under.iter().copied().find(|id| doc.node(*id).is_some_and(|n| n.name == name && matches!(n.kind, NodeKind::Text(_)) == text)).unwrap()
    };
    let (item, text, dot) = (find("Label", false), find("Label", true), find("Dot", false));
    let (t, it, d) = (doc.world_bounds(text).unwrap(), doc.world_bounds(item).unwrap(), doc.world_bounds(dot).unwrap());
    assert!(t.width() > 60.0, "the label was measured: {t:?}");
    assert!((it.x1 - t.x1).abs() < 0.5 && (it.x0 - t.x0).abs() < 0.5, "the item is the label's size: {it:?} {t:?}");
    assert!((d.x0 - t.x1 - 6.0).abs() < 0.5, "the dot after the label and the gap: {d:?} {t:?}");
    let copies: Vec<_> = under.iter().copied().filter(|id| doc.node(*id).is_some_and(|n| n.name == "Label (border)")).collect();
    assert_eq!(copies.len(), 1);
    for c in copies {
        let b = doc.world_bounds(c).unwrap();
        assert!((b.x0 - t.x0).abs() < 0.5 && (b.x1 - t.x1).abs() < 0.5 && (b.y1 - t.y1).abs() < 0.5, "the border {b:?} follows the label {t:?}");
        let (NodeKind::Text(a), NodeKind::Text(b)) = (&doc.node(c).unwrap().kind, &doc.node(text).unwrap().kind) else { panic!("not text") };
        assert_eq!(a.characters, b.characters);
    }
}

/// A library symbol draws all its borders on the library page as its instances do.
#[test]
fn sketch_library_symbols_draw_all_their_borders() {
    let border = |pos: i64, t: f64, rgb: [f64; 3]| {
        json!({"isEnabled": true, "fillType": 0, "position": pos, "thickness": t,
            "color": {"red": rgb[0], "green": rgb[1], "blue": rgb[2], "alpha": 1}})
    };
    let master = shape(
        "symbolMaster",
        "Badge",
        [0.0, 0.0, 40.0, 40.0],
        json!({"symbolID": "S", "groupBehavior": 1, "layers": [],
            "style": {"fills": [], "borders": [border(1, 2.0, [1.0, 0.0, 0.0]), border(2, 8.0, [0.0, 0.0, 1.0])]}}),
    );
    let inst = shape("symbolInstance", "Copy", [100.0, 100.0, 40.0, 40.0], json!({"symbolID": "S", "overrideValues": []}));
    let foreign = json!({"foreignSymbols": [{"_class": "MSImmutableForeignSymbol", "sourceLibraryName": "Kit", "symbolMaster": master}]});
    let data = base64::engine::general_purpose::STANDARD.encode(sketch_with_doc("2026.3.1", &[("A", "Page")], &[inst], foreign));
    let mut s = Session::new();
    s.execute("file.open", &json!({"data": data, "name": "x.sketch"})).unwrap();
    let doc = s.doc().unwrap();
    for kind in ["component", "instance"] {
        let n = doc
            .nodes()
            .find(|n| match kind {
                "component" => matches!(n.kind, NodeKind::Component { .. }),
                _ => matches!(n.kind, NodeKind::Instance { .. }),
            })
            .unwrap_or_else(|| panic!("no {kind}"));
        let b = doc.world_bounds(n.id).unwrap();
        let area = figcraft_doc::geom::Rect::new(b.x0 - 20.0, b.y0 - 20.0, b.x1 + 20.0, b.y1 + 20.0);
        let pix = figcraft_render::render_area(doc, &[n.id], area, 1.0).unwrap();
        // The edge is 20 px into the area: blue outside at 12–20, red inside at 20–22.
        let (outside, inside) = (pix.pixel(15, 40).unwrap(), pix.pixel(21, 40).unwrap());
        assert!(outside.alpha() > 200 && outside.blue() > 200 && outside.red() < 60, "{kind} outside: {outside:?}");
        assert!(inside.alpha() > 200 && inside.red() > 200 && inside.blue() < 60, "{kind} inside: {inside:?}");
    }
}

/// A stacked symbol that clips its layers still draws all its borders in full, several outside
/// and centred ones of different widths too, in the master and in its instances, while its layers
/// stay clipped and its stack still hugs them.
#[test]
fn sketch_clipped_symbols_draw_all_their_borders() {
    let border = |pos: i64, t: f64, rgb: [f64; 3]| {
        json!({"isEnabled": true, "fillType": 0, "position": pos, "thickness": t,
            "color": {"red": rgb[0], "green": rgb[1], "blue": rgb[2], "alpha": 1}})
    };
    let item = shape("rectangle", "Item", [10.0, 10.0, 20.0, 20.0], json!({"points": []}));
    // A layer out of the stack reaching past the left edge, which the symbol clips.
    let mut dot = shape("rectangle", "Dot", [-10.0, 10.0, 20.0, 20.0], json!({"points": []}));
    dot["style"] = json!({"fills": [{"isEnabled": true, "fillType": 0, "color": {"red": 0, "green": 0, "blue": 0, "alpha": 1}}]});
    dot["flexItem"] = json!({"ignoreLayout": true});
    let layout = json!({"_class": "MSImmutableFlexGroupLayout", "flexDirection": 0, "justifyContent": 0, "alignItems": 0, "allGuttersGap": 0, "stackingOrder": 0});
    let borders =
        [border(2, 8.0, [0.0, 0.0, 1.0]), border(2, 3.0, [1.0, 1.0, 0.0]), border(0, 2.0, [0.0, 1.0, 0.0]), border(1, 2.0, [1.0, 0.0, 0.0])];
    let master = shape(
        "symbolMaster",
        "Badge",
        [0.0, 0.0, 40.0, 40.0],
        json!({"symbolID": "S", "groupBehavior": 1, "clippingBehavior": 1, "layers": [dot, item], "groupLayout": layout,
            "horizontalSizing": 1, "verticalSizing": 1, "leftPadding": 10, "rightPadding": 10, "topPadding": 10, "bottomPadding": 10,
            "style": {"fills": [], "borders": borders}}),
    );
    let inst = shape("symbolInstance", "Copy", [100.0, 100.0, 40.0, 40.0], json!({"symbolID": "S", "overrideValues": []}));
    // The instance on one page, the master on a page of its own.
    let data = {
        let refs = [("A", "Page"), ("B", "Symbols")];
        let mut out = Vec::new();
        {
            let mut z = zip::ZipWriter::new(std::io::Cursor::new(&mut out));
            let o = zip::write::SimpleFileOptions::default();
            let pages: Vec<Value> = refs.iter().map(|(id, _)| json!({"_class": "MSJSONFileReference", "_ref": format!("pages/{id}")})).collect();
            z.start_file("document.json", o).unwrap();
            z.write_all(json!({"_class": "document", "pages": pages}).to_string().as_bytes()).unwrap();
            z.start_file("meta.json", o).unwrap();
            z.write_all(json!({"app": "com.bohemiancoding.sketch3", "appVersion": "2026.3.1", "version": 196}).to_string().as_bytes()).unwrap();
            for ((id, name), layers) in refs.iter().zip([vec![inst], vec![master]]) {
                z.start_file(format!("pages/{id}.json"), o).unwrap();
                z.write_all(json!({"_class": "page", "do_objectID": id, "name": name, "layers": layers}).to_string().as_bytes()).unwrap();
            }
            z.finish().unwrap();
        }
        base64::engine::general_purpose::STANDARD.encode(out)
    };
    let mut s = Session::new();
    s.execute("file.open", &json!({"data": data, "name": "x.sketch"})).unwrap();
    let doc = s.doc().unwrap();
    for kind in ["component", "instance"] {
        let n = doc
            .nodes()
            .find(|n| match kind {
                "component" => matches!(n.kind, NodeKind::Component { .. }),
                _ => matches!(n.kind, NodeKind::Instance { .. }),
            })
            .unwrap_or_else(|| panic!("no {kind}"));
        let b = doc.world_bounds(n.id).unwrap();
        assert!((b.width() - 40.0).abs() < 1e-6 && (b.height() - 40.0).abs() < 1e-6, "{kind} still hugs its layers: {b:?}");
        let area = figcraft_doc::geom::Rect::new(b.x0 - 20.0, b.y0 - 20.0, b.x1 + 20.0, b.y1 + 20.0);
        let pix = figcraft_render::render_area(doc, &[n.id], area, 1.0).unwrap();
        let px = |x: u32| pix.pixel(x, 40).unwrap();
        // The edge is 20 px into the area. Bottom to top: blue outside at 12–20, yellow outside at
        // 17–20, green centred at 19–21, red inside at 20–22.
        let is = |x: u32, rgb: [bool; 3]| {
            let c = px(x);
            let on = |v: u8, want: bool| if want { v > 200 } else { v < 60 };
            assert!(c.alpha() > 200 && on(c.red(), rgb[0]) && on(c.green(), rgb[1]) && on(c.blue(), rgb[2]), "{kind} at {x}: {c:?}");
        };
        is(14, [false, false, true]);
        is(17, [true, true, false]);
        is(19, [false, true, false]);
        is(21, [true, false, false]);
        // The layer reaching past the edge stays clipped there.
        assert!(px(11).alpha() < 30, "{kind}: the clip lets {:?} through", px(11));
    }
}

/// A symbol that clips its layers casts its spread shadow from all it draws, its outside border
/// too, in the master and in its instances.
#[test]
fn sketch_clipped_symbols_spread_shadows_from_all_their_borders() {
    let border = |pos: i64, t: f64| json!({"isEnabled": true, "fillType": 0, "position": pos, "thickness": t, "color": {"red": 1, "green": 0, "blue": 0, "alpha": 1}});
    let shadow = json!({"_class": "shadow", "isEnabled": true, "blurRadius": 0, "offsetX": 20, "offsetY": 0, "spread": 4,
        "color": {"red": 0, "green": 0, "blue": 0, "alpha": 1}, "contextSettings": {"blendMode": 0, "opacity": 1}});
    let master = shape(
        "symbolMaster",
        "Badge",
        [0.0, 0.0, 40.0, 40.0],
        json!({"symbolID": "S", "groupBehavior": 1, "clippingBehavior": 1, "layers": [],
            "style": {"fills": [], "borders": [border(1, 2.0), border(2, 8.0)], "shadows": [shadow]}}),
    );
    let inst = shape("symbolInstance", "Copy", [100.0, 100.0, 40.0, 40.0], json!({"symbolID": "S", "overrideValues": []}));
    let data = base64::engine::general_purpose::STANDARD.encode(sketch_with("2026.3.1", &[("A", "Page")], &[master, inst]));
    let mut s = Session::new();
    s.execute("file.open", &json!({"data": data, "name": "x.sketch"})).unwrap();
    let doc = s.doc().unwrap();
    for kind in ["component", "instance"] {
        let n = doc
            .nodes()
            .find(|n| match kind {
                "component" => matches!(n.kind, NodeKind::Component { .. }),
                _ => matches!(n.kind, NodeKind::Instance { .. }),
            })
            .unwrap_or_else(|| panic!("no {kind}"));
        let b = doc.world_bounds(n.id).unwrap();
        let area = figcraft_doc::geom::Rect::new(b.x0 - 20.0, b.y0 - 20.0, b.x1 + 40.0, b.y1 + 20.0);
        let pix = figcraft_render::render_area(doc, &[n.id], area, 1.0).unwrap();
        // The right edge is at 60 in the area, the outside border's to 68: its shadow 20 to the
        // right reaches 88, and 92 with the spread. The inside border's ends at 84 spread.
        let c = pix.pixel(90, 40).unwrap();
        assert!(c.alpha() > 200 && c.red() < 60, "{kind}: the spread shadow of the outside border: {c:?}");
    }
}

/// A stack with borders of different widths inside another stack still hugs its layers when an
/// override changes them: the outer stack makes room for it, and its borders follow it.
#[test]
fn sketch_bordered_stacks_reflow_their_parent_stack() {
    let font = json!({"name": "Helvetica", "size": 12});
    let run = json!({"location": 0, "length": 2, "attributes": {"MSAttributedStringFontAttribute": {"attributes": font}}});
    let border = |pos: i64, t: f64| json!({"isEnabled": true, "fillType": 0, "position": pos, "thickness": t, "color": {"red": 1, "green": 0, "blue": 0, "alpha": 1}});
    let label = shape(
        "text",
        "Label",
        [4.0, 4.0, 14.0, 16.0],
        json!({"attributedString": {"string": "Go", "attributes": [run]}, "horizontalSizing": 1, "verticalSizing": 1}),
    );
    let layout = |gap: f64| json!({"_class": "MSImmutableFlexGroupLayout", "flexDirection": 0, "justifyContent": 0, "alignItems": 1, "allGuttersGap": gap, "stackingOrder": 0});
    let chip = shape(
        "group",
        "Chip",
        [8.0, 4.0, 22.0, 24.0],
        json!({"groupBehavior": 1, "groupLayout": layout(0.0), "horizontalSizing": 1, "verticalSizing": 1,
            "leftPadding": 4, "rightPadding": 4, "topPadding": 4, "bottomPadding": 4, "layers": [label],
            "style": {"fills": [], "borders": [border(1, 1.0), border(2, 3.0)]}}),
    );
    let dot = shape("oval", "Dot", [36.0, 13.0, 6.0, 6.0], json!({"points": []}));
    // Sketch lists a stack's first item last: the chip, then the dot.
    let master = shape(
        "symbolMaster",
        "Row",
        [0.0, 0.0, 52.0, 32.0],
        json!({"symbolID": "S", "groupBehavior": 1, "groupLayout": layout(6.0), "horizontalSizing": 1, "verticalSizing": 1,
            "leftPadding": 8, "rightPadding": 10, "topPadding": 4, "bottomPadding": 4, "layers": [dot, chip]}),
    );
    let ov = json!([{"_class": "overrideValue", "overrideName": "Label_stringValue", "value": "A much longer label here"}]);
    let inst = shape(
        "symbolInstance",
        "Long",
        [0.0, 100.0, 160.0, 32.0],
        json!({"symbolID": "S", "overrideValues": ov, "horizontalSizing": 1, "verticalSizing": 1}),
    );
    let data = base64::engine::general_purpose::STANDARD.encode(sketch_with("2026.3.1", &[("A", "Page")], &[master, inst]));
    let mut s = Session::new();
    s.execute("file.open", &json!({"data": data, "name": "x.sketch"})).unwrap();
    let doc = s.doc().unwrap();
    let inst = doc.nodes().find(|n| n.name == "Long").unwrap().id;
    let under = doc.subtree(inst);
    let find = |name: &str| under.iter().copied().find(|id| doc.node(*id).is_some_and(|n| n.name == name)).unwrap();
    let text = under.iter().copied().find(|id| doc.node(*id).is_some_and(|n| matches!(n.kind, NodeKind::Text(_)))).unwrap();
    let stack = doc.node(text).unwrap().parent.unwrap();
    let item = doc.node(stack).unwrap().parent.unwrap();
    let bounds = |id| doc.world_bounds(id).unwrap();
    let (t, st, it, d) = (bounds(text), bounds(stack), bounds(item), bounds(find("Dot")));
    assert!(t.width() > 60.0, "the label was measured: {t:?}");
    assert!((st.x0 - t.x0 + 4.0).abs() < 0.5 && (st.x1 - t.x1 - 4.0).abs() < 0.5, "the inner stack hugs the label: {st:?} {t:?}");
    assert!((it.x0 - st.x0).abs() < 0.5 && (it.x1 - st.x1).abs() < 0.5, "the item is the inner stack's size: {it:?} {st:?}");
    assert!((d.x0 - st.x1 - 6.0).abs() < 0.5, "the dot after the inner stack and the gap: {d:?} {st:?}");
    let copy = bounds(find("Chip (border)"));
    assert!((copy.x0 - st.x0).abs() < 0.5 && (copy.x1 - st.x1).abs() < 0.5, "the border {copy:?} follows the inner stack {st:?}");
    assert!(!doc.node(stack).unwrap().strokes.is_empty(), "the inner stack keeps its first border");
}

/// Border copies of a stack item move and resize with it when the stack lays an instance out
/// again for its size.
#[test]
fn sketch_border_copies_follow_their_stack_item() {
    let borders = json!([{"isEnabled": true, "fillType": 0, "position": 1, "thickness": 1, "color": {"red": 0, "green": 0, "blue": 0, "alpha": 1}},
        {"isEnabled": true, "fillType": 0, "position": 2, "thickness": 4, "color": {"red": 1, "green": 0, "blue": 0, "alpha": 1}}]);
    let a =
        shape("rectangle", "A", [22.0, 12.0, 40.0, 20.0], json!({"points": [], "horizontalSizing": 2, "style": {"fills": [], "borders": borders}}));
    let b = shape("rectangle", "B", [70.0, 12.0, 20.0, 20.0], json!({"points": []}));
    let layout = json!({"_class": "MSImmutableFlexGroupLayout", "flexDirection": 0, "justifyContent": 1, "alignItems": 1, "allGuttersGap": 8, "stackingOrder": 0});
    let master = shape(
        "symbolMaster",
        "Button",
        [0.0, 0.0, 112.0, 44.0],
        json!({"symbolID": "S", "groupBehavior": 1, "groupLayout": layout, "horizontalSizing": 1, "verticalSizing": 1,
            "leftPadding": 22, "rightPadding": 22, "topPadding": 12, "bottomPadding": 12, "layers": [b, a]}),
    );
    let inst = shape(
        "symbolInstance",
        "Wide",
        [0.0, 100.0, 342.0, 44.0],
        json!({"symbolID": "S", "overrideValues": [], "horizontalSizing": 0, "verticalSizing": 1}),
    );
    let data = base64::engine::general_purpose::STANDARD.encode(sketch_with("2026.3.1", &[("A", "Page")], &[master, inst]));
    let mut s = Session::new();
    s.execute("file.open", &json!({"data": data, "name": "x.sketch"})).unwrap();
    let doc = s.doc().unwrap();
    let inst = doc.nodes().find(|n| n.name == "Wide").unwrap().id;
    let layers: Vec<_> = doc.subtree(inst).into_iter().filter_map(|id| doc.node(id)).collect();
    let at = |name: &str, kind_ok: &dyn Fn(&NodeKind) -> bool| {
        let n = layers.iter().find(|n| n.name == name && kind_ok(&n.kind)).unwrap_or_else(|| panic!("no {name}"));
        doc.world_bounds(n.id).unwrap()
    };
    let shape_of = |k: &NodeKind| !matches!(k, NodeKind::Frame);
    let (a, copy) = (at("A", &shape_of), at("A (border)", &shape_of));
    // A fills what B and the padding leave: 342 − 44 − 8 − 20 = 270 wide, from x 22.
    assert!((a.width() - 270.0).abs() < 0.5 && (a.x0 - 22.0).abs() < 0.5, "{a:?}");
    for (p, q) in [(a.x0, copy.x0), (a.y0, copy.y0), (a.x1, copy.x1), (a.y1, copy.y1)] {
        assert!((p - q).abs() < 0.5, "the copy {copy:?} left the layer {a:?}");
    }
}

/// Family names guessed from PostScript names find the installed family whatever its spaces.
#[test]
fn sketch_font_families_match_installed_ones() {
    let installed = ["PingFang SC".to_string(), "Helvetica Neue".to_string(), "IBM Plex Sans".to_string()];
    let m = |f: &str| crate::cmd::file::installed_family(f, &installed);
    assert_eq!(m("Ping Fang SC").as_deref(), Some("PingFang SC"));
    assert_eq!(m("Helvetica Neue"), None, "already right");
    assert_eq!(m("IBMPlex Sans").as_deref(), Some("IBM Plex Sans"));
    assert_eq!(m("Comic Sans"), None);
}

/// Editing a master changes its instances, and a resized instance's layout isn't an override.
#[test]
fn sketch_instances_stay_live() {
    let tag = shape("rectangle", "Tag", [80.0, 0.0, 20.0, 40.0], json!({"resizingConstraint": 60, "points": []}));
    let master = shape("symbolMaster", "Bar", [0.0, 0.0, 100.0, 40.0], json!({"symbolID": "S", "layers": [tag]}));
    let inst = shape("symbolInstance", "Wide", [0.0, 100.0, 200.0, 40.0], json!({"symbolID": "S", "overrideValues": []}));
    let data = base64::engine::general_purpose::STANDARD.encode(sketch_with("64", &[("A", "Page")], &[master, inst]));
    let mut s = Session::new();
    s.execute("file.open", &json!({"data": data, "name": "x.sketch"})).unwrap();
    let find = |s: &Session, inst: bool| {
        let doc = s.doc().unwrap();
        let root = doc
            .nodes()
            .find(|n| if inst { matches!(n.kind, NodeKind::Instance { .. }) } else { matches!(n.kind, NodeKind::Component { .. }) })
            .unwrap()
            .id;
        doc.subtree(root).into_iter().find(|id| doc.node(*id).is_some_and(|n| n.name == "Tag")).unwrap()
    };
    let (main_tag, inst_tag) = (find(&s, false), find(&s, true));
    assert!(s.doc().unwrap().node(inst_tag).unwrap().overrides.is_empty(), "{:?}", s.doc().unwrap().node(inst_tag).unwrap().overrides);
    s.execute("node.set", &json!({"id": main_tag, "props": {"fill": "#ff0000"}})).unwrap();
    let doc = s.doc().unwrap();
    let fill = &doc.node(inst_tag).unwrap().fills;
    assert!(fill.iter().any(|p| matches!(p.kind, figcraft_doc::color::PaintKind::Solid { color } if color.r > 0.99 && color.g < 0.01)), "{fill:?}");
    let b = doc.world_bounds(inst_tag).unwrap();
    assert!((b.x0 - 180.0).abs() < 1e-6, "{b:?}");
}

/// Local only (`FIGCRAFT_SKETCH_SAMPLES` names a folder of `.sketch` files): each opens (Sketch 48
/// and newer) with its instances linked and finite geometry, or is refused as too old.
#[test]
fn local_sketch_samples_open() {
    let Ok(dir) = std::env::var("FIGCRAFT_SKETCH_SAMPLES") else { return };
    let mut files: Vec<std::path::PathBuf> = std::fs::read_dir(&dir).unwrap().filter_map(|e| e.ok().map(|e| e.path())).collect();
    files.retain(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("sketch")));
    files.sort();
    assert!(!files.is_empty(), "no .sketch files in {dir}");
    for path in files {
        let started = std::time::Instant::now();
        let mut s = Session::new();
        match s.execute("file.open", &json!({"path": path.to_string_lossy()})) {
            Err(e) => {
                let e = e.to_string();
                assert!(e.contains("older than 48"), "{}: {e}", path.display());
                eprintln!("{}: refused as too old", path.display());
            }
            Ok(r) => {
                let doc = s.doc().unwrap();
                let (mut layers, mut instances, mut unlinked) = (0, 0, 0);
                for n in doc.nodes() {
                    layers += 1;
                    assert!(
                        n.width.is_finite() && n.height.is_finite() && n.transform.as_coeffs().iter().all(|c| c.is_finite()),
                        "{}: {}",
                        path.display(),
                        n.name
                    );
                    if let NodeKind::Instance { component, .. } = n.kind {
                        instances += 1;
                        if !doc.contains(component) {
                            unlinked += 1;
                        }
                    }
                }
                assert_eq!(unlinked, 0, "{}", path.display());
                let notes = r.get("warnings").and_then(|w| w.as_array()).map_or(0, Vec::len);
                eprintln!("{}: {layers} layers, {instances} instances, {notes} notes, {:?}", path.display(), started.elapsed());
            }
        }
    }
}

/// Local only (`FIGCRAFT_SKETCH_SAMPLES` and `FIGCRAFT_SKETCHTOOL`, the path of Sketch's
/// `sketchtool`): every artboard of each sample (Sketch 48 and newer) drawn by FigCraft is compared
/// with Sketch's own export of it. Prints the share of pixels that differ per artboard (a channel
/// off by more than 40, on white); fails past 10% (a broken artboard, not antialiasing or fonts).
#[test]
fn local_sketch_samples_match_sketch() {
    let (Ok(dir), Ok(tool)) = (std::env::var("FIGCRAFT_SKETCH_SAMPLES"), std::env::var("FIGCRAFT_SKETCHTOOL")) else { return };
    // Text draws in the fonts Sketch uses only once the system fonts are known.
    figcraft_text::fontdb::scan_system_fonts();
    let mut files: Vec<std::path::PathBuf> = std::fs::read_dir(&dir).unwrap().filter_map(|e| e.ok().map(|e| e.path())).collect();
    files.retain(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("sketch")));
    files.sort();
    let mut worst: Vec<(f64, String)> = Vec::new();
    for path in files {
        let mut s = Session::new();
        if s.execute("file.open", &json!({"path": path.to_string_lossy()})).is_err() {
            continue;
        }
        let out = std::env::temp_dir().join(format!("figcraft-sketch-ref-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&out);
        let status = std::process::Command::new(&tool)
            .args(["export", "artboards"])
            .arg(&path)
            .arg(format!("--output={}", out.display()))
            .args(["--formats=png", "--scales=1", "--use-id-for-name=YES", "--include-symbols=NO"])
            .output()
            .unwrap();
        assert!(status.status.success(), "sketchtool failed on {}", path.display());
        // Artboards by page and order, from the file itself.
        let archive = zip::ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
        let mut archive = archive;
        let mut read = |name: &str| -> Value {
            let mut s = String::new();
            std::io::Read::read_to_string(&mut archive.by_name(name).unwrap(), &mut s).unwrap();
            serde_json::from_str(&s).unwrap()
        };
        let document = read("document.json");
        let doc = s.doc().unwrap();
        let refs: Vec<String> = document["pages"].as_array().unwrap().iter().map(|r| r["_ref"].as_str().unwrap().to_string()).collect();
        for (page_ref, page_id) in refs.iter().zip(doc.pages.iter()) {
            let page = read(&format!("{page_ref}.json"));
            let boards: Vec<String> = page["layers"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|l| l["_class"] == "artboard")
                .map(|l| l["do_objectID"].as_str().unwrap().to_string())
                .collect();
            let frames: Vec<figcraft_doc::NodeId> =
                doc.node(*page_id).unwrap().children.iter().copied().filter(|c| matches!(doc.node(*c).unwrap().kind, NodeKind::Frame)).collect();
            assert_eq!(boards.len(), frames.len(), "{}: artboards of {page_ref}", path.display());
            for (id, frame) in boards.iter().zip(frames) {
                let Ok(reference) = image::open(out.join(format!("{id}.png"))) else { continue };
                let reference = reference.to_rgba8();
                let ours = figcraft_render::render_node(doc, frame, 1.0).unwrap();
                let (w, h) = (reference.width().min(ours.width()), reference.height().min(ours.height()));
                let ours_rgba = figcraft_render::to_rgba8(&ours);
                // Both on white, straight alpha.
                let on_white = |c: &[u8], i: usize| {
                    let a = f64::from(c[3]) / 255.0;
                    f64::from(c[i]) * a + 255.0 * (1.0 - a)
                };
                let mut bad = 0u64;
                for y in 0..h {
                    for x in 0..w {
                        let r = reference.get_pixel(x, y).0;
                        let at = ((y * ours.width() + x) * 4) as usize;
                        let Some(o) = ours_rgba.get(at..at + 4) else { continue };
                        if (0..3).any(|i| (on_white(&r, i) - on_white(o, i)).abs() > 40.0) {
                            bad += 1;
                        }
                    }
                }
                let share = bad as f64 * 100.0 / (f64::from(w) * f64::from(h)).max(1.0);
                let name = doc.node(frame).unwrap().name.clone();
                eprintln!("{share:6.2}%  {}  {name}", path.file_name().unwrap().to_string_lossy());
                worst.push((share, format!("{}: {name}", path.display())));
            }
        }
        let _ = std::fs::remove_dir_all(&out);
    }
    worst.sort_by(|a, b| b.0.total_cmp(&a.0));
    assert!(worst.first().is_none_or(|w| w.0 < 10.0), "{worst:?}");
}

/// Sketch draws Apple's fonts with the tracking their `trak` table gives at each size (the
/// platform does it on its own); the imported text carries it as letter spacing (macOS only).
#[test]
fn sketch_text_keeps_the_platform_tracking() {
    if !std::path::Path::new("/System/Library/Fonts/SFNS.ttf").exists() {
        return;
    }
    figcraft_text::fontdb::scan_system_fonts();
    let font = json!({"name": "SFUIText-Regular", "size": 13});
    let run = json!({"location": 0, "length": 2, "attributes": {"MSAttributedStringFontAttribute": {"attributes": font}}});
    let t = shape("text", "Label", [0.0, 0.0, 100.0, 20.0], json!({"attributedString": {"string": "Hi", "attributes": [run]}, "textBehaviour": 0}));
    let data = base64::engine::general_purpose::STANDARD.encode(sketch_with("64", &[("A", "Page")], &[t]));
    let mut s = Session::new();
    s.execute("file.open", &json!({"data": data, "name": "x.sketch"})).unwrap();
    let doc = s.doc().unwrap();
    let NodeKind::Text(td) = &doc.nodes().find(|n| n.name == "Label").unwrap().kind else { panic!("not text") };
    let ls = td.style.letter_spacing.resolve(13.0);
    assert!((ls - (-12.0 * 13.0 / 2048.0)).abs() < 1e-6, "{ls}");
    // A named style's optical size follows the size there: the text carries it.
    let f = figcraft_text::fontdb::find_face(&td.style.font_family, &td.style.font_style).unwrap();
    let named = f.axis("opsz").is_some() && f.instance(&td.style.font_style).is_some();
    assert_eq!(td.style.variations.get("opsz").copied(), named.then_some(13.0), "{:?}", td.style);
}

/// A text an override changed is measured again, and the stack around it re-flows: a hugging chip
/// grows to its new label.
#[test]
fn sketch_overridden_text_reflows_its_stack() {
    let font = json!({"name": "Helvetica", "size": 12});
    let run = json!({"location": 0, "length": 2, "attributes": {"MSAttributedStringFontAttribute": {"attributes": font}}});
    let label = shape(
        "text",
        "Label",
        [20.0, 4.0, 14.0, 16.0],
        json!({"attributedString": {"string": "Go", "attributes": [run]}, "horizontalSizing": 1, "verticalSizing": 1}),
    );
    let dot = shape("oval", "Dot", [8.0, 9.0, 6.0, 6.0], json!({"points": []}));
    let layout = json!({"_class": "MSImmutableFlexGroupLayout", "flexDirection": 0, "justifyContent": 0, "alignItems": 1, "allGuttersGap": 6, "stackingOrder": 0});
    let master = shape(
        "symbolMaster",
        "Chip",
        [0.0, 0.0, 44.0, 24.0],
        json!({"symbolID": "S", "groupBehavior": 1, "groupLayout": layout, "horizontalSizing": 1, "verticalSizing": 1,
            "leftPadding": 8, "rightPadding": 10, "topPadding": 4, "bottomPadding": 4, "layers": [label, dot]}),
    );
    let ov = json!([{"_class": "overrideValue", "overrideName": "Label_stringValue", "value": "A much longer label here"}]);
    let inst = shape(
        "symbolInstance",
        "Long",
        [0.0, 100.0, 160.0, 24.0],
        json!({"symbolID": "S", "overrideValues": ov, "horizontalSizing": 1, "verticalSizing": 1}),
    );
    let data = base64::engine::general_purpose::STANDARD.encode(sketch_with("2026.3.1", &[("A", "Page")], &[master, inst]));
    let mut s = Session::new();
    s.execute("file.open", &json!({"data": data, "name": "x.sketch"})).unwrap();
    let doc = s.doc().unwrap();
    let inst = doc.nodes().find(|n| n.name == "Long").unwrap().id;
    let label = doc.subtree(inst).into_iter().find(|id| doc.node(*id).is_some_and(|n| n.name == "Label")).unwrap();
    let dot = doc.subtree(inst).into_iter().find(|id| doc.node(*id).is_some_and(|n| n.name == "Dot")).unwrap();
    let (i, l, d) = (doc.world_bounds(inst).unwrap(), doc.world_bounds(label).unwrap(), doc.world_bounds(dot).unwrap());
    assert!(l.x1 - l.x0 > 60.0, "the label was measured: {l:?}");
    assert!((d.x0 - i.x0 - 8.0).abs() < 0.5, "the dot after the padding: {d:?} in {i:?}");
    assert!((l.x0 - d.x1 - 6.0).abs() < 0.5, "the label after the gap: {l:?}");
    assert!((i.x1 - l.x1 - 10.0).abs() < 0.5, "the chip hugs: {i:?} {l:?}");
}

/// An instance sized apart from its master lays its master's stack out at its own size: a wide
/// button keeps its label and icon together in the middle.
#[test]
fn sketch_resized_stack_instances_reflow() {
    let a = shape("rectangle", "A", [22.0, 12.0, 40.0, 20.0], json!({"points": []}));
    let b = shape("rectangle", "B", [70.0, 12.0, 20.0, 20.0], json!({"points": []}));
    let layout = json!({"_class": "MSImmutableFlexGroupLayout", "flexDirection": 0, "justifyContent": 1, "alignItems": 1, "allGuttersGap": 8, "stackingOrder": 0});
    let master = shape(
        "symbolMaster",
        "Button",
        [0.0, 0.0, 112.0, 44.0],
        json!({"symbolID": "S", "groupBehavior": 1, "groupLayout": layout, "horizontalSizing": 1, "verticalSizing": 1,
            "leftPadding": 22, "rightPadding": 22, "topPadding": 12, "bottomPadding": 12, "layers": [b, a]}),
    );
    let inst = shape(
        "symbolInstance",
        "Wide",
        [0.0, 100.0, 342.0, 44.0],
        json!({"symbolID": "S", "overrideValues": [], "horizontalSizing": 0, "verticalSizing": 1}),
    );
    let data = base64::engine::general_purpose::STANDARD.encode(sketch_with("2026.3.1", &[("A", "Page")], &[master, inst]));
    let mut s = Session::new();
    s.execute("file.open", &json!({"data": data, "name": "x.sketch"})).unwrap();
    let doc = s.doc().unwrap();
    let inst = doc.nodes().find(|n| n.name == "Wide").unwrap().id;
    let at = |name: &str| doc.world_bounds(doc.subtree(inst).into_iter().find(|id| doc.node(*id).is_some_and(|n| n.name == name)).unwrap()).unwrap();
    let (a, b) = (at("A"), at("B"));
    // 40 + 8 + 20 = 68 wide, centred in 342: from 137.
    assert!((a.x0 - 137.0).abs() < 0.5, "{a:?}");
    assert!((b.x0 - a.x1 - 8.0).abs() < 0.5, "{a:?} {b:?}");
    assert!((doc.world_bounds(inst).unwrap().x1 - 342.0).abs() < 1e-6);
}

/// Sketch's natural line: the font's ascent and descent each rounded to whole pixels, without its
/// line gap, the baseline at the rounded ascent; the classic Mac fonts get a fifth more, all of it
/// above the text.
#[test]
fn sketch_natural_line_rule() {
    use crate::cmd::file::sketch_line;
    // Helvetica Neue Medium (975 + 217 of 1000, a gap of 29 left out) at 17 px: 16.575 → 17 and
    // 3.689 → 4, a line of 21 with the baseline at 17. FigCraft puts the baseline at
    // (21 − 20.264) / 2 + 16.575 = 16.943, so the text moves down 0.057.
    let (line, down) = sketch_line(975.0, 217.0, 1000.0, "Helvetica Neue", 17.0);
    assert!((line - 21.0).abs() < 1e-9 && (down - 0.057).abs() < 1e-9, "{line} {down}");
    // Helvetica at 100 px: 77 + 23 and a fifth more, 120, all of it above: the baseline at 97
    // where FigCraft centres it at 87.
    let (line, down) = sketch_line(1577.0, 471.0, 2048.0, "helvetica", 100.0);
    assert!((line - 120.0).abs() < 1e-9 && (down - 10.0).abs() < 0.05, "{line} {down}");
    assert_eq!(sketch_line(0.0, 0.0, 0.0, "X", 12.0), (0.0, 0.0), "no metrics, no change");
    assert_eq!(sketch_line(900.0, 200.0, 1000.0, "X", f64::NAN), (0.0, 0.0));
}

/// Text without a fixed line height gets Sketch's natural line as a share of its size, in the
/// layer and in shared text styles.
#[test]
fn sketch_text_gets_sketchs_natural_line() {
    if !std::path::Path::new("/System/Library/Fonts/HelveticaNeue.ttc").exists() {
        return;
    }
    figcraft_text::fontdb::scan_system_fonts();
    let font = json!({"name": "HelveticaNeue", "size": 100});
    let run = json!({"location": 0, "length": 2, "attributes": {"MSAttributedStringFontAttribute": {"attributes": font}}});
    let t = shape("text", "Label", [0.0, 0.0, 200.0, 120.0], json!({"attributedString": {"string": "Hi", "attributes": [run]}, "textBehaviour": 0}));
    let data = base64::engine::general_purpose::STANDARD.encode(sketch_with("64", &[("A", "Page")], &[t]));
    let mut s = Session::new();
    s.execute("file.open", &json!({"data": data, "name": "x.sketch"})).unwrap();
    let doc = s.doc().unwrap();
    let NodeKind::Text(td) = &doc.nodes().find(|n| n.name == "Label").unwrap().kind else { panic!("not text") };
    // 95.2 → 95 and 21.3 → 21: 116 px, as a share of the size.
    let figcraft_doc::LineHeight::Percent(p) = td.style.line_height else { panic!("{:?}", td.style.line_height) };
    assert!((p - 116.0).abs() < 1e-9, "{p}");
}

/// A text an auto layout places isn't moved to Sketch's baseline (the next layout pass would take
/// the move back): laying the stack out again leaves it where the import put it.
#[test]
fn sketch_text_in_a_stack_stays_put() {
    if !std::path::Path::new("/System/Library/Fonts/Helvetica.ttc").exists() {
        return;
    }
    figcraft_text::fontdb::scan_system_fonts();
    let font = json!({"name": "Helvetica", "size": 40});
    let run = json!({"location": 0, "length": 2, "attributes": {"MSAttributedStringFontAttribute": {"attributes": font}}});
    let label = shape(
        "text",
        "Label",
        [10.0, 10.0, 50.0, 48.0],
        json!({"attributedString": {"string": "Hi", "attributes": [run]}, "horizontalSizing": 1, "verticalSizing": 1}),
    );
    let layout = json!({"_class": "MSImmutableFlexGroupLayout", "flexDirection": 1, "justifyContent": 0, "alignItems": 0, "allGuttersGap": 0, "stackingOrder": 0});
    let stack = shape(
        "group",
        "Stack",
        [0.0, 0.0, 200.0, 68.0],
        json!({"groupBehavior": 1, "groupLayout": layout, "leftPadding": 10, "topPadding": 10, "rightPadding": 10, "bottomPadding": 10, "layers": [label]}),
    );
    let data = base64::engine::general_purpose::STANDARD.encode(sketch_with("2026.3.1", &[("A", "Page")], &[stack]));
    let mut s = Session::new();
    s.execute("file.open", &json!({"data": data, "name": "x.sketch"})).unwrap();
    let mut doc = s.doc().unwrap().clone();
    let stack = doc.nodes().find(|n| n.name == "Stack").unwrap().id;
    let label = doc.nodes().find(|n| n.name == "Label").unwrap().id;
    let before = doc.world_bounds(label).unwrap();
    figcraft_layout::layout_frame(&mut doc, stack, &crate::measure::TextMeasure);
    let after = doc.world_bounds(label).unwrap();
    assert!((before.y0 - after.y0).abs() < 1e-6, "{before:?} → {after:?}");
}

/// Shared text styles get what their linked layers get on import: the installed family's name and
/// the platform's tracking (a layer and its style stay alike).
#[test]
fn sketch_shared_text_styles_match_their_layers() {
    if !std::path::Path::new("/System/Library/Fonts/SFNS.ttf").exists() {
        return;
    }
    figcraft_text::fontdb::scan_system_fonts();
    let attrs = json!({"MSAttributedStringFontAttribute": {"attributes": {"name": "SFUIText-Regular", "size": 13}}});
    let style = json!({"_class": "style", "textStyle": {"_class": "textStyle", "encodedAttributes": attrs.clone()}});
    let shared = json!({"_class": "sharedStyle", "do_objectID": "TS", "name": "Body", "value": style.clone()});
    let run = json!({"location": 0, "length": 2, "attributes": attrs});
    let mut linked = style;
    linked["sharedObjectID"] = json!("TS");
    let t = shape(
        "text",
        "Label",
        [0.0, 0.0, 100.0, 20.0],
        json!({"attributedString": {"string": "Hi", "attributes": [run]}, "textBehaviour": 0, "style": linked}),
    );
    let extra = json!({"layerTextStyles": {"_class": "sharedTextStyleContainer", "objects": [shared]}});
    let data = base64::engine::general_purpose::STANDARD.encode(sketch_with_doc("64", &[("A", "Page")], &[t], extra));
    let mut s = Session::new();
    s.execute("file.open", &json!({"data": data, "name": "x.sketch"})).unwrap();
    let doc = s.doc().unwrap();
    let NodeKind::Text(td) = &doc.nodes().find(|n| n.name == "Label").unwrap().kind else { panic!("not text") };
    let st = doc
        .styles
        .iter()
        .find_map(|st| match &st.kind {
            figcraft_doc::StyleKind::Text { style, .. } if st.name == "Body" => Some(style.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(st.font_family, td.style.font_family);
    assert_eq!(st.letter_spacing.resolve(13.0), td.style.letter_spacing.resolve(13.0), "{st:?}");
}

/// An auto-width text an override made longer grows from its aligned edge, as in Sketch's renders:
/// a left-aligned one keeps its left edge, a centred one its centre, a right-aligned one its right
/// edge.
#[test]
fn sketch_overridden_text_grows_from_its_aligned_edge() {
    let font = json!({"name": "Helvetica", "size": 12});
    let mut layers = Vec::new();
    for (i, align) in [0, 2, 1].into_iter().enumerate() {
        let run = json!({"location": 0, "length": 2, "attributes": {"MSAttributedStringFontAttribute": {"attributes": font},
            "paragraphStyle": {"_class": "paragraphStyle", "alignment": align}}});
        let label = shape(
            &format!("L{i}"),
            &format!("L{i}"),
            [70.0, 4.0, 14.0, 16.0],
            json!({"_class": "text", "attributedString": {"string": "Go", "attributes": [run]}, "horizontalSizing": 1, "verticalSizing": 1}),
        );
        let sid = format!("S{i}");
        layers.push(shape("symbolMaster", &format!("M{i}"), [0.0, 100.0 * i as f64, 154.0, 24.0], json!({"symbolID": sid, "layers": [label]})));
        let ov = json!([{"_class": "overrideValue", "overrideName": format!("L{i}_stringValue"), "value": "A much longer label"}]);
        layers.push(shape(
            "symbolInstance",
            &format!("I{i}"),
            [300.0, 100.0 * i as f64, 154.0, 24.0],
            json!({"symbolID": sid, "overrideValues": ov}),
        ));
    }
    let data = base64::engine::general_purpose::STANDARD.encode(sketch_with("2026.3.1", &[("A", "Page")], &layers));
    let mut s = Session::new();
    s.execute("file.open", &json!({"data": data, "name": "x.sketch"})).unwrap();
    let doc = s.doc().unwrap();
    let bounds = |i: usize| {
        let inst = doc.nodes().find(|n| n.name == format!("I{i}")).unwrap();
        let label = doc.subtree(inst.id).into_iter().find(|id| doc.node(*id).is_some_and(|n| n.name == format!("L{i}"))).unwrap();
        let (b, l) = (doc.world_bounds(inst.id).unwrap(), doc.world_bounds(label).unwrap());
        assert!(l.x1 - l.x0 > 40.0, "the label was measured: {l:?}");
        (l.x0 - b.x0, l.x1 - b.x0)
    };
    let (left, centre, right) = (bounds(0), bounds(1), bounds(2));
    assert!((left.0 - 70.0).abs() < 0.5, "{left:?}");
    assert!(((centre.0 + centre.1) / 2.0 - 77.0).abs() < 0.5, "{centre:?}");
    assert!((right.1 - 84.0).abs() < 0.5, "{right:?}");
}

/// A layer two instances deep is linked to its main layer wherever the instances stand: one deep in
/// groups is not taken for changed because the main it comes from, on top of the page, was linked later.
#[test]
fn sketch_nested_instances_are_linked_however_deep_they_stand() {
    let dot = shape("rectangle", "Dot", [0.0, 0.0, 10.0, 10.0], json!({"points": []}));
    let icon = shape("symbolMaster", "Icon", [0.0, 0.0, 10.0, 10.0], json!({"symbolID": "I", "layers": [dot]}));
    let nested = shape("symbolInstance", "Nested", [5.0, 5.0, 10.0, 10.0], json!({"symbolID": "I", "overrideValues": []}));
    let card = shape("symbolMaster", "Card", [0.0, 100.0, 20.0, 20.0], json!({"symbolID": "C", "layers": [nested]}));
    let mut deep = shape("symbolInstance", "Deep", [0.0, 0.0, 20.0, 20.0], json!({"symbolID": "C", "overrideValues": []}));
    for name in ["G1", "G2", "G3"] {
        deep = shape("group", name, [0.0, 200.0, 20.0, 20.0], json!({"layers": [deep]}));
    }
    let data = base64::engine::general_purpose::STANDARD.encode(sketch_with("64", &[("A", "Page")], &[icon, card, deep]));
    let mut s = Session::new();
    s.execute("file.open", &json!({"data": data, "name": "x.sketch"})).unwrap();
    let doc = s.doc().unwrap();
    let dot_in = |root: &str| {
        let root = doc.nodes().find(|n| n.name == root).unwrap().id;
        doc.subtree(root).into_iter().filter_map(|id| doc.node(id)).find(|n| n.name == "Dot").unwrap()
    };
    let (deep, card) = (dot_in("Deep"), dot_in("Card"));
    assert_eq!(deep.source, Some(card.id));
    assert!(deep.overrides.is_empty(), "{:?}", deep.overrides);
}
