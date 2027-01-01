//! Paint bounds kept from one render of a page to the next ([`crate::Retained`]).
//!
//! What a layer paints into doesn't change as the view moves or zooms, but for two things its
//! bounds take in: text too small to read counts for its box alone ([`crate::lod::greeked`]), and
//! effects reach as far on the page however a layer is scaled, so their reach in the layer goes by
//! its local → page map. Bounds are kept with what they depend on of these ([`Holds`]) and read
//! only where they would come out the same.
//!
//! A render's bands read what earlier renders found without a lock and leave what they worked out
//! themselves for the next one. An edit forgets the layers it changed and those around them.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, PoisonError};

use figcraft_doc::{Document, NodeId};
use figcraft_geom::{Affine, Rect};

use crate::draw::IdMap;
use crate::lod::GREEK_PX;

/// More changed layers than this forget everything kept and render the view whole.
const MAX_CHANGED: usize = 4096;

/// What an edit changed.
pub(crate) struct Changed {
    pub before: Arc<Document>,
    /// The layers that differ; `None` when they are more than [`MAX_CHANGED`].
    pub ids: Option<Vec<NodeId>>,
}

impl Changed {
    pub fn since(before: &Arc<Document>, doc: &Document) -> Self {
        Self { before: before.clone(), ids: doc.changed_ids(before, MAX_CHANGED) }
    }
}

/// Where a layer's paint bounds hold besides the render they were worked out in.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Holds {
    /// How many levels the walk went down.
    pub levels: u8,
    /// An effect counts in them: they hold under the same local → page map only.
    pub effects: bool,
    /// The largest text greeked whose glyphs could reach past its box: they hold while it stays
    /// greeked.
    pub greeked: f64,
    /// The smallest text laid out whose glyphs reach past its box: they hold while it stays laid out.
    pub laid_out: f64,
}

impl Holds {
    /// Bounds that hold everywhere.
    pub const ALWAYS: Holds = Holds { levels: 0, effects: false, greeked: f64::NEG_INFINITY, laid_out: f64::INFINITY };

    /// Where both hold.
    pub fn and(self, o: Holds) -> Holds {
        Holds {
            levels: self.levels.max(o.levels),
            effects: self.effects || o.effects,
            greeked: self.greeked.max(o.greeked),
            laid_out: self.laid_out.min(o.laid_out),
        }
    }

    /// Whether every text they depend on is as it was at greeking scale `greek` (`None`: all of it
    /// laid out).
    fn at(&self, greek: Option<f64>) -> bool {
        match greek {
            // As [`crate::lod::greeked`] tells: a smaller text than a greeked one is greeked too.
            Some(s) => (self.greeked == f64::NEG_INFINITY || self.greeked * s < GREEK_PX) && self.laid_out * s >= GREEK_PX,
            None => self.greeked == f64::NEG_INFINITY,
        }
    }
}

/// The linear part of a local → page map: all of it that an effect's reach goes by.
fn linear(to_page: Affine) -> [f64; 4] {
    let [a, b, c, d, _, _] = to_page.as_coeffs();
    [a, b, c, d]
}

/// A layer's paint bounds.
#[derive(Debug)]
struct Paint {
    bounds: Rect,
    holds: Holds,
    /// The linear part of the map they were worked out under, when an effect counts in them.
    linear: Option<Box<[f64; 4]>>,
}

/// What one band worked out that wasn't kept.
#[derive(Default)]
pub(crate) struct Learned {
    paint: Vec<(NodeId, Paint)>,
    /// Where texts' glyphs lie (see [`Kept::ink`]).
    pub ink: IdMap<NodeId, Option<Rect>>,
}

impl Learned {
    /// Bounds worked out for layer `id` under `to_page`.
    pub fn paint(&mut self, id: NodeId, to_page: Affine, bounds: Rect, holds: Holds) {
        self.paint.push((id, Paint { bounds, holds, linear: holds.effects.then(|| Box::new(linear(to_page))) }));
    }
}

/// What renders of one page found out about its layers: one entry at most for each layer with
/// children and one for each text laid out, so no more than the page has layers.
#[derive(Default)]
pub(crate) struct Kept {
    /// The document, page and font generation it is about.
    of: Option<(Arc<Document>, NodeId, u64)>,
    paint: IdMap<NodeId, Paint>,
    ink: IdMap<NodeId, Option<Rect>>,
    /// What bands worked out since: a band adds its own once, when it is done.
    learned: Mutex<Vec<Learned>>,
}

impl Kept {
    /// The paint bounds of layer `id`, where the ones kept are those a walk under `to_page` at
    /// greeking scale `greek` would find.
    pub fn paint(&self, id: NodeId, to_page: Affine, greek: Option<f64>) -> Option<(Rect, Holds)> {
        let p = self.paint.get(&id)?;
        let holds = p.holds.at(greek) && p.linear.as_deref().is_none_or(|l| *l == linear(to_page));
        holds.then_some((p.bounds, p.holds))
    }

    /// Where the glyphs of text `id` lie in its own space (`None` inside: it has none), when a
    /// render has laid it out.
    pub fn ink(&self, id: NodeId) -> Option<Option<Rect>> {
        self.ink.get(&id).copied()
    }

    /// Leave what a band of the render worked out for the next one.
    pub fn learn(&self, learned: Learned) {
        if !(learned.paint.is_empty() && learned.ink.is_empty()) {
            self.learned.lock().unwrap_or_else(PoisonError::into_inner).push(learned);
        }
    }

    /// Take in what bands left, unless a render in steps is still adding to it.
    pub fn absorb(this: &mut Arc<Self>) {
        if let Some(kept) = Arc::get_mut(this) {
            kept.take_in();
        }
    }

    fn take_in(&mut self) {
        for l in std::mem::take(self.learned.get_mut().unwrap_or_else(PoisonError::into_inner)) {
            self.paint.extend(l.paint);
            self.ink.extend(l.ink);
        }
    }

    /// Make `this` about `page` of `doc` with fonts of generation `fonts`: forget what an edit
    /// since can have changed, or everything for another page or other fonts. A render in steps
    /// still under way keeps what it goes by, and `this` starts over. Returns what changed, when it
    /// had to look.
    pub fn follow(this: &mut Arc<Self>, doc: &Arc<Document>, page: NodeId, fonts: u64) -> Option<Changed> {
        let of = Some((doc.clone(), page, fonts));
        let Some(kept) = Arc::get_mut(this) else {
            *this = Arc::new(Self { of, ..Self::default() });
            return None;
        };
        kept.take_in();
        let before = std::mem::replace(&mut kept.of, of).filter(|(_, p, f)| (*p, *f) == (page, fonts)).map(|(before, ..)| before);
        let changed = before.as_ref().filter(|b| !Arc::ptr_eq(b, doc) && !kept.is_empty()).map(|b| Changed::since(b, doc));
        match &changed {
            Some(Changed { before, ids: Some(ids) }) => kept.forget(before, doc, ids),
            None if before.is_some() => {}
            _ => (kept.paint, kept.ink) = Default::default(),
        }
        changed
    }

    fn is_empty(&self) -> bool {
        self.paint.is_empty() && self.ink.is_empty()
    }

    /// Forget what the layers `ids`, all that differ between the two documents, count in: their own
    /// and that of every layer around them, before and after.
    fn forget(&mut self, before: &Document, after: &Document, ids: &[NodeId]) {
        let mut seen = [HashSet::new(), HashSet::new()];
        for &id in ids {
            self.ink.remove(&id);
            for (d, seen) in [before, after].into_iter().zip(&mut seen) {
                let mut at = Some(id);
                // Past a layer already seen, so were the ones around it.
                while let Some(a) = at.filter(|a| seen.insert(*a)) {
                    self.paint.remove(&a);
                    at = d.node(a).and_then(|n| n.parent);
                }
            }
            // Moved into another layer, or repeated otherwise: which repeats show inside can change
            // ([`Document::shown_repeat`]), and it can have left the page.
            if let (Some(b), Some(a)) = (before.node(id), after.node(id))
                && (b.parent != a.parent || b.repeat_shown() != a.repeat_shown())
            {
                for inside in after.subtree(id) {
                    self.paint.remove(&inside);
                    self.ink.remove(&inside);
                }
            }
        }
    }
}
