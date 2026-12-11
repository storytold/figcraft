//! Pair original design paints with full-resolution embedded PNGs from a user-supplied SVG.
//! A matching size alone is insufficient. Require equal alpha and matching spatial luminance
//! structure, and a unique source/filter combination. The SVG's layer geometry can distinguish
//! different crops of a shared source. Unrelated or ambiguous assets are never substituted.
use std::collections::{BTreeMap, BTreeSet};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use figcraft_color::{ImageFilters, ImagePaint, PaintKind};
use figcraft_doc::{Document, ImageData};
use serde_json::{Value, json};

use super::design_images::{MAX_BYTES, MAX_COUNT, MAX_TOTAL};
use crate::{Result, Session, bad};

const CMD: &str = "image.matchSourceRenditions";
const MAX_PIXELS: u64 = 64_000_000;
const MAX_TOTAL_PIXELS: u64 = 180_000_000;

/// A filename under the deliberately supplied artwork cache, never a path from clipboard text.
/// Filter values here use the external paint convention, with equivalent signed zeros unified.
pub fn cache_name(key: &str, filters: ImageFilters) -> Option<String> {
    if !super::design_images::valid_reference(key) || filters.is_identity() {
        return None;
    }
    let mut name = key.to_owned();
    use std::fmt::Write as _;
    for n in [filters.exposure, filters.contrast, filters.saturation, filters.temperature, filters.tint, filters.highlights, filters.shadows] {
        if !n.is_finite() || !(-1.0..=1.0).contains(&n) {
            return None;
        }
        write!(&mut name, "-{:08x}", if n == 0.0 { 0 } else { n.to_bits() }).ok()?;
    }
    name.push_str(".png");
    Some(name)
}

/// Use ordered image channels at regular sample positions to recognize the same artwork even
/// when an adjustment changes RGB. Do not estimate a colour transfer function.
struct Signature {
    alpha: u64,
    pixels: u64,
    luma: Vec<f64>,
}
impl Signature {
    fn of(data: &ImageData) -> Option<Self> {
        let bytes = data.bytes()?;
        let pix = figcraft_render::images::decode(&bytes)?;
        let (w, h) = (pix.width() as usize, pix.height() as usize);
        if (w as u64) * (h as u64) > MAX_PIXELS {
            return None;
        }
        let mut full = std::collections::hash_map::DefaultHasher::new();
        pix.data().hash(&mut full);
        let mut alpha = std::collections::hash_map::DefaultHasher::new();
        for p in pix.data().chunks_exact(4) {
            alpha.write_u8(p[3]);
        }
        let mut samples = Vec::new();
        for y in 0..24 {
            for x in 0..24 {
                let i = 4 * ((2 * y + 1) * h / 48 * w + (2 * x + 1) * w / 48);
                let p = &pix.data()[i..i + 4];
                if p[3] > 32 {
                    samples.push((0.2126 * f64::from(p[0]) + 0.7152 * f64::from(p[1]) + 0.0722 * f64::from(p[2])) / f64::from(p[3]));
                }
            }
        }
        Some(Self { alpha: alpha.finish(), pixels: full.finish(), luma: samples })
    }
    fn matches(&self, other: &Self) -> bool {
        if self.alpha != other.alpha || self.luma.len() != other.luma.len() || self.luma.len() < 12 {
            return false;
        }
        let n = self.luma.len() as f64;
        let (m, k) = (self.luma.iter().sum::<f64>() / n, other.luma.iter().sum::<f64>() / n);
        let (mut aa, mut bb, mut ab) = (0.0, 0.0, 0.0);
        for (a, b) in self.luma.iter().zip(&other.luma) {
            let (a, b) = (a - m, b - k);
            aa += a * a;
            bb += b * b;
            ab += a * b;
        }
        aa / n > 0.00005 && bb / n > 0.00005 && ab / (aa * bb).sqrt() > 0.94
    }
}

#[derive(Clone)]
struct Geometry {
    width: f64,
    height: f64,
    crop: Option<[f64; 6]>,
}
impl Geometry {
    fn same(&self, other: &Self) -> bool {
        let near = |a: f64, b: f64| (a - b).abs() < 0.003;
        near(self.width, other.width)
            && near(self.height, other.height)
            && match (self.crop, other.crop) {
                (None, None) => true,
                (Some(a), Some(b)) => a.iter().zip(b).all(|(a, b)| near(*a, b)),
                _ => false,
            }
    }
}

fn paints(doc: &Document) -> impl Iterator<Item = (&ImagePaint, Geometry)> {
    doc.nodes().flat_map(|n| {
        super::clipboard::layer_paints(n).filter_map(|p| match &p.kind {
            PaintKind::Image(i) => Some((i, Geometry { width: n.width, height: n.height, crop: i.crop })),
            _ => None,
        })
    })
}

// For an unlabelled SVG, establish a pixel-for-pixel derivation independently of
// the sampling signature. Accept exact renderer output or a single RGB offset
// that accounts for every nontransparent pixel in the entire source.
fn derived_pixels(data: &ImageData, filters: ImageFilters, candidate: &ImageData) -> bool {
    let Some(mut original) = data.bytes().and_then(|b| figcraft_render::images::decode(&b)) else { return false };
    let Some(rendered) = candidate.bytes().and_then(|b| figcraft_render::images::decode(&b)) else { return false };
    if original.width() != rendered.width() || original.height() != rendered.height() {
        return false;
    }
    let mut offset = None;
    let uniform = original.data().chunks_exact(4).zip(rendered.data().chunks_exact(4)).all(|(a, b)| {
        if a[3] != b[3] {
            return false;
        }
        if a[3] == 0 {
            return true;
        }
        // An exact additive model is demonstrable on opaque pixels. For partial alpha
        // use the actual filter renderer, which handles premultiplication and rounding.
        if a[3] != 255 {
            return false;
        }
        let delta: [i16; 3] = std::array::from_fn(|i| i16::from(b[i]) - i16::from(a[i]));
        *offset.get_or_insert(delta) == delta
    });
    if uniform && offset.is_some() {
        return true;
    }
    figcraft_render::images::apply_filters(&mut original, &filters);
    original.data() == rendered.data()
}

struct Original {
    asset: String,
    key: String,
    signature: Signature,
    uses: Vec<(ImageFilters, Geometry)>,
}

pub struct MatchedRows {
    pub rows: Vec<Value>,
    pub unmatched: usize,
    pub notes: Vec<String>,
}

/// A version-pinned source export may identify a single adjusted paint independently of pixels.
/// For a manually supplied SVG the image can carry the source digest as its element ID.
pub fn match_rows(doc: &Document, svg: &[u8], verified: Option<&BTreeSet<String>>) -> std::result::Result<MatchedRows, String> {
    if svg.len() > figcraft_svg::svg_input_byte_limit() {
        return Err("source SVG exceeds the import size limit".into());
    }
    let mut rendered = Document::new("Source SVG");
    let page = rendered.first_open_page().ok_or("could not create the source SVG page")?;
    let imported = figcraft_svg::import_svg_with_notes(&mut rendered, svg, page, 0.0, 0.0, "Source SVG").map_err(|e| e.to_string())?;
    let mut labels = BTreeMap::<&str, BTreeSet<&str>>::new();
    for n in rendered.nodes() {
        for paint in super::clipboard::layer_paints(n) {
            if let PaintKind::Image(image) = &paint.kind {
                labels.entry(&image.image).or_default().insert(&n.name);
            }
        }
    }
    let mut original_uses: BTreeMap<&str, Vec<(ImageFilters, Geometry)>> = BTreeMap::new();
    for (i, g) in paints(doc) {
        original_uses.entry(&i.image).or_default().push((i.filters, g));
    }
    let mut export_uses: BTreeMap<&str, Vec<Geometry>> = BTreeMap::new();
    for (i, g) in paints(&rendered) {
        export_uses.entry(&i.image).or_default().push(g);
    }
    // Bound the pairwise comparison as well as decoded pixels: a sheet of many unique tiny
    // images could otherwise spend its time comparing every pair of equal-sized thumbnails.
    if original_uses.len() > 4 * MAX_COUNT || export_uses.len() > 4 * MAX_COUNT {
        return Err("too many distinct images to match in this source artwork".into());
    }
    let pixels = |d: &ImageData| u64::from(d.width) * u64::from(d.height);
    let mut originals = BTreeMap::<(u32, u32), Vec<Original>>::new();
    let mut total = 0;
    for (hash, uses) in original_uses {
        let Some(data) = doc.images.get(hash) else { continue };
        if data.byte_len() > MAX_BYTES as u64 || pixels(data) > MAX_PIXELS || figcraft_format::rest::is_missing_image(data) {
            continue;
        }
        total += pixels(data);
        if total > MAX_TOTAL_PIXELS {
            return Err("source artwork exceeds the pixel matching budget".into());
        }
        if let (Some(bytes), Some(signature)) = (data.bytes(), Signature::of(data)) {
            originals.entry((data.width, data.height)).or_default().push(Original {
                asset: hash.to_owned(),
                key: figcraft_format::fig::image_reference(&bytes),
                signature,
                uses,
            });
        }
    }
    let mut matched = BTreeMap::<String, (String, ImageFilters, Arc<Vec<u8>>)>::new();
    let mut conflicting = BTreeSet::new();
    let mut skipped = 0;
    let mut budget = 0;
    let singleton = export_uses.len() == 1 && imported.notes.is_empty();
    let mut comparisons = 1_000_000usize;
    let mut output_pixels = super::design_images::MAX_RENDITION_PIXELS;
    for (hash, uses) in export_uses {
        let Some(data) = rendered.images.get(hash) else { continue };
        let Some(candidates) = originals.get(&(data.width, data.height)) else {
            skipped += 1;
            continue;
        };
        if data.byte_len() > MAX_BYTES as u64 || pixels(data) > MAX_PIXELS {
            skipped += 1;
            continue;
        }
        total += pixels(data);
        if total > MAX_TOTAL_PIXELS {
            return Err("source artwork exceeds the pixel matching budget".into());
        }
        let Some(bytes) = data.bytes().filter(|b| b.starts_with(b"\x89PNG\r\n\x1a\n")) else {
            skipped += 1;
            continue;
        };
        let Some(sig) = Signature::of(data) else {
            skipped += 1;
            continue;
        };
        if candidates.iter().any(|c| c.signature.pixels == sig.pixels) {
            continue;
        }
        // A competing original with no adjusted paints still makes source identity ambiguous.
        // Geometry may resolve that ambiguity, but a matching set of sliders cannot.
        let mut sources: Vec<_> = candidates.iter().filter(|c| c.signature.matches(&sig)).collect();
        // Both ambiguity resolution and filter selection can compare every placement pair.
        let placements: usize = sources.iter().map(|s| s.uses.len()).sum();
        let work = placements.saturating_mul(uses.len()).saturating_mul(2);
        comparisons = comparisons.checked_sub(work).ok_or("source artwork exceeds the geometry matching budget")?;
        if sources.len() > 1 {
            sources.retain(|c| c.uses.iter().any(|(_, shape)| uses.iter().any(|g| shape.same(g))));
        }
        if sources.len() != 1 {
            skipped += 1;
            continue;
        }
        let mut valid = BTreeMap::new();
        let mut geometry = BTreeSet::new();
        for c in sources {
            for (filters, shape) in &c.uses {
                // A pixel-identical original was excluded above.
                if filters.is_identity() {
                    continue;
                }
                let external = filters.rendition_settings();
                let Some(key) = cache_name(&c.key, external) else { continue };
                if uses.iter().any(|g| shape.same(g)) {
                    geometry.insert(key.clone());
                }
                valid.insert(key, (c, *filters, external));
            }
        }
        if valid.len() > 1 {
            valid.retain(|k, _| geometry.contains(k));
        }
        if valid.len() != 1 {
            skipped += 1;
            continue;
        }
        let Some((key, (original, actual, filters))) = valid.into_iter().next() else {
            continue;
        };
        let source = original.key.clone();
        let identified = labels.get(hash).is_some_and(|names| names.contains(source.as_str()))
            || (singleton && verified.is_some_and(|keys| keys.len() == 1 && keys.contains(&key)));
        if !identified && !doc.images.get(&original.asset).is_some_and(|original| derived_pixels(original, actual, data)) {
            skipped += 1;
            continue;
        }
        if conflicting.contains(&key) {
            continue;
        }
        if let Some((_, _, prior)) = matched.get(&key) {
            if prior.as_ref() != bytes.as_ref() {
                matched.remove(&key);
                conflicting.insert(key);
                skipped += 1;
            }
            continue;
        }
        if pixels(data) > output_pixels {
            skipped += 1;
            continue;
        }
        output_pixels -= pixels(data);
        budget += bytes.len();
        if matched.len() >= MAX_COUNT || budget > MAX_TOTAL {
            return Err("matched appearance data exceeds the clipboard image budget".into());
        }
        matched.insert(key, (source, filters, bytes));
    }
    Ok(MatchedRows {
        rows: matched
            .into_values()
            .map(|(image_ref, filters, bytes)| json!({"imageRef":image_ref,"filters":filters,"data":STANDARD.encode(bytes.as_slice())}))
            .collect(),
        unmatched: skipped,
        notes: imported.notes,
    })
}

/// Unique source-image and filter keys present on a paste, including hidden paints. Pasted
/// documents can still use the source reference as the key of a missing-image placeholder.
pub fn requested(doc: &Document) -> Vec<(String, ImageFilters)> {
    let mut keys = BTreeMap::new();
    let mut origins = BTreeMap::<&str, String>::new();
    for (i, _) in paints(doc).filter(|(i, _)| !i.filters.is_identity()) {
        let reference = origins.entry(&i.image).or_insert_with(|| {
            if super::design_images::valid_reference(&i.image) {
                return i.image.clone();
            }
            doc.images.get(&i.image).and_then(ImageData::bytes).map(|b| figcraft_format::fig::image_reference(&b)).unwrap_or_default()
        });
        let filters = i.filters.rendition_settings();
        if let Some(key) = cache_name(reference, filters) {
            keys.insert(key, (reference.clone(), filters));
        }
    }
    keys.into_values().collect()
}

pub(super) fn apply(s: &mut Session, p: &Value) -> Result<Value> {
    let n = super::design_images::apply_renditions(s.doc_mut()?, &p["imageRenditions"]).map_err(|m| bad("image.applySourceRenditions", m))?;
    Ok(json!({"applied":n}))
}

pub(super) fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let limit = figcraft_svg::svg_input_byte_limit();
    let bytes = if let Some(path) = p["path"].as_str() {
        crate::file_access::read_capped(path, limit as u64)?
    } else if let Some(data) = p["data"].as_str().filter(|d| d.len() <= limit.div_ceil(3) * 4) {
        STANDARD.decode(data).map_err(|_| bad(CMD, "invalid base64 SVG"))?
    } else {
        return Err(bad(CMD, "pass the source SVG as path or base64 data"));
    };
    let MatchedRows { rows, unmatched: skipped, notes } = match_rows(s.doc()?, &bytes, None).map_err(|m| bad(CMD, m))?;
    let matched = rows.len();
    let rows = Value::Array(rows);
    let applied = if matched > 0 { super::design_images::apply_renditions(s.doc_mut()?, &rows).map_err(|m| bad(CMD, m))? } else { 0 };
    let mut result = json!({"matched":matched,"applied":applied,"unmatched":skipped,"warnings":notes});
    if p["includeData"].as_bool() == Some(true) {
        result["imageRenditions"] = rows;
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use figcraft_color::ImageScaleMode;
    use figcraft_doc::{Node, NodeKind};
    use image::{DynamicImage, ImageFormat, RgbaImage};

    fn png(boost: u8) -> Vec<u8> {
        let image = RgbaImage::from_fn(32, 24, |x, y| {
            let value = ((x * 7 + y * 13) % 180) as u8;
            image::Rgba([value + boost, value + boost / 2, value, if x < 5 { 0 } else { 255 }])
        });
        let mut data = std::io::Cursor::new(Vec::new());
        DynamicImage::ImageRgba8(image).write_to(&mut data, ImageFormat::Png).unwrap();
        data.into_inner()
    }

    fn fixture() -> (Document, String, String) {
        let mut doc = Document::new("Own synthetic design");
        let original = png(0);
        let key = figcraft_format::fig::image_reference(&original);
        let (hash, _, _) = figcraft_format::add_image(&mut doc, original).unwrap();
        let mut n = Node::new(doc.alloc_id(), NodeKind::Rectangle, "Original", 32.0, 24.0);
        let mut paint = figcraft_color::Paint::image(hash, ImageScaleMode::Fill);
        if let PaintKind::Image(i) = &mut paint.kind {
            i.filters.exposure = 0.2;
            i.filters.tint = 0.1;
        }
        n.fills = vec![paint];
        doc.insert(n, doc.pages[0], None).unwrap();
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="32" height="24"><image width="32" height="24" xlink:href="data:image/png;base64,{}"/></svg>"#,
            STANDARD.encode(png(30))
        );
        (doc, key, svg)
    }
    #[test]
    fn matched_artwork_keeps_original_bytes_and_applies_to_hidden_duplicates() {
        let (mut doc, key, svg) = fixture();
        let root = doc.get(doc.pages[0]).unwrap().children[0];
        let mut hidden = doc.get(root).unwrap().clone();
        hidden.id = doc.alloc_id();
        hidden.visible = false;
        doc.insert(hidden, doc.pages[0], None).unwrap();
        let MatchedRows { rows, unmatched: skipped, .. } = match_rows(&doc, svg.as_bytes(), None).unwrap();
        assert_eq!((rows.len(), skipped), (1, 0));
        assert_eq!(rows[0]["imageRef"], key);
        assert!((rows[0]["filters"]["tint"].as_f64().unwrap() + 0.1).abs() < 1.0e-5);
        assert_eq!(STANDARD.decode(rows[0]["data"].as_str().unwrap()).unwrap(), png(30));
        assert_eq!(super::super::design_images::apply_renditions(&mut doc, &Value::Array(rows)).unwrap(), 2);
    }
    #[test]
    fn visual_correlation_alone_cannot_bind_a_rendition() {
        let (doc, _, svg) = fixture();
        let mut other = image::load_from_memory(&png(30)).unwrap().into_rgba8();
        other.put_pixel(8, 6, image::Rgba([0, 200, 0, 255]));
        let mut bytes = std::io::Cursor::new(Vec::new());
        other.write_to(&mut bytes, ImageFormat::Png).unwrap();
        let svg = svg.replace(&STANDARD.encode(png(30)), &STANDARD.encode(bytes.get_ref()));
        let result = match_rows(&doc, svg.as_bytes(), None).unwrap();
        assert!(result.rows.is_empty());
        assert_eq!(result.unmatched, 1);
    }
    #[test]
    fn ambiguous_variants_stay_unassigned() {
        let (mut doc, _, svg) = fixture();
        let root = doc.get(doc.pages[0]).unwrap().children[0];
        let mut second = doc.get(root).unwrap().clone();
        second.id = doc.alloc_id();
        if let PaintKind::Image(i) = &mut second.fills[0].kind {
            i.filters.exposure = 0.7;
        }
        doc.insert(second, doc.pages[0], None).unwrap();
        let MatchedRows { rows, unmatched: skipped, .. } = match_rows(&doc, svg.as_bytes(), None).unwrap();
        assert!(rows.is_empty());
        assert_eq!(skipped, 1);
    }
}
