//! Text animated by line, word or character: a clip that splits a text layer
//! ([`TextSplit`]) moves, turns, scales and fades each unit of its laid-out glyph clusters in turn,
//! one stagger after the other. All of a unit's ink follows it: its outlines and their strokes, its
//! colour glyphs, and the underline or strikethrough under it.
//!
//! Only the clips of a copy of the document evaluated at a time carry that time
//! ([`Clip::units_at_ms`](figcraft_doc::anim::motion::Clip::units_at_ms)); the document's own text
//! lays out at rest. The units are found again on every layout, so an edit to the text keeps
//! the clip and the animation follows the new lines, words and characters.

use crate::layout::{Decoration, TextLayout};
use figcraft_doc::Node;
use figcraft_doc::anim::motion::{Clip, ClipKind, TextSplit};
use figcraft_geom::{Affine, Rect, transform_rect_bbox};
use icu_segmenter::WordSegmenter;
use icu_segmenter::options::WordBreakInvariantOptions;
use std::collections::HashMap;
use std::sync::Arc;
use unicode_segmentation::UnicodeSegmentation;

/// ICU4X's word segmenter with its dictionaries: Chinese and Japanese words as well as Thai, Lao,
/// Khmer and Burmese ones.
#[cfg(not(target_arch = "wasm32"))]
fn word_segmenter() -> icu_segmenter::WordSegmenterBorrowed<'static> {
    WordSegmenter::new_dictionary(WordBreakInvariantOptions::default())
}

/// The browser build's word segmenter: for Thai, Lao, Khmer and Burmese the LSTM models the line
/// breaker already ships (crates/text/Cargo.toml). It has no Chinese and Japanese dictionary (about
/// 2 MB more wasm, against the download gate in packaging/web/package.sh) and runs their text
/// together, so the browser cuts it a character at a time: [`words_by_character`] tells the user.
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn browser_word_segmenter() -> icu_segmenter::WordSegmenterBorrowed<'static> {
    WordSegmenter::new_lstm(WordBreakInvariantOptions::default())
}

#[cfg(target_arch = "wasm32")]
fn word_segmenter() -> icu_segmenter::WordSegmenterBorrowed<'static> {
    browser_word_segmenter()
}

/// Whether this build animates the Chinese or Japanese in `text` a character at a time where a
/// clip asks for words: the browser build, which has no dictionary for their words.
pub fn words_by_character(text: &str) -> bool {
    cfg!(target_arch = "wasm32") && text.chars().any(crate::breaks::han_or_kana)
}

/// The word of each char, numbered from 1 in reading order (0 before the first), as this build's
/// word segmenter finds them.
pub(crate) fn word_numbers(chars: &[char]) -> Vec<usize> {
    word_numbers_by(word_segmenter(), cfg!(target_arch = "wasm32"), chars)
}

/// The word of each char as `segmenter` finds them (each Chinese or Japanese character a word of
/// its own with `han_by_character`), in any script, with the punctuation written against it
/// ("Hello,", "(see)", "foo-bar.", "你好，"): a word starts after a space, where two word-like
/// segments meet, at an opening bracket or quote after a word, and after punctuation in a script
/// written without spaces, where only the segmenter knows the words apart.
pub(crate) fn word_numbers_by(segmenter: icu_segmenter::WordSegmenterBorrowed<'static>, han_by_character: bool, chars: &[char]) -> Vec<usize> {
    let text: String = chars.iter().collect();
    let starts: Vec<usize> = text.char_indices().map(|(byte, _)| byte).collect();
    let char_at = |byte: usize| starts.binary_search(&byte).unwrap_or_else(|i| i);
    let han = |i: usize| chars.get(i).copied().is_some_and(crate::breaks::han_or_kana);
    // The segments as (end, word-like), a word-like run of Chinese or Japanese cut per character.
    let mut segments: Vec<(usize, bool)> = Vec::new();
    let (mut from, mut it) = (0usize, segmenter.segment_str(&text));
    while let Some(byte) = it.next() {
        let to = char_at(byte).min(chars.len());
        if to <= from {
            continue;
        }
        let word_like = it.is_word_like();
        if han_by_character && word_like {
            // A character is its whole grapheme cluster: a voicing mark stays on its kana.
            let joined = |i: usize| chars.get(i - 1..=i).is_some_and(|p| p.iter().collect::<String>().graphemes(true).count() == 1);
            segments.extend((from + 1..to).filter(|&i| (han(i) || han(i - 1)) && !joined(i)).map(|i| (i, true)));
        }
        segments.push((to, word_like));
        from = to;
    }
    let mut words = vec![0usize; chars.len()];
    let (mut word, mut from, mut after_space) = (0usize, 0usize, true);
    // The previous segment was word-like; the current word has a word-like segment, the last of
    // them written without spaces.
    let (mut word_like_before, mut has_word, mut spaceless_before) = (false, false, false);
    for (to, word_like) in segments {
        let segment = chars.get(from..to).unwrap_or(&[]);
        if segment.iter().all(|c| c.is_whitespace()) {
            after_space = true;
        } else {
            let spaceless = segment.iter().copied().any(crate::breaks::spaceless);
            let starts_word = after_space
                || if word_like {
                    word_like_before || (has_word && (spaceless || spaceless_before))
                } else {
                    has_word && segment.first().copied().is_some_and(crate::breaks::opens)
                };
            if starts_word {
                (word, has_word) = (word + 1, false);
            }
            if word_like {
                (has_word, spaceless_before) = (true, spaceless);
            }
            (after_space, word_like_before) = (false, word_like);
        }
        for w in words.get_mut(from..to).unwrap_or(&mut []) {
            *w = word;
        }
        from = to;
    }
    words
}

/// How a split cuts a laid-out text into units.
struct Units {
    /// The unit each glyph moves with, numbered in reading order: a space or a break goes with the
    /// unit before it on its line (or after it), so an underline under it moves along.
    owner: Vec<Option<usize>>,
    /// Each unit's box, as drawn from its inked glyphs: what it turns and scales about.
    boxes: Vec<Rect>,
}

/// The units `split` cuts `l` into.
fn units(chars: &[char], l: &TextLayout, split: TextSplit) -> Units {
    let words = if split == TextSplit::Word { word_numbers(chars) } else { Vec::new() };
    let mut line_of = vec![0usize; l.glyphs.len()];
    for (i, line) in l.lines.iter().enumerate() {
        for slot in line_of.get_mut(line.glyph_start..line.glyph_end).unwrap_or(&mut []) {
            *slot = i;
        }
    }
    let inked =
        |i: usize| l.glyphs.get(i).is_some_and(|g| chars.get(g.char_start..g.char_end).is_some_and(|cs| cs.iter().any(|c| !c.is_whitespace())));
    let keys: Vec<Option<usize>> = l
        .glyphs
        .iter()
        .enumerate()
        .map(|(i, g)| {
            inked(i).then(|| match split {
                TextSplit::Layer => 0,
                TextSplit::Line => line_of.get(i).copied().unwrap_or(0),
                TextSplit::Word => words.get(g.char_start).copied().unwrap_or(0),
                TextSplit::Character => g.char_start,
            })
        })
        .collect();
    let mut order: Vec<usize> = keys.iter().flatten().copied().collect();
    order.sort_unstable();
    order.dedup();
    let ranked: Vec<Option<usize>> = keys.into_iter().map(|k| k.and_then(|k| order.binary_search(&k).ok())).collect();
    let mut boxes: Vec<Option<Rect>> = vec![None; order.len()];
    let mut owner = ranked.clone();
    for line in &l.lines {
        let span = line.glyph_start..line.glyph_end.min(l.glyphs.len());
        for i in span.clone() {
            let (Some(Some(u)), Some(g)) = (ranked.get(i), l.glyphs.get(i)) else { continue };
            let (x0, x1) = (g.x.min(g.x + g.advance), g.x.max(g.x + g.advance));
            let r = transform_rect_bbox(g.warp, Rect::new(x0, line.top, x1, line.top + line.height));
            if let Some(b) = boxes.get_mut(*u) {
                *b = Some(b.map_or(r, |b| b.union(r)));
            }
        }
        // Spaces go with the unit before them on the line, leading ones with the first.
        let mut last = span.clone().find_map(|i| ranked.get(i).copied().flatten());
        for i in span {
            match ranked.get(i).copied().flatten() {
                Some(u) => last = Some(u),
                None => {
                    if let Some(o) = owner.get_mut(i) {
                        *o = last;
                    }
                }
            }
        }
    }
    Units { owner, boxes: boxes.into_iter().map(|r| r.unwrap_or(Rect::ZERO)).collect() }
}

/// How many units `split` finds in text layer `n` as it lays out now (0 on any other layer).
pub fn unit_count(n: &Node, split: TextSplit) -> usize {
    let (Some(t), Some((l, _))) = (n.kind.text(), crate::layout_node(n)) else { return 0 };
    let chars: Vec<char> = t.characters.chars().collect();
    units(&chars, &l, split).boxes.len()
}

/// `l` with the units of `n`'s split clips placed and faded as they are at the time `n` was
/// evaluated at; `l` itself when nothing splits it.
pub(crate) fn animate(n: &Node, l: Arc<TextLayout>) -> Arc<TextLayout> {
    let timed = |c: &&Clip| c.visible && c.is_split() && c.units_at_ms.is_some_and(f64::is_finite);
    let Some(text) = n.kind.text() else { return l };
    if l.glyphs.is_empty() || !n.motion.clips.iter().any(|c| timed(&c)) {
        return l;
    }
    let chars: Vec<char> = text.characters.chars().collect();
    // Each glyph's move (applied after its own warp) and opacity.
    let mut moves = vec![Affine::IDENTITY; l.glyphs.len()];
    let mut alpha = vec![1.0f64; l.glyphs.len()];
    let mut found: HashMap<TextSplit, Units> = HashMap::new();
    for c in n.motion.clips.iter().filter(timed) {
        let t_ms = c.units_at_ms.unwrap_or(0.0);
        let units = found.entry(c.split).or_insert_with(|| units(&chars, &l, c.split));
        // One value per unit, as it is at its own time.
        let per_unit: Vec<(Affine, f64)> = units
            .boxes
            .iter()
            .enumerate()
            .map(|(u, b)| {
                let v = c.value_at(t_ms - c.unit_offset_ms(u));
                let centre = b.center().to_vec2();
                let about = |m: Affine| Affine::translate(centre) * m * Affine::translate(-centre);
                let m = match c.kind {
                    ClipKind::Position => Affine::translate((v.x, v.y)),
                    // Degrees counter-clockwise, as a layer's rotation.
                    ClipKind::Rotation => about(Affine::rotate(-v.x.to_radians())),
                    ClipKind::Scale => about(Affine::scale_non_uniform(v.x, v.y)),
                    // A unit has no box of its own to resize: such a clip never splits.
                    ClipKind::Opacity | ClipKind::Size => Affine::IDENTITY,
                };
                let a = if c.kind == ClipKind::Opacity { v.x.clamp(0.0, 1.0) } else { 1.0 };
                (if m.as_coeffs().iter().all(|v| v.is_finite()) { m } else { Affine::IDENTITY }, if a.is_finite() { a } else { 1.0 })
            })
            .collect();
        for ((m, a), u) in moves.iter_mut().zip(alpha.iter_mut()).zip(&units.owner) {
            if let Some((um, ua)) = u.and_then(|u| per_unit.get(u)) {
                *m = *um * *m;
                *a *= ua;
            }
        }
    }
    let mut out = (*l).clone();
    let mut fades = Fades::default();
    for ((g, m), a) in out.glyphs.iter_mut().zip(&moves).zip(&alpha) {
        g.warp = *m * g.warp;
        g.alpha = *a as f32;
        g.style = fades.style(n, &mut out.styles, g.style, *a);
    }
    out.decorations = l.decorations.iter().flat_map(|d| follow(&l, d, &moves, &alpha, n, &mut out.styles, &mut fades)).collect();
    out.style_alpha = fades.alpha;
    Arc::new(out)
}

/// The fading copies of the layout's styles, by style and opacity.
#[derive(Default)]
struct Fades {
    made: HashMap<(usize, u64), usize>,
    /// The opacity of each style (see [`TextLayout::style_alpha`]).
    alpha: Vec<f32>,
}

impl Fades {
    /// The style a glyph or decoration of `style` takes at opacity `a`: a copy whose fills are
    /// that transparent, made once.
    fn style(&mut self, n: &Node, styles: &mut Vec<figcraft_doc::TextStyle>, style: usize, a: f64) -> usize {
        if a >= 1.0 {
            return style;
        }
        let Some(base) = styles.get(style).cloned() else { return style };
        *self.made.entry((style, a.to_bits())).or_insert_with(|| {
            let mut s = base;
            let mut fills = s.fills.take().unwrap_or_else(|| n.fills.clone());
            for p in &mut fills {
                p.opacity *= a as f32;
            }
            s.fills = Some(fills);
            styles.push(s);
            self.alpha.resize(styles.len() - 1, 1.0);
            self.alpha.push(a as f32);
            styles.len() - 1
        })
    }
}

/// Decoration `d` cut where the glyphs over it move or fade differently, each piece moved and faded
/// with its glyph: an underline goes with its word.
fn follow(
    l: &TextLayout,
    d: &Decoration,
    moves: &[Affine],
    alpha: &[f64],
    n: &Node,
    styles: &mut Vec<figcraft_doc::TextStyle>,
    fades: &mut Fades,
) -> Vec<Decoration> {
    let cy = d.rect.center().y;
    let line = l.lines.iter().min_by(|a, b| {
        let off = |ln: &crate::Line| (cy - (ln.top + ln.height / 2.0)).abs();
        off(a).total_cmp(&off(b))
    });
    // The glyphs over the decoration, left to right; each owns from its left edge to the next one's.
    let mut over: Vec<(f64, usize)> = line
        .map(|ln| ln.glyph_start..ln.glyph_end.min(l.glyphs.len()))
        .unwrap_or(0..0)
        .filter_map(|i| {
            let g = l.glyphs.get(i)?;
            let (x0, x1) = (g.x.min(g.x + g.advance), g.x.max(g.x + g.advance));
            (x1 > d.rect.x0 && x0 < d.rect.x1).then_some((x0, i))
        })
        .collect();
    over.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut pieces: Vec<Decoration> = Vec::new();
    for (k, (x0, i)) in over.iter().enumerate() {
        let from = if k == 0 { d.rect.x0 } else { x0.max(d.rect.x0) };
        let to = over.get(k + 1).map_or(d.rect.x1, |(next, _)| next.min(d.rect.x1));
        if to <= from {
            continue;
        }
        let (m, a) = (moves.get(*i).copied().unwrap_or(Affine::IDENTITY), alpha.get(*i).copied().unwrap_or(1.0));
        let style = fades.style(n, styles, d.style, a);
        // A piece that moves and fades as the one before it lengthens it instead.
        if let Some(prev) = pieces.last_mut().filter(|p| p.warp == m && p.style == style) {
            prev.rect.x1 = to;
            continue;
        }
        pieces.push(Decoration { rect: Rect::new(from, d.rect.y0, to, d.rect.y1), style, warp: m, ..d.clone() });
    }
    if pieces.is_empty() { vec![d.clone()] } else { pieces }
}
