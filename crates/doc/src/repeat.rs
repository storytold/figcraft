//! Repeat transforms: a group drawing its layers again around a circle or along a line, kept as a
//! setting on the group (its layers stay the only real ones) until it is applied.

use std::borrow::Cow;
use std::collections::HashSet;
use std::f64::consts::TAU;

use figcraft_color::PaintKind;
use figcraft_geom::{Affine, Point, Vec2};
use serde::{Deserialize, Serialize};

use crate::{DocError, DocResult, Document, EffectKind, Node, NodeId, NodeKind};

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
    /// and the groups around it to them. The copies of several layers each go in a group of
    /// their own, so a mask keeps to its own copy. Returns how many layers it made, and refuses
    /// (changing nothing) to make more than `budget`. A group without a shown repeat is left alone.
    pub fn apply_repeat(&mut self, g: NodeId, budget: usize) -> DocResult<usize> {
        let n = self.get(g)?;
        let Some(rep) = self.shown_repeat(n) else { return Ok(0) };
        let (kids, (w, h), name) = (n.children.clone(), (n.width, n.height), n.name.clone());
        let wrap = kids.len() > 1;
        let count = rep.count() as usize;
        let layers: usize = kids.iter().map(|c| self.subtree(*c).len()).sum();
        let made = layers.saturating_mul(count - 1).saturating_add(if wrap { count } else { 0 });
        if made > budget {
            return Err(DocError::Invalid(format!("the repeat would make {made} layers, more than {budget}")));
        }
        // Repeats inside it past the cap draw once: cleared, so they stay that way once this one
        // no longer multiplies them.
        let inside: Vec<NodeId> = kids.iter().flat_map(|c| self.subtree(*c)).collect();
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
            let copy = if i == 0 { kids.clone() } else { self.duplicate_all_into(&kids, g)? };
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
            if wrap {
                let sub = self.alloc_id();
                self.insert(Node::new(sub, NodeKind::Group, format!("{name} {}", i + 1), w, h), g, None)?;
                for c in &copy {
                    self.reparent(*c, sub, None)?;
                }
                self.fit_to_children(sub)?;
            }
        }
        self.get_mut(g)?.repeat = None;
        self.fit_to_children(g)?;
        self.fit_ancestors(g);
        Ok(made)
    }

    /// This document with the repeats an export of `roots` draws applied as drawn
    /// ([`Document::apply_repeat`]), for writers that draw each layer from its place in the
    /// document: those in the visible layers of `roots` and of the pattern sources they tile.
    /// Itself when there are none. Refuses to make more than [`MAX_APPLIED_LAYERS`] layers.
    pub fn with_repeats_applied(&self, roots: &[NodeId]) -> DocResult<Cow<'_, Document>> {
        // The layers drawn: each root's subtree, and the sources of the patterns in them.
        let mut seen = HashSet::new();
        let (mut todo, mut tops) = (roots.to_vec(), Vec::new());
        while let Some(r) = todo.pop() {
            if seen.contains(&r) || self.node(r).is_none() {
                continue;
            }
            tops.push(r);
            for n in self.subtree(r).into_iter().filter_map(|i| self.node(i)) {
                seen.insert(n.id);
                todo.extend(pattern_sources(n));
            }
        }
        // A top inside another one's subtree is applied with it.
        tops.retain(|t| !self.ancestors(*t).iter().any(|a| seen.contains(a)));
        if !tops.iter().flat_map(|t| self.subtree(*t)).filter_map(|i| self.node(i)).any(|n| n.repeat_shown().is_some()) {
            return Ok(Cow::Borrowed(self));
        }
        let mut d = self.clone();
        // Outer repeats first, then down into their copies, which take the inner repeats along.
        // Hidden layers in them aren't drawn, so their repeats stay as they are (a top is drawn
        // hidden or not: a pattern's source often is).
        let mut made = 0;
        while let Some(id) = tops.pop() {
            made += d.apply_repeat(id, MAX_APPLIED_LAYERS - made)?;
            let kids = d.node(id).map(|n| n.children.clone()).unwrap_or_default();
            tops.extend(kids.into_iter().filter(|c| d.node(*c).is_some_and(|n| n.visible)));
        }
        Ok(Cow::Owned(d))
    }
}

/// The layers `n`'s pattern paints tile.
fn pattern_sources(n: &Node) -> impl Iterator<Item = NodeId> + '_ {
    let regions = match &n.kind {
        NodeKind::Vector { network } => network.regions.as_slice(),
        _ => &[],
    };
    n.fills.iter().chain(&n.strokes).chain(regions.iter().filter_map(|r| r.fills.as_deref()).flatten()).filter_map(|p| match &p.kind {
        PaintKind::Pattern(pt) => Some(NodeId(pt.source)),
        _ => None,
    })
}

/// Copy `to`'s noise and texture take the grain they had on `from` (unless set already).
fn keep_grain(doc: &mut Document, from: NodeId, to: NodeId) -> DocResult<()> {
    let seed = from.0 as u32;
    for e in &mut doc.get_mut(to)?.effects {
        match &mut e.kind {
            EffectKind::Noise(nz) => _ = nz.seed.get_or_insert(seed),
            EffectKind::Texture(t) => _ = t.seed.get_or_insert(seed),
            _ => {}
        }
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
