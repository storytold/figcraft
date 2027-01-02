//! FigCraft text: fonts, shaping and layout.
//!
//! Fonts come from the optional craft-fonts build input (Inter and friends, embedded at build time)
//! and, on desktop, from the system's font folders. [`layout`] turns a text node's
//! [`TextData`](figcraft_doc::TextData) into positioned glyphs, lines and decorations; the renderer
//! fills [`Glyph::path`]s and the editor uses [`TextLayout::caret`] / [`TextLayout::hit`].
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

mod breaks;
pub mod color;
pub mod display;
#[cfg(target_arch = "wasm32")]
mod embedded;
pub mod fontdb;
mod layout;
mod onpath;

pub use breaks::{backspace_step, caret_step, chars_before, grapheme_step, keep_all_matches_css};
pub use color::{ColorBitmap, ColorInk, ColorLayer};
pub use fontdb::{
    Axis, CRAFT_FONTS, Coords, EMOJI_FAMILIES, Face, FaceIdentity, FontDb, LocalFont, NamedInstance, Rescan, StandIn, add_local_fonts, axis_label,
    clear_stand_ins, db, face_identity, face_with_char, family_names, family_style_weights, family_styles, find_face, has_family,
    has_unread_browser_fonts, installed_families, installed_fonts_known, load_font_bytes, load_local_font, local_only, no_coords,
    opt_out_of_system_fonts, rescan_system_fonts, restore_stand_in, scan_system_fonts, scan_system_fonts_on_demand, set_stand_in, stand_in_family,
    stand_in_key, system_fonts_scanned, take_wanted_local_fonts, user_stand_in, user_stand_ins, variable_families,
};
pub use layout::{Decoration, Glyph, Line, TextLayout, layout};
pub use onpath::OnPath;

use figcraft_doc::color::{ImageRendition, Paint, PaintKind};
use figcraft_doc::{Node, NodeKind, TextAlignV, TextAutoResize};

/// One cached layout: the exact text and box it was made for.
struct Cached {
    text: figcraft_doc::TextData,
    w: Option<u64>,
    h: Option<u64>,
    layout: std::sync::Arc<TextLayout>,
    /// See [`weight`].
    bytes: usize,
}

impl Cached {
    fn is_for(&self, t: &figcraft_doc::TextData, w: Option<u64>, h: Option<u64>) -> bool {
        self.w == w && self.h == h && self.text == *t
    }
}

/// One part of the layout cache: layouts by a cheap fingerprint; entries are confirmed with
/// `TextData`'s full equality.
#[derive(Default)]
struct Shard {
    buckets: std::collections::HashMap<u64, Vec<Cached>>,
    /// The fingerprint of each entry, so any of them can be picked.
    keys: Vec<u64>,
    bytes: usize,
}

/// Entries per fingerprint (texts that compare unequal to themselves, e.g. NaN sizes, can't pile up).
const BUCKET_MAX: usize = 8;
/// Parts of the cache, each with its own lock. Every render thread asks for every text it bounds or
/// draws, and a single lock had them wait for one another.
const SHARDS: usize = 16;
/// About how many bytes the layouts take together, wherever they are: a page of tens of thousands of
/// distinct texts, or of a few dozen articles, stays cached while it renders, pans and zooms.
/// ([`weight`] is an estimate: a full cache was measured at 250 to 300 MB.) Less in the browser,
/// whose 32-bit memory holds 4 GB at most and never gives back what it grew to.
const LAYOUT_CACHE_BYTES: usize = if cfg!(target_pointer_width = "32") { 64 << 20 } else { 256 << 20 };
/// Texts of this many bytes have the last part to themselves. Room is made in the fullest part, so
/// the layouts each edit of a long text leaves behind go before the page's labels.
const LONG_TEXT: usize = 4 << 10;

impl Shard {
    fn get(&self, key: u64, t: &figcraft_doc::TextData, w: Option<u64>, h: Option<u64>) -> Option<&std::sync::Arc<TextLayout>> {
        self.buckets.get(&key)?.iter().find(|c| c.is_for(t, w, h)).map(|c| &c.layout)
    }

    fn insert(&mut self, key: u64, entry: Cached) {
        if self.buckets.get(&key).is_some_and(|b| b.len() >= BUCKET_MAX)
            && let Some(at) = self.keys.iter().position(|k| *k == key)
        {
            self.evict(at);
        }
        self.bytes = self.bytes.saturating_add(entry.bytes);
        self.keys.push(key);
        // Room for one: a bucket seldom has another, and an entry is large.
        self.buckets.entry(key).or_insert_with(|| Vec::with_capacity(1)).push(entry);
    }

    /// Take out the oldest entry with the fingerprint `keys[at]`.
    fn evict(&mut self, at: usize) -> Option<Cached> {
        if at >= self.keys.len() {
            return None;
        }
        let key = self.keys.swap_remove(at);
        let std::collections::hash_map::Entry::Occupied(mut bucket) = self.buckets.entry(key) else { return None };
        let entry = bucket.get_mut().remove(0);
        if bucket.get().is_empty() {
            bucket.remove();
        }
        self.bytes = self.bytes.saturating_sub(entry.bytes);
        Some(entry)
    }
}

/// How many bytes a list has room for.
fn heap<T>(v: &Vec<T>) -> usize {
    v.capacity() * size_of::<T>()
}

/// About how many bytes a cached layout and its text take.
fn weight(t: &figcraft_doc::TextData, l: &TextLayout) -> usize {
    use std::collections::BTreeMap;
    // A node has room for 11 settings and is at least half full.
    fn map<T>(m: &BTreeMap<String, T>) -> usize {
        m.len().div_ceil(6) * (11 * size_of::<(String, T)>() + 128) + m.keys().map(String::len).sum::<usize>()
    }
    fn paint(p: &Paint) -> usize {
        match &p.kind {
            PaintKind::Gradient(g) => heap(&g.stops),
            PaintKind::Image(i) => {
                let rendition = i.rendition.as_ref().map_or(0, |r| size_of::<ImageRendition>() + r.original.len() + r.image.len());
                i.image.len() + i.alt.len() + rendition
            }
            PaintKind::Solid { .. } | PaintKind::Pattern(_) => 0,
        }
    }
    fn paints(f: &Option<Vec<Paint>>) -> usize {
        f.as_ref().map_or(0, |f| heap(f) + f.iter().map(paint).sum::<usize>())
    }
    fn mention(m: &figcraft_doc::Mention) -> usize {
        size_of::<figcraft_doc::Mention>() + m.name.len() + m.font_style.len() + paints(&m.fills) + map(&m.variations)
    }
    fn style(s: &figcraft_doc::TextStyle) -> usize {
        let names = s.font_family.len() + s.font_style.len() + s.link.as_ref().map_or(0, String::len) + s.style_id.as_ref().map_or(0, String::len);
        // Rough: 64 bytes for how its decoration looks.
        64 + names + paints(&s.fills) + s.mention.as_deref().map_or(0, mention) + map(&s.variations)
    }
    let styles = std::iter::once(&t.style).chain(t.runs.iter().map(|r| &r.style)).chain(&l.styles).map(style).sum::<usize>();
    let text = t.characters.len() + heap(&t.runs) + heap(&t.paragraphs) + map(&t.features);
    let breaks = t.saved_breaks.as_ref().map_or(0, |b| heap(&b.starts));
    let path = t.path.as_ref().map_or(0, |p| p.d.len()) + l.on_path.as_ref().map_or(0, OnPath::heap_bytes);
    // And an entry's place in the maps. (The faces are the font list's.)
    let entry = size_of::<Cached>() + size_of::<TextLayout>() + 128;
    entry + text + styles + breaks + path + heap(&l.glyphs) + heap(&l.lines) + heap(&l.decorations) + heap(&l.styles)
}

#[derive(Default)]
struct Part {
    shard: std::sync::RwLock<Shard>,
    /// The shard's `bytes`, read without its lock to find the fullest part.
    bytes: std::sync::atomic::AtomicUsize,
}

impl Part {
    fn read(&self) -> std::sync::RwLockReadGuard<'_, Shard> {
        self.shard.read().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn write(&self) -> std::sync::RwLockWriteGuard<'_, Shard> {
        self.shard.write().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn change<R>(&self, f: impl FnOnce(&mut Shard) -> R) -> R {
        let mut shard = self.write();
        let r = f(&mut shard);
        self.bytes.store(shard.bytes, std::sync::atomic::Ordering::Relaxed);
        r
    }

    fn bytes(&self) -> usize {
        self.bytes.load(std::sync::atomic::Ordering::Relaxed)
    }
}

#[derive(Default)]
struct LayoutCache([Part; SHARDS]);

impl LayoutCache {
    /// The part a text belongs to.
    fn part(&self, key: u64, t: &figcraft_doc::TextData) -> &Part {
        // The high bits: `make_room` picks what to drop by the low ones.
        &self.0[if t.characters.len() >= LONG_TEXT { SHARDS - 1 } else { (key >> 32) as usize % (SHARDS - 1) }]
    }

    /// Drop layouts until one of `bytes` bytes fits in `limit`, or none is left: it is kept even when
    /// it alone doesn't fit, or a very long text would be laid out again for each frame. (Threads
    /// adding at the same moment may go over by what they add, until the next one makes room.)
    fn make_room(&self, key: u64, bytes: usize, limit: usize) {
        while self.0.iter().map(Part::bytes).fold(bytes, usize::saturating_add) > limit
            && let Some(fullest) = self.0.iter().filter(|p| p.bytes() > 0).max_by_key(|p| p.bytes())
        {
            // Any entry (fingerprints are evenly spread), not the least recently used: a render asks
            // for a page's texts in the same order each time, so on a page over the limit the least
            // recently used is the one needed next, and every text would be laid out again.
            let dropped = fullest.change(|s| s.evict((key % s.keys.len().max(1) as u64) as usize));
            // Freed here, once the lock is.
            drop(dropped);
        }
    }

    /// See [`store_layout`]: keeps the layout within `limit`.
    fn store(
        &self,
        key: u64,
        t: &figcraft_doc::TextData,
        (w, h): (Option<u64>, Option<u64>),
        l: &std::sync::Arc<TextLayout>,
        started: u64,
        limit: usize,
    ) {
        // Not when the fonts changed since, nor when another thread laid it out meanwhile.
        let wanted = |s: &Shard| layout_generation() == started && s.get(key, t, w, h).is_none();
        let part = self.part(key, t);
        // Asked before room is made, or others would go for one that isn't kept.
        if !wanted(&part.read()) {
            return;
        }
        let entry = Cached { text: t.clone(), w, h, layout: l.clone(), bytes: weight(t, l) };
        self.make_room(key, entry.bytes, limit);
        part.change(|s| {
            // Again, now that nothing can change in between.
            if wanted(s) {
                s.insert(key, entry);
            }
        });
    }
}

fn layout_cache() -> &'static LayoutCache {
    static C: std::sync::OnceLock<LayoutCache> = std::sync::OnceLock::new();
    C.get_or_init(Default::default)
}

static LAYOUT_GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Forget cached layouts (after fonts were added). Bumps [`layout_generation`].
pub fn clear_layout_cache() {
    let parts = &layout_cache().0;
    let mut shards: Vec<_> = parts.iter().map(Part::write).collect();
    let old: Vec<Shard> = shards.iter_mut().map(|s| std::mem::take(&mut **s)).collect();
    parts.iter().for_each(|p| p.bytes.store(0, std::sync::atomic::Ordering::Relaxed));
    // Bumped under every lock, so a layout begun with the old fonts can't be stored after the clear.
    LAYOUT_GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    // Freed once the renders can go on.
    drop(shards);
    drop(old);
}

/// Changes whenever text may lay out differently than before (fonts were added), so renders kept
/// from before are stale.
pub fn layout_generation() -> u64 {
    LAYOUT_GENERATION.load(std::sync::atomic::Ordering::Relaxed)
}

/// The parts of a text that usually tell texts apart, hashed cheaply (no formatting).
fn fingerprint(t: &figcraft_doc::TextData, w: Option<u64>, h: Option<u64>) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hs = std::collections::hash_map::DefaultHasher::new();
    t.characters.hash(&mut hs);
    t.style.font_family.hash(&mut hs);
    t.style.font_style.hash(&mut hs);
    t.style.font_size.to_bits().hash(&mut hs);
    t.runs.len().hash(&mut hs);
    (w, h).hash(&mut hs);
    hs.finish()
}

/// Layout with a process-wide cache keyed by the text content/style and box size.
pub fn layout_cached(t: &figcraft_doc::TextData, w: Option<f64>, h: Option<f64>) -> std::sync::Arc<TextLayout> {
    let (wb, hb) = (w.map(f64::to_bits), h.map(f64::to_bits));
    let key = fingerprint(t, wb, hb);
    let started = {
        let c = layout_cache().part(key, t).read();
        if let Some(l) = c.get(key, t, wb, hb) {
            return l.clone();
        }
        layout_generation()
    };
    let mut l = layout(t, w, h);
    // Up to half of the glyphs' allocation is room to grow, which a kept layout never does. Moved
    // rather than shrunk in place, which would leave a hole after each short text.
    let mut glyphs = Vec::with_capacity(l.glyphs.len());
    glyphs.append(&mut l.glyphs);
    l.glyphs = glyphs;
    store_layout(key, t, (wb, hb), std::sync::Arc::new(l), started)
}

/// Cache a layout begun in generation `started`, unless the fonts changed since (it may use the
/// old ones); returns it either way.
fn store_layout(
    key: u64,
    t: &figcraft_doc::TextData,
    (wb, hb): (Option<u64>, Option<u64>),
    l: std::sync::Arc<TextLayout>,
    started: u64,
) -> std::sync::Arc<TextLayout> {
    layout_cache().store(key, t, (wb, hb), &l, started, LAYOUT_CACHE_BYTES);
    l
}

/// Lay out a text node at its current box, returning the (shared, cached) layout and the vertical
/// offset that applies its vertical alignment.
pub fn layout_node(n: &Node) -> Option<(std::sync::Arc<TextLayout>, f64)> {
    let NodeKind::Text(t) = &n.kind else { return None };
    // Text on a path has no box: one line per paragraph, placed by its path.
    if t.path.is_some() {
        return Some((layout_cached(t, None, None), 0.0));
    }
    let l = layout_cached(t, Some(n.width), Some(n.height));
    let dy = match (t.auto_resize, t.align_v) {
        (TextAutoResize::WidthAndHeight | TextAutoResize::Height, _) => 0.0,
        (_, TextAlignV::Top) => 0.0,
        (_, TextAlignV::Middle) => (n.height - l.height) / 2.0,
        (_, TextAlignV::Bottom) => n.height - l.height,
    };
    Some((l, dy))
}

/// The box size a text node should have after its content or style changed, per its resize mode:
/// the size its file saved while the text is as saved ([`TextData::saved_size_for`]).
pub fn auto_size(n: &Node) -> Option<(f64, f64)> {
    let NodeKind::Text(t) = &n.kind else { return None };
    if t.path.is_some() {
        return None;
    }
    if let Some(saved) = t.saved_size_for(n.width) {
        return Some(saved);
    }
    match t.auto_resize {
        TextAutoResize::WidthAndHeight => {
            let l = layout_cached(t, None, None);
            Some((l.width.ceil().max(1.0), l.height.max(1.0)))
        }
        TextAutoResize::Height => {
            let l = layout_cached(t, Some(n.width), None);
            Some((n.width, l.height.max(1.0)))
        }
        TextAutoResize::None | TextAutoResize::Truncate => None,
    }
}

#[cfg(test)]
mod behaviour_tests;
#[cfg(test)]
mod cache_tests;
#[cfg(test)]
mod cjk_fallback_tests;
#[cfg(test)]
mod layout_dedupe_tests;
#[cfg(test)]
mod line_separator_tests;
#[cfg(test)]
mod list_tests;
#[cfg(test)]
mod metrics_tests;
#[cfg(test)]
mod onpath_tests;
#[cfg(test)]
mod rtl_list_tests;
#[cfg(test)]
mod saved_breaks_tests;
#[cfg(test)]
mod soft_hyphen_tests;
#[cfg(test)]
mod tail_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod vietnamese_tests;
