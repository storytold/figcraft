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
