//! Bake bitmap hue into a separate PNG for the affected paint. FigCraft has no editable
//! hue filter. Other paints can still share the unmodified source.
//!
//! The Sketch file format gives `colorControls.hue` a range but no unit or algorithm.
//! Keep FigCraft's convention of radians and approximate the adjustment on its HSB wheel.
//! A positive third of a turn moves red to green. The fixtures are synthetic.
//!
//! - Sketch file format, `color-controls.schema.yaml` at 4493900a
//!   <https://github.com/sketch-hq/sketch-document/tree/4493900abbfa49ae82fbcb8ad85cccf2cc2256b0/packages/file-format/schema/objects>
//! - FigCraft's original bitmap controls
//!   <https://github.com/storytold/figcraft/blob/5b9e18317d25736cf89523ce0505c41ccfd3da1a/crates/format/src/sketch/style.rs#L246-L247>
//! - W3C PNG (Third Edition), §§5.3 and 11.3.2, <https://www.w3.org/TR/png-3/>

use std::collections::BTreeMap;

use craft_image_codecs::{DecodeOptions, EncodeOptions, Format, Image, Limits, SampleType};
use figcraft_doc::color::{Color, Hsb, PaintKind};
use figcraft_doc::{Document, ImageData, NodeId, used_images};

use crate::rest::Warnings;

/// Resolve the original images first, so a variant cannot take the slot of a later source.
/// A bitmap's image is its first fill. Pattern fills above it have independent colours.
pub(crate) fn apply_bitmap_hues(doc: &mut Document, paints: &[(NodeId, f32)], warnings: &mut Warnings, max_images: usize) {
    if paints.is_empty() {
        return;
    }
    let mut variants = Variants { max_images, ..Default::default() };
    for &(id, degrees) in paints {
        let Some(PaintKind::Image(img)) = doc.node(id).and_then(|n| n.fills.first()).map(|p| &p.kind) else { continue };
        let source = img.image.clone();
        let Some(key) = variants.apply(doc, &source, degrees) else {
            warnings.add("bitmap hue changes were skipped for images that could not be adjusted safely".into());
            continue;
        };
        if let Some(PaintKind::Image(img)) = doc.node_mut(id).and_then(|n| n.fills.first_mut()).map(|p| &mut p.kind) {
            img.image = key;
            warnings.add("bitmap hue was applied to the pixels and cannot be edited separately".into());
        }
    }
    let used = used_images(doc);
    for (source, _) in variants.cache.into_keys() {
        if !used.contains(&source) {
            doc.images.remove(&source);
        }
    }
}

struct Variants {
    // The source's content key and the normalized angle in degrees, including failed attempts.
    cache: BTreeMap<(String, u32), Option<String>>,
    remaining: u64,
    max_images: usize,
}

impl Default for Variants {
    fn default() -> Self {
        Self { cache: BTreeMap::new(), remaining: craft_sketch::Limits::default().max_image_total, max_images: crate::IMAGE_BUDGET.images }
    }
}

impl Variants {
    fn apply(&mut self, doc: &mut Document, source: &str, degrees: f32) -> Option<String> {
        // Missing-image placeholders never claim a content hash.
        if !ImageData::claims_content_hash(source) {
            return None;
        }
        let key = (source.to_owned(), degrees.to_bits());
        if let Some(result) = self.cache.get(&key) {
            return result.clone();
        }
        let data = doc.images.get(source)?;
        // The archive charges a source only once. Separately bound work across all angles
        // and sources, including failed decodes. Allow up to RGBA16 and charge a minimum per
        // variant so tiny inputs cannot cause unbounded codec calls or cache entries.
        let pixels = u64::from(data.width) * u64::from(data.height);
        let cost = data.byte_len().saturating_add(pixels.saturating_mul(8)).max(64 * 1024);
        if doc.images.len() >= self.max_images {
            return None;
        }
        self.remaining = self.remaining.checked_sub(cost)?;
        let limits = Limits { max_pixels: pixels, max_alloc: cost.min(ImageData::MAX_BYTES), ..Default::default() };
        let result = bake(doc, source, degrees, limits, &mut self.remaining);
        self.cache.insert(key, result.clone());
        result
    }
}

fn bake(doc: &mut Document, source: &str, degrees: f32, limits: Limits, remaining: &mut u64) -> Option<String> {
    let data = doc.images.get(source)?;
    let bytes = data.bytes()?;
    // Never flatten animations, additional pages or channels into a single frame.
    if crate::jpeg::finer_than_first(&bytes) || craft_image_codecs::has_unretained_source_data(&bytes).ok()? {
        return None;
    }
    let opts = DecodeOptions { keep_orientation: crate::keeps_stored_orientation(&bytes), limits };
    let mut image = craft_image_codecs::decode_with(&bytes, &opts).ok()?;
    if image.dimensions() != (data.width, data.height) {
        return None;
    }
    if image.layout().is_gray() {
        return Some(source.to_owned());
    }
    if !image.layout().is_rgb() || !matches!(image.sample_type(), SampleType::U8 | SampleType::U16) {
        return None;
    }
    rotate(&mut image, degrees);
    let mut png = craft_image_codecs::encode(&image, Format::Png, &EncodeOptions { embed_metadata: false, ..Default::default() }).ok()?;
    drop(image);
    if craft_image_codecs::detect(&bytes) == Some(Format::Png) {
        keep_png_colour(&bytes, &mut png)?;
    }
    if png.len() as u64 > ImageData::MAX_BYTES {
        return None;
    }
    *remaining = remaining.checked_sub(png.len() as u64)?;
    Some(crate::add_image(doc, png).ok()?.0)
}

/// The codec carries ICC and cICP, but the renderer also reads PNG gamma and primaries.
/// Retain the three fixed-size colour declarations with their original checksums, once
/// each. Other metadata (including any embedded thumbnail) stays out of the new PNG.
fn keep_png_colour(src: &[u8], png: &mut Vec<u8>) -> Option<()> {
    const HEADER: usize = 8 + 12 + 13; // Signature and IHDR.
    let mut chunks = src.get(HEADER..)?;
    let mut colour = [None; 3];
    loop {
        let kind = chunks.get(4..8)?;
        if kind == b"IDAT" {
            break;
        }
        let size = u32::from_be_bytes(chunks.get(..4)?.try_into().ok()?) as usize;
        let (chunk, rest) = chunks.split_at_checked(size.checked_add(12)?)?;
        let slot = match kind {
            b"gAMA" if size == 4 => Some(0),
            b"cHRM" if size == 32 => Some(1),
            b"sRGB" if size == 1 => Some(2),
            _ => None,
        };
        if let Some(i) = slot
            && colour[i].replace(chunk).is_some()
        {
            return None;
        }
        chunks = rest;
    }
    if colour.iter().any(Option::is_some) {
        png.get(..HEADER)?;
        png.splice(HEADER..HEADER, colour.into_iter().flatten().flatten().copied());
    }
    Some(())
}

/// Approximate the adjustment with FigCraft's HSB colour wheel on straight RGB samples.
/// Keep the original precision and alpha, including any hidden colour at zero alpha.
fn rotate(image: &mut Image, degrees: f32) {
    let channels = image.layout().channels();
    let step = image.sample_type().bytes();
    for index in (0..image.sample_count()).step_by(channels) {
        if channels == 4 && image.sample_normalized(index + 3) == 0.0 {
            continue;
        }
        let [r, g, b] = [0, 1, 2].map(|i| image.sample_normalized(index + i));
        let mut hsb = Hsb::from_color(Color::new(r, g, b, 1.0));
        hsb.h += degrees;
        let c = hsb.to_color();
        for (dst, sample) in image.data_mut()[index * step..].chunks_exact_mut(step).zip([c.r, c.g, c.b]) {
            if step == 1 {
                dst[0] = (sample * 255.0).round() as u8;
            } else {
                dst.copy_from_slice(&((sample * 65535.0).round() as u16).to_ne_bytes());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bitmap_hue_does_not_displace_a_later_original_on_reopen() {
        use figcraft_doc::color::{ImageScaleMode, Paint};
        use figcraft_doc::{Node, NodeKind};

        let mut doc = Document::new("Two slots");
        let page = doc.first_page().unwrap();
        let mut pending = Vec::new();
        // One source appears with and without hue before the second source is read.
        for (i, red) in [230, 230, 120].into_iter().enumerate() {
            let mut png = Vec::new();
            let source = image::RgbImage::from_pixel(1, 1, image::Rgb([red, 0, 0]));
            source.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
            let (key, _, _) = crate::add_image(&mut doc, png).unwrap();
            let id = doc.alloc_id();
            let mut node = Node::new(id, NodeKind::Rectangle, "Picture", 1.0, 1.0);
            node.fills = vec![Paint::image(key, ImageScaleMode::Fill)];
            doc.insert(node, page, None).unwrap();
            if i == 0 {
                pending.push((id, 120.0));
            }
        }
        let originals = used_images(&doc);
        let mut warnings = Warnings::default();
        let budget = crate::ImageBudget { images: 2, ..crate::IMAGE_BUDGET };
        apply_bitmap_hues(&mut doc, &pending, &mut warnings, budget.images);
        assert!(warnings.seen().any(|w| w.contains("hue") && w.contains("skipped")));
        let reopened = crate::load_within(&crate::save_bytes(&doc, None).unwrap(), budget).unwrap();
        assert_eq!(reopened.images_past_budget, 0);
        assert_eq!(used_images(&reopened.doc), originals);
        assert!(originals.iter().all(|key| reopened.doc.images.contains_key(key)));
    }

    #[test]
    fn bitmap_hue_limits_many_angles_on_one_source_but_reuses_cached_paints() {
        let mut doc = Document::new("One source");
        let mut png = Vec::new();
        let source = image::RgbaImage::from_pixel(1, 1, image::Rgba([255, 0, 0, 100]));
        source.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let (key, _, _) = crate::add_image(&mut doc, png).unwrap();
        let mut hues = Variants { remaining: 132 * 1024, ..Default::default() };
        let green = hues.apply(&mut doc, &key, 120.0).unwrap();
        let blue = hues.apply(&mut doc, &key, 240.0).unwrap();
        assert_ne!(green, blue);
        assert!(hues.apply(&mut doc, &key, 60.0).is_none());
        let left = hues.remaining;
        assert_eq!(hues.apply(&mut doc, &key, 120.0), Some(green));
        assert_eq!(hues.remaining, left);
        assert_eq!(doc.images.len(), 3);
    }
}
