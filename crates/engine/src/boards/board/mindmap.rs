//! Mind maps (#2226): a node is a frame hugging one text ([`BoardItem::MindNode`]) and a branch is
//! a connector with `branch` set, from the parent to the child. The tree is read from the branches
//! and from nothing else; [`settle_mind_maps`] lays a touched map out again in the normalize pass,
//! so the commands only make nodes and branches.

use std::collections::{BTreeMap, BTreeSet};

use figcraft_color::{Color, Paint};
use figcraft_doc::{
    AutoLayout, BoardItem, Connector, Document, End, LetterSpacing, LineHeight, MIND_GAP_X, MIND_GAP_Y, MIND_MAX_DEPTH, MIND_MAX_NODES, MindBox,
    NodeId, NodeKind, Routing, Side, Sizing, StrokeCap, TextAlignH, TextAutoResize, mind_layout, mind_layout_down,
};
use figcraft_geom::{Affine, Point, Rect};
use serde_json::{Value, json};

use super::connectors::make;
use super::items::{add, add_text, owner_of_text};
use super::{INK, Result, Session, bad, boolean, get, id, is_board, num_or, parent_of, require, string, textedit};
use crate::EngineError;

mod drag;
mod fold;
mod image;
#[cfg(test)]
mod import_tests;
mod outline;
mod paste;
pub(super) use fold::mind_map_fold;
pub use fold::{MindFold, mind_fold, mind_folded_nodes};
pub(crate) use fold::{hidden_by_fold, set_visible};
pub use image::{MIND_IMAGE_MAX, mind_has_image, mind_image_of};
pub(super) use image::{mind_map_image, mind_map_remove_image};
pub use outline::{OutlineRow, OutlineStep, mind_outline, outline_drop, outline_step};
pub(super) use outline::{mind_map_move, mind_map_outline};
pub(super) use paste::mind_map_paste;
pub use paste::{MIND_MAX_PASTED, pasted_topics};

/// The first node's text size and the other nodes'.
const MIND_ROOT_SIZE: f64 = 24.0;
const MIND_NODE_SIZE: f64 = 16.0;
/// The first node's height with one line of text (the mind map tool centres it on the click).
pub(super) const MIND_ROOT_H: f64 = MIND_ROOT_SIZE * MIND_LINE_HEIGHT / 100.0;
/// The line height of every node's text, in percent, and the letter spacing of the first node's
/// and the others' (percent of the size).
const MIND_LINE_HEIGHT: f64 = 150.0;
const MIND_ROOT_TRACKING: f64 = -1.9;
const MIND_NODE_TRACKING: f64 = -1.1;
/// A node's least width: an emptied one stays clickable.
const MIND_MIN_W: f64 = 8.0;
/// What `board.mindMap` puts in the first node and its children when it isn't told.
const MIND_ROOT_TEXT: &str = "Topic";
const MIND_STARTERS: [&str; 3] = ["Idea 1", "Idea 2", "Idea 3"];
/// The most children `board.mindMap` makes, and the longest text it puts in a node.
const MIND_MAX_STARTERS: usize = 20;
const MIND_MAX_TEXT: usize = 500;
/// How far from the page's middle a first node may be put.
const MIND_MAX_COORD: f64 = 1.0e9;
/// Branches' look.
const BRANCH: Color = Color::from_rgb8_const(0x75, 0x75, 0x75);
const BRANCH_WEIGHT: f64 = 4.0;

/// A node's frame and its text, `text` at `size`: the frame hugs the text with no padding, and the
/// text grows on one line.
fn make_node(doc: &mut Document, parent: NodeId, at: (f64, f64), text: &str, root: bool) -> Result<(NodeId, NodeId)> {
    let size = if root { MIND_ROOT_SIZE } else { MIND_NODE_SIZE };
    let line = size * MIND_LINE_HEIGHT / 100.0;
    let frame = add(doc, parent, NodeKind::Frame, "Mind map node", at, (MIND_MIN_W, line), |n| {
        n.fills.clear();
        n.clip = false;
        n.layout = Some(AutoLayout { padding: [0.0; 4], ..AutoLayout::default() });
        n.child_layout.sizing_h = Sizing::Hug;
        n.child_layout.sizing_v = Sizing::Hug;
        n.child_layout.min_w = Some(MIND_MIN_W);
        n.child_layout.min_h = Some(line);
        n.board = Some(BoardItem::MindNode { folded: false, kept_hidden: BTreeSet::new() });
    })?;
    let label = add_text(doc, frame, text, size, INK, TextAlignH::Left, 1.0)?;
    if let Some(n) = doc.node_mut(label) {
        n.child_layout.sizing_h = Sizing::Hug;
        if let NodeKind::Text(td) = &mut n.kind {
            td.auto_resize = TextAutoResize::WidthAndHeight;
            td.style.line_height = LineHeight::Percent(MIND_LINE_HEIGHT);
            td.style.letter_spacing = LetterSpacing::Percent(if root { MIND_ROOT_TRACKING } else { MIND_NODE_TRACKING });
            if root {
                td.style.font_style = "Bold".into();
            } else {
                td.style.font_style = "Medium".into();
            }
        }
    }
    Ok((frame, label))
}

/// The way a branch grows from its parent: right, left, or down in an org chart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Grow {
    Right,
    Left,
    Down,
}

impl Grow {
    /// The sides a branch leaves its parent from and arrives at its child on.
    fn sides(self) -> (Side, Side) {
        match self {
            Grow::Right => (Side::Right, Side::Left),
            Grow::Left => (Side::Left, Side::Right),
            Grow::Down => (Side::Bottom, Side::Top),
        }
    }

    /// Its name in commands (`board.mindMapAdd {side}`).
    fn id(self) -> &'static str {
        match self {
            Grow::Right => "right",
            Grow::Left => "left",
            Grow::Down => "down",
        }
    }

    fn parse(s: &str) -> Option<Grow> {
        [Grow::Right, Grow::Left, Grow::Down].into_iter().find(|g| g.id() == s)
    }

    /// Its line: an org chart's are right-angled reporting lines, the others curves.
    fn routing(self) -> Routing {
        if self == Grow::Down { Routing::Elbow } else { Routing::Curved }
    }

    /// What orders siblings growing this way: their left edges in an org chart (as
    /// [`mind_layout_down`] does), their middles' heights on the sides.
    fn key(self, r: Rect) -> f64 {
        if self == Grow::Down { r.x0 } else { r.center().y }
    }
}

/// The branch from `parent` to `child` growing `grow`, on `page`.
fn branch(doc: &mut Document, page: NodeId, parent: NodeId, child: NodeId, grow: Grow) -> Result<NodeId> {
    let (out, back) = grow.sides();
    let c = Connector {
        from: End::Node { node: parent, side: out, at: None },
        to: End::Node { node: child, side: back, at: None },
        routing: grow.routing(),
        path: None,
        branch: true,
    };
    let line = make(doc, page, c, (StrokeCap::Round, StrokeCap::Round))?;
    let n = doc.get_mut(line)?;
    n.strokes = vec![Paint::solid(BRANCH)];
    n.stroke.weight = BRANCH_WEIGHT;
    Ok(line)
}

/// A branch of a map as the tree reads it.
#[derive(Clone, Copy)]
struct Branch {
    line: NodeId,
    parent: NodeId,
    child: NodeId,
    grow: Grow,
}

/// The branches of `doc` that join two different layers of their own page, by id. (Others are
/// the normalize pass's to remove.)
fn branches(doc: &Document) -> Vec<Branch> {
    let mut v: Vec<Branch> = doc
        .nodes()
        .filter_map(|n| match &n.board {
            Some(BoardItem::Connector(Connector { from: End::Node { node: a, side, .. }, to: End::Node { node: b, .. }, branch: true, .. }))
                if a != b && doc.contains(*a) && doc.contains(*b) && doc.page_of(*a) == doc.page_of(n.id) && doc.page_of(*b) == doc.page_of(n.id) =>
            {
                let grow = match side {
                    Side::Left => Grow::Left,
                    Side::Bottom => Grow::Down,
                    _ => Grow::Right,
                };
                Some(Branch { line: n.id, parent: *a, child: *b, grow })
            }
            _ => None,
        })
        .collect();
    v.sort_by_key(|b| b.line);
    v
}

/// The branch arriving at `node`: the one with the lowest connector id, when it has several.
fn arriving(bs: &[Branch], node: NodeId) -> Option<Branch> {
    bs.iter().find(|b| b.child == node).copied()
}

/// The children of `node` growing `grow`, in layout order (by [`Grow::key`], then id).
fn map_children(doc: &Document, bs: &[Branch], node: NodeId, grow: Grow) -> Vec<NodeId> {
    let mut v: Vec<(f64, NodeId)> = bs
        .iter()
        .filter(|b| b.parent == node && b.grow == grow && arriving(bs, b.child).is_some_and(|a| a.line == b.line))
        .filter_map(|b| doc.world_bounds(b.child).map(|r| (grow.key(r), b.child)))
        .collect();
    v.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    v.into_iter().map(|p| p.1).collect()
}

/// The way `node`'s part of its map grows: the way of the first node's branch above it (a first
/// node: right).
fn map_side(bs: &[Branch], node: NodeId) -> Grow {
    let (mut at, mut grow) = (node, Grow::Right);
    for _ in 0..MIND_MAX_DEPTH {
        let Some(b) = arriving(bs, at) else { break };
        (at, grow) = (b.parent, b.grow);
    }
    grow
}

/// The way a new child of `node` grows: its own part's way, or for a first node its map's (down in
/// an org chart; with branches on both sides, the side with fewer of them; the right on a tie).
fn child_side(bs: &[Branch], node: NodeId) -> Grow {
    if arriving(bs, node).is_some() {
        return map_side(bs, node);
    }
    let count = |grow: Grow| bs.iter().filter(|b| b.parent == node && b.grow == grow).count();
    let (right, left) = (count(Grow::Right), count(Grow::Left));
    if count(Grow::Down) > 0 {
        Grow::Down
    } else if left > 0 && (right == 0 || left < right) {
        Grow::Left
    } else {
        Grow::Right
    }
}

/// The ways a new child of mind map node `node` grows, as its "+" handles offer them (right, left
/// or down, `board.mindMapAdd {side}`): its own branch's way, or for a first node its map's sides
/// (both ways on both sides). `None` for anything but a mind map node on a board.
pub fn mind_child_sides(doc: &Document, node: NodeId) -> Option<Vec<&'static str>> {
    if !is_board(doc) || !matches!(doc.node(node)?.board, Some(BoardItem::MindNode { .. })) {
        return None;
    }
    let bs = branches(doc);
    if arriving(&bs, node).is_some() {
        return Some(vec![map_side(&bs, node).id()]);
    }
    Some(match map_sides(doc, &bs, node) {
        MindSides::Right => vec!["right"],
        MindSides::Left => vec!["left"],
        MindSides::Both => vec!["right", "left"],
        MindSides::Down => vec!["down"],
    })
}

/// The way `board.mindMapAdd` grows a new child of `node` (`side` asked, or the way it would
/// choose): a node's own way, and a first node's sideways (right or left) unless it is an org chart,
/// or down when it has no sideways children; a first node with no children takes any.
fn child_way(cmd: &str, bs: &[Branch], node: NodeId, side: Option<&str>) -> Result<Grow> {
    let own = child_side(bs, node);
    let Some(side) = side else { return Ok(own) };
    let asked = Grow::parse(side).ok_or_else(|| bad(cmd, format!("`side` is right, left or down, not `{side}`")))?;
    let first = arriving(bs, node).is_none();
    let lone = first && bs.iter().all(|b| b.parent != node);
    let fits = asked == own || lone || (first && own != Grow::Down && asked != Grow::Down);
    if !fits {
        return Err(bad(cmd, format!("a child of that node grows {}", own.id())));
    }
    Ok(asked)
}

/// Which sides of its first node a mind map grows on, or down from it as an org chart
/// (`board.mindMapLayout`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MindSides {
    Right,
    Left,
    Both,
    Down,
}

impl MindSides {
    pub const ALL: [MindSides; 4] = [MindSides::Right, MindSides::Left, MindSides::Both, MindSides::Down];

    /// Its name in commands.
    pub fn id(self) -> &'static str {
        match self {
            MindSides::Right => "right",
            MindSides::Left => "left",
            MindSides::Both => "both",
            MindSides::Down => "down",
        }
    }

    /// Its name in the UI (English; the UI translates it).
    pub fn label(self) -> &'static str {
        match self {
            MindSides::Right => "Right",
            MindSides::Left => "Left",
            MindSides::Both => "Both sides",
            MindSides::Down => "Org chart",
        }
    }

    fn parse(s: &str) -> Option<MindSides> {
        MindSides::ALL.into_iter().find(|m| m.id() == s)
    }
}

/// The first node of the map `node` is in (`node` itself when no branch arrives at it). A loop of
/// branches ends the walk after as many steps as there are branches.
fn map_root(bs: &[Branch], node: NodeId) -> NodeId {
    let mut at = node;
    for _ in 0..=bs.len() {
        let Some(b) = arriving(bs, at) else { break };
        at = b.parent;
    }
    at
}

/// The sides the map of mind map node `node` grows on (one without children: the right).
pub fn mind_sides(doc: &Document, node: NodeId) -> Option<MindSides> {
    if !is_board(doc) || !matches!(doc.node(node)?.board, Some(BoardItem::MindNode { .. })) {
        return None;
    }
    let bs = branches(doc);
    Some(map_sides(doc, &bs, map_root(&bs, node)))
}

/// The sides the map of first node `root` grows on.
fn map_sides(doc: &Document, bs: &[Branch], root: NodeId) -> MindSides {
    let on = |grow: Grow| !map_children(doc, bs, root, grow).is_empty();
    if on(Grow::Down) {
        return MindSides::Down;
    }
    match (on(Grow::Right), on(Grow::Left)) {
        (_, false) => MindSides::Right,
        (false, true) => MindSides::Left,
        (true, true) => MindSides::Both,
    }
}

/// `board.mindMapLayout`: the first node's children, right ones then left ones (each top to
/// bottom) then those below it (left to right), go the way asked (on both sides, the first half on
/// the right), and every branch under each follows its way; the normalize pass lays the map out
/// again. A turn between columns and an org chart's rows also turns the branches into reporting
/// lines or back into curves, and lays the map out at once in its old order.
pub(super) fn mind_map_layout(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "board.mindMapLayout";
    require(s, cmd)?;
    let layout = string(p, "layout").ok_or_else(|| bad(cmd, "`layout` is right, left, both or down"))?;
    let asked = MindSides::parse(&layout).ok_or_else(|| bad(cmd, format!("`layout` is right, left, both or down, not `{layout}`")))?;
    let doc = s.doc()?;
    let from = id(p, "id").or_else(|| target(s)).ok_or_else(|| EngineError::Disabled(cmd.into(), "select a mind map node first".into()))?;
    if !matches!(doc.get(from)?.board, Some(BoardItem::MindNode { .. })) {
        return Err(bad(cmd, "that isn't a mind map node"));
    }
    let bs = branches(doc);
    let root = map_root(&bs, from);
    let was = map_sides(doc, &bs, root);
    let turn = (was == MindSides::Down) != (asked == MindSides::Down);
    let firsts: Vec<NodeId> = [Grow::Right, Grow::Left, Grow::Down].into_iter().flat_map(|g| map_children(doc, &bs, root, g)).collect();
    let half = firsts.len().div_ceil(2);
    let (_, kids) = children_of(&bs);
    let old = if was == MindSides::Down { Grow::Down } else { Grow::Right };
    // Every branch under each of the first node's children with the way it grows, and every
    // node's place among its siblings.
    let (mut lines, mut rank, mut seen) = (Vec::new(), BTreeMap::new(), BTreeSet::from([root]));
    for (i, first) in firsts.iter().enumerate() {
        let grow = match asked {
            MindSides::Right => Grow::Right,
            MindSides::Left => Grow::Left,
            MindSides::Both if i >= half => Grow::Left,
            MindSides::Both => Grow::Right,
            MindSides::Down => Grow::Down,
        };
        let Some(a) = arriving(&bs, *first) else { continue };
        lines.push((a.line, grow));
        rank.insert(*first, i);
        for (k, j) in under(doc, &kids, *first, old, &mut seen) {
            lines.push((k.line, grow));
            rank.insert(k.child, j);
        }
    }
    let doc = s.doc_mut()?;
    for (line, grow) in lines {
        let (out, back) = grow.sides();
        if let Some(BoardItem::Connector(c)) = doc.node_mut(line).and_then(|n| n.board.as_mut()) {
            set_side(&mut c.from, out);
            set_side(&mut c.to, back);
            if turn {
                set_routing(c, grow.routing());
            }
        }
    }
    if turn {
        lay_out_ranked(doc, root, &rank);
    }
    Ok(json!({"id": root, "layout": asked.id()}))
}

/// Every branch under `top` (not yet `seen`), with the child's place among its siblings in `old`'s
/// order.
fn under(doc: &Document, kids: &Children, top: NodeId, old: Grow, seen: &mut BTreeSet<NodeId>) -> Vec<(Branch, usize)> {
    let key = |b: &Branch| doc.world_bounds(b.child).map_or(0.0, |r| old.key(r));
    let (mut out, mut todo) = (Vec::new(), vec![top]);
    while let Some(n) = todo.pop() {
        let mut next: Vec<Branch> = kids.get(&n).into_iter().flatten().filter(|k| seen.insert(k.child)).copied().collect();
        next.sort_by(|a, b| key(a).total_cmp(&key(b)).then(a.child.cmp(&b.child)));
        todo.extend(next.iter().map(|k| k.child));
        out.extend(next.into_iter().enumerate().map(|(j, k)| (k, j)));
    }
    out
}

/// A branch's routing, dropping a hand-drawn path made for another one.
fn set_routing(c: &mut Connector, to: Routing) {
    c.path = c.path.take().filter(|_| c.routing == to);
    c.routing = to;
}

/// The map under `root` laid out now with every node at its `rank` among its siblings: the
/// normalize pass orders siblings by where they are, which a turn between columns and rows
/// scrambles. Only the sizes are read from the nodes but the first. With a fold in the map, the
/// whole map is laid out first, so the nodes it hides keep their order for when they show again,
/// and then the part in sight without them.
fn lay_out_ranked(doc: &mut Document, root: NodeId, rank: &BTreeMap<NodeId, usize>) {
    let bs = branches(doc);
    let (_, kids) = children_of(&bs);
    let down = child_side(&bs, root) == Grow::Down;
    let passes: &[bool] = if fold::folded_away(doc, &bs).is_empty() { &[false] } else { &[true, false] };
    for &all in passes {
        let Some((mut boxes, _)) = map_boxes(doc, root, &kids, all) else { return };
        if !layable(doc, &boxes) {
            return;
        }
        for b in boxes.iter_mut().skip(1) {
            let (i, size) = (rank.get(&b.id).copied().unwrap_or(0) as f64, b.rect.size());
            b.rect = if down { Rect::from_origin_size((i, 0.0), size) } else { Rect::from_center_size((0.0, i), size) };
        }
        place(doc, &boxes, down);
    }
}

/// `end`'s side, when it is on a layer.
fn set_side(end: &mut End, to: Side) {
    if let End::Node { side, .. } = end {
        *side = to;
    }
}

/// The text `p` gives for `key`, a node's at most [`MIND_MAX_TEXT`] characters.
fn text_param(p: &Value, key: &str) -> String {
    string(p, key).unwrap_or_default().chars().take(MIND_MAX_TEXT).collect()
}

/// A coordinate from the params, finite and within [`MIND_MAX_COORD`] of the origin.
fn coord(cmd: &str, p: &Value, key: &str, default: f64) -> Result<f64> {
    let v = num_or(p, key, default);
    if v.is_finite() && v.abs() <= MIND_MAX_COORD { Ok(v) } else { Err(bad(cmd, format!("`{key}` is a position within a billion of the origin"))) }
}

/// `children?` of `board.mindMap`: the starter texts.
fn starters(cmd: &str, p: &Value) -> Result<Vec<String>> {
    match get(p, "children") {
        None => Ok(MIND_STARTERS.iter().map(|t| (*t).to_string()).collect()),
        Some(Value::Array(a)) if a.len() <= MIND_MAX_STARTERS => {
            a.iter().map(|v| v.as_str().map(|t| t.chars().take(MIND_MAX_TEXT).collect()).ok_or_else(|| bad(cmd, "`children` holds texts"))).collect()
        }
        _ => Err(bad(cmd, format!("`children` is a list of at most {MIND_MAX_STARTERS} texts"))),
    }
}

pub(super) fn mind_map_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "board.mindMap";
    require(s, cmd)?;
    let parent = parent_of(cmd, s, p)?;
    // The view's centre is on the page, and `x`/`y` are in the parent: a map in a section or frame
    // takes the centre in that parent's coordinates (a parent that can't be inverted gives a
    // non-finite centre, which `coord` refuses).
    let (vx, vy) = {
        let ds = s.ds()?;
        let c = ds.doc.world_transform(parent).inverse() * figcraft_geom::Point::new(ds.view.cx, ds.view.cy);
        (c.x, c.y)
    };
    let (x, y) = (coord(cmd, p, "x", vx)?, coord(cmd, p, "y", vy)?);
    let texts = starters(cmd, p)?;
    let root_text = string(p, "text").map_or_else(|| MIND_ROOT_TEXT.to_string(), |_| text_param(p, "text"));
    let page = s.page()?;
    let doc = s.doc_mut()?;
    let (root, label) = make_node(doc, parent, (x, y), &root_text, true)?;
    let mut made = Vec::new();
    // Anywhere below one another will do: the normalize pass puts them right, in this order.
    let line = MIND_NODE_SIZE * MIND_LINE_HEIGHT / 100.0 + MIND_GAP_Y;
    for (i, t) in texts.iter().enumerate() {
        let (k, text) = make_node(doc, parent, (x + MIND_MIN_W + MIND_GAP_X, y + i as f64 * line), t, false)?;
        let b = branch(doc, page, root, k, Grow::Right)?;
        made.push(json!({"id": k, "text": text, "connector": b}));
    }
    s.set_selection(vec![root]);
    if boolean(p, "edit") == Some(true) {
        s.request_ui("board.editText", json!({"id": root}));
    }
    Ok(json!({"id": root, "text": label, "children": made}))
}

/// Colour the line into this topic and the lines below it, even inside folded branches.
pub(super) fn mind_map_branch_color(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "board.mindMapBranchColor";
    require(s, cmd)?;
    let color = super::color_param(cmd, p)?.ok_or_else(|| bad(cmd, "`color` is required"))?;
    let node =
        super::opt_id(cmd, p, "id")?.or_else(|| target(s)).ok_or_else(|| EngineError::Disabled(cmd.into(), "select a mind map node first".into()))?;
    let doc = s.doc()?;
    if !matches!(doc.get(node)?.board, Some(BoardItem::MindNode { .. })) {
        return Err(bad(cmd, "that isn't a mind map node"));
    }
    let bs = branches(doc);
    let (_, kids) = children_of(&bs);
    let (_, mut lines) = fold::below(&kids, node);
    if let Some(b) = arriving(&bs, node) {
        lines.push(b.line);
    }
    if lines.is_empty() {
        return Err(bad(cmd, "this mind map has no branches"));
    }
    let doc = s.doc_mut()?;
    for &line in &lines {
        doc.get_mut(line)?.strokes = vec![Paint::solid(super::line_shade(color))];
    }
    Ok(json!({"ids": lines}))
}

/// What `board.mindMapAdd` adds to when it is given no `id`: the owner of the text being typed in,
/// else the first selected layer (or the board object whose text that is).
fn target(s: &Session) -> Option<NodeId> {
    let doc = s.doc().ok()?;
    let editing = s.ds().ok()?.text_edit.as_ref().map(|t| t.id);
    editing.and_then(|t| owner_of_text(doc, t)).or_else(|| s.selection().first().copied().map(|i| owner_of_text(doc, i).unwrap_or(i)))
}

/// The mind map node `board.mindMapAdd` would add to with no `id` (the UI asks before it binds a key).
pub fn mind_node_target(s: &Session) -> Option<NodeId> {
    let doc = s.doc().ok()?;
    target(s).filter(|n| doc.node(*n).is_some_and(|n| matches!(n.board, Some(BoardItem::MindNode { .. }))))
}

/// The sibling `dir` places after `node` (1: below, -1: above) among the children of its branch's
/// parent on its side, around the ends; `None` when no branch arrives at `node`.
pub fn mind_sibling(doc: &Document, node: NodeId, dir: i64) -> Option<NodeId> {
    if !is_board(doc) {
        return None;
    }
    let bs = branches(doc);
    let a = arriving(&bs, node)?;
    let sibs = map_children(doc, &bs, a.parent, a.grow);
    let at = sibs.iter().position(|n| *n == node)? as i64;
    let len = sibs.len() as i64;
    sibs.get((at + dir).rem_euclid(len.max(1)) as usize).copied()
}

pub(super) fn mind_map_add(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "board.mindMapAdd";
    require(s, cmd)?;
    let editing = s.ds()?.text_edit.as_ref().map(|t| t.id);
    let doc = s.doc()?;
    let from = id(p, "id").or_else(|| target(s)).ok_or_else(|| EngineError::Disabled(cmd.into(), "select a mind map node first".into()))?;
    let n = doc.get(from)?;
    if !matches!(n.board, Some(BoardItem::MindNode { .. })) {
        return Err(bad(cmd, "that isn't a mind map node"));
    }
    let sibling = match string(p, "relation").as_deref() {
        None | Some("child") => false,
        Some("sibling") => true,
        Some(other) => return Err(bad(cmd, format!("`relation` is child or sibling, not `{other}`"))),
    };
    // Strict: `string` would read an array or object as absent and add on the default side.
    let side =
        get(p, "side").map(|v| v.as_str().map(str::to_owned).ok_or_else(|| bad(cmd, "`side` must be a string: right, left or down"))).transpose()?;
    if sibling && side.is_some() {
        return Err(bad(cmd, "`side` is for a child: a sibling grows its node's way"));
    }
    let (page, container) = (s.page()?, n.parent.ok_or_else(|| bad(cmd, "that node has no parent"))?);
    if doc.page_of(from) != Some(page) {
        return Err(bad(cmd, "that node is on another page"));
    }
    let bs = branches(doc);
    let at = doc.world_bounds(from).ok_or_else(|| bad(cmd, "that node has no place"))?;
    let new_h = MIND_NODE_SIZE * MIND_LINE_HEIGHT / 100.0;
    // The parent, the way, and where the new node's top-left goes on the page.
    let (parent, grow, top_left) = if sibling {
        let a = arriving(&bs, from).ok_or_else(|| bad(cmd, "the first node has no siblings: add a child"))?;
        // Its key lands between this node's and the next sibling's, so the order puts it right after.
        let to = if a.grow == Grow::Down {
            Point::new(at.x1 + MIND_GAP_Y / 2.0, at.y0)
        } else {
            Point::new(at.x0, at.y1 + MIND_GAP_Y / 2.0 - new_h / 2.0)
        };
        (a.parent, a.grow, to)
    } else {
        let grow = child_way(cmd, &bs, from, side.as_deref())?;
        let last = map_children(doc, &bs, from, grow).last().and_then(|l| doc.world_bounds(*l));
        let to = match grow {
            Grow::Down => Point::new(last.map_or(at.center().x - MIND_MIN_W / 2.0, |l| l.x1 + MIND_GAP_Y), at.y1 + MIND_GAP_X),
            Grow::Left | Grow::Right => {
                let top = last.map_or(at.center().y - new_h / 2.0, |l| l.y1 + MIND_GAP_Y);
                Point::new(if grow == Grow::Left { at.x0 - MIND_GAP_X - MIND_MIN_W } else { at.x1 + MIND_GAP_X }, top)
            }
        };
        (from, grow, to)
    };
    let local = doc.world_transform(container).inverse() * top_left;
    if !(local.x.is_finite() && local.y.is_finite()) {
        return Err(bad(cmd, "the new node can't be placed there"));
    }
    let text = text_param(p, "text");
    if editing.is_some() {
        textedit::end(s)?;
    }
    let doc = s.doc_mut()?;
    // A child of a folded node opens it, so the new node is in sight.
    fold::unfold_to(doc, &bs, parent);
    let (node, label) = make_node(doc, container, (local.x, local.y), &text, false)?;
    let line = branch(doc, page, parent, node, grow)?;
    // Continue a solid branch colour, leaving the first level and complex paints at the default.
    if let Some(b) = arriving(&bs, parent)
        && let [paint] = doc.get(b.line)?.strokes.as_slice()
        && let Some(color) = paint.solid_color()
    {
        doc.get_mut(line)?.strokes = vec![Paint::solid(color)];
    }
    s.set_selection(vec![node]);
    if boolean(p, "edit") == Some(true) {
        s.request_ui("board.editText", json!({"id": node}));
    }
    Ok(json!({"id": node, "text": label, "connector": line}))
}

/// The tree of a document's branches: for each layer its arriving branch (the lowest connector
/// id), and each parent's children by it.
type Children = BTreeMap<NodeId, Vec<Branch>>;

fn children_of(bs: &[Branch]) -> (BTreeSet<NodeId>, Children) {
    let mut arrived = BTreeSet::new();
    let mut kids: Children = BTreeMap::new();
    for b in bs {
        if arrived.insert(b.child) {
            kids.entry(b.parent).or_default().push(*b);
        }
    }
    (arrived, kids)
}

/// Every branch that no longer joins two layers of its own page is removed, and the layers it
/// joined that are still there count as stirred (so do the old ends of a touched branch: one that
/// is gone, or that was moved to join something else).
fn prune_branches(doc: &mut Document, before: &Document, touched: &BTreeSet<NodeId>) -> BTreeSet<NodeId> {
    let mut stirred = BTreeSet::new();
    let ends = |c: &Connector| [c.from.node(), c.to.node()].into_iter().flatten().collect::<Vec<NodeId>>();
    for id in touched {
        if let Some(BoardItem::Connector(c)) = before.node(*id).and_then(|n| n.board.as_ref())
            && c.branch
        {
            stirred.extend(ends(c));
        }
    }
    let mut gone = Vec::new();
    for n in doc.nodes() {
        let Some(BoardItem::Connector(c)) = &n.board else { continue };
        let page = doc.page_of(n.id);
        let joins = |e: &End| matches!(e, End::Node { node, .. } if doc.contains(*node) && page.is_some() && doc.page_of(*node) == page);
        if c.branch && !(joins(&c.from) && joins(&c.to) && c.from.node() != c.to.node()) {
            gone.push((n.id, ends(c)));
        }
    }
    for (line, joined) in gone {
        stirred.extend(joined);
        let _ = doc.remove(line);
    }
    stirred.retain(|i| doc.contains(*i));
    stirred
}

/// Whether `node` hangs (at any depth) under `top`. A chain of branches longer than there are
/// branches is a loop, which counts as yes.
fn hangs_under(bs: &[Branch], node: NodeId, top: NodeId) -> bool {
    let mut at = node;
    for _ in 0..=bs.len() {
        let Some(b) = arriving(bs, at) else { return false };
        if b.parent == top {
            return true;
        }
        at = b.parent;
    }
    true
}

/// A node that moved by itself (a drag, a nudge) and whose middle is now on another node becomes
/// that node's child, with everything under it: its branch leaves the new parent ("Dropping a node
/// on another node makes it that node's child"). A first node, with no branch arriving, and a
/// drop on a node under the moved one change nothing, nor does a node its map's layout put where
/// it is ([`laid_out`]). The layers whose places follow are stirred.
fn regraft(doc: &mut Document, before: &Document, touched: &BTreeSet<NodeId>) -> BTreeSet<NodeId> {
    let mut stirred = BTreeSet::new();
    // A node a fold hides is neither dropped nor dropped on.
    let is_node = |doc: &Document, id: NodeId| doc.node(id).is_some_and(|n| n.visible && matches!(n.board, Some(BoardItem::MindNode { .. })));
    for &id in touched {
        let moved = is_node(doc, id) && before.node(id).zip(doc.node(id)).is_some_and(|(b, n)| b.transform != n.transform);
        let Some(mid) = doc.world_bounds(id).map(|r| r.center()).filter(|_| moved) else { continue };
        let bs = branches(doc);
        let Some(a) = arriving(&bs, id) else { continue };
        let page = doc.page_of(id);
        let onto = doc
            .nodes()
            .map(|n| n.id)
            .filter(|t| *t != id && is_node(doc, *t) && doc.page_of(*t) == page && doc.world_bounds(*t).is_some_and(|r| r.contains(mid)))
            .find(|t| !hangs_under(&bs, *t, id));
        let Some(onto) = onto.filter(|t| *t != a.parent) else { continue };
        // Moved by its map's layout (`board.mindMapMove`, a layout change), not by itself.
        if laid_out(doc, &bs, id) {
            continue;
        }
        let grow = child_side(&bs, onto);
        let (out, back) = grow.sides();
        if let Some(BoardItem::Connector(c)) = doc.node_mut(a.line).and_then(|n| n.board.as_mut()) {
            c.from = End::Node { node: onto, side: out, at: None };
            c.to = End::Node { node: id, side: back, at: None };
            // Dropped between an org chart and a map that grows sideways: the new map's line.
            if (a.grow == Grow::Down) != (grow == Grow::Down) {
                set_routing(c, grow.routing());
            }
            stirred.extend([a.parent, onto, id]);
            // Dropped on a folded node: it opens, so the dropped node stays in sight.
            fold::unfold_to(doc, &bs, onto);
        }
    }
    stirred
}

/// Whether node `id` stands where its map's layout puts it: a command that laid the map out moved
/// it there, so it didn't move by itself (a node moved by hand has left its place).
fn laid_out(doc: &Document, bs: &[Branch], id: NodeId) -> bool {
    let (_, kids) = children_of(bs);
    let root = map_root(bs, id);
    let Some((boxes, _)) = map_boxes(doc, root, &kids, false) else { return false };
    let to = if child_side(bs, root) == Grow::Down { mind_layout_down(&boxes) } else { mind_layout(&boxes) };
    let at = to.into_iter().find(|(n, _)| *n == id).map(|(_, p)| p);
    at.zip(doc.world_bounds(id)).is_some_and(|(p, r)| (p - r.origin()).hypot() <= 1e-6)
}

/// The boxes of the map under `root`, breadth first (so a parent always comes before its
/// children), and the connectors that hold it together: those in sight, or with `all` those a fold
/// hides too. `None`: a box is missing, or the map has more than [`MIND_MAX_NODES`] nodes (it is
/// left as it is).
fn map_boxes(doc: &Document, root: NodeId, kids: &Children, all: bool) -> Option<(Vec<MindBox>, Vec<NodeId>)> {
    let first = doc.world_bounds(root)?;
    let mut boxes = vec![MindBox { id: root, rect: first, parent: None, left: false }];
    let (mut lines, mut seen) = (Vec::new(), BTreeSet::from([root]));
    let (mut at, mut depths) = (0, vec![0_usize]);
    while let Some(b) = boxes.get(at).copied() {
        let depth = depths.get(at).copied().unwrap_or(MIND_MAX_DEPTH);
        let open = all || !fold::is_folded(doc, b.id);
        for k in kids.get(&b.id).filter(|_| depth < MIND_MAX_DEPTH && open).into_iter().flatten() {
            if !seen.insert(k.child) {
                continue;
            }
            if boxes.len() >= MIND_MAX_NODES {
                return None;
            }
            boxes.push(MindBox { id: k.child, rect: doc.world_bounds(k.child)?, parent: Some(at), left: k.grow == Grow::Left });
            depths.push(depth + 1);
            lines.push(k.line);
        }
        at += 1;
    }
    Some((boxes, lines))
}

/// Move layer `id` by `d` on the page.
fn shift(doc: &mut Document, id: NodeId, d: Point) {
    let parent = doc.node(id).and_then(|n| n.parent).map_or(Affine::IDENTITY, |p| doc.world_transform(p));
    let inverse = parent.inverse();
    if !inverse.as_coeffs().iter().all(|v| v.is_finite()) {
        return;
    }
    if let Some(n) = doc.node_mut(id) {
        let moved = inverse * Affine::translate((d.x, d.y)) * parent * n.transform;
        if moved.as_coeffs().iter().all(|v| v.is_finite()) {
            n.transform = moved;
        }
    }
}

/// After layout and before connectors follow: the maps an edit touched are laid out again from
/// their first nodes (a map that is already in place is not written to, so the pass is idempotent).
/// A branch that no longer joins two layers of its page is removed first, which makes a deleted
/// node's children float free and a detached node stay detached; then a node dropped on another
/// node hangs from it ([`regraft`]). Those are the only structural writes.
pub(crate) fn settle_mind_maps(doc: &mut Document, before: &Document, touched: &BTreeSet<NodeId>) {
    if !is_board(doc) || touched.is_empty() {
        return;
    }
    // One look at every layer: a board without a branch, before or after the edit (nearly all),
    // goes no further. One whose last branch just went still shows what a fold hid.
    let has_branch = |d: &Document| d.nodes().any(|n| matches!(&n.board, Some(BoardItem::Connector(c)) if c.branch));
    if !has_branch(doc) && !has_branch(before) {
        return;
    }
    let mut stirred = prune_branches(doc, before, touched);
    stirred.extend(regraft(doc, before, touched));
    let bs = branches(doc);
    stirred.extend(fold::sync_folds(doc, before, &bs));
    if bs.is_empty() {
        return;
    }
    let hit = |doc: &Document, id: NodeId| touched.contains(&id) || doc.ancestors(id).iter().any(|a| touched.contains(a));
    let (arrived, kids) = children_of(&bs);
    let roots: Vec<NodeId> = kids.keys().copied().filter(|p| !arrived.contains(p)).collect();
    for root in roots {
        let Some((boxes, lines)) = map_boxes(doc, root, &kids, false) else { continue };
        let stale = boxes.iter().any(|b| stirred.contains(&b.id) || hit(doc, b.id)) || lines.iter().any(|l| hit(doc, *l));
        if stale && layable(doc, &boxes) {
            place(doc, &boxes, child_side(&bs, root) == Grow::Down);
        }
    }
}

/// A file's mind maps as it opens (a `.jam` import): every node's text measured and its frame
/// hugging it, then each map laid out from its first node and its branches routed, as the
/// normalize pass does after an edit.
pub(crate) fn settle_imported_maps(doc: &mut Document, nodes: &BTreeSet<NodeId>) {
    if !is_board(doc) || nodes.is_empty() {
        return;
    }
    for &id in nodes {
        let Some(label) = doc.node(id).and_then(|n| n.children.first().copied()) else { continue };
        let Some(n) = doc.node(label).filter(|n| matches!(n.kind, NodeKind::Text(_))) else { continue };
        let Some((w, h)) = figcraft_text::auto_size(n).filter(|(w, h)| w.is_finite() && h.is_finite()) else { continue };
        if let Some(n) = doc.node_mut(label) {
            (n.width, n.height) = (w, h);
        }
        if let Some(n) = doc.node_mut(id) {
            let min_h = n.child_layout.min_h.unwrap_or(0.0);
            (n.width, n.height) = (w.max(MIND_MIN_W), h.max(min_h));
        }
    }
    let before = doc.clone();
    settle_mind_maps(doc, &before, nodes);
    super::settle_routes(doc, &before, nodes);
}

/// Whether a map's boxes can be laid out: all finite, and none inside another (a map holding a
/// layer and something inside it would move that layer with its own children).
fn layable(doc: &Document, boxes: &[MindBox]) -> bool {
    let ids: BTreeSet<NodeId> = boxes.iter().map(|b| b.id).collect();
    boxes.iter().all(|b| [b.rect.x0, b.rect.y0, b.rect.x1, b.rect.y1].iter().all(|v| v.is_finite()))
        && !boxes.iter().any(|b| doc.ancestors(b.id).iter().any(|a| ids.contains(a)))
}

/// Every node of a map moved to where the layout puts it (an org chart's when `down`); a node in
/// place is not written to.
fn place(doc: &mut Document, boxes: &[MindBox], down: bool) {
    for (id, to) in if down { mind_layout_down(boxes) } else { mind_layout(boxes) } {
        let Some(was) = doc.world_bounds(id) else { continue };
        let d = to - was.origin();
        if d.x.is_finite() && d.y.is_finite() && d.hypot() > 1e-6 {
            shift(doc, id, Point::new(d.x, d.y));
        }
    }
}
