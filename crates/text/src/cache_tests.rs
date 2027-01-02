//! The text layout cache: equal texts share a layout, unequal ones never do.

use std::sync::Arc;

use figcraft_doc::{LetterSpacing, TextData};

use crate::{clear_layout_cache, layout_cached, layout_generation};

#[test]
fn equal_texts_share_a_layout_and_unequal_ones_never_do() {
    let g0 = layout_generation();
    let t1 = TextData::new("Cached text");
    let a = layout_cached(&t1, Some(100.0), None);
    let b = layout_cached(&t1.clone(), Some(100.0), None);
    // Fonts loading elsewhere may clear the cache in between; then a fresh layout is right too.
    assert!(Arc::ptr_eq(&a, &b) || layout_generation() != g0, "a cache hit");
    // Same characters, family, style and size (the cheap fingerprint), different spacing.
    let mut t2 = t1.clone();
    t2.style.letter_spacing = LetterSpacing::Pixels(5.0);
    assert!(!Arc::ptr_eq(&a, &layout_cached(&t2, Some(100.0), None)));
    // Another box is another layout.
    assert!(!Arc::ptr_eq(&a, &layout_cached(&t1, Some(50.0), None)));
    // Texts that never equal themselves (NaN) are laid out each time without piling up.
    let mut nan = t1.clone();
    nan.paragraph_spacing = f64::NAN;
    for _ in 0..50 {
        let _ = layout_cached(&nan, None, None);
    }
}

#[test]
fn clearing_bumps_the_generation() {
    let g = layout_generation();
    clear_layout_cache();
    assert!(layout_generation() > g);
}

#[test]
fn a_layout_begun_before_the_fonts_changed_is_not_kept() {
    let t = TextData::new("Laid out with the fonts of before");
    let started = layout_generation();
    let stale = Arc::new(crate::layout(&t, None, None));
    // Fonts change (and the cache clears) while that layout was being made.
    clear_layout_cache();
    let kept = crate::store_layout(crate::fingerprint(&t, None, None), &t, (None, None), stale.clone(), started);
    assert!(Arc::ptr_eq(&stale, &kept), "the caller still gets its layout");
    assert!(!Arc::ptr_eq(&stale, &layout_cached(&t, None, None)), "but later lookups don't");
}

#[test]
fn admission_uses_the_net_bytes_after_a_bucket_eviction() {
    use crate::{BUCKET_MAX, LAYOUT_CACHE_BYTES, LayoutCache, TextLayout};
    let mut cache = LayoutCache::default();
    let layout = Arc::new(TextLayout::default());
    let text = TextData::new("sample");
    let size = LAYOUT_CACHE_BYTES / BUCKET_MAX;
    for width in 0..BUCKET_MAX {
        cache.insert(1, &text, (Some(width as u64), None), &layout, size);
    }
    assert_eq!(cache.bytes, LAYOUT_CACHE_BYTES);
    cache.insert(1, &text, (Some(1), None), &layout, size);
    assert_eq!(cache.len, BUCKET_MAX);
    assert_eq!(cache.buckets[&1][0].w, Some(0));
    cache.insert(1, &text, (None, None), &layout, size);
    assert_eq!((cache.len, cache.bytes), (BUCKET_MAX, LAYOUT_CACHE_BYTES));
    assert!(cache.buckets[&1].iter().all(|entry| entry.w != Some(0)));
    cache.insert(2, &text, (None, None), &layout, LAYOUT_CACHE_BYTES + 1);
    assert!(!cache.buckets.contains_key(&2));
    cache.insert(2, &text, (None, None), &layout, 1);
    assert_eq!((cache.len, cache.bytes), (1, 1));
}

#[test]
fn the_cache_charges_the_flattened_path_as_well_as_the_path_string() {
    let mut text = TextData::new("sample");
    text.path = Some(Box::new(figcraft_doc::TextPath { d: "M0 0L10 0L10 10".into(), ..Default::default() }));
    let mut layout = crate::TextLayout::default();
    let base = crate::cost(&text, &layout);
    layout.on_path = crate::OnPath::new(text.path.as_deref().unwrap(), 0.0, 0.0);
    let bytes = crate::cost(&text, &layout);
    assert!(bytes >= base + 3 * (std::mem::size_of::<figcraft_geom::Point>() + std::mem::size_of::<f64>()));
}

#[test]
fn a_layout_larger_than_a_bucket_share_is_still_kept() {
    use crate::{LAYOUT_CACHE_BYTES, LayoutCache, TextLayout};
    let mut cache = LayoutCache::default();
    let layout = Arc::new(TextLayout::default());
    let text = TextData::new("a long pasted document");
    cache.insert(1, &text, (None, None), &layout, 1);
    // Bigger than the old per-entry limit: kept (the smaller entry makes room), and found again.
    cache.insert(2, &text, (None, None), &layout, 64 << 20);
    assert!(cache.buckets[&2].iter().any(|c| c.is_for(&text, None, None)));
    assert_eq!(cache.bytes, (64 << 20) + 1);
    cache.insert(3, &text, (None, None), &layout, LAYOUT_CACHE_BYTES);
    assert_eq!((cache.len, cache.bytes), (1, LAYOUT_CACHE_BYTES));
    assert!(cache.buckets.contains_key(&3) && !cache.buckets.contains_key(&2));
}

#[test]
fn a_text_with_many_features_laid_out_at_many_widths_stays_within_the_byte_limit() {
    use crate::{LAYOUT_CACHE_BYTES, LayoutCache, TextLayout, cost};
    let mut text = TextData::new("sample");
    for i in 0..40_000u32 {
        text.features.insert(format!("{i:06}"), true);
    }
    let layout = Arc::new(TextLayout::default());
    let bytes = cost(&text, &layout);
    assert!(bytes > 40_000 * 96, "the features map is charged to the entry: {bytes}");
    let mut cache = LayoutCache::default();
    let mut restarted = false;
    for width in 0..100u64 {
        cache.insert(width, &text, (Some(width), None), &layout, cost(&text, &layout));
        assert!(cache.bytes <= LAYOUT_CACHE_BYTES);
        restarted |= cache.len < width as usize + 1;
    }
    assert!(restarted, "about 100 entries of several MiB each pass the limit, so the cache restarted");
}
