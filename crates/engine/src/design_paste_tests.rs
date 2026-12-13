//! Paste of layers copied from another design app: the clipboard's design data (a `.fig` canvas in
//! its HTML) read through the `.fig` import and pasted as Paste pastes our own layers.

use base64::Engine as _;
use serde_json::json;

use super::{NodeId, Session, Value, params};
use crate::cmd::edit::{CLIP_CLOSE, CLIP_OPEN, design_clipboard_buffer};

const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;

fn id(v: &Value) -> NodeId {
    params::id_of(&v["id"]).unwrap()
}

fn copied_file() -> Vec<u8> {
    let mut s = Session::new();
    let frame = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 200, "height": 100, "name": "Card"})).unwrap());
    s.execute("node.create", &json!({"type": "rectangle", "x": 10, "y": 10, "width": 40, "height": 20, "parent": frame, "name": "Badge"})).unwrap();
    s.execute("node.create", &json!({"type": "ellipse", "x": 300, "y": 0, "width": 50, "height": 50, "name": "Dot"})).unwrap();
    let r = s.execute("file.export", &json!({"format": "fig"})).unwrap();
    B64.decode(r["data"].as_str().unwrap()).unwrap()
}

fn clipboard_html(buffer: &[u8]) -> String {
    let mut wrapped = B64.encode(buffer);
    wrapped.insert(8, '\n');
    format!(r#"<meta charset="utf-8"><span data-buffer="<!--{CLIP_OPEN}{wrapped}{CLIP_CLOSE}-->"></span>"#)
}

fn names(s: &Session, ids: &[NodeId]) -> Vec<String> {
    let doc = s.doc().unwrap();
    ids.iter().map(|i| doc.node(*i).unwrap().name.clone()).collect()
}

#[test]
fn buffer_is_found_in_the_html() {
    let file = copied_file();
    assert_eq!(design_clipboard_buffer(&clipboard_html(&file)), Some(file));
    assert_eq!(design_clipboard_buffer("<p>plain</p>"), None);
    assert_eq!(design_clipboard_buffer(&format!("{CLIP_OPEN}not base64!{CLIP_CLOSE}")), None);
    assert_eq!(design_clipboard_buffer(&format!("{CLIP_OPEN}{}{CLIP_CLOSE}", B64.encode(b"hello"))), None);
    assert_eq!(design_clipboard_buffer(&format!("{CLIP_OPEN}ZmlnLQ")), None);
    // Web text that only mentions the markers holds no design data.
    assert_eq!(design_clipboard_buffer(&format!("<p>see {CLIP_OPEN} and {CLIP_CLOSE} in the docs</p>")), None);
}

#[test]
fn oversized_design_data_is_refused_before_decoding() {
    // Just past the cap (256 MB of data, as base64), made of valid base64 characters.
    let big = "A".repeat((256 * 1024 * 1024usize).div_ceil(3) * 4 + 4);
    assert_eq!(design_clipboard_buffer(&format!("{CLIP_OPEN}{big}{CLIP_CLOSE}")), None);
    let mut s = Session::new();
    let e = s.execute("edit.pasteDesignLayers", &json!({ "data": big })).unwrap_err();
    assert!(e.to_string().contains("256 MB"), "{e}");
    assert!(s.clipboard.nodes.is_empty());
}

#[test]
fn layers_paste_into_the_page_and_undo() {
    let mut s = Session::new();
    let page = s.page().unwrap();
    let r = s.execute("edit.pasteDesignLayers", &json!({"html": clipboard_html(&copied_file())})).unwrap();
    let ids: Vec<NodeId> = r["ids"].as_array().unwrap().iter().map(|v| params::id_of(v).unwrap()).collect();
    assert_eq!(names(&s, &ids), ["Card", "Dot"]);
    assert_eq!(s.selection(), ids);
    let doc = s.doc().unwrap();
    assert!(ids.iter().all(|i| doc.node(*i).unwrap().parent == Some(page)));
    let card = doc.node(ids[0]).unwrap();
    assert_eq!(names(&s, &card.children), ["Badge"]);
    assert_eq!((card.width, card.height), (200.0, 100.0));
    assert!(s.undo().unwrap());
    assert!(ids.iter().all(|i| !s.doc().unwrap().contains(*i)));
}

/// Layers copied with a fill bound to a variable the copy doesn't bring along paste unbound, in
/// the colour they showed (#2524), rather than bound to a variable that isn't in the file.
#[test]
fn bindings_to_variables_the_file_lacks_paste_as_their_values() {
    let mut src = Session::new();
    let r = id(&src.execute("node.create", &json!({"type": "rectangle", "x": 0, "y": 0, "width": 40, "height": 20, "name": "Swatch"})).unwrap());
    src.execute("variable.createCollection", &json!({"name": "Tokens"})).unwrap();
    src.execute("variable.create", &json!({"collection": "Tokens", "name": "Brand", "type": "color", "value": "#3366FF"})).unwrap();
    src.execute("variable.bind", &json!({"ids": [r], "field": "fill", "variable": "Brand"})).unwrap();
    let file = B64.decode(src.execute("file.export", &json!({"format": "fig"})).unwrap()["data"].as_str().unwrap()).unwrap();
    let mut s = Session::new();
    let out = s.execute("edit.pasteDesignLayers", &json!({"html": clipboard_html(&file)})).unwrap();
    let copied = s.clipboard.nodes[0].1[0].clone();
    assert!(!copied.bound.is_empty(), "the copy is bound");
    let doc = s.doc().unwrap();
    let pasted = doc.node(params::id_of(&out["ids"][0]).unwrap()).unwrap();
    assert!(copied.bound.values().all(|v| doc.variables.get_by_id(v).is_none()), "the file hasn't the variable");
    assert!(pasted.bound.is_empty(), "no binding to a variable the file hasn't: {:?}", pasted.bound);
    assert_eq!(pasted.fills, copied.fills, "the colour it showed");
}

#[test]
fn a_second_paste_repeats_the_copied_layers() {
    let mut s = Session::new();
    // `data` may be wrapped and unpadded, like the HTML's base64.
    let mut data = B64.encode(copied_file()).trim_end_matches('=').to_string();
    data.insert(8, '\n');
    s.execute("edit.pasteDesignLayers", &json!({ "data": data })).unwrap();
    let r = s.execute("edit.paste", &json!({})).unwrap();
    let ids: Vec<NodeId> = r["ids"].as_array().unwrap().iter().map(|v| params::id_of(v).unwrap()).collect();
    assert_eq!(names(&s, &ids), ["Card", "Dot"]);
}

#[test]
fn pastes_into_the_selected_frame() {
    let mut s = Session::new();
    let host = id(&s.execute("frame.create", &json!({"x": 1000, "y": 0, "width": 800, "height": 600})).unwrap());
    s.execute("select.set", &json!({"ids": [host]})).unwrap();
    let r = s.execute("edit.pasteDesignLayers", &json!({"html": clipboard_html(&copied_file())})).unwrap();
    let first = params::id_of(&r["ids"][0]).unwrap();
    assert_eq!(s.doc().unwrap().node(first).unwrap().parent, Some(host));
}

#[test]
fn other_content_is_refused_without_changes() {
    let mut s = Session::new();
    let before = s.doc().unwrap().nodes().count();
    assert!(s.execute("edit.pasteDesignLayers", &json!({})).is_err());
    assert!(s.execute("edit.pasteDesignLayers", &json!({"html": "<b>hi</b>"})).is_err());
    assert!(s.execute("edit.pasteDesignLayers", &json!({"data": B64.encode(b"PK not a zip")})).is_err());
    assert!(s.execute("edit.pasteDesignLayers", &json!({"data": B64.encode(b"fig-kiwi\x00\x00\x00\x00junk")})).is_err());
    assert_eq!(s.doc().unwrap().nodes().count(), before);
    assert!(s.clipboard.nodes.is_empty());
}

// The next three pin the paste-placement rules measured in Figma's web app on 2026-11-08 (a
// synthetic file): in place when the original is in view, at the view's centre when it is off
// screen, and in a selected frame's centre when the frame is elsewhere. The fourth pins
// FigCraft's own branch for a selected frame that contains the original (in place inside it),
// which was not measured.

fn copied_rect(s: &mut Session) -> NodeId {
    let r = id(&s.execute("shape.rectangle", &json!({"x": 100, "y": 100, "width": 50, "height": 50})).unwrap());
    s.execute("edit.copy", &json!({"ids": [r]})).unwrap();
    r
}

fn pasted(s: &mut Session) -> NodeId {
    let r = s.execute("edit.paste", &json!({})).unwrap();
    params::id_of(&r["ids"][0]).unwrap()
}

#[test]
fn paste_with_the_original_in_view_lands_in_place_above_it() {
    let mut s = Session::new();
    let page = s.page().unwrap();
    let r = copied_rect(&mut s);
    s.execute("view.set", &json!({"zoom": 1, "cx": 125, "cy": 125})).unwrap();
    let c = pasted(&mut s);
    let b = s.doc().unwrap().world_bounds(c).unwrap();
    assert_eq!((b.x0, b.y0), (100.0, 100.0));
    assert_eq!(s.selection(), [c]);
    assert_eq!(s.doc().unwrap().node(page).unwrap().children, [r, c]);
}

#[test]
fn paste_with_the_original_off_screen_lands_at_the_view_centre() {
    let mut s = Session::new();
    copied_rect(&mut s);
    s.execute("view.set", &json!({"zoom": 1, "cx": 5000, "cy": 3000})).unwrap();
    let c = pasted(&mut s);
    let b = s.doc().unwrap().world_bounds(c).unwrap();
    assert_eq!((b.center().x, b.center().y), (5000.0, 3000.0));
}

#[test]
fn paste_into_a_selected_far_frame_lands_at_its_centre() {
    let mut s = Session::new();
    copied_rect(&mut s);
    let f = id(&s.execute("frame.create", &json!({"x": 2000, "y": 1000, "width": 300, "height": 300})).unwrap());
    s.execute("select.set", &json!({"ids": [f]})).unwrap();
    let c = pasted(&mut s);
    assert_eq!(s.doc().unwrap().node(c).unwrap().parent, Some(f));
    let b = s.doc().unwrap().world_bounds(c).unwrap();
    assert_eq!((b.center().x, b.center().y), (2150.0, 1150.0));
}

#[test]
fn paste_into_a_selected_frame_holding_the_original_keeps_its_place() {
    let mut s = Session::new();
    copied_rect(&mut s);
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 500, "height": 500})).unwrap());
    s.execute("select.set", &json!({"ids": [f]})).unwrap();
    let c = pasted(&mut s);
    assert_eq!(s.doc().unwrap().node(c).unwrap().parent, Some(f));
    let b = s.doc().unwrap().world_bounds(c).unwrap();
    assert_eq!((b.x0, b.y0), (100.0, 100.0));
}

// A frame partly in view takes the paste in the middle of the part in view, inside the frame: a tall
// frame's own middle can be far off screen (#3035).
#[test]
fn paste_into_a_tall_frame_scrolled_to_its_end_lands_in_view() {
    let mut s = Session::new();
    copied_rect(&mut s);
    let f = id(&s.execute("frame.create", &json!({"x": 2000, "y": 0, "width": 300, "height": 6000})).unwrap());
    s.execute("select.set", &json!({"ids": [f]})).unwrap();
    s.execute("view.set", &json!({"zoom": 1, "cx": 2150, "cy": 5500})).unwrap();
    let c = pasted(&mut s);
    let doc = s.doc().unwrap();
    let (b, fb) = (doc.world_bounds(c).unwrap(), doc.world_bounds(f).unwrap());
    let v = &s.ds().unwrap().view;
    let (ox, oy) = v.origin();
    let view = figcraft_geom::Rect::new(ox, oy, ox + v.vw / v.zoom, oy + v.vh / v.zoom);
    let holds = |r: figcraft_geom::Rect| r.contains(b.origin()) && r.contains(figcraft_geom::Point::new(b.x1, b.y1));
    assert!(holds(view), "{b:?} in view {view:?}");
    assert!(holds(fb), "{b:?} inside the frame {fb:?}");
}

// A layer copied from the top of a tall frame doesn't keep its place there when only the frame's
// end is in view (#3035).
#[test]
fn paste_from_a_tall_frames_top_with_its_end_in_view_lands_in_view() {
    let mut s = Session::new();
    let f = id(&s.execute("frame.create", &json!({"x": 2000, "y": 0, "width": 300, "height": 6000})).unwrap());
    let r = id(&s.execute("shape.rectangle", &json!({"x": 50, "y": 50, "width": 50, "height": 50, "parent": f.0})).unwrap());
    s.execute("edit.copy", &json!({"ids": [r]})).unwrap();
    s.execute("select.set", &json!({"ids": [f]})).unwrap();
    s.execute("view.set", &json!({"zoom": 1, "cx": 2150, "cy": 5500})).unwrap();
    let c = pasted(&mut s);
    let b = s.doc().unwrap().world_bounds(c).unwrap();
    let v = &s.ds().unwrap().view;
    assert!(b.y0 > v.origin().1, "{b:?} below the view's top {:?}", v.origin());
}

// A copy wider than the frame still centres on it (#3035).
#[test]
fn paste_wider_than_a_far_frame_centres_on_it() {
    let mut s = Session::new();
    copied_rect(&mut s);
    let f = id(&s.execute("frame.create", &json!({"x": 2000, "y": 1000, "width": 20, "height": 20})).unwrap());
    s.execute("select.set", &json!({"ids": [f]})).unwrap();
    let c = pasted(&mut s);
    let (b, fb) = (s.doc().unwrap().world_bounds(c).unwrap(), s.doc().unwrap().world_bounds(f).unwrap());
    assert!((b.center().x - fb.center().x).abs() < 1e-6 && (b.center().y - fb.center().y).abs() < 1e-6, "{b:?} on {fb:?}");
}

// A turned frame's bounds reach past its shape: the paste keeps to its middle (#3035).
#[test]
fn paste_into_a_turned_frame_partly_in_view_lands_at_its_centre() {
    let mut s = Session::new();
    copied_rect(&mut s);
    let f = id(&s.execute("frame.create", &json!({"x": 2000, "y": 0, "width": 300, "height": 300})).unwrap());
    s.execute("node.set", &json!({"id": f.0, "props": {"rotation": 45}})).unwrap();
    s.execute("select.set", &json!({"ids": [f]})).unwrap();
    let fb = s.doc().unwrap().world_bounds(f).unwrap();
    let vw = s.ds().unwrap().view.vw;
    s.execute("view.set", &json!({"zoom": 1, "cx": fb.x0 + 100.0 - vw / 2.0, "cy": fb.y0})).unwrap();
    let c = pasted(&mut s);
    let b = s.doc().unwrap().world_bounds(c).unwrap();
    assert!((b.center().x - fb.center().x).abs() < 1e-6 && (b.center().y - fb.center().y).abs() < 1e-6, "{b:?} on {fb:?}");
}

// A straight line's bounds have no area: one in view still keeps its place in the frame (#3035).
#[test]
fn paste_of_a_line_into_a_frame_in_view_keeps_its_place() {
    let mut s = Session::new();
    let l = id(&s.execute("shape.line", &json!({"x": 100, "y": 100, "width": 50})).unwrap());
    s.execute("edit.copy", &json!({"ids": [l]})).unwrap();
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 500, "height": 500})).unwrap());
    s.execute("select.set", &json!({"ids": [f]})).unwrap();
    s.execute("view.set", &json!({"zoom": 1, "cx": 250, "cy": 250})).unwrap();
    let c = pasted(&mut s);
    let b = s.doc().unwrap().world_bounds(c).unwrap();
    assert_eq!((b.x0, b.y0), (100.0, 100.0));
}

// Touching the view's edge isn't showing: such a copy moves into view (#3035).
#[test]
fn paste_touching_the_views_edge_moves_into_view() {
    let mut s = Session::new();
    copied_rect(&mut s);
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 500, "height": 2000})).unwrap());
    s.execute("select.set", &json!({"ids": [f]})).unwrap();
    let vh = s.ds().unwrap().view.vh;
    s.execute("view.set", &json!({"zoom": 1, "cx": 250, "cy": 150.0 + vh / 2.0})).unwrap();
    let c = pasted(&mut s);
    let b = s.doc().unwrap().world_bounds(c).unwrap();
    assert!(b.y0 >= s.ds().unwrap().view.origin().1, "{b:?}");
}

// A copy taller than the frame centres on the frame, not on the part in view (#3035).
#[test]
fn paste_taller_than_a_frame_partly_in_view_centres_on_it() {
    let mut s = Session::new();
    let r = id(&s.execute("shape.rectangle", &json!({"x": 100, "y": 100, "width": 50, "height": 3000})).unwrap());
    s.execute("edit.copy", &json!({"ids": [r]})).unwrap();
    let f = id(&s.execute("frame.create", &json!({"x": 2000, "y": 0, "width": 500, "height": 2000})).unwrap());
    s.execute("select.set", &json!({"ids": [f]})).unwrap();
    s.execute("view.set", &json!({"zoom": 1, "cx": 2250, "cy": 1900})).unwrap();
    let c = pasted(&mut s);
    let (b, fb) = (s.doc().unwrap().world_bounds(c).unwrap(), s.doc().unwrap().world_bounds(f).unwrap());
    assert!((b.center().y - fb.center().y).abs() < 1e-6, "{b:?} on {fb:?}");
}
