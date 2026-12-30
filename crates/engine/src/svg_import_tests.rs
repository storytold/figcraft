//! SVG through the file commands: imported centred where it's pasted, with warnings for what it
//! left out, opened with them, undone in one step; clipboard text recognised as SVG.

use base64::Engine as _;
use serde_json::json;

use crate::Session;
use crate::params::id_of;

const SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><filter id="noise"><feTurbulence baseFrequency="0.1"/></filter><rect id="Card" width="40" height="20" rx="4" fill="#3366cc"/><circle cx="10" cy="10" r="5" filter="url(#noise)"/></svg>"##;

fn data(svg: &str) -> String {
    base64::engine::general_purpose::STANDARD.encode(svg)
}

#[test]
fn imported_svg_is_editable_centred_and_reports_what_it_left_out() {
    let mut s = Session::new();
    let r = s.execute("file.import", &json!({"data": data(SVG), "name": "Pasted SVG.svg", "x": 100, "y": 50, "center": true})).unwrap();
    let id = id_of(&r["id"]).unwrap();
    assert_eq!(s.selection(), [id]);
    let doc = s.doc().unwrap();
    let frame = doc.node(id).unwrap();
    assert_eq!((frame.name.as_str(), frame.width, frame.height), ("Pasted SVG", 40.0, 20.0));
    let o = doc.world_transform(id).translation();
    assert_eq!((o.x, o.y), (80.0, 40.0), "centred on the point");
    let card = doc.subtree(id).into_iter().filter_map(|i| doc.node(i)).find(|n| n.name == "Card").unwrap();
    assert_eq!((card.kind.type_name(), card.corners.radii[0]), ("RECTANGLE", 4.0));
    assert!(r["warnings"][0].as_str().is_some_and(|w| w.contains("noise")), "{r}");
    // Top-left at the point without `center`; one undo takes it away.
    let r = s.execute("file.import", &json!({"data": data(SVG), "name": "x.svg", "x": 100, "y": 50})).unwrap();
    let id2 = id_of(&r["id"]).unwrap();
    assert_eq!(s.doc().unwrap().world_transform(id2).translation().x, 100.0);
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(s.doc().unwrap().node(id2).is_none());
    // Not SVG: an error, nothing added.
    let before = s.doc().unwrap().node_count();
    assert!(s.execute("file.import", &json!({"data": data("<svg"), "name": "bad.svg"})).is_err());
    assert_eq!(s.doc().unwrap().node_count(), before);
}

#[test]
fn opened_svg_lists_its_warnings() {
    let dir = std::env::temp_dir().join(format!("figcraft-svg-open-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("icon.svg");
    std::fs::write(&path, SVG).unwrap();
    let mut s = Session::new();
    let r = s.execute("file.open", &json!({"path": path.to_string_lossy()})).unwrap();
    assert!(r["warnings"].as_array().is_some_and(|w| w.len() == 1), "{r}");
    assert!(r.get("repairs").is_none(), "{r}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn clipboard_text_is_recognised_as_svg() {
    for yes in [
        "<svg/>",
        "  \n<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>",
        "\u{feff}<?xml version=\"1.0\"?>\n<!-- Generator: x -->\n<!DOCTYPE svg PUBLIC \"-//W3C//DTD SVG 1.1//EN\" \"x.dtd\">\n<svg>",
    ] {
        assert!(crate::looks_like_svg(yes), "{yes}");
    }
    for no in ["", "svg", "<html><svg/></html>", "<?xml version=\"1.0\"?><note/>", "<!-- unclosed", "Hello <svg>"] {
        assert!(!crate::looks_like_svg(no), "{no}");
    }
}

const DRAWING: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><path d="M0 0 L40 10 L0 20 Z" fill="#000"/><path d="M2 18 L38 18" stroke="#000" stroke-width="2"/><text x="4" y="12" font-family="Inter" font-size="8">Hi</text><g><rect x="20" y="5" width="10" height="10" fill="red"/><rect x="32" y="5" width="4" height="4" fill="red"/></g></svg>"##;

/// The frame of `DRAWING`, imported.
fn import_drawing(s: &mut Session) -> figcraft_doc::NodeId {
    id_of(&s.execute("file.import", &json!({"data": data(DRAWING), "name": "icon.svg"})).unwrap()["id"]).unwrap()
}

/// Stroke weights and font sizes in the frame, in layer order.
fn lengths(s: &Session, id: figcraft_doc::NodeId) -> (Vec<f64>, Vec<f64>) {
    let doc = s.doc().unwrap();
    let nodes: Vec<_> = doc.subtree(id).into_iter().skip(1).filter_map(|i| doc.node(i)).collect();
    let strokes = nodes.iter().filter(|n| !n.strokes.is_empty()).map(|n| n.stroke.weight).collect();
    let fonts = nodes.iter().filter_map(|n| if let figcraft_doc::NodeKind::Text(t) = &n.kind { Some(t.style.font_size) } else { None }).collect();
    (strokes, fonts)
}

#[test]
fn resizing_an_imported_svg_scales_its_drawing() {
    let mut s = Session::new();
    let id = import_drawing(&mut s);
    let bounds = |s: &Session| {
        let doc = s.doc().unwrap();
        let text = |c: &figcraft_doc::NodeId| doc.node(*c).is_some_and(|n| matches!(n.kind, figcraft_doc::NodeKind::Text(_)));
        doc.node(id).unwrap().children.iter().map(|c| (text(c), doc.world_bounds(*c).unwrap())).collect::<Vec<_>>()
    };
    let before = bounds(&s);
    let kept = lengths(&s, id);
    // Text layers need the font installed (the bundled fonts carry it).
    let has_text = figcraft_text::fontdb::find_face("Inter", "Regular").is_some();
    assert!(!kept.0.is_empty() && kept.1.len() == usize::from(has_text), "the drawing's stroke and text: {kept:?}");
    s.execute("node.set", &json!({"ids": [id], "props": {"width": 80, "height": 60}})).unwrap();
    let frame = s.doc().unwrap().world_bounds(id).unwrap();
    let origin = frame.origin();
    for ((text, a), (_, b)) in before.iter().zip(bounds(&s)) {
        if *text {
            // An auto-sized text fits its box to its text again, so it moves with the frame.
            assert!(b.x0 - origin.x > (a.x0 - origin.x) * 1.9 && b.y0 - origin.y > (a.y0 - origin.y) * 2.9, "{a:?} → {b:?}");
        } else {
            // The stroked line is a horizontal path, with no height to scale.
            assert!(b.width() > a.width() * 1.9 && (a.height() < 1e-6 || b.height() > a.height() * 2.9), "{a:?} → {b:?}");
        }
        assert!(frame.contains(b.origin()) && b.x1 <= frame.x1 + 1e-6 && b.y1 <= frame.y1 + 1e-6, "{b:?} outside {frame:?}");
    }
    // Scale constraints scale layers' boxes, as in the reference app; their stroke weights and font
    // sizes stay as set.
    assert_eq!(lengths(&s, id), kept);
}

#[test]
fn scaling_an_imported_svg_scales_its_strokes_and_text() {
    let mut s = Session::new();
    let id = import_drawing(&mut s);
    let (strokes, fonts) = lengths(&s, id);
    s.execute("transform.scale", &json!({"ids": [id], "factor": 2})).unwrap();
    let (strokes2, fonts2) = lengths(&s, id);
    for (a, b) in strokes.iter().zip(&strokes2).chain(fonts.iter().zip(&fonts2)) {
        assert!(*b > a * 1.99, "{a} → {b}");
    }
}

#[test]
fn refresh_linked_svg_matches_ids_and_keeps_local_edits_across_saves() {
    let source = |x, colour: &str, width, second: &str| {
        data(&format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50">
        <rect id="badge" x="{x}" width="{width}" height="12" fill="{colour}"/>
        <rect id="{second}" x="60" width="15" height="15" fill="{colour}"/></svg>"#
        ))
    };
    let mut s = Session::new();
    let result = s.execute("file.import", &json!({"data":source(4,"red",20,"dot"),"name":"art.svg","linkSvg":true,"x":90})).unwrap();
    let frame = id_of(&result["id"]).unwrap();
    let children = s.doc().unwrap().get(frame).unwrap().children.clone();
    let (a, b) = (children[0], children[1]);
    s.execute("node.set", &json!({"ids":[a],"props":{"x":14,"name":"Custom"}})).unwrap();
    s.execute("fill.set", &json!({"ids":[a],"paint":{"type":"solid","color":"#00ff00"}})).unwrap();
    let bytes = figcraft_format::save_bytes(s.doc().unwrap(), None).unwrap();
    let mut s = Session::with_document(figcraft_format::load_bytes(&bytes).unwrap().0);
    let before = s.doc().unwrap().get(a).unwrap().clone();
    let other = s.doc().unwrap().get(b).unwrap().fills.clone();
    let update = |colour: &str, second: &str| json!({"data":source(8,colour,30,second),"name":"art.svg","updateSvg":frame});
    let result = s.execute("file.import", &update("blue", "dot")).unwrap();
    assert_eq!(id_of(&result["id"]), Some(frame));
    let doc = s.doc().unwrap();
    let now = doc.get(a).unwrap();
    assert_eq!((&now.name, now.transform, &now.fills), (&before.name, before.transform, &before.fills));
    assert!(now.width > before.width);
    assert_ne!(doc.get(b).unwrap().fills, other);
    assert_eq!(doc.get(frame).unwrap().children, children);
    let updated = doc.clone();
    assert!(s.execute("file.import", &update("black", "missing")).is_err());
    assert_eq!(s.doc().unwrap(), &updated, "a mismatched source leaves no partial update");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc().unwrap().get(a).unwrap(), &before);
    assert_eq!(s.doc().unwrap().get(b).unwrap().fills, other);
}

#[test]
fn refresh_matches_original_svg_ids_even_when_their_display_names_collide() {
    // Two distinct ids decode to the same layer name. Reverse their order in the update.
    let drawing = |first: &str, second: &str| {
        data(&format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50">
        <rect id="{first}" width="10" height="8"/><rect id="{second}" width="30" height="6"/></svg>"#
        ))
    };
    let mut s = Session::new();
    let result = s.execute("file.import", &json!({"data": drawing("A_x42_", "AB"), "name":"icon.svg", "linkSvg":true})).unwrap();
    let frame = id_of(&result["id"]).unwrap();
    let children = s.doc().unwrap().get(frame).unwrap().children.clone();
    let doc = s.doc().unwrap();
    assert_eq!(doc.get(children[0]).unwrap().name, doc.get(children[1]).unwrap().name);
    let widths = |s: &Session| children.iter().map(|&id| s.doc().unwrap().get(id).unwrap().width).collect::<Vec<_>>();
    let mut reversed = widths(&s);
    reversed.reverse();
    s.execute("file.import", &json!({"data":drawing("AB", "A_x42_"),"name":"icon.svg","updateSvg":frame})).unwrap();
    assert_eq!(widths(&s), reversed);
    let before = s.doc().unwrap().clone();
    assert!(s.execute("file.import", &json!({"data":drawing("AB",""),"name":"icon.svg","linkSvg":true})).is_err());
    assert_eq!(s.doc().unwrap(), &before);
}
