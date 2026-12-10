//! Text animated by line, word or character: a clip that splits a text layer
//! ([`TextSplit`]) moves, turns, scales and fades each unit of its laid-out glyph clusters in turn,
//! one stagger after the other.
//!
//! Only the clips of a copy of the document evaluated at a time carry that time
//! ([`Clip::units_at_ms`](figcraft_doc::anim::motion::Clip::units_at_ms)); the document's own text
//! lays out at rest. The units are found again on every layout, so an edit to the text keeps
//! the clip and the animation follows the new lines, words and characters.

use crate::layout::TextLayout;
use figcraft_doc::Node;
use figcraft_doc::anim::motion::{Clip, ClipKind, TextSplit};
use figcraft_geom::{Affine, Rect, transform_rect_bbox};
use std::collections::HashMap;
use std::sync::Arc;

/// The unit of each glyph, numbered in reading order (`None`: a space or a break, which has no ink
/// to animate), and how many units there are.
fn units(chars: &[char], l: &TextLayout, split: TextSplit) -> (Vec<Option<usize>>, usize) {
    // shortcut: a word is a run of characters between spaces, so text written without spaces (Chinese, Japanese) is one word; use the line breaker's word boundaries when that is asked for.
    let mut words = Vec::with_capacity(chars.len());
    let (mut word, mut gap) = (0usize, true);
    for c in chars {
        let space = c.is_whitespace();
        if gap && !space {
            word += 1;
        }
        gap = space;
        words.push(word);
    }
    let mut line_of = vec![0usize; l.glyphs.len()];
    for (i, line) in l.lines.iter().enumerate() {
        for slot in line_of.get_mut(line.glyph_start..line.glyph_end).unwrap_or(&mut []) {
            *slot = i;
        }
    }
    let keys: Vec<Option<usize>> = l
        .glyphs
        .iter()
        .enumerate()
        .map(|(i, g)| {
            let inked = chars.get(g.char_start..g.char_end).is_some_and(|cs| cs.iter().any(|c| !c.is_whitespace()));
            inked.then(|| match split {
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
    let ranked = keys.into_iter().map(|k| k.and_then(|k| order.binary_search(&k).ok())).collect();
    (ranked, order.len())
}

/// Each unit's box: its glyphs' advances over the height of their lines, as drawn.
fn boxes(l: &TextLayout, unit: &[Option<usize>], count: usize) -> Vec<Rect> {
    let mut out: Vec<Option<Rect>> = vec![None; count];
    for line in &l.lines {
        let glyphs = l.glyphs.iter().enumerate().take(line.glyph_end).skip(line.glyph_start);
        for (i, g) in glyphs {
            let Some(slot) = unit.get(i).copied().flatten().and_then(|u| out.get_mut(u)) else { continue };
            let (x0, x1) = (g.x.min(g.x + g.advance), g.x.max(g.x + g.advance));
            let r = transform_rect_bbox(g.warp, Rect::new(x0, line.top, x1, line.top + line.height));
            *slot = Some(slot.map_or(r, |s| s.union(r)));
        }
    }
    out.into_iter().map(|r| r.unwrap_or(Rect::ZERO)).collect()
}

/// How many units `split` finds in text layer `n` as it lays out now (0 on any other layer).
pub fn unit_count(n: &Node, split: TextSplit) -> usize {
    let (Some(t), Some((l, _))) = (n.kind.text(), crate::layout_node(n)) else { return 0 };
    let chars: Vec<char> = t.characters.chars().collect();
    units(&chars, &l, split).1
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
    let mut out = (*l).clone();
    let mut alpha = vec![1.0f64; out.glyphs.len()];
    let mut found: HashMap<TextSplit, (Vec<Option<usize>>, Vec<Rect>)> = HashMap::new();
    for c in n.motion.clips.iter().filter(timed) {
        let t_ms = c.units_at_ms.unwrap_or(0.0);
        let (unit, unit_boxes) = found.entry(c.split).or_insert_with(|| {
            let (unit, count) = units(&chars, &l, c.split);
            let b = boxes(&l, &unit, count);
            (unit, b)
        });
        for (i, (g, a)) in out.glyphs.iter_mut().zip(alpha.iter_mut()).enumerate() {
            let Some(u) = unit.get(i).copied().flatten() else { continue };
            let v = c.value_at(t_ms - c.unit_offset_ms(u));
            let centre = unit_boxes.get(u).map_or(figcraft_geom::Vec2::ZERO, |b| b.center().to_vec2());
            let about = |m: Affine| Affine::translate(centre) * m * Affine::translate(-centre);
            let m = match c.kind {
                ClipKind::Position => Affine::translate((v.x, v.y)),
                // Degrees counter-clockwise, as a layer's rotation.
                ClipKind::Rotation => about(Affine::rotate(-v.x.to_radians())),
                ClipKind::Scale => about(Affine::scale_non_uniform(v.x, v.y)),
                ClipKind::Opacity => {
                    *a *= v.x.clamp(0.0, 1.0);
                    continue;
                }
                // A unit has no box of its own to resize: such a clip never splits.
                ClipKind::Size => continue,
            };
            if m.as_coeffs().iter().all(|v| v.is_finite()) {
                g.warp = m * g.warp;
            }
        }
    }
    fade(n, &mut out, &alpha);
    Arc::new(out)
}

/// Gives each glyph that is fading a copy of its style whose fills are as transparent as it is.
// shortcut: fills only: a faded unit's stroke, colour emoji and underline stay opaque; fade them too when a text with those is animated.
fn fade(n: &Node, l: &mut TextLayout, alpha: &[f64]) {
    let TextLayout { glyphs, styles, .. } = l;
    let mut faded: HashMap<(usize, u64), usize> = HashMap::new();
    for (g, a) in glyphs.iter_mut().zip(alpha) {
        if *a >= 1.0 {
            continue;
        }
        let Some(base) = styles.get(g.style).cloned() else { continue };
        g.style = *faded.entry((g.style, a.to_bits())).or_insert_with(|| {
            let mut s = base;
            let mut fills = s.fills.take().unwrap_or_else(|| n.fills.clone());
            for p in &mut fills {
                p.opacity *= *a as f32;
            }
            s.fills = Some(fills);
            styles.push(s);
            styles.len() - 1
        });
    }
}
