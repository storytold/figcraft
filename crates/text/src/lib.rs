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

use figcraft_doc::{Node, NodeKind, TextAlignV, TextAutoResize};

/// One cached layout: the exact text and box it was made for.
struct Cached {
    text: figcraft_doc::TextData,
    w: Option<u64>,
    h: Option<u64>,
    layout: std::sync::Arc<TextLayout>,
    /// About what this entry holds (the text, its runs and the layout).
    bytes: usize,
}

fn storage<T>(items: &Vec<T>) -> usize {
    items.capacity().saturating_mul(std::mem::size_of::<T>())
}

fn map_storage<T>(items: &std::collections::BTreeMap<String, T>) -> usize {
    // Include room for the tree node links and unused slots.
    items.keys().fold(0usize, |n, key| n.saturating_add(96).saturating_add(key.capacity()))
}

fn paint_storage(paints: &Vec<figcraft_doc::color::Paint>) -> usize {
    use figcraft_doc::color::PaintKind;
    paints.iter().fold(storage(paints), |n, paint| {
        n.saturating_add(match &paint.kind {
            PaintKind::Gradient(g) => storage(&g.stops),
            PaintKind::Image(i) => {
                let rendition = i.rendition.as_deref().map_or(0, |r| std::mem::size_of_val(r) + r.image.capacity() + r.original.capacity());
                i.image.capacity() + i.alt.capacity() + rendition
            }
            _ => 0,
        })
    })
}

fn style_storage(s: &figcraft_doc::TextStyle) -> usize {
    let mention = s.mention.as_deref().map_or(0, |m| {
        std::mem::size_of_val(m)
            + m.name.capacity()
            + m.font_style.capacity()
            + map_storage(&m.variations)
            + m.fills.as_ref().map_or(0, paint_storage)
    });
    mention
        .saturating_add(s.font_family.capacity())
        .saturating_add(s.font_style.capacity())
        .saturating_add(s.link.as_ref().map_or(0, String::capacity))
        .saturating_add(s.style_id.as_ref().map_or(0, String::capacity))
        .saturating_add(s.decoration_look.as_deref().map_or(0, std::mem::size_of_val))
        .saturating_add(map_storage(&s.variations))
        .saturating_add(s.fills.as_ref().map_or(0, paint_storage))
}

/// Estimate owned storage on both sides of the cache entry. Font faces are shared.
fn cost(t: &figcraft_doc::TextData, l: &TextLayout) -> usize {
    let base = [
        std::mem::size_of::<Cached>(),
        std::mem::size_of_val(l),
        t.characters.capacity(),
        storage(&t.runs),
        storage(&t.paragraphs),
        map_storage(&t.features),
        t.path.as_deref().map_or(0, |p| std::mem::size_of_val(p) + p.d.capacity()),
        t.saved_breaks.as_deref().map_or(0, |b| std::mem::size_of_val(b) + storage(&b.starts)),
        t.saved_size.as_deref().map_or(0, std::mem::size_of_val),
        storage(&l.glyphs),
        l.on_path.as_ref().map_or(0, OnPath::heap_bytes),
        storage(&l.lines),
        storage(&l.decorations),
        storage(&l.styles),
    ];
    let styles = std::iter::once(&t.style).chain(t.runs.iter().map(|r| &r.style)).chain(&l.styles);
    // Glyphs in one run can share the same coordinate array.
    let mut seen = std::collections::HashSet::new();
    let coords = l
        .glyphs
        .iter()
        .filter(|g| seen.insert(g.coords.as_ptr()))
        .map(|g| std::mem::size_of_val(g.coords.as_ref()).saturating_add(2 * std::mem::size_of::<usize>()));
    base.into_iter().chain(styles.map(style_storage)).chain(coords).fold(0, usize::saturating_add)
}

/// Bytes the cached layouts may hold together. A layout that alone takes more isn't kept; any smaller one
/// is, and starts the cache over when it doesn't fit beside the others: many sizes of a large text,
/// changed one after another, can't pile up.
const LAYOUT_CACHE_BYTES: usize = 256 << 20;

impl Cached {
    fn is_for(&self, t: &figcraft_doc::TextData, w: Option<u64>, h: Option<u64>) -> bool {
        self.w == w && self.h == h && self.text == *t
    }
}

/// Cached layouts by a cheap fingerprint; entries are confirmed with `TextData`'s full equality.
#[derive(Default)]
struct LayoutCache {
    buckets: std::collections::HashMap<u64, Vec<Cached>>,
    len: usize,
    bytes: usize,
}

/// Layouts kept before the cache starts over (a page of distinct texts stays cached while it
/// renders, pans and zooms).
const LAYOUT_CACHE_MAX: usize = 4_096;
/// Entries per fingerprint (texts that compare unequal to themselves, e.g. NaN sizes, can't pile up).
const BUCKET_MAX: usize = 8;

fn layout_cache() -> &'static std::sync::Mutex<LayoutCache> {
    static C: std::sync::OnceLock<std::sync::Mutex<LayoutCache>> = std::sync::OnceLock::new();
    C.get_or_init(Default::default)
}

static LAYOUT_GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Forget cached layouts (after fonts were added). Bumps [`layout_generation`].
pub fn clear_layout_cache() {
    let mut c = layout_cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    *c = LayoutCache::default();
    // Bumped under the lock, so a layout begun with the old fonts can't be stored after the clear.
    LAYOUT_GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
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
        let c = layout_cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(l) = c.buckets.get(&key).and_then(|b| b.iter().find(|c| c.is_for(t, wb, hb))) {
            return l.layout.clone();
        }
        layout_generation()
    };
    store_layout(key, t, (wb, hb), std::sync::Arc::new(layout(t, w, h)), started)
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
    let bytes = cost(t, &l);
    let mut c = layout_cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if layout_generation() == started {
        c.insert(key, t, (wb, hb), &l, bytes);
    }
    l
}

impl LayoutCache {
    fn insert(
        &mut self,
        key: u64,
        t: &figcraft_doc::TextData,
        (w, h): (Option<u64>, Option<u64>),
        layout: &std::sync::Arc<TextLayout>,
        bytes: usize,
    ) {
        if bytes > LAYOUT_CACHE_BYTES {
            return;
        }
        if let Some(bucket) = self.buckets.get_mut(&key) {
            if bucket.iter().any(|c| c.is_for(t, w, h)) {
                return;
            }
            if bucket.len() >= BUCKET_MAX {
                self.bytes -= bucket.remove(0).bytes;
                self.len -= 1;
            }
        }
        if self.len >= LAYOUT_CACHE_MAX || self.bytes + bytes > LAYOUT_CACHE_BYTES {
            *self = Self::default();
        }
        self.buckets.entry(key).or_default().push(Cached { text: t.clone(), w, h, layout: layout.clone(), bytes });
        self.len += 1;
        self.bytes += bytes;
    }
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

#[cfg(test)]
#[test]
fn cached_style_cost_includes_links_and_variation_names() {
    let mut style = figcraft_doc::TextStyle::default();
    let base = style_storage(&style);
    style.link = Some("a".repeat(4096));
    style.variations.insert("b".repeat(2048), 1.0);
    assert!(style_storage(&style) >= base + 6144);
}
