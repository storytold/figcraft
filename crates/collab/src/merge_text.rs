//! Three-way merge of a text layer's characters and styled runs, for [`crate::merge`].
//!
//! The base text is cut into its styled runs (the stretches of one style). Each side's edits since
//! the base (characters typed, deleted or restyled) are found char by char and laid on the base
//! runs they touch: an edit inside a run touches that run, one spanning runs touches each of them,
//! and text typed where two runs meet touches both. Runs one edit touches merge as one group. A
//! group only one side edited takes that side's edits, so edits to different runs are all kept; a
//! group both sides edited differently is a conflict of its own (`<id>/kind.run_<n>`, `n` the
//! group's first run counting from 1), resolved for one side. The text's other settings
//! (alignment, resizing, lists…) merge field by field, each field changed both ways a conflict.

use std::ops::Range;

use figcraft_doc::{NodeKind, Shared, TextData, TextStyle};
use serde_json::Value;

use crate::merge::{Fields, Side, merge_fields};

/// A char and its style.
type Styled = (char, TextStyle);

/// Lining two texts up char by char costs a cell per pair of chars; past this many (after the
/// common start and end are taken off), the changed middle is one edit.
const MAX_CELLS: usize = 1 << 22;

/// The settings of a text that are not merged field by field: the characters and their styles
/// merge run by run, and the style chars without a run of their own take follows them.
const BY_RUN: &[&str] = &["characters", "runs", "style"];

/// One side's edit of the base text: chars `start..end` replaced by `with`.
#[derive(Clone, Debug, PartialEq)]
struct Hunk {
    start: usize,
    end: usize,
    with: Vec<Styled>,
}

/// Base runs from `first` on (chars `start..end`) and each side's edits in them.
#[derive(Clone, Debug, PartialEq)]
struct Group {
    first: usize,
    last: usize,
    start: usize,
    end: usize,
    branch: Vec<Hunk>,
    main: Vec<Hunk>,
}

impl Group {
    fn hunks(&self, side: Side) -> &[Hunk] {
        match side {
            Side::Branch => &self.branch,
            Side::Main => &self.main,
        }
    }

    /// The name of its conflict: `run_<n>`, `n` its first run counting from 1.
    fn name(&self) -> String {
        format!("run_{}", self.first + 1)
    }

    /// Whether both sides edited it, differently.
    fn conflicts(&self) -> bool {
        !self.branch.is_empty() && !self.main.is_empty() && self.branch != self.main
    }

    /// The side whose edits it keeps when it isn't in conflict.
    fn edited_by(&self) -> Side {
        if self.branch.is_empty() { Side::Main } else { Side::Branch }
    }
}

/// A text layer's text changed on both sides, merged run by run.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TextMerge {
    base: Vec<Styled>,
    /// The groups of runs edited on either side, in text order.
    groups: Vec<Group>,
    /// Every other setting ([`BY_RUN`] left out), field by field.
    fields: Fields,
    /// The style chars without a run of their own take: a side's changed one (the branch's when
    /// both changed it, which then restyles runs on both sides, a conflict there).
    style: TextStyle,
}

impl TextMerge {
    /// The merge of base text `o` changed to `b` on the branch and `m` on main; `None` when a text
    /// doesn't serialize as an object.
    pub(crate) fn new(o: &TextData, b: &TextData, m: &TextData) -> Option<TextMerge> {
        let settings = |t: &TextData| -> Option<Value> {
            let mut v = serde_json::to_value(t).ok()?;
            let map = v.as_object_mut()?;
            for key in BY_RUN {
                map.remove(*key);
            }
            Some(v)
        };
        let fields = merge_fields(&settings(o)?, &settings(b)?, &settings(m)?)?;
        let style = if b.style == o.style { m.style.clone() } else { b.style.clone() };
        let base = styled(o);
        let (bh, mh) = (hunks(&base, &styled(b)), hunks(&base, &styled(m)));
        let groups = groups(o, &bh, &mh);
        Some(TextMerge { base, groups, fields, style })
    }

    /// The names of the conflicts: groups of runs both sides edited differently (`run_<n>`), then
    /// settings both sides changed differently.
    pub(crate) fn conflicts(&self) -> Vec<String> {
        let runs = self.groups.iter().filter(|g| g.conflicts()).map(Group::name);
        runs.chain(self.fields.branch.keys().cloned()).collect()
    }

    /// The branch's and main's values of conflict `name`: a group's text on each side (`restyled`
    /// when a side changed only its styles), or a setting's value.
    pub(crate) fn values(&self, name: &str) -> Option<(Value, Value)> {
        if let Some(g) = self.groups.iter().find(|g| g.name() == name) {
            let chars = |t: Vec<Styled>| t.into_iter().map(|(c, _)| c).collect::<String>();
            let base = chars(apply(&self.base, g.start..g.end, [].iter()));
            let text = |side: Side| {
                let now = chars(apply(&self.base, g.start..g.end, g.hunks(side).iter()));
                Value::String(if now == base { "restyled".to_string() } else { format!("“{now}”") })
            };
            return Some((text(Side::Branch), text(Side::Main)));
        }
        Some((self.fields.branch.get(name)?.clone(), self.fields.main.get(name)?.clone()))
    }

    /// The merged text (a layer's `kind`), each conflict resolved for the side `pick` gives it
    /// (main for a conflict it has no side for).
    pub(crate) fn resolve(&self, pick: &dyn Fn(&str) -> Option<Side>) -> Option<Value> {
        let edits = self.groups.iter().flat_map(|g| {
            let side = if g.conflicts() { pick(&g.name()).unwrap_or(Side::Main) } else { g.edited_by() };
            g.hunks(side)
        });
        let merged = apply(&self.base, 0..self.base.len(), edits);
        let mut map = self.fields.resolved(pick);
        map.insert("characters".into(), Value::String(merged.iter().map(|(c, _)| c).collect()));
        let mut text: TextData = serde_json::from_value(Value::Object(map)).ok()?;
        text.style = self.style.clone();
        let styles: Vec<TextStyle> = merged.into_iter().map(|(_, s)| s).collect();
        text.set_char_styles(&styles);
        serde_json::to_value(NodeKind::Text(Shared::new(text))).ok()
    }
}

/// `t`'s chars with their styles.
fn styled(t: &TextData) -> Vec<Styled> {
    t.characters.chars().zip(t.char_styles()).collect()
}

/// `base`'s chars `range` with `edits` (inside it, in text order, not overlapping) applied.
fn apply<'a>(base: &[Styled], range: Range<usize>, edits: impl Iterator<Item = &'a Hunk>) -> Vec<Styled> {
    let mut out = Vec::with_capacity(range.len());
    let mut at = range.start;
    for h in edits {
        out.extend_from_slice(base.get(at..h.start).unwrap_or_default());
        out.extend_from_slice(&h.with);
        at = at.max(h.end);
    }
    out.extend_from_slice(base.get(at..range.end).unwrap_or_default());
    out
}

/// Pairs (index in `a`, index in `b`) of the chars a longest common subsequence of `a` and `b`
/// lines up, in order. Past [`MAX_CELLS`], only the common start and end line up.
fn common(a: &[char], b: &[char]) -> Vec<(usize, usize)> {
    let pre = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let rest = a.len().min(b.len()) - pre;
    let suf = a.iter().rev().zip(b.iter().rev()).take(rest).take_while(|(x, y)| x == y).count();
    let (ma, mb) = (a.get(pre..a.len() - suf).unwrap_or_default(), b.get(pre..b.len() - suf).unwrap_or_default());
    let mut out: Vec<(usize, usize)> = (0..pre).map(|i| (i, i)).collect();
    if !ma.is_empty() && !mb.is_empty() && ma.len().saturating_mul(mb.len()) <= MAX_CELLS {
        // `len[i * w + j]`: the longest common subsequence of `ma[i..]` and `mb[j..]`.
        let w = mb.len() + 1;
        let mut len = vec![0u32; (ma.len() + 1) * w];
        let at = |len: &[u32], i: usize, j: usize| len.get(i * w + j).copied().unwrap_or(0);
        for i in (0..ma.len()).rev() {
            for j in (0..mb.len()).rev() {
                let v = if ma.get(i) == mb.get(j) { at(&len, i + 1, j + 1) + 1 } else { at(&len, i + 1, j).max(at(&len, i, j + 1)) };
                if let Some(cell) = len.get_mut(i * w + j) {
                    *cell = v;
                }
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < ma.len() && j < mb.len() {
            if ma.get(i) == mb.get(j) {
                out.push((pre + i, pre + j));
                (i, j) = (i + 1, j + 1);
            } else if at(&len, i + 1, j) >= at(&len, i, j + 1) {
                i += 1;
            } else {
                j += 1;
            }
        }
    }
    out.extend((0..suf).map(|k| (a.len() - suf + k, b.len() - suf + k)));
    out
}

/// `side`'s edits of `base`, in text order: the chars between lined-up chars replaced, and each
/// lined-up char restyled. Restyled and replaced chars next to each other are one edit; typed
/// text (nothing replaced) stays an edit of its own, as it touches the runs on both sides of it.
fn hunks(base: &[Styled], side: &[Styled]) -> Vec<Hunk> {
    let chars = |t: &[Styled]| t.iter().map(|(c, _)| *c).collect::<Vec<char>>();
    let mut out: Vec<Hunk> = Vec::new();
    let mut push = |h: Hunk| match out.last_mut() {
        Some(prev) if prev.end == h.start && prev.start < prev.end && h.start < h.end => {
            prev.end = h.end;
            prev.with.extend(h.with);
        }
        _ => out.push(h),
    };
    let (mut i, mut j) = (0, 0);
    let ends = std::iter::once((base.len(), side.len()));
    for (bi, si) in common(&chars(base), &chars(side)).into_iter().chain(ends) {
        if bi > i || si > j {
            push(Hunk { start: i, end: bi, with: side.get(j..si).unwrap_or_default().to_vec() });
        }
        if let (Some(was), Some(now)) = (base.get(bi), side.get(si))
            && was.1 != now.1
        {
            push(Hunk { start: bi, end: bi + 1, with: vec![now.clone()] });
        }
        (i, j) = (bi + 1, si + 1);
    }
    out
}

/// The base runs (indexes into `spans`) edit `h` touches: those holding the chars it replaces, or
/// for typed text, the runs on both sides of where it goes.
fn touched(spans: &[(usize, usize)], h: &Hunk) -> (usize, usize) {
    let run_of = |i: usize| spans.partition_point(|(_, e)| *e <= i).min(spans.len().saturating_sub(1));
    if h.start < h.end {
        return (run_of(h.start), run_of(h.end - 1));
    }
    let before = if h.start > 0 { run_of(h.start - 1) } else { 0 };
    let after = if h.start < spans.last().map_or(0, |(_, e)| *e) { run_of(h.start) } else { before };
    (before.min(after), before.max(after))
}

/// The groups of `o`'s runs that the branch's edits `bh` and main's `mh` touch: runs one edit
/// touches are one group.
fn groups(o: &TextData, bh: &[Hunk], mh: &[Hunk]) -> Vec<Group> {
    let spans: Vec<(usize, usize)> = o.spans().into_iter().map(|(s, e, _)| (s, e)).collect();
    let mut ranges: Vec<(usize, usize)> = bh.iter().chain(mh).map(|h| touched(&spans, h)).collect();
    ranges.sort_unstable();
    let mut out: Vec<Group> = Vec::new();
    for (first, last) in ranges {
        match out.last_mut() {
            Some(g) if first <= g.last => g.last = g.last.max(last),
            _ => out.push(Group { first, last, start: 0, end: 0, branch: Vec::new(), main: Vec::new() }),
        }
    }
    for g in &mut out {
        g.start = spans.get(g.first).map_or(0, |(s, _)| *s);
        g.end = spans.get(g.last).map_or(0, |(_, e)| *e);
    }
    for (hunks, side) in [(bh, Side::Branch), (mh, Side::Main)] {
        for h in hunks {
            let (first, _) = touched(&spans, h);
            if let Some(g) = out.iter_mut().find(|g| g.first <= first && first <= g.last) {
                match side {
                    Side::Branch => g.branch.push(h.clone()),
                    Side::Main => g.main.push(h.clone()),
                }
            }
        }
    }
    out
}
