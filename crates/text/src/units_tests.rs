//! Text animated by line, word or character: each unit plays the clip in turn, a stagger apart,
//! and an edit to the text keeps the clip with the animation following the new units.

use figcraft_doc::anim::motion::{Clip, ClipKind, ClipMode, Ease, TextSplit, evaluate};
use figcraft_doc::{Document, NodeId, NodeKind, TextData};

/// The default face once system fonts are indexed, or None (skip) on a machine without fonts.
fn face() -> Option<std::sync::Arc<crate::Face>> {
    crate::scan_system_fonts();
    crate::db().write().unwrap_or_else(std::sync::PoisonError::into_inner).default_face()
}

fn fonts() -> bool {
    let ok = face().is_some();
    if !ok {
        eprintln!("no fonts; skipping");
    }
    ok
}

/// A 20 px text layer in the default face with one clip split by `split`, 200 ms linear, each unit
/// 100 ms after the last (a slide in comes 100 px from below, a fade in from transparent).
fn doc(text: &str, kind: ClipKind, split: TextSplit) -> (Document, NodeId, NodeId) {
    let mut d = Document::new("t");
    let page = d.first_page().unwrap();
    let mut t = TextData::new(text);
    if let Some(f) = face() {
        (t.style.font_family, t.style.font_style) = (f.family.clone(), f.style.clone());
    }
    t.style.font_size = 20.0;
    let id = d.create(page, NodeKind::Text(t.into()), "Title", 0.0, 0.0, 400.0, 40.0).unwrap();
    let mut c = Clip::new(kind, ClipMode::In).dur(200).ease(Ease::Linear).split_by(split);
    c.stagger_ms = 100;
    d.node_mut(id).unwrap().motion.clips.push(c);
    (d, page, id)
}

/// The vertical offset of each glyph's unit at `t_ms`, by the char it starts at.
fn lifts(d: &Document, page: NodeId, id: NodeId, t_ms: f64) -> Vec<(usize, f64)> {
    let out = evaluate(d, page, t_ms);
    let (l, _) = crate::layout_node(out.node(id).unwrap()).unwrap();
    l.glyphs.iter().map(|g| (g.char_start, g.warp.as_coeffs()[5])).collect()
}

/// The offset of the word whose chars are `range`.
fn word(lifts: &[(usize, f64)], range: std::ops::Range<usize>) -> f64 {
    lifts.iter().find(|(c, _)| range.contains(c)).map(|(_, y)| *y).unwrap()
}

#[test]
fn each_word_slides_in_one_stagger_after_the_last() {
    if !fonts() {
        return;
    }
    let (d, page, id) = doc("one two three", ClipKind::Position, TextSplit::Word);
    // Halfway: the first word has arrived, the second is on its way, the third has barely left.
    let mid = lifts(&d, page, id, 250.0);
    let (one, two, three) = (word(&mid, 0..3), word(&mid, 4..7), word(&mid, 8..13));
    assert!(one.abs() < 1e-6 && one < two && two < three && three < 100.0, "{one} {two} {three}");
    // The letters of a word move together.
    assert!(mid.iter().filter(|(c, _)| (8..13).contains(c)).all(|(_, y)| (y - three).abs() < 1e-9));
    // Before the clip every word waits away from its place; after it, the text is as laid out.
    assert!(lifts(&d, page, id, 0.0).iter().filter(|(c, _)| ![3, 7].contains(c)).all(|(_, y)| (y - 100.0).abs() < 1e-6));
    assert!(lifts(&d, page, id, 1000.0).iter().all(|(_, y)| y.abs() < 1e-6));
    // The document's own text never moves: only an evaluated copy does.
    let (l, _) = crate::layout_node(d.node(id).unwrap()).unwrap();
    assert!(l.glyphs.iter().all(|g| g.warp == figcraft_geom::Affine::IDENTITY));
    // The moved words stay inside what is drawn.
    let out = evaluate(&d, page, 0.0);
    let (moved, _) = crate::layout_node(out.node(id).unwrap()).unwrap();
    assert!(moved.ink_bounds().unwrap().y1 > l.ink_bounds().unwrap().y1 + 50.0);
}

#[test]
fn an_edited_text_keeps_its_clip_and_the_new_words_follow() {
    if !fonts() {
        return;
    }
    let (mut d, page, id) = doc("one two", ClipKind::Position, TextSplit::Word);
    assert_eq!(crate::unit_count(d.node(id).unwrap(), TextSplit::Word), 2);
    if let NodeKind::Text(t) = &mut d.node_mut(id).unwrap().kind {
        t.characters = "one two three four".into();
    }
    let n = d.node(id).unwrap();
    assert_eq!(n.motion.clips.len(), 1, "the edit kept the clip");
    assert_eq!(crate::unit_count(n, TextSplit::Word), 4);
    let mid = lifts(&d, page, id, 300.0);
    assert!(word(&mid, 8..13) < word(&mid, 14..18), "the new last word comes after the third");
}

#[test]
fn units_by_character_and_line() {
    if !fonts() {
        return;
    }
    let (d, _, id) = doc("ab c\nde", ClipKind::Opacity, TextSplit::Character);
    let n = d.node(id).unwrap();
    assert_eq!(crate::unit_count(n, TextSplit::Character), 5, "spaces and breaks are no unit");
    assert_eq!(crate::unit_count(n, TextSplit::Word), 3);
    assert_eq!(crate::unit_count(n, TextSplit::Line), 2);
    assert_eq!(crate::unit_count(n, TextSplit::Layer), 1);
}

#[test]
fn characters_fade_in_one_after_another() {
    if !fonts() {
        return;
    }
    let (mut d, page, id) = doc("abc", ClipKind::Opacity, TextSplit::Character);
    d.node_mut(id).unwrap().fills = vec![figcraft_doc::color::Paint::solid(figcraft_doc::color::Color::BLACK)];
    let out = evaluate(&d, page, 150.0);
    let (l, _) = crate::layout_node(out.node(id).unwrap()).unwrap();
    let n = out.node(id).unwrap();
    let opacity = |i: usize| {
        let g = l.glyphs.iter().find(|g| g.char_start == i).unwrap();
        l.styles[g.style].fills.as_ref().unwrap_or(&n.fills).first().map_or(1.0, |p| p.opacity)
    };
    assert!(opacity(0) > opacity(1) && opacity(1) > opacity(2), "{} {} {}", opacity(0), opacity(1), opacity(2));
}

/// The distinct words of `text`, as the word animation cuts it.
fn words(text: &str) -> Vec<String> {
    words_by(crate::units::word_numbers, text)
}

/// The distinct words of `text`, as the browser build's word animation cuts it.
fn browser_words(text: &str) -> Vec<String> {
    words_by(|chars| crate::units::word_numbers_by(crate::units::browser_word_segmenter(), true, chars), text)
}

fn words_by(word_numbers: impl Fn(&[char]) -> Vec<usize>, text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let numbers = word_numbers(&chars);
    let mut out: Vec<String> = Vec::new();
    let mut last = 0;
    for (c, n) in chars.iter().zip(numbers) {
        if c.is_whitespace() {
            continue;
        }
        if n != last {
            out.push(String::new());
            last = n;
        }
        if let Some(w) = out.last_mut() {
            w.push(*c);
        }
    }
    out
}

#[test]
fn words_keep_their_punctuation_and_split_scripts_without_spaces() {
    assert_eq!(words("Hello, world (see) foo-bar."), ["Hello,", "world", "(see)", "foo-bar."]);
    // Chinese, Japanese and Thai write no spaces between words: the segmenter's dictionaries find them.
    for text in ["我喜欢吃苹果", "私は学生です", "สวัสดีครับ"] {
        let n = words(text).len();
        assert!(n > 1 && n < text.chars().count(), "{text}: {:?}", words(text));
    }
    assert!(words("").is_empty() && words("   ").is_empty());
}

#[test]
fn the_browser_build_finds_thai_words_and_chinese_characters() {
    assert_eq!(browser_words("Hello, world (see) foo-bar."), ["Hello,", "world", "(see)", "foo-bar."]);
    let thai = browser_words("สวัสดีครับ");
    assert!(thai.len() > 1 && thai.len() < "สวัสดีครับ".chars().count(), "{thai:?}");
    // No dictionary for Chinese: each character is a word, and the punctuation keeps to the one before it.
    assert_eq!(browser_words("我喜欢，苹果"), ["我", "喜", "欢，", "苹", "果"]);
    // The desktop build has that dictionary, so it never animates them by character.
    assert!(!crate::words_by_character("我喜欢吃苹果"));
}

#[test]
fn the_browser_build_keeps_full_width_words_and_numbers_whole() {
    assert_eq!(browser_words("ＡＢＣ １２３４ 東京ｶﾞ"), ["ＡＢＣ", "１２３４", "東", "京", "ｶﾞ"]);
    // Only Chinese and Japanese text takes the browser's by-character note.
    assert!("ＡＢＣ１２３４".chars().all(|c| !crate::breaks::han_or_kana(c)));
    assert!("東京かなカナｶ".chars().all(crate::breaks::han_or_kana));
}

#[test]
fn punctuation_between_words_without_spaces_keeps_them_apart() {
    assert_eq!(words("你好，世界。"), ["你好，", "世界。"]);
    // Each word follows a punctuation mark or a bracket: none takes in the word before it.
    for (text, starts) in [("今日は、晴れです。", ["今日", "晴れ"]), ("我说「你好」吧", ["我", "「你好」"])] {
        let found = words(text);
        for start in starts {
            assert!(found.iter().any(|w| w.starts_with(start)), "{text}: {found:?}");
        }
        assert!(found.iter().all(|w| !w.starts_with(['、', '」'])), "{text}: {found:?}");
    }
}

/// Each glyph's warp at `t_ms`, by the char it starts at.
fn warps(d: &Document, page: NodeId, id: NodeId, t_ms: f64) -> Vec<(usize, figcraft_geom::Affine)> {
    let out = evaluate(d, page, t_ms);
    let (l, _) = crate::layout_node(out.node(id).unwrap()).unwrap();
    l.glyphs.iter().map(|g| (g.char_start, g.warp)).collect()
}

/// The box of the word whose chars are `range`, at rest.
fn word_box(d: &Document, id: NodeId, range: std::ops::Range<usize>) -> figcraft_geom::Rect {
    let (l, _) = crate::layout_node(d.node(id).unwrap()).unwrap();
    let line = &l.lines[0];
    l.glyphs
        .iter()
        .filter(|g| range.contains(&g.char_start))
        .map(|g| figcraft_geom::Rect::new(g.x, line.top, g.x + g.advance, line.top + line.height))
        .reduce(|a, b| a.union(b))
        .unwrap()
}

#[test]
fn words_turn_and_scale_about_their_own_centres_in_turn() {
    if !fonts() {
        return;
    }
    for kind in [ClipKind::Rotation, ClipKind::Scale] {
        let (d, page, id) = doc("one two", kind, TextSplit::Word);
        let mid = warps(&d, page, id, 150.0);
        let of = |range: std::ops::Range<usize>| mid.iter().filter(|(c, _)| range.contains(c)).map(|(_, w)| *w).collect::<Vec<_>>();
        let (one, two) = (of(0..3), of(4..7));
        // A word's letters move as one, about the word's centre, which stays where it is.
        assert!(one.windows(2).all(|w| w[0] == w[1]) && two.windows(2).all(|w| w[0] == w[1]), "{kind:?}");
        for (w, range) in [(one[0], 0..3), (two[0], 4..7)] {
            let c = word_box(&d, id, range).center();
            assert!((w * c - c).hypot() < 1e-6, "{kind:?}: the centre is fixed");
            assert_ne!(w, figcraft_geom::Affine::IDENTITY, "{kind:?}: both words are still on their way");
        }
        // The second word, a stagger behind, is further from rest than the first.
        let off_rest = |w: figcraft_geom::Affine| {
            let [a, b, c, d, _, _] = w.as_coeffs();
            (a - 1.0).abs() + b.abs() + c.abs() + (d - 1.0).abs()
        };
        assert!(off_rest(two[0]) > off_rest(one[0]), "{kind:?}");
        // At the end every glyph rests as laid out.
        assert!(warps(&d, page, id, 1000.0).iter().all(|(_, w)| *w == figcraft_geom::Affine::IDENTITY), "{kind:?}");
    }
}

#[test]
fn a_fading_colour_glyph_fades_its_ink() {
    if !fonts() {
        return;
    }
    let (d, page, id) = doc("😀 a", ClipKind::Opacity, TextSplit::Word);
    let out = evaluate(&d, page, 100.0);
    let (l, _) = crate::layout_node(out.node(id).unwrap()).unwrap();
    let Some(g) = l.glyphs.iter().find(|g| g.char_start == 0) else { return };
    assert!(g.alpha > 0.0 && g.alpha < 1.0, "half way in: {}", g.alpha);
    let opaque = crate::Glyph { alpha: 1.0, ..g.clone() };
    match (g.color(1.0), opaque.color(1.0)) {
        (Some(crate::ColorInk::Layers(faded)), Some(crate::ColorInk::Layers(full))) => {
            assert!(faded.iter().zip(full.iter()).all(|(f, o)| f.rgba[3] < o.rgba[3] || o.rgba[3] == 0));
        }
        (Some(crate::ColorInk::Bitmap(faded, _)), Some(crate::ColorInk::Bitmap(full, _))) => {
            let sum = |b: &crate::ColorBitmap| b.rgba.iter().map(|v| u64::from(*v)).sum::<u64>();
            assert!(sum(&faded) < sum(&full) || sum(&full) == 0);
        }
        _ => eprintln!("no colour emoji font; only the glyph's opacity is checked"),
    }
}
