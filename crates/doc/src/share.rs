//! Sharing what equal layers hold.
//!
//! A copy made from a layer shares its look with it ([`Node`]), but a file is read or imported layer
//! by layer: copies that changed in the same way, and layers that only happen to look alike, each
//! come with a look, a text or a vector of their own. A [`LayerPool`] finds those.

use crate::Document;
use crate::fingerprint::{fingerprint, fingerprint_within};
use crate::node::{Node, NodeKind, NodeLook, NodeRare};
use crate::shared::Shared;
use crate::text::TextData;
use crate::vector::VectorNetwork;
use serde::Serialize;
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::Arc;

/// About how many bytes of a look, or of a layer's rare fields, are hashed at most to find an equal
/// one; longer ones aren't shared. A copy that changes one field comes with all the others, however
/// long its source's lists are, so a small file could otherwise ask for its longest list times its
/// number of layers. The longest in a real file of a million layers takes under 3,000.
const LONGEST: usize = 16 * 1024;

/// Whether two looks are the same down to what a file holds, so one can stand in for the other.
/// `==` alone isn't enough: it leaves out the alpha a paint's colour had, and takes `-0.0` for `0.0`.
pub fn same_look(a: &Shared<NodeLook>, b: &Shared<NodeLook>) -> bool {
    let written = |l: &NodeLook| fingerprint(&(own_fields(l), rare_fields(&l.rare)));
    a.ptr_eq(b) || (**a == **b && matches!((written(a), written(b)), (Some(a), Some(b)) if a == b))
}

/// A look's own fields: all but the rare ones it shares.
fn own_fields(l: &NodeLook) -> impl Serialize + PartialEq + '_ {
    let NodeLook { fills, strokes, stroke, effects, corners, constraints, layout, child_layout, clip, styles, bound, prop_refs, rare: _ } = l;
    (fills, strokes, stroke, effects, corners, constraints, layout, child_layout, clip, styles, bound, prop_refs)
}

/// Every rare field, in tuples no longer than Serde takes.
fn rare_fields(r: &NodeRare) -> impl Serialize + '_ {
    let NodeRare {
        mask_type,
        show_mask,
        repeat,
        grids,
        guides,
        exports,
        interactions,
        motion,
        overflow,
        scroll_position,
        var_modes,
        scale_factor,
        bool_op,
        constrain_proportions,
        exposed,
        dev_status,
        dev_changed,
        dev_note,
        plugin_data,
        annotations,
        code_links,
        docs_url,
        dev_resources,
        measurements,
        board,
    } = r;
    let drawn = (mask_type, show_mask, repeat, grids, guides, exports, interactions, motion, overflow, scroll_position, var_modes, scale_factor);
    let kept = (bool_op, constrain_proportions, exposed, dev_status, dev_changed, dev_note, plugin_data);
    let handoff = (annotations, code_links, docs_url, dev_resources, measurements, board);
    (drawn, kept, handoff)
}

fn address<T>(v: &Shared<T>) -> usize {
    Arc::as_ptr(v.as_arc()) as usize
}

/// Hashes an address: every layer of the document looks one up. The allocator picks addresses, not
/// the file, so nothing can make them collide.
#[derive(Default)]
struct AddressHasher(u64);

impl Hasher for AddressHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        bytes.iter().for_each(|b| self.write_usize(usize::from(*b)));
    }

    fn write_usize(&mut self, v: usize) {
        // The map takes both the top and the bottom bits; a product's bottom ones would be an address's zeros.
        let mixed = (self.0 ^ v as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        self.0 = mixed ^ (mixed >> 32);
    }
}

/// The values of one kind met so far.
struct Pool<T> {
    /// The first value met with each fingerprint. Another one with the same fingerprint that is not
    /// equal to it stays on its own, so a file made to collide costs no more than any other.
    first: HashMap<u64, Shared<T>>,
    /// What became of each allocation several layers point at. The allocation is held along with it:
    /// freed, its address could come back as another value's.
    met: HashMap<usize, (Shared<T>, Shared<T>), BuildHasherDefault<AddressHasher>>,
}

impl<T> Default for Pool<T> {
    fn default() -> Self {
        Self { first: HashMap::new(), met: HashMap::default() }
    }
}

impl<T> Pool<T> {
    /// What became of `v`, if several layers point at it and one was met.
    fn known(&self, v: &Shared<T>) -> Option<Shared<T>> {
        self.met.get(&address(v)).map(|(_, to)| to.clone())
    }

    /// The value to use for `v`, whose `fingerprint` covers all a file holds of it (`None`: `v` is left
    /// alone): the first one met with it, if that is the `same`. Without one, `v` goes through `keep`.
    fn add(&mut self, v: &Shared<T>, fingerprint: Option<u64>, same: impl FnOnce(&Shared<T>) -> bool, keep: impl FnOnce() -> Shared<T>) -> Shared<T> {
        let several = v.strong_count() > 1;
        let to = match fingerprint.map(|f| self.first.entry(f)) {
            Some(Entry::Occupied(e)) if same(e.get()) => e.get().clone(),
            Some(Entry::Vacant(e)) => e.insert(keep()).clone(),
            _ => v.clone(),
        };
        if several {
            self.met.insert(address(v), (v.clone(), to.clone()));
        }
        to
    }
}

impl<T: PartialEq> Pool<T> {
    /// [`Self::known`], else [`Self::add`] with its `fingerprint`, which is only asked for when needed.
    fn get(&mut self, v: &Shared<T>, fingerprint: impl FnOnce(&T) -> Option<u64>) -> Shared<T> {
        // The same in both: `==` compares it all but what the fingerprint is there for.
        self.known(v).unwrap_or_else(|| self.add(v, fingerprint(v), |first| **first == **v, || v.clone()))
    }
}

/// What the layers met so far hold, for those met next to share ([`LayerPool::share`]).
#[derive(Default)]
pub struct LayerPool {
    looks: Pool<NodeLook>,
    rares: Pool<NodeRare>,
    texts: Pool<TextData>,
    vectors: Pool<VectorNetwork>,
}

/// The look and the kind to give a layer, where it can share one.
type Found = (Option<Shared<NodeLook>>, Option<NodeKind>);

impl LayerPool {
    /// Let `n` share its look, its text or its vector with a layer met before that holds the same.
    /// For the layers of a file, as they are made: what they held of their own is freed before the
    /// next one is, which leaves no holes in memory as [`Document::share_equal_layers`] does.
    pub fn share(&mut self, n: &mut Node) {
        let found = self.find(n);
        put(n, found);
    }

    /// What `n` can share with a layer met before: its look, and its kind if a text or a vector.
    fn find(&mut self, n: &Node) -> Found {
        let look = self.looks.known(&n.look).unwrap_or_else(|| {
            // The rare fields first: from here on their address says which they are, so those many
            // looks share are hashed and compared once, not once per look.
            let rare = self.rares.get(&n.look.rare, |r| fingerprint_within(&rare_fields(r), LONGEST));
            self.looks.add(
                &n.look,
                fingerprint_within(&(own_fields(&n.look), address(&rare)), LONGEST),
                |first| first.rare.ptr_eq(&rare) && own_fields(first) == own_fields(&n.look),
                || {
                    let mut l = n.look.clone();
                    if !l.rare.ptr_eq(&rare) {
                        l.rare = rare.clone();
                    }
                    l
                },
            )
        });
        let kind = match &n.kind {
            NodeKind::Text(t) => {
                let to = self.texts.get(t, fingerprint);
                (!to.ptr_eq(t)).then_some(NodeKind::Text(to))
            }
            NodeKind::Vector { network } => {
                let to = self.vectors.get(network, fingerprint);
                (!to.ptr_eq(network)).then_some(NodeKind::Vector { network: to })
            }
            _ => None,
        };
        ((!look.ptr_eq(&n.look)).then_some(look), kind)
    }
}

fn put(n: &mut Node, (look, kind): Found) {
    if let Some(look) = look {
        n.look = look;
    }
    if let Some(kind) = kind {
        n.kind = kind;
    }
}

impl Document {
    /// Let layers that look the same, or hold the same text or vector, share it in memory. Nothing of
    /// the document changes, and no layer counts as touched. For a document just imported.
    pub fn share_equal_layers(&mut self) {
        let mut pool = LayerPool::default();
        let shared: Vec<_> = self.nodes().map(|n| (n.id, pool.find(n))).filter(|(_, (look, kind))| look.is_some() || kind.is_some()).collect();
        for (id, found) in shared {
            if let Some(n) = self.nodes.get_mut(&id) {
                put(n.make_mut(), found);
            }
        }
    }
}
