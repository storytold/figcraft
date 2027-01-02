//! The text layout cache: equal texts share a layout, unequal ones never do.

use std::sync::Arc;

use figcraft_doc::color::{Color, ColorStop, Gradient, GradientKind, ImagePaint, ImageRendition, ImageScaleMode, Paint, PaintKind};
use figcraft_doc::{LetterSpacing, Mention, TextData, TextPath, TextStyle};

use crate::{
    BUCKET_MAX, Cached, LONG_TEXT, LayoutCache, Shard, TextLayout, clear_layout_cache, fingerprint, layout_cached, layout_generation, weight,
};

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

fn entry(t: &TextData, bytes: usize) -> Cached {
    Cached { text: t.clone(), w: None, h: None, layout: Arc::new(TextLayout::default()), bytes }
}

/// Ask for a text, keeping a layout of `bytes` bytes if it isn't there. Whether it had to be made.
fn ask(cache: &LayoutCache, t: &TextData, bytes: usize, limit: usize) -> bool {
    let (key, made) = (fingerprint(t, None, None), !holds(cache, t));
    if made {
        cache.make_room(key, bytes, limit);
        cache.part(key, t).change(|s| s.insert(key, entry(t, bytes)));
    }
    made
}

fn holds(cache: &LayoutCache, t: &TextData) -> bool {
    let key = fingerprint(t, None, None);
    cache.part(key, t).read().get(key, t, None, None).is_some()
}

fn total(cache: &LayoutCache) -> usize {
    cache.0.iter().map(|p| p.bytes()).sum()
}

fn labels(n: usize) -> Vec<TextData> {
    (0..n).map(|i| TextData::new(format!("text {i}"))).collect()
}

fn long(i: usize) -> TextData {
    TextData::new(format!("{i} {}", "a".repeat(LONG_TEXT)))
}

#[test]
fn a_page_over_the_limit_keeps_most_of_its_layouts() {
    // A quarter more texts than fit, asked for in the same order each time, as a render does.
    let (limit, texts) = (4_000, labels(500));
    let cache = LayoutCache::default();
    let mut redone = 0;
    for pass in 0..6 {
        for t in &texts {
            redone += usize::from(ask(&cache, t, 10, limit) && pass > 0);
            assert!(holds(&cache, t), "the layout just made stays");
            assert!(total(&cache) <= limit, "within the limit");
        }
    }
    let asked = 5 * texts.len();
    assert!(redone > 0 && redone < asked * 3 / 4, "{redone} of {asked} laid out again");
    for shard in cache.0.iter().map(|p| p.read()) {
        let kept: Vec<_> = shard.buckets.values().flatten().collect();
        assert_eq!((kept.len(), kept.iter().map(|c| c.bytes).sum()), (shard.keys.len(), shard.bytes), "the counts follow");
    }
}

#[test]
fn long_texts_that_fit_together_all_stay() {
    // All in one part of the cache, where they take most of what the parts hold together.
    let (limit, cache) = (1_600, LayoutCache::default());
    let texts: Vec<_> = (0..10).map(long).collect();
    assert!(texts.iter().all(|t| ask(&cache, t, 150, limit)));
    assert!(texts.iter().all(|t| holds(&cache, t)));
}

#[test]
fn editing_a_long_text_does_not_push_the_labels_out() {
    let (limit, page) = (1_000, labels(50));
    let cache = LayoutCache::default();
    page.iter().for_each(|t| assert!(ask(&cache, t, 10, limit)));
    // Each edit makes another layout.
    (0..50).for_each(|i| assert!(ask(&cache, &long(i), 200, limit)));
    assert!(page.iter().all(|t| holds(&cache, t)) && total(&cache) <= limit);
}

#[test]
fn a_layout_over_the_limit_stays_until_the_next_one() {
    let cache = LayoutCache::default();
    let page = labels(4);
    page.iter().take(3).for_each(|t| assert!(ask(&cache, t, 10, 100)));
    // Each edit of a very long text makes another: they replace each other instead of piling up.
    for t in (0..3).map(long) {
        assert!(ask(&cache, &t, 1_000, 100) && holds(&cache, &t) && total(&cache) == 1_000);
    }
    assert!(ask(&cache, &page[3], 10, 100) && holds(&cache, &page[3]) && total(&cache) == 10);
}

#[test]
fn a_layout_that_is_not_kept_pushes_nothing_out() {
    let (limit, page) = (1_000, labels(50));
    let cache = LayoutCache::default();
    page.iter().for_each(|t| assert!(ask(&cache, t, 20, limit)));
    let store = |t: &TextData, started| cache.store(fingerprint(t, None, None), t, (None, None), &Arc::default(), started, limit);
    // Another thread kept it meanwhile.
    store(&page[0], layout_generation());
    assert!(page.iter().all(|t| holds(&cache, t)), "one that is there already");
    // Begun with the fonts of before.
    store(&TextData::new("stale"), u64::MAX);
    assert!(page.iter().all(|t| holds(&cache, t)), "one whose fonts changed");
}

#[test]
fn a_gradients_stops_count() {
    let weigh = |edit: &dyn Fn(&mut TextStyle)| {
        let mut t = TextData::new("sample");
        edit(&mut t.style);
        weight(&t, &TextLayout::default())
    };
    let gradient = |stops: usize| {
        let mut g = Gradient::default_for(GradientKind::Linear, Color::BLACK);
        g.stops = vec![g.stops[0]; stops];
        vec![Paint { kind: PaintKind::Gradient(g), ..Paint::solid(Color::BLACK) }]
    };
    let mention = |fills| Some(Box::new(Mention { fills: Some(fills), ..Default::default() }));
    let stops = 10_000 * size_of::<ColorStop>();
    assert!(weigh(&|s| s.fills = Some(gradient(10_000))) > weigh(&|s| s.fills = Some(gradient(0))) + stops / 2, "a gradient's stops");
    assert!(weigh(&|s| s.mention = mention(gradient(10_000))) > weigh(&|s| s.mention = mention(gradient(0))) + stops / 2, "what a mention replaced");
}

#[test]
fn what_a_path_was_flattened_to_counts() {
    // The same path, drawn small and large: as long to write, but not as many points.
    let weigh = |d: &str| {
        let mut t = TextData::new("sample");
        t.path = Some(Box::new(TextPath { d: d.into(), ..Default::default() }));
        let points = figcraft_geom::measure::polylines(&t.path.as_ref().unwrap().path()).unwrap()[0].points.len();
        (weight(&t, &crate::layout(&t, None, None)), points * size_of::<[f64; 3]>())
    };
    let ((small, _), (large, points)) = (weigh("M0 0C0 1e1 1e1 1e1 1e1 0"), weigh("M0 0C0 1e7 1e7 1e7 1e7 0"));
    assert!(points > 100_000 && large > small + points / 2, "{large} against {small}, with {points} bytes of points");
}

#[test]
fn every_name_a_text_holds_counts() {
    fn image(s: &mut TextStyle, edit: impl Fn(&mut ImagePaint)) {
        let mut p = Paint::image("hash", ImageScaleMode::Fill);
        if let PaintKind::Image(i) = &mut p.kind {
            edit(i);
        }
        s.fills = Some(vec![p]);
    }
    fn mention(s: &mut TextStyle, m: Mention) {
        s.mention = Some(Box::new(m));
    }
    type Edit = fn(&mut TextData, String);
    let names: [(&str, Edit); 14] = [
        ("characters", |t, s| t.characters = s),
        ("feature", |t, s| t.features = [(s, true)].into()),
        ("path", |t, s| t.path = Some(Box::new(TextPath { d: s, ..Default::default() }))),
        ("font", |t, s| t.style.font_family = s),
        ("font style", |t, s| t.style.font_style = s),
        ("link", |t, s| t.style.link = Some(s)),
        ("text style", |t, s| t.style.style_id = Some(s)),
        ("axis", |t, s| t.style.variations = [(s, 1.0)].into()),
        ("image", |t, s| image(&mut t.style, |i| i.image = s.clone())),
        ("description", |t, s| image(&mut t.style, |i| i.alt = s.clone())),
        ("rendition", |t, s| {
            image(&mut t.style, |i| {
                i.rendition = Some(Box::new(ImageRendition { original: s.clone(), filters: Default::default(), image: String::new() }))
            });
        }),
        ("mention", |t, s| mention(&mut t.style, Mention { name: s, ..Default::default() })),
        ("mention's font style", |t, s| mention(&mut t.style, Mention { font_style: s, ..Default::default() })),
        ("mention's axis", |t, s| mention(&mut t.style, Mention { variations: [(s, 1.0)].into(), ..Default::default() })),
    ];
    let missed = names.iter().filter(|(_, edit)| {
        let weigh = |len: usize| {
            let mut t = TextData::default();
            edit(&mut t, "a".repeat(len));
            weight(&t, &TextLayout::default())
        };
        weigh(10_000) < weigh(1) + 9_000
    });
    assert_eq!(missed.map(|(name, _)| *name).collect::<Vec<_>>(), [""; 0]);
}

#[test]
fn texts_that_never_equal_themselves_stay_few() {
    let mut shard = Shard::default();
    (0..50).for_each(|_| shard.insert(0, entry(&TextData::new("sample"), 10)));
    assert!(shard.keys.len() == BUCKET_MAX && shard.bytes == 10 * BUCKET_MAX);
}

#[test]
fn clearing_forgets_every_layout() {
    // Enough texts for every part of the cache, and a long one.
    let mut texts: Vec<_> = (0..200).map(|i| TextData::new(format!("Forgotten {i}"))).collect();
    texts.push(long(0));
    let before: Vec<_> = texts.iter().map(|t| layout_cached(t, None, None)).collect();
    clear_layout_cache();
    for (t, old) in texts.iter().zip(&before) {
        assert!(!Arc::ptr_eq(old, &layout_cached(t, None, None)), "a layout from before the clear");
    }
}
