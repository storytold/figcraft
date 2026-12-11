//! Import externally rendered PNGs by original image SHA-1 and exact slider values.
use super::{MAX_BYTES, MAX_COUNT, MAX_TOTAL, valid_reference};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use figcraft_color::{ImageFilters, Paint, PaintKind};
use figcraft_doc::{Document, ImageData, NodeKind, StyleKind};
use figcraft_format::rest::SourceRenditions;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub(in crate::cmd::edit) fn renditions(rows: Option<&Value>) -> Result<SourceRenditions, &'static str> {
    let mut variants = SourceRenditions::default();
    let Some(rows) = rows else { return Ok(variants) };
    let rows = rows.as_array().filter(|a| a.len() <= MAX_COUNT).ok_or("imageRenditions must contain at most 128 entries")?;
    let mut budget = MAX_TOTAL;
    let mut pixels = super::MAX_RENDITION_PIXELS;
    let mut scratch = Document::new("Renditions");
    for row in rows {
        let original = row["imageRef"].as_str().filter(|s| valid_reference(s)).ok_or("imageRenditions needs the original SHA-1 imageRef")?;
        let fields = row["filters"].as_object().ok_or("imageRenditions needs the source filter settings")?;
        if fields.iter().any(|(k, v)| {
            !matches!(k.as_str(), "exposure" | "contrast" | "saturation" | "temperature" | "tint" | "highlights" | "shadows")
                || !v.as_f64().is_some_and(|n| (-1.0..=1.0).contains(&n))
        }) {
            return Err("imageRenditions contains unknown or invalid filter settings");
        }
        let filters: ImageFilters = serde_json::from_value(row["filters"].clone()).map_err(|_| "invalid imageRenditions filters")?;
        if filters.is_identity() {
            return Err("imageRenditions needs at least one nonzero filter");
        }
        let limit = budget.min(MAX_BYTES);
        let b64 = row["data"].as_str().filter(|s| s.len() <= limit.div_ceil(3) * 4).ok_or("imageRenditions exceeds the paste byte limit")?;
        let raw = STANDARD.decode(b64).map_err(|_| "imageRenditions data must be a base64 PNG")?;
        if raw.len() > limit || !raw.starts_with(b"\x89PNG\r\n\x1a\n") || !ImageData::is_still_png_or_jpeg(&raw) {
            return Err("imageRenditions requires still PNG images within the byte limit");
        }
        budget -= raw.len();
        let (hash, w, h) = figcraft_format::add_image(&mut scratch, raw).map_err(|_| "imageRenditions contains an unreadable PNG")?;
        let count = u64::from(w) * u64::from(h);
        if count > 64_000_000 || count > pixels {
            return Err("imageRenditions exceeds the decoded pixel limit");
        }
        pixels -= count;
        let data = scratch.images.remove(&hash).ok_or("imageRenditions has no image pixels")?;
        if !figcraft_render::images::get(&hash, Some(&data), &ImageFilters::NONE, scratch.color_profile)
            .is_some_and(|pm| (pm.width(), pm.height()) == (w, h))
        {
            return Err("imageRenditions contains an unreadable full-resolution PNG");
        }
        variants.insert(original.to_owned(), filters.with_inverted_tint(), hash, data)?;
    }
    Ok(variants)
}

/// Attach explicit source-rendered appearances to matching paints, including hidden fills,
/// vector regions, text runs and styles. All rows are validated before changing the document.
pub fn apply_renditions(doc: &mut Document, rows: &Value) -> Result<usize, &'static str> {
    let variants = renditions(Some(rows))?;
    if rows.as_array().is_some_and(Vec::is_empty) {
        return Ok(0);
    }
    let settings = variants.filter_keys();
    let styles = doc.styles.iter().flat_map(|style| match &style.kind {
        StyleKind::Paint { paints } => paints.as_slice(),
        StyleKind::Text { style, .. } => style.fills.as_deref().unwrap_or_default(),
        _ => &[],
    });
    let candidates: BTreeSet<_> = doc
        .nodes()
        .flat_map(super::super::clipboard::layer_paints)
        .chain(styles)
        .filter_map(|p| {
            let PaintKind::Image(img) = &p.kind else { return None };
            (!img.filters.model.is_native() && settings.contains(&img.filters.rendition_settings().with_inverted_tint().key())).then_some(&img.image)
        })
        .collect();
    let mut originals = BTreeMap::new();
    for key in candidates {
        let Some(data) = doc.images.get(key) else { continue };
        let Some(raw) = data.bytes() else { continue };
        if !ImageData::is_still_png_or_jpeg(&raw) {
            continue;
        }
        let reference = figcraft_format::fig::image_reference(&raw);
        if variants.contains_source(&reference) {
            originals.insert(key.clone(), (reference, (data.width, data.height)));
        }
    }
    let mut assets = BTreeMap::new();
    let mut count = 0;
    let mut apply = |paints: &mut [Paint]| {
        for p in paints {
            if let PaintKind::Image(img) = &mut p.kind
                && let Some((reference, size)) = originals.get(&img.image)
                && let Some((rendition, data)) = variants.matching(reference, &img.image, *size, img.filters)
            {
                assets.entry(rendition.image.clone()).or_insert(data);
                img.rendition = Some(rendition);
                count += 1;
            }
        }
    };
    // Keep unrelated nodes shared with the undo snapshot.
    let ids: Vec<_> = doc
        .nodes()
        .filter_map(|n| {
            let mut hashes = BTreeSet::new();
            figcraft_doc::node_images(n, &mut hashes);
            hashes.iter().any(|k| originals.contains_key(k)).then_some(n.id)
        })
        .collect();
    for id in ids {
        let Some(n) = doc.node_mut(id) else { continue };
        apply(&mut n.fills);
        apply(&mut n.strokes);
        match &mut n.kind {
            NodeKind::Vector { network } => {
                for fills in network.regions.iter_mut().filter_map(|r| r.fills.as_mut()) {
                    apply(fills);
                }
            }
            NodeKind::Text(t) => {
                let t = &mut **t;
                for style in std::iter::once(&mut t.style).chain(t.runs.iter_mut().map(|r| &mut r.style)) {
                    if let Some(fills) = &mut style.fills {
                        apply(fills);
                    }
                }
            }
            _ => {}
        }
    }
    for style in &mut doc.styles {
        match &mut style.kind {
            StyleKind::Paint { paints } => apply(paints),
            StyleKind::Text { style, .. } => {
                if let Some(fills) = &mut style.fills {
                    apply(fills);
                }
            }
            _ => {}
        }
    }
    doc.images.extend(assets);
    Ok(count)
}
