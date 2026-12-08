//! A whiteboard's mind maps as native mind maps (#2226). The file keeps a map's tree on its nodes:
//! each node but the first names its parent and its place among its siblings
//! (`diagramParentIndex`: the parent's GUID and a fractional index, ordered as `parentIndex` orders
//! layers). The shared mapper draws each node as the layer its record is (a text, or a frame
//! holding its text) and a branch the file saved as a connector. This adapter makes every map whose
//! nodes all sit in one parent FigCraft's own: each node a mind map node, a frame hugging its text
//! (its characters and colour kept, in FigCraft's node text), and each branch a board connector from
//! the parent to the child (`branch`), growing the way the first node's children lie from it: right,
//! left, both sides, or down as an org chart when they are all below it. For each link, the first
//! unlabelled connector the file draws from the parent to the child gives way to its branch; any
//! other connector between them (labelled, the other way round, one more) stays, with a note. The
//! nodes are put in their order about where FigCraft's layout puts them; the editor lays the map out
//! exactly when the file opens. A map that can't be read (a broken tree, a node that is its own
//! parent, a node without a text or turned, a node holding more than its text, nodes in different
//! parents, past the layer limit) keeps its layers, with a note.

use std::collections::{HashMap, HashSet};

use figcraft_doc::color::Color;
use figcraft_doc::geom::{Point, Rect};
use figcraft_doc::{MIND_MAX_DEPTH, MIND_MAX_NODES, MindBox, NodeId, VectorNetwork, mind_layout, mind_layout_down};
use serde_json::{Value, json};

use super::board_items::{layer_count, size_of, solid};
use super::{Kv, each_tree_layer, layer_origin, origin, translation, tree_layer_count, uncount, warn};

/// The first node's text size and the other nodes', their line height (percent) and letter
/// spacing (percent of the size), as a mind map made in FigCraft has them.
const ROOT_SIZE: f64 = 24.0;
const NODE_SIZE: f64 = 16.0;
const LINE_HEIGHT: f64 = 150.0;
const ROOT_TRACKING: f64 = -1.9;
const NODE_TRACKING: f64 = -1.1;
/// A node's least width.
const MIN_W: f64 = 8.0;
/// A node's text colour when the file gives none: the board's ink.
const INK: Color = Color::from_rgb8_const(0x1E, 0x1E, 0x1E);
/// A branch's look, as FigCraft draws one.
const BRANCH: Color = Color::from_rgb8_const(0x75, 0x75, 0x75);
const BRANCH_WEIGHT: f64 = 4.0;
/// Average advance of a glyph as a share of the text size: a node is sized before its text is
/// measured, which the editor does when the file opens.
const ADVANCE: f64 = 0.6;

/// One map read from the records: its nodes' origins breadth first (the first node first, a
/// parent always before its children, siblings in their order) and each one's parent's index.
struct Map {
    nodes: Vec<String>,
    parents: Vec<Option<usize>>,
}

/// The way a node's branch grows from its parent.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Way {
    Right,
    Left,
    Down,
}

impl Way {
    /// The sides its branch leaves the parent from and reaches the child on.
    fn sides(self) -> (&'static str, &'static str) {
        match self {
            Way::Right => ("right", "left"),
            Way::Left => ("left", "right"),
            Way::Down => ("bottom", "top"),
        }
    }
}

/// The parent a record names as a mind map node, and its place among its siblings.
fn diagram_parent(node: &Kv) -> Option<(String, String)> {
    let index = node.get("diagramParentIndex")?;
    let parent = index.get("guid").and_then(origin)?;
    let position = index.get("position").and_then(Kv::str).unwrap_or_default().to_owned();
    Some((parent, position))
}

/// The maps of `changes`, how many nodes hang from no map (their tree loops, names a parent that
/// isn't in the file, or a node names itself as its parent), and how many maps are too large or too
/// deep to lay out.
fn read_maps(changes: &[Kv]) -> (Vec<Map>, usize, usize) {
    let mut index = HashMap::new();
    let mut kids: HashMap<String, Vec<(String, usize, String)>> = HashMap::new();
    let mut named = HashSet::new();
    for (i, node) in changes.iter().enumerate() {
        let Some(id) = node.get("guid").and_then(origin) else { continue };
        index.entry(id.clone()).or_insert(i);
        let Some((parent, position)) = diagram_parent(node) else { continue };
        // A node that is its own parent is no first node: it and everything under it hang from
        // nothing, and keep their layers.
        if named.insert(id.clone()) && parent != id {
            kids.entry(parent).or_default().push((position, i, id));
        }
    }
    if kids.is_empty() {
        return (Vec::new(), named.len(), 0);
    }
    for list in kids.values_mut() {
        list.sort();
    }
    let mut roots: Vec<(usize, &String)> = kids.keys().filter(|k| !named.contains(*k)).filter_map(|k| Some((*index.get(k)?, k))).collect();
    roots.sort();
    let (mut maps, mut reached, mut big) = (Vec::new(), 0, 0);
    for (_, root) in roots {
        let (mut nodes, mut parents, mut depths) = (vec![root.clone()], vec![None], vec![0_usize]);
        let (mut at, mut fits) = (0, true);
        while let Some(node) = nodes.get(at).cloned() {
            for (_, _, kid) in kids.get(&node).into_iter().flatten() {
                fits &= depths[at] < MIND_MAX_DEPTH && nodes.len() < MIND_MAX_NODES;
                if !fits {
                    break;
                }
                nodes.push(kid.clone());
                parents.push(Some(at));
                depths.push(depths[at] + 1);
            }
            if !fits {
                break;
            }
            at += 1;
        }
        // Each node names one parent, so a walk from a first node meets every node once.
        reached += nodes.len() - 1;
        if fits {
            maps.push(Map { nodes, parents });
        } else {
            big += 1;
        }
    }
    (maps, named.len().saturating_sub(reached), big)
}

/// The file's connectors that may be a branch, by the layers they run from and to: those without a
/// label, in the file's order. A labelled one is a connector of its own.
fn branch_lines(changes: &[Kv]) -> HashMap<(String, String), Vec<String>> {
    let mut out: HashMap<(String, String), Vec<String>> = HashMap::new();
    for node in changes {
        if node.get("type").and_then(Kv::str) != Some("CONNECTOR") {
            continue;
        }
        let labelled = node.get("textData").and_then(|t| t.get("characters")).and_then(Kv::str).is_some_and(|t| !t.trim().is_empty());
        let end = |key: &str| node.get(key)?.get("endpointNodeID").and_then(origin);
        if let (false, Some(id), Some(a), Some(b)) = (labelled, node.get("guid").and_then(origin), end("connectorStart"), end("connectorEnd")) {
            out.entry((a, b)).or_default().push(id);
        }
    }
    out
}

/// How many of the file's connectors join each two layers (either way round, labelled or not).
fn connector_counts(changes: &[Kv]) -> HashMap<(String, String), usize> {
    let mut out = HashMap::new();
    for node in changes.iter().filter(|n| n.get("type").and_then(Kv::str) == Some("CONNECTOR")) {
        let end = |key: &str| node.get(key)?.get("endpointNodeID").and_then(origin);
        if let (Some(a), Some(b)) = (end("connectorStart"), end("connectorEnd")) {
            *out.entry(if a <= b { (a, b) } else { (b, a) }).or_default() += 1;
        }
    }
    out
}

/// For each link of a native map (`links`: the unlabelled connectors running from its parent to its
/// child), the first one drawn as a plain line gives way to the branch. Any other connector between
/// the two (labelled, the other way round, or one more) stays a connector of its own. Returns how
/// many gave way.
fn replace_branch_lines(json: &mut Value, links: &[Vec<String>], warnings: &mut Vec<String>) -> usize {
    if links.is_empty() {
        return 0;
    }
    let by_line: HashMap<&str, usize> = links.iter().enumerate().flat_map(|(l, ids)| ids.iter().map(move |id| (id.as_str(), l))).collect();
    let mut claimed = vec![false; links.len()];
    let mut removed = 0;
    each_tree_layer(json, &mut |layer| {
        let Some(children) = layer.get_mut("children").and_then(Value::as_array_mut) else { return };
        children.retain(|c| {
            let Some(&l) = layer_origin(c).and_then(|o| by_line.get(o)) else { return true };
            if c["type"] != "VECTOR" || claimed[l] {
                return true;
            }
            claimed[l] = true;
            removed += 1;
            false
        });
    });
    uncount(warnings, "connector layers import as vectors", removed);
    removed
}

/// Make the file's mind maps native mind maps. The layers that adds come out of what is left of the
/// import's `max_nodes`.
pub(super) fn native_mind_maps(msg: &Kv, json: &mut Value, warnings: &mut Vec<String>, max_nodes: usize) {
    let Some(changes) = msg.get("nodeChanges") else { return };
    let changes = changes.list();
    let (maps, broken, big) = read_maps(changes);
    warn("mind map nodes whose tree is broken import as frames with their text", broken, warnings);
    warn("mind maps too large or too deep to lay out import as frames with their text", big, warnings);
    if maps.is_empty() {
        return;
    }
    let lines = branch_lines(changes);
    let counts = connector_counts(changes);
    let mut between = 0;
    let mut room = max_nodes.saturating_sub(tree_layer_count(json));
    let (mut done, mut native, mut damaged, mut rich, mut over) = (vec![false; maps.len()], 0, 0, 0, 0);
    // The connectors that may be each native map's branches, by link.
    let mut links: Vec<Vec<String>> = Vec::new();
    each_tree_layer(json, &mut |container| {
        let Some(children) = container.get_mut("children").and_then(Value::as_array_mut) else { return };
        let at: HashMap<&str, usize> = children.iter().enumerate().filter_map(|(i, c)| Some((layer_origin(c)?, i))).collect();
        let mut made = Vec::new();
        for (m, map) in maps.iter().enumerate() {
            if done[m] || !at.contains_key(map.nodes[0].as_str()) {
                continue;
            }
            done[m] = true;
            // Every node beside the first one, or the map keeps its layers.
            let Some(slots) = map.nodes.iter().map(|o| at.get(o.as_str()).copied()).collect::<Option<Vec<usize>>>() else {
                damaged += 1;
                continue;
            };
            let (nodes, branches) = match build(children, map, &slots) {
                Ok(made) => made,
                Err(Fault::Damaged) => {
                    damaged += 1;
                    continue;
                }
                Err(Fault::Rich) => {
                    rich += 1;
                    continue;
                }
            };
            let was: usize = slots.iter().map(|&i| layer_count(&children[i])).sum();
            let is: usize = nodes.iter().map(layer_count).sum::<usize>() + branches.len();
            if is > was && is - was > room {
                over += 1;
                continue;
            }
            room = (room + was).saturating_sub(is);
            made.push((slots, nodes, branches));
            for (k, parent) in map.parents.iter().enumerate() {
                let Some(p) = parent else { continue };
                let (a, b) = (map.nodes[*p].clone(), map.nodes[k].clone());
                between += counts.get(&if a <= b { (a.clone(), b.clone()) } else { (b.clone(), a.clone()) }).copied().unwrap_or(0);
                if let Some(found) = lines.get(&(a, b)) {
                    links.push(found.clone());
                }
            }
            native += 1;
        }
        for (slots, nodes, branches) in made {
            for (i, node) in slots.into_iter().zip(nodes) {
                children[i] = node;
            }
            children.extend(branches);
        }
    });
    damaged += done.iter().filter(|d| !**d).count();
    let replaced = replace_branch_lines(json, &links, warnings);
    warn("connectors beside a mind map's branch stay connectors of their own", between.saturating_sub(replaced), warnings);
    warn("mind maps whose layers are damaged or in different frames import as frames with their text", damaged, warnings);
    warn("mind maps whose nodes hold more than their text import as frames with their layers", rich, warnings);
    warn("mind maps past the file's layer limit import as frames with their layers", over, warnings);
    warn("mind maps take FigCraft's node text sizes and branch lines", native, warnings);
}

/// One node as the file drew it.
struct Saved {
    layer: Value,
    text: Value,
    /// The node's layer is its text.
    bare: bool,
    at: Point,
    centre: Point,
    chars: String,
}

/// Why a map keeps its layers.
enum Fault {
    /// A node's layer is turned, has no text, or the layout leaves a node out.
    Damaged,
    /// A node holds more than its text (another layer, or a box drawn around it), which a mind map
    /// node can't: it would be lost.
    Rich,
}

/// Whether a layer that holds a node's text draws anything itself.
fn draws(layer: &Value) -> bool {
    let shown = |key: &str| {
        layer.get(key).and_then(Value::as_array).is_some_and(|list| list.iter().any(|p| p.get("visible").and_then(Value::as_bool) != Some(false)))
    };
    shown("fills") || shown("strokes") || shown("effects")
}

/// A node's layer: an unturned text, or an unturned layer holding only that text and drawing
/// nothing itself.
fn saved(layer: &Value) -> Result<Saved, Fault> {
    let (x, y) = translation(layer).ok_or(Fault::Damaged)?;
    let (w, h) = size_of(layer).unwrap_or((0.0, 0.0));
    let text = if layer["type"] == "TEXT" {
        if layer.get("children").and_then(Value::as_array).is_some_and(|c| !c.is_empty()) {
            return Err(Fault::Rich);
        }
        layer
    } else {
        match layer.get("children").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default() {
            [] => return Err(Fault::Damaged),
            [only] if only["type"] == "TEXT" && layer_count(only) == 1 && !draws(layer) => only,
            _ => return Err(Fault::Rich),
        }
    };
    let chars = text.get("characters").and_then(Value::as_str).ok_or(Fault::Damaged)?.to_owned();
    Ok(Saved {
        layer: layer.clone(),
        text: text.clone(),
        bare: layer["type"] == "TEXT",
        at: Point::new(x, y),
        centre: Point::new(x + w / 2.0, y + h / 2.0),
        chars,
    })
}

/// A node's size before it is measured: its longest line's estimated width by its lines.
fn estimate(chars: &str, size: f64) -> (f64, f64) {
    let lines: Vec<&str> = chars.split('\n').collect();
    let longest = lines.iter().map(|l| l.chars().count()).max().unwrap_or(0) as f64;
    ((longest * size * ADVANCE).max(MIN_W), lines.len().max(1) as f64 * size * LINE_HEIGHT / 100.0)
}

/// The map's nodes in FigCraft's form (one for each of `slots`, the nodes' places in `children`)
/// and its branches; an error when a node's layer isn't one [`saved`] reads, or the layout leaves a
/// node out.
fn build(children: &[Value], map: &Map, slots: &[usize]) -> Result<(Vec<Value>, Vec<Value>), Fault> {
    let read: Vec<Saved> = slots.iter().map(|&i| saved(&children[i])).collect::<Result<_, _>>()?;
    lay_out(map, &read).ok_or(Fault::Damaged)
}

/// [`build`] once every node is read.
fn lay_out(map: &Map, read: &[Saved]) -> Option<(Vec<Value>, Vec<Value>)> {
    let n = read.len();
    let root = read[0].centre;
    // Down as an org chart when the first node's children all lie below it; else each of them
    // grows on its side of the first node, and the nodes under it its way.
    let below = |c: Point| c.y - root.y > 0.0 && c.y - root.y >= (c.x - root.x).abs();
    let firsts: Vec<usize> = (1..n).filter(|&k| map.parents[k] == Some(0)).collect();
    let down = !firsts.is_empty() && firsts.iter().all(|&k| below(read[k].centre));
    let mut ways = vec![Way::Right; n];
    for k in 1..n {
        let p = map.parents[k]?;
        ways[k] = match () {
            () if down => Way::Down,
            () if p == 0 && read[k].centre.x < root.x => Way::Left,
            () if p == 0 => Way::Right,
            () => ways[p],
        };
    }
    // The layout orders siblings by where they are: each is put at its rank in the file's order.
    let sizes: Vec<(f64, f64)> = (0..n).map(|k| estimate(&read[k].chars, if k == 0 { ROOT_SIZE } else { NODE_SIZE })).collect();
    let mut boxes = vec![MindBox { id: NodeId(0), rect: Rect::from_origin_size(read[0].at, sizes[0]), parent: None, left: false }];
    for k in 1..n {
        let p = map.parents[k]?;
        let rank = (1..k).filter(|&j| map.parents[j] == Some(p)).count();
        let rect = if down { Rect::from_origin_size((rank as f64, 0.0), sizes[k]) } else { Rect::from_center_size((0.0, rank as f64), sizes[k]) };
        boxes.push(MindBox { id: NodeId(k as u64), rect, parent: Some(p), left: ways[k] == Way::Left });
    }
    let mut places = vec![None; n];
    places[0] = Some(read[0].at);
    for (id, p) in if down { mind_layout_down(&boxes) } else { mind_layout(&boxes) } {
        if let Some(slot) = usize::try_from(id.0).ok().and_then(|k| places.get_mut(k)) {
            *slot = Some(p);
        }
    }
    let places: Vec<Point> = places.into_iter().collect::<Option<_>>()?;
    let rects: Vec<Rect> = places.iter().zip(&sizes).map(|(p, s)| Rect::from_origin_size(*p, *s)).collect();
    let nodes: Vec<Value> = (0..n).map(|k| node_layer(&read[k], rects[k], k == 0)).collect::<Option<_>>()?;
    let ids: Vec<&str> = nodes.iter().map(|v| v["id"].as_str()).collect::<Option<_>>()?;
    let branches =
        (1..n).map(|k| map.parents[k].and_then(|p| branch_layer((ids[p], rects[p]), (ids[k], rects[k]), ways[k]))).collect::<Option<_>>()?;
    Some((nodes, branches))
}

/// A node's layer as FigCraft makes one: a frame hugging its text with no padding, the text on
/// one line growing as it is typed, the first node's larger and bold. The file's text, its colour,
/// the layer's id, source and visibility are kept.
fn node_layer(saved: &Saved, rect: Rect, root: bool) -> Option<Value> {
    let id = saved.layer.get("id")?.as_str()?.to_owned();
    let size = if root { ROOT_SIZE } else { NODE_SIZE };
    let mut text = saved.text.clone();
    let Value::Object(t) = &mut text else { return None };
    for k in ["characterStyleOverrides", "styleOverrideTable", "lineTypes", "lineIndentations", "hyperlink", "layoutPositioning", "constraints"] {
        t.remove(k);
    }
    if saved.bare {
        // The frame takes the layer's id and source.
        t.remove(craft_fig::rest::FIG_SOURCE_FIELD);
        t.insert("id".into(), json!(format!("{id};text")));
        for k in ["visible", "opacity", "locked"] {
            t.remove(k);
        }
    }
    if t.get("fills").and_then(Value::as_array).is_none_or(Vec::is_empty) {
        t.insert("fills".into(), json!([solid(INK)]));
    }
    let first = saved.chars.lines().next().unwrap_or("").chars().take(64).collect::<String>();
    t.insert("name".into(), json!(if first.trim().is_empty() { "Text".to_owned() } else { first }));
    t.insert("relativeTransform".into(), json!([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]));
    t.insert("size".into(), json!({"x": rect.width(), "y": rect.height()}));
    t.insert("layoutSizingHorizontal".into(), json!("HUG"));
    t.insert(
        "style".into(),
        json!({
            "fontSize": size,
            "fontStyle": if root { "Bold" } else { "Medium" },
            "lineHeightPercentFontSize": LINE_HEIGHT,
            "lineHeightUnit": "FONT_SIZE_%",
            "_letterSpacingPercent": if root { ROOT_TRACKING } else { NODE_TRACKING },
            "textAutoResize": "WIDTH_AND_HEIGHT",
            "textAlignHorizontal": "LEFT"
        }),
    );
    let line = size * LINE_HEIGHT / 100.0;
    let mut node = json!({
        "id": id,
        "type": "FRAME",
        "name": "Mind map node",
        "relativeTransform": [[1.0, 0.0, rect.x0], [0.0, 1.0, rect.y0]],
        "size": {"x": rect.width(), "y": rect.height()},
        "fills": [],
        "strokes": [],
        "clipsContent": false,
        "layoutMode": "HORIZONTAL",
        "itemSpacing": 0.0,
        "primaryAxisSizingMode": "AUTO",
        "counterAxisSizingMode": "AUTO",
        "paddingTop": 0.0,
        "paddingRight": 0.0,
        "paddingBottom": 0.0,
        "paddingLeft": 0.0,
        "minWidth": MIN_W,
        "minHeight": line,
        "board": {"type": "mindNode"},
        "children": [text],
    });
    for k in [craft_fig::rest::FIG_SOURCE_FIELD, "visible", "opacity", "locked"] {
        if let Some(v) = saved.layer.get(k) {
            node[k] = v.clone();
        }
    }
    Some(node)
}

/// The middle of `side` of `r`.
fn side_middle(r: Rect, side: &str) -> Point {
    match side {
        "left" => Point::new(r.x0, r.center().y),
        "right" => Point::new(r.x1, r.center().y),
        "top" => Point::new(r.center().x, r.y0),
        _ => Point::new(r.center().x, r.y1),
    }
}

/// The branch from the parent to the child (each its REST id and box) growing `way`: a board
/// connector with `branch` set, drawn straight between them until the editor routes it.
fn branch_layer((parent, from): (&str, Rect), (child, to): (&str, Rect), way: Way) -> Option<Value> {
    let (out, back) = way.sides();
    let (a, b) = (side_middle(from, out), side_middle(to, back));
    let origin = Point::new(a.x.min(b.x), a.y.min(b.y));
    let network = VectorNetwork::from_points(&[Point::new(a.x - origin.x, a.y - origin.y), Point::new(b.x - origin.x, b.y - origin.y)], false);
    Some(json!({
        "id": format!("{child};branch"),
        "type": "VECTOR",
        "name": "Connector",
        "relativeTransform": [[1.0, 0.0, origin.x], [0.0, 1.0, origin.y]],
        "size": {"x": (a.x - b.x).abs(), "y": (a.y - b.y).abs()},
        "fills": [],
        "strokes": [solid(BRANCH)],
        "strokeWeight": BRANCH_WEIGHT,
        "strokeCap": "ROUND",
        "strokeJoin": "ROUND",
        "vectorNetwork": serde_json::to_value(network).ok()?,
        "board": {
            "type": "connector",
            "from": {"node": parent, "side": out},
            "to": {"node": child, "side": back},
            "routing": if way == Way::Down { "elbow" } else { "curved" },
            "branch": true
        }
    }))
}
