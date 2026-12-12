//! Mermaid flowcharts on a board: `board.mermaid` reads a flowchart written in Mermaid's text
//! syntax (its direction, nodes with their shapes and text, and links with their labels, arrowheads
//! and line styles) and places it as native shapes with text joined by connectors, laid out in
//! rows or columns along the diagram's direction, in one undo step. Everything it makes edits like
//! anything else on the board. Other diagram kinds and syntax it can't draw are refused with the
//! reason, never drawn in part.

use std::collections::HashMap;

use figcraft_doc::BoardShape;
use figcraft_geom::Point;
use figcraft_geom::kurbo::{self, ParamCurve};
use serde_json::{Map, Value, json};

use crate::board::require;
use crate::board_templates::{build, top_left};
use crate::cmd::CommandSpec;
use crate::params::string;
use crate::{Result, Session, bad, spec};

/// The longest source read, in bytes.
const MAX_SOURCE: usize = 200_000;
/// The most nodes and links a diagram may have.
const MAX_NODES: usize = 500;
const MAX_EDGES: usize = 1000;
/// Space between ranks (along the direction) and between neighbours in a rank.
const RANK_GAP: f64 = 100.0;
const CROSS_GAP: f64 = 60.0;
/// Space kept clear between a label and the shapes either side of it.
const LABEL_CLEAR: f64 = 24.0;
/// Space kept clear between the labels of links joining the same two nodes.
const PARALLEL_GAP: f64 = 16.0;
/// The most links joining the same two nodes: one by their facing sides, one by each side along
/// the flow.
const MAX_PARALLEL: usize = 3;
/// A dotted link's dashes and gaps, and a thick link's weight, as the connector bar sets them.
const DASHES: [f64; 2] = [8.0, 6.0];
const THICK: f64 = 4.0;

/// Which way a flowchart flows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Down,
    Up,
    Right,
    Left,
}

impl Direction {
    fn id(self) -> &'static str {
        match self {
            Direction::Down => "down",
            Direction::Up => "up",
            Direction::Right => "right",
            Direction::Left => "left",
        }
    }

    /// Whether ranks follow each other across the page (left to right or back).
    fn across(self) -> bool {
        matches!(self, Direction::Right | Direction::Left)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    /// Its id in the diagram.
    pub id: String,
    pub text: String,
    pub shape: BoardShape,
}

/// How a link's line is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Line {
    #[default]
    Solid,
    Dotted,
    Thick,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Edge {
    /// Indexes into [`Flowchart::nodes`].
    pub from: usize,
    pub to: usize,
    pub label: Option<String>,
    /// Its start and end caps, as `board.connector` names them.
    pub start: &'static str,
    pub end: &'static str,
    pub line: Line,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Flowchart {
    pub direction: Direction,
    /// In the order they first appear.
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
}

pub fn specs() -> Vec<CommandSpec> {
    vec![spec!(
        "board.mermaid",
        "Board from a Mermaid flowchart",
        "{source (Mermaid flowchart text: `flowchart TD` or `graph LR`, nodes, shapes, links with labels), x?, y? (its top-left on the page; default centred in the view)} → {direction, ids, nodes: {diagram id: layer id}, connectors}  shapes with text joined by connectors, selected; other diagram kinds and unsupported syntax are refused with the reason",
        true,
        mermaid_cmd
    )]
}

fn mermaid_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "board.mermaid";
    require(s, cmd)?;
    let source = string(p, "source").ok_or_else(|| bad(cmd, "`source` is the Mermaid flowchart's text"))?;
    let chart = parse(&source).map_err(|e| bad(cmd, e))?;
    let labels: Vec<Option<(f64, f64)>> = chart.edges.iter().map(|e| e.label.as_deref().map(crate::board::label_size)).collect();
    place_chart(s, p, &chart, &labels)
}

/// Board `chart` with its links' labels measured at `labels`, placed as `p` asks.
pub(crate) fn place_chart(s: &mut Session, p: &Value, chart: &Flowchart, labels: &[Option<(f64, f64)>]) -> Result<Value> {
    let cmd = "board.mermaid";
    let parallel = parallels(chart);
    let Layout { boxes, size, through } = layout(chart, labels);
    let at = top_left(cmd, s, p, size)?;
    let mut layers = Vec::with_capacity(chart.nodes.len());
    let mut connectors = Vec::with_capacity(chart.edges.len());
    let made = build(s, at, |b| {
        for (n, (x, y, w, h)) in chart.nodes.iter().zip(&boxes) {
            let p = json!({"shape": n.shape.id(), "width": w, "height": h, "text": n.text});
            layers.push(b.top("board.shape", *x, *y, p)?);
        }
        for ((e, (j, k)), line) in chart.edges.iter().zip(&parallel).zip(&through) {
            let mut p = json!({"style": "elbow", "startCap": e.start, "endCap": e.end});
            if let Some(label) = &e.label {
                p["label"] = json!(label);
            }
            if let Some(side) = parallel_side(chart.direction, *j, *k) {
                // Links between the same two shapes leave and arrive by opposite sides: elbows
                // that still go around what is in their way, with their labels on either side.
                p["fromSide"] = json!(side);
                p["toSide"] = json!(side);
            } else if let Some(c) = line {
                // A labelled link skipping ranks runs straight along the channel kept for it.
                let ends = ends_through(chart.direction, boxes[e.from], boxes[e.to], *c);
                let at = |(side, at): EndAt, n: usize| (side, on_outline(chart.nodes[n].shape, boxes[n], chart.direction, at));
                let ((from_side, from_at), (to_side, to_at)) = (at(ends.0, e.from), at(ends.1, e.to));
                p["fromSide"] = json!(from_side);
                p["fromAt"] = json!(from_at);
                p["toSide"] = json!(to_side);
                p["toAt"] = json!(to_at);
            }
            let id = b.connector(layers[e.from], layers[e.to], p)?;
            let stroke = &mut b.s.doc_mut()?.get_mut(id)?.stroke;
            match e.line {
                Line::Solid => {}
                Line::Dotted => stroke.dashes = DASHES.to_vec(),
                Line::Thick => stroke.weight = THICK,
            }
            connectors.push(id);
        }
        Ok(())
    })?;
    let nodes: Map<String, Value> = chart.nodes.iter().zip(&layers).map(|(n, id)| (n.id.clone(), json!(id))).collect();
    Ok(json!({"direction": chart.direction.id(), "ids": made, "nodes": nodes, "connectors": connectors}))
}

/// A node's x, y (from the diagram's top-left), width and height.
pub(crate) type Place = (f64, f64, f64, f64);

/// Each link's place among the links joining the same two nodes (either way) and how many those are.
pub(crate) fn parallels(chart: &Flowchart) -> Vec<(usize, usize)> {
    let mut groups: HashMap<(usize, usize), Vec<usize>> = HashMap::new();
    for (i, e) in chart.edges.iter().enumerate() {
        groups.entry((e.from.min(e.to), e.from.max(e.to))).or_default().push(i);
    }
    let mut out = vec![(0, 1); chart.edges.len()];
    for group in groups.values() {
        for (j, &i) in group.iter().enumerate() {
            out[i] = (j, group.len());
        }
    }
    out
}

/// The side both ends of link `j` of `k` joining the same two shapes take: one of the sides along
/// the flow, the first of three keeping the facing sides (`None`, as a lone link does).
fn parallel_side(dir: Direction, j: usize, k: usize) -> Option<&'static str> {
    let sides = if dir.across() { ["top", "bottom"] } else { ["left", "right"] };
    match k {
        2 => sides.get(j).copied(),
        3 => j.checked_sub(1).and_then(|j| sides.get(j).copied()),
        _ => None,
    }
}

/// A connector end's side and place on its box (fractions of it), as `board.connector` takes them.
type EndAt = (&'static str, [f64; 2]);

/// A link's ends on the facing sides of boxes `from` and `to`, where line `c` across the flow
/// (a coordinate across it, within both boxes) meets them.
fn ends_through(dir: Direction, from: Place, to: Place, c: f64) -> (EndAt, EndAt) {
    let across = dir.across();
    let centre = |(x, y, w, h): Place| if across { x + w / 2.0 } else { y + h / 2.0 };
    let onward = centre(to) > centre(from);
    // The far side of the box the link leaves (along the direction it goes) and the near side of
    // the other.
    let (out, into) = if onward { (1.0, 0.0) } else { (0.0, 1.0) };
    let side = |at: f64| match (across, at > 0.5) {
        (true, true) => "right",
        (true, false) => "left",
        (false, true) => "bottom",
        (false, false) => "top",
    };
    let at = |a: f64, (x, y, w, h): Place| {
        if across { [a, ((c - y) / h).clamp(0.0, 1.0)] } else { [((c - x) / w).clamp(0.0, 1.0), a] }
    };
    ((side(out), at(out, from)), (side(into), at(into, to)))
}

/// Spot `at` on the side of box `place` moved along the flow onto the outline of `shape` drawn in
/// it: an off-centre spot on a diamond's box is off the diamond. The spot stays where it was when
/// the outline doesn't cross its line.
fn on_outline(shape: BoardShape, (_, _, w, h): Place, dir: Direction, at: [f64; 2]) -> [f64; 2] {
    let across = dir.across();
    let line =
        if across { kurbo::Line::new((-1.0, at[1] * h), (w + 1.0, at[1] * h)) } else { kurbo::Line::new((at[0] * w, -1.0), (at[0] * w, h + 1.0)) };
    let along = |p: Point| if across { p.x / w } else { p.y / h };
    // The far side of the box takes the outline's farthest crossing, the near side its nearest.
    let far = (if across { at[0] } else { at[1] }) > 0.5;
    let hit = shape
        .path(w, h)
        .segments()
        .flat_map(|s| s.intersect_line(line))
        .map(|i| along(line.eval(i.line_t)))
        .filter(|v| v.is_finite())
        .reduce(|a, b| if far { a.max(b) } else { a.min(b) });
    match hit.map(|v| v.clamp(0.0, 1.0)) {
        Some(v) if across => [v, at[1]],
        Some(v) => [at[0], v],
        None => at,
    }
}

/// Where a diagram's nodes go.
pub(crate) struct Layout {
    pub(crate) boxes: Vec<Place>,
    /// The diagram's width and height.
    pub(crate) size: (f64, f64),
    /// For each link, the line across the flow (a coordinate across it) a labelled link skipping
    /// ranks runs along, through the channel kept clear for its label in each rank it skips.
    pub(crate) through: Vec<Option<f64>>,
}

/// How many times the channels are placed again after the nodes they push aside have moved.
const CHANNEL_PASSES: usize = 4;

/// Where the nodes go. Nodes are ranked by the longest path of links into them (links that close a
/// loop don't count) and each rank is a row (or column) centred on the others. The space between
/// two ranks fits the labels of the links between them. A labelled link that skips ranks gets that
/// room spread over the spaces it crosses, and runs straight along a line both its ends' boxes
/// share, with a channel as wide as its label kept clear of nodes on that line in each rank it
/// skips.
// shortcut: a rank keeps the nodes in the order they first appear, so links may cross, and a link
// skipping ranks whose ends' boxes share no line (or that joins shapes another link also joins)
// routes itself; order ranks by their neighbours' places if diagrams come out tangled.
pub(crate) fn layout(chart: &Flowchart, labels: &[Option<(f64, f64)>]) -> Layout {
    let rank = ranks(chart);
    let parallel = parallels(chart);
    let across = chart.direction.across();
    // (along, cross): along the direction and across it.
    let flip = |(w, h): (f64, f64)| if across { (w, h) } else { (h, w) };
    let mut sizes: Vec<(f64, f64)> = chart.nodes.iter().map(node_size).collect();
    // Links joining the same two nodes run by the nodes' sides (and the middle one through their
    // middles), so their labels sit side by side across the flow at least half a node apart: both
    // nodes are made wide enough to keep the labels clear of one another.
    let mut groups: HashMap<(usize, usize), Vec<f64>> = HashMap::new();
    for ((e, label), (j, _)) in chart.edges.iter().zip(labels).zip(&parallel) {
        let g = groups.entry((e.from.min(e.to), e.from.max(e.to))).or_default();
        g.resize(g.len().max(j + 1), 0.0);
        g[*j] = label.map_or(0.0, |l| flip(l).1);
    }
    for ((a, b), ls) in groups {
        let need = match ls[..] {
            [l0, l1] => (l0 + l1) / 2.0 + PARALLEL_GAP,
            [l0, l1, l2] => l0 + l1.max(l2) + 2.0 * PARALLEL_GAP,
            _ => continue,
        };
        for n in [a, b] {
            let (along, cross) = flip(sizes[n]);
            sizes[n] = flip((along, cross.max(need.ceil())));
        }
    }
    let ranks = rank.iter().max().map_or(0, |r| r + 1);
    let mut depth = vec![0.0f64; ranks];
    let mut members = vec![Vec::new(); ranks];
    for (n, (r, size)) in rank.iter().zip(&sizes).enumerate() {
        depth[*r] = depth[*r].max(flip(*size).0);
        members[*r].push(n);
    }
    // The space after each rank: a label sits in the middle of the space its link crosses.
    let mut gap = vec![RANK_GAP; ranks];
    // Labelled links: the link, its first and last rank, and its label's size along and across.
    let spans: Vec<(usize, usize, usize, (f64, f64))> = chart
        .edges
        .iter()
        .zip(labels)
        .enumerate()
        .filter_map(|(i, (e, l))| Some((i, rank[e.from].min(rank[e.to]), rank[e.from].max(rank[e.to]), flip((*l)?))))
        .collect();
    for &(_, a, b, (along, _)) in &spans {
        if b == a + 1 {
            gap[a] = gap[a].max(along + 2.0 * LABEL_CLEAR);
        }
    }
    // A link skipping ranks: the room along the flow is shared by the spaces it crosses.
    for &(_, a, b, (along, _)) in spans.iter().filter(|(_, a, b, _)| *b > a + 1) {
        let room = depth[a + 1..b].iter().sum::<f64>() + gap[a..b].iter().sum::<f64>();
        let short = along + 2.0 * LABEL_CLEAR - room;
        if short > 0.0 {
            gap[a..b].iter_mut().for_each(|g| *g += short / (b - a) as f64);
        }
    }
    // Across the flow: each rank centred on the line 0, then the nodes in the way of a skipping
    // link's channel pushed past it, again while that moves the ends of other channels' links.
    let cross_size = |n: usize| flip(sizes[n]).1;
    let mut centred = vec![0.0f64; sizes.len()];
    for m in &members {
        let breadth = m.iter().map(|&n| cross_size(n)).sum::<f64>() + CROSS_GAP * m.len().saturating_sub(1) as f64;
        let mut pos = -breadth / 2.0;
        for &n in m {
            centred[n] = pos;
            pos += cross_size(n) + CROSS_GAP;
        }
    }
    let skips: Vec<_> = spans.iter().copied().filter(|(i, a, b, _)| *b > a + 1 && parallel[*i].1 == 1).collect();
    // The line a link's ends' boxes share across the flow (the middle of what they share).
    let shared = |cross: &[f64], e: &Edge| {
        let lo = cross[e.from].max(cross[e.to]);
        let hi = (cross[e.from] + cross_size(e.from)).min(cross[e.to] + cross_size(e.to));
        (lo < hi).then_some((lo + hi) / 2.0)
    };
    let mut cross = centred.clone();
    let mut through: Vec<Option<f64>> = vec![None; chart.edges.len()];
    for _ in 0..CHANNEL_PASSES {
        let mut kept: Vec<Vec<(f64, f64)>> = vec![Vec::new(); ranks];
        let mut next = vec![None; chart.edges.len()];
        for &(i, a, b, (_, ext)) in &skips {
            if let Some(c) = shared(&cross, &chart.edges[i]) {
                next[i] = Some(c);
                kept[a + 1..b].iter_mut().for_each(|k| k.push((c - ext / 2.0 - CROSS_GAP, c + ext / 2.0 + CROSS_GAP)));
            }
        }
        if next == through {
            break;
        }
        through = next;
        for (r, m) in members.iter().enumerate() {
            let Some(&first) = m.first() else { continue };
            let mut pos = centred[first];
            for &n in m {
                // Past every channel it would cut into (each passed once: `pos` only grows).
                while let Some(&(_, end)) = kept[r].iter().find(|(s, e)| pos < *e && pos + cross_size(n) > *s) {
                    pos = end;
                }
                cross[n] = pos;
                pos += cross_size(n) + CROSS_GAP;
            }
        }
    }
    // A channel only counts where the nodes ended up leave it clear and its link's ends still share
    // its line; any other link routes itself.
    for &(i, a, b, (_, ext)) in &skips {
        let e = &chart.edges[i];
        let clear = |c: f64| members[a + 1..b].iter().flatten().all(|&n| cross[n] >= c + ext / 2.0 || cross[n] + cross_size(n) <= c - ext / 2.0);
        let within = |n: usize, c: f64| cross[n] < c && c < cross[n] + cross_size(n);
        if !through[i].is_some_and(|c| within(e.from, c) && within(e.to, c) && clear(c)) {
            through[i] = None;
        }
    }
    let low = cross.iter().copied().fold(f64::INFINITY, f64::min);
    let low = if low.is_finite() { low } else { 0.0 };
    let widest = cross.iter().enumerate().map(|(n, c)| c + cross_size(n) - low).fold(0.0, f64::max);
    let total = depth.iter().sum::<f64>() + gap.iter().take(ranks.saturating_sub(1)).sum::<f64>();
    // Where each rank starts along the direction, first rank first.
    let mut start = Vec::with_capacity(ranks);
    let mut pos = 0.0;
    for (d, g) in depth.iter().zip(&gap) {
        start.push(pos);
        pos += d + g;
    }
    let backwards = matches!(chart.direction, Direction::Up | Direction::Left);
    let boxes = rank
        .iter()
        .zip(&sizes)
        .zip(&cross)
        .map(|((r, size), c)| {
            let along = flip(*size).0;
            let mut a = start[*r] + (depth[*r] - along) / 2.0;
            if backwards {
                a = total - a - along;
            }
            let (x, y) = flip((a, c - low));
            (x, y, size.0, size.1)
        })
        .collect();
    Layout { boxes, size: flip((total, widest)), through: through.into_iter().map(|c| c.map(|c| c - low)).collect() }
}

/// Each node's rank: the longest chain of links leading to it, links that close a loop left out.
fn ranks(chart: &Flowchart) -> Vec<usize> {
    let n = chart.nodes.len();
    let mut out: Vec<Vec<usize>> = vec![Vec::new(); n];
    for e in &chart.edges {
        out[e.from].push(e.to);
    }
    // Depth-first from each node in order; a link to a node still on the path closes a loop.
    #[derive(Clone, Copy, PartialEq)]
    enum Seen {
        No,
        OnPath,
        Done,
    }
    let mut seen = vec![Seen::No; n];
    let mut forward: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut post = Vec::with_capacity(n);
    for root in 0..n {
        if seen[root] != Seen::No {
            continue;
        }
        seen[root] = Seen::OnPath;
        let mut stack = vec![(root, 0usize)];
        while let Some((v, i)) = stack.last_mut() {
            let v = *v;
            if let Some(&to) = out[v].get(*i) {
                *i += 1;
                match seen[to] {
                    Seen::OnPath => {}
                    Seen::Done => forward[v].push(to),
                    Seen::No => {
                        forward[v].push(to);
                        seen[to] = Seen::OnPath;
                        stack.push((to, 0));
                    }
                }
            } else {
                seen[v] = Seen::Done;
                post.push(v);
                stack.pop();
            }
        }
    }
    let mut rank = vec![0usize; n];
    for &v in post.iter().rev() {
        for &to in &forward[v] {
            rank[to] = rank[to].max(rank[v] + 1);
        }
    }
    rank
}

/// A node's width and height: room for its text, more for outlines that leave less inside.
fn node_size(n: &Node) -> (f64, f64) {
    let longest = n.text.lines().map(|l| l.chars().count()).max().unwrap_or(0) as f64;
    let w = (longest * 9.0 + 60.0).clamp(160.0, 320.0);
    // Lines wrapped at the width, roughly 30 characters each at its widest.
    let lines: f64 = n.text.lines().map(|l| (l.chars().count() as f64 * 9.0 / (w - 60.0)).ceil().max(1.0)).sum();
    let h = (lines * 24.0 + 56.0).max(96.0);
    let grow = match n.shape {
        BoardShape::Diamond => 1.5,
        BoardShape::Ellipse | BoardShape::Hexagon => 1.2,
        _ => 1.0,
    };
    ((w * grow).round(), (h * grow).round())
}

/// Statement keywords a flowchart may have that a board can't take (yet).
const REFUSED: &[(&str, &str)] = &[
    ("subgraph", "subgraphs"),
    ("end", "subgraphs"),
    ("direction", "subgraph directions"),
    ("classDef", "classes and styles"),
    ("class", "classes and styles"),
    ("style", "classes and styles"),
    ("linkStyle", "link styles"),
    ("click", "click actions"),
    ("accTitle", "accessible titles"),
    ("accDescr", "accessible descriptions"),
];

/// What a node's brackets make: a board shape, or the name of an outline no board shape draws.
type ShapeOf = std::result::Result<BoardShape, &'static str>;

/// Node shapes: the opening, then each closing it may have with what it becomes.
const SHAPES: &[(&str, &[(&str, ShapeOf)])] = &[
    ("(((", &[(")))", Err("double circle"))]),
    ("([", &[("])", Ok(BoardShape::RoundedRectangle))]),
    ("[[", &[("]]", Ok(BoardShape::PredefinedProcess))]),
    ("[(", &[(")]", Ok(BoardShape::Database))]),
    ("((", &[("))", Ok(BoardShape::Ellipse))]),
    ("{{", &[("}}", Ok(BoardShape::Hexagon))]),
    // The board's trapezoid is wider at the bottom, as `[/…\]` is.
    ("[/", &[("/]", Ok(BoardShape::ParallelogramRight)), ("\\]", Ok(BoardShape::Trapezoid))]),
    ("[\\", &[("\\]", Ok(BoardShape::ParallelogramLeft)), ("/]", Err("upside-down trapezoid"))]),
    ("[", &[("]", Ok(BoardShape::Rectangle))]),
    ("(", &[(")", Ok(BoardShape::RoundedRectangle))]),
    ("{", &[("}", Ok(BoardShape::Diamond))]),
];

/// Reads a Mermaid flowchart; why not, when it can't become a board.
pub fn parse(src: &str) -> std::result::Result<Flowchart, String> {
    if src.len() > MAX_SOURCE {
        return Err(format!("the diagram is longer than {MAX_SOURCE} bytes"));
    }
    let mut lines = src.lines().enumerate().map(|(i, l)| (i + 1, l.trim())).filter(|(_, l)| !l.is_empty() && !l.starts_with("%%")).peekable();
    // Front matter (a title, settings) between `---` lines says nothing a board keeps.
    if lines.peek().is_some_and(|(_, l)| *l == "---") {
        lines.next();
        if !lines.by_ref().any(|(_, l)| l == "---") {
            return Err("the front matter that starts with `---` isn't closed".into());
        }
    }
    let Some((no, header)) = lines.next() else { return Err("the diagram is empty: start it with `flowchart TD` or `graph LR`".into()) };
    let mut p = Parser { chart: Flowchart { direction: Direction::Down, nodes: Vec::new(), edges: Vec::new() }, index: HashMap::new() };
    let mut c = Cursor { s: header, i: 0 };
    let kind = c.take_while(|ch| !ch.is_whitespace() && ch != ';');
    if kind != "flowchart" && kind != "graph" {
        return Err(format!("only flowcharts (`flowchart` or `graph`) can become a board, not `{kind}`"));
    }
    c.ws();
    let dir = c.take_while(char::is_alphanumeric);
    p.chart.direction = match dir {
        "" | "TB" | "TD" => Direction::Down,
        "BT" => Direction::Up,
        "LR" => Direction::Right,
        "RL" => Direction::Left,
        other => return Err(format!("line {no}: `{other}` isn't a direction (TB, TD, BT, LR or RL)")),
    };
    c.ws();
    let header_rest = if c.eat(";") { Some((no, c.rest())) } else { None };
    if header_rest.is_none() && !c.rest().is_empty() {
        return Err(format!("line {no}: unexpected `{}`", snippet(c.rest())));
    }
    for (no, line) in header_rest.into_iter().chain(lines) {
        p.line(line).map_err(|e| format!("line {no}: {e}"))?;
    }
    let chart = p.chart;
    if let Some((i, _)) = parallels(&chart).iter().enumerate().find(|(_, (_, k))| *k > MAX_PARALLEL) {
        let e = &chart.edges[i];
        let (a, b) = (&chart.nodes[e.from].id, &chart.nodes[e.to].id);
        return Err(format!("`{a}` and `{b}` are joined by more than {MAX_PARALLEL} links, more than a board keeps apart"));
    }
    Ok(chart)
}

struct Parser {
    chart: Flowchart,
    /// Node ids to their index.
    index: HashMap<String, usize>,
}

impl Parser {
    /// One line: statements separated by `;`.
    fn line(&mut self, line: &str) -> std::result::Result<(), String> {
        let mut c = Cursor { s: line, i: 0 };
        loop {
            c.ws();
            if c.rest().is_empty() {
                return Ok(());
            }
            if !c.eat(";") {
                self.statement(&mut c)?;
                c.ws();
                if !c.rest().is_empty() && !c.eat(";") {
                    return Err(format!("unexpected `{}`", snippet(c.rest())));
                }
            }
        }
    }

    /// Nodes, or nodes joined by links: `A --> B -- text --> C & D`.
    fn statement(&mut self, c: &mut Cursor) -> std::result::Result<(), String> {
        let word = Cursor { s: c.rest(), i: 0 }.take_while(|ch| ch.is_alphanumeric() || ch == '_').to_string();
        if let Some((_, what)) = REFUSED.iter().find(|(k, _)| *k == word) {
            return Err(format!("{what} (`{word}`) can't become a board yet"));
        }
        let mut left = self.group(c)?;
        loop {
            c.ws();
            let Some(link) = edge(c)? else { return Ok(()) };
            c.ws();
            let right = self.group(c)?;
            for &from in &left {
                for &to in &right {
                    if from == to {
                        return Err(format!("`{}` links to itself, and a connector joins two different shapes", self.chart.nodes[from].id));
                    }
                    if self.chart.edges.len() == MAX_EDGES {
                        return Err(format!("the diagram has more than {MAX_EDGES} links"));
                    }
                    self.chart.edges.push(Edge { from, to, ..link.clone() });
                }
            }
            left = right;
        }
    }

    /// Nodes joined by `&`.
    fn group(&mut self, c: &mut Cursor) -> std::result::Result<Vec<usize>, String> {
        let mut nodes = vec![self.node(c)?];
        loop {
            let at = c.i;
            c.ws();
            if !c.eat("&") {
                c.i = at;
                return Ok(nodes);
            }
            c.ws();
            nodes.push(self.node(c)?);
        }
    }

    /// A node: its id, then its shape and text if it gives them.
    fn node(&mut self, c: &mut Cursor) -> std::result::Result<usize, String> {
        let id = c.take_while(|ch| ch.is_alphanumeric() || ch == '_').to_string();
        if id.is_empty() {
            return Err(format!("expected a node id at `{}`", snippet(c.rest())));
        }
        if c.rest().starts_with(":::") {
            return Err(format!("classes (`{id}:::…`) can't become a board yet"));
        }
        if c.rest().starts_with("@{") {
            return Err(format!("shapes given as data (`{id}@{{…}}`) can't become a board yet"));
        }
        if c.rest().starts_with('>') {
            return Err(format!("`{id}`'s flag shape (`>…]`) has no board shape"));
        }
        let shaped = match SHAPES.iter().find(|(open, _)| c.rest().starts_with(open)) {
            Some((open, closes)) => {
                c.i += open.len();
                Some(shape_text(c, &id, open, closes)?)
            }
            None => None,
        };
        let i = match self.index.get(&id) {
            Some(&i) => i,
            None => {
                if self.chart.nodes.len() == MAX_NODES {
                    return Err(format!("the diagram has more than {MAX_NODES} nodes"));
                }
                self.chart.nodes.push(Node { id: id.clone(), text: id.clone(), shape: BoardShape::Rectangle });
                self.index.insert(id, self.chart.nodes.len() - 1);
                self.chart.nodes.len() - 1
            }
        };
        // As in Mermaid, the last shape and text given for a node are the ones it has.
        if let Some((text, shape)) = shaped {
            self.chart.nodes[i].text = text;
            self.chart.nodes[i].shape = shape;
        }
        Ok(i)
    }
}

/// A node's text up to one of `closes` (quoted, or plain up to the first closing), and its shape.
fn shape_text(c: &mut Cursor, id: &str, open: &str, closes: &[(&str, ShapeOf)]) -> std::result::Result<(String, BoardShape), String> {
    let unclosed = || format!("`{id}`'s text isn't closed with `{}`", closes.first().map_or("", |(close, _)| *close));
    let rest = c.rest();
    let (text, after) = match rest.strip_prefix('"') {
        Some(quoted) => {
            let end = quoted.find('"').ok_or_else(unclosed)?;
            (&quoted[..end], &quoted[end + 1..])
        }
        None => {
            let end = closes.iter().filter_map(|(close, _)| in_statement(rest, close)).min().ok_or_else(unclosed)?;
            (&rest[..end], &rest[end..])
        }
    };
    let (close, shape) = closes.iter().find(|(close, _)| after.starts_with(close)).ok_or_else(unclosed)?;
    let shape = shape.map_err(|name| format!("`{id}`'s {name} (`{open}…{close}`) has no board shape"))?;
    c.i = c.s.len() - after.len() + close.len();
    Ok((clean(text), shape))
}

/// Where `pat` first is in `rest` before the statement ends at a `;` (one inside quotes doesn't
/// end it, nor does a `pat` inside quotes count).
fn in_statement(rest: &str, pat: &str) -> Option<usize> {
    let mut quoted = false;
    for (i, ch) in rest.char_indices() {
        if !quoted && rest[i..].starts_with(pat) {
            return Some(i);
        }
        match ch {
            '"' => quoted = !quoted,
            ';' if !quoted => return None,
            _ => {}
        }
    }
    None
}

/// A link between nodes at the cursor, if there is one: its line, ends and label (all but which
/// nodes it joins).
fn edge(c: &mut Cursor) -> std::result::Result<Option<Edge>, String> {
    let at = c.i;
    let start = if c.eat("<") { "triangleArrow" } else { "none" };
    let mut label = None;
    let line;
    if c.eat("-.") {
        line = Line::Dotted;
        c.take_while(|ch| ch == '.');
        if !c.eat("-") {
            // `-. text .->`
            let end = in_statement(c.rest(), ".-").ok_or("a link's text after `-.` isn't closed with `.->` or `.-`")?;
            label = Some(c.rest()[..end].to_string());
            c.i += end + 2;
        }
    } else if c.rest().starts_with("--") || c.rest().starts_with("==") {
        let ch = if c.rest().starts_with('-') { '-' } else { '=' };
        line = if ch == '=' { Line::Thick } else { Line::Solid };
        let run = c.take_while(|x| x == ch).len();
        if run == 2 && !c.rest().starts_with('>') && !marker_ahead(c) {
            // `-- text -->`, `== text ==>`
            let close: String = [ch, ch].iter().collect();
            let end = in_statement(c.rest(), &close).ok_or_else(|| format!("a link's text after `{close}` isn't closed with `{close}>`"))?;
            label = Some(c.rest()[..end].to_string());
            c.i += end;
            // It closes with an end (`-->`, `--o`, `--x`) or, open, with three or more (`---`).
            if c.take_while(|x| x == ch).len() < 3 && !c.rest().starts_with('>') && !marker_ahead(c) {
                return Err(format!("a link's text after `{close}` is closed with `{close}>` or `{close}{ch}`, not `{close}`"));
            }
        }
    } else {
        c.i = at;
        return Ok(None);
    }
    let end = if c.eat(">") {
        "triangleArrow"
    } else if c.eat("o") {
        "circleFilled"
    } else if marker_ahead(c) {
        return Err("crossed link ends (`--x`) have no connector end".into());
    } else {
        "none"
    };
    let before = c.i;
    c.ws();
    if c.eat("|") {
        let end = in_statement(c.rest(), "|").ok_or("a link's text after `|` isn't closed with `|`")?;
        label = Some(c.rest()[..end].to_string());
        c.i += end + 1;
    } else {
        c.i = before;
    }
    let label = label.map(|l| clean(l.trim().trim_matches('"'))).filter(|l| !l.is_empty());
    Ok(Some(Edge { from: 0, to: 0, label, start, end, line }))
}

/// Whether the cursor, right after a link's dashes, is at an `o` or `x` end. As in Mermaid, one
/// straight after them is the link's end even with a node id after it (`A---oB` links to `B`); a
/// node id that starts with the letter is set apart by a space (`A --- oB`).
fn marker_ahead(c: &Cursor) -> bool {
    c.rest().starts_with(['o', 'x'])
}

/// Text as a board shows it: line breaks for `<br>`, Markdown backticks and outer space gone.
fn clean(text: &str) -> String {
    let text = text.trim();
    let text = text.strip_prefix('`').and_then(|t| t.strip_suffix('`')).unwrap_or(text);
    ["<br/>", "<br />", "<br>"].iter().fold(text.to_string(), |t, br| t.replace(br, "\n")).trim().to_string()
}

/// The start of `s`, for an error.
fn snippet(s: &str) -> String {
    let mut out: String = s.chars().take(24).collect();
    if out.len() < s.len() {
        out.push('…');
    }
    out
}

struct Cursor<'a> {
    s: &'a str,
    /// A byte offset on a character boundary.
    i: usize,
}

impl<'a> Cursor<'a> {
    fn rest(&self) -> &'a str {
        &self.s[self.i..]
    }

    fn eat(&mut self, t: &str) -> bool {
        let found = self.rest().starts_with(t);
        if found {
            self.i += t.len();
        }
        found
    }

    fn take_while(&mut self, f: impl Fn(char) -> bool) -> &'a str {
        let rest = self.rest();
        let n = rest.find(|ch| !f(ch)).unwrap_or(rest.len());
        self.i += n;
        &rest[..n]
    }

    fn ws(&mut self) {
        self.take_while(char::is_whitespace);
    }
}
