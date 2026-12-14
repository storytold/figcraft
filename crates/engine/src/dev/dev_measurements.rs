//! Measurements kept on the canvas (Dev Mode): a developer places one between two layers, from a
//! side of one layer to a side of another, or across one side of a layer, and everyone who opens
//! the file sees it. Each is stored on the layer it starts from (`Node::measurements`: saved,
//! synced, undoable) and drawn from the layers' current bounds, so it follows them when they move
//! or resize. Its lines can be dragged off the layers (`offset`) and its distance replaced by text
//! of its own (`label`). One whose other layer was deleted or moved to another page is neither
//! drawn nor listed (undoing the deletion brings it back).

use figcraft_doc::{Document, Measurement, Node, NodeId, Side};
use figcraft_geom::{Point, Rect, Vec2};
use serde_json::{Value, json};

use crate::cmd::CommandSpec;
use crate::distance::{between, extension, measured, overlap_mid};
use crate::params::{get, num, opt_id, opt_index, req_index};
use crate::snap::Guide;
use crate::{EngineError, Result, Session, bad, spec};

/// Most measurements starting from one layer.
pub const MAX_PER_LAYER: usize = 64;
/// Most measurements listed or drawn for one page.
pub const MAX_LISTED: usize = 2_000;
/// Longest custom label (chars).
pub const MAX_LABEL: usize = 200;
/// Farthest a measurement's lines are dragged off the layers (page units).
pub const MAX_OFFSET: f64 = 100_000.0;

/// A measurement on a page: the layer it starts from, its index there, what it measures and the
/// lines it draws (page space).
#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    pub from: NodeId,
    pub index: usize,
    pub measurement: Measurement,
    pub lines: Vec<Guide>,
}

impl Placed {
    /// Whether it starts or ends at layer `id`.
    pub fn touches(&self, id: NodeId) -> bool {
        self.from == id || self.measurement.to == Some(id)
    }

    /// The texts on its labels (its distances, or its custom label).
    pub fn labels(&self) -> Vec<&str> {
        self.lines.iter().filter_map(|g| g.label.as_deref()).collect()
    }
}

/// The line along side `side` of box `b`, labelled with that side's length; a side of no length
/// (a level line's left side, say) is a marker labelled 0, so it stays on the canvas to pick.
fn side_line(b: Rect, side: Side) -> Vec<Guide> {
    let (p, q) = match side {
        Side::Top => (Point::new(b.x0, b.y0), Point::new(b.x1, b.y0)),
        Side::Bottom => (Point::new(b.x0, b.y1), Point::new(b.x1, b.y1)),
        Side::Left => (Point::new(b.x0, b.y0), Point::new(b.x0, b.y1)),
        Side::Right => (Point::new(b.x1, b.y0), Point::new(b.x1, b.y1)),
        Side::Auto => return Vec::new(),
    };
    let mut out = Vec::new();
    distance_or_marker(&mut out, p, q);
    out
}

/// Where side `side` of box `b` lies on the axis across it (x for left and right).
fn edge(b: Rect, side: Side) -> f64 {
    match side {
        Side::Left => b.x0,
        Side::Right => b.x1,
        Side::Top | Side::Auto => b.y0,
        Side::Bottom => b.y1,
    }
}

/// Whether sides `a` and `b` run the same way (both upright, or both level).
pub fn parallel(a: Side, b: Side) -> bool {
    a != Side::Auto && b != Side::Auto && a.horizontal() == b.horizontal()
}

/// The distance line from `p` to `q`; where they meet, a marker there labelled 0, so a kept edge
/// measurement whose sides came to line up stays on the canvas to pick, move and relabel.
fn distance_or_marker(out: &mut Vec<Guide>, p: Point, q: Point) {
    let before = out.len();
    measured(out, p, q);
    if out.len() == before {
        out.push(Guide { label: Some("0".into()), ..Guide::new(p, p) });
    }
}

/// The distance lines between boxes `a` and `b`; with none to label (the boxes came to touch), a
/// marker labelled 0 where they meet, so a kept measurement stays on the canvas to pick, move and
/// relabel, as an edge measurement's does.
fn between_or_marker(a: Rect, b: Rect) -> Vec<Guide> {
    let mut out = between(a, b);
    if out.iter().all(|g| g.label.is_none()) && a.is_finite() && b.is_finite() {
        let mid = |a0: f64, a1: f64, b0: f64, b1: f64| overlap_mid(a0, a1, b0, b1).unwrap_or((a0 + a1 + b0 + b1) / 4.0);
        let p = Point::new(mid(a.x0, a.x1, b.x0, b.x1), mid(a.y0, a.y1, b.y0, b.y1));
        out.push(Guide { label: Some("0".into()), ..Guide::new(p, p) });
    }
    out
}

/// Whether edge-to-edge measurement `m` from layer `from` runs between sides that line up (no
/// distance between them, drawn as a marker).
pub fn lines_up(doc: &Document, from: NodeId, m: &Measurement) -> bool {
    let (Some(to), Some(sa), Some(sb)) = (m.to, m.side, m.to_side) else { return false };
    let (Some(a), Some(b)) = (doc.world_bounds(from), doc.world_bounds(to)) else { return false };
    parallel(sa, sb) && (edge(a, sa) - edge(b, sb)).abs() <= 1e-6
}

/// The one line from side `sa` of box `a` to the parallel side `sb` of box `b`: along the middle of
/// where the boxes overlap across it, else from the middle of `a` with a dashed line on to `b`.
fn edge_line(a: Rect, sa: Side, b: Rect, sb: Side) -> Vec<Guide> {
    let mut out = Vec::new();
    if !parallel(sa, sb) {
        return out;
    }
    let (from, to) = (edge(a, sa), edge(b, sb));
    if sa.horizontal() {
        let mid = overlap_mid(a.y0, a.y1, b.y0, b.y1);
        let y = mid.unwrap_or(a.center().y);
        distance_or_marker(&mut out, Point::new(from, y), Point::new(to, y));
        if mid.is_none() {
            extension(&mut out, Point::new(to, y), Point::new(to, if y < b.y0 { b.y0 } else { b.y1 }));
        }
    } else {
        let mid = overlap_mid(a.x0, a.x1, b.x0, b.x1);
        let x = mid.unwrap_or(a.center().x);
        distance_or_marker(&mut out, Point::new(x, from), Point::new(x, to));
        if mid.is_none() {
            extension(&mut out, Point::new(x, to), Point::new(if x < b.x0 { b.x0 } else { b.x1 }, to));
        }
    }
    out
}

/// The unit direction across line `g` that a measurement's `offset` moves it along: down for a
/// level line, right for an upright one (and the nearer of those for a slanted one).
pub fn across(g: &Guide) -> Vec2 {
    let (dx, dy) = (g.x1 - g.x0, g.y1 - g.y0);
    let len = dx.hypot(dy);
    if len <= f64::EPSILON {
        return Vec2::new(0.0, 1.0);
    }
    let n = Vec2::new(-dy / len, dx / len);
    if n.y < -1e-9 || (n.y.abs() <= 1e-9 && n.x < 0.0) { -n } else { n }
}

/// The way line `g` of measurement `m` moves across itself: as [`across`], except for markers,
/// which move the way their line does once it has length: an edge measurement's whose top or
/// bottom sides line up moves right (its distance line is upright), and a left or right side of
/// no length moves right too (the side is upright once its layer has height).
pub fn across_in(m: &Measurement, g: &Guide) -> Vec2 {
    let marker = g.x0 == g.x1 && g.y0 == g.y1;
    let right = match (m.side, m.to_side) {
        (Some(s), Some(_)) => matches!(s, Side::Top | Side::Bottom),
        (Some(s), None) => m.to.is_none() && matches!(s, Side::Left | Side::Right),
        (None, _) => false,
    };
    if marker && right {
        return Vec2::new(1.0, 0.0);
    }
    across(g)
}

/// Lines `lines` of measurement `m` with their distances moved its `offset` across themselves
/// (dashed lines lead from where they were) and labelled with its `label` instead, when it has one.
fn adjusted(lines: Vec<Guide>, m: &Measurement) -> Vec<Guide> {
    if m.offset == 0.0 && m.label.is_none() {
        return lines;
    }
    let mut out = Vec::with_capacity(lines.len() * 3);
    for g in lines {
        if g.label.is_none() {
            out.push(g);
            continue;
        }
        let d = across_in(m, &g) * m.offset;
        let (p, q) = (Point::new(g.x0, g.y0), Point::new(g.x1, g.y1));
        extension(&mut out, p, p + d);
        extension(&mut out, q, q + d);
        out.push(Guide { label: m.label.clone().or(g.label), ..Guide::new(p + d, q + d) });
    }
    out
}

/// The lines measurement `m` from layer `from` draws, in page space (none when a layer is gone).
pub fn lines(doc: &Document, from: NodeId, m: &Measurement) -> Vec<Guide> {
    let Some(a) = doc.world_bounds(from) else { return Vec::new() };
    let base = match (m.to, m.side, m.to_side) {
        (Some(to), Some(sa), Some(sb)) => doc.world_bounds(to).map(|b| edge_line(a, sa, b, sb)).unwrap_or_default(),
        (Some(to), _, _) => doc.world_bounds(to).map(|b| between_or_marker(a, b)).unwrap_or_default(),
        (None, Some(side), _) => side_line(a, side),
        (None, None, _) => Vec::new(),
    };
    adjusted(base, m)
}

/// The measurements on `page` whose layers are both there, in layer order (bounded).
pub fn on_page(doc: &Document, page: NodeId) -> Vec<Placed> {
    let mut out = Vec::new();
    let mut stack = vec![page];
    let mut visited = 0usize;
    while let Some(id) = stack.pop() {
        visited += 1;
        if out.len() >= MAX_LISTED || visited > 200_000 {
            break;
        }
        let Some(n) = doc.node(id) else { continue };
        for (index, m) in n.measurements.iter().enumerate() {
            if m.to.is_some_and(|t| t == id || doc.page_of(t) != Some(page)) {
                continue;
            }
            out.push(Placed { from: id, index, measurement: m.clone(), lines: lines(doc, id, m) });
        }
        stack.extend(n.children.iter().rev().copied());
    }
    out
}

fn placed_json(doc: &Document, p: &Placed) -> Value {
    let name = |id: NodeId| doc.node(id).map(|n| n.name.clone()).unwrap_or_default();
    let m = &p.measurement;
    let mut j = json!({"from": p.from, "fromName": name(p.from), "index": p.index, "labels": p.labels(), "lines": p.lines});
    if let Some(t) = m.to {
        j["to"] = json!(t);
        j["toName"] = json!(name(t));
    }
    if let Some(s) = m.side {
        j["side"] = json!(s);
    }
    if let Some(s) = m.to_side {
        j["toSide"] = json!(s);
    }
    if m.offset != 0.0 {
        j["offset"] = json!(m.offset);
    }
    if let Some(l) = &m.label {
        j["label"] = json!(l);
    }
    j
}

/// The layer a command starts from: `from`, else the first selected layer; never a page.
fn from_layer(cmd: &str, s: &Session, p: &Value) -> Result<NodeId> {
    let id = match opt_id(cmd, p, "from")? {
        Some(id) => id,
        None => s.selection().first().copied().ok_or_else(|| bad(cmd, "select a layer or pass `from`"))?,
    };
    let n = s.doc()?.node(id).ok_or(EngineError::NoNode(id))?;
    if n.is_page() {
        return Err(bad(cmd, "measure from a layer, not a page"));
    }
    Ok(id)
}

/// A side parameter (`side`, `toSide`): top, right, bottom or left.
fn side_param(cmd: &str, p: &Value, key: &str) -> Result<Option<Side>> {
    let wrong = || bad(cmd, format!("{key}: top, right, bottom or left"));
    match get(p, key) {
        None => Ok(None),
        Some(Value::String(v)) => Side::from_id(v).filter(|s| *s != Side::Auto).map(Some).ok_or_else(wrong),
        Some(_) => Err(wrong()),
    }
}

/// `offset` from params: a finite number within reach.
fn offset_param(cmd: &str, p: &Value) -> Result<Option<f64>> {
    match (get(p, "offset"), num(p, "offset")) {
        (None, _) => Ok(None),
        (Some(_), Some(v)) if v.abs() <= MAX_OFFSET => Ok(Some(v)),
        _ => Err(bad(cmd, format!("`offset` must be a number from -{MAX_OFFSET} to {MAX_OFFSET}"))),
    }
}

/// `label` from params: `Some(None)` gives the measured distance back (null or blank), `Some(Some)`
/// sets text of its own, `None` leaves it.
fn label_param(cmd: &str, p: &Value) -> Result<Option<Option<String>>> {
    match p.get("label") {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(Value::String(s)) => {
            let s: String = s.trim().chars().take(MAX_LABEL).collect();
            Ok(Some((!s.is_empty()).then_some(s)))
        }
        Some(_) => Err(bad(cmd, "`label` must be a string (null: the measured distance)")),
    }
}

fn add(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "devMode.addMeasurement";
    let from = from_layer(cmd, s, p)?;
    let (to, side, to_side) = (opt_id(cmd, p, "to")?, side_param(cmd, p, "side")?, side_param(cmd, p, "toSide")?);
    let (offset, label) = (offset_param(cmd, p)?, label_param(cmd, p)?.flatten());
    let doc = s.doc()?;
    let n = doc.node(from).ok_or(EngineError::NoNode(from))?;
    let to = match (to, side, to_side) {
        (_, _, Some(ts)) => {
            let (Some(t), Some(sd)) = (to, side) else { return Err(bad(cmd, "`toSide` needs `to` and `side`")) };
            if !parallel(sd, ts) {
                return Err(bad(cmd, "`side` and `toSide` must both be left or right, or both top or bottom"));
            }
            Some(t)
        }
        (Some(_), Some(_), None) => return Err(bad(cmd, "pass `to` or `side`, not both (or both with `toSide`)")),
        (Some(t), None, None) => Some(t),
        (None, Some(_), None) => None,
        // None of them: to the layer around it.
        (None, None, None) => Some(
            n.parent
                .filter(|q| doc.node(*q).is_some_and(|q| !q.is_page()))
                .ok_or_else(|| bad(cmd, "pass `to` or `side` (the layer is at the top of its page)"))?,
        ),
    };
    if let Some(t) = to {
        let target = doc.node(t).ok_or(EngineError::NoNode(t))?;
        if t == from {
            return Err(bad(cmd, "measure to another layer, or across a `side` of this one"));
        }
        if target.is_page() || doc.page_of(t) != doc.page_of(from) {
            return Err(bad(cmd, "measure to a layer on the same page"));
        }
    }
    let m = Measurement { to, side, to_side, offset: offset.unwrap_or(0.0), label };
    // The same two layers (or sides) measured from the other end are the same measurement.
    let back = Measurement { to: Some(from), side: m.to_side, to_side: m.side, ..Default::default() };
    let back = to.and_then(|t| doc.node(t)).is_some_and(|t| t.measurements.iter().any(|x| x.same_as(&back)));
    if n.measurements.iter().any(|x| x.same_as(&m)) || back {
        return Err(bad(cmd, "that measurement is already there"));
    }
    if n.measurements.len() >= MAX_PER_LAYER {
        return Err(bad(cmd, format!("a layer starts at most {MAX_PER_LAYER} measurements")));
    }
    if lines_up(doc, from, &m) {
        return Err(bad(cmd, "those sides line up: there is no distance between them to measure"));
    }
    let drawn = lines(doc, from, &m);
    let n = s.doc_mut()?.get_mut(from)?;
    n.measurements.push(m);
    Ok(json!({"from": from, "index": n.measurements.len() - 1, "lines": drawn}))
}

fn edit(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "devMode.editMeasurement";
    let from = from_layer(cmd, s, p)?;
    let index = req_index(cmd, p, "index")?;
    let (offset, label) = (offset_param(cmd, p)?, label_param(cmd, p)?);
    if offset.is_none() && label.is_none() {
        return Err(bad(cmd, "pass `offset` and/or `label`"));
    }
    let n = s.doc_mut()?.get_mut(from)?;
    let count = n.measurements.len();
    let m = n.measurements.get_mut(index).ok_or_else(|| bad(cmd, format!("no measurement {index} (the layer starts {count})")))?;
    if let Some(o) = offset {
        m.offset = o;
    }
    if let Some(l) = label {
        m.label = l;
    }
    let m = m.clone();
    Ok(json!({"from": from, "index": index, "lines": lines(s.doc()?, from, &m)}))
}

fn remove(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "devMode.removeMeasurement";
    let from = from_layer(cmd, s, p)?;
    let index = opt_index(cmd, p, "index")?;
    let n = s.doc_mut()?.get_mut(from)?;
    let count = n.measurements.len();
    if count == 0 {
        return Err(bad(cmd, "no measurement starts from this layer"));
    }
    let removed = match index {
        Some(i) if i < count => {
            n.measurements.remove(i);
            1
        }
        Some(i) => return Err(bad(cmd, format!("no measurement {i} (the layer starts {count})"))),
        None => std::mem::take(&mut n.measurements).len(),
    };
    Ok(json!({"removed": removed}))
}

fn list(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "devMode.measurements";
    let doc = s.doc()?;
    let page = match opt_id(cmd, p, "page")? {
        Some(pg) if doc.node(pg).is_some_and(Node::is_page) => pg,
        Some(_) => return Err(bad(cmd, "`page` must be a page id")),
        None => s.page()?,
    };
    let only = opt_id(cmd, p, "id")?;
    Ok(Value::Array(on_page(doc, page).iter().filter(|m| only.is_none_or(|id| m.touches(id))).map(|m| placed_json(doc, m)).collect()))
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        spec!(
            "devMode.addMeasurement",
            "Add measurement",
            "{from? (default the first selected layer), to? (a layer on the same page), side? (top|right|bottom|left), toSide? (with `to` and `side`: the parallel side of `to`), offset? (page units its lines sit off the layers), label? (text instead of the distance)}  keeps a measurement on the canvas: between `from` and `to`, from a side of `from` to a side of `to`, across one side of `from`, or (none of them) to the layer around it; it follows the layers → {from, index, lines}",
            true,
            add
        ),
        spec!(
            "devMode.editMeasurement",
            "Edit measurement",
            "{from? (default the first selected layer), index, offset? (page units its lines sit off the layers; 0: on them), label? (text instead of the distance; null or \"\": the distance again)}  → {from, index, lines}",
            true,
            edit
        ),
        spec!(
            "devMode.removeMeasurement",
            "Remove measurement",
            "{from? (default the first selected layer), index? (omit: every measurement starting from the layer)}  → {removed}",
            true,
            remove
        ),
        spec!(
            "devMode.measurements",
            "List measurements",
            "{page? (default the current page), id? (only those from or to this layer)}  → [{from, fromName, index, to?, toName?, side?, toSide?, offset?, label?, labels (as shown), lines: [{x0, y0, x1, y1, label, dashed}]}] (page space)",
            false,
            list
        ),
    ]
}
