//! Elements become layers: a box with content a frame with auto layout, a run of text a text
//! layer, images and SVGs what they are. Sizes that depend on measured content are recorded in
//! [`Made`] and settled afterwards.
use std::collections::{BTreeMap, BTreeSet};

use figcraft_color::{ImageScaleMode, Paint, PaintKind};
use figcraft_doc::{AutoLayout, CellAlign, CrossAlign, Document, GridTrack, LayoutMode, MainAlign, Node, NodeId, NodeKind, StrokeAlign, TextData};

use super::assets::{Picture, Pictures, missing, stretched};
use super::dom::{BODY, Child, Dom, HTML};
use super::style::{Len, SIDES, Style, length};
use super::text::{Piece, list_item, text};
use super::{Notes, css_color, number, paint, parts};
use crate::Result;

/// A layer taken out of the flow, placed against `within` once that has its size.
pub(super) struct Absolute {
    pub node: NodeId,
    pub within: NodeId,
    /// top, right, bottom, left.
    pub inset: [Option<Len>; 4],
    pub size: [Option<Len>; 2],
    /// What content-box sizes leave out.
    pub around: [f64; 2],
    pub margin: [f64; 4],
    pub transform: String,
    pub who: String,
}

/// What percentages of a padding are parts of.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Whole {
    /// The room inside the holder's padding.
    Content,
    /// The item's cell in a grid.
    Cell,
    /// The holder without its borders, for an absolute part.
    PaddingBox,
}

/// How a grid column follows its content.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Follows {
    /// As wide as the content, less where there is no room, more where some is left.
    Auto,
    /// As before, but never more.
    AutoAtMost,
    Narrowest,
    Widest,
}

/// The percentages in a layer's padding: its container may get another width than was expected.
pub(super) struct Padding {
    pub holder: NodeId,
    pub whole: Whole,
    pub percent: [f64; 4],
    /// The width the layer's padding was made for, once there is one.
    pub used: Option<f64>,
    /// Which sizes the style gives without the padding (`box-sizing: content-box`).
    pub sized: [bool; 2],
    pub content_box: bool,
    /// How much the padding grew since the layer was built, across and down.
    pub grown: [f64; 2],
    pub who: String,
}

/// The layers of a page, with what is still open about them.
pub(super) struct Made {
    pub root: NodeId,
    pub ids: BTreeMap<String, NodeId>,
    pub notes: Notes,
    pub pictures: Pictures,
    /// Layers that take the room their parent has, per axis (across, down).
    pub fill: [BTreeSet<NodeId>; 2],
    /// How much a row's items give way when they don't fit (1 when not listed).
    pub shrink: BTreeMap<NodeId, f64>,
    /// Items that share a row's free space in unequal parts, and whether they grow from nothing.
    pub shares: BTreeMap<NodeId, (f64, bool)>,
    /// Texts that stay on one line.
    pub nowrap: BTreeSet<NodeId>,
    /// Layers whose minimum height is their row's ([`super::settle`]).
    pub leveled: BTreeSet<NodeId>,
    pub absolute: Vec<Absolute>,
    /// Layers with percentages in their padding.
    pub padding: BTreeMap<NodeId, Padding>,
    /// The columns of grids that have some that follow their content.
    pub columns: BTreeMap<NodeId, Vec<Option<Follows>>>,
    /// Borders, and the padding that is no percentage, on the left and right of each container.
    pub insides: BTreeMap<NodeId, f64>,
    /// Backgrounds, painted once the box has its size: (layer, images, size, element).
    pub backgrounds: Vec<(NodeId, String, Option<String>, String)>,
    pub radii: Vec<(NodeId, [Len; 4])>,
    /// Whether a layer is positioned, its z-index and its place in the page, for the paint order.
    pub paint_order: BTreeMap<NodeId, (bool, i64, usize)>,
}

#[derive(Clone, Copy, PartialEq)]
enum Flow {
    /// Block flow: children under each other, as wide as the parent.
    Stack,
    Row,
    Column,
    Grid,
    /// A box in a line of text, or placed absolutely: as large as its content.
    Loose,
}

/// What an element knows about the box it goes into.
#[derive(Clone, Copy)]
struct Room {
    flow: Flow,
    /// The width and height percentages refer to.
    size: [Option<f64>; 2],
    /// The widest content may get.
    avail: Option<f64>,
    /// The layer of the block the element is in.
    holder: NodeId,
    /// The containing block of absolute parts.
    block: NodeId,
    block_size: [Option<f64>; 2],
}

/// A built child, with what the parent still has to do for it.
struct Item {
    node: NodeId,
    margin: [f64; 4],
    auto: [bool; 4],
    /// Its alignment across the flow, when it isn't the parent's.
    align: Option<CellAlign>,
    order: i64,
}

pub(super) const PADDING_IGNORED: &str = "a percentage `padding` is ignored where the parent has no set width";

struct Builder<'a> {
    doc: &'a mut Document,
    dom: &'a Dom,
    styles: &'a [Style],
    /// Where the page goes: absolute parts never land there.
    outside: NodeId,
    /// The width of each element's container, once known: percentages of its padding refer to it.
    within: BTreeMap<usize, f64>,
    made: Made,
}

fn is_atom(dom: &Dom, styles: &[Style], el: usize) -> bool {
    let (Some(e), Some(s)) = (dom.els.get(el), styles.get(el)) else { return false };
    matches!(e.tag.as_str(), "img" | "svg")
        || (s.display() == "inline" && s.has_box())
        || matches!(s.display(), "inline-block" | "inline-flex" | "inline-grid")
}

fn is_absolute(s: &Style) -> bool {
    matches!(s.get("position"), Some("absolute" | "fixed"))
}

/// An alignment keyword, `None` for stretch and what falls back to it.
fn alignment(v: Option<&str>) -> Option<CellAlign> {
    match v.map(|v| v.trim_start_matches("safe ")) {
        Some("center") => Some(CellAlign::Center),
        Some("flex-start" | "start" | "self-start" | "left" | "baseline") => Some(CellAlign::Min),
        Some("flex-end" | "end" | "self-end" | "right") => Some(CellAlign::Max),
        _ => None,
    }
}

fn cross(a: CellAlign) -> CrossAlign {
    match a {
        CellAlign::Min => CrossAlign::Min,
        CellAlign::Center => CrossAlign::Center,
        CellAlign::Max => CrossAlign::Max,
    }
}

fn main(a: CellAlign) -> MainAlign {
    match a {
        CellAlign::Min => MainAlign::Min,
        CellAlign::Center => MainAlign::Center,
        CellAlign::Max => MainAlign::Max,
    }
}

/// Two block margins that touch: the larger one, a negative one taken off it.
fn collapsed(a: f64, b: f64) -> f64 {
    a.max(b).max(0.0) + a.min(b).min(0.0)
}

/// The start and end sides of a flow's main axis and of the axis across it.
fn axes(flow: Flow) -> ([usize; 2], [usize; 2]) {
    if flow == Flow::Row { ([3, 1], [0, 2]) } else { ([0, 2], [3, 1]) }
}

impl Builder<'_> {
    fn style(&self, el: usize) -> Style {
        let mut s = self.styles.get(el).cloned().unwrap_or_default();
        if let Some(w) = self.within.get(&el) {
            s.resolve_padding(*w);
        }
        s
    }

    fn who(&self, el: usize) -> String {
        self.dom.els.get(el).map(|e| e.label()).unwrap_or_default()
    }

    fn note(&mut self, what: &str, el: usize) {
        let who = self.who(el);
        self.made.notes.add(what, &who);
    }

    fn name(&self, el: usize) -> String {
        let Some(e) = self.dom.els.get(el) else { return String::new() };
        let given = [e.id.as_str(), e.attr("aria-label").unwrap_or(""), e.attr("alt").unwrap_or(""), e.classes.first().map_or("", |c| c.as_str())];
        given.into_iter().map(str::trim).find(|n| !n.is_empty()).unwrap_or(&e.tag).chars().take(100).collect()
    }

    fn add(&mut self, kind: NodeKind, name: &str, parent: NodeId) -> Result<NodeId> {
        let id = self.doc.alloc_id();
        let mut n = Node::new(id, kind, name, 0.0, 0.0);
        n.clip = false;
        if !matches!(n.kind, NodeKind::Text(_)) {
            n.fills.clear();
        }
        Ok(self.doc.insert(n, parent, None)?)
    }

    fn frame(&mut self, name: &str, parent: NodeId, mode: LayoutMode) -> Result<NodeId> {
        let id = self.add(NodeKind::Frame, name, parent)?;
        let n = self.doc.get_mut(id)?;
        n.layout = Some(AutoLayout { mode, gap: 0.0, cross_gap: 0.0, padding: [0.0; 4], ..AutoLayout::default() });
        n.child_layout.sizing_h = figcraft_doc::Sizing::Hug;
        n.child_layout.sizing_v = figcraft_doc::Sizing::Hug;
        Ok(id)
    }

    /// Give the ids of `el` and the inline elements around it, up to block `block`, to `node`.
    fn inline_ids(&mut self, el: usize, block: usize, node: NodeId) {
        let mut at = Some(el);
        while let Some((i, e)) = at.filter(|i| *i != block).and_then(|i| Some((i, self.dom.els.get(i)?))) {
            if !e.id.is_empty() {
                self.made.ids.entry(e.id.clone()).or_insert(node);
            }
            at = e.parent.filter(|p| *p != i);
        }
    }

    fn known(&mut self, el: usize, node: NodeId) {
        if let Some(e) = self.dom.els.get(el).filter(|e| !e.id.is_empty()) {
            self.made.ids.entry(e.id.clone()).or_insert(node);
        }
        let s = self.style(el);
        let positioned = s.get("position").is_some_and(|p| p != "static");
        self.made.paint_order.insert(node, (positioned, s.num("z-index").unwrap_or(0.0) as i64, el));
    }

    // ---------------------------------------------------------------- content

    /// The children of `el` in groups: boxes, and the runs of inline content between them.
    /// Absolute parts come apart in `loose`.
    fn groups(&self, el: usize, loose: &mut Vec<usize>) -> Vec<Group> {
        let flex = matches!(self.style(el).display(), "flex" | "inline-flex" | "grid" | "inline-grid");
        let mut out = Vec::new();
        let mut line = Vec::new();
        for child in self.dom.els.get(el).into_iter().flat_map(|e| &e.children) {
            let own_box = match child {
                Child::Text(_) => false,
                Child::El(c) if is_absolute(&self.style(*c)) => {
                    if self.style(*c).display() != "none" {
                        loose.push(*c);
                    }
                    continue;
                }
                Child::El(c) => (flex && self.tag(*c) != "br") || self.is_block(*c),
            };
            match child {
                Child::El(c) if own_box => {
                    out.push(Group::Line(std::mem::take(&mut line)));
                    out.push(Group::Box(*c));
                }
                child => self.pieces(child, el, &mut line, loose),
            }
        }
        out.push(Group::Line(line));
        out.retain(|g| match g {
            Group::Box(c) => self.style(*c).display() != "none",
            Group::Line(p) => p.iter().any(|p| match p {
                Piece::Text(t, by) => {
                    !t.trim().is_empty() || (self.style(*by).get("white-space").is_some_and(|w| w.starts_with("pre")) && !t.is_empty())
                }
                Piece::Atom(_) => true,
                Piece::Break => false,
            }),
        });
        out
    }

    fn tag(&self, el: usize) -> &str {
        self.dom.els.get(el).map_or("", |e| e.tag.as_str())
    }

    /// Whether `el` stands on lines of its own: a block, or an inline element with a block inside.
    fn is_block(&self, el: usize) -> bool {
        let s = self.style(el);
        match s.display() {
            "none" => false,
            "inline" | "contents" => {
                !is_atom(self.dom, self.styles, el) && self.dom.child_elements(el).any(|c| !is_absolute(&self.style(c)) && self.is_block(c))
            }
            d => !d.starts_with("inline"),
        }
    }

    fn pieces(&self, child: &Child, by: usize, out: &mut Vec<Piece>, loose: &mut Vec<usize>) {
        match child {
            Child::Text(t) => out.push(Piece::Text(t.clone(), by)),
            Child::El(c) => {
                let s = self.style(*c);
                if s.display() == "none" {
                } else if is_absolute(&s) {
                    loose.push(*c);
                } else if self.tag(*c) == "br" {
                    out.push(Piece::Break);
                } else if is_atom(self.dom, self.styles, *c) {
                    out.push(Piece::Atom(*c));
                } else {
                    for child in self.dom.els.get(*c).into_iter().flat_map(|e| &e.children) {
                        self.pieces(child, *c, out, loose);
                    }
                }
            }
        }
    }

    /// The text of `pieces`, with the elements they come from.
    fn text_of(&mut self, pieces: &[Piece], el: usize) -> Option<Words> {
        let (dom, styles) = (self.dom, self.styles);
        // What a block's own opacity does is up to its layer.
        let ink = |by: usize| {
            let hidden = |i: usize| styles.get(i).is_some_and(|s| s.get("visibility").is_some_and(|v| v != "visible"));
            let mut shows = if hidden(by) && !hidden(el) { 0.0 } else { 1.0 };
            let mut at = Some(by);
            while let Some(i) = at.filter(|i| *i != el) {
                shows *= styles.get(i).map_or(1.0, Style::opacity);
                at = dom.els.get(i).and_then(|e| e.parent);
            }
            shows as f32
        };
        let link = |el: usize| {
            let mut at = Some(el);
            while let Some(e) = at.and_then(|i| dom.els.get(i)) {
                if e.tag == "a" {
                    return e.attr("href").filter(|h| !h.starts_with(['#', 'j', 'J']) && !h.is_empty()).map(str::to_string);
                }
                at = e.parent;
            }
            None
        };
        let who = self.who(el);
        let data = text(pieces, el, styles, &link, &ink, &mut self.made.notes, &who)?;
        let from = pieces.iter().filter_map(|p| if let Piece::Text(_, by) = p { Some(*by) } else { None }).collect();
        Some(Words { data, from })
    }

    fn text_layer(&mut self, Words { data: t, from }: Words, el: usize, name: Option<&str>, parent: NodeId) -> Result<NodeId> {
        let s = self.style(el);
        let name = name.map(str::to_string).or_else(|| crate::cmd::props::text_layer_name(&t.characters)).unwrap_or_else(|| "Text".into());
        let id = self.add(NodeKind::Text(t.into()), &name, parent)?;
        for by in from {
            self.inline_ids(by, el, id);
        }
        let who = self.who(el);
        let n = self.doc.get_mut(id)?;
        n.fills = vec![Paint::solid(s.color())];
        n.child_layout.sizing_h = figcraft_doc::Sizing::Hug;
        n.child_layout.sizing_v = figcraft_doc::Sizing::Hug;
        for shadow in s.get("text-shadow").filter(|v| *v != "none").into_iter().flat_map(|v| parts(v, b',')) {
            match paint::shadow(shadow, s.color()) {
                Some(e) => n.effects.push(e),
                None => self.made.notes.add("a `text-shadow` is not supported as written", &who),
            }
        }
        if let Some((w, h)) = figcraft_text::auto_size(n) {
            (n.width, n.height) = (w, h);
        }
        if matches!(s.get("white-space"), Some("nowrap" | "pre")) {
            self.made.nowrap.insert(id);
        }
        Ok(id)
    }

    /// The ids of the inline elements around box `a` that no text took.
    fn atom_ids(&mut self, a: usize, block: usize, node: NodeId) {
        if let Some(up) = self.dom.els.get(a).and_then(|e| e.parent) {
            self.inline_ids(up, block, node);
        }
    }

    /// A line with boxes in it (icons, badges, buttons): a wrapping row of texts and boxes.
    fn line(&mut self, pieces: Vec<Piece>, el: usize, parent: NodeId, room: Room) -> Result<Vec<Item>> {
        let mut out = Vec::new();
        let mut words = Vec::new();
        let mut rows: Vec<Vec<Piece>> = vec![Vec::new()];
        for p in pieces {
            match (p, rows.last_mut()) {
                (Piece::Break, _) => rows.push(Vec::new()),
                (p, Some(row)) => row.push(p),
                _ => {}
            }
        }
        let align = alignment(self.style(el).get("text-align")).filter(|a| *a != CellAlign::Min);
        for row in rows {
            let atoms = row.iter().filter(|p| matches!(p, Piece::Atom(_))).count();
            let texts = row.iter().any(|p| matches!(p, Piece::Text(t, _) if !t.trim().is_empty()));
            if atoms == 0 {
                if let Some(t) = self.text_of(&row, el) {
                    let node = self.text_layer(t, el, None, parent)?;
                    self.made.fill[0].insert(node);
                    out.push(Item::plain(node));
                }
                continue;
            }
            let inner = Room { flow: Flow::Loose, ..room };
            if atoms == 1 && !texts {
                for p in &row {
                    if let Piece::Atom(a) = p
                        && let Some(mut item) = self.element(*a, parent, inner)?
                    {
                        self.atom_ids(*a, el, item.node);
                        item.align = align;
                        out.push(item);
                    }
                }
                continue;
            }
            let frame = self.frame("line", parent, LayoutMode::Horizontal)?;
            self.made.fill[0].insert(frame);
            let spaced = row.iter().any(|p| matches!(p, Piece::Text(t, _) if t.starts_with(char::is_whitespace) || t.ends_with(char::is_whitespace)));
            let gap = if spaced { self.style(el).font_size * 0.25 } else { 0.0 };
            let mut items = Vec::new();
            for p in row.into_iter().map(Some).chain([None]) {
                match p {
                    Some(p @ Piece::Text(..)) => words.push(p),
                    p => {
                        if let Some(t) = self.text_of(&std::mem::take(&mut words), el) {
                            items.push(Item::plain(self.text_layer(t, el, None, frame)?));
                        }
                        if let Some(Piece::Atom(a)) = p {
                            let item = self.element(a, frame, inner)?;
                            if let Some(item) = &item {
                                self.atom_ids(a, el, item.node);
                            }
                            items.extend(item);
                        }
                    }
                }
            }
            self.arrange(frame, items, Flow::Row, gap, [true; 2], el)?;
            if let Some(l) = &mut self.doc.get_mut(frame)?.layout {
                (l.wrap, l.cross_gap) = (true, gap);
                l.cross_align = if texts { CrossAlign::Baseline } else { CrossAlign::Max };
                l.main_align = align.map_or(MainAlign::Min, main);
            }
            out.push(Item::plain(frame));
        }
        Ok(out)
    }

    /// The margins of a block with those of its first and last child that show through it.
    fn block_margin(&self, el: usize) -> [f64; 4] {
        let s = self.style(el);
        [self.end_margin(el, true), s.px("margin-right"), self.end_margin(el, false), s.px("margin-left")]
    }

    /// The top (`first`) or bottom margin of a block. One end only at each level: following both
    /// would double the work with every level of nesting.
    fn end_margin(&self, el: usize, first: bool) -> f64 {
        let mut at = el;
        let mut m = 0.0;
        loop {
            m = collapsed(m, self.style(at).px(if first { "margin-top" } else { "margin-bottom" }));
            let open = self.open_ends(at)[usize::from(!first)];
            match self.end_child(at, first).filter(|_| open) {
                Some(child) => at = child,
                None => return m,
            }
        }
    }

    /// The first or last child in the flow, when it is a block.
    fn end_child(&self, el: usize, first: bool) -> Option<usize> {
        let shown = |c: &&Child| match c {
            Child::Text(t) => !t.trim().is_empty(),
            Child::El(c) => {
                let s = self.style(*c);
                s.display() != "none" && !is_absolute(&s)
            }
        };
        let kids = &self.dom.els.get(el)?.children;
        let end = if first { kids.iter().find(shown) } else { kids.iter().rev().find(shown) };
        match end? {
            Child::El(c) if self.is_block(*c) => Some(*c),
            _ => None,
        }
    }

    /// Whether the margins of `el`'s first and last child show through its top and bottom.
    fn open_ends(&self, el: usize) -> [bool; 2] {
        let s = self.style(el);
        let b = s.borders();
        let block = matches!(s.display(), "block" | "list-item" | "inline") && s.get("overflow").is_none_or(|o| o == "visible");
        let tall = ["height", "min-height"].iter().any(|k| s.get(k).is_some_and(|v| !matches!(v, "auto" | "0" | "0px")));
        [block && !s.is_padded("top") && b[0] == 0.0, block && !s.is_padded("bottom") && b[2] == 0.0 && !tall]
    }

    // ---------------------------------------------------------------- one element

    fn element(&mut self, el: usize, parent: NodeId, room: Room) -> Result<Option<Item>> {
        // An absolute part's container is another one (`absolute`).
        if let Some(w) = room.size[0].filter(|_| !self.styles.get(el).is_some_and(is_absolute)) {
            self.within.insert(el, w);
        }
        let s = self.style(el);
        if s.display() == "none" {
            return Ok(None);
        }
        self.unsupported(el, &s);
        let around = self.around(&s);
        let size = self.outer_size(el, &s, room, around);
        let node = match self.tag(el) {
            "img" => self.image(el, &s, parent, room, size)?,
            "svg" => self.svg(el, &s, parent, room, size)?,
            // A text layer is as tall as its lines, so one that grows down gets a frame.
            _ => match self.plain_text(el, &s, size).filter(|_| room.flow != Flow::Column || s.num("flex-grow").is_none_or(|g| g <= 0.0)) {
                Some(t) => {
                    let name = self.dom.els.get(el).is_some_and(|e| !e.id.is_empty()).then(|| self.name(el));
                    self.text_layer(t, el, name.as_deref(), parent)?
                }
                None => self.container(el, &s, parent, room, size)?,
            },
        };
        self.known(el, node);
        self.percent_padding(el, &s, node, room, size);
        self.limits(el, &s, node, room, around)?;
        self.look(el, &s, node)?;
        self.sizing(el, &s, node, room, size)?;
        let mut margin = if room.flow == Flow::Stack && !is_absolute(&s) && self.is_block(el) {
            self.block_margin(el)
        } else {
            SIDES.map(|side| s.px(&format!("margin-{side}")))
        };
        for (m, side) in margin.iter_mut().zip(SIDES) {
            if let Some(l @ Len::Pct(_)) = s.len(&format!("margin-{side}")) {
                *m = l.of(room.size[0]).unwrap_or(0.0);
            }
        }
        let auto = SIDES.map(|side| s.is(&format!("margin-{side}"), "auto"));
        Ok(Some(Item { node, margin, auto, align: None, order: s.num("order").unwrap_or(0.0) as i64 }))
    }

    /// Keep the percentages of `el`'s padding for when the widths are final ([`super::settle`]).
    fn percent_padding(&mut self, el: usize, s: &Style, node: NodeId, room: Room, size: [Option<f64>; 2]) {
        let Some(own) = self.styles.get(el) else { return };
        let percent = SIDES.map(|side| match own.len(&format!("padding-{side}")) {
            Some(Len::Pct(p)) => p.max(0.0),
            _ => 0.0,
        });
        if percent == [0.0; 4] {
            return;
        }
        let used = self.within.get(&el).copied();
        if self.doc.node(node).is_none_or(|n| n.layout.is_none()) {
            if used.is_none() {
                self.note(PADDING_IGNORED, el);
            }
            return;
        }
        let (holder, whole) = match room.flow {
            _ if is_absolute(s) => (room.block, Whole::PaddingBox),
            Flow::Grid => (room.holder, Whole::Cell),
            _ => (room.holder, Whole::Content),
        };
        let content_box = !s.is("box-sizing", "border-box");
        let sized = size.map(|v| v.is_some());
        let who = self.who(el);
        self.made.padding.insert(node, Padding { holder, whole, percent, used, sized, content_box, grown: [0.0; 2], who });
    }

    fn unsupported(&mut self, el: usize, s: &Style) {
        match s.display() {
            "table" | "inline-table" | "table-row" | "table-cell" | "contents" | "flow-root" => {
                let what = format!("`display: {}` is laid out as a block", s.display());
                self.note(&what, el);
            }
            _ => {}
        }
        if self.tag(el) == "table" {
            self.note("<table> columns are laid out equally wide", el);
        }
        match s.get("position") {
            Some("fixed") => self.note("`position: fixed` is laid out as absolute", el),
            Some("sticky") => self.note("`position: sticky` is laid out in the flow", el),
            Some("relative") if SIDES.iter().any(|side| s.px(side) != 0.0) => {
                self.note("offsets of `position: relative` are ignored", el);
            }
            _ => {}
        }
        if !is_absolute(s) && s.get("transform").is_some_and(|t| t != "none") {
            self.note("`transform` of an element in the flow is ignored", el);
        }
    }

    /// Padding and border, across and down.
    fn around(&self, s: &Style) -> [f64; 2] {
        let (p, b) = (s.padding(), s.borders());
        [p[1] + p[3] + b[1] + b[3], p[0] + p[2] + b[0] + b[2]]
    }

    /// The border-box size the style names, where it can be told already.
    fn outer_size(&mut self, el: usize, s: &Style, room: Room, around: [f64; 2]) -> [Option<f64>; 2] {
        let mut out = [None; 2];
        let basis = s.get("flex-basis").filter(|v| *v != "auto" && !matches!(length(v), Some(Len::Px(0.0)))).and_then(length);
        for (axis, name) in ["width", "height"].into_iter().enumerate() {
            let flows = matches!((room.flow, axis), (Flow::Row, 0) | (Flow::Column, 1));
            let given = basis.filter(|_| flows).or_else(|| s.len(name));
            let Some(l) = given else {
                if let Some(v) = s.get(name).filter(|v| !matches!(*v, "auto" | "fit-content" | "max-content")) {
                    self.note(&format!("`{name}: {v}` is not supported"), el);
                }
                continue;
            };
            let extra = if s.is("box-sizing", "border-box") { 0.0 } else { around[axis] };
            out[axis] = l.of(room.size[axis]).map(|v| (v + extra).max(around[axis]));
            // A width that is all of an unknown room still fills it (`sizing`).
            if out[axis].is_none() && l != Len::Pct(100.0) && room.flow != Flow::Loose {
                self.note(&format!("a percentage `{name}` is ignored where the parent has no set {name}"), el);
            }
        }
        if let Some(v) = s.get("aspect-ratio").filter(|v| *v != "auto") {
            let ratio = v.split_once('/').map_or_else(|| number(v), |(w, h)| Some(number(w.trim())? / number(h.trim())?)).filter(|r| *r > 0.0);
            let stretched = room.size[0].filter(|_| matches!(room.flow, Flow::Stack | Flow::Grid) && self.tag(el) != "img");
            match (ratio, out[0].or(stretched), out[1]) {
                (Some(r), Some(w), None) => out[1] = Some(w / r),
                (Some(r), None, Some(h)) => out[0] = Some(h * r),
                (Some(_), Some(_), Some(_)) => {}
                _ => self.note("`aspect-ratio` is ignored where neither side is set", el),
            }
        }
        out
    }

    /// The text of an element that is nothing but text: it needs no frame around it.
    fn plain_text(&mut self, el: usize, s: &Style, size: [Option<f64>; 2]) -> Option<Words> {
        let boxed = s.has_box() || size[1].is_some() || ["min-height", "max-height"].iter().any(|k| s.len(k).is_some_and(|l| l != Len::Px(0.0)));
        let flex = matches!(s.display(), "flex" | "inline-flex" | "grid" | "inline-grid");
        let clips = s.get("overflow").is_some_and(|o| o != "visible");
        if boxed || clips || flex {
            return None;
        }
        let mut loose = Vec::new();
        let groups = self.groups(el, &mut loose);
        let [Group::Line(pieces)] = groups.as_slice() else { return None };
        if !loose.is_empty() || pieces.iter().any(|p| matches!(p, Piece::Atom(_))) {
            return None;
        }
        self.text_of(pieces, el)
    }

    /// Minimum and maximum sizes.
    fn limits(&mut self, el: usize, s: &Style, node: NodeId, room: Room, around: [f64; 2]) -> Result<()> {
        let mut found = [None; 4];
        for (slot, (name, axis)) in found.iter_mut().zip([("min-width", 0), ("max-width", 0), ("min-height", 1), ("max-height", 1)]) {
            let extra = if s.is("box-sizing", "border-box") { 0.0 } else { around[axis] };
            match s.len(name) {
                Some(Len::Px(0.0)) if name.starts_with("min") => {}
                Some(l) => match l.of(room.size[axis]) {
                    Some(v) => *slot = Some((v + extra).max(0.0)),
                    None if l == Len::Pct(100.0) => {}
                    None => self.note(&format!("a percentage `{name}` is ignored where the parent has no set size"), el),
                },
                None => {}
            }
        }
        let is_picture = matches!(self.tag(el), "img" | "svg");
        let cl = &mut self.doc.get_mut(node)?.child_layout;
        if !is_picture {
            [cl.min_w, cl.max_w, cl.min_h, cl.max_h] = found;
        }
        Ok(())
    }

    /// Fill, border, corners, shadows, opacity and clipping.
    fn look(&mut self, el: usize, s: &Style, node: NodeId) -> Result<()> {
        let who = self.who(el);
        let is_text = matches!(self.doc.get(node)?.kind, NodeKind::Text(_));
        let is_picture = matches!(self.tag(el), "img" | "svg");
        let borders = s.borders();
        let n = self.doc.get_mut(node)?;
        n.opacity = s.opacity() as _;
        if s.get("visibility").is_some_and(|v| v != "visible") {
            n.opacity = 0.0;
        }
        if is_text {
            return Ok(());
        }
        if let Some(c) = s.get("background-color").and_then(css_color).filter(|c| c.a > 0.0) {
            n.fills.insert(0, Paint::solid(c));
        }
        let widest = borders.iter().copied().fold(0.0, f64::max);
        if widest > 0.0 {
            let drawn: Vec<usize> = (0..4).filter(|i| borders.get(*i).is_some_and(|b| *b > 0.0)).collect();
            let of = |what: &str| drawn.iter().filter_map(|i| s.get(&format!("border-{}-{what}", SIDES.get(*i)?))).collect::<Vec<_>>();
            let (colors, styles) = (of("color"), of("style"));
            if colors.windows(2).any(|w| w[0] != w[1]) || styles.windows(2).any(|w| w[0] != w[1]) {
                self.made.notes.add("a border with a different colour or style per side takes the first side's", &who);
            }
            n.strokes = vec![Paint::solid(colors.first().and_then(|c| css_color(c)).unwrap_or(s.color()))];
            n.stroke.align = StrokeAlign::Inside;
            n.stroke.weight = widest;
            n.stroke.sides = borders.iter().any(|b| (b - widest).abs() > 1e-9).then_some(borders);
            n.stroke.dashes = match styles.first() {
                Some(&"dashed") => vec![widest * 3.0, widest * 2.0],
                Some(&"dotted") => vec![widest, widest],
                Some(&"solid") | None => Vec::new(),
                Some(other) => {
                    self.made.notes.add(&format!("`border-style: {other}` is drawn solid"), &who);
                    Vec::new()
                }
            };
        }
        for shadow in s.get("box-shadow").filter(|v| *v != "none").into_iter().flat_map(|v| parts(v, b',')) {
            match paint::shadow(shadow, s.color()) {
                Some(e) => n.effects.push(e),
                None => self.made.notes.add("a `box-shadow` is not supported as written", &who),
            }
        }
        match s.get("overflow") {
            None | Some("visible") => {}
            Some(v) => {
                n.clip = true;
                if matches!(v, "auto" | "scroll") {
                    self.made.notes.add(&format!("`overflow: {v}` clips and does not scroll"), &who);
                }
            }
        }
        self.made.radii.push((node, s.radii()));
        if let Some(images) = s.get("background-image").filter(|v| *v != "none" && !is_picture) {
            self.made.backgrounds.push((node, images.to_string(), s.get("background-size").map(str::to_string), who));
        }
        Ok(())
    }

    /// Set sizes, and note which sides follow the parent.
    fn sizing(&mut self, el: usize, s: &Style, node: NodeId, room: Room, size: [Option<f64>; 2]) -> Result<()> {
        use figcraft_doc::Sizing;
        let is_text = matches!(self.doc.get(node)?.kind, NodeKind::Text(_));
        let is_picture = matches!(self.tag(el), "img" | "svg");
        let parent = self.doc.get(node)?.parent;
        let up = self.dom.els.get(el).and_then(|e| e.parent).map(|p| self.style(p)).unwrap_or_default();
        let own = |name: &str, all: &str| s.get(name).filter(|v| *v != "auto").or(up.get(all)).map(str::to_string);
        if !is_picture {
            let n = self.doc.get_mut(node)?;
            if let Some(w) = size[0] {
                n.width = w;
                n.child_layout.sizing_h = Sizing::Fixed;
                if let NodeKind::Text(t) = &mut n.kind {
                    t.auto_resize = figcraft_doc::TextAutoResize::Height;
                    n.height = figcraft_text::auto_size(n).map_or(n.height, |(_, h)| h);
                }
            }
            if let Some(h) = size[1] {
                n.height = h;
                n.child_layout.sizing_v = Sizing::Fixed;
            }
        }
        let grow = s.num("flex-grow").unwrap_or(0.0);
        let free = |axis: usize, name: &str| size[axis].is_none() && !is_picture && s.get(name).is_none_or(|v| v == "auto" || v == "100%");
        let mut fills = [false; 2];
        match room.flow {
            Flow::Stack => fills[0] = free(0, "width"),
            Flow::Row => {
                fills = [grow > 0.0 || s.is("width", "100%"), free(1, "height") && alignment(own("align-self", "align-items").as_deref()).is_none()];
                if let Some(v) = s.num("flex-shrink") {
                    self.made.shrink.insert(node, v);
                }
            }
            Flow::Column => fills = [free(0, "width") && alignment(own("align-self", "align-items").as_deref()).is_none(), grow > 0.0],
            Flow::Grid => {
                let (h, v) = (alignment(own("justify-self", "justify-items").as_deref()), alignment(own("align-self", "align-items").as_deref()));
                fills = [free(0, "width") && h.is_none(), free(1, "height") && v.is_none()];
                let cl = &mut self.doc.get_mut(node)?.child_layout;
                (cl.grid_align_h, cl.grid_align_v) = (h, v);
            }
            Flow::Loose => fills[0] = size[0].is_none() && !is_picture && s.is("width", "100%"),
        }
        if is_text {
            fills[1] = false;
        }
        for (axis, on) in fills.into_iter().enumerate() {
            if on && parent.is_some() {
                self.made.fill[axis].insert(node);
            }
        }
        Ok(())
    }

    // ---------------------------------------------------------------- pictures

    /// The size of an image or drawing: as named, else its own, in its own proportions.
    fn picture_size(&mut self, el: usize, s: &Style, room: Room, size: [Option<f64>; 2], own: (f64, f64)) -> (f64, f64) {
        let attr = |name: &str| self.dom.els.get(el).and_then(|e| e.attr(name)).and_then(|v| length(v).or_else(|| number(v).map(Len::Px)));
        let given = |axis: usize, name: &str| {
            size[axis].or_else(|| attr(name).filter(|_| s.get(name).is_none()).and_then(|l| l.of(room.size[axis]))).filter(|v| *v > 0.0)
        };
        let ratio = own.1 / own.0.max(1e-6);
        let whole = s.is("width", "100%").then_some(room.avail).flatten();
        let (mut w, h) = match (given(0, "width").or(whole), given(1, "height")) {
            (Some(w), Some(h)) => (w, h),
            (Some(w), None) => (w, w * ratio),
            (None, Some(h)) => (h / ratio.max(1e-6), h),
            (None, None) => own,
        };
        let limit = |name: &str, whole: Option<f64>| s.len(name).and_then(|l| l.of(whole));
        let (w0, h0) = (w, h);
        let free_height = given(1, "height").is_none();
        w = w.min(limit("max-width", room.avail).unwrap_or(f64::MAX)).max(limit("min-width", room.avail).unwrap_or(0.0));
        let mut h = if free_height && w0 > 0.0 { h0 * w / w0 } else { h0 };
        if let Some(max) = limit("max-height", room.size[1]).filter(|m| *m < h) {
            if free_height && given(0, "width").is_none() {
                w *= max / h;
            }
            h = max;
        }
        (w.clamp(0.0, super::MAX_SIDE), h.clamp(0.0, super::MAX_SIDE))
    }

    fn image(&mut self, el: usize, s: &Style, parent: NodeId, room: Room, size: [Option<f64>; 2]) -> Result<NodeId> {
        let e = self.dom.els.get(el);
        let src = e.and_then(|e| e.attr("src")).unwrap_or("").trim().to_string();
        let alt = e.and_then(|e| e.attr("alt")).unwrap_or("").to_string();
        let found = self.made.pictures.get(&src, self.doc, &mut self.made.notes);
        if let Some(Picture::Svg(svg)) = &found {
            return self.drawing(svg, el, s, parent, room, size);
        }
        let (own, mut fill) = match found {
            Some(Picture::Raster { image, width, height }) => {
                let p = match s.get("object-fit") {
                    Some("cover") => Paint::image(image, ImageScaleMode::Fill),
                    Some("contain") => Paint::image(image, ImageScaleMode::Fit),
                    None | Some("fill") => stretched(image),
                    Some(other) => {
                        self.note(&format!("`object-fit: {other}` is laid out as contain"), el);
                        Paint::image(image, ImageScaleMode::Fit)
                    }
                };
                ((width, height), Some(p))
            }
            _ => ((100.0, 100.0), missing(self.doc)),
        };
        let (w, h) = self.picture_size(el, s, room, size, own);
        // In its own proportions a stretched image is simply the whole image.
        if let Some(PaintKind::Image(i)) = fill.as_mut().map(|p| &mut p.kind) {
            i.alt = alt;
            if i.crop.is_some() && (w * own.1 - h * own.0).abs() < 1e-3 * (w * own.1).abs() {
                (i.crop, i.scale_mode) = (None, ImageScaleMode::Fill);
            }
        }
        let id = self.add(NodeKind::Rectangle, &self.name(el), parent)?;
        let n = self.doc.get_mut(id)?;
        (n.width, n.height) = (w, h);
        n.fills = fill.into_iter().collect();
        Ok(id)
    }

    fn svg(&mut self, el: usize, s: &Style, parent: NodeId, room: Room, size: [Option<f64>; 2]) -> Result<NodeId> {
        let markup = self.dom.els.get(el).and_then(|e| e.svg.clone()).unwrap_or_default();
        // `currentColor` in a drawing is the colour of the text around it.
        let markup = markup.replacen("<svg", &format!("<svg color=\"{}\"", s.color().to_css_hex()), 1);
        self.drawing(&markup, el, s, parent, room, size)
    }

    fn drawing(&mut self, svg: &str, el: usize, s: &Style, parent: NodeId, room: Room, size: [Option<f64>; 2]) -> Result<NodeId> {
        let name = self.name(el);
        let imported = match figcraft_svg::import_svg_with_notes(self.doc, svg.as_bytes(), parent, 0.0, 0.0, &name) {
            Ok(i) => i,
            Err(e) => {
                self.note(&format!("an SVG can't be read: {e}"), el);
                let id = self.add(NodeKind::Rectangle, &name, parent)?;
                let (w, h) = self.picture_size(el, s, room, size, (100.0, 100.0));
                let fill = missing(self.doc);
                let n = self.doc.get_mut(id)?;
                (n.width, n.height) = (w, h);
                n.fills = fill.into_iter().collect();
                return Ok(id);
            }
        };
        for note in imported.notes {
            self.note(&format!("SVG: {note}"), el);
        }
        let own = self.doc.get(imported.frame).map(|n| (n.width, n.height))?;
        let (w, h) = self.picture_size(el, s, room, size, own);
        let k = (w / own.0.max(1e-6)).min(h / own.1.max(1e-6));
        crate::cmd::arrange::scale_node(self.doc, imported.frame, k)?;
        Ok(imported.frame)
    }

    // ---------------------------------------------------------------- containers

    fn container(&mut self, el: usize, s: &Style, parent: NodeId, room: Room, size: [Option<f64>; 2]) -> Result<NodeId> {
        let flow = match s.display() {
            "flex" | "inline-flex" if s.get("flex-direction").is_some_and(|d| d.starts_with("column")) => Flow::Column,
            "flex" | "inline-flex" => Flow::Row,
            "grid" | "inline-grid" => Flow::Grid,
            _ => Flow::Stack,
        };
        let mode = match flow {
            Flow::Row => LayoutMode::Horizontal,
            Flow::Grid => LayoutMode::Grid,
            _ => LayoutMode::Vertical,
        };
        let node = self.frame(&self.name(el), parent, mode)?;
        let around = self.around(s);
        // Percentages count nothing in the style as computed.
        let fixed = self.styles.get(el).map_or(0.0, |own| self.around(own)[0]);
        self.made.insides.insert(node, fixed);
        // The width a block takes is known before it is measured, so percentages inside work.
        let margins = s.px("margin-left") + s.px("margin-right");
        let stretched = matches!(room.flow, Flow::Stack | Flow::Column | Flow::Grid) || s.is("width", "100%");
        let limit = s.len("max-width").and_then(|l| l.of(room.size[0])).unwrap_or(f64::MAX);
        let outer = size[0].or_else(|| room.size[0].filter(|_| stretched).map(|w| (w - margins).min(limit)));
        let inner = [outer.map(|w| (w - around[0]).max(0.0)), size[1].map(|h| (h - around[1]).max(0.0))];
        let positioned = room.block == self.outside || s.get("position").is_some_and(|p| p != "static");
        let b = s.borders();
        let mut inside = Room {
            flow,
            size: inner,
            avail: inner[0].or(room.avail.map(|w| (w.min(limit) - around[0]).max(0.0))),
            holder: node,
            block: room.block,
            block_size: room.block_size,
        };
        if positioned {
            inside.block = node;
            inside.block_size = [outer.map(|w| w - b[1] - b[3]), size[1].map(|h| h - b[0] - b[2])];
        }
        self.fill_container(el, s, node, inside, room.flow == Flow::Stack && !is_absolute(s))?;
        Ok(node)
    }

    /// Build `el`'s children into frame `node` and set its layout.
    fn fill_container(&mut self, el: usize, s: &Style, node: NodeId, room: Room, in_stack: bool) -> Result<()> {
        let flow = room.flow;
        let mut loose = Vec::new();
        let groups = self.groups(el, &mut loose);
        // In a grid it is the cell's, known from `item_widths` or not at all.
        if let Some(w) = room.size[0].filter(|_| flow != Flow::Grid) {
            let boxes = groups.iter().filter_map(|g| if let Group::Box(c) = g { Some((*c, w)) } else { None });
            self.within.extend(boxes);
        }
        let gaps = ["column-gap", "row-gap"].map(|g| s.len(g).and_then(|l| l.of(room.size[0])).unwrap_or(0.0).max(0.0));
        let widths = self.item_widths(s, &groups, room, gaps[0]);
        let mut items = Vec::new();
        for (group, width) in groups.into_iter().zip(widths) {
            let mut inside = room;
            if matches!(flow, Flow::Row | Flow::Grid) {
                inside.size[0] = if flow == Flow::Grid { width } else { room.size[0] };
                inside.avail = width.or(room.avail);
            }
            match group {
                Group::Box(c) => {
                    let Some(mut item) = self.element(c, node, inside)? else { continue };
                    if flow == Flow::Row {
                        self.share(c, &item);
                    }
                    if matches!(flow, Flow::Row | Flow::Column) {
                        item.align = alignment(self.style(c).get("align-self"));
                    }
                    items.push(item);
                }
                Group::Line(pieces) if flow == Flow::Stack => items.extend(self.line(pieces, el, node, room)?),
                Group::Line(pieces) => {
                    if let Some(t) = self.text_of(&pieces, el) {
                        let text = self.text_layer(t, el, None, node)?;
                        if flow != Flow::Row && alignment(s.get(if flow == Flow::Grid { "justify-items" } else { "align-items" })).is_none() {
                            self.made.fill[0].insert(text);
                        }
                        items.push(Item::plain(text));
                    }
                }
            }
        }
        self.list(el, &items)?;
        items.sort_by_key(|i| i.order);
        if s.get("flex-direction").is_some_and(|d| d.ends_with("-reverse")) {
            items.reverse();
        }
        for (at, item) in items.iter().enumerate() {
            self.doc.reparent(item.node, node, Some(at))?;
        }
        let ends = if in_stack && flow == Flow::Stack { self.open_ends(el).map(|open| !open) } else { [true; 2] };
        let shut = [ends[0] || self.end_child(el, true).is_none(), ends[1] || self.end_child(el, false).is_none()];
        let gap = if flow == Flow::Row || flow == Flow::Grid { gaps[0] } else { gaps[1] };
        self.align_container(el, s, node, room, gaps)?;
        self.arrange(node, items, flow, if flow == Flow::Stack { 0.0 } else { gap }, shut, el)?;
        for c in loose {
            self.absolute(c, room)?;
        }
        Ok(())
    }

    /// The room each item of a row or grid gets, where the style alone tells it.
    fn item_widths(&mut self, s: &Style, groups: &[Group], room: Room, gap: f64) -> Vec<Option<f64>> {
        let none = vec![None; groups.len()];
        let Some(whole) = room.size[0] else { return none };
        if room.flow == Flow::Grid {
            let tracks = tracks(s.get("grid-template-columns"), Some(whole), gap).unwrap_or_else(|_| vec![GridTrack::fill(1.0)]);
            let fr: f64 = tracks.iter().filter(|t| t.sizing == figcraft_doc::Sizing::Fill).map(|t| t.value).sum();
            let fixed: f64 = tracks.iter().filter(|t| t.sizing == figcraft_doc::Sizing::Fixed).map(|t| t.value).sum();
            if tracks.is_empty() || tracks.iter().any(|t| t.sizing == figcraft_doc::Sizing::Hug) {
                return none;
            }
            let free = (whole - fixed - gap * (tracks.len() - 1) as f64).max(0.0);
            let px: Vec<f64> =
                tracks.iter().map(|t| if t.sizing == figcraft_doc::Sizing::Fill { free * t.value / fr.max(1e-9) } else { t.value }).collect();
            let mut at = 0;
            return groups
                .iter()
                .map(|g| {
                    let (start, span) = if let Group::Box(c) = g { cell(self.style(*c).get("grid-column"), px.len()) } else { (None, 1) };
                    let from = start.unwrap_or(if at + span > px.len() { 0 } else { at });
                    at = (from + span) % px.len().max(1);
                    let taken: f64 = px.iter().skip(from).take(span).sum();
                    Some(taken + gap * span.saturating_sub(1) as f64)
                })
                .collect();
        }
        if room.flow != Flow::Row || s.get("flex-wrap").is_some_and(|w| w.starts_with("wrap")) {
            return none;
        }
        // Items with a set width keep it, those that grow share what is left.
        let mut fixed = gap * groups.len().saturating_sub(1) as f64;
        let mut grows = Vec::new();
        for g in groups {
            let Group::Box(c) = g else { return none };
            let own = self.style(*c);
            let margins = own.px("margin-left") + own.px("margin-right");
            fixed += margins;
            let base = match own.len("width").and_then(|l| l.of(Some(whole))) {
                _ if grows_from_nothing(&own) => self.around(&own)[0],
                Some(w) => w + if own.is("box-sizing", "border-box") { 0.0 } else { self.around(&own)[0] },
                None => return none,
            };
            fixed += base;
            grows.push(own.num("flex-grow").filter(|g| *g > 0.0).map(|g| (g, base)));
        }
        let total: f64 = grows.iter().flatten().map(|g| g.0).sum();
        grows.into_iter().map(|g| g.map(|(g, pads)| pads + (whole - fixed).max(0.0) * g / total.max(1e-9))).collect()
    }

    /// Items of a row that grow in unequal parts or from different widths; equal ones simply fill.
    fn share(&mut self, el: usize, item: &Item) {
        let up = self.dom.els.get(el).and_then(|e| e.parent);
        let grow = |c: usize| {
            let s = self.style(c);
            let width = if grows_from_nothing(&s) { None } else { s.get("width").filter(|w| *w != "auto").map(str::to_string) };
            Some((s.num("flex-grow").filter(|g| *g > 0.0)?, width, grows_from_nothing(&s)))
        };
        let Some(own) = grow(el) else { return };
        let mut others = up.into_iter().flat_map(|p| self.dom.child_elements(p)).filter_map(grow);
        if others.any(|o| (o.0 - own.0).abs() > 1e-9 || o.1 != own.1) {
            self.made.shares.insert(item.node, (own.0, own.2));
        }
    }

    /// Markers of `ul` and `ol` items, on the first text of each.
    fn list(&mut self, el: usize, items: &[Item]) -> Result<()> {
        let mut count = self.dom.els.get(el).and_then(|e| e.attr("start")).and_then(|v| v.parse::<u32>().ok()).unwrap_or(1).saturating_sub(1);
        for item in items {
            let Some(li) = self.made.paint_order.get(&item.node).map(|(_, _, el)| *el).filter(|c| self.tag(*c) == "li") else { continue };
            let kind = self.style(li).get("list-style-type").unwrap_or("none").to_string();
            let list = match kind.as_str() {
                "none" => continue,
                "decimal" => figcraft_doc::ListStyle::Numbered,
                "disc" => figcraft_doc::ListStyle::Bulleted,
                other => {
                    let numbers = other.contains("alpha") || other.contains("roman") || other.contains("decimal") || other.contains("latin");
                    self.note(&format!("`list-style-type: {other}` takes the standard marker"), li);
                    if numbers { figcraft_doc::ListStyle::Numbered } else { figcraft_doc::ListStyle::Bulleted }
                }
            };
            let first = self.doc.subtree(item.node).into_iter().find(|n| self.doc.node(*n).is_some_and(|n| n.kind.text().is_some()));
            if let Some(t) = first.and_then(|n| self.doc.node_mut(n)).and_then(|n| n.kind.text_mut()) {
                list_item(t, list, count);
            }
            count = count.saturating_add(1);
        }
        Ok(())
    }

    fn align_container(&mut self, el: usize, s: &Style, node: NodeId, room: Room, gaps: [f64; 2]) -> Result<()> {
        let flow = room.flow;
        let mut layout = self.doc.get(node)?.layout.clone().unwrap_or_default();
        layout.padding = s.padding();
        let reversed = s.get("flex-direction").is_some_and(|d| d.ends_with("-reverse"));
        if matches!(flow, Flow::Row | Flow::Column) {
            layout.main_align = match s.get("justify-content") {
                None | Some("normal" | "flex-start" | "start" | "left" | "stretch") if reversed => MainAlign::Max,
                None | Some("normal" | "flex-start" | "start" | "left" | "stretch") => MainAlign::Min,
                Some("center") => MainAlign::Center,
                Some("flex-end") if reversed => MainAlign::Min,
                Some("flex-end" | "end" | "right") => MainAlign::Max,
                Some("space-between") => MainAlign::SpaceBetween,
                Some("space-around") => MainAlign::SpaceAround,
                Some("space-evenly") => MainAlign::SpaceEvenly,
                Some(other) => {
                    self.note(&format!("`justify-content: {other}` is not supported"), el);
                    MainAlign::Min
                }
            };
            layout.cross_align = match s.get("align-items") {
                Some("baseline") if flow == Flow::Row => CrossAlign::Baseline,
                v => alignment(v).map_or(CrossAlign::Min, cross),
            };
            layout.wrap = s.get("flex-wrap").is_some_and(|w| w.starts_with("wrap"));
            layout.cross_gap = if flow == Flow::Row { gaps[1] } else { gaps[0] };
        } else if flow == Flow::Grid {
            layout.cross_gap = gaps[1];
            let align = s.get("justify-content").unwrap_or("normal");
            for (columns, name) in [(true, "grid-template-columns"), (false, "grid-template-rows")] {
                let found = track_list(s.get(name), room.size[usize::from(!columns)], gaps[usize::from(!columns)], false);
                let found = found.unwrap_or_else(|why| {
                    self.note(&format!("`{name}`: {why}"), el);
                    if columns { vec![(GridTrack::fill(1.0), None)] } else { Vec::new() }
                });
                let (found, mut follows): (Vec<GridTrack>, Vec<Option<Follows>>) = found.into_iter().unzip();
                if columns && !matches!(align, "normal" | "stretch") {
                    let fills = found.iter().any(|t| t.sizing == figcraft_doc::Sizing::Fill);
                    if found.is_empty() || (!fills && !matches!(align, "start" | "flex-start" | "left")) {
                        self.note(&format!("`justify-content: {align}` of a grid is ignored"), el);
                    }
                    for f in follows.iter_mut().filter(|f| **f == Some(Follows::Auto)) {
                        *f = Some(Follows::AutoAtMost);
                    }
                }
                if columns && follows.iter().any(Option::is_some) {
                    self.made.columns.insert(node, follows);
                }
                if columns {
                    layout.grid_columns = found.len().max(1) as u32;
                    layout.column_tracks = found;
                } else {
                    layout.grid_rows = found.len().max(1) as u32;
                    layout.row_tracks = found;
                }
            }
        }
        self.doc.get_mut(node)?.layout = Some(layout);
        Ok(())
    }

    /// Margins, automatic margins and alignments of `items`: the space every pair shares is the
    /// frame's gap, what only some have goes into a frame around the item.
    fn arrange(&mut self, node: NodeId, items: Vec<Item>, flow: Flow, gap: f64, shut: [bool; 2], el: usize) -> Result<()> {
        let ([start, end], [low, high]) = axes(flow);
        let grid = flow == Flow::Grid;
        let mut negative = items.iter().any(|i| i.margin[low] < 0.0 || i.margin[high] < 0.0);
        let mut between = Vec::new();
        for pair in items.windows(2) {
            let [a, b] = pair else { continue };
            let space = if flow == Flow::Stack { collapsed(a.margin[end], b.margin[start]) } else { a.margin[end] + b.margin[start] + gap };
            negative |= space < 0.0;
            between.push(space.max(0.0));
        }
        let shared = if grid { gap } else { between.iter().copied().reduce(f64::min).unwrap_or(gap) };
        let sides =
            items.first().map(|i| [i.margin[low], i.margin[high]]).filter(|m| !grid && items.iter().all(|i| [i.margin[low], i.margin[high]] == *m));
        let sides = sides.map(|m| m.map(|v| v.max(0.0)));
        let edges = [items.first().map_or(0.0, |i| i.margin[start]), items.last().map_or(0.0, |i| i.margin[end])];
        let align = |i: &Item| match (i.auto[low], i.auto[high]) {
            _ if grid => None,
            (true, true) => Some(CellAlign::Center),
            (true, false) => Some(CellAlign::Max),
            _ => i.align,
        };
        // One alignment for all that don't fill the frame anyway is the frame's own.
        let across = usize::from(flow == Flow::Row);
        let aligned: Vec<CellAlign> = items.iter().filter_map(align).collect();
        let fills = |b: &Self, i: &Item| {
            let free = b.doc.node(i.node).is_some_and(|n| if across == 0 { n.child_layout.max_w.is_none() } else { n.child_layout.max_h.is_none() });
            b.made.fill[across].contains(&i.node) && free
        };
        let whole = aligned.first().copied().filter(|a| items.iter().all(|i| align(i) == Some(*a) || (align(i).is_none() && fills(self, i))));
        {
            let l = self.doc.get_mut(node)?.layout.get_or_insert_with(AutoLayout::default);
            l.gap = shared;
            if !grid {
                l.padding[start] += if shut[0] { edges[0].max(0.0) } else { 0.0 };
                l.padding[end] += if shut[1] { edges[1].max(0.0) } else { 0.0 };
            }
            for (side, extra) in [low, high].into_iter().zip(sides.unwrap_or([0.0; 2])) {
                l.padding[side] += extra;
            }
            if let Some(a) = whole {
                l.cross_align = cross(a);
            }
        }
        let mut at = 0;
        for (i, item) in items.iter().enumerate() {
            let mut pad = [0.0; 4];
            if grid {
                pad = item.margin.map(|m| m.max(0.0));
            } else {
                pad[start] = i.checked_sub(1).and_then(|i| between.get(i)).map_or(0.0, |b| b - shared);
                if sides.is_none() {
                    (pad[low], pad[high]) = (item.margin[low].max(0.0), item.margin[high].max(0.0));
                }
            }
            let own = align(item).filter(|_| whole.is_none());
            let spaces = [item.auto[start], item.auto[end]].map(|auto| auto && matches!(flow, Flow::Row | Flow::Column));
            if spaces[0] {
                self.spacer(node, at, flow)?;
                at += 1;
            }
            if own.is_some() || pad.iter().any(|p| *p > 0.0) {
                self.wrap(item.node, node, at, pad, own, flow)?;
            }
            at += 1;
            if spaces[1] {
                self.spacer(node, at, flow)?;
                at += 1;
            }
        }
        if negative || edges.iter().any(|e| *e < 0.0) {
            self.note("negative margins are read as 0", el);
        }
        if grid {
            self.cells(node, &items)?;
        }
        Ok(())
    }

    /// Empty space that takes what is left: `margin-left: auto`.
    fn spacer(&mut self, node: NodeId, at: usize, flow: Flow) -> Result<()> {
        let space = self.frame("Space", node, LayoutMode::Horizontal)?;
        self.doc.reparent(space, node, Some(at))?;
        self.made.fill[usize::from(flow != Flow::Row)].insert(space);
        if let Some(l) = &mut self.doc.get_mut(node)?.layout {
            l.main_align = MainAlign::Min;
        }
        Ok(())
    }

    /// A frame around `item` that carries its margins and its own alignment.
    fn wrap(&mut self, item: NodeId, node: NodeId, at: usize, pad: [f64; 4], align: Option<CellAlign>, flow: Flow) -> Result<()> {
        let name = format!("{} margin", self.doc.get(item)?.name.chars().take(60).collect::<String>());
        let around = self.frame(&name, node, LayoutMode::Vertical)?;
        self.doc.reparent(around, node, Some(at))?;
        self.doc.reparent(item, around, None)?;
        let own = self.doc.get(item)?.child_layout.clone();
        let n = self.doc.get_mut(around)?;
        if flow == Flow::Grid {
            // A cell asks what is directly in it for its least width.
            n.child_layout.min_w = own.min_w.map(|w| w + pad[1] + pad[3]);
        }
        (n.child_layout.grid_align_h, n.child_layout.grid_align_v) = (own.grid_align_h, own.grid_align_v);
        if let Some(l) = &mut n.layout {
            l.padding = pad;
            match align {
                Some(a) if flow == Flow::Row => l.main_align = main(a),
                Some(a) => l.cross_align = cross(a),
                None => {}
            }
        }
        for axis in 0..2 {
            let across = (axis == 1) == (flow == Flow::Row);
            if self.made.fill[axis].contains(&item) || (across && align.is_some()) {
                self.made.fill[axis].insert(around);
            }
        }
        if let Some(v) = self.made.shrink.remove(&item) {
            self.made.shrink.insert(around, v);
        }
        if let Some(v) = self.made.shares.remove(&item) {
            self.made.shares.insert(around, v);
        }
        if let Some(v) = self.made.paint_order.get(&item).copied() {
            self.made.paint_order.insert(around, v);
        }
        Ok(())
    }

    /// `grid-column` and `grid-row` of a grid's items, on the layers that sit in its cells.
    fn cells(&mut self, node: NodeId, items: &[Item]) -> Result<()> {
        let layout = self.doc.get(node)?.layout.clone().unwrap_or_default();
        for item in items {
            let Some(el) = self.made.paint_order.get(&item.node).map(|(_, _, el)| *el) else { continue };
            let s = self.style(el);
            let (column, columns) = cell(s.get("grid-column"), layout.grid_columns as usize);
            let (row, rows) = cell(s.get("grid-row"), if layout.row_tracks.is_empty() { 1000 } else { layout.row_tracks.len() });
            let parent = self.doc.get(item.node)?.parent.filter(|p| *p != node).unwrap_or(item.node);
            let cl = &mut self.doc.get_mut(parent)?.child_layout;
            (cl.grid_column, cl.grid_column_span) = (column.map(|c| c as u32), columns as u32);
            (cl.grid_row, cl.grid_row_span) = (row.map(|r| r as u32), rows as u32);
        }
        Ok(())
    }

    // ---------------------------------------------------------------- absolute parts

    fn absolute(&mut self, el: usize, room: Room) -> Result<()> {
        let [w, h] = room.block_size;
        if let Some(w) = w {
            self.within.insert(el, w);
        }
        let s = self.style(el);
        let margin = SIDES.map(|side| s.len(&format!("margin-{side}")).and_then(|l| l.of(w)).unwrap_or(0.0));
        let margins = [margin[3] + margin[1], margin[0] + margin[2]];
        let inset = SIDES.map(|side| s.len(side));
        let mut inside = Room { flow: Flow::Loose, size: [w, h], avail: w, holder: room.block, block: room.block, block_size: room.block_size };
        let known = |a: Option<Len>, b: Option<Len>, whole: Option<f64>| Some(whole? - a?.of(whole)? - b?.of(whole)?);
        // Between two set edges the part is as wide as what they leave.
        let mut between =
            [known(inset[3], inset[1], w).filter(|_| s.len("width").is_none()), known(inset[0], inset[2], h).filter(|_| s.len("height").is_none())];
        for (size, margins) in between.iter_mut().zip(margins) {
            *size = size.map(|v| (v - margins).max(0.0));
        }
        let picture = matches!(self.tag(el), "img" | "svg");
        inside.avail = between[0].or_else(|| Some(w? - inset[3].or(inset[1]).and_then(|l| l.of(w)).unwrap_or(0.0) - margins[0]));
        let Some(item) = self.element_sized(el, inside, if picture { [None; 2] } else { between }, margins[0])? else { return Ok(()) };
        let around = if s.is("box-sizing", "border-box") { [0.0; 2] } else { self.around(&s) };
        let n = self.doc.get_mut(item.node)?;
        n.child_layout.absolute = true;
        if inset.iter().all(Option::is_none) {
            self.note("an absolute part without top, right, bottom or left goes to the top left of its container", el);
        }
        self.made.absolute.push(Absolute {
            node: item.node,
            within: room.block,
            inset,
            size: [s.len("width"), s.len("height")],
            around,
            margin,
            transform: s.get("transform").unwrap_or("none").to_string(),
            who: self.who(el),
        });
        Ok(())
    }

    /// [`Self::element`] with a border-box size from outside its style. `margins`: left and right.
    fn element_sized(&mut self, el: usize, room: Room, size: [Option<f64>; 2], margins: f64) -> Result<Option<Item>> {
        // The room is exactly the box and its margins, so the box fills it with the size wanted.
        let whole = size[0].map(|w| w + margins);
        let inside = Room { flow: if whole.is_some() { Flow::Stack } else { Flow::Loose }, size: [whole.or(room.size[0]), room.size[1]], ..room };
        let Some(item) = self.element(el, room.block, inside)? else { return Ok(None) };
        let n = self.doc.get_mut(item.node)?;
        for (axis, v) in size.into_iter().enumerate() {
            let Some(v) = v else { continue };
            super::settle::fix(n, axis, v.max(0.0));
            self.made.fill[axis].remove(&item.node);
        }
        Ok(Some(item))
    }
}

/// Whether a flex item grows from nothing (`flex: 1`), not from a width of its own.
fn grows_from_nothing(s: &Style) -> bool {
    s.num("flex-grow").is_some_and(|g| g > 0.0) && matches!(s.len("flex-basis"), Some(Len::Px(0.0) | Len::Pct(0.0)))
}

/// Text on its way into a layer, with the elements its pieces come from.
struct Words {
    data: TextData,
    from: Vec<usize>,
}

/// A box, or the inline content between two boxes.
enum Group {
    Box(usize),
    Line(Vec<Piece>),
}

impl Item {
    fn plain(node: NodeId) -> Self {
        Self { node, margin: [0.0; 4], auto: [false; 4], align: None, order: 0 }
    }
}

/// `grid-column` or `grid-row` as (first track from 0, tracks spanned).
fn cell(v: Option<&str>, tracks: usize) -> (Option<usize>, usize) {
    let Some(v) = v else { return (None, 1) };
    let line = |s: &str| match s.trim().parse::<i64>().ok()? {
        n if n > 0 => usize::try_from(n - 1).ok(),
        n if n < 0 => (tracks + 1).checked_sub(usize::try_from(-n).ok()?),
        _ => None,
    };
    let span = |s: &str| s.trim().strip_prefix("span").and_then(|n| n.trim().parse::<usize>().ok());
    let (a, b) = v.split_once('/').unwrap_or((v, ""));
    let (from, n) = match (line(a), span(a), line(b), span(b)) {
        (Some(a), _, Some(b), _) => (Some(a.min(b)), a.abs_diff(b)),
        (Some(a), _, _, n) => (Some(a), n.unwrap_or(1)),
        (_, Some(n), Some(b), _) => (b.checked_sub(n), n),
        (_, n, _, m) => (None, n.or(m).unwrap_or(1)),
    };
    (from, n.clamp(1, tracks.max(1)))
}

/// A `grid-template-*` list. `whole` is the room the tracks share, for percentages and `auto-fit`.
fn tracks(v: Option<&str>, whole: Option<f64>, gap: f64) -> std::result::Result<Vec<GridTrack>, String> {
    Ok(track_list(v, whole, gap, false)?.into_iter().map(|(t, _)| t).collect())
}

/// A track, and how it follows its content where it does.
type Track = (GridTrack, Option<Follows>);

/// [`tracks`], or the ones inside a `repeat()`, which CSS doesn't let nest.
fn track_list(v: Option<&str>, whole: Option<f64>, gap: f64, repeated: bool) -> std::result::Result<Vec<Track>, String> {
    let mut out = Vec::new();
    for t in parts(v.filter(|v| *v != "none").unwrap_or(""), b' ') {
        if let Some(args) = super::function(t, "repeat") {
            if repeated {
                return Err("`repeat()` can't stand inside `repeat()`".into());
            }
            let (count, list) = args.split_once(',').ok_or("`repeat()` needs a count and tracks")?;
            let one = track_list(Some(list.trim()), whole, gap, true)?;
            if one.is_empty() {
                return Err("`repeat()` needs tracks to repeat".into());
            }
            let count = match count.trim() {
                "auto-fit" | "auto-fill" => {
                    let least = super::function(list.trim(), "minmax").and_then(|a| a.split(',').next()).unwrap_or(list).trim();
                    let least =
                        length(least).and_then(|l| l.of(whole)).filter(|l| *l > 0.0).ok_or("an automatic count needs tracks with a px minimum")?;
                    let whole = whole.ok_or("an automatic count needs a container with a set width")?;
                    ((whole + gap) / (least + gap)).floor().max(1.0) as usize
                }
                n => n.parse::<usize>().map_err(|_| "`repeat()` needs a whole number")?,
            };
            if count.saturating_mul(one.len()) > 100 {
                return Err("more than 100 tracks".into());
            }
            out.extend((0..count).flat_map(|_| one.iter().copied()));
        } else {
            let t = super::function(t, "minmax").and_then(|a| a.split_once(',')).map_or(t, |(_, max)| max.trim());
            out.push(match (t.strip_suffix("fr").and_then(number), length(t).and_then(|l| l.of(whole))) {
                (Some(fr), _) => (GridTrack::fill(fr.max(0.0)), None),
                (_, Some(px)) => (GridTrack::fixed(px.max(0.0)), None),
                _ => match t {
                    "auto" => (GridTrack::hug(), Some(Follows::Auto)),
                    "min-content" => (GridTrack::hug(), Some(Follows::Narrowest)),
                    "max-content" => (GridTrack::hug(), Some(Follows::Widest)),
                    _ => return Err(format!("the track `{t}` is not supported")),
                },
            });
        }
        if out.len() > 100 {
            return Err("more than 100 tracks".into());
        }
    }
    Ok(out)
}

/// Build the page into `parent`: one frame, or the one element a fragment is made of.
pub(super) fn page(
    doc: &mut Document,
    parent: NodeId,
    dom: &Dom,
    styles: &[Style],
    pictures: Pictures,
    view: (f64, Option<f64>),
    notes: Notes,
) -> Result<Made> {
    let made = Made {
        root: parent,
        ids: BTreeMap::new(),
        notes,
        pictures,
        fill: [BTreeSet::new(), BTreeSet::new()],
        shrink: BTreeMap::new(),
        shares: BTreeMap::new(),
        nowrap: BTreeSet::new(),
        leveled: BTreeSet::new(),
        absolute: Vec::new(),
        padding: BTreeMap::new(),
        columns: BTreeMap::new(),
        insides: BTreeMap::new(),
        backgrounds: Vec::new(),
        radii: Vec::new(),
        paint_order: BTreeMap::new(),
    };
    let mut b = Builder { doc, dom, styles, outside: parent, within: BTreeMap::from([(BODY, view.0)]), made };
    let mut loose = Vec::new();
    let only = match b.groups(BODY, &mut loose).as_slice() {
        [Group::Box(c)] if !dom.is_page && loose.is_empty() => Some(*c),
        _ => None,
    };
    let (w, h) = view;
    if let Some(el) = only {
        let room = Room { flow: Flow::Stack, size: [Some(w), h], avail: Some(w), holder: parent, block: parent, block_size: [Some(w), h] };
        let Some(item) = b.element(el, parent, room)? else { return Err(crate::bad(super::CMD, "the HTML shows nothing")) };
        b.made.root = item.node;
        let n = b.doc.get_mut(item.node)?;
        if b.made.fill[0].remove(&item.node) {
            let most = n.child_layout.max_w.unwrap_or(f64::MAX);
            super::settle::fix(n, 0, w.min(most));
        }
        return Ok(b.made);
    }
    let s = b.style(BODY);
    let around = b.around(&s);
    let room = Room { flow: Flow::Stack, size: [Some(w), h], avail: Some(w), holder: parent, block: parent, block_size: [Some(w), h] };
    let own = b.outer_size(BODY, &s, room, around);
    let margin = if own[0].is_some() || !dom.is_page { [0.0; 4] } else { b.block_margin(BODY) };
    let root = b.frame(if dom.is_page { "Page" } else { "HTML" }, parent, LayoutMode::Vertical)?;
    b.made.root = root;
    let outer = own[0].unwrap_or(w);
    super::settle::fix(b.doc.get_mut(root)?, 0, outer);
    // `body` is a frame of its own only when it is a flex or grid container with a margin; else
    // its padding, margin and background are the page's.
    let flow = match s.display() {
        "flex" if s.get("flex-direction").is_some_and(|d| d.starts_with("column")) => Flow::Column,
        "flex" => Flow::Row,
        "grid" => Flow::Grid,
        _ => Flow::Stack,
    };
    if let Some(l) = &mut b.doc.get_mut(root)?.layout {
        l.mode = match flow {
            Flow::Row => LayoutMode::Horizontal,
            Flow::Grid => LayoutMode::Grid,
            _ => LayoutMode::Vertical,
        };
    }
    let inner_w = (outer - around[0] - margin[1] - margin[3]).max(0.0);
    let inner_h = own[1].or(h).map(|h| (h - around[1] - margin[0] - margin[2]).max(0.0));
    let room =
        Room { flow, size: [Some(inner_w), inner_h], avail: Some(inner_w), holder: root, block: root, block_size: [Some(outer), own[1].or(h)] };
    b.made.insides.insert(root, around[0] + margin[1] + margin[3]);
    b.fill_container(BODY, &s, root, room, flow == Flow::Stack)?;
    b.known(BODY, root);
    b.look(BODY, &s, root)?;
    b.limits(BODY, &s, root, Room { size: [Some(w), h], ..room }, around)?;
    let html = b.style(HTML);
    let n = b.doc.get_mut(root)?;
    if let Some(l) = &mut n.layout {
        for (p, m) in l.padding.iter_mut().zip(margin) {
            *p += m.max(0.0);
        }
    }
    if dom.is_page && !s.has_background() {
        n.fills.push(Paint::solid(html.get("background-color").and_then(css_color).filter(|c| c.a > 0.0).unwrap_or(figcraft_color::Color::WHITE)));
    }
    if let Some(v) = own[1] {
        super::settle::fix(n, 1, v);
    } else if let Some(h) = h {
        n.child_layout.min_h = Some(n.child_layout.min_h.unwrap_or(0.0).max(h));
    }
    if dom.is_page {
        n.clip = true;
    }
    Ok(b.made)
}
