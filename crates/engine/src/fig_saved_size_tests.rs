//! An opened `.fig` keeps the size its file saved for auto-size text (#2934): the file measured it
//! with its own fonts, and ours, a slightly different version, would move the text and the frames
//! around it on the next edit. The saved size holds until the text itself changes.

use base64::Engine as _;
use figcraft_doc::NodeId;
use serde_json::{Value, json};

use crate::Session;

fn id(v: &Value) -> NodeId {
    NodeId(v["id"].as_u64().unwrap())
}

/// A file with `text` (auto `resize`) at a size its fonts gave it, 3 px wider and 2 px taller than
/// ours, beside a rectangle; opened in a new session. Returns the session, the text and the rectangle.
fn opened(resize: &str) -> (Session, NodeId, NodeId) {
    let mut s = Session::new();
    let text = id(&s.execute("text.create", &json!({"text": "A label that keeps its saved width", "x": 0, "y": 0})).unwrap());
    s.execute("node.set", &json!({"id": text, "props": {"textAutoResize": resize}})).unwrap();
    s.execute("shape.rectangle", &json!({"x": 0, "y": 100, "width": 50, "height": 20})).unwrap();
    // Another font version set the text a little wider and taller.
    let n = s.doc_mut().unwrap().node_mut(text).unwrap();
    (n.width, n.height) = (n.width + 3.0, n.height + 2.0);
    let exported = s.execute("file.export", &json!({"format": "fig"})).unwrap();
    // One file per call: tests run in parallel.
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let k = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("figcraft-saved-size-{}-{k}.fig", std::process::id()));
    std::fs::write(&path, base64::engine::general_purpose::STANDARD.decode(exported["data"].as_str().unwrap()).unwrap()).unwrap();
    let mut opened = Session::new();
    opened.execute("file.open", &json!({"path": path.to_string_lossy()})).unwrap();
    let _ = std::fs::remove_file(&path);
    let doc = opened.doc().unwrap();
    let find = |name: &str| doc.nodes().find(|n| n.kind.type_name() == name).unwrap().id;
    let (text, rect) = (find("TEXT"), find("RECTANGLE"));
    (opened, text, rect)
}

fn size(s: &Session, id: NodeId) -> (f64, f64) {
    let n = s.doc().unwrap().node(id).unwrap();
    (n.width, n.height)
}

#[test]
fn an_unrelated_edit_keeps_the_saved_size_of_auto_size_text() {
    for resize in ["widthAndHeight", "height"] {
        let (mut s, text, rect) = opened(resize);
        let saved = size(&s, text);
        s.execute("node.set", &json!({"id": rect, "props": {"name": "Renamed"}})).unwrap();
        s.execute("node.set", &json!({"id": text, "props": {"name": "Renamed text"}})).unwrap();
        assert_eq!(size(&s, text), saved, "{resize}");
        // Asked to measure again (a font arrived), it still takes the file's size.
        s.execute("text.refit", &json!({})).unwrap();
        assert_eq!(size(&s, text), saved, "{resize}: refit");
    }
}

#[test]
fn editing_the_text_measures_it_again() {
    for resize in ["widthAndHeight", "height"] {
        let (mut s, text, _) = opened(resize);
        let saved = size(&s, text);
        s.execute("text.set", &json!({"id": text, "text": "A label that keeps its saved width!"})).unwrap();
        let edited = size(&s, text);
        assert_ne!(edited, saved, "{resize}: edited text takes our measure");
        // Typing the saved text back brings the saved size back: it is the file's measure of it.
        s.execute("text.set", &json!({"id": text, "text": "A label that keeps its saved width"})).unwrap();
        assert_eq!(size(&s, text), saved, "{resize}: the saved text again");
    }
}

#[test]
fn an_auto_height_text_measures_again_at_another_width() {
    let (mut s, text, _) = opened("height");
    let (w, h) = size(&s, text);
    s.execute("node.set", &json!({"id": text, "props": {"width": w + 40.0}})).unwrap();
    assert_ne!(size(&s, text).1, h, "a wider box takes our height");
}

fn canvas_x(s: &Session, id: NodeId) -> f64 {
    s.doc().unwrap().world_transform(id).as_coeffs()[4]
}

/// An opened `.fig` truncating text in a font this machine lacks (#2030), in a row beside a
/// rectangle, with the lines the file saved for its box; the stand-in sets them wider than the
/// file's font did. The text shows every line inside its box, so it doesn't run over the
/// rectangle, and an edit leaves the rectangle where the file put it.
#[test]
fn a_stand_in_font_keeps_an_opened_text_inside_its_box_beside_its_neighbour() {
    use figcraft_doc::{NodeKind, Sizing, TextAutoResize, TextData};
    use figcraft_geom::Shape;
    figcraft_text::scan_system_fonts();
    let mut s = Session::new();
    let text = id(&s.execute("text.create", &json!({"text": "Lorem ipsum dolor", "x": 0, "y": 0})).unwrap());
    let rect = id(&s.execute("shape.rectangle", &json!({"x": 300, "y": 0, "width": 50, "height": 20})).unwrap());
    s.execute("layout.add", &json!({"ids": [text, rect], "direction": "horizontal"})).unwrap();
    // As the file opened it: a box 10% narrower than the stand-in sets "Lorem ipsum", as tall as
    // the stand-in sets its two saved lines.
    let n = s.doc_mut().unwrap().node_mut(text).unwrap();
    let NodeKind::Text(t) = &mut n.kind else { panic!("not a text") };
    t.style.font_family = "Figcraft Missing Test Family".into();
    t.auto_resize = TextAutoResize::Truncate;
    let one_line = TextData { characters: "Lorem ipsum".into(), auto_resize: TextAutoResize::WidthAndHeight, ..(**t).clone() };
    let w = figcraft_text::layout(&one_line, None, None).width * 0.9;
    if w <= 0.0 {
        return; // No font on this machine.
    }
    t.save_breaks(vec![12], w);
    let h = figcraft_text::layout(t, Some(w), None).height;
    t.save_breaks_in(vec![12], w, h);
    (n.width, n.height) = (w, h);
    (n.child_layout.sizing_h, n.child_layout.sizing_v) = (Sizing::Fixed, Sizing::Fixed);
    s.execute("node.set", &json!({"id": text, "props": {"name": "Label"}})).unwrap();
    let before = canvas_x(&s, rect);
    s.execute("node.set", &json!({"id": rect, "props": {"name": "Neighbour"}})).unwrap();
    assert_eq!(canvas_x(&s, rect), before, "the rectangle stays where it was");
    let n = s.doc().unwrap().node(text).unwrap();
    assert_eq!((n.width, n.height), (w, h), "the box keeps the file's size");
    let (l, _) = figcraft_text::layout_node(n).unwrap();
    assert!(!l.truncated, "the file showed every line");
    assert_eq!(l.lines.len(), 2);
    let ink = l.glyphs.iter().map(|g| g.path().bounding_box().x1).fold(f64::NEG_INFINITY, f64::max);
    assert!(ink <= w + 1.0, "ink to {ink} in a box {w} wide");
    assert!(canvas_x(&s, text) + ink <= canvas_x(&s, rect) + 1.0, "the text doesn't run over the rectangle");
}

/// Opened `.fig` auto-width text in a font this machine lacks (#2030), cut at its line limit, in
/// a row before a rectangle: the stand-in sets it 10% wider than the file's font did. Its lines
/// and its ellipsis keep to the width the file saved, so they don't run over the rectangle.
#[test]
fn a_stand_in_font_keeps_the_ellipsis_of_opened_auto_width_text_off_its_neighbour() {
    use figcraft_doc::{NodeKind, TextAutoResize};
    use figcraft_geom::Shape;
    figcraft_text::scan_system_fonts();
    let mut s = Session::new();
    let text = id(&s.execute("text.create", &json!({"text": "Lorem\ndolor sit amet\nconsectetur", "x": 0, "y": 0})).unwrap());
    let rect = id(&s.execute("shape.rectangle", &json!({"x": 300, "y": 0, "width": 50, "height": 20})).unwrap());
    s.execute("layout.add", &json!({"ids": [text, rect], "direction": "horizontal"})).unwrap();
    let n = s.doc_mut().unwrap().node_mut(text).unwrap();
    let NodeKind::Text(t) = &mut n.kind else { panic!("not a text") };
    t.style.font_family = "Figcraft Missing Test Family".into();
    t.auto_resize = TextAutoResize::WidthAndHeight;
    t.max_lines = 2;
    let own = figcraft_text::layout(t, None, None);
    if own.width <= 0.0 {
        return; // No font on this machine.
    }
    assert!(own.truncated, "the text is cut after two lines");
    let (w, h) = (own.width * 0.9, own.height);
    t.save_size(w, h);
    (n.width, n.height) = (w, h);
    s.execute("node.set", &json!({"id": text, "props": {"name": "Label"}})).unwrap();
    let before = canvas_x(&s, rect);
    s.execute("node.set", &json!({"id": rect, "props": {"name": "Neighbour"}})).unwrap();
    assert_eq!(canvas_x(&s, rect), before, "the rectangle stays where it was");
    let n = s.doc().unwrap().node(text).unwrap();
    assert_eq!((n.width, n.height), (w, h), "the box keeps the file's size");
    let (l, _) = figcraft_text::layout_node(n).unwrap();
    assert!(l.truncated, "the text still ends in an ellipsis");
    let ink = l.glyphs.iter().map(|g| g.path().bounding_box().x1).fold(f64::NEG_INFINITY, f64::max);
    assert!(ink <= w + 1.0, "ink to {ink} in a box {w} wide");
    assert!(canvas_x(&s, text) + ink <= canvas_x(&s, rect) + 1.0, "the text doesn't run over the rectangle");
}

/// Opened `.fig` auto-size text in a font this machine lacks (#2030), with the size its file
/// saved, beside a rectangle: auto width in a row with the rectangle after it, auto height in a
/// column with the rectangle below. The stand-in sets the text 10% wider (auto width) or taller
/// (auto height) than the file's font did; the text keeps to its saved box, so it doesn't run
/// over the rectangle, and an edit leaves the rectangle where the file put it.
#[test]
fn a_stand_in_font_keeps_opened_auto_size_text_in_its_saved_box_beside_its_neighbour() {
    use figcraft_doc::{NodeKind, TextAutoResize};
    use figcraft_geom::Shape;
    figcraft_text::scan_system_fonts();
    for (resize, direction) in [(TextAutoResize::WidthAndHeight, "horizontal"), (TextAutoResize::Height, "vertical")] {
        let mut s = Session::new();
        let text = id(&s.execute("text.create", &json!({"text": "Lorem ipsum dolor sit", "x": 0, "y": 0})).unwrap());
        let rect = id(&s.execute("shape.rectangle", &json!({"x": 0, "y": 300, "width": 50, "height": 20})).unwrap());
        s.execute("layout.add", &json!({"ids": [text, rect], "direction": direction})).unwrap();
        let n = s.doc_mut().unwrap().node_mut(text).unwrap();
        let NodeKind::Text(t) = &mut n.kind else { panic!("not a text") };
        t.style.font_family = "Figcraft Missing Test Family".into();
        t.auto_resize = resize;
        let own = figcraft_text::layout(t, None, None);
        if own.width <= 0.0 {
            return; // No font on this machine.
        }
        let (w, h) = match resize {
            TextAutoResize::WidthAndHeight => (own.width * 0.9, own.height),
            _ => {
                let w = own.width * 0.6;
                (w, figcraft_text::layout(t, Some(w), None).height * 0.9)
            }
        };
        t.save_size(w, h);
        (n.width, n.height) = (w, h);
        s.execute("node.set", &json!({"id": text, "props": {"name": "Label"}})).unwrap();
        let place = |s: &Session, id: NodeId| {
            let c = s.doc().unwrap().world_transform(id).as_coeffs();
            (c[4], c[5])
        };
        let before = place(&s, rect);
        s.execute("node.set", &json!({"id": rect, "props": {"name": "Neighbour"}})).unwrap();
        assert_eq!(place(&s, rect), before, "{resize:?}: the rectangle stays where it was");
        let n = s.doc().unwrap().node(text).unwrap();
        assert_eq!((n.width, n.height), (w, h), "{resize:?}: the box keeps the file's size");
        let (l, dy) = figcraft_text::layout_node(n).unwrap();
        let ink = l
            .glyphs
            .iter()
            .map(|g| g.path().bounding_box())
            .filter(|r| r.width() > 0.0)
            .fold(None, |a: Option<figcraft_geom::Rect>, r| Some(a.map_or(r, |a| a.union(r))));
        let ink = ink.expect("the text draws");
        let (tx, ty) = place(&s, text);
        let (rx, ry) = place(&s, rect);
        match resize {
            TextAutoResize::WidthAndHeight => {
                assert!(ink.x1 <= w + 1.0, "ink to {} in a box {w} wide", ink.x1);
                assert!(tx + ink.x1 <= rx + 1.0, "the text doesn't run over the rectangle");
            }
            _ => {
                assert!(l.height <= h + 0.5, "{} in a box {h} tall", l.height);
                assert!(ty + dy + l.lines.last().unwrap().baseline <= ry + 0.5, "the last line sits above the rectangle");
            }
        }
    }
}
