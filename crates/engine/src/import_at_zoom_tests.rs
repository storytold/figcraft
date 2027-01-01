//! `pref.importAssetsAtZoom` (#4286): an imported image or SVG takes its own size on the screen, at
//! any zoom.

use base64::Engine as _;
use serde_json::{Value, json};

use crate::{Session, params::id_of};
use figcraft_color::PaintKind;
use figcraft_doc::NodeKind;
use figcraft_geom::Shape as _;

const SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="40"><rect x="10" y="10" width="50" height="20" fill="none" stroke="#000" stroke-width="2"/></svg>"##;

fn file(name: &str) -> Value {
    sized_file(name, (100, 40))
}

fn sized_file(name: &str, (w, h): (u32, u32)) -> Value {
    let bytes = if name.ends_with("svg") {
        SVG.replace("width=\"100\" height=\"40\"", &format!("width=\"{w}\" height=\"{h}\"")).into_bytes()
    } else {
        let mut out = std::io::Cursor::new(Vec::new());
        image::RgbaImage::new(w, h).write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    };
    json!({"name": name, "data": base64::engine::general_purpose::STANDARD.encode(bytes), "x": 30, "y": 60})
}

fn session(on: bool, zoom: f64) -> Session {
    let mut s = Session::new();
    s.execute("pref.importAssetsAtZoom", &json!({"on": on})).unwrap();
    s.ds_mut().unwrap().view.zoom = zoom;
    s
}

fn with(mut p: Value, key: &str, value: Value) -> Value {
    p[key] = value;
    p
}

/// Position and size of the layer that importing `p` adds.
fn placed(s: &mut Session, p: &Value) -> (f64, f64, f64, f64) {
    let id = id_of(&s.execute("file.import", p).unwrap()["id"]).unwrap();
    let b = s.doc().unwrap().world_bounds(id).unwrap();
    (b.x0, b.y0, b.width(), b.height())
}

#[test]
fn an_import_keeps_its_size_on_the_screen_when_the_preference_is_on() {
    for name in ["photo.png", "mark.svg"] {
        for zoom in [0.25, 1.0, 4.0] {
            assert_eq!(placed(&mut session(false, zoom), &file(name)), (30.0, 60.0, 100.0, 40.0), "{name}, off, at {zoom}");
            let on = placed(&mut session(true, zoom), &file(name));
            assert_eq!(on, (30.0, 60.0, 100.0 / zoom, 40.0 / zoom), "{name}, on, at {zoom}");
        }
    }
}

#[test]
fn an_import_larger_than_the_view_is_scaled_down_to_fit_in_it() {
    for name in ["photo.png", "mark.svg"] {
        for (w, h) in [(3000, 500), (500, 3000)] {
            for zoom in [0.25, 1.0, 4.0] {
                let case = format!("{name}, {w} x {h}, at {zoom}");
                let file = sized_file(name, (w, h));
                let (own_w, own_h) = (f64::from(w), f64::from(h));
                let off = placed(&mut session(false, zoom), &file);
                assert_eq!((off.2, off.3), (own_w, own_h), "{case}, off");

                let mut s = session(true, zoom);
                let on = placed(&mut s, &file);
                let (view, shown) = (&s.ds().unwrap().view, (on.2 * zoom, on.3 * zoom));
                assert!(shown.0 < view.vw && shown.1 < view.vh, "{case}: {shown:?} on the screen");
                assert!(shown.0 > view.vw / 2.0 || shown.1 > view.vh / 2.0, "{case}: {shown:?} on the screen");
                assert!((on.2 / on.3 - own_w / own_h).abs() < 1e-6, "{case}: {on:?}");
                // Each of several images has the same limit.
                if name == "photo.png" {
                    let one = json!({"name": name, "data": file["data"]});
                    let ids = s.execute("file.import", &json!({"files": [one, one]})).unwrap()["ids"].clone();
                    let doc = s.doc().unwrap();
                    let widths: Vec<_> = ids.as_array().unwrap().iter().map(|id| doc.get(id_of(id).unwrap()).unwrap().width).collect();
                    assert!(widths.len() == 2 && widths.iter().all(|w| (w - on.2).abs() < 1e-6), "{case}: {widths:?}");
                }
            }
        }
    }
}

/// How far the middle of the layers `file.import` adds is from `at`, in the steps an import is placed by: units, or
/// screen points where it is scaled down.
fn off_centre(s: &mut Session, p: &Value, at: (f64, f64)) -> f64 {
    let out = s.execute("file.import", p).unwrap();
    let ids = out["ids"].as_array().cloned().unwrap_or_else(|| vec![out["id"].clone()]);
    let doc = s.doc().unwrap();
    let all = ids.iter().map(|id| doc.world_bounds(id_of(id).unwrap()).unwrap()).reduce(|a, b| a.union(b)).unwrap();
    let step = if s.prefs.import_assets_at_zoom { s.ds().unwrap().view.zoom.max(1.0) } else { 1.0 };
    all.center().distance(at.into()) * step
}

#[test]
fn an_import_is_centred_on_its_point_or_in_the_view() {
    // Odd sizes, whose middle is between two units.
    let without_place = |name: &str| json!({"name": name, "data": sized_file(name, (101, 43))["data"]});
    let png = without_place("photo.png");
    let several = json!({"files": [png, png, png]});
    for on in [false, true] {
        for zoom in [0.25, 1.0, 4.0] {
            for p in [without_place("photo.png"), without_place("mark.svg"), with(png.clone(), "width", json!(30)), several.clone()] {
                let mut s = session(on, zoom);
                let view = &mut s.ds_mut().unwrap().view;
                (view.cx, view.cy) = (700.0, -300.0);
                let case = format!("{} at {zoom}, scaled: {on}", p.to_string().chars().take(20).collect::<String>());
                assert!(off_centre(&mut s, &p, (700.0, -300.0)) < 1.0, "{case}: in the middle of the view");
                let at = with(with(with(p, "x", json!(40)), "y", json!(60)), "center", json!(true));
                assert!(off_centre(&mut s, &at, (40.0, 60.0)) < 1.0, "{case}: on its point");
            }
        }
    }
    // An image that fills a layer leaves the layer where it is, and a dragged one takes the drag's box.
    let mut s = session(true, 1.0);
    let dragged = with(with(png.clone(), "drag", json!([101, 43])), "center", json!(true));
    let (x, y, w, h) = placed(&mut s, &with(with(dragged, "x", json!(0)), "y", json!(0)));
    assert_eq!((x, y, w.round(), h.round()), (0.0, 0.0, 101.0, 43.0));
    let rect = s.execute("shape.rectangle", &json!({"x": 300, "y": 200, "width": 10, "height": 10})).unwrap()["id"].clone();
    assert_eq!(placed(&mut s, &with(png, "target", rect)), (300.0, 200.0, 10.0, 10.0));
}

#[test]
fn a_scaled_svg_scales_its_artwork_and_stays_centred() {
    for as_group in [false, true] {
        let mut s = session(true, 0.5);
        s.execute("pref.importAssetsAsGroups", &json!({"on": as_group})).unwrap();
        let id = id_of(&s.execute("file.import", &with(file("mark.svg"), "center", json!(true))).unwrap()["id"]).unwrap();
        let doc = s.doc().unwrap();
        let art = doc.node(doc.get(id).unwrap().children[0]).unwrap();
        assert_eq!((art.width, art.height, art.stroke.weight), (100.0, 40.0, 4.0), "as a group: {as_group}");
        // The frame is 200 x 80 around 30, 60, and the artwork 20 inside it.
        let b = doc.world_bounds(art.id).unwrap();
        assert_eq!((b.x0, b.y0), (-50.0, 40.0), "as a group: {as_group}");
    }
}

#[test]
fn a_given_size_wins_and_several_images_scale_side_by_side() {
    let mut s = session(true, 0.5);
    let png = file("photo.png");
    assert_eq!(placed(&mut s, &with(png.clone(), "width", json!(50))).2, 50.0);
    assert_eq!(placed(&mut s, &with(png.clone(), "drag", json!([130, 100]))).2, 100.0);
    assert_eq!(s.execute("image.place", &json!({"data": png["data"]})).unwrap()["width"], json!(100.0));

    let one = json!({"name": "photo.png", "data": png["data"]});
    let ids = s.execute("file.import", &json!({"files": [one, one], "x": 0, "y": 0})).unwrap()["ids"].clone();
    let doc = s.doc().unwrap();
    let boxes: Vec<_> = ids.as_array().unwrap().iter().map(|id| doc.world_bounds(id_of(id).unwrap()).unwrap()).collect();
    assert!(boxes.iter().all(|b| b.width() == 200.0), "{boxes:?}");
    assert!(boxes[1].x0 - boxes[0].x1 > 30.0, "the space between them scales too: {boxes:?}");
}

#[test]
fn an_svg_pasted_to_replace_a_layer_scales_too() {
    let mut s = session(true, 0.5);
    let rect = s.execute("shape.rectangle", &json!({"width": 10, "height": 10})).unwrap()["id"].clone();
    let ids = s.execute("edit.pasteReplace", &json!({"svg": SVG, "ids": [rect]})).unwrap()["ids"].clone();
    let b = s.doc().unwrap().world_bounds(id_of(&ids[0]).unwrap()).unwrap();
    assert_eq!((b.width(), b.height()), (200.0, 80.0));
}

#[test]
fn a_centred_svg_stays_in_the_middle_at_the_deepest_zoom() {
    let zoom = 128.0;
    let mut s = session(true, zoom);
    let at = with(with(with(file("mark.svg"), "center", json!(true)), "x", json!(0.5)), "y", json!(0.5));
    let (x, y, w, h) = placed(&mut s, &at);
    let off = ((x + w / 2.0 - 0.5) * zoom, (y + h / 2.0 - 0.5) * zoom);
    assert!(off.0.abs() < 1.0 && off.1.abs() < 1.0, "off by {off:?} on the screen");
}

const TEXT: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="40">
    <pattern id="p" patternUnits="userSpaceOnUse" width="4" height="4"><rect width="2" height="4" fill="#f00"/></pattern>
    <text x="10" y="20" font-size="12" text-decoration="underline"><tspan fill="#000">Plain</tspan><tspan fill="url(#p)">Dots</tspan></text></svg>"##;

/// The text of `TEXT`, at `size`, on the screen at `zoom`: the size of its glyphs, the length and thickness of its
/// underline, the scale of its pattern, and where its glyphs start in the import.
fn text_on_the_screen(zoom: f64, size: f64, replaces: bool) -> ([f64; 5], figcraft_geom::Vec2) {
    let mut s = session(true, zoom);
    let text = TEXT.replace("font-size=\"12\"", &format!("font-size=\"{size}\""));
    if replaces {
        let rect = s.execute("shape.rectangle", &json!({"width": 10, "height": 10})).unwrap()["id"].clone();
        s.execute("edit.pasteReplace", &json!({"svg": text, "ids": [rect]})).unwrap();
    } else {
        let data = base64::engine::general_purpose::STANDARD.encode(text);
        s.execute("file.import", &json!({"name": "text.svg", "data": data})).unwrap();
    }
    let doc = s.doc().unwrap();
    let node = doc.nodes().find(|n| n.kind.text().is_some()).expect("text").clone();
    let (layout, top) = figcraft_text::layout_node(&node).unwrap();
    let ink = layout.glyphs.iter().map(|g| g.path().bounding_box()).reduce(|a, b| a.union(b)).unwrap_or_default();
    let underline = layout.decorations.iter().map(|d| d.path().bounding_box()).reduce(|a, b| a.union(b)).unwrap_or_default();
    let runs = &node.kind.text().unwrap().runs;
    let tiled = node.fills.iter().chain(runs.iter().filter_map(|r| r.style.fills.as_ref()).flatten());
    let scale = tiled.filter_map(|p| if let PaintKind::Image(i) = &p.kind { Some(i.scale) } else { None }).next_back().expect("a tiled span");
    let start = doc.world_transform(node.id) * (ink.origin() + (0.0, top)) - doc.world_transform(node.parent.unwrap()).translation().to_point();
    ([ink.width(), ink.height(), underline.width(), underline.height(), scale].map(|v| v * zoom), start * zoom)
}

/// Text far smaller than a canvas unit, or larger than any size to type in, keeps its glyphs, underline and pattern in proportion.
#[test]
fn imported_text_looks_the_same_at_every_zoom() {
    for (size, zoom) in [(12.0, 0.5), (12.0, 8.0), (12.0, 10.0), (24.0, 20.0), (12.0, 64.0), (12.0, 128.0), (200.0, 0.02)] {
        for replaces in [false, true] {
            let (expected, place) = text_on_the_screen(1.0, size, replaces);
            let (shown, at) = text_on_the_screen(zoom, size, replaces);
            let case = format!("size {size} at {zoom}, replacing {replaces}");
            let same = shown.iter().zip(expected).all(|(a, b)| (a - b).abs() <= 0.02 * b);
            assert!(same, "{case}: {shown:?}, at 100% {expected:?}");
            assert!((at - place).hypot() < 1.0, "{case}: starts at {at:?}, at 100% {place:?}");
        }
    }
}

/// A gradient on imported text runs over the same place on the screen, although the text's box ends on a whole unit.
#[test]
fn a_gradient_on_imported_text_stays_where_it_was() {
    const SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="40">
        <linearGradient id="g"><stop stop-color="#f00"/><stop offset="1" stop-color="#00f"/></linearGradient>
        <text x="10" y="20" font-size="12" fill="url(#g)">Logo</text></svg>"##;
    // The gradient's ends on the screen at `zoom`, from the import's corner.
    let ends = |zoom: f64| {
        let mut s = session(true, zoom);
        let data = base64::engine::general_purpose::STANDARD.encode(SVG);
        s.execute("file.import", &json!({"name": "logo.svg", "data": data})).unwrap();
        let doc = s.doc().unwrap();
        let node = doc.nodes().find(|n| n.kind.text().is_some()).expect("text");
        let NodeKind::Text(text) = &node.kind else { panic!("text") };
        let fills = node.fills.iter().chain(text.runs.iter().filter_map(|r| r.style.fills.as_ref()).flatten());
        let gradient = fills.filter_map(|p| if let PaintKind::Gradient(g) = &p.kind { Some(g) } else { None }).next().expect("a gradient");
        let corner = doc.world_transform(node.parent.unwrap()).translation().to_point();
        [gradient.from, gradient.to].map(|(x, y)| {
            let at = doc.world_transform(node.id) * figcraft_geom::Point::new(x * node.width, y * node.height);
            (at - corner) * zoom
        })
    };
    let expected = ends(1.0);
    assert!((expected[1] - expected[0]).hypot() > 20.0, "over the text: {expected:?}");
    for zoom in [0.5, 8.0, 16.0, 32.0, 128.0] {
        let shown = ends(zoom);
        assert!(shown.iter().zip(expected).all(|(a, b)| (*a - b).hypot() < 1.0), "at {zoom}: {shown:?}, at 100% {expected:?}");
    }
}
