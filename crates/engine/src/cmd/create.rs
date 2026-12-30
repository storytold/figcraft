//! Creating nodes.

use figcraft_color::{ImageFilters, ImageScaleMode, Paint};
use figcraft_doc::{Document, Node, NodeId, NodeKind, Sizing, StrokeCap, TextAutoResize, TextData, VectorNetwork};
use figcraft_geom::Point;
use serde_json::{Value, json};

use super::{CommandSpec, ok};
use crate::params::{boolean, f64_of, get, id, num, num_or, opt_id, req_targets, string};
use crate::{EngineError, Result, Session, bad, spec};

pub const PLACED_IMAGE_MAX_SIDE: f64 = 4096.0;

/// Frame presets shown by the Frame tool (category, name, width, height).
pub const FRAME_PRESETS: &[(&str, &str, f64, f64)] = &[
    ("Phone", "iPhone 17", 402.0, 874.0),
    ("Phone", "iPhone 17 Pro", 402.0, 874.0),
    ("Phone", "iPhone 17 Pro Max", 440.0, 956.0),
    ("Phone", "iPhone Air", 420.0, 912.0),
    ("Phone", "iPhone 16", 393.0, 852.0),
    ("Phone", "iPhone 16 Pro", 402.0, 874.0),
    ("Phone", "iPhone 16 Pro Max", 440.0, 956.0),
    ("Phone", "iPhone 16 Plus", 430.0, 932.0),
    ("Phone", "iPhone SE", 320.0, 568.0),
    ("Phone", "Android Compact", 412.0, 917.0),
    ("Phone", "Android Medium", 700.0, 840.0),
    ("Tablet", "iPad mini 8.3", 744.0, 1133.0),
    ("Tablet", "iPad Pro 11\"", 834.0, 1194.0),
    ("Tablet", "iPad Pro 12.9\"", 1024.0, 1366.0),
    ("Tablet", "Surface Pro 8", 1440.0, 960.0),
    ("Tablet", "Android Expanded", 1280.0, 800.0),
    ("Desktop", "MacBook Air", 1280.0, 832.0),
    ("Desktop", "MacBook Pro 14\"", 1512.0, 982.0),
    ("Desktop", "MacBook Pro 16\"", 1728.0, 1117.0),
    ("Desktop", "Desktop", 1440.0, 1024.0),
    ("Desktop", "Wireframe", 1440.0, 1024.0),
    ("Desktop", "TV", 1280.0, 720.0),
    ("Presentation", "Slide 16:9", 1920.0, 1080.0),
    ("Presentation", "Slide 4:3", 1024.0, 768.0),
    ("Watch", "Apple Watch Series 10 42mm", 187.0, 223.0),
    ("Watch", "Apple Watch 41mm", 176.0, 215.0),
    ("Watch", "Apple Watch 45mm", 198.0, 242.0),
    ("Paper", "A4", 595.0, 842.0),
    ("Paper", "A5", 420.0, 595.0),
    ("Paper", "A6", 297.0, 420.0),
    ("Paper", "Letter", 612.0, 792.0),
    ("Paper", "Tabloid", 792.0, 1224.0),
    ("Social media", "Instagram post", 1080.0, 1350.0),
    ("Social media", "Instagram story", 1080.0, 1920.0),
    ("Social media", "Facebook post", 1200.0, 630.0),
    ("Social media", "X post", 1200.0, 675.0),
    ("Social media", "LinkedIn post", 1200.0, 1200.0),
    ("Social media", "YouTube thumbnail", 1280.0, 720.0),
    ("Social media", "Dribbble shot", 1600.0, 1200.0),
];

pub fn specs() -> Vec<CommandSpec> {
    vec![
        spec!(
            "node.create",
            "Create layer",
            "{type: rectangle|ellipse|polygon|star|line|arrow|vector|text|frame|section|component|slice|document, x?, y? (relative to the parent frame; groups don't count), width?, height?, parent? (id; default: the page), index?, name?, text? | characters? (for text), markdown? (for a document: its Markdown source, which its layers are made from: headings, paragraphs, lists, fenced code, links), path? | points? (vector: SVG path data | [[x,y],..]; x/y move their own origin, so the layer's left/top is x/y plus their box's unscaled offset), closed? (vector), props? {node.set keys}, select? (default true), children? ([node.create params without parent, each with children? of its own]: made inside it in the same undo step; the result mirrors the tree, {id, children: [{id, children?}, …]})}",
            true,
            create
        ),
        spec!(
            "frame.create",
            "Create frame",
            "{preset? (name from FRAME_PRESETS), x?, y?, width?, height?, parent?, index?, name?, props?, select? (default true)} (a preset without x/y lands to the right of the page's frames)",
            true,
            frame_create
        ),
        spec!("shape.rectangle", "Rectangle", "{x, y, width, height, parent?, index?, name?, props?, select? (default true)}", true, |s, p| {
            create_kind(s, p, "rectangle")
        }),
        spec!("shape.ellipse", "Ellipse", "{x, y, width, height, parent?, index?, name?, props?, select? (default true)}", true, |s, p| create_kind(
            s, p, "ellipse"
        )),
        spec!(
            "shape.polygon",
            "Polygon",
            "{x, y, width, height, parent?, index?, name?, props? {pointCount}, select? (default true)}",
            true,
            |s, p| create_kind(s, p, "polygon")
        ),
        spec!(
            "shape.star",
            "Star",
            "{x, y, width, height, parent?, index?, name?, props? {pointCount, innerRadius}, select? (default true)}",
            true,
            |s, p| create_kind(s, p, "star")
        ),
        spec!("shape.line", "Line", "{x, y, width (length), parent?, index?, name?, props? {rotation}, select? (default true)}", true, |s, p| {
            create_kind(s, p, "line")
        }),
        spec!("shape.arrow", "Arrow", "{x, y, width (length), parent?, index?, name?, props?, select? (default true)}", true, |s, p| create_kind(
            s, p, "arrow"
        )),
        spec!(
            "text.create",
            "Text",
            "{text | characters, x?, y? (ignored inside an auto layout parent unless props.absolute is true, which keeps the transform they set), parent?, index?, name? (default: the first line), width? (fixed width wraps), props? (fontSize, fontWeight, fontFamily, …), select? (default true)}",
            true,
            |s, p| { create_kind(s, p, "text") }
        ),
        spec!(
            "vector.create",
            "Vector",
            "{path (SVG path data) | points [[x,y],..], closed?, x?, y? (move the path's own origin: the layer's left/top is x/y plus the box's unscaled offset), width?, height? (scale the path; one keeps its proportion), parent?, index?, name?, props?, select? (default true)}",
            true,
            |s, p| create_kind(s, p, "vector")
        ),
        spec!(
            "image.place",
            "Place image",
            "{data (base64) | path, x?, y?, width?, height?, drag? ([x, y] where a drag from x, y ended: the image takes the box the drag spans at its proportions, in place of width and height), parent?, name? (default Image), target? (an existing layer: the image is added on top of its fills instead of making a layer), mode? (fill|fit|crop|tile)} → {id, image, width, height, imageProfile (its embedded colour profile; null: taken as sRGB)}",
            true,
            place_image
        ),
        spec!("frame.swapOrientation", "Swap orientation", "{ids?} (portrait ⇄ landscape: width and height trade places)", true, |s, p| {
            let ids = req_targets("frame.swapOrientation", s, p)?;
            let doc = s.doc()?;
            let sizes: Vec<(NodeId, f64, f64)> = ids.iter().filter_map(|i| doc.node(*i).map(|n| (*i, n.width, n.height))).collect();
            for (i, w, h) in sizes {
                super::arrange::resize_cmd(s, &json!({"ids": [i], "width": h, "height": w}))?;
            }
            ok()
        }),
        spec!("frame.presets", "List frame presets", "{}", false, |_, _| {
            Ok(Value::Array(FRAME_PRESETS.iter().map(|(c, n, w, h)| json!({"category": c, "name": n, "width": w, "height": h})).collect()))
        }),
        spec!(
            "frame.addBeside",
            "Add frame beside",
            "{id? (a frame placed on the page; default: the one selected), empty? (true: an empty frame of its size instead of a copy)} → {id}  the copy (edit.duplicate) or empty frame goes to its right and is selected: in the first clear part of its row that holds it, before the next frame, section or layer at least half its width, at the spacing of the frames around (at most 100) or centred with less, nothing moving; else at the gap to its nearest neighbour in its row (right side first, else 100), the layers to its right that share its row moving right to make room; one undo step",
            true,
            add_beside
        ),
    ]
}

/// `frame.addBeside`, the "+" beside a frame on the page: a copy of it (or, `empty`, a frame of its
/// size) to its right, its neighbours on that side pushed aside where there is too little room.
fn add_beside(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "frame.addBeside";
    let [id] = req_targets(CMD, s, p)?[..] else { return Err(bad(CMD, "takes one frame")) };
    let doc = s.doc()?;
    let n = doc.get(id)?;
    let page = n.parent.filter(|q| doc.node(*q).is_some_and(Node::is_page));
    let (Some(page), NodeKind::Frame) = (page, &n.kind) else { return Err(bad(CMD, "takes a frame placed directly on the page")) };
    let b = doc.world_bounds(id).ok_or_else(|| bad(CMD, "the frame has no bounds"))?;
    // The other visible layers of its row: those that overlap it from top to bottom. Hidden ones
    // neither set the spacing nor move.
    let row: Vec<(NodeId, figcraft_geom::Rect)> = doc
        .get(page)?
        .children
        .iter()
        .filter(|c| **c != id && doc.node(**c).is_some_and(|n| n.visible))
        .filter_map(|c| Some((*c, doc.world_bounds(*c)?)))
        .filter(|(_, r)| r.y0 < b.y1 && r.y1 > b.y0)
        .collect();
    let rects: Vec<_> = row.iter().map(|(_, r)| *r).collect();
    let frames: Vec<_> = row.iter().filter(|(c, _)| doc.node(*c).is_some_and(|n| n.kind.is_frame_like())).map(|(_, r)| *r).collect();
    // A section or a large layer ends the gap beside the frame as a frame does; a note in it doesn't.
    let ends_gap = |c: NodeId, r: &figcraft_geom::Rect| {
        let large = r.width() >= b.width() / 2.0;
        large || doc.node(c).is_some_and(|n| n.kind.is_frame_like() || matches!(n.kind, NodeKind::Section { .. }))
    };
    let gap_end = row.iter().filter(|(c, r)| is_right_of(b, r) && ends_gap(*c, r)).map(|(_, r)| r.x0).min_by(f64::total_cmp);
    let right: Vec<NodeId> = row.iter().filter(|(_, r)| is_right_of(b, r)).map(|(c, _)| *c).collect();
    let locked = right.iter().any(|c| doc.node(*c).is_some_and(|n| n.locked));
    let Room { at, push } = room_beside(b, &rects, &frames, gap_end, locked);
    // A locked layer is never moved for another; pushing the rest past it would overlap it.
    if push > 0.0 && locked {
        return Err(EngineError::Disabled(CMD.into(), "a locked layer to its right is in the way".into()));
    }
    // A layer that stays (it starts left of the frame's right edge) but reaches into the new
    // frame's place would end up under it.
    if row.iter().any(|(c, r)| !right.contains(c) && r.x0 < at + b.width() && r.x1 > at + ROUNDING) {
        return Err(EngineError::Disabled(CMD.into(), "a layer reaching past its right edge is in the way".into()));
    }
    let step = at - b.x0;
    let index = doc.index_in_parent(id).map(|i| i + 1);
    let (w, h, transform) = (n.width, n.height, n.transform);
    let empty = boolean(p, "empty") == Some(true);
    let doc = s.doc_mut()?;
    if push > 0.0 {
        for c in &right {
            super::arrange::move_world(doc, *c, push, 0.0)?;
        }
    }
    // Run in this command, not through `execute`, so the push and the new frame are one undo step.
    let made = if empty {
        let made = frame_create(s, &json!({"x": 0, "y": 0, "width": w, "height": h, "parent": page, "index": index}))?["id"].clone();
        // The frame's size and turn, where a copy would go.
        let nid = crate::params::id_of(&made).ok_or_else(|| bad(CMD, "no frame made"))?;
        s.doc_mut()?.get_mut(nid)?.transform = figcraft_geom::Affine::translate((step, 0.0)) * transform;
        made
    } else {
        super::edit::duplicate(s, &json!({"ids": [id], "dx": step, "dy": 0}))?["ids"][0].clone()
    };
    Ok(json!({"id": made}))
}

/// Less than this is rounding, which must not move a layer or stop at a locked one.
const ROUNDING: f64 = 1e-6;

/// Whether a layer at `r` lies to the right of the frame at `b`, touching it at most.
fn is_right_of(b: figcraft_geom::Rect, r: &figcraft_geom::Rect) -> bool {
    r.x0 + ROUNDING >= b.x1
}

/// Where a copy goes to the right of a frame.
struct Room {
    /// The copy's left edge.
    at: f64,
    /// How far the layers on the right move to make room for it.
    push: f64,
}

/// The room for a copy of the frame at `b` to its right: the first clear part of the `row` before
/// `gap_end` that holds it, at the spacing of the `frames` or centred with less. Without one the row
/// moves by what is missing. Beside a `locked` layer, a part that only just holds the copy will do.
fn room_beside(b: figcraft_geom::Rect, row: &[figcraft_geom::Rect], frames: &[figcraft_geom::Rect], gap_end: Option<f64>, locked: bool) -> Room {
    const DEFAULT: f64 = 100.0;
    // The least space on both sides of the copy that is worth keeping the row in place for.
    const USABLE: f64 = 10.0;
    let left_gap = |of: &[figcraft_geom::Rect]| of.iter().filter(|r| r.x1 <= b.x0).map(|r| b.x0 - r.x1).min_by(f64::total_cmp);
    let Some(next) = row.iter().filter(|r| is_right_of(b, r)).map(|r| r.x0).min_by(f64::total_cmp) else {
        return Room { at: b.x1 + left_gap(row).unwrap_or(DEFAULT), push: 0.0 };
    };
    // Between the next two frames on the right: `next` may be another layer close to one of them.
    let next_frame = frames.iter().filter(|r| is_right_of(b, r)).min_by(|p, q| p.x0.total_cmp(&q.x0));
    let past_next = next_frame.and_then(|f| frames.iter().filter(|r| is_right_of(*f, r)).map(|r| r.x0 - f.x1).min_by(f64::total_cmp));
    let spacing = left_gap(frames).into_iter().chain(past_next).fold(DEFAULT, f64::min).max(0.0);
    let parts = clear_parts(b, row, gap_end);
    let part_with = |space: f64| parts.iter().find(|(from, to)| to - from + ROUNDING >= b.width() + 2.0 * space);
    let part = part_with(spacing.min(USABLE)).or_else(|| part_with(0.0).filter(|_| locked));
    if let Some((from, to)) = part {
        let centred = ((to - from - b.width()) / 2.0).max(0.0);
        return Room { at: from + spacing.min(centred), push: 0.0 };
    }
    let gap = next - b.x1;
    if gap + ROUNDING < b.width() {
        return Room { at: next, push: b.width() + gap };
    }
    // Past the layers that reach over the frame's right edge and stay.
    let clear_from = row.iter().filter(|r| !is_right_of(b, r)).map(|r| r.x1).fold(b.x1, f64::max).min(next);
    let spacing = spacing.min(gap);
    Room { at: clear_from + spacing, push: b.width() + 2.0 * spacing - (next - clear_from) }
}

/// The parts, from left to right, that the `row` leaves clear past the frame at `b`, up to `gap_end` or
/// else the last layer.
fn clear_parts(b: figcraft_geom::Rect, row: &[figcraft_geom::Rect], gap_end: Option<f64>) -> Vec<(f64, f64)> {
    let end = gap_end.unwrap_or(f64::INFINITY);
    let mut layers: Vec<_> = row.iter().filter(|r| r.x1 > b.x1 && r.x0 <= end).collect();
    layers.sort_by(|p, q| p.x0.total_cmp(&q.x0));
    let mut clear_from = b.x1;
    let mut parts = Vec::new();
    for layer in layers {
        if layer.x0 > clear_from {
            parts.push((clear_from, layer.x0));
        }
        clear_from = clear_from.max(layer.x1);
    }
    parts
}

/// The top-most frame-like (or section) node on the page containing page point `pt`,
/// excluding `exclude` and their descendants.
pub fn frame_at(doc: &Document, page: NodeId, pt: Point, exclude: &[NodeId]) -> Option<NodeId> {
    /// `locked`: inside an instance, where only slots (and what's in them) take layers.
    fn rec(doc: &Document, id: NodeId, pt: Point, exclude: &[NodeId], depth: usize, locked: bool) -> Option<NodeId> {
        if depth > 128 || exclude.contains(&id) {
            return None;
        }
        let n = doc.node(id)?;
        // Board objects (stickies, shapes with text) never take layers in.
        if !n.visible || n.locked || n.is_board_atom() {
            return None;
        }
        let is_container = n.kind.is_frame_like() || matches!(n.kind, NodeKind::Section { .. });
        let inside = doc.world_bounds(id).is_some_and(|b| b.contains(pt)) && {
            let inv = doc.world_transform(id).inverse();
            n.local_rect().contains(inv * pt)
        };
        if is_container && !inside {
            return None;
        }
        let locked = crate::components::locks_children(doc, id, locked);
        for c in n.children.iter().rev() {
            if let Some(f) = rec(doc, *c, pt, exclude, depth + 1, locked) {
                return Some(f);
            }
        }
        (is_container && inside && !locked).then_some(id)
    }
    let p = doc.node(page)?;
    p.children.iter().rev().find_map(|c| rec(doc, *c, pt, exclude, 0, false))
}

pub fn kind_for(t: &str) -> Option<(NodeKind, &'static str)> {
    Some(match t.to_ascii_lowercase().as_str() {
        "rectangle" | "rect" => (NodeKind::Rectangle, "Rectangle"),
        "ellipse" | "circle" | "oval" => (NodeKind::Ellipse { start: 0.0, sweep: std::f64::consts::TAU, inner: 0.0 }, "Ellipse"),
        "polygon" | "triangle" => (NodeKind::Polygon { count: 3 }, "Polygon"),
        "star" => (NodeKind::Star { count: 5, inner_ratio: 0.38 }, "Star"),
        "line" => (NodeKind::Line, "Line"),
        "arrow" => (NodeKind::Line, "Arrow"),
        "vector" | "path" => (NodeKind::Vector { network: VectorNetwork::default().into() }, "Vector"),
        "text" => (NodeKind::Text(TextData::default().into()), "Text"),
        "frame" => (NodeKind::Frame, "Frame"),
        "section" => (NodeKind::Section { contents_hidden: false }, "Section"),
        "component" => (NodeKind::Component { description: String::new(), props: Default::default(), prop_order: Vec::new() }, "Component"),
        "group" => (NodeKind::Group, "Group"),
        "slice" => (NodeKind::Slice, "Slice"),
        "document" => (NodeKind::Frame, "Document"),
        _ => return None,
    })
}

/// Make `node` a Markdown document of `source`. A name the caller chose (`named`), even
/// "Document 3", is marked as given by hand, so Rename layers keeps it.
fn init_document(node: &mut Node, source: String, named: bool) {
    crate::markdown_doc::init(node, source);
    if named {
        super::edit::rename_content::mark_named(node);
    }
}

fn create_kind(s: &mut Session, p: &Value, t: &str) -> Result<Value> {
    let mut p = p.clone();
    if let Some(o) = p.as_object_mut() {
        o.insert("type".into(), json!(t));
    }
    create(s, &p)
}

/// Parse SVG path data (`M L H V C S Q T A Z`, absolute and relative) into a bezier path.
pub fn parse_path_data(d: &str) -> Option<figcraft_geom::BezPath> {
    figcraft_geom::svg_path(d).ok()
}

/// A vector's geometry made from SVG path data (see [`path_network`]).
pub(crate) struct PathShape {
    /// The network, with the path's own box moved to the origin and scaled to the size asked for.
    pub network: VectorNetwork,
    pub width: f64,
    pub height: f64,
    /// Where the path's own box starts in its coordinates (unscaled).
    pub offset: (f64, f64),
}

/// The network SVG path data `d` draws, for `node.create` and `node.set`: the path's own box moves
/// to the origin, and `width`/`height` scale it as [`vector_scale`] says. Data that doesn't parse
/// or draws nothing is refused.
pub(crate) fn path_network(cmd: &str, d: &str, width: Option<f64>, height: Option<f64>) -> Result<PathShape> {
    use figcraft_geom::Shape;
    let empty = || bad(cmd, "`path` draws nothing: a vector needs a visible line or area");
    let mut path = figcraft_geom::svg_path(d).map_err(|e| {
        if e.contains("too large") { bad(cmd, "`path` has coordinates too large to draw") } else { bad(cmd, "`path` is not valid SVG path data") }
    })?;
    let bb = path.bounding_box();
    if !(bb.x0.is_finite() && bb.y0.is_finite() && bb.width().is_finite() && bb.height().is_finite()) {
        return Err(bad(cmd, "`path` has coordinates too large to draw"));
    }
    if bb.width() <= 1e-9 && bb.height() <= 1e-9 {
        return Err(empty());
    }
    path.apply_affine(figcraft_geom::Affine::translate((-bb.x0, -bb.y0)));
    let (sx, sy) = vector_scale(width, height, bb.width(), bb.height(), "a path").map_err(|e| bad(cmd, e))?;
    if sx != 1.0 || sy != 1.0 {
        path.apply_affine(figcraft_geom::Affine::scale_non_uniform(sx, sy));
    }
    let network = VectorNetwork::from_path(&path);
    if network.segments.is_empty() {
        return Err(empty());
    }
    Ok(PathShape { network, width: bb.width() * sx, height: bb.height() * sy, offset: (bb.x0, bb.y0) })
}

/// How much a vector's path is scaled to take the size asked for: with both sides, each scales
/// independently (as resizing a vector does); with one, the other keeps its proportion. A size on
/// an axis the geometry has none of is an error unless it is 0 (a line's height), and a size of 0
/// or less on an axis it has is refused rather than flattening it.
fn vector_scale(width: Option<f64>, height: Option<f64>, bw: f64, bh: f64, what: &str) -> std::result::Result<(f64, f64), String> {
    let fit = |asked: Option<f64>, have: f64, axis: &str| match asked {
        None => Ok(1.0),
        Some(a) if have <= 1e-9 => {
            if a == 0.0 {
                Ok(1.0)
            } else {
                Err(format!("`{axis}` can't size {what} with no {} extent", if axis == "width" { "horizontal" } else { "vertical" }))
            }
        }
        Some(a) if a > 0.0 && (a / have).is_finite() => Ok(a / have),
        Some(_) => Err(format!("`{axis}` must be a positive, finite size: 0 or less would flatten {what}")),
    };
    Ok(match (width, height) {
        (Some(_), Some(_)) => (fit(width, bw, "width")?, fit(height, bh, "height")?),
        (Some(_), None) => {
            let s = fit(width, bw, "width")?;
            (s, s)
        }
        (None, Some(_)) => {
            let s = fit(height, bh, "height")?;
            (s, s)
        }
        (None, None) => (1.0, 1.0),
    })
}

/// A fixed-size text (auto-resize `none`/`truncate` in `props`) is measured as auto-height
/// before `props` are applied, so the measured height overwrites the top-level `height`. Put
/// the top-level `height` back through the normal command path, unless `props` set a height
/// of their own (which wins).
fn keep_fixed_text_height(cmd: &str, doc: &mut Document, nid: NodeId, p: &Value) -> Result<()> {
    if let Some(h) = num(p, "height")
        && get(p, "props").and_then(Value::as_object).is_none_or(|o| !o.contains_key("height") && !o.contains_key("h"))
        && doc
            .node(nid)
            .is_some_and(|n| matches!(&n.kind, NodeKind::Text(t) if matches!(t.auto_resize, TextAutoResize::None | TextAutoResize::Truncate)))
    {
        let mut fixed = serde_json::Map::new();
        fixed.insert("height".into(), json!(h));
        // With the proportions locked, `apply` would treat a lone height as a linked resize and
        // rescale the width; pin the current width so the box keeps it. The width key does not
        // change a fixed text's mode (`fix_size` leaves None/Truncate alone).
        if let Some(n) = doc.node(nid)
            && n.constrain_proportions
            && n.width.is_finite()
        {
            fixed.insert("width".into(), json!(n.width));
        }
        // The width pin also re-fixes the horizontal sizing; keep what the props asked for.
        let sizing_h = doc.node(nid).map(|n| n.child_layout.sizing_h);
        super::props::apply(cmd, doc, nid, &fixed)?;
        if let Some(sizing_h) = sizing_h {
            doc.get_mut(nid)?.child_layout.sizing_h = sizing_h;
        }
    }
    Ok(())
}

/// `node.create`: the layer, then each of its `children` inside it (each a `node.create` params
/// object, with children of its own), in one command so one undo step. The result mirrors the
/// tree: `{id, children: [{id, children: […]}, …]}`, so a batch step names any layer in it with a
/// `field` path (`children/1/id`). A refused child names its place (`children[1].children[0]: …`)
/// and nothing is made.
pub fn create(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "node.create";
    let mut out = create_layer(s, p)?;
    let Some(kids) = get(p, "children") else { return Ok(out) };
    let Value::Array(kids) = kids else { return Err(bad(cmd, "`children` must be a list of node.create params")) };
    // The path of the child the error came from, in front of the error.
    let at = |i: usize, e: crate::EngineError| match e {
        crate::EngineError::BadParams { cmd, msg } => {
            let msg = if msg.starts_with("children[") { format!("children[{i}].{msg}") } else { format!("children[{i}]: {msg}") };
            crate::EngineError::BadParams { cmd, msg }
        }
        other => other,
    };
    let mut made = Vec::with_capacity(kids.len());
    for (i, kid) in kids.iter().enumerate() {
        let Value::Object(kid) = kid else { return Err(at(i, bad(cmd, "a child is a node.create params object"))) };
        if kid.contains_key("parent") {
            return Err(at(i, bad(cmd, "a child's parent is the layer it is listed under: leave `parent` out")));
        }
        let mut kid = kid.clone();
        kid.insert("parent".into(), out["id"].clone());
        kid.insert("select".into(), json!(false));
        let kid = Value::Object(kid);
        made.push(super::refuse_unknown_params(cmd, &kid).and_then(|()| create(s, &kid)).map_err(|e| at(i, e))?);
    }
    out["children"] = Value::Array(made);
    Ok(out)
}

fn create_layer(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "node.create";
    let t = string(p, "type").ok_or_else(|| bad(cmd, "`type` is required"))?;
    let (mut kind, base) = kind_for(&t).ok_or_else(|| bad(cmd, format!("unknown type `{t}`")))?;
    let page = s.page()?;
    let parent = crate::params::opt_id(cmd, p, "parent")?.unwrap_or(page);
    let doc = s.doc()?;
    let pn = doc.get(parent)?;
    if !pn.kind.is_container() {
        let name = pn.name.trim();
        let what = if name.is_empty() { pn.kind.type_name().to_string() } else { format!("{} \"{}\"", pn.kind.type_name(), name) };
        return Err(bad(cmd, format!("{parent} ({what}) can't contain layers")));
    }
    if pn.markdown.is_some() {
        return Err(bad(cmd, crate::markdown_doc::NO_LAYERS_IN));
    }
    if base == "Section" && !doc.takes_sections(parent) {
        return Err(bad(cmd, "sections go on the page or in other sections"));
    }
    // X and Y are in the frame's space: a group parent has none of its own.
    let space = if pn.kind.bounds_follow_children() { doc.frame_relative(parent) } else { figcraft_geom::Affine::IDENTITY };
    let x = num_or(p, "x", 0.0);
    let y = num_or(p, "y", 0.0);
    let (mut w, mut h) = match base {
        "Line" | "Arrow" => (num_or(p, "width", 100.0), 0.0),
        "Text" => (num_or(p, "width", 0.0), num_or(p, "height", 0.0)),
        "Frame" | "Component" => (num_or(p, "width", 100.0), num_or(p, "height", 100.0)),
        "Section" => (num_or(p, "width", 400.0), num_or(p, "height", 300.0)),
        // As tall as its blocks: the layout pass sets the height.
        "Document" => (num_or(p, "width", figcraft_doc::MD_WIDTH), 2.0 * figcraft_doc::MD_PAD),
        _ => (num_or(p, "width", 100.0), num_or(p, "height", 100.0)),
    };
    let markdown = match get(p, "markdown") {
        None | Some(Value::Null) => None,
        Some(_) if base != "Document" => return Err(bad(cmd, "`markdown` is for a document")),
        Some(v) => Some(crate::markdown_doc::source_of(cmd, v)?),
    };
    // Vectors: path data or points define the shape and its box. `width`/`height`, when asked
    // for, scale the geometry: both sides independently, one side proportionally.
    let mut offset = (0.0, 0.0);
    let asked = (num(p, "width"), num(p, "height"));
    if let NodeKind::Vector { network } = &mut kind {
        if let Some(d) = string(p, "path") {
            let shape = path_network(cmd, &d, asked.0, asked.1)?;
            *network = (shape.network).into();
            if boolean(p, "closed") == Some(false) {
                network.regions.clear();
            }
            (w, h, offset) = (shape.width, shape.height, shape.offset);
        } else if let Some(Value::Array(pts)) = get(p, "points") {
            let pts: Vec<Point> = pts
                .iter()
                .map(|v| {
                    let xy = v.as_array().filter(|a| a.len() == 2)?;
                    Some(Point::new(f64_of(&xy[0])?, f64_of(&xy[1])?))
                })
                .collect::<Option<_>>()
                .ok_or_else(|| bad(cmd, "`points` entries must be numeric [x, y] pairs"))?;
            if pts.len() < 2 {
                return Err(bad(cmd, "`points` needs at least two [x, y] pairs"));
            }
            let bb = figcraft_geom::points_bounds(pts.iter().copied()).unwrap_or_default();
            if bb.width() <= 1e-9 && bb.height() <= 1e-9 {
                return Err(bad(cmd, "`points` draws nothing: a vector needs a visible line or area"));
            }
            let (sx, sy) = vector_scale(asked.0, asked.1, bb.width(), bb.height(), "a point set").map_err(|e| bad(cmd, e))?;
            let local: Vec<Point> = pts.iter().map(|q| Point::new((q.x - bb.x0) * sx, (q.y - bb.y0) * sy)).collect();
            *network = VectorNetwork::from_points(&local, boolean(p, "closed").unwrap_or(false)).into();
            w = bb.width() * sx;
            h = bb.height() * sy;
            offset = (bb.x0, bb.y0);
        }
    }
    if let NodeKind::Text(td) = &mut kind {
        td.characters = super::props::normalize_line_endings(&string(p, "text").or_else(|| string(p, "characters")).unwrap_or_default());
        if w > 0.0 {
            td.auto_resize = TextAutoResize::Height;
        }
    }
    let name = string(p, "name").unwrap_or_else(|| {
        if let NodeKind::Text(td) = &kind
            && let Some(first) = super::props::text_layer_name(&td.characters)
        {
            return first;
        }
        if matches!(base, "Frame" | "Section" | "Component" | "Group" | "Document") {
            s.doc().map(|d| d.next_name(base)).unwrap_or_else(|_| base.to_string())
        } else {
            base.to_string()
        }
    });
    // In the app (it has a theme), text that names no fill is readable on its page: white on a
    // dark one. Headless sessions make the same thing everywhere.
    let asks_fill = get(p, "props").is_some_and(|o| ["fill", "fills", "fillStyle"].iter().any(|k| o.get(k).is_some()));
    let app_text = s.ui_dark.is_some() && base == "Text" && !asks_fill;
    let ds = s.ds_mut()?;
    let doc = ds.doc_mut();
    let nid = doc.alloc_id();
    let mut node = if base == "Section" { Node::new_section(nid, name, w, h) } else { Node::new(nid, kind, name, w, h) };
    if app_text && let Some(fills) = crate::tools::readable_text_fills(doc, parent) {
        node.fills = fills;
    }
    node.transform = space.inverse() * figcraft_geom::Affine::translate((x + offset.0, y + offset.1));
    if base == "Arrow" {
        node.stroke.cap_end = StrokeCap::LineArrow;
    }
    if base == "Document" {
        init_document(&mut node, markdown.unwrap_or_default(), string(p, "name").is_some());
    }
    if let NodeKind::Text(_) = node.kind
        && let Some((tw, th)) = figcraft_text::auto_size(&node)
    {
        node.width = tw;
        node.height = th;
    }
    let index = crate::params::opt_index(cmd, p, "index")?;
    doc.insert(node, parent, index)?;
    if let Some(Value::Object(props)) = get(p, "props") {
        super::props::apply(cmd, doc, nid, props)?;
        // An auto layout frame hugs the axes the caller left unset — the incumbent's default, and
        // the difference between a card and a 100pt-tall box that silently clips its rows.
        // Explicit width/height and explicit sizing keep their fixed/fill behaviour.
        if doc.node(nid).is_some_and(|n| n.layout.is_some()) {
            let asked = |axis: &str, keys: &[&str]| {
                let long = if axis == "h" { "width" } else { "height" };
                let short = if axis == "h" { "w" } else { "h" };
                num(p, long).is_some() || props.contains_key(long) || props.contains_key(short) || keys.iter().any(|k| props.contains_key(*k))
            };
            if let Some(n) = doc.node_mut(nid) {
                if !asked("h", &["sizingH", "layoutSizingHorizontal"]) {
                    n.child_layout.sizing_h = Sizing::Hug;
                }
                if !asked("v", &["sizingV", "layoutSizingVertical"]) {
                    n.child_layout.sizing_v = Sizing::Hug;
                }
            }
        }
    }
    keep_fixed_text_height(cmd, doc, nid, p)?;
    // A family that isn't installed, or a `fontStyle` it lacks, draws in another face, the same as
    // `node.set` says.
    let warnings = match get(p, "props") {
        Some(Value::Object(props)) if doc.node(nid).is_some_and(|n| n.kind.text().is_some()) => super::edit::font_warnings(doc, &[nid], props),
        _ => Vec::new(),
    };
    if boolean(p, "select").unwrap_or(true) {
        ds.selection = vec![nid];
    }
    if warnings.is_empty() { Ok(json!({"id": nid})) } else { Ok(json!({"id": nid, "warnings": warnings})) }
}

fn frame_create(s: &mut Session, p: &Value) -> Result<Value> {
    let mut q = p.clone();
    if let Some(name) = string(p, "preset") {
        let (_, pname, w, h) = FRAME_PRESETS
            .iter()
            .find(|(_, n, _, _)| n.eq_ignore_ascii_case(&name))
            .ok_or_else(|| bad("frame.create", format!("unknown preset `{name}`")))?;
        if let Some(o) = q.as_object_mut() {
            o.entry("width").or_insert(json!(w));
            o.entry("height").or_insert(json!(h));
            o.entry("name").or_insert(json!(pname));
        }
        // No position on the page: beside the right-most top-level layer, else in the view.
        if num(p, "x").is_none() && num(p, "y").is_none() && id(p, "parent").is_none() {
            let (x, y) = free_spot(s, *w, *h)?;
            if let Some(o) = q.as_object_mut() {
                o.insert("x".into(), json!(x));
                o.insert("y".into(), json!(y));
            }
        }
    }
    if let Some(o) = q.as_object_mut() {
        o.insert("type".into(), json!("frame"));
    }
    create(s, &q)
}

/// Where a new top-level frame of `w`×`h` goes: 100 to the right of the right-most top-level
/// layer (top-aligned with it), or centred in the view on an empty page.
fn free_spot(s: &Session, w: f64, h: f64) -> Result<(f64, f64)> {
    let ds = s.ds()?;
    let doc = &ds.doc;
    let right_most = doc
        .node(ds.page)
        .map(|pg| pg.children.iter().filter_map(|c| doc.world_bounds(*c)).collect::<Vec<_>>())
        .unwrap_or_default()
        .into_iter()
        .filter(|b| b.x1.is_finite() && b.y0.is_finite())
        .max_by(|a, b| a.x1.total_cmp(&b.x1));
    Ok(match right_most {
        Some(b) => ((b.x1 + 100.0).round(), b.y0.round()),
        None => ((ds.view.cx - w / 2.0).round(), (ds.view.cy - h / 2.0).round()),
    })
}

/// An image file to place: no larger than a document takes an image from outside (#1114).
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn read_path(path: &str) -> Result<Vec<u8>> {
    crate::file_access::read_capped(path, figcraft_doc::ImageData::MAX_BYTES)
}

#[cfg(target_arch = "wasm32")]
pub(super) fn read_path(path: &str) -> Result<Vec<u8>> {
    Err(crate::EngineError::Other(format!("{path}: files can't be read in the browser")))
}

/// Register image `bytes` with `doc`, as [`figcraft_format::add_image`] does, once they prove to
/// decode: their header alone can look fine on a damaged file, which would then show as an empty
/// box with nothing said (#1474). The decode is the renderer's own, cached, so drawing the image
/// next doesn't repeat it. Videos (a WebM's refusal included) and camera raw files go the same
/// way. Returns the hash and pixel size, or why the file can't be used.
pub fn add_readable_image(doc: &mut Document, bytes: Vec<u8>) -> std::result::Result<(String, u32, u32), String> {
    let known = doc.images.contains_key(&figcraft_format::image_hash(&bytes));
    let (hash, w, h) = figcraft_format::add_image(doc, bytes).map_err(|e| e.to_string())?;
    let pixels = figcraft_render::images::get(&hash, doc.images.get(&hash), &ImageFilters::default(), doc.color_profile);
    if pixels.is_none() {
        if !known {
            doc.images.remove(&hash);
        }
        return Err("this image can't be read: the file is damaged or too large".into());
    }
    Ok((hash, w, h))
}

/// The image `cmd` was given: `data` (base64) or a `path`, whose size is capped.
pub(crate) fn image_bytes(cmd: &str, p: &Value) -> Result<Vec<u8>> {
    if let Some(b64) = string(p, "data") {
        use base64::Engine as _;
        let b64 = b64.split_once(',').map(|(_, d)| d.to_string()).unwrap_or(b64);
        base64::engine::general_purpose::STANDARD.decode(b64.trim()).map_err(|e| bad(cmd, format!("`data`: {e}")))
    } else if let Some(path) = string(p, "path") {
        read_path(&path)
    } else {
        Err(bad(cmd, "pass `data` (base64) or `path`"))
    }
}

/// Layers that can show an image inside their own outline.
pub fn accepts_image_fill(kind: &NodeKind) -> bool {
    kind.is_shape() || kind.is_frame_like() || matches!(kind, NodeKind::Text(_) | NodeKind::BooleanOp { .. })
}

/// Add an image fill on top of the layer's fills: the others keep their place and variable
/// bindings; a linked fill style no longer describes the list, so the link goes.
fn add_image_fill(node: &mut Node, image: String, mode: ImageScaleMode) {
    node.fills.push(Paint::image(image, mode));
    node.styles.fill = None;
}

/// The box a drag from `from` to `to` places an image of proportions `aspect` (width over height)
/// in: from the press towards where it ended, as large as the drag reaches across or down,
/// whichever is further. A preview of the drag draws the same box. Without proportions (`aspect`
/// not a positive number), the dragged area itself.
pub fn drag_box(from: Point, to: Point, aspect: f64) -> figcraft_geom::Rect {
    if !(aspect.is_finite() && aspect > 0.0) {
        return figcraft_geom::Rect::from_points(from, to);
    }
    let (dx, dy) = (to.x - from.x, to.y - from.y);
    let width = dx.abs().max(dy.abs() * aspect);
    figcraft_geom::Rect::from_points(from, Point::new(from.x + width.copysign(dx), from.y + (width / aspect).copysign(dy)))
}

/// `drag` ([x, y], where a drag from `x`, `y` ended), refused with `width` or `height`.
fn drag_end(cmd: &str, p: &Value) -> Result<Option<Point>> {
    let Some(drag) = p.get("drag") else { return Ok(None) };
    let xy = drag.as_array().map(|a| a.iter().map(Value::as_f64).collect::<Vec<_>>()).unwrap_or_default();
    match xy[..] {
        _ if p.get("width").is_some() || p.get("height").is_some() => Err(bad(cmd, "pass `drag`, or `width` and `height`, not both")),
        [Some(x), Some(y)] if x.is_finite() && y.is_finite() => Ok(Some(Point::new(x, y))),
        _ => Err(bad(cmd, "`drag` is [x, y]")),
    }
}

/// Image `bytes` as placing one takes them: prepared as the document keeps them (a camera raw file
/// developed), with their pixel size, which give a placed layer its proportions. A preview of an
/// image still to place shows these.
pub fn image_to_place(bytes: Vec<u8>) -> std::result::Result<figcraft_doc::ImageData, String> {
    let (bytes, w, h) = figcraft_format::prepare_image(bytes).map_err(|e| e.to_string())?;
    Ok(figcraft_doc::ImageData::new(std::sync::Arc::new(bytes), w, h))
}

/// Place an image as a rectangle with an image fill (Figma's image layer).
pub fn place_image(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "image.place";
    let target = opt_id(cmd, p, "target")?;
    if let Some(id) = target {
        let node = s.doc()?.node(id).ok_or(crate::EngineError::NoNode(id))?;
        if !accepts_image_fill(&node.kind) {
            return Err(bad(cmd, "`target` must be a layer that can have a fill"));
        }
    }
    let drag = drag_end(cmd, p)?;
    let bytes = image_bytes(cmd, p)?;
    let mode = match string(p, "mode").unwrap_or_default().to_ascii_lowercase().as_str() {
        "fit" => ImageScaleMode::Fit,
        "crop" => ImageScaleMode::Crop,
        "tile" => ImageScaleMode::Tile,
        _ => ImageScaleMode::Fill,
    };
    if let Some(id) = target {
        let doc = s.doc_mut()?;
        let (hash, _, _) = add_readable_image(doc, bytes).map_err(crate::EngineError::Other)?;
        let profile = figcraft_render::images::profile_name(&hash, doc.images.get(&hash));
        let node = doc.get_mut(id)?;
        add_image_fill(node, hash.clone(), mode);
        return Ok(json!({"id": id, "image": hash, "width": node.width, "height": node.height, "imageProfile": profile}));
    }
    let page = s.page()?;
    let parent = crate::params::opt_id(cmd, p, "parent")?.unwrap_or(page);
    let ds = s.ds_mut()?;
    let doc = ds.doc_mut();
    let density = figcraft_format::pixel_density(&bytes);
    let (hash, iw, ih) = add_readable_image(doc, bytes).map_err(crate::EngineError::Other)?;
    let profile = figcraft_render::images::profile_name(&hash, doc.images.get(&hash));
    let (placed_w, placed_h) = figcraft_format::placed_size(iw, ih, density, PLACED_IMAGE_MAX_SIDE);
    let mut at = Point::new(num_or(p, "x", 0.0), num_or(p, "y", 0.0));
    let (w, h) = match drag {
        Some(to) => {
            let b = drag_box(at, to, placed_w / placed_h.max(f64::MIN_POSITIVE));
            at = Point::new(b.x0, b.y0);
            (b.width().max(1.0), b.height().max(1.0))
        }
        None => {
            let w = num(p, "width").unwrap_or(placed_w);
            (w, num(p, "height").unwrap_or(if num(p, "width").is_some() { w * f64::from(ih) / f64::from(iw).max(1.0) } else { placed_h }))
        }
    };
    let nid = doc.alloc_id();
    let name = string(p, "name").unwrap_or_else(|| "Image".into());
    let mut node = Node::new(nid, NodeKind::Rectangle, name, w, h);
    node.transform = figcraft_geom::Affine::translate((at.x, at.y));
    node.fills = vec![Paint::image(hash.clone(), mode)];
    doc.insert(node, parent, None)?;
    ds.selection = vec![nid];
    let _ = ok;
    Ok(json!({"id": nid, "image": hash, "width": w, "height": h, "imageProfile": profile}))
}
