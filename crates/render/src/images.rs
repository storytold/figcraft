//! Decoded image cache (content hash + filters + colour profile + largest side → premultiplied
//! pixmap). Images are converted from their own colour profile (see [`crate::image_profile`]; sRGB
//! when they have none) into the document's space, once per image and profile.
//!
//! The canvas draws a large image shown smaller than its pixels from a copy scaled down to one of
//! [`DISPLAY_SIDES`] (see [`shown`]), so several of them stay decoded within the cache's budget
//! (#1483); exports draw from the image itself ([`get`]). Wherever an image shows at half its
//! pixels or fewer, it is drawn from a copy averaged down to under twice that size ([`filtered`]),
//! so fine detail blends instead of aliasing into moiré (#2664).
//!
//! Animated GIFs keep their original bytes like any image; their first frame is the image
//! everywhere (canvas, exports). The presenter plays them: [`frame_at`] decodes every frame on
//! first use (capped by [`MAX_FRAMES`] and [`MAX_ANIMATION_BYTES`]) and picks the one due.
//!
//! Videos are kept the same way (see [`figcraft_format::video`]): their first frame is the image
//! everywhere, and the presenter plays them, decoding one frame at a time ([`frame_at`]).

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};

use craft_image_codecs::{ChannelLayout, SampleType};
use figcraft_color::{ColorProfile, ImageFilters, ImagePaint, PaintKind};
use figcraft_doc::{Document, ImageData, NodeId};
use figcraft_format::video::{Clip, Player};
use tiny_skia::Pixmap;

use crate::image_stats::{self, Step};

/// Changes to downloaded originals invalidate retained canvas frames.
pub fn generation() -> u64 {
    figcraft_assets::cache::generation()
}

/// Cache identity includes the authenticated file scope for deferred data. A paint's arbitrary
/// image name must never let another document reuse pixels from a private cached image.
pub fn cache_key(_hash: &str, data: Option<&ImageData>) -> String {
    match data {
        Some(image) => match image.remote_reference() {
            Some(asset) => format!("remote:{}:{}", asset.scope, asset.sha256),
            None => format!("resident:{}", image.reference().sha256),
        },
        None => "missing".into(),
    }
}

/// Exports and destructive rasterisation wait for required resources; canvas drawing never
/// waits for the network. Pattern sources may lie outside the exported subtree.
pub fn require_for_nodes(doc: &Document, ids: &[NodeId]) -> Result<figcraft_assets::RequiredImages, String> {
    let mut stack = ids.to_vec();
    let mut visited = std::collections::BTreeSet::new();
    let mut images = std::collections::BTreeSet::new();
    while let Some(id) = stack.pop() {
        if !visited.insert(id) {
            continue;
        }
        let Some(node) = doc.node(id) else { continue };
        if !node.visible || node.opacity <= 0.0 {
            continue;
        }
        // Boolean children supply geometry only; their own paints are not rendered.
        if !matches!(node.kind, figcraft_doc::NodeKind::BooleanOp { .. }) {
            stack.extend(node.children.iter().copied());
        }
        let mut paints: Vec<_> = node.strokes.iter().collect();
        match &node.kind {
            figcraft_doc::NodeKind::Vector { network }
                if network.regions.iter().any(|region| region.fills.is_some() || region.paint_space.is_some()) =>
            {
                // Match canvas/PDF/SVG: explicit region paints replace the node's fills;
                // only regions without paints fall back to those node fills.
                paints.extend(network.regions.iter().flat_map(|region| region.fills.as_deref().unwrap_or(&node.fills)));
            }
            _ => paints.extend(&node.fills),
        }
        if let figcraft_doc::NodeKind::Text(text) = &node.kind {
            paints.extend(text.style.fills.iter().flatten());
            for run in &text.runs {
                paints.extend(run.style.fills.iter().flatten());
            }
        }
        for paint in paints.into_iter().filter(|paint| paint.visible && paint.opacity > 0.0) {
            match &paint.kind {
                PaintKind::Pattern(pattern) => stack.push(NodeId(pattern.source)),
                PaintKind::Image(image) => {
                    images.insert(doc.rendered_image(image).0.to_owned());
                }
                _ => {}
            }
        }
    }
    let guard = figcraft_assets::required_images();
    for key in images {
        if let Some(image) = doc.images.get(&key)
            && let Some(asset) = image.remote_reference()
        {
            guard.retain(asset.clone()).map_err(|e| format!("image {key}: {e}"))?;
        }
    }
    Ok(guard)
}
/// Use the same visibility cut as render_beneath, including ancestor fills.
pub fn require_backdrop(doc: &Document, ids: &[NodeId], page: &[NodeId]) -> Result<Option<figcraft_assets::RequiredImages>, String> {
    if page.is_empty()
        || !ids.iter().flat_map(|id| doc.subtree(*id)).filter_map(|id| doc.node(id)).any(|n| n.visible && crate::backdrop::has_effects(n))
    {
        return Ok(None);
    }
    let Some(first) = ids.first() else { return Ok(None) };
    let mut beneath = doc.clone();
    crate::backdrop::hide_above(&mut beneath, *first, page);
    require_for_nodes(&beneath, page).map(Some)
}
mod design_adjustments;

/// Image, filters, colour profile and the largest side it was decoded at.
pub(crate) type Key = (String, [u32; 8], ColorProfile, u32);

/// The largest side of a decoded image: larger images are scaled down to fit.
const MAX_SIDE: u32 = 16_384;
/// The most bytes one image's decoding may allocate: the image crate's own default limit (a
/// larger image is refused from its header).
const MAX_DECODED_BYTES: u64 = 512 << 20;
/// The most bytes of pixels each decoded-image cache holds (one image larger than this is held
/// alone).
pub(crate) const MAX_CACHED_BYTES: u64 = 512 << 20;
/// The most entries each decoded-image cache holds. The byte budget is what bounds it: this only
/// keeps finding the least recently used entry cheap. A page of a large file shows a few hundred
/// images at once, each at a size or two, and a cap below that drops images the same render
/// needs again (the next band asks for them), so they were decoded again at every zoom.
const MAX_CACHED_IMAGES: usize = 4096;
/// The largest sides of the copies the canvas draws larger images from while they show smaller
/// (device pixels): two 16 000 × 10 000 images take 640 MB each in full, past the cache's budget
/// together, and 42 MB each at 4096 (168 MB at 8192).
pub const DISPLAY_SIDES: [u32; 6] = [256, 512, 1024, 2048, 4096, 8192];

/// Decoded pixmaps by image, filters and profile, holding at most a byte budget of pixels: adding
/// one past the budget (or past [`MAX_CACHED_IMAGES`]) drops the least recently used first, so
/// the images on screen stay while they fit.
pub(crate) trait PixelBytes {
    fn pixel_bytes(&self) -> usize;
}
impl PixelBytes for Pixmap {
    fn pixel_bytes(&self) -> usize {
        self.data().len()
    }
}
pub(crate) struct PixmapCache<P = Pixmap> {
    /// Each pixmap and when it was last used.
    map: HashMap<Key, (Arc<P>, u64)>,
    /// The entries averaged down from a larger copy ([`Reuse::AnyLarger`]): not what decoding at
    /// their side gives, so exact requests pass them by.
    approx: HashSet<Key>,
    bytes: u64,
    tick: u64,
}

impl<P> Default for PixmapCache<P> {
    fn default() -> Self {
        Self { map: HashMap::new(), approx: HashSet::new(), bytes: 0, tick: 0 }
    }
}

impl<P: PixelBytes> PixmapCache<P> {
    /// [`Self::get`], passing by an approximate entry unless `from` allows it.
    fn get_for(&mut self, key: &Key, from: Reuse) -> Option<Arc<P>> {
        if from == Reuse::Full && self.approx.contains(key) {
            return None;
        }
        self.get(key)
    }

    pub(crate) fn get(&mut self, key: &Key) -> Option<Arc<P>> {
        self.tick += 1;
        let tick = self.tick;
        self.map.get_mut(key).map(|(p, used)| {
            *used = tick;
            p.clone()
        })
    }

    /// Add `p` under `key`, keeping the cache within `max_bytes` (or holding `p` alone).
    pub(crate) fn insert(&mut self, key: Key, p: Arc<P>, max_bytes: u64) {
        let size = p.pixel_bytes() as u64;
        self.remove(&key);
        while self.bytes.saturating_add(size) > max_bytes || self.map.len() >= MAX_CACHED_IMAGES {
            let Some(oldest) = self.map.iter().min_by_key(|(_, (_, used))| *used).map(|(k, _)| k.clone()) else { break };
            self.remove(&oldest);
        }
        self.tick += 1;
        self.map.insert(key, (p, self.tick));
        self.bytes = self.bytes.saturating_add(size);
    }

    /// [`Self::insert`] within [`MAX_CACHED_BYTES`], marking `p` approximate when made for `from`
    /// [`Reuse::AnyLarger`] (the canvas).
    fn insert_for(&mut self, key: Key, p: Arc<P>, from: Reuse) {
        self.insert(key.clone(), p, MAX_CACHED_BYTES);
        if from == Reuse::AnyLarger {
            self.approx.insert(key);
        }
    }

    fn clear_downloaded(&mut self) {
        let keys: Vec<_> = self.map.keys().filter(|key| key.0.starts_with("remote:")).cloned().collect();
        for key in keys {
            self.remove(&key);
        }
    }

    fn remove(&mut self, key: &Key) {
        self.approx.remove(key);
        if let Some((p, _)) = self.map.remove(key) {
            self.bytes = self.bytes.saturating_sub(p.pixel_bytes() as u64);
        }
    }
}

impl PixmapCache {
    /// The smallest pixmap held of `key`'s image, filters and profile at a larger side than
    /// `key`'s that is the image decoded at `full` and scaled to that side (so its proportions
    /// are the ones a decode gives), that is at least `want` each way and that `from` allows.
    fn covering(&mut self, key: &Key, full: (u32, u32), want: (u32, u32), from: Reuse) -> Option<Arc<Pixmap>> {
        let found = self
            .map
            .iter()
            .filter(|(k, (p, _))| {
                k.0 == key.0
                    && k.1 == key.1
                    && k.2 == key.2
                    && k.3 > key.3
                    && (from == Reuse::AnyLarger || !self.approx.contains(*k))
                    && p.width() >= want.0
                    && p.height() >= want.1
                    && thumbnail_size(full.0, full.1, k.3) == Some((p.width(), p.height()))
            })
            .min_by_key(|(_, (p, _))| u64::from(p.width()) * u64::from(p.height()))
            .map(|(k, _)| k.clone())?;
        self.get(&found)
    }

    /// The bytes of pixels held.
    #[cfg(test)]
    pub(crate) fn bytes(&self) -> u64 {
        self.bytes
    }
}

/// The sides image `hash` is decoded at in the cache (any filters and profile), smallest first.
#[cfg(test)]
pub(crate) fn cached_sides(hash: &str) -> Vec<u32> {
    let c = cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut sides: Vec<u32> = c.map.keys().filter(|k| k.0 == hash).map(|k| k.3).collect();
    sides.sort_unstable();
    sides
}

/// Empty the decoded-image caches and what is remembered of each image's opacity (timing tests).
#[cfg(test)]
pub(crate) fn clear_caches() {
    *cache().lock().unwrap() = PixmapCache::default();
    *padded_cache().lock().unwrap() = PixmapCache::default();
    *unadjusted_cache().lock().unwrap() = Unadjusted::default();
    opaque_cache().lock().unwrap().clear();
}

/// Drop every copy of image `hash` from the cache (as the budget would).
#[cfg(test)]
pub(crate) fn forget(hash: &str) {
    let mut c = cache().lock().unwrap();
    let keys: Vec<Key> = c.map.keys().filter(|k| k.0 == hash).cloned().collect();
    for k in keys {
        c.remove(&k);
    }
}

/// Drop decoded downloaded pixels and animation frames without discarding local images.
/// In-flight authorized downloads may populate them again after clearing.
pub fn clear_downloaded() {
    {
        let mut c = unadjusted_cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        c.clear_downloaded();
    }
    profile_cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner).retain(|key, _| !key.starts_with("remote:"));
    cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner).clear_downloaded();
    padded_cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner).clear_downloaded();
    anim_cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner).retain(|key, _| !key.0.starts_with("remote:"));
    players().lock().unwrap_or_else(std::sync::PoisonError::into_inner).retain(|key, _| !key.starts_with("remote:"));
}

fn cache() -> &'static Mutex<PixmapCache> {
    static C: OnceLock<Mutex<PixmapCache>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(PixmapCache::default()))
}

fn fkey(f: &ImageFilters) -> [u32; 8] {
    f.render_key()
}

/// Decode encoded image bytes into a premultiplied sRGB pixmap (scaled down to 16k per side).
pub fn decode(bytes: &[u8]) -> Option<Pixmap> {
    decode_in(bytes, ColorProfile::Srgb).map(|(p, _)| p)
}

/// Decode encoded image bytes into a premultiplied pixmap (scaled down to 16k per side): converted from the
/// image's own profile into `target` (`false`), or as sRGB when it has none (`true`: the sRGB →
/// `target` conversion is still to do).
fn decode_in(bytes: &[u8], target: ColorProfile) -> Option<(Pixmap, bool)> {
    decode_within(bytes, target, MAX_SIDE, MAX_DECODED_BYTES)
}

/// [`decode_in`] for images whose decoded pixels take at most `max_bytes` (larger ones are refused
/// from their header, before any pixels are decoded), scaled down to at most `max_side` wide and
/// tall.
pub(crate) fn decode_within(bytes: &[u8], target: ColorProfile, max_side: u32, max_bytes: u64) -> Option<(Pixmap, bool)> {
    let raw = decode_straight(bytes, target, max_side, max_bytes)?;
    Some((premultiplied_rgba(raw.w, raw.h, &raw.rgba)?, raw.srgb))
}

/// The source samples before alpha multiplication. Near transparent edges, multiplying first
/// would discard colour levels that image adjustments can make visible.
struct StraightImage {
    w: u32,
    h: u32,
    rgba: Vec<u8>,
    srgb: bool,
}

impl PixelBytes for StraightImage {
    fn pixel_bytes(&self) -> usize {
        self.rgba.len()
    }
}

impl StraightImage {
    fn paint(&self, f: &ImageFilters, profile: ColorProfile) -> Option<Pixmap> {
        let design = !f.is_identity() && !f.model.is_native();
        let mut pm = if design {
            let mut bytes = self.rgba.clone();
            let mut adjust = Adjust::new(f);
            adjust.straight_input = true;
            adjust_pixels(&mut bytes, &adjust);
            Pixmap::from_vec(bytes, tiny_skia::IntSize::from_wh(self.w, self.h)?)?
        } else {
            let mut p = premultiplied_rgba(self.w, self.h, &self.rgba)?;
            if !f.is_identity() {
                apply_filters(&mut p, f);
            }
            p
        };
        if design || self.srgb {
            ColorProfile::Srgb.conversion_to(profile).apply_pixels(pm.data_mut());
        }
        Some(pm)
    }
}

fn decode_straight(bytes: &[u8], target: ColorProfile, max_side: u32, max_bytes: u64) -> Option<StraightImage> {
    if figcraft_format::jpeg::finer_than_first(bytes) {
        return None;
    }
    if let Some(p) = figcraft_format::video::poster(bytes) {
        if p.width > MAX_SIDE || p.height > MAX_SIDE {
            return None;
        }
        let (w, h) = thumbnail_size(p.width, p.height, max_side)?;
        return Some(StraightImage { w, h, rgba: thumbnail_u8((p.width, p.height), (w, h), false, Arc::unwrap_or_clone(p.rgba))?, srgb: true });
    }
    let opts = craft_image_codecs::DecodeOptions {
        limits: craft_image_codecs::Limits::new(u32::MAX, u32::MAX, u64::MAX, max_bytes),
        keep_orientation: figcraft_format::keeps_stored_orientation(bytes),
    };
    let img = craft_image_codecs::decode_with(bytes, &opts).ok()?;
    let source = crate::image_profile::Source::from_decoded(bytes, img.icc.as_deref());
    let is_gray = source.is_gray() && img.layout().is_gray();
    let layout = if is_gray { ChannelLayout::GrayA } else { ChannelLayout::Rgba };
    let original = img.dimensions();
    let (w, h) = thumbnail_size(original.0, original.1, max_side)?;
    let pixels =
        if original != (w, h) && matches!(img.layout(), ChannelLayout::Gray | ChannelLayout::GrayA | ChannelLayout::Rgb | ChannelLayout::Rgba) {
            match img.sample_type() {
                SampleType::U16 => {
                    let thumbnail = thumbnail_u16(&img, w, h)?;
                    drop(img);
                    thumbnail.convert(layout, SampleType::U8).into_data()
                }
                SampleType::F16 | SampleType::F32 => {
                    let f32_img = (img.sample_type() == SampleType::F16).then(|| img.converted(img.layout(), SampleType::F32).into_owned());
                    let src = f32_img.as_ref().unwrap_or(&img);
                    let thumbnail = thumbnail_f32(src, w, h)?;
                    drop(f32_img);
                    drop(img);
                    thumbnail.convert(layout, SampleType::U8).into_data()
                }
                SampleType::U8 => {
                    let converted = img.converted(layout, SampleType::U8);
                    thumbnail_u8(original, (w, h), is_gray, converted.into_owned().into_data())?
                }
            }
        } else {
            let converted = img.converted(layout, SampleType::U8);
            thumbnail_u8(original, (w, h), is_gray, converted.into_owned().into_data())?
        };
    let converted = source.convert_u8(w, h, is_gray, &pixels, target);
    let srgb = converted.is_none();
    // A managed greyscale decode needs conversion to four-channel RGBA before it can be used.
    let rgba = if is_gray { converted? } else { converted.unwrap_or(pixels) };
    Some(StraightImage { w, h, rgba, srgb })
}

/// Dimensions of a nonempty, aspect-fit thumbnail within the requested side limit.
pub(crate) fn thumbnail_size(w: u32, h: u32, max_side: u32) -> Option<(u32, u32)> {
    if w == 0 || h == 0 {
        return None;
    }
    if w <= max_side && h <= max_side {
        return Some((w, h));
    }
    let ratio = (f64::from(max_side) / f64::from(w)).min(f64::from(max_side) / f64::from(h));
    let nw = (f64::from(w) * ratio).round().max(1.0) as u32;
    let nh = (f64::from(h) * ratio).round().max(1.0) as u32;
    Some((nw, nh))
}

/// Scale `pixels` in GrayA or RGBA layout.
pub(crate) fn thumbnail_u8((w, h): (u32, u32), (nw, nh): (u32, u32), is_gray: bool, pixels: Vec<u8>) -> Option<Vec<u8>> {
    if (w, h) == (nw, nh) {
        return Some(pixels);
    }
    if is_gray {
        let buf = image::ImageBuffer::<image::LumaA<u8>, _>::from_raw(w, h, pixels)?;
        Some(image::imageops::thumbnail(&buf, nw, nh).into_raw())
    } else {
        let buf = image::RgbaImage::from_raw(w, h, pixels)?;
        Some(image::imageops::thumbnail(&buf, nw, nh).into_raw())
    }
}

/// Keep the old thumbnail's floating-point box boundaries. Every axis scales down, so
/// a rounding edge case still needs at least one source sample.
fn source_span(index: u32, input: u32, ratio: f32) -> std::ops::Range<usize> {
    let offset = index as f32 * ratio;
    let start = (offset.ceil() as u32).min(input - 1);
    let end = ((offset + ratio).ceil() as u32).clamp(start + 1, input);
    start as usize..end as usize
}

/// Average native samples within each thumbnail pixel's source rectangle. Use wide sums
/// because a large reduction can overflow the image crate's U16 thumbnail accumulator.
fn thumbnail_u16(img: &craft_image_codecs::Image, nw: u32, nh: u32) -> Option<craft_image_codecs::Image> {
    let (w, h) = img.dimensions();
    let layout = img.layout();
    let channels = layout.channels();
    let pixel_bytes = channels * 2;
    let row_bytes = (w as usize).checked_mul(pixel_bytes)?;
    let output_bytes = (nw as usize).checked_mul(nh as usize)?.checked_mul(pixel_bytes)?;
    let mut data = Vec::new();
    data.try_reserve_exact(output_bytes).ok()?;
    let rows = img.data().chunks_exact(row_bytes);
    let x_ratio = w as f32 / nw as f32;
    let y_ratio = h as f32 / nh as f32;
    for y in 0..nh {
        let y_span = source_span(y, h, y_ratio);
        let band = rows.clone().skip(y_span.start).take(y_span.len());
        for x in 0..nw {
            let x_span = source_span(x, w, x_ratio);
            let bytes = x_span.start * pixel_bytes..x_span.end * pixel_bytes;
            let count = x_span.len() as u64 * y_span.len() as u64;
            let mut sums = [0_u64; 4];
            for row in band.clone() {
                for pixel in row.get(bytes.clone())?.chunks_exact(pixel_bytes) {
                    for (sum, sample) in sums.iter_mut().zip(pixel.as_chunks::<2>().0) {
                        *sum += u64::from(u16::from_ne_bytes(*sample));
                    }
                }
            }
            for sum in sums.iter().take(channels) {
                let sample = ((sum + count / 2) / count) as u16;
                data.extend_from_slice(&sample.to_ne_bytes());
            }
        }
    }
    craft_image_codecs::Image::from_raw(nw, nh, layout, SampleType::U16, data).ok()
}

/// Average native `f32` samples within each thumbnail pixel's source rectangle before
/// quantizing to 8-bit, clamping non-finite and out-of-range samples to `[0, 1]` like full-size
/// decode so `NaN` or cancelling infinities cannot poison a block.
fn thumbnail_f32(img: &craft_image_codecs::Image, nw: u32, nh: u32) -> Option<craft_image_codecs::Image> {
    let (w, h) = img.dimensions();
    let layout = img.layout();
    let channels = layout.channels();
    let pixel_bytes = channels * 4;
    let row_bytes = (w as usize).checked_mul(pixel_bytes)?;
    let output_bytes = (nw as usize).checked_mul(nh as usize)?.checked_mul(pixel_bytes)?;
    let mut data = Vec::new();
    data.try_reserve_exact(output_bytes).ok()?;
    let rows = img.data().chunks_exact(row_bytes);
    let x_ratio = w as f32 / nw as f32;
    let y_ratio = h as f32 / nh as f32;
    for y in 0..nh {
        let y_span = source_span(y, h, y_ratio);
        let band = rows.clone().skip(y_span.start).take(y_span.len());
        for x in 0..nw {
            let x_span = source_span(x, w, x_ratio);
            let bytes = x_span.start * pixel_bytes..x_span.end * pixel_bytes;
            let count = (x_span.len() * y_span.len()) as f64;
            let mut sums = [0.0_f64; 4];
            for row in band.clone() {
                for pixel in row.get(bytes.clone())?.chunks_exact(pixel_bytes) {
                    for (sum, sample) in sums.iter_mut().zip(pixel.as_chunks::<4>().0) {
                        let v = f32::from_ne_bytes(*sample);
                        *sum += if v.is_nan() { 0.0 } else { f64::from(v.clamp(0.0, 1.0)) };
                    }
                }
            }
            for sum in sums.iter().take(channels) {
                let sample = (sum / count) as f32;
                data.extend_from_slice(&sample.to_ne_bytes());
            }
        }
    }
    craft_image_codecs::Image::from_raw(nw, nh, layout, SampleType::F32, data).ok()
}

/// Per image: whether it has no transparent pixels, and the size it decodes at in full.
type Opacities = Mutex<HashMap<String, (bool, u32, u32)>>;

fn opaque_cache() -> &'static Opacities {
    static C: OnceLock<Opacities> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Whether image `hash`, decoded in full as `pm`, has no transparent pixels (filters and colour
/// profiles keep alpha). Scanned once per image.
pub(crate) fn opaque(hash: &str, pm: &Pixmap) -> bool {
    if let Some((o, ..)) = known_opaque(hash) {
        return o;
    }
    let o = pm.pixels().iter().all(|p| p.alpha() == u8::MAX);
    let mut c = opaque_cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if c.len() > 4096 {
        c.clear();
    }
    c.insert(hash.to_string(), (o, pm.width(), pm.height()));
    o
}

/// What [`opaque`] found for image `hash`, with the size it was decoded at in full, once it has
/// looked: so a caller that only needs those needn't have the image decoded in full again.
pub(crate) fn known_opaque(hash: &str) -> Option<(bool, u32, u32)> {
    opaque_cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(hash).copied()
}

/// Where an image's bytes come from, so a key another document reuses for other bytes isn't
/// taken for the same file. A content-hash key names its bytes wherever it is used.
enum Origin {
    Hash,
    Remote(String, String),
    Store(u64),
    /// Holding the `Weak` keeps the address from being reused while the entry lasts.
    Memory(std::sync::Weak<Vec<u8>>),
}

impl Origin {
    fn of(hash: &str, data: &ImageData) -> Self {
        if let Some(asset) = data.remote_reference() {
            return Origin::Remote(asset.scope, asset.sha256);
        }
        if ImageData::claims_content_hash(hash) {
            return Origin::Hash;
        }
        match (data.as_in_memory(), data.loader()) {
            (Some(b), _) => Origin::Memory(Arc::downgrade(b)),
            (None, Some(l)) => Origin::Store(l.store_id()),
            (None, None) => Origin::Hash,
        }
    }

    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Origin::Hash, Origin::Hash) => true,
            (Origin::Remote(a, x), Origin::Remote(b, y)) => a == b && x == y,
            (Origin::Store(a), Origin::Store(b)) => a == b,
            (Origin::Memory(a), Origin::Memory(b)) => a.ptr_eq(b),
            _ => false,
        }
    }
}

/// Keeps the first bytes written to it, then stops the writer.
struct Head(Vec<u8>);

impl std::io::Write for Head {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let n = buf.len().min(HEAD_BYTES - self.0.len());
        self.0.extend_from_slice(&buf[..n]);
        if self.0.len() == HEAD_BYTES { Err(std::io::ErrorKind::WriteZero.into()) } else { Ok(buf.len()) }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// How much of a file [`is_video`] reads before deciding it can't be a movie.
const HEAD_BYTES: usize = 16;

/// Whether image `hash` is a video that plays (`false` while its bytes can't be read). Cached.
/// Only the first bytes of a file that isn't a movie are read, so a lazily loaded picture isn't
/// loaded to tell.
pub fn is_video(hash: &str, data: Option<&ImageData>) -> bool {
    static C: OnceLock<Mutex<HashMap<String, (Origin, bool)>>> = OnceLock::new();
    let c = C.get_or_init(|| Mutex::new(HashMap::new()));
    let Some(data) = data else { return false };
    let remote = data.remote_reference();
    let resident = remote.as_ref().map(figcraft_assets::cache::peek);
    if matches!(resident, Some(None)) {
        return false;
    }
    let origin = Origin::of(hash, data);
    if let Some((o, v)) = c.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(hash)
        && o.same(&origin)
    {
        return *v;
    }
    let mut head = Head(Vec::with_capacity(HEAD_BYTES));
    let read = match resident.as_ref().and_then(Option::as_ref) {
        Some(bytes) => std::io::Write::write_all(&mut head, bytes).map(|()| true),
        None => data.stream_to(&mut head),
    };
    let v = if figcraft_format::video::looks_like_movie(&head.0) {
        let Some(bytes) = resident.as_ref().and_then(Option::as_ref).cloned().or_else(|| data.bytes()) else { return false };
        figcraft_format::video::size(&bytes).is_some()
    } else if head.0.len() == HEAD_BYTES || matches!(read, Ok(true)) {
        false
    } else {
        // Unreadable for now: not cached, so it is asked again once the bytes load.
        return false;
    };
    let mut c = c.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if c.len() > 4096 {
        c.clear();
    }
    c.insert(hash.to_string(), (origin, v));
    v
}

/// Whether image `hash` can show other pixels than its first frame: a video, or a GIF (which can
/// animate). `true` while its first bytes can't be read. Only those bytes are read.
pub(crate) fn may_move(hash: &str, data: Option<&ImageData>) -> bool {
    let Some(d) = data else { return true };
    if let Some(asset) = d.remote_reference() {
        return figcraft_assets::cache::peek(&asset)
            .is_some_and(|bytes| bytes.starts_with(b"GIF8") || figcraft_format::video::looks_like_movie(&bytes));
    }
    if is_video(hash, data) {
        return true;
    }
    let mut head = Head(Vec::with_capacity(HEAD_BYTES));
    let read = d.stream_to(&mut head);
    let whole = head.0.len() == HEAD_BYTES || matches!(read, Ok(true));
    !whole || head.0.starts_with(b"GIF8")
}

fn profile_cache() -> &'static Mutex<HashMap<String, Option<String>>> {
    static C: OnceLock<Mutex<HashMap<String, Option<String>>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The name of image `hash`'s own colour profile (empty for an unnamed one); `None` when unknown,
/// and it's taken as sRGB. Cached.
pub fn profile_name(hash: &str, data: Option<&ImageData>) -> Option<String> {
    let identity = cache_key(hash, data);
    if let Some(n) = profile_cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(&identity) {
        return n.clone();
    }
    let bytes = data?.display_bytes()?;
    let name = crate::image_profile::Source::of(&bytes).name;
    let mut c = profile_cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if c.len() > 256 {
        c.clear();
    }
    c.insert(identity, name.clone());
    name
}

/// Straight RGBA8 → a premultiplied pixmap (max 16k per side).
fn premultiplied_rgba(w: u32, h: u32, rgba: &[u8]) -> Option<Pixmap> {
    if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE {
        return None;
    }
    let mut p = Pixmap::new(w, h)?;
    for (dst, src) in p.data_mut().as_chunks_mut::<4>().0.iter_mut().zip(rgba.chunks_exact(4)) {
        let a = u32::from(src.get(3).copied().unwrap_or(255));
        let pm = |c: u8| ((u32::from(c) * a + 127) / 255) as u8;
        dst.copy_from_slice(&[
            pm(src.first().copied().unwrap_or(0)),
            pm(src.get(1).copied().unwrap_or(0)),
            pm(src.get(2).copied().unwrap_or(0)),
            a as u8,
        ]);
    }
    Some(p)
}

/// The decoded (and filtered) image for `hash` in the colour space `profile`, cached.
pub fn get(hash: &str, data: Option<&ImageData>, filters: &ImageFilters, profile: ColorProfile) -> Option<Arc<Pixmap>> {
    get_within(hash, data, filters, profile, MAX_SIDE)
}

/// [`get`] for the canvas, where the image shows `side` device pixels on its longer side: an image
/// larger than one of [`DISPLAY_SIDES`] that holds `side` comes scaled down to that side (cached
/// apart), else as [`get`] gives it. The image's size is the one `data` records (none: the image).
/// Either is halved further while at least twice `side` ([`filtered_side`]). A copy may be
/// averaged down from a larger copy already decoded ([`Reuse::AnyLarger`]).
pub fn shown(hash: &str, data: Option<&ImageData>, filters: &ImageFilters, profile: ColorProfile, side: f64) -> Option<Arc<Pixmap>> {
    let long = data.map_or(0, |d| d.width.max(d.height));
    get_from(hash, data, filters, profile, filtered_side(long, display_side(long, side), side), Reuse::AnyLarger)
}

/// [`get`] for an image showing `side` device pixels on its longer side: scaled down (cached apart)
/// while it is at least twice that long ([`filtered_side`]), else the image itself.
pub fn filtered(hash: &str, data: Option<&ImageData>, filters: &ImageFilters, profile: ColorProfile, side: f64) -> Option<Arc<Pixmap>> {
    get_within(hash, data, filters, profile, filtered_side(data.map_or(0, |d| d.width.max(d.height)), MAX_SIDE, side))
}

/// The largest side to decode an image `long` pixels on its longer side at, decoded at most
/// `max_side` long, to show `side` device pixels long: halved while at least twice `side`, so it is
/// never sampled at half its size or less (each pixel an average of the pixels it covers, not a few
/// samples of them, which turns fine detail into moiré); else `max_side`.
pub(crate) fn filtered_side(long: u32, max_side: u32, side: f64) -> u32 {
    let start = long.min(max_side);
    let mut s = start;
    while s > 1 && f64::from(s) >= 2.0 * side {
        s = s.div_ceil(2);
    }
    if s < start { s } else { max_side }
}

/// The largest side to decode an image `long` pixels on its longer side at, to show `side` device
/// pixels long: the smallest of [`DISPLAY_SIDES`] that holds `side` and is smaller than the image,
/// else the image's own ([`MAX_SIDE`]).
pub(crate) fn display_side(long: u32, side: f64) -> u32 {
    DISPLAY_SIDES.into_iter().find(|s| f64::from(*s) >= side && *s < long).unwrap_or(MAX_SIDE)
}

/// Which copies already decoded a new copy may be averaged down from instead of decoding.
#[derive(Clone, Copy, PartialEq)]
enum Reuse {
    /// The image decoded in full only: the copy is then the one decoding gives, pixel for pixel.
    Full,
    /// Any larger copy (the canvas): averaged twice, fine detail lands a little differently on the
    /// pixels than averaged once, but showing an image at a new, smaller size doesn't decode it.
    AnyLarger,
}

/// `key`'s copy of image `data` averaged down from a larger copy in the cache (the same filters
/// and profile) that `from` allows. The copy's size is the one decoding gives: the image's full
/// decoded size scaled to `key`'s side.
fn from_larger(key: &Key, data: Option<&ImageData>, from: Reuse) -> Option<Pixmap> {
    let d = data?;
    let full = thumbnail_size(d.width, d.height, MAX_SIDE)?;
    let want = thumbnail_size(full.0, full.1, key.3)?;
    let at_least = if from == Reuse::Full { full } else { want };
    let larger = cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner).covering(key, full, at_least, from)?;
    let pixels = if (larger.width(), larger.height()) == want {
        larger.data().to_vec()
    } else {
        let source = image::ImageBuffer::<image::Rgba<u8>, &[u8]>::from_raw(larger.width(), larger.height(), larger.data())?;
        image::imageops::thumbnail(&source, want.0, want.1).into_raw()
    };
    Pixmap::from_vec(pixels, tiny_skia::IntSize::from_wh(want.0, want.1)?)
}

/// [`get`] scaled down to at most `max_side` wide and tall, exactly as decoding gives it.
fn get_within(hash: &str, data: Option<&ImageData>, filters: &ImageFilters, profile: ColorProfile, max_side: u32) -> Option<Arc<Pixmap>> {
    get_from(hash, data, filters, profile, max_side, Reuse::Full)
}

/// [`get_within`], made from the copies `from` allows when the cache has one.
fn get_from(hash: &str, data: Option<&ImageData>, filters: &ImageFilters, profile: ColorProfile, max_side: u32, from: Reuse) -> Option<Arc<Pixmap>> {
    let key = (cache_key(hash, data), fkey(filters), profile, max_side);
    if let Some(p) = cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner).get_for(&key, from) {
        return Some(p);
    }
    if let Some(p) = image_stats::time(Step::FromLarger, || from_larger(&key, data, from)) {
        let p = Arc::new(p);
        cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert_for(key, p.clone(), from);
        return Some(p);
    }
    // Each step of an adjustment being dragged is a new set of filters, and decoding the image
    // again at every step lagged (#3330): the image is decoded once and kept unadjusted, and each
    // step adjusts a copy of it, then averages it down, exactly as decoding it would.
    // The source model operates on the image's sRGB components independent of document primaries.
    let design = !filters.model.is_native() && !filters.is_identity();
    let decode_profile = if design { ColorProfile::Srgb } else { profile };
    if !filters.is_identity()
        && let Some(base) = unadjusted(hash, data, decode_profile)
    {
        let _adjusting = OneAtATime::begin(adjusting(), &key);
        if let Some(p) = cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner).get_for(&key, from) {
            return Some(p);
        }
        let p = image_stats::time(Step::Finish, || base.paint(filters, profile))?;
        let p = Arc::new(image_stats::time(Step::Shrink, || shrink(p, max_side))?);
        cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(key, p.clone(), MAX_CACHED_BYTES);
        return Some(p);
    }
    let bytes = data?.display_bytes()?;
    let raw = image_stats::time(Step::Decode, || decode_straight(&bytes, decode_profile, MAX_SIDE, MAX_DECODED_BYTES))?;
    image_stats::decoded(hash);
    // Images with their own profile are in `profile` already (sRGB → sRGB is the identity).
    let p = image_stats::time(Step::Finish, || raw.paint(filters, profile))?;
    drop(raw);
    // A copy averages the finished pixels, as drawing the image smaller does: adjustments clamp,
    // and premultiplied colour keeps transparent pixels from darkening their neighbours.
    let p = Arc::new(image_stats::time(Step::Shrink, || shrink(p, max_side))?);
    cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(key, p.clone(), MAX_CACHED_BYTES);
    Some(p)
}

/// The most bytes of pixels the unadjusted decodes ([`unadjusted`]) take together: an image whose
/// decode takes more is decoded again for each set of filters instead.
const MAX_UNADJUSTED_BYTES: u64 = 256 << 20;

/// Bounded cache of unassociated source pixels. The processed pixmap cache holds only
/// premultiplied output. Both use the same LRU and byte accounting.
type Unadjusted = PixmapCache<StraightImage>;

fn unadjusted_cache() -> &'static Mutex<Unadjusted> {
    static C: OnceLock<Mutex<Unadjusted>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(Unadjusted::default()))
}

/// Image `hash` decoded in full in `profile` but not adjusted yet, and whether its sRGB →
/// `profile` conversion is still to do: decoded once, by one thread while others wait for it, then
/// cached. `None` when its decode would take more than [`MAX_UNADJUSTED_BYTES`].
fn unadjusted(hash: &str, data: Option<&ImageData>, profile: ColorProfile) -> Option<Arc<StraightImage>> {
    let d = data?;
    let (w, h) = thumbnail_size(d.width, d.height, MAX_SIDE)?;
    if u64::from(w) * u64::from(h) * 4 > MAX_UNADJUSTED_BYTES {
        return None;
    }
    let key = (cache_key(hash, data), fkey(&ImageFilters::default()), profile, MAX_SIDE);
    let cached = || unadjusted_cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(&key);
    if let Some(found) = cached() {
        return Some(found);
    }
    let _decoding = OneAtATime::begin(decoding(), &key);
    if let Some(found) = cached() {
        return Some(found);
    }
    let bytes = d.display_bytes()?;
    let raw = image_stats::time(Step::Decode, || apart(|| decode_straight(&bytes, profile, MAX_SIDE, MAX_DECODED_BYTES)))??;
    image_stats::decoded(hash);
    let p = Arc::new(raw);
    unadjusted_cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(key, p.clone(), MAX_UNADJUSTED_BYTES);
    Some(p)
}

/// `f` on a thread of its own (`None` when it can't start or `f` panics). A decode may run rayon
/// jobs, and a band of a render waiting on rayon jobs runs other bands' work meanwhile, which
/// could wait for this very decode ([`OneAtATime`]). Rayon's own pool, which the thread started
/// here waits on, never asks for an image.
fn apart<T: Send>(f: impl FnOnce() -> T + Send) -> Option<T> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::thread::scope(|s| match std::thread::Builder::new().name("figcraft-decode".into()).spawn_scoped(s, f) {
            Ok(t) => t.join().ok(),
            Err(e) => {
                log::warn!("image decode: a thread didn't start: {e}");
                None
            }
        })
    }
    #[cfg(target_arch = "wasm32")]
    {
        Some(f())
    }
}

/// The unadjusted decodes being made ([`unadjusted`]).
fn decoding() -> &'static Mutex<HashSet<Key>> {
    static D: OnceLock<Mutex<HashSet<Key>>> = OnceLock::new();
    D.get_or_init(|| Mutex::new(HashSet::new()))
}

/// The adjusted copies being made from an unadjusted decode ([`get_from`]).
fn adjusting() -> &'static Mutex<HashSet<Key>> {
    static A: OnceLock<Mutex<HashSet<Key>>> = OnceLock::new();
    A.get_or_init(|| Mutex::new(HashSet::new()))
}

/// Work on a key that one thread does at a time, while this lives: the bands of a render that
/// draw the same image ask for it at once, and the others wait for this one's result instead of
/// each doing it too. Whoever holds a key waits for no other and runs no rayon jobs on its own
/// thread (adjusting uses threads of its own, decoding goes [`apart`]), so waiting can't close a
/// circle.
struct OneAtATime(&'static Mutex<HashSet<Key>>, Key);

impl OneAtATime {
    /// Wait while another thread works on `key` in `busy`, then mark it as this one's.
    fn begin(busy: &'static Mutex<HashSet<Key>>, key: &Key) -> Self {
        loop {
            if busy.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(key.clone()) {
                return Self(busy, key.clone());
            }
            // The browser draws on one thread: nothing else holds a key there.
            #[cfg(not(target_arch = "wasm32"))]
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
}

impl Drop for OneAtATime {
    fn drop(&mut self) {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&self.1);
    }
}

/// The size to place `pm`, image `data` or a copy of it, as: the size `data` records when `pm` is
/// that size decoded and scaled to `pm`'s longer side as [`get_within`] does (each side of a copy
/// rounds apart, so its own proportions are off by up to a pixel), else `pm`'s own.
pub(crate) fn source_size(data: Option<&ImageData>, pm: &Pixmap) -> (f64, f64) {
    let own = (pm.width(), pm.height());
    let made = |(w, h)| thumbnail_size(w, h, MAX_SIDE).and_then(|(w, h)| thumbnail_size(w, h, own.0.max(own.1)));
    let (w, h) = data.map(|d| (d.width, d.height)).filter(|&size| made(size) == Some(own)).unwrap_or(own);
    (f64::from(w), f64::from(h))
}

/// `p` averaged down to at most `max_side` wide and tall.
fn shrink(p: Pixmap, max_side: u32) -> Option<Pixmap> {
    let (w, h) = (p.width(), p.height());
    let (nw, nh) = thumbnail_size(w, h, max_side)?;
    Pixmap::from_vec(thumbnail_u8((w, h), (nw, nh), false, p.take())?, tiny_skia::IntSize::from_wh(nw, nh)?)
}

/// The filters, then the conversion into the document's colour space.
fn finish(p: &mut Pixmap, filters: &ImageFilters, profile: ColorProfile) {
    if !filters.is_identity() {
        apply_filters(p, filters);
    }
    ColorProfile::Srgb.conversion_to(profile).apply_pixels(p.data_mut());
}

/// The most frames of an animated GIF that play.
pub const MAX_FRAMES: usize = 500;
/// The most decoded bytes an animated GIF's frames take (frames past it don't play).
pub const MAX_ANIMATION_BYTES: u64 = 128 << 20;
/// The most decoded bytes the cached animations take together.
const MAX_CACHED_ANIMATION_BYTES: u64 = 256 << 20;

/// An animated GIF's frames (whole, composited), filtered and in one colour space.
pub struct Animation {
    frames: Vec<Arc<Pixmap>>,
    /// When each frame ends, in seconds from the start of a loop.
    ends: Vec<f64>,
}

impl Animation {
    /// The frame showing `t` seconds in (the animation loops) and the seconds until the next one.
    pub fn at(&self, t: f64) -> (usize, f64) {
        let total = self.ends.last().copied().unwrap_or(0.0);
        if !t.is_finite() || t <= 0.0 || total <= 0.0 {
            return (0, self.ends.first().copied().unwrap_or(f64::INFINITY));
        }
        let t = t.rem_euclid(total);
        let i = self.ends.partition_point(|e| *e <= t).min(self.ends.len().saturating_sub(1));
        (i, self.ends.get(i).map_or(f64::INFINITY, |e| e - t))
    }

    pub fn len(&self) -> usize {
        self.frames.len()
    }

    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    fn bytes(&self) -> u64 {
        self.frames.iter().map(|f| f.data().len() as u64).sum()
    }
}

/// A GIF frame's delay in seconds. Delays under 20 ms play as 100 ms, as browsers do (many GIFs
/// say 0 and mean "the default").
pub fn frame_secs(numer: u32, denom: u32) -> f64 {
    let ms = if denom == 0 { 0.0 } else { f64::from(numer) / f64::from(denom) };
    if ms < 20.0 { 0.1 } else { ms / 1000.0 }
}

/// Every frame of an animated GIF with its delay; `None` for other images, stills and GIFs too
/// big for one frame within [`MAX_ANIMATION_BYTES`]. A damaged frame ends the animation there.
/// shortcut: GIFs always loop (their repeat count is ignored); read it if a one-shot GIF matters.
pub fn decode_frames(bytes: &[u8]) -> Option<Vec<(Pixmap, f64)>> {
    let mut limits = craft_gif::frames::FrameLimits::default();
    limits.max_frames = MAX_FRAMES;
    limits.max_bytes = MAX_ANIMATION_BYTES;
    limits.max_canvas_bytes = MAX_ANIMATION_BYTES;
    let anim = craft_gif::frames::read_frames(bytes, &limits).ok()?;
    if anim.frames.len() <= 1 || anim.width > MAX_SIDE || anim.height > MAX_SIDE {
        return None;
    }
    let mut out = Vec::with_capacity(anim.frames.len());
    for f in anim.frames {
        let pm = premultiplied_rgba(anim.width, anim.height, &f.rgba)?;
        out.push((pm, frame_secs(f.delay_ms, 1)));
    }
    Some(out)
}

type AnimKey = (String, [u32; 8], ColorProfile);
type AnimCache = HashMap<AnimKey, Option<Arc<Animation>>>;

fn anim_cache() -> &'static Mutex<AnimCache> {
    static C: OnceLock<Mutex<AnimCache>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The animated GIF `hash`'s frames for `filters` and `profile`, decoded on first use and cached;
/// `None` for anything that doesn't move.
pub fn animation(hash: &str, data: Option<&ImageData>, filters: &ImageFilters, profile: ColorProfile) -> Option<Arc<Animation>> {
    let key = (cache_key(hash, data), fkey(filters), profile);
    if let Some(a) = anim_cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(&key) {
        return a.clone();
    }
    let d = data?;
    let bytes = match d.remote_reference() {
        Some(asset) => figcraft_assets::cache::peek(&asset)?,
        None => d.bytes()?,
    };
    let a = decode_frames(&bytes).map(|frames| {
        let mut end = 0.0;
        let (frames, ends) = frames
            .into_iter()
            .map(|(mut p, secs)| {
                finish(&mut p, filters, profile);
                end += secs;
                (Arc::new(p), end)
            })
            .unzip();
        Arc::new(Animation { frames, ends })
    });
    let mut c = anim_cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let held: u64 = c.values().flatten().map(|a| a.bytes()).sum();
    if held + a.as_ref().map_or(0, |a| a.bytes()) > MAX_CACHED_ANIMATION_BYTES || c.len() > 256 {
        c.clear();
    }
    c.insert(key, a.clone());
    a
}

/// The most videos the presenter keeps decoding at once (each holds its decoder's pictures).
const MAX_PLAYERS: usize = 8;

type Players = HashMap<String, Option<Arc<Mutex<Player>>>>;

fn players() -> &'static Mutex<Players> {
    static C: OnceLock<Mutex<Players>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The player of video `hash`, made on first use; `None` for anything that isn't a video.
fn player(hash: &str, data: Option<&ImageData>) -> Option<Arc<Mutex<Player>>> {
    let identity = cache_key(hash, data);
    if let Some(p) = players().lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(&identity) {
        return p.clone();
    }
    let p = data?.display_bytes().and_then(Clip::open).and_then(Player::new).map(|p| Arc::new(Mutex::new(p)));
    let mut c = players().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if c.values().flatten().count() >= MAX_PLAYERS || c.len() > 256 {
        c.clear();
    }
    c.insert(identity, p.clone());
    p
}

/// Video `hash`'s length and the seconds each frame shows; `None` for anything that isn't a video.
pub fn video_timing(hash: &str, data: Option<&ImageData>) -> Option<(f64, f64)> {
    let p = player(hash, data)?;
    let (total, frame) = p.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clip().timing();
    (total > 0.0 && frame > 0.0).then_some((total, frame))
}

/// Seconds into video fill `img` at the presenter's clock `t`, and whether it plays on from there:
/// where its playhead has it, else from the start when it plays by itself; one that doesn't loop
/// holds its last frame past its end. `None` for anything that isn't a video.
pub fn video_at(img: &ImagePaint, data: Option<&ImageData>, t: f64) -> Option<(f64, bool)> {
    let (total, frame) = video_timing(&img.image, data)?;
    let v = &img.video;
    let (at, playing) = match v.playhead {
        Some(p) => (p.time(t), p.playing),
        None => (if v.autoplay { t } else { 0.0 }, v.autoplay),
    };
    let at = if at.is_finite() { at.max(0.0) } else { 0.0 };
    Some(if !v.looping && at >= total { (total - frame / 2.0, false) } else { (at, playing) })
}

/// Which frame of video `hash` shows `t` seconds in (it loops), and the seconds until the next.
fn video_clock(hash: &str, data: Option<&ImageData>, t: f64) -> Option<(usize, f64)> {
    let (total, frame) = video_timing(hash, data)?;
    let into = if t.is_finite() && t > 0.0 { t.rem_euclid(total) } else { 0.0 };
    let i = (into / frame).floor();
    Some((i as usize, (i + 1.0) * frame - into))
}

/// The frame a video shows `t` seconds in, when that isn't its first frame (the still image every
/// other path draws).
fn video_frame(hash: &str, data: Option<&ImageData>, filters: &ImageFilters, profile: ColorProfile, t: f64) -> Option<Arc<Pixmap>> {
    if video_clock(hash, data, t)?.0 == 0 {
        return None;
    }
    let picture = player(hash, data)?.lock().unwrap_or_else(std::sync::PoisonError::into_inner).frame_at(t)?;
    let mut p = premultiplied_rgba(picture.width, picture.height, &picture.rgba)?;
    finish(&mut p, filters, profile);
    Some(Arc::new(p))
}

/// The frame an animated GIF or a video shows `t` seconds in, when that isn't its first frame (the
/// still image every other path draws).
pub fn frame_at(hash: &str, data: Option<&ImageData>, filters: &ImageFilters, profile: ColorProfile, t: f64) -> Option<Arc<Pixmap>> {
    if t.is_nan() || t <= 0.0 {
        return None;
    }
    if player(hash, data).is_some() {
        return video_frame(hash, data, filters, profile, t);
    }
    let a = animation(hash, data, filters, profile)?;
    match a.at(t).0 {
        0 => None,
        i => a.frames.get(i).cloned(),
    }
}

/// Where the animated GIFs and videos in `root`'s visible fills and strokes are `t` seconds in: a number for
/// the frames they show (a cache key) and the seconds until one of them changes. `None` when
/// nothing there moves.
/// shortcut: text runs with their own image fills aren't looked at; add them if anyone animates text.
pub fn animation_clock(doc: &Document, root: NodeId, t: f64) -> Option<(u64, f64)> {
    let mut clock: Option<(u64, f64)> = None;
    for n in doc.subtree(root).into_iter().filter_map(|id| doc.node(id)).filter(|n| n.visible) {
        for p in n.fills.iter().chain(&n.strokes).filter(|p| p.visible) {
            let PaintKind::Image(img) = &p.kind else { continue };
            let data = doc.images.get(&img.image);
            let moving = match video_at(img, data, t) {
                // A video held still keeps its frame: nothing to wake up for.
                Some((at, playing)) => video_clock(&img.image, data, at).map(|(i, next)| (i, if playing { next } else { f64::INFINITY })),
                None => animation(&img.image, data, &img.filters, doc.color_profile).map(|a| a.at(t)),
            };
            if let Some((i, next)) = moving {
                let (key, soonest) = clock.unwrap_or((0, f64::INFINITY));
                clock = Some((key.wrapping_mul(31).wrapping_add(i as u64 + 1), soonest.min(next)));
            }
        }
    }
    clock
}

/// How sharply exposure's soft limit bends towards white.
const EXPOSURE_KNEE: f64 = 3.5;

/// `x` (0–1) through exposure's curve at `gain`: undone from the soft limit `u / (1 + u^k)^(1/k)`,
/// scaled, and limited again, so white stays white and nothing clips.
fn exposure_curve(x: f64, gain: f64) -> f64 {
    let k = EXPOSURE_KNEE;
    let y = x.clamp(0.0, 0.999_999);
    let u = gain * y / (1.0 - y.powf(k)).powf(1.0 / k);
    u / (1.0 + u.powf(k)).powf(1.0 / k)
}

/// Exposure `e` (-1–1)'s gain: 2^(2e).
fn exposure_gain(e: f32) -> f64 {
    2f64.powf(f64::from(e.clamp(-1.0, 1.0)) * 2.0)
}

/// Exposure `e` (-1–1) on an sRGB colour (0–1 channels), as the reference tool's renders measure
/// it: each cube-rooted OKLab cone response (equal for grey, so grey stays grey) through
/// [`exposure_curve`] at a gain of 2^(2e); brightened colours fade towards white. Computed in
/// full: [`apply_filters`] reads the curve from samples of it ([`ExposureCurve`]).
#[cfg(test)]
pub(crate) fn exposed(rgb: [f32; 3], e: f32) -> [f32; 3] {
    let gain = exposure_gain(e);
    figcraft_color::srgb_from_oklab_cones(figcraft_color::oklab_cones(rgb).map(|c| exposure_curve(c, gain)))
}

/// The steps [`ExposureCurve`] samples exposure's curve in, from 0 to 1.
const EXPOSURE_STEPS: usize = 4096;

/// Exposure's curve at one gain ([`exposure_curve`]), sampled in [`EXPOSURE_STEPS`] steps and read
/// between them in a straight line: the curve costs four powers a channel, and a slider being
/// dragged adjusts a copy of a megapixel or more at each step. The curve is smooth and ends in a
/// straight line at white, so the samples stay far within one level of 8-bit colour of it.
struct ExposureCurve(Vec<f64>);

impl ExposureCurve {
    fn new(e: f32) -> Self {
        let gain = exposure_gain(e);
        Self((0..=EXPOSURE_STEPS).map(|i| exposure_curve(i as f64 / EXPOSURE_STEPS as f64, gain)).collect())
    }

    /// The curve at `x` (clamped to 0–1, as the curve clamps it).
    fn at(&self, x: f64) -> f64 {
        let t = x.clamp(0.0, 1.0) * EXPOSURE_STEPS as f64;
        let i = (t as usize).min(EXPOSURE_STEPS - 1);
        let (a, b) = (self.0.get(i).copied().unwrap_or(0.0), self.0.get(i + 1).copied().unwrap_or(1.0));
        a + (b - a) * (t - i as f64)
    }

    /// Exposure on an sRGB colour (0–1 channels), as [`exposed`] computes it.
    fn apply(&self, rgb: [f32; 3]) -> [f32; 3] {
        figcraft_color::srgb_from_oklab_cones(figcraft_color::oklab_cones(rgb).map(|c| self.at(c)))
    }
}

/// Image adjustments (exposure, and approximations of contrast, saturation, temperature, tint,
/// highlights and shadows) on a premultiplied pixmap.
///
/// Each pixel's result depends on its own value alone, and an image repeats its colours (flat
/// areas, UI art, screenshots), while exposure costs a few dozen powers per pixel: so a larger
/// image looks each pixel up in a table of the colours it has met first ([`MEMO_SLOTS`] of
/// them, by a hash of the premultiplied pixel), and computes only the ones it hasn't. A photo
/// meets few colours twice: on desktop a large image is adjusted in parallel runs of
/// [`PIXELS_PER_JOB`] pixels or more, each with its own table. The results are the same either way.
/// The runs are threads of their own, not rayon jobs: a band of a canvas render adjusts them while
/// other bands wait for its copy ([`OneAtATime`]), and waiting on rayon jobs runs other bands' work
/// meanwhile, which could wait for this copy in turn.
pub fn apply_filters(p: &mut Pixmap, f: &ImageFilters) {
    adjust_pixels(p.data_mut(), &Adjust::new(f));
}

fn adjust_pixels(rgba: &mut [u8], adjust: &Adjust) {
    let pixels = rgba.as_chunks_mut::<4>().0;
    #[cfg(not(target_arch = "wasm32"))]
    {
        let jobs = std::thread::available_parallelism().map_or(1, usize::from).min(pixels.len() / PIXELS_PER_JOB);
        if jobs > 1 {
            // The runs left: each thread, this one too, takes the next until none is left, so
            // threads that can't start leave theirs to the others.
            let parts = Mutex::new(pixels.chunks_mut(PIXELS_PER_JOB).collect::<Vec<_>>());
            let next = || parts.lock().unwrap_or_else(std::sync::PoisonError::into_inner).pop();
            let work = || {
                while let Some(part) = next() {
                    adjust.run(part);
                }
            };
            std::thread::scope(|s| {
                for _ in 1..jobs {
                    if let Err(e) = std::thread::Builder::new().name("figcraft-adjust".into()).spawn_scoped(s, work) {
                        log::warn!("image adjustments: a thread didn't start: {e}");
                        break;
                    }
                }
                work();
            });
            return;
        }
    }
    adjust.run(pixels);
}

/// `p` adjusted pixel by pixel, without [`apply_filters`]'s table.
#[cfg(test)]
pub(crate) fn adjusted_one_by_one(p: &Pixmap, f: &ImageFilters) -> Pixmap {
    let adjust = Adjust::new(f);
    let mut out = p.clone();
    for px in out.data_mut().as_chunks_mut::<4>().0 {
        if let Some(rgb) = adjust.pixel(*px) {
            px[..3].copy_from_slice(&rgb);
        }
    }
    out
}

/// Bits of [`apply_filters`]'s table of the colours met: 64K slots, half a megabyte.
const MEMO_BITS: u32 = 16;
const MEMO_SLOTS: usize = 1 << MEMO_BITS;
/// Images with fewer pixels than this are adjusted without the table (setting it up costs more).
const MEMO_MIN_PIXELS: usize = 1 << 16;
/// The pixels each parallel job of [`apply_filters`] adjusts: as few as still fill a table, so
/// the copy the canvas shows (a megapixel or two) keeps every core busy.
#[cfg(not(target_arch = "wasm32"))]
const PIXELS_PER_JOB: usize = MEMO_MIN_PIXELS;

/// [`apply_filters`]'s adjustments, worked out for one set of filters.
struct Adjust {
    design: Option<design_adjustments::DesignAdjustments>,
    straight_input: bool,
    /// `None` without exposure.
    exposure: Option<ExposureCurve>,
    contrast: f32,
    sat: f32,
    temp: f32,
    tint: f32,
    hi: f32,
    sh: f32,
}

impl Adjust {
    fn new(f: &ImageFilters) -> Self {
        Self {
            straight_input: false,
            design: (!f.model.is_native()).then(|| {
                design_adjustments::DesignAdjustments::new(
                    [f.exposure, f.archive_contrast(), f.saturation, f.temperature, -f.tint, f.highlights, f.shadows].map(f64::from),
                )
            }),
            exposure: (f.model.is_native() && f.exposure != 0.0).then(|| ExposureCurve::new(f.exposure)),
            contrast: 1.0 + f.contrast.clamp(-1.0, 1.0),
            sat: 1.0 + f.saturation.clamp(-1.0, 1.0),
            temp: f.temperature.clamp(-1.0, 1.0) * 0.15,
            tint: f.tint.clamp(-1.0, 1.0) * 0.15,
            hi: f.highlights.clamp(-1.0, 1.0) * 0.3,
            sh: f.shadows.clamp(-1.0, 1.0) * 0.3,
        }
    }

    /// Adjust `pixels` in place, through the table of colours met when there are enough of them.
    fn run(&self, pixels: &mut [[u8; 4]]) {
        if pixels.len() < MEMO_MIN_PIXELS {
            for px in pixels {
                if let Some(rgb) = self.pixel(*px) {
                    px[..3].copy_from_slice(&rgb);
                }
            }
            return;
        }
        // Each slot holds a pixel (32 bits) and its result (24 bits); `EMPTY` can't be one.
        const EMPTY: u64 = u64::MAX;
        let mut memo = vec![EMPTY; MEMO_SLOTS];
        for px in pixels {
            let key = u32::from_le_bytes(*px);
            let slot = (key.wrapping_mul(0x9E37_79B1) >> (32 - MEMO_BITS)) as usize;
            let Some(entry) = memo.get_mut(slot) else { continue };
            if *entry != EMPTY && (*entry >> 24) as u32 == key {
                px[..3].copy_from_slice(&entry.to_le_bytes()[..3]);
                continue;
            }
            if let Some(rgb) = self.pixel(*px) {
                *entry = u64::from(key) << 24 | u64::from(rgb[0]) | u64::from(rgb[1]) << 8 | u64::from(rgb[2]) << 16;
                px[..3].copy_from_slice(&rgb);
            }
        }
    }

    /// The adjusted premultiplied colour of premultiplied pixel `px`; `None` for a transparent
    /// one (left as it is).
    fn pixel(&self, px: [u8; 4]) -> Option<[u8; 3]> {
        if let Some(model) = &self.design {
            if self.straight_input {
                return Some(model.straight_pixel(px));
            }
            return model.pixel(px);
        }
        let a = f32::from(px[3]) / 255.0;
        if a <= 0.0 {
            return None;
        }
        let un = |i: usize| f32::from(px[i]) / 255.0 / a;
        let (mut r, mut g, mut b) = (un(0), un(1), un(2));
        if let Some(curve) = &self.exposure {
            [r, g, b] = curve.apply([r, g, b]);
        }
        r = (r - 0.5) * self.contrast + 0.5;
        g = (g - 0.5) * self.contrast + 0.5;
        b = (b - 0.5) * self.contrast + 0.5;
        let l = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        r = l + (r - l) * self.sat;
        g = l + (g - l) * self.sat;
        b = l + (b - l) * self.sat;
        r += self.temp;
        b -= self.temp;
        g += self.tint;
        let l = (0.2126 * r + 0.7152 * g + 0.0722 * b).clamp(0.0, 1.0);
        let adj = self.hi * l * l + self.sh * (1.0 - l) * (1.0 - l);
        r += adj;
        g += adj;
        b += adj;
        let q = |c: f32| (c.clamp(0.0, 1.0) * a * 255.0).round() as u8;
        Some([q(r), q(g), q(b)])
    }
}

/// Read an image's pixel size without keeping the decode.
pub fn dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    craft_image_codecs::probe_size(bytes).ok()
}

/// `pm` with a transparent 1-pixel border.
pub fn pad(pm: &Pixmap) -> Option<Pixmap> {
    let mut out = Pixmap::new(pm.width() + 2, pm.height() + 2)?;
    out.draw_pixmap(1, 1, pm.as_ref(), &tiny_skia::PixmapPaint::default(), tiny_skia::Transform::identity(), None);
    Some(out)
}

fn padded_cache() -> &'static Mutex<PixmapCache> {
    static C: OnceLock<Mutex<PixmapCache>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(PixmapCache::default()))
}

/// `pm` with a transparent 1-pixel border (cached; a smaller copy of the image apart). For the
/// canvas (`preview`), `pm` may be a copy [`shown`] averaged from a larger one: an export passes
/// by what the canvas padded and pads its own exact copy.
pub fn padded(hash: &str, filters: &ImageFilters, profile: ColorProfile, pm: &Pixmap, preview: bool) -> Option<Arc<Pixmap>> {
    let key = (hash.to_string(), fkey(filters), profile, pm.width().max(pm.height()));
    let from = if preview { Reuse::AnyLarger } else { Reuse::Full };
    if let Some(p) = padded_cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner).get_for(&key, from) {
        return Some(p);
    }
    let out = Arc::new(pad(pm)?);
    padded_cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert_for(key, out.clone(), from);
    Some(out)
}

/// A bounded static PNG proxy in sRGB, kept separate from originals.
pub fn make_preview(bytes: &[u8], side: u32) -> Result<Vec<u8>, String> {
    if !(64..=1024).contains(&side) || !side.is_power_of_two() {
        return Err("invalid preview size".into());
    }
    // Animated media keeps the original playback path.
    if bytes.starts_with(b"GIF8") || figcraft_format::video::looks_like_movie(bytes) {
        return Err("animated image previews use the original".into());
    }
    let (p, _) = decode_within(bytes, ColorProfile::Srgb, MAX_SIDE, 128 << 20).ok_or("image cannot be decoded for a preview")?;
    let p = shrink(p, side).ok_or("image preview cannot be resized")?;
    crate::encode_png(&p)
}

/// A disposable screen-sized level for a remote image. Originals remain authoritative.
pub fn get_sized(hash: &str, data: Option<&ImageData>, filters: &ImageFilters, profile: ColorProfile, side: u32) -> Option<Arc<Pixmap>> {
    let data = data?;
    let side = side.clamp(64, MAX_SIDE).next_power_of_two();
    let remote = data.remote_reference();
    // A ready original supersedes its proxy, with adjustments applied before averaging.
    if side >= data.width.max(data.height)
        || remote.is_none()
        || remote.as_ref().is_some_and(|asset| figcraft_assets::cache::peek(asset).is_some())
        || side > 1024
    {
        return get_within(hash, Some(data), filters, profile, side).or_else(|| lower_level(hash, data, filters, profile, side));
    }
    let key = (format!("{}:level:{side}", cache_key(hash, Some(data))), fkey(filters), profile, side);
    if let Some(p) = cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(&key) {
        return Some(p);
    }
    let request = figcraft_assets::preview::Request { asset: remote?, side: side as u16 };
    let bytes = match figcraft_assets::preview::resolve(&request) {
        figcraft_assets::preview::Display::Ready(bytes) => bytes,
        figcraft_assets::preview::Display::Pending => return lower_level(hash, data, filters, profile, side),
        figcraft_assets::preview::Display::Unsupported => {
            return get_within(hash, Some(data), filters, profile, side).or_else(|| lower_level(hash, data, filters, profile, side));
        }
    };
    let (mut p, srgb) = decode_within(&bytes, profile, side.min(MAX_SIDE), MAX_DECODED_BYTES)?;
    finish(&mut p, filters, if srgb { profile } else { ColorProfile::Srgb });
    let p = Arc::new(shrink(p, side)?);
    cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(key, p.clone(), MAX_CACHED_BYTES);
    Some(p)
}

fn lower_level(hash: &str, data: &ImageData, filters: &ImageFilters, profile: ColorProfile, wanted: u32) -> Option<Arc<Pixmap>> {
    let identity = cache_key(hash, Some(data));
    let mut c = cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    for side in [8192, 4096, 2048, 1024, 512, 256, 128, 64] {
        if side < wanted
            && let Some(p) = c.get(&(format!("{identity}:level:{side}"), fkey(filters), profile, side))
        {
            return Some(p);
        }
    }
    None
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod downloaded_cache_tests {
    use super::*;
    #[test]
    fn review_clearing_downloaded_pixels_keeps_local_images_and_byte_accounting() {
        let mut cache = PixmapCache::default();
        let remote = ("remote:test:clear".into(), [0; 8], ColorProfile::default(), 1);
        let local = ("resident:test:clear".into(), [0; 8], ColorProfile::default(), 1);
        let pix = Arc::new(Pixmap::new(1, 1).unwrap());
        cache.insert(remote.clone(), pix.clone(), 100);
        cache.insert(local.clone(), pix, 100);
        assert_eq!(cache.bytes(), 8);
        cache.clear_downloaded();
        assert_eq!(cache.bytes(), 4);
        assert!(cache.get(&remote).is_none());
        assert!(cache.get(&local).is_some());
    }

    #[test]
    fn a_resident_original_draws_while_its_preview_is_pending() {
        let mut p = Pixmap::new(512, 512).unwrap();
        p.fill(tiny_skia::Color::from_rgba8(201, 37, 113, 255));
        let png = crate::encode_png(&p).unwrap();
        let mut asset = figcraft_assets::AssetRef::of(&png);
        asset.scope = "c3".repeat(32);
        figcraft_assets::cache::store(&asset, &png).unwrap();
        // The preview server never answers: every request stays pending.
        let loader: Arc<figcraft_assets::preview::Loader> = Arc::new(|_| true);
        figcraft_assets::preview::register(&asset.scope, &loader);
        let data = ImageData::remote(asset, 512, 512);
        let shown = get_sized("resident-original-pending-preview", Some(&data), &ImageFilters::default(), ColorProfile::default(), 128).unwrap();
        assert_eq!((shown.width(), shown.height()), (128, 128));
        let px = shown.pixel(64, 64).unwrap();
        assert_eq!((px.red(), px.green(), px.blue()), (201, 37, 113));
    }
    #[test]
    fn a_ready_original_replaces_even_a_completed_filtered_proxy() {
        let mut pixels = Pixmap::new(512, 512).unwrap();
        for (i, p) in pixels.data_mut().chunks_exact_mut(4).enumerate() {
            let v = if i % 2 == 0 { 0 } else { 255 };
            p.copy_from_slice(&[v, v, v, 255]);
        }
        let original = crate::encode_png(&pixels).unwrap();
        let mut asset = figcraft_assets::AssetRef::of(&original);
        asset.scope = "c4".repeat(32);
        let request = figcraft_assets::preview::Request { asset: asset.clone(), side: 128 };
        figcraft_assets::preview::store(&request, Arc::new(make_preview(&original, 128).unwrap())).unwrap();
        let data = ImageData::remote(asset.clone(), 512, 512);
        let filters = ImageFilters { exposure: 0.75, ..Default::default() };
        let mut doc = Document::new("proxy padding");
        doc.images.insert("proxy-to-original".into(), data.clone());
        let mut paint = figcraft_color::Paint::image("proxy-to-original", figcraft_color::ImageScaleMode::Fit);
        if let PaintKind::Image(img) = &mut paint.kind {
            img.filters = filters.clone();
        }
        let padded_fit = || {
            let Some(crate::paint::Prepared::Pattern { pixmap, .. }) = crate::paint::prepare_at(&paint, 128.0, 96.0, 1.0, &doc, (0.0, 0.0), true)
            else {
                panic!("expected image")
            };
            pixmap
        };
        let proxy_fit = padded_fit();
        let before = get_sized("proxy-to-original", Some(&data), &filters, ColorProfile::Srgb, 128).unwrap();
        figcraft_assets::cache::store(&asset, &original).unwrap();
        let after = get_sized("proxy-to-original", Some(&data), &filters, ColorProfile::Srgb, 128).unwrap();
        let expected = get_within("proxy-to-original", Some(&data), &filters, ColorProfile::Srgb, 128).unwrap();
        let original_fit = padded_fit();
        assert_ne!(proxy_fit.data(), original_fit.data());
        assert_eq!(original_fit.data(), pad(&expected).unwrap().data());
        assert_eq!(after.data(), expected.data(), "the ready original must use main's adjustment-before-resampling path");
        assert_ne!(before.data(), after.data(), "a completed proxy must not mask the ready original");
    }

    #[test]
    fn animated_gifs_keep_the_original_instead_of_a_still_proxy() {
        let mut bytes = Vec::new();
        {
            let mut gif = image::codecs::gif::GifEncoder::new(&mut bytes);
            for color in [[255, 0, 0, 255], [0, 255, 0, 255]] {
                gif.encode_frame(image::Frame::new(image::RgbaImage::from_pixel(2, 2, image::Rgba(color)))).unwrap();
            }
        }
        assert!(make_preview(&bytes, 128).is_err(), "a still proxy would suppress the original animation");
    }
}
