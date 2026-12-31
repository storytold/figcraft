//! Repeat transforms: a group drawing its layers again around a circle or along a line, kept as a
//! setting on the group (its layers stay the only real ones) until it is applied.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::f64::consts::TAU;

use figcraft_color::{Paint, PaintKind};
use figcraft_geom::{Affine, Point, Vec2};
use serde::{Deserialize, Serialize};

use crate::{DocError, DocResult, Document, EffectKind, GrainAnchor, Node, NodeId, NodeKind};

/// How a group's copies are laid out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum RepeatKind {
    /// Around a circle, each copy turned with it, clockwise from the group's own place on top.
    #[default]
    Radial,
    /// Left to right in a row.
    Horizontal,
    /// Top to bottom in a column.
    Vertical,
}

impl RepeatKind {
    pub const ALL: [RepeatKind; 3] = [RepeatKind::Radial, RepeatKind::Horizontal, RepeatKind::Vertical];
    pub fn id(self) -> &'static str {
        match self {
            RepeatKind::Radial => "radial",
            RepeatKind::Horizontal => "horizontal",
            RepeatKind::Vertical => "vertical",
        }
    }
}

/// A group's repeat: its layers drawn `count` times in all, the group's own place first.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Repeat {
    #[serde(default)]
    pub kind: RepeatKind,
    pub count: u32,
    /// In a row or column: the gap from one copy's box to the next (negative overlaps them).
    /// Around a circle: the distance from the circle's centre to the centre of each copy.
    #[serde(default)]
    pub offset: f64,
}

impl Repeat {
    /// The most copies one group draws.
    pub const MAX_COUNT: u32 = 1000;

    /// How many copies are drawn, the group's own included: `count` within 1 and [`Self::MAX_COUNT`].
    pub fn count(&self) -> u32 {
        self.count.clamp(1, Self::MAX_COUNT)
    }

    /// The offset, 0 when it isn't a number.
    fn offset(&self) -> f64 {
        if self.offset.is_finite() { self.offset } else { 0.0 }
    }

    /// The map from a group's layers to copy `i` (0: where they are), in the coordinates of a
    /// group whose box is `w` × `h`.
    pub fn copy(&self, i: u32, w: f64, h: f64) -> Affine {
        let i = f64::from(i);
        match self.kind {
            RepeatKind::Horizontal => Affine::translate((i * (w + self.offset()), 0.0)),
            RepeatKind::Vertical => Affine::translate((0.0, i * (h + self.offset()))),
            RepeatKind::Radial => {
                let centre = Vec2::new(w / 2.0, h / 2.0 + self.offset());
                Affine::translate(centre) * Affine::rotate(TAU * i / f64::from(self.count())) * Affine::translate(-centre)
            }
        }
    }

    /// Every copy's map ([`Self::copy`]), in drawing order.
    pub fn copies(&self, w: f64, h: f64) -> impl Iterator<Item = Affine> + '_ {
        (0..self.count()).map(move |i| self.copy(i, w, h))
    }
}

impl Node {
    /// This group's repeat, if it has one that draws more than its own layers (other layers
    /// ignore one). [`Document::shown_repeat`] also checks the repeats around it.
    pub fn repeat_shown(&self) -> Option<Repeat> {
        self.repeat.as_deref().copied().filter(|r| matches!(self.kind, NodeKind::Group) && r.count() > 1)
    }
}

/// The most copies repeats inside repeats multiply to: past it, a nested repeat draws its own
/// layers only, so a file can't make one render draw without end. Drawing, bounds, hit testing,
/// Apply and export all go by [`Document::shown_repeat`], so they agree on which repeats show.
pub const MAX_REPEAT_LOAD: u64 = 10_000;

/// How deep patterns nest (a source filled with a pattern, whose source is filled with one):
/// deeper sources aren't drawn. The renderers and the export copy of the repeats go by it.
pub const MAX_PATTERN_DEPTH: u32 = 2;

/// The most layers one Apply, or the expansion of a file's repeats for an export, makes.
pub const MAX_APPLIED_LAYERS: usize = 100_000;

impl Document {
    /// `n`'s repeat as it is drawn: [`Node::repeat_shown`], unless the repeats of the groups
    /// around it would multiply it past [`MAX_REPEAT_LOAD`] copies.
    pub fn shown_repeat(&self, n: &Node) -> Option<Repeat> {
        let r = n.repeat_shown()?;
        // Outermost first: a group whose own repeat is past the cap doesn't multiply.
        let mut load = 1u64;
        for a in self.ancestors(n.id).iter().rev().filter_map(|a| self.node(*a)?.repeat_shown()) {
            let next = load.saturating_mul(u64::from(a.count()));
            if next <= MAX_REPEAT_LOAD {
                load = next;
            }
        }
        (load.saturating_mul(u64::from(r.count())) <= MAX_REPEAT_LOAD).then_some(r)
    }

    /// The page point `pt` as each copy of `n`'s layers sees it, the topmost copy first: hit
    /// testing a copy is hit testing the layers there. Just `pt` without a shown repeat.
    pub fn repeat_points(&self, n: &Node, pt: Point) -> Vec<Point> {
        let world = self.world_transform(n.id);
        if !world.determinant().is_normal() {
            return vec![pt];
        }
        let mut out = Vec::new();
        each_repeat(self, n, |t| out.push(world * t.inverse() * world.inverse() * pt));
        out.reverse();
        out
    }

    /// Make group `g`'s copies real layers in place of its repeat, as they are drawn, and fit it
    /// and the groups around it to them (their noise and texture keep their grain). The copies of
    /// several layers each go in a group of their own, so a mask keeps to its own copy. Returns
    /// how many layers it made. On error, the document stays unchanged. It makes at most `budget`
    /// layers. A group without a shown repeat is left alone.
    pub fn apply_repeat(&mut self, g: NodeId, budget: usize) -> DocResult<usize> {
        // Expansion edits only nodes, their IDs and their dirty marks. The node map is shared until it changes.
        let nodes = self.nodes.clone();
        let next_id = self.next_id;
        let mut dirty = std::mem::take(&mut self.dirty);
        let result = self.apply_repeat_in_place(g, budget);
        if result.is_err() {
            self.nodes = nodes;
            self.next_id = next_id;
            self.dirty = dirty;
        } else {
            dirty.0.extend(self.take_dirty());
            self.dirty.0 = dirty.0;
        }
        result
    }

    fn apply_repeat_in_place(&mut self, g: NodeId, budget: usize) -> DocResult<usize> {
        let chain: Vec<(NodeId, Affine)> = std::iter::once(g).chain(self.ancestors(g)).map(|i| (i, self.world_transform(i))).collect();
        let made = self.expand_repeat(g, budget)?;
        if made == 0 {
            return Ok(0);
        }
        self.fit_to_children(g)?;
        self.fit_ancestors(g);
        // A box that moved moves its space: the grain grid stays where it was on the page.
        for (i, before) in chain {
            let moved = before.inverse() * self.world_transform(i) * Point::ZERO;
            if moved != Point::ZERO {
                for a in anchors(self.get_mut(i)?) {
                    let at = a.get_or_insert(GrainAnchor { seed: i.0 as u32, origin: (0.0, 0.0) });
                    at.origin = (at.origin.0 + moved.x, at.origin.1 + moved.y);
                }
            }
        }
        Ok(made)
    }

    /// [`Document::apply_repeat`] without fitting any box: `g` and the groups around it keep their
    /// place and size (and with them a pattern cell they are the source of), the copies reaching
    /// past them. Returns how many layers it made (0: no shown repeat).
    fn expand_repeat(&mut self, g: NodeId, budget: usize) -> DocResult<usize> {
        self.expand_repeat_except(g, budget, &HashSet::new())
    }

    /// [`Document::expand_repeat`], but the copies leave out the layers in `skip` (with theirs):
    /// for an export, layers no copy shows (in a fully transparent mask's run) that stay only to
    /// be drawn by themselves, as a pattern's source. The group's own layers all stay.
    fn expand_repeat_except(&mut self, g: NodeId, budget: usize, skip: &HashSet<NodeId>) -> DocResult<usize> {
        let n = self.get(g)?;
        let Some(rep) = self.shown_repeat(n) else { return Ok(0) };
        let (all_kids, (w, h), name) = (n.children.clone(), (n.width, n.height), n.name.clone());
        let wrap = all_kids.len() > 1;
        let count = rep.count() as usize;
        let kids: Vec<NodeId> = all_kids.iter().copied().filter(|c| !skip.contains(c)).collect();
        let layers: usize = kids.iter().map(|c| self.subtree_except(*c, skip).len()).sum();
        let made = layers.saturating_mul(count - 1).saturating_add(if wrap { count } else { 0 });
        if made > budget {
            return Err(DocError::Invalid(format!("the repeat would make {made} layers, more than {budget}")));
        }
        // Repeats inside it past the cap draw once: cleared, so they stay that way once this one
        // no longer multiplies them.
        let inside: Vec<NodeId> = kids.iter().flat_map(|c| self.subtree_except(*c, skip)).collect();
        let capped: Vec<NodeId> = inside
            .iter()
            .filter_map(|i| self.node(*i))
            .filter(|n| n.repeat_shown().is_some() && self.shown_repeat(n).is_none())
            .map(|n| n.id)
            .collect();
        for i in capped {
            self.get_mut(i)?.repeat = None;
        }
        let at: Vec<Affine> = kids.iter().map(|c| self.get(*c).map(|c| c.transform)).collect::<DocResult<_>>()?;
        for (i, t) in rep.copies(w, h).enumerate() {
            let copy = if i == 0 { all_kids.clone() } else { self.duplicate_all_except(&kids, g, skip)? };
            if i > 0 {
                for (c, a) in copy.iter().zip(&at) {
                    self.get_mut(*c)?.transform = t * *a;
                }
                // Grain is seeded by the layer: the copies keep the grain of the layers they copy.
                let made: Vec<NodeId> = copy.iter().flat_map(|c| self.subtree(*c)).collect();
                for (from, to) in inside.iter().zip(made) {
                    keep_grain(self, *from, to)?;
                }
            }
            if wrap && !copy.is_empty() {
                let sub = self.alloc_id();
                self.insert(Node::new(sub, NodeKind::Group, format!("{name} {}", i + 1), w, h), g, None)?;
                for c in &copy {
                    self.reparent(*c, sub, None)?;
                }
                self.fit_to_children(sub)?;
            }
        }
        self.get_mut(g)?.repeat = None;
        Ok(made)
    }

    /// `id` and its layers, pre-order as [`Document::subtree`], but none in `skip` (nor theirs).
    fn subtree_except(&self, id: NodeId, skip: &HashSet<NodeId>) -> Vec<NodeId> {
        if skip.is_empty() {
            return self.subtree(id);
        }
        let mut out = Vec::new();
        let mut stack = vec![id];
        while let Some(c) = stack.pop() {
            let Some(n) = self.node(c).filter(|_| !skip.contains(&c)) else { continue };
            out.push(c);
            stack.extend(n.children.iter().rev());
        }
        out
    }

    /// [`Document::duplicate_all_into`], the layers in `skip` left out of the copies.
    fn duplicate_all_except(&mut self, ids: &[NodeId], parent: NodeId, skip: &HashSet<NodeId>) -> DocResult<Vec<NodeId>> {
        if skip.is_empty() {
            return self.duplicate_all_into(ids, parent);
        }
        let mut map = std::collections::BTreeMap::new();
        let mut trees = Vec::with_capacity(ids.len());
        for &id in ids {
            let src: Vec<Node> = self.subtree_except(id, skip).into_iter().filter_map(|i| self.node(i).cloned()).collect();
            for n in &src {
                let nid = self.alloc_id();
                map.insert(n.id, nid);
            }
            trees.push((id, src));
        }
        // A copy's layer list keeps only the layers copied with it (see `paste_nodes`).
        let roots: Vec<NodeId> = trees.into_iter().map(|(id, src)| self.paste_nodes(&src, &map, id, parent, None)).collect::<DocResult<_>>()?;
        for r in &roots {
            self.drop_figma_identity_in(*r);
        }
        Ok(roots)
    }

    /// This document with the repeats an export of `roots` draws expanded as drawn, for writers
    /// that draw each layer from its place in the document: those in the drawn layers of `roots`
    /// (shown, and not fully transparent unless a mask or part of an outline), and of the sources
    /// the showing pattern paints of their painted layers tile (drawn when shown themselves, under
    /// a hidden group or not) as deep as patterns nest
    /// ([`MAX_PATTERN_DEPTH`]). The copies are made as [`Document::apply_repeat`] makes them, but
    /// no box is fitted, so the grain and pattern cells of the groups stay as drawn. Itself when
    /// there are none. Refuses to make more than [`MAX_APPLIED_LAYERS`] layers.
    pub fn with_repeats_applied(&self, roots: &[NodeId]) -> DocResult<Cow<'_, Document>> {
        self.with_repeats_applied_to(roots, false)
    }

    /// [`Document::with_repeats_applied`] for writers that also keep the hidden layers (to show
    /// later) when `with_hidden`: those are kept and expanded too.
    pub fn with_repeats_applied_to(&self, roots: &[NodeId], with_hidden: bool) -> DocResult<Cow<'_, Document>> {
        // What the writers draw: no hidden or fully transparent layer, but a mask still masks, and
        // in an outline (a boolean's operands, a vector mask's layers) the shown layers count
        // however transparent.
        // Nothing in a fully transparent alpha or luminance mask, or masked by one, is drawn (the
        // mask still ends a run).
        let shown = |d: &Document, i: &NodeId, at: Drawn| {
            d.node(*i).is_some_and(|n| with_hidden || !at.void && n.visible && (n.is_mask || at.outline || n.opacity > 0.0 || n.opacity.is_nan()))
        };
        // Whose pattern paints are drawn: not those in an outline only, nor fully transparent ones.
        let paints = |n: &Node, at: Drawn| with_hidden || (!at.unpainted && !n.outline_only() && (n.opacity > 0.0 || n.opacity.is_nan()));
        // The layers drawn, the tops they are drawn from (and how deep in patterns), and the layers
        // left out among their children. Level by level, so a source counts as deep as it is drawn.
        // A layer is visited once for each way it is drawn: an operand's outline is drawn without
        // its paints, which it may still tile as a pattern's source.
        let (mut drawn, mut visited, mut hidden, mut tops) = (HashSet::new(), HashSet::new(), Vec::new(), Vec::new());
        // The layers drawn as part of the layer they are in, in some walk (not only by themselves).
        let mut in_place = HashSet::new();
        let mut level: Vec<NodeId> = roots.iter().filter(|r| shown(self, r, Drawn::TOP)).copied().collect();
        for depth in 0..=MAX_PATTERN_DEPTH {
            let mut next = Vec::new();
            for r in level {
                if visited.contains(&(r, Drawn::TOP)) || self.node(r).is_none() {
                    continue;
                }
                tops.push((r, depth));
                let mut walk = vec![(r, Drawn::TOP)];
                while let Some((n, at)) = walk.pop().and_then(|(i, at)| Some((self.node(i)?, at))) {
                    if !visited.insert((n.id, at)) {
                        continue;
                    }
                    drawn.insert(n.id);
                    if paints(n, at) {
                        next.extend(drawn_sources(self, n).filter(|s| shown(self, s, Drawn::TOP)));
                    }
                    for (c, inner) in layers_drawn(self, n, at.inside(n)) {
                        if shown(self, &c, inner) {
                            in_place.insert(c);
                            walk.push((c, inner));
                        } else {
                            hidden.push((c, true));
                        }
                    }
                }
            }
            level = next;
        }
        if !drawn.iter().filter_map(|i| self.node(*i)).any(|n| n.repeat_shown().is_some()) {
            return Ok(Cow::Borrowed(self));
        }
        let mut d = self.clone();
        // Layers left out aren't copied (nor counted) either: removed, but for the way down to a
        // source drawn from inside one, and a mask left out among drawn layers, which still ends
        // the run of the mask below (its own layers go). A root the writer was asked for stays
        // too, drawn or not (it may look for it), but without its undrawn layers.
        let keep: HashSet<NodeId> =
            roots.iter().copied().chain(tops.iter().map(|(t, _)| *t)).flat_map(|t| std::iter::once(t).chain(self.ancestors(t))).collect();
        // A layer left out where it sits (hidden, or in a fully transparent mask's run) but drawn
        // by itself as a pattern's source stays for that, and so does the way down to one inside
        // it; no copy of what it is in shows them, so the copies leave them out. A mask among
        // them still ends its run in the copies: only its own layers are left out. One drawn where
        // it is in another walk (an operand's outline of a group also tiled as a pattern) is
        // copied as usual.
        let alone: HashSet<NodeId> = hidden
            .iter()
            .filter(|(h, _)| !in_place.contains(h) && (drawn.contains(h) || keep.contains(h)))
            .filter_map(|(h, _)| self.node(*h))
            .flat_map(|n| if n.is_mask { n.children.clone() } else { vec![n.id] })
            .collect();
        while let Some((h, among_drawn)) = hidden.pop() {
            let Some(n) = self.node(h).filter(|_| !drawn.contains(&h)) else { continue };
            let gone: Vec<NodeId> = if keep.contains(&h) {
                hidden.extend(n.children.iter().map(|c| (*c, false)));
                Vec::new()
            } else if n.is_mask && among_drawn || n.parent.is_some_and(|p| left_empty(&d, p)) {
                // The last layer of a group or frame stays (without its own layers): an empty
                // one is outlined by its own box, one holding only undrawn layers isn't.
                n.children.clone()
            } else {
                vec![h]
            };
            for g in gone {
                if d.node(g).is_some() {
                    d.remove(g)?;
                }
            }
        }
        // Outer tops first; one inside another top's copies is expanded with them. In each, outer
        // repeats first, then down into their copies, which take the inner repeats along, and on
        // to the sources their patterns tile: a copied layer tiles the copy of a source copied
        // with it. A layer reached again less deep in patterns goes on to the sources below it.
        tops.sort_by_key(|(t, _)| std::cmp::Reverse(self.ancestors(*t).len()));
        let (mut made, mut done) = (0, HashMap::new());
        while let Some((top, depth)) = tops.pop() {
            let mut walk = vec![(top, depth, Drawn::TOP)];
            while let Some((id, depth, at)) = walk.pop() {
                if done.get(&(id, at)).is_some_and(|k| *k <= depth) {
                    continue;
                }
                done.insert((id, at), depth);
                made += d.expand_repeat_except(id, MAX_APPLIED_LAYERS - made, &alone)?;
                let Some(n) = d.node(id) else { continue };
                walk.extend(
                    layers_drawn(&d, n, at.inside(n)).into_iter().filter(|(c, inner)| shown(&d, c, *inner)).map(|(c, inner)| (c, depth, inner)),
                );
                if depth < MAX_PATTERN_DEPTH && paints(n, at) {
                    walk.extend(drawn_sources(&d, n).filter(|s| shown(&d, s, Drawn::TOP)).map(|s| (s, depth + 1, Drawn::TOP)));
                }
            }
        }
        Ok(Cow::Owned(d))
    }
}

/// Whether removing a layer from `parent` in `doc` would leave a group, frame, component or
/// instance without layers, which changes its outline (see `figcraft_render::subtree_outline`).
fn left_empty(doc: &Document, parent: NodeId) -> bool {
    doc.node(parent).is_some_and(|p| {
        p.children.len() == 1 && matches!(p.kind, NodeKind::Group | NodeKind::Frame | NodeKind::Component { .. } | NodeKind::Instance { .. })
    })
}

/// How a layer in an export is drawn, by the layers around it: `outline` in an outline (a
/// boolean's operand, a vector mask's layer), where its shape counts however transparent it is;
/// `unpainted` where its paints aren't drawn (only that outline is); `void` in a fully transparent
/// alpha or luminance mask outside any outline, where nothing is drawn.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Drawn {
    outline: bool,
    unpainted: bool,
    void: bool,
}

impl Drawn {
    /// A layer drawn by itself: a root of the export, or a pattern source.
    const TOP: Drawn = Drawn { outline: false, unpainted: false, void: false };

    /// How the layers in `n` are drawn.
    fn inside(self, n: &Node) -> Drawn {
        let boolean = matches!(n.kind, NodeKind::BooleanOp { .. });
        let vector_mask = n.is_mask && n.mask_type == crate::MaskType::Vector;
        let clear_mask = n.is_mask && !vector_mask && !(n.opacity > 0.0 || n.opacity.is_nan());
        // In an outline, a clear mask's layers still shape it: kept, only their paints go.
        Drawn {
            outline: self.outline || boolean || vector_mask,
            unpainted: self.unpainted || boolean || n.outline_only() || clear_mask,
            void: self.void || clear_mask && !self.outline,
        }
    }
}

/// How each of `n`'s layers is drawn, `inner` being how its layers are ([`Drawn::inside`]): the
/// layers a shown, fully transparent alpha or luminance mask masks (up to the next mask) show
/// nowhere outside an outline, as the mask's own layers don't. The masks themselves are drawn as
/// `inner`, so each still ends the run below it.
fn layers_drawn(doc: &Document, n: &Node, inner: Drawn) -> Vec<(NodeId, Drawn)> {
    let mut run = inner;
    n.children
        .iter()
        .map(|c| match doc.node(*c).filter(|k| k.is_mask) {
            Some(m) => {
                let clear = m.visible && m.mask_type != crate::MaskType::Vector && !(m.opacity > 0.0 || m.opacity.is_nan());
                run = Drawn { void: inner.void || clear && !inner.outline, ..inner };
                (*c, inner)
            }
            None => (*c, run),
        })
        .collect()
}

impl Node {
    /// A vector mask not also shown as a layer: only its outline is drawn, not its paints.
    fn outline_only(&self) -> bool {
        self.is_mask && self.mask_type == crate::MaskType::Vector && !self.show_mask
    }
}

/// The layers `n`'s showing pattern paints tile, as the writers draw them: not a switched-off or
/// fully transparent paint, nor a stroke the writers skip ([`Node::has_visible_stroke`]), nor a page.
fn drawn_sources<'a>(doc: &'a Document, n: &'a Node) -> impl Iterator<Item = NodeId> + 'a {
    let strokes: &[Paint] = if n.has_visible_stroke() { &n.strokes } else { &[] };
    n.fills
        .iter()
        .chain(strokes)
        .chain(n.own_paints())
        .filter(|p| p.visible && (p.opacity > 0.0 || p.opacity.is_nan()))
        .filter_map(|p| match &p.kind {
            PaintKind::Pattern(pt) => Some(NodeId(pt.source)),
            _ => None,
        })
        .filter(|s| doc.node(*s).is_some_and(|n| !n.is_page()))
}

/// Where `n`'s noise and texture grains fall.
fn anchors(n: &mut Node) -> impl Iterator<Item = &mut Option<GrainAnchor>> {
    n.effects.iter_mut().filter_map(|e| match &mut e.kind {
        EffectKind::Noise(nz) => Some(&mut nz.anchor),
        EffectKind::Texture(t) => Some(&mut t.anchor),
        _ => None,
    })
}

/// Copy `to`'s noise and texture take the grain they had on `from` (unless set already).
fn keep_grain(doc: &mut Document, from: NodeId, to: NodeId) -> DocResult<()> {
    for a in anchors(doc.get_mut(to)?) {
        a.get_or_insert(GrainAnchor { seed: from.0 as u32, origin: (0.0, 0.0) });
    }
    Ok(())
}

/// Run `draw` with the map to each copy of `n`'s layers (in `n`'s coordinates; the identity alone
/// for a layer without a shown repeat), in order. Renderers draw a group's children through this.
pub fn each_repeat(doc: &Document, n: &Node, draw: impl FnMut(Affine)) {
    match doc.shown_repeat(n) {
        Some(rep) => rep.copies(n.width, n.height).for_each(draw),
        None => [Affine::IDENTITY].into_iter().for_each(draw),
    }
}
