//! Decoded image cache (content hash + filters + colour profile + largest side → premultiplied
//! pixmap). Images are converted from their own colour profile (see [`crate::image_profile`]; sRGB
//! when they have none) into the document's space, once per image and profile.
//!
//! The canvas draws a large image shown smaller than its pixels from a copy scaled down to one of
//! [`DISPLAY_SIDES`] (see [`shown`]), so several of them stay decoded within the cache's budget
//! (#1483); exports and every other render draw from the image itself ([`get`]).
//!
//! Animated GIFs keep their original bytes like any image; their first frame is the image
//! everywhere (canvas, exports). The presenter plays them: [`frame_at`] decodes every frame on
//! first use (capped by [`MAX_FRAMES`] and [`MAX_ANIMATION_BYTES`]) and picks the one due.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use figcraft_color::{ColorProfile, ImageFilters, PaintKind};
use figcraft_doc::{Document, ImageData, NodeId};
use tiny_skia::Pixmap;

/// Image, filters, colour profile and the largest side it was decoded at.
pub(crate) type Key = (String, [i32; 7], ColorProfile, u32);

/// Downloads invalidate retained pixels, without changing the document or its undo history.
pub fn generation() -> u64 {
    figcraft_assets::cache::generation()
}

/// Cache identity includes the authenticated file scope for deferred data. A paint's arbitrary
/// image name must never let another document reuse pixels from a private cached image.
pub fn cache_key(_hash: &str, data: Option<&ImageData>) -> String {
    match data {
        Some(image) => match &image.asset {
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
                    images.insert(image.image.clone());
                }
                _ => {}
            }
        }
    }
    for key in images {
        if let Some(image) = doc.images.get(&key)
            && image.asset.is_some()
        {
            figcraft_assets::require(&image.bytes, image.asset.as_ref()).map_err(|why| format!("image {key}: {why}"))?;
        }
    }
    Ok(figcraft_assets::required_images())
}

/// The largest image side decoded.
/// The largest side of a decoded image: larger images are scaled down to fit.
const MAX_SIDE: u32 = 16_384;
/// The most bytes one image's decoding may allocate: the image crate's own default limit (a
/// larger image is refused from its header).
const MAX_DECODED_BYTES: u64 = 512 << 20;
/// The most bytes of pixels each decoded-image cache holds (one image larger than this is held
/// alone).
pub(crate) const MAX_CACHED_BYTES: u64 = 512 << 20;
/// The most entries each decoded-image cache holds.
const MAX_CACHED_IMAGES: usize = 4096;
/// The largest sides of the copies the canvas draws larger images from while they show smaller
/// (device pixels): two 16 000 × 10 000 images take 640 MB each in full, past the cache's budget
/// together, and 42 MB each at 4096 (168 MB at 8192).
pub const DISPLAY_SIDES: [u32; 6] = [256, 512, 1024, 2048, 4096, 8192];

/// Decoded pixmaps by image, filters and profile, holding at most a byte budget of pixels: adding
/// one past the budget (or past [`MAX_CACHED_IMAGES`]) drops the least recently used first, so
/// the images on screen stay while they fit.
#[derive(Default)]
pub(crate) struct PixmapCache {
    /// Each pixmap and when it was last used.
    map: HashMap<Key, (Arc<Pixmap>, u64)>,
    bytes: u64,
    tick: u64,
}

impl PixmapCache {
    pub(crate) fn get(&mut self, key: &Key) -> Option<Arc<Pixmap>> {
        self.tick += 1;
        let tick = self.tick;
        self.map.get_mut(key).map(|(p, used)| {
            *used = tick;
            p.clone()
        })
    }

    /// Add `p` under `key`, keeping the cache within `max_bytes` (or holding `p` alone).
    pub(crate) fn insert(&mut self, key: Key, p: Arc<Pixmap>, max_bytes: u64) {
        let size = p.data().len() as u64;
        self.remove(&key);
        while self.bytes.saturating_add(size) > max_bytes || self.map.len() >= MAX_CACHED_IMAGES {
            let Some(oldest) = self.map.iter().min_by_key(|(_, (_, used))| *used).map(|(k, _)| k.clone()) else { break };
            self.remove(&oldest);
        }
        self.tick += 1;
        self.map.insert(key, (p, self.tick));
        self.bytes = self.bytes.saturating_add(size);
    }

    fn clear_downloaded(&mut self) {
        let keys: Vec<_> = self.map.keys().filter(|key| key.0.starts_with("remote:")).cloned().collect();
        for key in keys {
            self.remove(&key);
        }
    }

    fn remove(&mut self, key: &Key) {
        if let Some((p, _)) = self.map.remove(key) {
            self.bytes = self.bytes.saturating_sub(p.data().len() as u64);
        }
    }

    /// The bytes of pixels held.
    #[cfg(test)]
    pub(crate) fn bytes(&self) -> u64 {
        self.bytes
    }
}

/// Drop decoded downloaded pixels and animation frames without discarding local images.
/// In-flight authorized downloads may populate them again after clearing.
pub fn clear_downloaded() {
    cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner).clear_downloaded();
    padded_cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner).clear_downloaded();
    anim_cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner).retain(|key, _| !key.0.starts_with("remote:"));
}

/// The sides image `hash` is decoded at in the cache (any filters and profile), smallest first.
#[cfg(test)]
pub(crate) fn cached_sides(hash: &str) -> Vec<u32> {
    let c = cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut sides: Vec<u32> = c.map.keys().filter(|k| k.0 == hash).map(|k| k.3).collect();
    sides.sort_unstable();
    sides
}

fn cache() -> &'static Mutex<PixmapCache> {
    static C: OnceLock<Mutex<PixmapCache>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(PixmapCache::default()))
}

fn fkey(f: &ImageFilters) -> [i32; 7] {
    let q = |v: f32| (v * 1000.0).round() as i32;
    [q(f.exposure), q(f.contrast), q(f.saturation), q(f.temperature), q(f.tint), q(f.highlights), q(f.shadows)]
}

/// Decode encoded image bytes into a premultiplied sRGB pixmap (scaled down to 16k per side).
pub fn decode(bytes: &[u8]) -> Option<Pixmap> {
    decode_in(bytes, ColorProfile::Srgb).map(|(p, _)| p)
}

/// A display-sized PNG in sRGB, preserving alpha. Never replaces a document original.
pub fn make_preview(bytes: &[u8], side: u32) -> Result<Vec<u8>, String> {
    if !(64..=1024).contains(&side) || !side.is_power_of_two() {
        return Err("invalid preview size".into());
    }
    let (p, _) = decode_within(bytes, ColorProfile::Srgb, MAX_SIDE, 128 << 20).ok_or("image cannot be decoded for a preview")?;
    let p = shrink(&p, side).ok_or("image preview cannot be resized")?;
    crate::encode_png(&p)
}

fn shrink(p: &Pixmap, side: u32) -> Option<Pixmap> {
    let max = p.width().max(p.height());
    if max <= side {
        return Some(p.clone());
    }
    let w = (u64::from(p.width()) * u64::from(side) / u64::from(max)).max(1) as u32;
    let h = (u64::from(p.height()) * u64::from(side) / u64::from(max)).max(1) as u32;
    let source = image::RgbaImage::from_raw(p.width(), p.height(), p.data().to_vec())?;
    let out = image::imageops::resize(&source, w, h, image::imageops::FilterType::Triangle);
    Pixmap::from_vec(out.into_raw(), tiny_skia::IntSize::from_wh(w, h)?)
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
    use image::ImageDecoder;
    if figcraft_format::jpeg::finer_than_first(bytes) {
        return None;
    }
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(max_bytes);
    reader.limits(limits);
    let mut dec = reader.into_decoder().ok()?;
    if dec.total_bytes() > max_bytes {
        return None;
    }
    let source = crate::image_profile::Source::read(bytes, &mut dec);
    let mut img = image::DynamicImage::from_decoder(dec).ok()?;
    if img.width() > max_side || img.height() > max_side {
        // `thumbnail` keeps the aspect ratio and works in integers (no float copy of the pixels).
        img = img.thumbnail(max_side, max_side);
    }
    match source.convert(&img, target) {
        Some(rgba) => Some((premultiplied(&rgba)?, false)),
        None => Some((premultiplied(&img.to_rgba8())?, true)),
    }
}

/// Whether image `hash`, decoded as `pm`, has no transparent pixels (filters and colour profiles
/// keep alpha). Scanned once per image.
pub(crate) fn opaque(hash: &str, pm: &Pixmap) -> bool {
    static C: OnceLock<Mutex<HashMap<String, bool>>> = OnceLock::new();
    let c = C.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(o) = c.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(hash) {
        return *o;
    }
    let o = pm.pixels().iter().all(|p| p.alpha() == u8::MAX);
    let mut c = c.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if c.len() > 4096 {
        c.clear();
    }
    c.insert(hash.to_string(), o);
    o
}

fn profile_cache() -> &'static Mutex<HashMap<String, Option<String>>> {
    static C: OnceLock<Mutex<HashMap<String, Option<String>>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The name of image `hash`'s own colour profile (empty for an unnamed one); `None` when unknown,
/// and it's taken as sRGB. Cached.
pub fn profile_name(hash: &str, data: Option<&ImageData>) -> Option<String> {
    if let Some(n) = profile_cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(hash) {
        return n.clone();
    }
    let data = data?;
    let bytes = figcraft_assets::resolve(&data.bytes, data.asset.as_ref())?;
    let name = crate::image_profile::Source::of(&bytes).name;
    let mut c = profile_cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if c.len() > 256 {
        c.clear();
    }
    c.insert(hash.to_string(), name.clone());
    name
}

/// Straight RGBA → a premultiplied pixmap (max 16k per side).
fn premultiplied(rgba: &image::RgbaImage) -> Option<Pixmap> {
    let (w, h) = rgba.dimensions();
    if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE {
        return None;
    }
    let mut p = Pixmap::new(w, h)?;
    for (dst, src) in p.data_mut().as_chunks_mut::<4>().0.iter_mut().zip(rgba.as_raw().chunks_exact(4)) {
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
pub fn shown(hash: &str, data: Option<&ImageData>, filters: &ImageFilters, profile: ColorProfile, side: f64) -> Option<Arc<Pixmap>> {
    get_within(hash, data, filters, profile, display_side(data.map_or(0, |d| d.width.max(d.height)), side))
}

/// The largest side to decode an image `long` pixels on its longer side at, to show `side` device
/// pixels long: the smallest of [`DISPLAY_SIDES`] that holds `side` and is smaller than the image,
/// else the image's own ([`MAX_SIDE`]).
pub(crate) fn display_side(long: u32, side: f64) -> u32 {
    DISPLAY_SIDES.into_iter().find(|s| f64::from(*s) >= side && *s < long).unwrap_or(MAX_SIDE)
}

/// [`get`] scaled down to at most `max_side` wide and tall.
fn get_within(hash: &str, data: Option<&ImageData>, filters: &ImageFilters, profile: ColorProfile, max_side: u32) -> Option<Arc<Pixmap>> {
    let key = (cache_key(hash, data), fkey(filters), profile, max_side);
    if let Some(p) = cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(&key) {
        return Some(p);
    }
    let data = data?;
    let bytes = figcraft_assets::resolve(&data.bytes, data.asset.as_ref())?;
    let (mut p, srgb) = decode_within(&bytes, profile, max_side, MAX_DECODED_BYTES)?;
    // Images with their own profile are in `profile` already (sRGB → sRGB is the identity).
    finish(&mut p, filters, if srgb { profile } else { ColorProfile::Srgb });
    let p = Arc::new(p);
    cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(key, p.clone(), MAX_CACHED_BYTES);
    Some(p)
}

/// The screen-sized level of an image. Small views request previews; saves and exports still
/// require originals. Each level has a distinct cache key, so zooming never reuses blurry pixels.
pub fn get_sized(hash: &str, data: Option<&ImageData>, filters: &ImageFilters, profile: ColorProfile, side: u32) -> Option<Arc<Pixmap>> {
    let data = data?;
    if side >= data.width.max(data.height) {
        return get(hash, Some(data), filters, profile).or_else(|| lower_level(hash, data, filters, profile, u32::MAX));
    }
    let side = side.clamp(64, MAX_SIDE).next_power_of_two();
    if side >= data.width.max(data.height) {
        return get(hash, Some(data), filters, profile).or_else(|| lower_level(hash, data, filters, profile, side));
    }
    let key = (format!("{}:level:{side}", cache_key(hash, Some(data))), fkey(filters), profile, side);
    if let Some(p) = cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(&key) {
        return Some(p);
    }
    let bytes = if side <= 1024
        && data.bytes.is_empty()
        && let Some(asset) = &data.asset
    {
        let request = figcraft_assets::preview::Request { asset: asset.clone(), side: side as u16 };
        // An original already in memory (a finished download) draws at once: waiting on a
        // preview would leave the canvas blank while the bytes to draw it are at hand.
        match figcraft_assets::cache::peek(asset)
            .map_or_else(|| figcraft_assets::preview::resolve(&request), figcraft_assets::preview::Display::Ready)
        {
            figcraft_assets::preview::Display::Ready(bytes) => bytes,
            figcraft_assets::preview::Display::Pending => return lower_level(hash, data, filters, profile, side),
            figcraft_assets::preview::Display::Unsupported => match figcraft_assets::resolve(&data.bytes, data.asset.as_ref()) {
                Some(bytes) => bytes,
                None => return lower_level(hash, data, filters, profile, side),
            },
        }
    } else {
        match figcraft_assets::resolve(&data.bytes, data.asset.as_ref()) {
            Some(bytes) => bytes,
            None => return lower_level(hash, data, filters, profile, side),
        }
    };
    let (mut p, srgb) = decode_within(&bytes, profile, side.min(MAX_SIDE), MAX_DECODED_BYTES)?;
    finish(&mut p, filters, if srgb { profile } else { ColorProfile::Srgb });
    let p = Arc::new(shrink(&p, side)?);
    cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(key, p.clone(), MAX_CACHED_BYTES);
    Some(p)
}

/// Keep the last displayed pixels while a sharper level is in flight, rather than flashing blank.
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
    use image::{AnimationDecoder, ImageDecoder};
    if image::guess_format(bytes).ok()? != image::ImageFormat::Gif {
        return None;
    }
    let mut dec = image::codecs::gif::GifDecoder::new(std::io::Cursor::new(bytes)).ok()?;
    let (w, h) = dec.dimensions();
    let frame_bytes = u64::from(w) * u64::from(h) * 4;
    if frame_bytes == 0 || w > MAX_SIDE || h > MAX_SIDE {
        return None;
    }
    // A frame's own descriptor can ask for a far larger buffer than the canvas: the decoder
    // reserves each frame and canvas buffer against these limits before allocating it.
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    // The decoder charges its canvas, its composited output and the partial frame against this
    // together, besides the frames kept (capped by `most` below): one frame of working room.
    limits.max_alloc = Some(MAX_ANIMATION_BYTES.saturating_add(frame_bytes));
    dec.set_limits(limits).ok()?;
    let most = (MAX_ANIMATION_BYTES / frame_bytes).min(MAX_FRAMES as u64) as usize;
    let mut out = Vec::new();
    for f in dec.into_frames().take(most) {
        let Ok(f) = f else { break };
        let (n, d) = f.delay().numer_denom_ms();
        out.push((premultiplied(f.buffer())?, frame_secs(n, d)));
    }
    (out.len() > 1).then_some(out)
}

type AnimKey = (String, [i32; 7], ColorProfile);
type AnimCache = HashMap<AnimKey, Option<Arc<Animation>>>;

fn anim_cache() -> &'static Mutex<AnimCache> {
    static C: OnceLock<Mutex<AnimCache>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The animated GIF `hash`'s frames for `filters` and `profile`, decoded on first use and cached;
/// `None` for anything that doesn't move.
pub fn animation(hash: &str, data: Option<&ImageData>, filters: &ImageFilters, profile: ColorProfile) -> Option<Arc<Animation>> {
    let data = data?;
    let key = (cache_key(hash, Some(data)), fkey(filters), profile);
    if let Some(a) = anim_cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(&key) {
        return a.clone();
    }
    // Probing for animation must not download a full original behind a static overview preview.
    let bytes = if data.bytes.is_empty() { data.asset.as_ref().and_then(figcraft_assets::cache::peek)? } else { data.bytes.clone() };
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

/// The frame an animated GIF shows `t` seconds in, when that isn't its first frame (the still
/// image every other path draws).
pub fn frame_at(hash: &str, data: Option<&ImageData>, filters: &ImageFilters, profile: ColorProfile, t: f64) -> Option<Arc<Pixmap>> {
    if t.is_nan() || t <= 0.0 {
        return None;
    }
    let a = animation(hash, data, filters, profile)?;
    match a.at(t).0 {
        0 => None,
        i => a.frames.get(i).cloned(),
    }
}

/// Where the animated GIFs in `root`'s visible fills and strokes are `t` seconds in: a number for
/// the frames they show (a cache key) and the seconds until one of them changes. `None` when
/// nothing there moves.
/// shortcut: text runs with their own image fills aren't looked at; add them if anyone animates text.
pub fn animation_clock(doc: &Document, root: NodeId, t: f64) -> Option<(u64, f64)> {
    let mut clock: Option<(u64, f64)> = None;
    for n in doc.subtree(root).into_iter().filter_map(|id| doc.node(id)).filter(|n| n.visible) {
        for p in n.fills.iter().chain(&n.strokes).filter(|p| p.visible) {
            if let PaintKind::Image(img) = &p.kind
                && let Some(a) = animation(&img.image, doc.images.get(&img.image), &img.filters, doc.color_profile)
            {
                let (i, next) = a.at(t);
                let (key, soonest) = clock.unwrap_or((0, f64::INFINITY));
                clock = Some((key.wrapping_mul(31).wrapping_add(i as u64 + 1), soonest.min(next)));
            }
        }
    }
    clock
}

/// Image adjustments (approximations of exposure, contrast, saturation, temperature, tint,
/// highlights and shadows) on a premultiplied pixmap.
pub fn apply_filters(p: &mut Pixmap, f: &ImageFilters) {
    let exposure = 2f32.powf(f.exposure.clamp(-1.0, 1.0) * 2.0);
    let contrast = 1.0 + f.contrast.clamp(-1.0, 1.0);
    let sat = 1.0 + f.saturation.clamp(-1.0, 1.0);
    let temp = f.temperature.clamp(-1.0, 1.0) * 0.15;
    let tint = f.tint.clamp(-1.0, 1.0) * 0.15;
    let hi = f.highlights.clamp(-1.0, 1.0) * 0.3;
    let sh = f.shadows.clamp(-1.0, 1.0) * 0.3;
    for px in p.data_mut().as_chunks_mut::<4>().0 {
        let a = f32::from(px.get(3).copied().unwrap_or(0)) / 255.0;
        if a <= 0.0 {
            continue;
        }
        let un = |i: usize| f32::from(px.get(i).copied().unwrap_or(0)) / 255.0 / a;
        let (mut r, mut g, mut b) = (un(0), un(1), un(2));
        r *= exposure;
        g *= exposure;
        b *= exposure;
        r = (r - 0.5) * contrast + 0.5;
        g = (g - 0.5) * contrast + 0.5;
        b = (b - 0.5) * contrast + 0.5;
        let l = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        r = l + (r - l) * sat;
        g = l + (g - l) * sat;
        b = l + (b - l) * sat;
        r += temp;
        b -= temp;
        g += tint;
        let l = (0.2126 * r + 0.7152 * g + 0.0722 * b).clamp(0.0, 1.0);
        let adj = hi * l * l + sh * (1.0 - l) * (1.0 - l);
        r += adj;
        g += adj;
        b += adj;
        let q = |c: f32| (c.clamp(0.0, 1.0) * a * 255.0).round() as u8;
        let (qr, qg, qb) = (q(r), q(g), q(b));
        if let Some(s) = px.get_mut(0..3) {
            s.copy_from_slice(&[qr, qg, qb]);
        }
    }
}

/// Read an image's pixel size without keeping the decode.
pub fn dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    let reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?;
    reader.into_dimensions().ok()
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

/// `pm` with a transparent 1-pixel border (cached; a smaller copy of the image apart).
pub fn padded(hash: &str, filters: &ImageFilters, profile: ColorProfile, pm: &Pixmap) -> Option<Arc<Pixmap>> {
    let key = (format!("{hash}:{}x{}", pm.width(), pm.height()), fkey(filters), profile, pm.width().max(pm.height()));
    if let Some(p) = padded_cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(&key) {
        return Some(p);
    }
    let out = Arc::new(pad(pm)?);
    padded_cache().lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(key, out.clone(), MAX_CACHED_BYTES);
    Some(out)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod downloaded_cache_tests {
    use super::*;
    #[test]
    fn review_clearing_downloaded_pixels_keeps_local_images_and_byte_accounting() {
        let mut cache = PixmapCache::default();
        let remote = ("remote:test:clear".into(), [0; 7], ColorProfile::default(), 1);
        let local = ("resident:test:clear".into(), [0; 7], ColorProfile::default(), 1);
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
        let data = ImageData { asset: Some(asset), bytes: Arc::new(Vec::new()), width: 512, height: 512 };
        let shown = get_sized("resident-original-pending-preview", Some(&data), &ImageFilters::default(), ColorProfile::default(), 128).unwrap();
        assert_eq!((shown.width(), shown.height()), (128, 128));
        let px = shown.pixel(64, 64).unwrap();
        assert_eq!((px.red(), px.green(), px.blue()), (201, 37, 113));
    }
}
