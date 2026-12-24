//! Three-way merge of a text layer's content: the characters each side typed, deleted or replaced
//! since the base merge character by character, and styled ranges and paragraph settings follow the
//! characters they belong to.
//!
//! Each side's edits are found with a shortest edit script against the base (Myers' diff over
//! chars, so multi-byte text is never cut inside a character; of equal chars, the ones whose style
//! the side kept are the ones it kept). Edits of different parts of the text merge; edits of the same characters,
//! or insertions at the same place, conflict unless both sides made the same edit. A character both sides kept takes the style both sides gave it,
//! field by field (a font on one side and a colour on the other both apply); the same field
//! changed both ways conflicts. Characters one side typed keep that side's style. The layer's
//! other text settings (alignment, resizing, list style…) merge field by field the same way.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use figcraft_doc::text::{ListStyle, ParaList, StyleRun, TextData, TextStyle};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::{Side, merge_fields};

/// The most steps, and the most inserted plus deleted chars, a shortest edit script may take to
/// find; past either, the changed middle of the text is one edit (which then conflicts with any
/// edit of the other side inside it). Bounds the time and memory hostile or huge texts can cost.
const MAX_WORK: usize = 1_000_000;
const MAX_EDITS: usize = 2_000;

/// Text settings saved for a text as it was (an imported file's line breaks and box size, checked
/// against the content before use): when both sides changed them, the merged text drops them and
/// is laid out afresh.
const SAVED: &[&str] = &["saved_breaks", "saved_size"];

/// Fields merged here character by character rather than field by field (`list`, the paragraphs'
/// fallback, with the paragraphs).
const BY_CHAR: &[&str] = &["characters", "style", "runs", "paragraphs", "list"];

/// One side's edit of the base: base chars `start..end` replaced by the side's chars
/// `at..at + len`; `whole` when it is the changed middle taken past the edit-script budget, whose
/// chars don't line up with the base.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Hunk {
    start: usize,
    end: usize,
    at: usize,
    len: usize,
    whole: bool,
}

/// Where a merged character comes from: a base char both sides kept (its index in the base, the
/// branch and main), one a side typed (its index on that side and, when its edit replaced base
/// chars and no line break was typed before it in that edit, the first replaced char: its index in
/// the base and on the other side, which kept it), or one both sides typed in the same edit (its
/// index on the branch and on main).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Src {
    Kept { o: usize, b: usize, m: usize },
    Typed(Side, usize, Option<(usize, usize)>),
    Same(usize, usize),
}

/// The merged chars' sources, and the base chars one side's edit removed while the other side kept
/// them (among them, past the edit-script budget, chars the edit kept too): (the other side, the
/// base index, its index there).
struct Edits {
    src: Vec<Src>,
    removed: Vec<(Side, usize, usize)>,
}

/// The furthest `x` on diagonal `k` in row `d` of a Myers trace (row `d` holds diagonals
/// `-d, -d + 2, …, d`); `None` off the row or where no path reached.
fn at(row: &[Option<usize>], d: usize, k: isize) -> Option<usize> {
    usize::try_from(k + d as isize).ok().and_then(|i| row.get(i / 2)).copied().flatten()
}

/// The edit that reaches diagonal `k` furthest from the previous row (`prev`: each diagonal's
/// furthest `x`): from diagonal `k + 1` one char typed (moving down) or from `k - 1` one char
/// deleted (moving right), whichever ends further along, never leaving the `n` × `m` grid.
/// Returns the diagonal it starts from and the `x` it ends at.
fn step(prev: impl Fn(isize) -> Option<usize>, k: isize, n: usize, m: usize) -> Option<(isize, usize)> {
    let down = prev(k + 1).filter(|x| (*x as isize - k - 1) < m as isize).map(|x| (k + 1, x));
    let right = prev(k - 1).filter(|x| *x < n).map(|x| (k - 1, x + 1));
    match (down, right) {
        (Some(d), Some(r)) => Some(if r.1 > d.1 { r } else { d }),
        (d, r) => d.or(r),
    }
}

/// The pairs `(i, j)` of chars `a[i] == b[j]` a shortest edit script from `a` to `b` keeps, in
/// order (Myers' greedy diff); `None` when finding one would take more than [`MAX_WORK`] steps or
/// [`MAX_EDITS`] edits.
fn kept_pairs<T: PartialEq>(a: &[T], b: &[T]) -> Option<Vec<(usize, usize)>> {
    let (n, m) = (a.len(), b.len());
    let max = (n + m).min(MAX_EDITS);
    // Each diagonal's furthest x so far, diagonal k at index k + max + 1.
    let mut v: Vec<Option<usize>> = vec![None; 2 * max + 3];
    let idx = |k: isize| usize::try_from(k + max as isize + 1).ok();
    let mut trace: Vec<Vec<Option<usize>>> = Vec::new();
    let mut work = 0usize;
    let mut end = None;
    'search: for d in 0..=max {
        let di = d as isize;
        for k in (-di..=di).step_by(2) {
            let start = if d == 0 { Some((0, 0)) } else { step(|k| idx(k).and_then(|i| v.get(i)).copied().flatten(), k, n, m) };
            let reached = start.and_then(|(_, x)| Some((x, usize::try_from(x as isize - k).ok()?)));
            // The furthest point on diagonal k: the edit, then the run of kept chars after it.
            let furthest = reached.map(|(mut x, mut y)| {
                while x < n && y < m && a.get(x) == b.get(y) {
                    (x, y) = (x + 1, y + 1);
                    work += 1;
                }
                (x, y)
            });
            if furthest == Some((n, m)) {
                end = Some(d);
                break 'search;
            }
            if let Some(slot) = idx(k).and_then(|i| v.get_mut(i)) {
                *slot = furthest.map(|(x, _)| x);
            }
            work += 1;
            if work > MAX_WORK {
                return None;
            }
        }
        trace.push((-di..=di).step_by(2).map(|k| idx(k).and_then(|i| v.get(i)).copied().flatten()).collect());
    }
    let end = end?;
    let mut pairs = Vec::new();
    let (mut x, mut y) = (n, m);
    for d in (1..=end).rev() {
        let row = trace.get(d - 1)?;
        let k = x as isize - y as isize;
        let (pk, mid) = step(|k| at(row, d - 1, k), k, n, m)?;
        // Back along the run of kept chars to where the edit ended, then to where it started.
        while x > mid {
            (x, y) = (x - 1, y.checked_sub(1)?);
            pairs.push((x, y));
        }
        x = at(row, d - 1, pk)?;
        y = usize::try_from(x as isize - pk).ok()?;
    }
    while x > 0 && y > 0 {
        (x, y) = (x - 1, y - 1);
        pairs.push((x, y));
    }
    pairs.reverse();
    Some(pairs)
}

/// The edits that turn `o` into `x`, in order.
fn hunks<T: PartialEq>(o: &[T], x: &[T]) -> Vec<Hunk> {
    let pre = o.iter().zip(x).take_while(|(a, b)| a == b).count();
    let (o2, x2) = (o.get(pre..).unwrap_or_default(), x.get(pre..).unwrap_or_default());
    let suf = o2.iter().rev().zip(x2.iter().rev()).take_while(|(a, b)| a == b).count();
    let (a, b) = (o2.get(..o2.len() - suf).unwrap_or_default(), x2.get(..x2.len() - suf).unwrap_or_default());
    if a.is_empty() && b.is_empty() {
        return Vec::new();
    }
    let whole = || vec![Hunk { start: pre, end: pre + a.len(), at: pre, len: b.len(), whole: true }];
    let Some(pairs) = kept_pairs(a, b) else { return whole() };
    let mut out = Vec::new();
    let (mut i0, mut j0) = (0, 0);
    for (i, j) in pairs.into_iter().chain([(a.len(), b.len())]) {
        if i > i0 || j > j0 {
            out.push(Hunk { start: pre + i0, end: pre + i, at: pre + j0, len: j - j0, whole: false });
        }
        (i0, j0) = (i + 1, j + 1);
    }
    out
}

/// The edits that turn base `o` (chars `oc`) into a side's text `x` (chars `xc`), in order. Chars
/// line up by char, so a char the side only restyled, or whose style it moved to an equal char,
/// is kept where it was; a deletion or insertion that could as well be made a few equal chars
/// earlier or later goes where the side's styles say ([`slid`]), and so does either half of a
/// replacement ([`split`]).
fn side_hunks(oc: &[char], xc: &[char], o: &TextData, x: &TextData) -> Vec<Hunk> {
    let (so, sx) = (Styles::new(o), Styles::new(x));
    let found = hunks(oc, xc);
    let mut out: Vec<Hunk> = Vec::with_capacity(found.len());
    for (i, h) in found.iter().enumerate() {
        // At least one kept char stays between it and the edits next to it.
        let lo = out.last().map_or(0, |p| p.end + 1);
        let hi = found.get(i + 1).map_or(oc.len(), |n| n.start.saturating_sub(1));
        let h = slid((oc, &so), (xc, &sx), *h, lo, hi);
        out.extend(split((oc, &so), (xc, &sx), h, lo, hi));
    }
    out
}

/// Deletion or insertion `h` of base chars `oc` (styles `so`) into side chars `xc` (styles `sx`),
/// moved within base chars `lo..hi` along a run of equal chars to where the most chars it keeps
/// keep their style (deleting the first of two `a`s, one red, keeps the plain one), then, for a
/// deletion, to where it deletes whole paragraphs: ending with a line break and, where it can,
/// from a paragraph's start. Deleting "two\n" from "one\ntwo\nthree" is found as deleting "wo\nt",
/// which would keep "two"'s first char and with it that paragraph. Any other edit, or one no place
/// serves better, is left as it is.
fn slid((oc, so): (&[char], &Styles), (xc, sx): (&[char], &Styles), h: Hunk, lo: usize, hi: usize) -> Hunk {
    let del = h.end - h.start;
    if h.whole || (h.len > 0) == (del > 0) {
        return h;
    }
    // Moving it one char back or on swaps one kept char's partner: base `s` before it for base
    // `s + del` after it, or side `at` before it for side `at + len` after it.
    let swaps = |s: usize| {
        let at = h.at + s - h.start;
        if del > 0 { oc.get(s).is_some_and(|c| oc.get(s + del) == Some(c)) } else { xc.get(at).is_some_and(|c| xc.get(at + h.len) == Some(c)) }
    };
    let (mut first, mut last) = (h.start, h.start);
    while first > lo && swaps(first - 1) {
        first -= 1;
    }
    while last + del < hi && swaps(last) {
        last += 1;
    }
    // Whether base char `i` keeps its style on the side char it lines up with before the edit, or
    // after it (`after`).
    let keeps = |i: usize, after: bool| {
        let j = if after { (i + h.at + h.len).checked_sub(h.end) } else { (i + h.at).checked_sub(h.start) };
        j.is_some_and(|j| so.at(i) == sx.at(j))
    };
    let ch = |i: usize| oc.get(i).copied();
    // How many more chars keep their style than with the edit at `first`, updated as it moves on.
    let mut kept = 0isize;
    let mut best = (h.start, (isize::MIN, false, false, false));
    for s in first..=last {
        let whole_end = del > 0 && ch(s + del - 1) == Some('\n');
        let score = (kept, whole_end, whole_end && (s == 0 || ch(s - 1) == Some('\n')), s == h.start);
        if score >= best.1 {
            best = (s, score);
        }
        // Moving on: base `s` now lines up before the edit, base `s + del` no longer after it.
        kept += isize::from(keeps(s, false)) - isize::from(keeps(s + del, true));
    }
    let s = best.0;
    Hunk { start: s, end: s + del, at: h.at + s - h.start, ..h }
}

/// Replacement `h` of base chars `oc` (styles `so`) by side chars `xc` (styles `sx`) as a deletion
/// and an insertion apart, when moving one of them within base chars `lo..hi` along a run of equal
/// chars keeps more chars' style: deleting the red first of two `a`s and typing `b` after the plain
/// one is found as replacing the second `a`, which would keep the red one. Otherwise `h` as it is,
/// so a char a side only restyled stays where it was.
fn split((oc, so): (&[char], &Styles), (xc, sx): (&[char], &Styles), h: Hunk, lo: usize, hi: usize) -> Vec<Hunk> {
    let Hunk { start: s, end: e, at: a, len: l, whole } = h;
    if whole || s == e || l == 0 {
        return vec![h];
    }
    let keeps = |(i, j): (usize, usize)| so.at(i).is_some_and(|st| sx.at(j) == Some(st));
    let eq = |c: &[char], x: usize, y: usize| c.get(x).is_some_and(|ch| c.get(y) == Some(ch));
    // Moving one half by `t + 1` chars instead of `t` (`way` 0: the deletion back, 1: the deletion
    // on, 2: the insertion back, 3: the insertion on), while equal chars allow: the kept pair
    // (base, side) it gains and the one it loses.
    let step = |way: usize, t: usize| -> Option<((usize, usize), (usize, usize))> {
        let back = s.checked_sub(1 + t).filter(|i| *i >= lo);
        let on = Some(e + t).filter(|i| *i < hi);
        match way {
            0 => {
                let (i, j) = (back?, a.checked_sub(1 + t)?);
                eq(oc, i, e - 1 - t).then_some(((e - 1 - t, j), (i, j)))
            }
            1 => {
                let (i, j) = (on?, a + l + t);
                eq(oc, s + t, i).then_some(((s + t, j), (i, j)))
            }
            2 => {
                let (i, j) = (back?, a.checked_sub(1 + t)?);
                eq(xc, j, j + l).then_some(((i, j + l), (i, j)))
            }
            _ => {
                let i = on?;
                eq(xc, a + t, a + l + t).then_some(((i, a + t), (i, a + l + t)))
            }
        }
    };
    // (how many more chars keep their style, way, chars moved)
    let mut best = (0isize, 0, 0);
    for way in 0..4 {
        let mut gain = 0isize;
        for t in 0.. {
            let Some((won, lost)) = step(way, t) else { break };
            gain += isize::from(keeps(won)) - isize::from(keeps(lost));
            if gain > best.0 {
                best = (gain, way, t + 1);
            }
        }
    }
    let hunk = |start: usize, end: usize, at: usize, len: usize| Hunk { start, end, at, len, whole: false };
    match best {
        (0, ..) => vec![h],
        (_, 0, k) => vec![hunk(s - k, e - k, a - k, 0), hunk(e, e, a, l)],
        (_, 1, k) => vec![hunk(s, s, a, l), hunk(s + k, e + k, a + l + k, 0)],
        (_, 2, k) => vec![hunk(s - k, s - k, a - k, l), hunk(s, e, a + l, 0)],
        (_, _, k) => vec![hunk(s, e, a, 0), hunk(e + k, e + k, a + k, l)],
    }
}

/// Edit `h` of base `oc` into `c` as one edit per char: per char it changed when it replaces as
/// many chars as it types, per char it deleted when it types none; `None` for any other edit and
/// for one taken past the budget.
fn per_char(oc: &[char], c: &[char], h: Hunk) -> Option<Vec<Hunk>> {
    let one = |i: usize, len: usize| Hunk { start: h.start + i, end: h.start + i + 1, at: h.at + i * len, len, whole: false };
    match h {
        Hunk { whole: true, .. } => None,
        Hunk { len: 0, .. } => Some((0..h.end - h.start).map(|i| one(i, 0)).collect()),
        _ if h.end - h.start == h.len => Some((0..h.len).filter(|i| oc.get(h.start + i) != c.get(h.at + i)).map(|i| one(i, 1)).collect()),
        _ => None,
    }
}

/// Both sides' edits of base `oc` merged, or `None` when edits overlap or insert at the same place
/// (and aren't the same edit). Overlapping edits that each replace as many chars as they type, or
/// only delete, are compared char by char, so a char both changed or deleted the same way is one
/// edit.
fn merge_edits(oc: &[char], (bc, mut hb): (&[char], Vec<Hunk>), (mc, mut hm): (&[char], Vec<Hunk>)) -> Option<Edits> {
    let n = oc.len();
    let typed = |c: &[char], h: &Hunk| c.get(h.at..h.at + h.len).map(<[char]>::to_vec);
    let mut out = Vec::with_capacity(n.max(bc.len()).max(mc.len()));
    let mut removed = Vec::new();
    let (mut ib, mut im, mut pos) = (0, 0, 0);
    // The last edit taken on each side: (base end, side end), for lining up the chars kept after it.
    let (mut lb, mut lm) = ((0, 0), (0, 0));
    let kept =
        |o: usize, lb: (usize, usize), lm: (usize, usize)| Src::Kept { o, b: (o + lb.1).saturating_sub(lb.0), m: (o + lm.1).saturating_sub(lm.0) };
    loop {
        // The edit taken next, the side it's from, and the same edit on main when both made it. An
        // insertion where the other side's edit removes chars goes before them; insertions at the
        // same place, like edits of the same chars, conflict.
        let insertion = |h: &Hunk| h.start == h.end;
        let (side, h, same) = match (hb.get(ib).copied(), hm.get(im).copied()) {
            (None, None) => break,
            (Some(x), Some(y)) if (x.start == y.start && insertion(&x) && insertion(&y)) || (x.start < y.end && y.start < x.end) => {
                if (x.start, x.end) != (y.start, y.end) || typed(bc, &x)? != typed(mc, &y)? {
                    // Split once: single-char edits that still differ conflict.
                    if x.end - x.start <= 1 && y.end - y.start <= 1 {
                        return None;
                    }
                    hb.splice(ib..=ib, per_char(oc, bc, x)?);
                    hm.splice(im..=im, per_char(oc, mc, y)?);
                    continue;
                }
                (ib, im) = (ib + 1, im + 1);
                (Side::Branch, x, Some(y))
            }
            (Some(x), Some(y)) if (x.start, x.end) < (y.start, y.end) => {
                ib += 1;
                (Side::Branch, x, None)
            }
            (Some(x), None) => {
                ib += 1;
                (Side::Branch, x, None)
            }
            (_, Some(y)) => {
                im += 1;
                (Side::Main, y, None)
            }
        };
        out.extend((pos..h.start).map(|o| kept(o, lb, lm)));
        match same {
            // Both typed the same chars: each keeps its own index, so both sides' styles are seen.
            Some(y) => out.extend((0..h.len).map(|i| Src::Same(h.at + i, y.at + i))),
            None => {
                // The other side kept the base chars this edit removed (its edits would overlap
                // otherwise), so whatever it changed about them is checked rather than dropped.
                let (other, chars) = if side == Side::Branch { (Side::Main, bc) } else { (Side::Branch, mc) };
                let on_other = |o: usize| {
                    let l = if other == Side::Branch { lb } else { lm };
                    (o + l.1).saturating_sub(l.0)
                };
                let mut over = (h.end > h.start).then(|| (h.start, on_other(h.start)));
                out.extend((h.at..h.at + h.len).map(|j| {
                    let src = Src::Typed(side, j, over);
                    if chars.get(j) == Some(&'\n') {
                        over = None;
                    }
                    src
                }));
                removed.extend((h.start..h.end).map(|o| (other, o, on_other(o))));
            }
        }
        match side {
            Side::Branch => lb = (h.end, h.at + h.len),
            Side::Main => lm = (h.end, h.at + h.len),
        }
        if let Some(y) = same {
            lm = (y.end, y.at + y.len);
        }
        pos = h.end;
    }
    out.extend((pos..n).map(|o| kept(o, lb, lm)));
    Some(Edits { src: out, removed })
}

/// Three-way merge of a value that merges field by field (a text style, the text settings):
/// `None` when a field changed both ways.
fn merge_value<T: Serialize + DeserializeOwned + PartialEq + Clone>(o: &T, b: &T, m: &T) -> Option<T> {
    if b == o {
        return Some(m.clone());
    }
    if m == o || b == m {
        return Some(b.clone());
    }
    let json = |v: &T| serde_json::to_value(v).ok();
    let f = merge_fields(&json(o)?, &json(b)?, &json(m)?)?;
    if !f.branch.is_empty() {
        return None;
    }
    serde_json::from_value(Value::Object(f.merged)).ok()
}

/// Each char's style on one side: the uniform spans and the span each char is in.
struct Styles<'a> {
    spans: Vec<(usize, usize, &'a TextStyle)>,
    of: Vec<usize>,
}

impl<'a> Styles<'a> {
    fn new(t: &'a TextData) -> Self {
        let spans = t.spans();
        let of = spans.iter().enumerate().flat_map(|(i, (s, e, _))| std::iter::repeat_n(i, e.saturating_sub(*s))).collect();
        Styles { spans, of }
    }

    /// The span char `i` is in.
    fn span(&self, i: usize) -> Option<usize> {
        self.of.get(i).copied()
    }

    fn style(&self, span: usize) -> Option<&'a TextStyle> {
        self.spans.get(span).map(|(_, _, s)| *s)
    }

    /// Char `i`'s style.
    fn at(&self, i: usize) -> Option<&'a TextStyle> {
        self.style(self.span(i)?)
    }
}

/// The merged chars' styles as runs over `style` (the merged layer style); `None` when a char both
/// sides kept had the same style field changed both ways.
fn merged_runs(src: &[Src], sides: [&TextData; 3], style: &TextStyle) -> Option<Vec<StyleRun>> {
    let [o, b, m] = sides.map(Styles::new);
    let side = |s: Side| if s == Side::Branch { &b } else { &m };
    // Styles both sides changed differently, merged field by field once per span triple.
    let mut mixed: HashMap<(usize, usize, usize), TextStyle> = HashMap::new();
    let mut runs: Vec<StyleRun> = Vec::new();
    let mut open: Option<(usize, Cow<TextStyle>)> = None;
    for (i, s) in src.iter().enumerate() {
        let st: Cow<TextStyle> = match *s {
            Src::Typed(x, j, _) => Cow::Borrowed(side(x).style(side(x).span(j)?)?),
            Src::Kept { o: io, b: ib, m: im } => {
                let key = (o.span(io)?, b.span(ib)?, m.span(im)?);
                let (so, sb, sm) = (o.style(key.0)?, b.style(key.1)?, m.style(key.2)?);
                if sb == so {
                    Cow::Borrowed(sm)
                } else if sm == so || sb == sm {
                    Cow::Borrowed(sb)
                } else if let Some(v) = mixed.get(&key) {
                    Cow::Owned(v.clone())
                } else {
                    let v = merge_value(so, sb, sm)?;
                    mixed.insert(key, v.clone());
                    Cow::Owned(v)
                }
            }
            // Typed the same on both sides: with no base to merge against, the styles must agree.
            Src::Same(j, k) => {
                let (sb, sm) = (b.style(b.span(j)?)?, m.style(m.span(k)?)?);
                if sb != sm {
                    return None;
                }
                Cow::Borrowed(sb)
            }
        };
        match &open {
            Some((_, cur)) if **cur == *st => {}
            _ => {
                if let Some((start, cur)) = open.take().filter(|(_, cur)| **cur != *style) {
                    runs.push(StyleRun { start, end: i, style: cur.into_owned() });
                }
                open = Some((i, st));
            }
        }
    }
    if let Some((start, cur)) = open.filter(|(_, cur)| **cur != *style) {
        runs.push(StyleRun { start, end: src.len(), style: cur.into_owned() });
    }
    Some(runs)
}

/// For each char of `t`, the paragraph it is in (the number of line breaks before it; a line break
/// is in the paragraph it ends).
fn paragraph_of(t: &[char]) -> Vec<usize> {
    t.iter()
        .scan(0, |p, c| {
            let at = *p;
            *p += usize::from(*c == '\n');
            Some(at)
        })
        .collect()
}

/// Paragraph settings `o` changed to `b` on the branch and `m` on main, merged field by field;
/// `None` when a field changed both ways, unless the side `wins` changed it, or when a start or level
/// a side changed on its list would be dropped by the other side's list change. The result keeps
/// editing's rules: only a numbered paragraph keeps a start, and a plain one keeps a level only
/// where a side left it plain at that level.
fn merge_para(o: ParaList, b: ParaList, m: ParaList, wins: Option<Side>) -> Option<ParaList> {
    fn field<T: PartialEq>(o: T, b: T, m: T, wins: Option<Side>) -> Option<T> {
        if b == o {
            Some(m)
        } else if m == o || b == m || wins == Some(Side::Branch) {
            Some(b)
        } else {
            (wins == Some(Side::Main)).then_some(m)
        }
    }
    let mut p = ParaList {
        list: field(o.list, b.list, m.list, wins)?,
        indent: field(o.indent, b.indent, m.indent, wins)?,
        start_offset: field(o.start_offset, b.start_offset, m.start_offset, wins)?,
        direction: field(o.direction, b.direction, m.direction, wins)?,
        wrap: field(o.wrap, b.wrap, m.wrap, wins)?,
    };
    // A setting a side changed on the list it kept, dropped by the other side's list change,
    // conflicts (unless the other side wins).
    let sides = [(b, Side::Main), (m, Side::Branch)];
    if p.list != ListStyle::Numbered {
        if sides.iter().any(|&(x, other)| x.list == ListStyle::Numbered && x.start_offset != o.start_offset && wins != Some(other)) {
            return None;
        }
        p.start_offset = 0;
    }
    if p.list == ListStyle::None && ![o, b, m].iter().any(|x| x.list == ListStyle::None && x.indent == p.indent) {
        if p.indent != 0 && sides.iter().any(|&(x, other)| x.list != ListStyle::None && x.indent != o.indent && wins != Some(other)) {
            return None;
        }
        p.indent = 0;
    }
    Some(p)
}

/// The base paragraphs whose settings went into the merged text, each with the side paragraph they
/// came through: (side, base paragraph, that side's paragraph).
type Used = HashSet<(Side, usize, usize)>;

/// The merged paragraphs' list settings; `None` when a paragraph's settings changed both ways.
///
/// A merged paragraph is, on each side, the paragraph its base chars both sides kept are in
/// (wherever a side moved them by typing line breaks before them): those settings merge three
/// ways, field by field. When its kept chars come from paragraphs that were apart (a side deleted
/// the line break between them), it is the first of them, as editing joins paragraphs, and a later
/// one's settings changed by a side that kept them apart conflict.
/// Where one side split a paragraph, the part after the split takes the other side's changes to
/// that paragraph only in fields the splitting side left as they were. A paragraph a
/// side added (typed chars ended by a typed line break, other than in a paragraph that was empty
/// or text typed over base chars that another edit's line break ends) takes the settings its side
/// gave it (both sides', which must agree, for the same edit); one whose text a side typed over
/// base chars is the paragraph the first of them was in; any other, empty or filled in, is the
/// paragraph its line break, or the text's start, starts.
///
/// Also returns which side's paragraph each base paragraph's settings came through.
fn merged_paragraphs(src: &[Src], chars: [&[char]; 3], sides: [&TextData; 3]) -> Option<(Vec<ParaList>, Used)> {
    let [o, b, m] = sides;
    let [po, pb, pm] = chars.map(paragraph_of);
    let ch = |s: &Src| match *s {
        Src::Kept { o: i, .. } => chars[0].get(i),
        Src::Typed(Side::Branch, j, _) | Src::Same(j, _) => chars[1].get(j),
        Src::Typed(Side::Main, k, _) => chars[2].get(k),
    };
    // The side paragraphs base paragraph `po[i]` (`after` 1: the one after it) is on each side,
    // for chars at `i`, `j` and `k`.
    let tie = |(i, j, k): (usize, usize, usize), after: usize| -> Option<[(Side, usize, usize); 2]> {
        let p = po.get(i)? + after;
        Some([(Side::Branch, p, pb.get(j)? + after), (Side::Main, p, pm.get(k)? + after)])
    };
    // A base paragraph's settings through side paragraphs `tb` and `tm`, merged three ways and
    // recorded in `used`. A side paragraph whose settings already went to an earlier paragraph: the
    // other side split it, and its own changes to this part win.
    let tied = |used: &mut Used, [tb, tm]: [(Side, usize, usize); 2]| -> Option<ParaList> {
        let wins = match (used.contains(&tb), used.contains(&tm)) {
            (false, true) => Some(Side::Branch),
            (true, false) => Some(Side::Main),
            _ => None,
        };
        used.extend([tb, tm]);
        merge_para(o.para_list(tb.1), b.para_list(tb.2), m.para_list(tm.2), wins)
    };
    // The settings `s` gives the paragraph it is in (`after` 1: the one it starts, as a line break).
    let lists = |s: &Src, after: usize, used: &mut Used| -> Option<Vec<ParaList>> {
        Some(match *s {
            Src::Kept { o: i, b: j, m: k } => vec![tied(used, tie((i, j, k), after)?)?],
            Src::Typed(Side::Branch, j, _) => vec![b.para_list(pb.get(j)? + after)],
            Src::Typed(Side::Main, k, _) => vec![m.para_list(pm.get(k)? + after)],
            Src::Same(j, k) => vec![b.para_list(pb.get(j)? + after), m.para_list(pm.get(k)? + after)],
        })
    };
    // The base char a typed char's edit replaced, as kept by the other side.
    let over_of = |s: &Src| match *s {
        Src::Typed(Side::Branch, j, Some((i, k))) | Src::Typed(Side::Main, k, Some((i, j))) => Some(Src::Kept { o: i, b: j, m: k }),
        _ => None,
    };
    // One merged paragraph: the line break that starts it (`None`: the text's start), its chars
    // and the merged chars after it.
    let mut used: Used = HashSet::new();
    let mut one = |start: Option<&Src>, body: &[Src], rest: &[Src]| -> Option<ParaList> {
        let mut seen = HashSet::new();
        let mut found = Vec::new();
        let mut head: Option<[(Side, usize, usize); 2]> = None;
        // With kept chars to join to, text a side typed over base chars is in their paragraph.
        let joins = body.iter().any(|s| matches!(s, Src::Kept { .. }));
        for s in body.iter().filter_map(|s| if matches!(s, Src::Kept { .. }) { Some(*s) } else { over_of(s).filter(|_| joins) }) {
            if let Src::Kept { o: i, b: j, m: k } = s {
                let t = tie((i, j, k), 0)?;
                if !seen.insert(t) {
                    continue;
                }
                let Some(f) = head else {
                    head = Some(t);
                    found.push(tied(&mut used, t)?);
                    continue;
                };
                // A later paragraph joined to the first, as editing joins them: it takes the first
                // one's settings. A side that joined them gave its settings to the first; one that
                // kept them apart must have left this one's as they were, or they'd be lost.
                for (e, fe) in t.into_iter().zip(f) {
                    let side = if e.0 == Side::Branch { b } else { m };
                    if e.2 == fe.2 {
                        used.insert(e);
                    } else if o.para_list(e.1) != side.para_list(e.2) {
                        return None;
                    }
                }
            }
        }
        // The base paragraph its line break, or the text's start, starts was empty.
        let filled = match start {
            Some(&Src::Kept { o: i, .. }) => chars[0].get(i + 1).is_none_or(|c| *c == '\n'),
            Some(_) => false,
            None => chars[0].first().is_none_or(|c| *c == '\n'),
        };
        let over = body.iter().find_map(over_of);
        // Text typed over the start of a base paragraph whose other chars both sides kept come
        // next: the first half of that paragraph split.
        let split = over.is_some_and(|o| {
            let first_kept = rest.iter().find(|s| matches!(s, Src::Kept { .. }) || ch(s) == Some(&'\n'));
            matches!((o, first_kept), (Src::Kept { o: i, .. }, Some(&Src::Kept { o: k, .. })) if po.get(i) == po.get(k))
        });
        // Typed chars only, ended by a typed line break: a paragraph a side added, unless its text
        // was typed over base chars and only its line break was typed apart from them, or it is
        // the first half of a split paragraph.
        let ends_typed = body.last().filter(|s| ch(s) == Some(&'\n'));
        if found.is_empty() && !filled && !split && ends_typed.is_some_and(|s| over.is_none() || over_of(s).is_some()) {
            for s in body {
                found.extend(lists(s, 0, &mut used)?);
            }
        }
        // Otherwise it is the paragraph of the first base char a side typed its text over, else
        // the one its line break, or the text's start, starts: its settings merge three ways.
        if found.is_empty() {
            found = match over.map(|s| (s, 0)).or(start.map(|s| (*s, 1))) {
                Some((s, after)) => lists(&s, after, &mut used)?,
                None => {
                    used.extend([(Side::Branch, 0, 0), (Side::Main, 0, 0)]);
                    vec![merge_para(o.para_list(0), b.para_list(0), m.para_list(0), None)?]
                }
            };
        }
        let first = *found.first()?;
        found.iter().all(|l| *l == first).then_some(first)
    };
    let mut out = Vec::new();
    let (mut from, mut start) = (0, None);
    for (i, s) in src.iter().enumerate() {
        if ch(s) == Some(&'\n') {
            out.push(one(start, src.get(from..=i)?, src.get(i + 1..)?)?);
            (from, start) = (i + 1, Some(s));
        }
    }
    out.push(one(start, src.get(from..)?, &[])?);
    Some((out, used))
}

/// Whether the other side left the base chars an edit removed ([`Edits::removed`]) as they were:
/// their style, and their paragraph's settings unless the merged text took that paragraph's
/// settings through that same paragraph of the side (`used`, from [`merged_paragraphs`]). A change
/// there would be lost with the chars, so it conflicts instead.
fn untouched(removed: &[(Side, usize, usize)], chars: [&[char]; 3], sides: [&TextData; 3], used: &Used) -> bool {
    if removed.is_empty() {
        return true;
    }
    let [o, b, m] = sides;
    let [so, sb, sm] = sides.map(Styles::new);
    let [po, pb, pm] = chars.map(paragraph_of);
    removed.iter().all(|&(side, i, j)| {
        let (t, st, p) = if side == Side::Branch { (b, &sb, &pb) } else { (m, &sm, &pm) };
        // The paragraph the char is in (`after` 0) and, for a line break, the one it starts (1),
        // which may hold no chars at all (an empty last paragraph).
        let same_para = |after: usize| match (po.get(i), p.get(j)) {
            (Some(x), Some(y)) => used.contains(&(side, x + after, y + after)) || o.para_list(x + after) == t.para_list(y + after),
            _ => false,
        };
        let starts = if chars[0].get(i) == Some(&'\n') { 1 } else { 0 };
        so.at(i).is_some_and(|s| st.at(j) == Some(s)) && (0..=starts).all(same_para)
    })
}

/// The text settings other than the characters, their styles and paragraphs, merged field by field
/// (a saved layout changed both ways is dropped); `None` when another field changed both ways.
fn merged_settings(o: &TextData, b: &TextData, m: &TextData) -> Option<TextData> {
    let json = |t: &TextData| {
        let mut v = serde_json::to_value(t).ok()?;
        let obj = v.as_object_mut()?;
        BY_CHAR.iter().for_each(|k| {
            obj.remove(*k);
        });
        Some(v)
    };
    let f = merge_fields(&json(o)?, &json(b)?, &json(m)?)?;
    let mut merged = f.merged;
    for name in f.branch.keys() {
        if !SAVED.contains(&name.as_str()) {
            return None;
        }
        merged.remove(name);
    }
    serde_json::from_value(Value::Object(merged)).ok()
}

/// Text `o` changed to `b` on the branch and to `m` on main, merged; `None` when the changes
/// conflict (the same characters edited both ways, or the same setting or style field of a char
/// both kept changed both ways).
pub(super) fn merge_text(o: &TextData, b: &TextData, m: &TextData) -> Option<TextData> {
    let [oc, bc, mc]: [Vec<char>; 3] = [o, b, m].map(|t| t.characters.chars().collect());
    let Edits { src, removed } = merge_edits(&oc, (bc.as_slice(), side_hunks(&oc, &bc, o, b)), (mc.as_slice(), side_hunks(&oc, &mc, o, m)))?;
    let chars = [oc.as_slice(), bc.as_slice(), mc.as_slice()];
    let mut out = merged_settings(o, b, m)?;
    out.style = merge_value(&o.style, &b.style, &m.style)?;
    out.runs = merged_runs(&src, [o, b, m], &out.style)?;
    // Always merged, also when no side keeps its own paragraph list: a uniform list setting lives
    // in the layer's `list`, which `para_list` reads, so paragraphs both sides typed are compared.
    let (paragraphs, used) = merged_paragraphs(&src, chars, [o, b, m])?;
    if !untouched(&removed, chars, [o, b, m], &used) {
        return None;
    }
    out.characters = src
        .iter()
        .filter_map(|s| match *s {
            Src::Kept { o: i, .. } => oc.get(i),
            Src::Typed(Side::Branch, j, _) | Src::Same(j, _) => bc.get(j),
            Src::Typed(Side::Main, k, _) => mc.get(k),
        })
        .collect();
    // Paragraphs that all share one plain list fold into the layer's `list`, as editing does;
    // otherwise `list` is only their fallback, merged where it can be and else the base's.
    let first = paragraphs.first().copied().unwrap_or_default();
    if first == (ParaList { list: first.list, ..ParaList::default() }) && paragraphs.iter().all(|p| *p == first) {
        out.list = first.list;
        out.paragraphs = Vec::new();
    } else {
        out.list = if b.list == o.list {
            m.list
        } else if m.list == o.list || m.list == b.list {
            b.list
        } else {
            o.list
        };
        out.paragraphs = paragraphs;
    }
    out.normalize();
    Some(out)
}

/// The edits that turn `o` into `x`: (base start, base end, typed).
#[cfg(test)]
pub(crate) fn edits_for_test(o: &str, x: &str) -> Vec<(usize, usize, String)> {
    let (oc, xc): (Vec<char>, Vec<char>) = (o.chars().collect(), x.chars().collect());
    hunks(&oc, &xc).iter().map(|h| (h.start, h.end, xc.get(h.at..h.at + h.len).unwrap_or_default().iter().collect())).collect()
}
