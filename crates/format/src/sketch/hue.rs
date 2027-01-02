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
//! - AVIF §§3 and 6.3, <https://aomediacodec.github.io/av1-avif/latest-approved.html>
//! - MP4 Registration Authority, HEIF and AVIF sequence brands, <https://mp4ra.org/registered-types/brands>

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
    apply_variants(doc, paints, warnings, Variants { max_images, ..Default::default() });
}

fn apply_variants(doc: &mut Document, paints: &[(NodeId, f32)], warnings: &mut Warnings, mut variants: Variants) {
    for &(id, degrees) in paints {
        let Some(PaintKind::Image(img)) = doc.node(id).and_then(|n| n.fills.first()).map(|p| &p.kind) else { continue };
        let source = img.image.clone();
        let Some(key) = variants.apply(doc, &source, degrees) else {
            let reason = match variants.formats.get(&source) {
                Some(Err(reason)) => *reason,
                _ => SKIPPED_HUE,
            };
            warnings.add(reason.into());
            continue;
        };
        if let Some(PaintKind::Image(img)) = doc.node_mut(id).and_then(|n| n.fills.first_mut()).map(|p| &mut p.kind) {
            img.image = key;
            warnings.add("bitmap hue was applied to the pixels and cannot be edited separately".into());
        }
    }
    let used = used_images(doc);
    for source in variants.formats.into_keys() {
        if !used.contains(&source) {
            doc.images.remove(&source);
        }
    }
}

const SKIPPED_HUE: &str = "bitmap hue changes were skipped for images that could not be adjusted safely";

struct Variants {
    // Inspect the container once per content key, including rejected sources.
    formats: BTreeMap<String, Result<(Format, bool), &'static str>>,
    #[cfg(test)]
    inspections: usize,
    // The source's content key and the normalized angle in degrees, including failed attempts.
    cache: BTreeMap<(String, u32), Option<String>>,
    remaining: u64,
    max_images: usize,
}

impl Default for Variants {
    fn default() -> Self {
        Self {
            formats: BTreeMap::new(),
            #[cfg(test)]
            inspections: 0,
            cache: BTreeMap::new(),
            remaining: craft_sketch::Limits::default().max_image_total,
            max_images: crate::IMAGE_BUDGET.images,
        }
    }
}

impl Variants {
    fn apply(&mut self, doc: &mut Document, source: &str, degrees: f32) -> Option<String> {
        // Missing-image placeholders never claim a content hash.
        if !ImageData::claims_content_hash(source) {
            return None;
        }
        // A rejected container needs no further work, whatever the angle.
        if matches!(self.formats.get(source), Some(Err(_))) {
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
        let result = self.bake(doc, source, degrees, limits);
        self.cache.insert(key, result.clone());
        result
    }

    fn inspect(&mut self, source: &str, bytes: &[u8]) -> Option<(Format, bool)> {
        // Even a header-only animation check can inflate a PNG colour profile.
        // Its result depends on the source, not on the angle or the pixel decode.
        let result = self.formats.entry(source.to_owned()).or_insert_with(|| {
            #[cfg(test)]
            {
                self.inspections += 1;
            }
            let format = craft_image_codecs::detect(bytes).ok_or(SKIPPED_HUE)?;
            if (matches!(format, Format::Avif | Format::Heif) && !still_heif(bytes))
                || crate::jpeg::finer_than_first(bytes)
                || craft_image_codecs::has_unretained_source_data(bytes).unwrap_or(true)
            {
                return Err(SKIPPED_HUE);
            }
            if format == Format::Avif && check_avif_grid(bytes).is_none() {
                return Err("bitmap hue was skipped because the AVIF grid has repeated, unreadable or more than 64 tile references");
            }
            Ok((format, crate::keeps_stored_orientation(bytes)))
        });
        result.as_ref().ok().copied()
    }

    fn bake(&mut self, doc: &mut Document, source: &str, degrees: f32, mut limits: Limits) -> Option<String> {
        let data = doc.images.get(source)?;
        let bytes = data.bytes()?;
        let (format, keep_orientation) = self.inspect(source, &bytes)?;
        if format == Format::Avif {
            // Only a still needs a decoder. Charge the part not already covered by apply.
            let store = av1_store(data.width, data.height)?.min(ImageData::MAX_BYTES);
            self.remaining = self.remaining.checked_sub(store.saturating_sub(limits.max_alloc))?;
            limits.max_alloc = limits.max_alloc.max(store);
        }
        let opts = DecodeOptions { keep_orientation, limits };
        let mut image = craft_image_codecs::decode_as_with(format, &bytes, &opts).ok()?;
        if image.dimensions() != (data.width, data.height) {
            return None;
        }
        if image.layout().is_gray() {
            return Some(source.to_owned());
        }
        if !image.layout().is_rgb() || !matches!(image.sample_type(), SampleType::U8 | SampleType::U16) {
            return None;
        }
        let mut colour = PngColour::default();
        if format == Format::Png {
            colour = png_colour(&bytes)?;
            if colour.icc && image.icc.is_none() {
                image.icc = Some(read_png_profile(&bytes, limits, &mut self.remaining)?);
            }
        }
        rotate(&mut image, degrees);
        let mut png = craft_image_codecs::encode(&image, Format::Png, &EncodeOptions { embed_metadata: false, ..Default::default() }).ok()?;
        drop(image);
        if colour.chunks.iter().any(Option::is_some) {
            png.get(..PNG_HEADER)?;
            png.splice(PNG_HEADER..PNG_HEADER, colour.chunks.into_iter().flatten().flatten().copied());
        }
        if png.len() as u64 > ImageData::MAX_BYTES {
            return None;
        }
        self.remaining = self.remaining.checked_sub(png.len() as u64)?;
        Some(crate::add_image(doc, png).ok()?.0)
    }
}

/// The pinned craft-video AV1 decoder (d4d1ef7, decoder.rs::store_fits) budgets padded
/// 16-bit planes for eight references, one current and three in-flight pictures without
/// frame threading. Allow 4:4:4 since the image dimensions don't specify subsampling.
fn av1_store(width: u32, height: u32) -> Option<u64> {
    let padded = |n: u32| u64::from(n).div_ceil(128) * 128 + 160;
    craft_video::budget::PictureShape { width: padded(width), height: padded(height), shift_x: 0, shift_y: 0, chroma_planes: 2, bytes_per_sample: 2 }
        .store_bytes(12)
}

/// A HEIF file (including AVIF) can have both a decodable primary still and
/// timed images. Check the movie independently of the declared sequence brands.
fn still_heif(src: &[u8]) -> bool {
    let sequence = craft_image_codecs::ftyp_brands(src).any(|brand| {
        matches!(brand, b"msf1" | b"avis" | b"hevc" | b"hevx" | b"hevm" | b"hevs")
            || matches!(brand, b"avcs" | b"vvis" | b"evbs" | b"evms" | b"jpgs" | b"j2ks" | b"j2is" | b"jxss")
    });
    !sequence && craft_media::isobmff::boxes::boxes(src).all(|item| item.is_ok_and(|b| b.kind != b"moov" && b.kind != b"moof"))
}

/// The pinned AVIF reader decodes each dimg input separately. For one hue change
/// allow at most an 8 by 8 grid's worth of inputs, including alpha. This is a
/// limit of the importer, not the format. Never decode a repeated tile in a grid.
fn check_avif_grid(src: &[u8]) -> Option<()> {
    use craft_media::isobmff::boxes::{Reader, boxes, find};
    use std::collections::BTreeSet;

    let mut inputs = BTreeSet::new();
    for item in boxes(find(src, b"meta")?.get(4..)?) {
        let item = item.ok()?;
        if item.kind != b"iref" {
            continue;
        }
        let mut refs = Reader::new(item.payload);
        let (version, _) = refs.full_header().ok()?;
        let id = |r: &mut Reader<'_>| match version {
            0 => r.u16().ok().map(u32::from),
            1 => r.u32().ok(),
            _ => None,
        };
        for entry in boxes(refs.rest()) {
            let entry = entry.ok()?;
            if entry.kind != b"dimg" {
                continue;
            }
            let mut r = Reader::new(entry.payload);
            let grid = id(&mut r)?;
            let count = r.u16().ok()?;
            if count == 0 || inputs.len() + usize::from(count) > 64 {
                return None;
            }
            for _ in 0..count {
                if !inputs.insert((grid, id(&mut r)?)) {
                    return None;
                }
            }
        }
    }
    Some(())
}

const PNG_HEADER: usize = 8 + 12 + 13; // Signature and IHDR.

/// The encoder writes ICC and cICP. Only the three fixed-size declarations
/// the renderer also reads are copied verbatim, before any palette or data.
#[derive(Default)]
struct PngColour<'a> {
    chunks: [Option<&'a [u8]>; 3],
    icc: bool,
}

fn png_colour(src: &[u8]) -> Option<PngColour<'_>> {
    let mut chunks = src.get(PNG_HEADER..)?;
    let mut colour = PngColour::default();
    let mut past_header = false;
    loop {
        let kind = chunks.get(4..8)?;
        let size = u32::from_be_bytes(chunks.get(..4)?.try_into().ok()?) as usize;
        let (chunk, rest) = chunks.split_at_checked(size.checked_add(12)?)?;
        chunks = rest;
        let slot = match kind {
            b"IEND" => break,
            b"IDAT" | b"PLTE" => {
                past_header = true;
                continue;
            }
            b"gAMA" if size == 4 => Some(0),
            b"cHRM" if size == 32 => Some(1),
            b"sRGB" if size == 1 => Some(2),
            b"iCCP" if !colour.icc && size > 3 => {
                colour.icc = true;
                None
            }
            b"gAMA" | b"cHRM" | b"sRGB" | b"iCCP" => return None,
            _ => continue,
        };
        if past_header || slot.is_some_and(|i| colour.chunks[i].replace(chunk).is_some()) {
            return None;
        }
        let mut crc = flate2::Crc::new();
        crc.update(&chunk[4..8 + size]);
        if chunk[8 + size..] != crc.sum().to_be_bytes() {
            return None;
        }
    }
    if colour.icc && colour.chunks[2].is_some() {
        return None;
    }
    Some(colour)
}

/// A compressed profile can outgrow a tiny bitmap's pixel budget. Reopen just
/// the header with room for the renderer's 4 MiB ICC limit and decoder overhead.
/// Reserve the reader and the retained copy. Failed attempts stay charged.
fn read_png_profile(src: &[u8], limits: Limits, remaining: &mut u64) -> Option<Vec<u8>> {
    const MAX_PROFILE: u64 = 4 << 20;
    let max_alloc = (*remaining / 2).min(MAX_PROFILE + 64 * 1024);
    if max_alloc <= limits.max_alloc {
        return None;
    }
    *remaining -= 2 * max_alloc;
    let reader = craft_image_codecs::PngDecodeRows::new_streaming(src, &Limits { max_alloc, ..limits }).ok()?;
    let profile = reader.icc_profile()?;
    let size = profile.len() as u64;
    if size > MAX_PROFILE {
        return None;
    }
    *remaining += 2 * max_alloc.checked_sub(size)?;
    Some(profile.to_vec())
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

    fn bx(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut out = ((payload.len() + 8) as u32).to_be_bytes().to_vec();
        out.extend_from_slice(kind);
        out.extend_from_slice(payload);
        out
    }

    // Two AV1 samples made in memory. The primary item is the first sample
    // or a two-cell grid whose right-hand item is selected by the test.
    // AVIF §§2, 3 and 6.3, https://aomediacodec.github.io/av1-avif/latest-approved.html
    fn avif_with_track(width: u16, height: u16, right: Option<u16>) -> (Vec<u8>, Vec<u8>) {
        use craft_media::isobmff::{Av1Config, SampleEntry, boxes::boxes};
        use craft_video::av1::{Encoder, EncoderConfig, Frame};

        let mut enc = Encoder::new(EncoderConfig::new(width.into(), height.into(), 10, 1)).unwrap();
        let stride = usize::from(width);
        let pixels = stride * usize::from(height);
        let u = vec![90; pixels / 4];
        let v = vec![170; pixels / 4];
        let frames = [90, 150].map(|luma| {
            let y = vec![luma; pixels];
            let frame = Frame { y: &y, u: &u, v: &v, y_stride: stride, uv_stride: stride / 2 };
            enc.encode_with_key(&frame, right.is_some()).unwrap()
        });
        let config = enc.av1c();
        let entry = SampleEntry::av1(Av1Config::parse(&config).unwrap(), width, height);
        let mut file = crate::sketch::fixture::image_sequence(&[], entry, frames.each_ref().map(|p| (p.data.as_slice(), p.keyframe)));
        let top = |kind: &[u8; 4]| boxes(&file).map(Result::unwrap).find(|b| b.kind == kind).unwrap();
        let ftyp = top(b"ftyp").payload_range();
        let offset = top(b"mdat").payload_range().start;
        let movie = top(b"moov").offset;
        let moov = file.split_off(movie);
        file[ftyp].copy_from_slice(b"avif\0\0\0\0avifmif1miafMA1Bavio");

        let mut meta = vec![0; 4];
        let mut hdlr = [0; 25];
        hdlr[8..12].copy_from_slice(b"pict");
        meta.extend(bx(b"hdlr", &hdlr));
        let mut ispe = vec![0; 4];
        ispe.extend(u32::from(width).to_be_bytes());
        ispe.extend(u32::from(height).to_be_bytes());
        let mut props = bx(b"ispe", &ispe);
        props.extend(bx(b"pixi", &[0, 0, 0, 0, 3, 8, 8, 8]));
        props.extend(bx(b"av1C", &config));
        let mut items = vec![(b"av01", offset, frames[0].data.len())];
        if let Some(second) = right {
            let mut grid = vec![0, 0, 0, 1]; // One row, two columns.
            grid.extend((2 * width).to_be_bytes());
            grid.extend(height.to_be_bytes());
            items.push((b"av01", offset + frames[0].data.len(), frames[1].data.len()));
            items.push((b"grid", file.len() + 8, grid.len()));
            file.extend(bx(b"mdat", &grid));
            ispe[4..8].copy_from_slice(&(2 * u32::from(width)).to_be_bytes());
            props.extend(bx(b"ispe", &ispe));
            let mut inputs = vec![0, 3, 0, 2, 0, 1];
            inputs.extend(second.to_be_bytes());
            let mut refs = vec![0; 4];
            refs.extend(bx(b"dimg", &inputs));
            meta.extend(bx(b"iref", &refs));
        }
        let count = items.len() as u8;
        meta.extend(bx(b"pitm", &[0, 0, 0, 0, 0, count]));
        let mut iloc = vec![0, 0, 0, 0, 0x44, 0, 0, count];
        let mut iinf = vec![0, 0, 0, 0, 0, count];
        let mut ipma = vec![0, 0, 0, 0, 0, 0, 0, count];
        for (id, (kind, start, size)) in (1u8..).zip(items) {
            iloc.extend([0, id, 0, 0, 0, 1]);
            iloc.extend((start as u32).to_be_bytes());
            iloc.extend((size as u32).to_be_bytes());
            let mut info = vec![2, 0, 0, 0, 0, id, 0, 0];
            info.extend(kind);
            info.push(0);
            iinf.extend(bx(b"infe", &info));
            if kind == b"grid" {
                ipma.extend([0, id, 2, 4, 2]);
            } else {
                ipma.extend([0, id, 3, 1, 2, 0x83]);
            }
        }
        meta.extend(bx(b"iloc", &iloc));
        meta.extend(bx(b"iinf", &iinf));
        let mut iprp = bx(b"ipco", &props);
        iprp.extend(bx(b"ipma", &ipma));
        meta.extend(bx(b"iprp", &iprp));
        file.extend(bx(b"meta", &meta));
        (file, moov)
    }

    #[test]
    fn bitmap_hue_keeps_an_avif_sequence_even_with_a_decodable_primary_item() {
        let (still, track) = avif_with_track(32, 32, None);
        let mut declared = still.clone();
        declared[28..36].copy_from_slice(b"avismsf1");
        let mut animated = declared.clone();
        animated.extend_from_slice(&track);
        let mut unbranded = still.clone();
        unbranded.extend(track);
        for (src, convert) in [(still, true), (animated, false), (unbranded, false), (declared, false)] {
            // Confirm the primary image decodes even for the three protected containers.
            let decoded = craft_image_codecs::decode(&src).unwrap();
            assert_eq!(decoded.dimensions(), (32, 32));
            let mut doc = Document::new("AVIF");
            let (key, _, _) = crate::add_image(&mut doc, src.clone()).unwrap();
            let mut variants = Variants { remaining: 6 << 20, ..Default::default() };
            let result = variants.apply(&mut doc, &key, 120.0);
            let remaining = variants.remaining;
            assert_eq!(variants.apply(&mut doc, &key, 120.0), result);
            assert_eq!(variants.remaining, remaining);
            if convert {
                let png = doc.images[&result.unwrap()].bytes().unwrap();
                assert_eq!(craft_image_codecs::detect(&png), Some(Format::Png));
                let adjusted = craft_image_codecs::decode(&png).unwrap();
                assert_eq!(adjusted.dimensions(), decoded.dimensions());
                assert!(decoded.sample_normalized(0) > decoded.sample_normalized(1));
                assert!(adjusted.sample_normalized(1) > adjusted.sample_normalized(0));
                // One padded store and the PNG fit, but a second decode must be refused.
                assert_eq!((6 << 20) - remaining, 5_971_968 + png.len() as u64);
                assert!(variants.apply(&mut doc, &key, 240.0).is_none());
                let after_failure = variants.remaining;
                assert!(variants.apply(&mut doc, &key, 240.0).is_none());
                assert_eq!(variants.remaining, after_failure);
            } else {
                assert!(result.is_none());
                assert!(variants.apply(&mut doc, &key, 240.0).is_none());
                assert_eq!(variants.remaining, remaining);
                assert_eq!((6 << 20) - remaining, 64 * 1024);
                assert_eq!(doc.images.len(), 1);
            }
            assert_eq!(variants.inspections, 1);
            assert_eq!(doc.images[&key].bytes().unwrap().as_slice(), src);
        }
    }

    #[test]
    fn bitmap_hue_keeps_a_repeated_avif_tile_but_adjusts_distinct_tiles() {
        use crate::sketch::fixture::{artboard, document, page, rect, sketch_zip};
        use serde_json::json;

        let layers = [1.0, -1.0].map(|hue| {
            let mut layer = rect(if hue > 0.0 { "Left" } else { "Right" }, 0.0, 0.0, 128.0, 64.0);
            layer["_class"] = json!("bitmap");
            layer["image"] = json!({"_class": "MSJSONFileReference", "_ref": "images/shared"});
            layer["style"]["colorControls"] = json!({"_class": "colorControls", "isEnabled": true, "hue": hue});
            layer
        });
        let pages = [page("P", "Page", vec![artboard("A", "Board", 0.0, 0.0, 256.0, 128.0, layers.into())])];
        for right in [1, 2] {
            let (src, _) = avif_with_track(64, 64, Some(right));
            // Both inputs decode, including the grid with one tile shown twice.
            assert_eq!(craft_image_codecs::decode(&src).unwrap().dimensions(), (128, 64));
            let zip = sketch_zip("50.2", 103, document(&["P"]), &pages, &[("images/shared", &src)]);
            let (doc, warnings) = crate::sketch::import(&zip, "f").unwrap();
            let skipped = warnings.iter().any(|w| w.contains("hue") && w.contains("skipped") && w.contains("AVIF grid"));
            assert_eq!(skipped, right == 1, "{warnings:?}");
            assert_eq!(doc.images.len(), usize::from(right));
            for image in doc.images.values() {
                let bytes = image.bytes().unwrap();
                if right == 1 {
                    assert_eq!(bytes.as_slice(), src);
                } else {
                    assert_eq!(craft_image_codecs::detect(&bytes), Some(Format::Png));
                    assert_eq!(craft_image_codecs::decode(&bytes).unwrap().dimensions(), (128, 64));
                }
            }
        }
    }

    #[test]
    fn bitmap_hue_scales_the_av1_store_with_the_image() {
        // Even a 4:2:0 store for this frame needs more than 16 MiB.
        let (still, _) = avif_with_track(640, 480, None);
        let mut doc = Document::new("AVIF");
        let (source, _, _) = crate::add_image(&mut doc, still).unwrap();
        let key = Variants::default().apply(&mut doc, &source, 120.0).unwrap();
        let png = doc.images[&key].bytes().unwrap();
        assert_eq!(craft_image_codecs::detect(&png), Some(Format::Png));
        assert_eq!(craft_image_codecs::decode(&png).unwrap().dimensions(), (640, 480));
    }

    // Lengthen one UTF-16 description in FigCraft's generated Display P3 profile.
    // ICC.1:2022 §§7.3, 10.15. The colour transform itself is unchanged.
    fn large_profile_png() -> (Vec<u8>, Vec<u8>) {
        fn word(bytes: &[u8]) -> u32 {
            u32::from_be_bytes(bytes[..4].try_into().unwrap())
        }
        const EXTRA: u32 = 65536;
        fn grow(bytes: &mut [u8]) {
            let len = word(bytes) + EXTRA;
            bytes[..4].copy_from_slice(&len.to_be_bytes());
        }
        let mut icc = figcraft_doc::color::ColorProfile::DisplayP3.icc();
        let table_end = 132 + word(&icc[128..]) as usize * 12;
        let tags = &mut icc[132..table_end];
        let description = tags.chunks_exact(12).find(|t| &t[..4] == b"desc").unwrap();
        let at = word(&description[4..]) as usize;
        for tag in tags.chunks_exact_mut(12) {
            if &tag[..4] == b"desc" {
                grow(&mut tag[8..]);
            } else if word(&tag[4..]) as usize > at {
                grow(&mut tag[4..]);
            }
        }
        assert_eq!(&icc[at..at + 4], b"mluc");
        let text = at + word(&icc[at + 24..]) as usize;
        grow(&mut icc[at + 20..]);
        grow(&mut icc);
        icc.splice(text..text, [0, b'A'].into_iter().cycle().take(EXTRA as usize));
        let mut red = Image::from_u8(1, 1, craft_image_codecs::ChannelLayout::Rgb, vec![255, 0, 0]).unwrap();
        red.icc = Some(icc.clone());
        let png = craft_image_codecs::encode(&red, Format::Png, &EncodeOptions::default()).unwrap();
        assert!(png.len() < 4096 && icc.len() > 64 * 1024);
        (png, icc)
    }

    #[test]
    fn bitmap_hue_keeps_a_large_png_profile_on_a_tiny_bitmap() {
        let (png, icc) = large_profile_png();
        assert_eq!(craft_image_codecs::embedded_icc(&png).unwrap().as_ref(), Some(&icc));
        let mut doc = Document::new("Tiny Display P3");
        let (source, _, _) = crate::add_image(&mut doc, png).unwrap();
        let key = Variants::default().apply(&mut doc, &source, 120.0).unwrap();
        let adjusted = doc.images[&key].bytes().unwrap();
        assert!(png_colour(&adjusted).unwrap().icc);
        let decoded = craft_image_codecs::decode(&adjusted).unwrap();
        assert_eq!(decoded.data(), [0, 255, 0]);
        assert_eq!(decoded.icc.as_ref(), Some(&icc));
    }

    #[test]
    fn bitmap_hue_profile_retry_does_not_read_pixels_or_exceed_the_budget() {
        let (mut png, icc) = large_profile_png();
        // The IDAT stream is broken but the colour declaration is intact.
        let data = png.windows(4).position(|w| w == b"IDAT").unwrap() + 4;
        png[data] = 0;
        assert!(craft_image_codecs::decode(&png).is_err());
        let limits = Limits { max_alloc: 64 * 1024, ..Default::default() };
        let mut remaining = 1024 * 1024;
        assert_eq!(read_png_profile(&png, limits, &mut remaining).unwrap(), icc);
        assert!(remaining < 1024 * 1024);
        remaining = 64 * 1024;
        assert!(read_png_profile(&png, limits, &mut remaining).is_none());
    }

    fn assert_skipped(src: Vec<u8>, remaining: u64) {
        use figcraft_doc::color::{ImageScaleMode, Paint};
        use figcraft_doc::{Node, NodeKind};

        let mut doc = Document::new("No room for hue");
        let page = doc.first_page().unwrap();
        let (key, _, _) = crate::add_image(&mut doc, src.clone()).unwrap();
        let id = doc.alloc_id();
        let mut node = Node::new(id, NodeKind::Rectangle, "Tiny", 1.0, 1.0);
        node.fills = vec![Paint::image(key.clone(), ImageScaleMode::Fill)];
        doc.insert(node, page, None).unwrap();
        let mut warnings = Warnings::default();
        let variants = Variants { remaining, ..Default::default() };
        apply_variants(&mut doc, &[(id, 120.0)], &mut warnings, variants);
        assert!(warnings.seen().any(|w| w.contains("hue") && w.contains("skipped")));
        assert!(used_images(&doc).iter().eq([&key]));
        assert_eq!(doc.images[&key].bytes().unwrap().as_slice(), src);
    }

    #[test]
    fn bitmap_hue_keeps_the_original_when_the_profile_does_not_fit() {
        // Enough to decode the pixel and store a plain PNG, too little for the ICC profile.
        assert_skipped(large_profile_png().0, 68 * 1024);
    }

    #[test]
    fn bitmap_hue_keeps_the_original_when_the_av1_store_does_not_fit() {
        assert_skipped(avif_with_track(32, 32, None).0, 1 << 20);
    }

    #[test]
    fn bitmap_hue_rejects_duplicate_late_or_damaged_png_profiles() {
        let (mut png, _) = large_profile_png();
        let at = png.windows(4).position(|w| w == b"iCCP").unwrap() - 4;
        let end = at + 12 + u32::from_be_bytes(png[at..at + 4].try_into().unwrap()) as usize;
        let mut duplicate = png.clone();
        duplicate.splice(at..at, png[at..end].iter().copied());
        assert!(png_colour(&duplicate).is_none());
        let mut late = png.clone();
        let profile: Vec<_> = late.drain(at..end).collect();
        let iend = late.len() - 12;
        late.splice(iend..iend, profile);
        assert!(png_colour(&late).is_none());
        png[end - 1] ^= 1;
        assert!(png_colour(&png).is_none());
    }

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
    fn bitmap_hue_does_not_charge_another_angle_for_a_rejected_source() {
        use craft_heif::testdata::{Spec, build};

        let mut doc = Document::new("One rejected source and one still");
        let mut heic = build(&Spec::new(32, 32, &|_, _| [90, 90, 170]));
        heic[20..24].copy_from_slice(b"msf1");
        let (sequence, _, _) = crate::add_image(&mut doc, heic).unwrap();
        let red = Image::from_u8(1, 1, craft_image_codecs::ChannelLayout::Rgb, vec![255, 0, 0]).unwrap();
        let png = craft_image_codecs::encode(&red, Format::Png, &EncodeOptions::default()).unwrap();
        let (still, _, _) = crate::add_image(&mut doc, png).unwrap();

        // Room to inspect the HEIC once and convert the PNG once.
        let mut hues = Variants { remaining: 132 * 1024, ..Default::default() };
        assert!(hues.apply(&mut doc, &sequence, 120.0).is_none());
        let left = hues.remaining;
        assert!(left < 132 * 1024);
        assert!(hues.apply(&mut doc, &sequence, 240.0).is_none());
        assert_eq!(hues.remaining, left);
        assert_eq!(hues.inspections, 1);
        let key = hues.apply(&mut doc, &still, 120.0).unwrap();
        let bytes = doc.images[&key].bytes().unwrap();
        assert_eq!(craft_image_codecs::decode(&bytes).unwrap().data(), [0, 255, 0]);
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
        assert_eq!(hues.inspections, 1);
        assert!(hues.apply(&mut doc, &key, 60.0).is_none());
        let left = hues.remaining;
        assert_eq!(hues.apply(&mut doc, &key, 120.0), Some(green));
        assert_eq!(hues.remaining, left);
        assert_eq!(doc.images.len(), 3);
    }
}
