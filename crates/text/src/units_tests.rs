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
