//! The layer tree an import makes: wrappers merged, names kept, masks and effects in the right
//! order, files on disk never read.

use figcraft_color::BlendMode;
use figcraft_doc::{Document, MaskType, Node, NodeId, StrokeAlign};

use super::import_svg_with_notes;

fn import(body: &str) -> (Document, NodeId) {
    let svg =
        format!(r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="200" height="200">{body}</svg>"##);
    let mut d = Document::new("t");
    let p = d.first_page().unwrap();
    let f = import_svg_with_notes(&mut d, svg.as_bytes(), p, 0.0, 0.0, "x").unwrap().frame;
    assert!(d.validate().is_empty(), "{:?}", d.validate());
    (d, f)
}

/// `(depth, type, name)` for every layer under the frame.
fn tree(d: &Document, f: NodeId) -> Vec<(usize, &'static str, String)> {
    fn walk(d: &Document, id: NodeId, depth: usize, out: &mut Vec<(usize, &'static str, String)>) {
        let Some(n) = d.node(id) else { return };
        out.push((depth, n.kind.type_name(), n.name.clone()));
        for c in &n.children {
            walk(d, *c, depth + 1, out);
        }
    }
    let mut out = Vec::new();
    for c in &d.node(f).unwrap().children {
        walk(d, *c, 0, &mut out);
    }
    out
}

fn node<'a>(d: &'a Document, f: NodeId, name: &str) -> &'a Node {
    d.subtree(f).into_iter().filter_map(|i| d.node(i)).find(|n| n.name == name).unwrap()
}

/// A 4 × 2 PNG.
const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAQAAAACCAIAAADwyuo0AAAAE0lEQVR4nGP4z8AARGDiPwMyBwBnsgf5Q2OaZwAAAABJRU5ErkJggg==";

fn t(depth: usize, kind: &'static str, name: &str) -> (usize, &'static str, String) {
    (depth, kind, name.to_string())
}

#[test]
fn wrappers_merge_into_their_element() {
    // A transform, opacity and blend on one element: one layer carrying them.
    let (d, f) = import(r##"<rect id="r" width="10" height="10" transform="translate(5 5)" opacity="0.5" style="mix-blend-mode:darken"/>"##);
    assert_eq!(tree(&d, f), [t(0, "RECTANGLE", "r")]);
    let r = node(&d, f, "r");
    assert_eq!((r.opacity, r.blend), (0.5, BlendMode::Darken));
    assert_eq!(d.world_transform(d.node(f).unwrap().children[0]).translation().x, 5.0);
    // A named group stays, even around one shape; an unnamed one with several children stays too.
    let (d, f) = import(r##"<g id="logo"><circle r="5"/></g><g opacity="0.5"><rect width="1" height="1"/><rect x="2" width="1" height="1"/></g>"##);
    assert_eq!(
        tree(&d, f),
        [t(0, "GROUP", "logo"), t(1, "ELLIPSE", "Ellipse"), t(0, "GROUP", "Group"), t(1, "RECTANGLE", "Rectangle"), t(1, "RECTANGLE", "Rectangle")]
    );
    // Empty groups go.
    let (d, f) = import(r##"<g id="empty"/><g><g/></g>"##);
    assert!(tree(&d, f).is_empty());
}

#[test]
fn group_opacity_and_layer_opacity_multiply_when_merged() {
    let (d, f) = import(r##"<g opacity="0.5"><rect id="r" width="10" height="10" opacity="0.5"/></g>"##);
    assert_eq!(tree(&d, f), [t(0, "RECTANGLE", "r")]);
    assert_eq!(node(&d, f, "r").opacity, 0.25);
}

#[test]
fn clip_mask_and_filter_nest_in_svg_order() {
    // Filter first, then clip, then mask: mask group › clip, (mask group › mask, (content with the filter)).
    let (d, f) = import(
        r##"<clipPath id="c"><rect width="50" height="50"/></clipPath><mask id="m"><rect width="100" height="100" fill="white"/></mask><filter id="b"><feGaussianBlur stdDeviation="2"/></filter><g id="art" clip-path="url(#c)" mask="url(#m)" filter="url(#b)" opacity="0.5"><rect width="80" height="80"/><circle cx="20" cy="20" r="10"/></g>"##,
    );
    assert_eq!(
        tree(&d, f),
        [
            t(0, "GROUP", "art"),
            t(1, "RECTANGLE", "Rectangle"),
            t(1, "GROUP", "Mask group"),
            t(2, "RECTANGLE", "Rectangle"),
            t(2, "GROUP", "Group"),
            t(3, "RECTANGLE", "Rectangle"),
            t(3, "ELLIPSE", "Ellipse"),
        ]
    );
    let art = node(&d, f, "art");
    assert_eq!(art.opacity, 0.5);
    let kids: Vec<&Node> = art.children.iter().filter_map(|c| d.node(*c)).collect();
    assert!(kids[0].is_mask && kids[0].mask_type == MaskType::Vector);
    let inner: Vec<&Node> = kids[1].children.iter().filter_map(|c| d.node(*c)).collect();
    assert!(inner[0].is_mask && inner[0].mask_type == MaskType::Luminance);
    assert_eq!(inner[1].effects.len(), 1, "the filter is on the content, under the clip and mask");
}

#[test]
fn a_clip_around_everything_is_dropped() {
    let (d, f) = import(
        r##"<clipPath id="c"><rect width="100" height="100"/></clipPath><g clip-path="url(#c)"><rect x="10" y="10" width="20" height="20"/></g>"##,
    );
    assert_eq!(tree(&d, f), [t(0, "RECTANGLE", "Rectangle")]);
    // One that cuts in stays.
    let (d, f) = import(
        r##"<clipPath id="c"><rect width="15" height="100"/></clipPath><g clip-path="url(#c)"><rect x="10" y="10" width="20" height="20"/></g>"##,
    );
    assert_eq!(tree(&d, f).len(), 3);
}

#[test]
fn an_empty_mask_hides_its_layer() {
    let (d, f) = import(r##"<mask id="m"/><rect width="10" height="10" mask="url(#m)"/><rect id="kept" width="5" height="5"/>"##);
    assert_eq!(tree(&d, f), [t(0, "RECTANGLE", "kept")]);
}

#[test]
fn a_stroke_painted_under_the_fill_shows_its_outer_half() {
    let (d, f) = import(r##"<rect id="r" width="10" height="10" fill="red" stroke="blue" stroke-width="4" paint-order="stroke"/>"##);
    let r = node(&d, f, "r");
    assert_eq!((r.stroke.align, r.stroke.weight), (StrokeAlign::Outside, 2.0));
}

#[test]
fn strokes_scale_with_their_layer() {
    let (d, f) = import(r##"<g transform="scale(3)"><line id="l" x2="10" stroke="black" stroke-width="2" stroke-dasharray="4 2"/></g>"##);
    let l = node(&d, f, "l");
    assert_eq!((l.width, l.stroke.weight, l.stroke.dashes.clone()), (30.0, 6.0, vec![12.0, 6.0]));
}

/// The pattern and its dash offset of layer `id`.
fn dash(d: &Document, f: NodeId, id: &str) -> (Vec<f64>, f64) {
    let n = node(d, f, id);
    (n.stroke.dashes.clone(), n.stroke.dash_offset)
}

/// `stroke-dashoffset` is how far into the pattern the stroke starts. A closed outline runs the
/// pattern from its start, so the offset is its dash offset; an open line starts half a dash in by
/// itself (see `figcraft_pathops::width::line_dashes`), so an offset of half the first dash is
/// already there and only what goes past it is left as its dash offset.
#[test]
fn a_closed_outline_keeps_a_dash_offset_of_half_a_dash() {
    let (d, f) = import(
        r##"<rect id="r" width="40" height="40" fill="none" stroke="#000" stroke-dasharray="4 2" stroke-dashoffset="2"/><path id="p" d="M0 60 L40 60 L20 100 Z" fill="none" stroke="#000" stroke-dasharray="4 2" stroke-dashoffset="2"/><circle id="c" cx="100" cy="100" r="20" fill="none" stroke="#000" stroke-dasharray="4 2" stroke-dashoffset="2"/><line id="l" y1="120" y2="120" x2="40" stroke="#000" stroke-dasharray="4 2" stroke-dashoffset="2"/>"##,
    );
    let two_in = (vec![4.0, 2.0], 2.0);
    assert_eq!(dash(&d, f, "r"), two_in, "rectangle");
    assert_eq!(dash(&d, f, "p"), two_in, "closed path");
    assert_eq!(dash(&d, f, "c"), two_in, "circle");
    assert_eq!(dash(&d, f, "l"), (vec![4.0, 2.0], 0.0), "an open line starts half a dash in anyway");
}

/// An offset into a gap is kept with round and square caps too, where a pattern rewritten to start
/// there would draw a dot at its start.
#[test]
fn an_offset_into_a_gap_is_kept_whatever_the_caps() {
    let (d, f) = import(
        r##"<rect id="round" width="40" height="40" fill="none" stroke="#000" stroke-linecap="round" stroke-dasharray="4 2" stroke-dashoffset="5"/><rect id="square" y="60" width="40" height="40" fill="none" stroke="#000" stroke-linecap="square" stroke-dasharray="4 2" stroke-dashoffset="5"/>"##,
    );
    for id in ["round", "square"] {
        assert_eq!(dash(&d, f, id), (vec![4.0, 2.0], 5.0), "{id}");
    }
}

/// The layers named `name`, in order.
fn nodes<'a>(d: &'a Document, f: NodeId, name: &str) -> Vec<&'a Node> {
    d.subtree(f).into_iter().filter_map(|i| d.node(i)).filter(|n| n.name == name).collect()
}

/// An open path is a line in this respect: half a dash in is where it starts anyway, so that
/// offset is left out, and any other is applied.
#[test]
fn an_open_path_starts_half_a_dash_in_and_takes_other_offsets() {
    let (d, f) = import(
        r##"<path id="half" d="M0 0 L40 0 L40 40" fill="none" stroke="#000" stroke-dasharray="4 2" stroke-dashoffset="2"/><path id="one" d="M0 60 L36 60" fill="none" stroke="#000" stroke-dasharray="4 2" stroke-dashoffset="1"/>"##,
    );
    assert_eq!(dash(&d, f, "half"), (vec![4.0, 2.0], 0.0), "half a dash in is where an open path starts");
    assert_eq!(dash(&d, f, "one"), (vec![4.0, 2.0], 5.0), "one in: a pattern less one past half a dash in");
}

/// A closed outline and an open line in one path need different dash offsets for the same
/// `stroke-dashoffset` (the line starts half a dash in by itself), and a layer has one: the stroke
/// becomes one filled outline in the stroke's paint, each part dashed with its own offset.
#[test]
fn a_path_whose_subpaths_need_different_offsets_becomes_one_outline() {
    let (d, f) = import(
        r##"<path id="mixed" d="M0 100 L40 100 L20 140 Z M60 100 L100 100" fill="none" stroke="#000" stroke-dasharray="4 2" stroke-dashoffset="2"/><path id="same" d="M0 0 L40 0 L20 40 Z M60 0 L100 0 L80 40 Z" fill="none" stroke="#000" stroke-dasharray="4 2" stroke-dashoffset="2"/>"##,
    );
    let mixed = nodes(&d, f, "mixed");
    assert_eq!(mixed.len(), 1, "one layer");
    assert!(!mixed[0].fills.is_empty() && mixed[0].strokes.is_empty(), "the stroke's outline, filled with its paint");
    let same = nodes(&d, f, "same");
    assert_eq!(same.len(), 1, "subpaths that take the same offset stay one layer");
    assert_eq!((same[0].stroke.dash_offset, same[0].strokes.len()), (2.0, 1), "a stroke with its offset");
}

/// Many runs that all take the same offset, under a long dash list, stay one layer with that
/// offset: the list is read once for them all, not once a run.
#[test]
fn many_runs_with_one_offset_under_a_long_pattern_stay_one_stroke() {
    let runs: String = (0..2000).map(|i| format!("M0 {i} L30 {i} ")).collect();
    let pattern = vec!["4 2"; 500].join(" ");
    let (d, f) = import(&format!(r##"<path id="many" d="{runs}" fill="none" stroke="#000" stroke-dasharray="{pattern}" stroke-dashoffset="1"/>"##));
    let many = nodes(&d, f, "many");
    assert_eq!(many.len(), 1, "one layer");
    assert!(many[0].strokes.len() == 1 && many[0].stroke.dash_offset != 0.0, "a stroke with its offset");
}

/// A filled and stroked path with an open subpath becomes a fill layer and a stroke layer: the
/// stroke layer is open, so it starts half a dash in like any open path and that offset is left
/// out; one whose subpaths need different offsets has its stroke outlined; a filled and stroked
/// path that closes stays one layer whose offset is applied.
#[test]
fn a_filled_and_stroked_open_path_splits_and_its_stroke_layer_is_open() {
    let (d, f) = import(
        r##"<path id="both" d="M0 0 L40 0 L40 40" fill="#F00" stroke="#000" stroke-dasharray="4 2" stroke-dashoffset="2"/><path id="bothmixed" d="M0 60 L40 60 L20 100 Z M60 60 L100 60 L100 100" fill="#F00" stroke="#000" stroke-dasharray="4 2" stroke-dashoffset="2"/><path id="bothclosed" d="M0 120 L40 120 L20 160 Z" fill="#F00" stroke="#000" stroke-dasharray="4 2" stroke-dashoffset="2"/>"##,
    );
    let both = node(&d, f, "both");
    assert!(both.fills.is_empty() && !both.strokes.is_empty(), "the stroke layer carries the stroke alone");
    assert_eq!(both.stroke.dash_offset, 0.0, "an open stroke starts half a dash in by itself");
    let outlined = nodes(&d, f, "bothmixed");
    assert_eq!(outlined.len(), 1);
    assert!(outlined[0].strokes.is_empty() && outlined[0].fills.len() == 1, "the stroke outlined, in the stroke's paint");
    for id in ["both", "bothmixed"] {
        let fill_layer = node(&d, f, &format!("{id} fill"));
        assert!(!fill_layer.fills.is_empty() && fill_layer.strokes.is_empty(), "{id}: the fill layer carries the fill alone");
    }
    let one = node(&d, f, "bothclosed");
    assert!(!one.fills.is_empty() && !one.strokes.is_empty(), "a closed path keeps fill and stroke on one layer");
    assert_eq!((one.stroke.dashes.clone(), one.stroke.dash_offset), (vec![4.0, 2.0], 2.0), "and keeps its offset");
    assert!(d.subtree(f).into_iter().filter_map(|i| d.node(i)).all(|n| n.name != "bothclosed fill"), "no split for a closed path");
}

/// A text stroke runs along glyph contours, which close, so its offset is applied as on a shape.
#[test]
fn a_text_stroke_keeps_a_dash_offset_of_half_a_dash() {
    if figcraft_text::fontdb::find_face("Inter", "Regular").is_none() {
        return;
    }
    let (d, f) = import(
        r##"<text id="t" x="10" y="30" font-family="Inter" font-size="20" fill="none" stroke="#000" stroke-dasharray="4 2" stroke-dashoffset="2">T</text>"##,
    );
    assert_eq!(dash(&d, f, "t"), (vec![4.0, 2.0], 2.0));
}

/// `preserveAspectRatio="none"` stretches a picture into its box edge to edge. usvg sizes the
/// box to the picture for `meet` and `slice` (the fit is in the transform), so a box of another
/// shape is a stretch: a Fill, which keeps the picture's shape and crops it, would show the
/// middle of the picture instead.
#[test]
fn an_image_stretched_into_its_box_stays_stretched() {
    use figcraft_color::{ImageScaleMode, PaintKind};
    let (d, f) =
        import(&format!(r##"<image id="pic" x="10" y="20" width="40" height="40" preserveAspectRatio="none" href="data:image/png;base64,{PNG}"/>"##));
    let n = node(&d, f, "pic");
    assert_eq!((n.width, n.height), (40.0, 40.0));
    let Some(PaintKind::Image(ip)) = n.fills.first().map(|p| &p.kind) else { panic!("{:?}", n.fills) };
    // The 4 × 2 picture's pixels map onto the whole 40 × 40 box: 10 across, 20 down.
    let m = figcraft_render::paint::image_transform(ip, 4.0, 2.0, n.width, n.height);
    assert_eq!((m.sx, m.ky, m.kx, m.sy, m.tx, m.ty), (10.0, 0.0, 0.0, 20.0, 0.0, 0.0), "{ip:?}");
    // With the aspect kept (the default) the box is the picture's own shape and a Fill is exact.
    let (d, f) = import(&format!(r##"<image id="pic" x="10" y="20" width="40" height="40" href="data:image/png;base64,{PNG}"/>"##));
    let n = node(&d, f, "pic");
    assert_eq!((n.width, n.height), (40.0, 20.0));
    assert!(matches!(n.fills.first().map(|p| &p.kind), Some(PaintKind::Image(i)) if i.scale_mode == ImageScaleMode::Fill), "{:?}", n.fills);
}

#[test]
fn linked_files_are_never_read() {
    let dir = std::env::temp_dir().join(format!("figcraft-svg-linked-{}", std::process::id()));
    // `create_dir` refuses a directory or link someone else planted at this name.
    std::fs::create_dir(&dir).unwrap();
    let png = dir.join("secret.png");
    std::fs::write(&png, base64::Engine::decode(&base64::engine::general_purpose::STANDARD, PNG).unwrap()).unwrap();
    let href = png.to_string_lossy().replace('\\', "/");
    let (d, f) = import(&format!(r##"<image width="4" height="2" href="{href}"/><image width="4" height="2" href="file:///{href}"/>"##));
    assert!(tree(&d, f).is_empty() && d.images.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_svg_image_is_imported_as_layers() {
    use base64::Engine as _;
    let inner = br##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect id="dot" width="10" height="10" fill="#0f0"/></svg>"##;
    let b64 = base64::engine::general_purpose::STANDARD.encode(inner);
    let (d, f) = import(&format!(r##"<image id="badge" x="20" y="30" width="40" height="40" href="data:image/svg+xml;base64,{b64}"/>"##));
    let dot = node(&d, f, "dot");
    assert_eq!((dot.kind.type_name(), dot.width), ("RECTANGLE", 40.0));
    let id = d.subtree(f).into_iter().find(|i| d.node(*i).is_some_and(|n| n.name == "dot")).unwrap();
    let o = d.world_transform(id).translation();
    assert_eq!((o.x, o.y), (20.0, 30.0));
}

#[test]
fn text_layers_are_named_by_their_text_or_id() {
    if figcraft_text::fontdb::find_face("Inter", "Regular").is_none() {
        return;
    }
    let (d, f) = import(r##"<text x="10" y="20">Hello there</text><text id="Caption_x20_1" x="10" y="60">Small</text>"##);
    assert_eq!(tree(&d, f), [t(0, "TEXT", "Hello there"), t(0, "TEXT", "Caption 1")]);
    // A chunk without its own x continues where the one before ends.
    let (d, f) = import(r##"<text x="10" y="20">Ab<tspan y="40">C</tspan>d</text>"##);
    assert_eq!(tree(&d, f), [t(0, "TEXT", "Ab"), t(0, "TEXT", "Cd")]);
    let x = |name: &str| d.world_transform(d.subtree(f).into_iter().find(|i| d.node(*i).is_some_and(|n| n.name == name)).unwrap()).translation().x;
    let advance = figcraft_text::layout(node(&d, f, "Ab").kind.text().unwrap(), None, None).width;
    assert!((x("Cd") - (10.0 + advance)).abs() < 1e-6, "{} vs {}", x("Cd"), 10.0 + advance);
    // A scaled text keeps its look in the font size.
    let (d, f) = import(r##"<text transform="scale(2)" x="10" y="20" font-size="10">Big</text>"##);
    let n = node(&d, f, "Big");
    assert_eq!(n.kind.text().map(|t| t.style.font_size), Some(20.0));
    assert_eq!(n.transform.as_coeffs()[0], 1.0);
}
