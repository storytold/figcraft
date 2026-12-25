//! Three-way merge of a text layer's characters and styled runs, for [`crate::merge`].
//!
//! The base text is cut into its styled runs (the stretches of one style). Each side's edits since
//! the base (characters typed, deleted or restyled) are found char by char and laid on the base
//! runs they touch: an edit inside a run touches that run, one spanning runs touches each of them,
//! and text typed where two runs meet touches both. Where equal chars could line up more than one
//! way, those of the same style line up, so an edit stays on the run it was made in. Runs one edit
//! touches merge as one group. A group only one side edited takes that side's edits, so edits to
//! different runs are all kept; a group both sides edited differently is a conflict of its own
//! (`<id>/kind.run_<n>`, `n` the group's first run counting from 1), resolved for one side.
//!
//! A char without a run of its own takes the text's base style, whichever side's base style the
//! merge keeps: changing the whole text's style changes the base style, not every char.
//!
//! Each paragraph's list settings (as shown, whether the text keeps them per paragraph or as one
//! list for all) stay with that paragraph: a base paragraph is where its first kept char (its
//! closing newline aside, else its opening newline) went, so paragraphs typed before or between
//! others take the settings of the
//! side that typed them. A base paragraph whose settings both sides changed differently is a
//! conflict of its own (`<id>/kind.paragraph_<n>`, from 1); so is one a side changed while the
//! other's text could have moved it (equal chars that line up another way from the end, as when a
//! paragraph equal to its neighbour is typed, or a paragraph retyped whole where more than one
//! paragraph now stands). A paragraph's wrap style compares as the one it shows, so setting the
//! text's wrap style over a paragraph's own changes only the paragraphs it shows on, and merges
//! apart from the paragraph's other list settings. A paragraph one side deleted (or ran into
//! another) while the other changed its settings is a conflict too, one for all the paragraphs a
//! single edit deletes, whichever side their run's conflict takes: resolved for the side that
//! deleted them, they go; for the other, their
//! base chars stay with the changed settings, and the rest of that edit still applies. Paragraphs
//! both sides typed alike merge their wrap style and other list settings apart too, each against
//! the paragraph they were typed in (whose settings a typed paragraph copies); one of those set
//! differently on both sides makes their group of runs a conflict. The
//! text's other settings (alignment, resizing, the base style…) merge field by field, each field
//! changed both ways a conflict.

use std::ops::Range;

use figcraft_doc::{ListStyle, NodeKind, ParaList, Shared, TextData, TextStyle, WrapStyle};
use serde_json::Value;

use crate::merge::{Fields, Side, merge_fields};

/// A char and its own style: `None` for one that takes the text's base style.
type Styled = (char, Option<TextStyle>);

/// Lining two texts up char by char costs a cell per pair of chars; past this many (after the
/// common start and end are taken off), the changed middle is one edit.
const MAX_CELLS: usize = 1 << 22;

/// The settings of a text that are not merged field by field: the characters and their styles
/// merge run by run, the paragraphs' list settings (and the text's list) paragraph by paragraph.
const BY_RUN: &[&str] = &["characters", "runs", "paragraphs", "list"];

/// One side's edit of the base text: chars `start..end` replaced by `with`, which is chars
/// `at..` of the side's text.
#[derive(Clone, Debug)]
struct Hunk {
    start: usize,
    end: usize,
    with: Vec<Styled>,
    at: usize,
}

impl PartialEq for Hunk {
    /// The same edit, wherever each side's other edits put it in that side's text.
    fn eq(&self, other: &Hunk) -> bool {
        (self.start, self.end, &self.with) == (other.start, other.end, &other.with)
    }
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
    /// Both sides made the same edits but gave the paragraphs they typed different list settings.
    lists_differ: bool,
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

    /// Whether both sides edited it differently, or alike but listed what they typed differently.
    fn conflicts(&self) -> bool {
        (!self.branch.is_empty() && !self.main.is_empty() && self.branch != self.main) || self.lists_differ
    }

    /// The side whose edits it keeps when it isn't in conflict.
    fn edited_by(&self) -> Side {
        if self.branch.is_empty() { Side::Main } else { Side::Branch }
    }
}

/// A text's paragraphs, lined up with the base's.
#[derive(Clone, Debug, PartialEq)]
struct Paras {
    /// Each paragraph's list settings as shown, whether kept per paragraph or as the text's list;
    /// a wrap style equal to the text's is none of its own.
    lists: Vec<ParaList>,
    /// The text's list.
    list: ListStyle,
    /// The text's wrap style.
    wrap: WrapStyle,
    /// The paragraph each char is in.
    para_of: Vec<usize>,
    /// The base char each char is lined up with.
    to_base: Vec<Option<usize>>,
    /// The paragraph holding each base paragraph; `None` where it ran into another.
    of_base: Vec<Option<usize>>,
    /// The base paragraphs that lining the chars up from the end ([`common_late`]) puts in
    /// another paragraph, or none of whose chars but the closing newline are kept where more than
    /// one paragraph took their place ([`retyped_apart`]): which one they moved to is unsure.
    unsure: Vec<bool>,
}

impl Paras {
    /// `t`'s paragraphs, its chars lined up with `base`'s by `pairs` (base index, `t` index), or
    /// from the end by `late`.
    fn new(t: &TextData, base: &[Styled], pairs: &[(usize, usize)], late: &[(usize, usize)]) -> Paras {
        let count = t.paragraph_count();
        let para_of = paragraph_of(t.characters.chars());
        let mut to_base = vec![None; para_of.len()];
        for &(i, j) in pairs {
            if let Some(b) = to_base.get_mut(j) {
                *b = Some(i);
            }
        }
        let of_base = of_base(base, pairs, &para_of, count);
        let late = self::of_base(base, late, &para_of, count);
        let apart = retyped_apart(base, pairs, &para_of, count);
        let unsure = of_base.iter().zip(late).zip(apart).map(|((a, b), apart)| *a != b || apart).collect();
        let lists = (0..count)
            .map(|p| {
                let pl = t.para_list(p);
                ParaList { wrap: pl.wrap.filter(|w| *w != t.wrap_style), ..pl }
            })
            .collect();
        Paras { lists, list: t.list, wrap: t.wrap_style, para_of, to_base, of_base, unsure }
    }

    /// List settings `pl` of one of its paragraphs with the wrap style it shows spelled out.
    fn shown(&self, pl: ParaList) -> ParaList {
        ParaList { wrap: Some(pl.wrap.unwrap_or(self.wrap)), ..pl }
    }

    /// The list settings of the paragraphs `hunks` (this side's edits) typed: those a typed char is
    /// in, or a typed newline opens, that hold no base paragraph. Each comes with the base char
    /// where its edit starts.
    fn typed(&self, hunks: &[Hunk]) -> Vec<(ParaList, usize)> {
        let mut paras = Vec::new();
        for h in hunks {
            for (j, (c, _)) in (h.at..).zip(&h.with) {
                if let Some(&p) = self.para_of.get(j) {
                    paras.push((p, h.start));
                    if *c == '\n' {
                        paras.push((p + 1, h.start));
                    }
                }
            }
        }
        paras.dedup_by_key(|(p, _)| *p);
        paras.into_iter().filter(|(p, _)| !self.of_base.contains(&Some(*p))).filter_map(|(p, at)| Some((*self.lists.get(p)?, at))).collect()
    }

    /// The list settings a paragraph typed by an edit starting at char `at` starts with: a copy of
    /// those of the paragraph it was typed in.
    fn source(&self, at: usize) -> ParaList {
        let p = self.para_of.get(at).copied().unwrap_or(self.lists.len().saturating_sub(1));
        self.lists.get(p).copied().unwrap_or_default()
    }
}

/// The paragraph of a text holding each base paragraph (`None` where it ran into another), given
/// the chars `pairs` lines up (base index, text index) and the paragraph each text char is in.
fn of_base(base: &[Styled], pairs: &[(usize, usize)], para_of: &[usize], count: usize) -> Vec<Option<usize>> {
    let mut at = vec![None; base.len()];
    for &(i, j) in pairs {
        if let Some(a) = at.get_mut(i) {
            *a = Some(j);
        }
    }
    let mut out = vec![None; base.iter().filter(|(c, _)| *c == '\n').count() + 1];
    for (p, k) in owners(base, &at, para_of, count).into_iter().enumerate() {
        if let Some(slot) = k.and_then(|k| out.get_mut(k)) {
            *slot = Some(p);
        }
    }
    out
}

/// Where a merged char comes from: the base char it keeps, and the side char it was typed or
/// restyled as.
#[derive(Clone, Copy, Debug, Default)]
struct Origin {
    base: Option<usize>,
    side: Option<(Side, usize)>,
}

/// A text layer's text changed on both sides, merged run by run.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TextMerge {
    base: Vec<Styled>,
    /// The groups of runs edited on either side, in text order.
    groups: Vec<Group>,
    /// Each base paragraph's chars and its opening newline ([`base_paragraphs`]), in order.
    spans: Vec<Range<usize>>,
    base_paras: Paras,
    branch: Paras,
    main: Paras,
    /// Every other setting ([`BY_RUN`] left out), field by field.
    fields: Fields,
    /// The paragraph whose conflict decides each base paragraph's ([`lead`](Self::lead)).
    leads: Vec<usize>,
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
        let base = styled(o);
        let (bs, ms) = (styled(b), styled(m));
        let (bp, mp) = (common(&base, &bs), common(&base, &ms));
        let (bh, mh) = (hunks(&base, &bs, &bp), hunks(&base, &ms, &mp));
        let same: Vec<(usize, usize)> = (0..base.len()).map(|i| (i, i)).collect();
        let base_paras = Paras::new(o, &base, &same, &same);
        let (branch, main) = (Paras::new(b, &base, &bp, &common_late(&base, &bs)), Paras::new(m, &base, &mp, &common_late(&base, &ms)));
        let mut groups = groups(o, &bh, &mh);
        for g in &mut groups {
            let (tb, tm) = (branch.typed(&g.branch), main.typed(&g.main));
            let differ =
                tb.len() != tm.len() || tb.iter().zip(&tm).any(|((b, at), (m, _))| merge_typed(base_paras.source(*at), *b, *m, Side::Main).1);
            g.lists_differ = !g.branch.is_empty() && g.branch == g.main && differ;
        }
        let spans = base_paragraphs(&base).into_iter().map(|(opening, chars)| opening.unwrap_or(chars.start)..chars.end).collect();
        let mut merge = TextMerge { base, groups, spans, base_paras, branch, main, fields, leads: Vec::new() };
        merge.leads = merge.leads();
        Some(merge)
    }

    fn paras(&self, side: Side) -> &Paras {
        match side {
            Side::Branch => &self.branch,
            Side::Main => &self.main,
        }
    }

    /// The names of the conflicts: groups of runs both sides edited differently (`run_<n>`),
    /// paragraphs whose list settings both sides changed differently (`paragraph_<n>`), then
    /// settings both sides changed differently.
    pub(crate) fn conflicts(&self) -> Vec<String> {
        let runs = self.groups.iter().filter(|g| g.conflicts()).map(Group::name);
        let paras = (0..self.base_paras.lists.len()).filter(|k| self.para_conflicts(*k) && self.lead(*k) == *k).map(para_name);
        runs.chain(paras).chain(self.fields.branch.keys().cloned()).collect()
    }

    /// The branch's and main's values of conflict `name`: a group's text on each side (`restyled`
    /// when a side changed only its styles, the typed paragraphs' list settings when both typed
    /// alike), a paragraph's list settings, or a setting's value.
    pub(crate) fn values(&self, name: &str) -> Option<(Value, Value)> {
        if let Some(g) = self.groups.iter().find(|g| g.name() == name) {
            if g.lists_differ {
                let lists = |side: Side| {
                    let typed: Vec<ParaList> = self.paras(side).typed(g.hunks(side)).into_iter().map(|(pl, _)| pl).collect();
                    serde_json::to_value(typed).ok()
                };
                return Some((lists(Side::Branch)?, lists(Side::Main)?));
            }
            let chars = |t: Vec<(Styled, Origin)>| t.into_iter().map(|((c, _), _)| c).collect::<String>();
            let base = chars(self.apply(g.start..g.end, std::iter::empty()));
            let text = |side: Side| {
                let now = chars(self.apply(g.start..g.end, g.hunks(side).iter().map(|h| (side, h))));
                Value::String(if now == base { "restyled".to_string() } else { format!("“{now}”") })
            };
            return Some((text(Side::Branch), text(Side::Main)));
        }
        if let Some(k) = name.strip_prefix("paragraph_").and_then(|n| n.parse::<usize>().ok()).and_then(|n| n.checked_sub(1))
            && self.para_conflicts(k)
        {
            let [_, b, m] = self.para_views(k).map(|v| match v {
                Some(pl) => serde_json::to_value(pl).ok(),
                None => Some(Value::from("deleted")),
            });
            return Some((b?, m?));
        }
        Some((self.fields.branch.get(name)?.clone(), self.fields.main.get(name)?.clone()))
    }

    /// The merged text (a layer's `kind`), each conflict resolved for the side `pick` gives it
    /// (main for a conflict it has no side for).
    pub(crate) fn resolve(&self, pick: &dyn Fn(&str) -> Option<Side>) -> Option<Value> {
        let mut edits: Vec<(Side, Hunk)> = Vec::new();
        for g in &self.groups {
            let side = if g.conflicts() { pick(&g.name()).unwrap_or(Side::Main) } else { g.edited_by() };
            let to_base = &self.paras(side).to_base;
            let mut mine: Vec<Hunk> = Vec::new();
            for h in g.hunks(side) {
                let dropped: Vec<usize> = self.dropped_by(side, h).collect();
                match (dropped.first(), dropped.last()) {
                    // Keeping the paragraphs the other side changed keeps their base chars.
                    (Some(&first), Some(&last)) if pick(&para_name(self.lead(first))).unwrap_or(Side::Main) != side => {
                        mine.extend(around(h, self.span(first).start..self.span(last).end, to_base));
                    }
                    _ => mine.push(h.clone()),
                }
            }
            // Paragraphs the other side's edits delete still go where their conflict picks that
            // side, though the run takes this side's edits.
            let mut deletions = Vec::new();
            if g.conflicts() {
                let other = side.other();
                for h in g.hunks(other) {
                    let dropped: Vec<usize> = self.dropped_by(other, h).collect();
                    if let (Some(&first), Some(&last)) = (dropped.first(), dropped.last())
                        && pick(&para_name(self.lead(first))).unwrap_or(Side::Main) == other
                    {
                        let (start, end) = (self.span(first).start.max(h.start), self.span(last).end.min(h.end));
                        // This side's chars in those paragraphs go with them.
                        // shortcut: text this side typed inside them without replacing any char
                        // stays; drop it too if a deleted paragraph needs to merge exactly.
                        mine = mine.iter().flat_map(|m| around(m, start..end, to_base)).collect();
                        deletions.push((other, Hunk { start, end, with: Vec::new(), at: h.at }));
                    }
                }
            }
            edits.extend(mine.into_iter().map(|h| (side, h)));
            edits.extend(deletions);
        }
        // Those deletions can overlap this side's edits, which `apply` then runs together.
        edits.sort_by_key(|(_, h)| h.start);
        let merged = self.apply(0..self.base.len(), edits.iter().map(|(side, h)| (*side, h)));
        let paras = self.merged_paras(&merged, pick);
        let mut map = self.fields.resolved(pick);
        map.insert("characters".into(), Value::String(merged.iter().map(|((c, _), _)| c).collect()));
        let mut text: TextData = serde_json::from_value(Value::Object(map)).ok()?;
        // Chars without a style of their own take the merged base style.
        let styles: Vec<TextStyle> = merged.into_iter().map(|((_, s), _)| s.unwrap_or_else(|| text.style.clone())).collect();
        text.set_char_styles(&styles);
        // Each paragraph's list settings are spelled out, a wrap style equal to the merged text's as
        // none of its own; one list for all folds into the text's.
        let (o, b) = (self.base_paras.list, self.branch.list);
        text.list = if b == o { self.main.list } else { b };
        let plain = ParaList { list: text.list, ..ParaList::default() };
        let wrap = text.wrap_style;
        text.paragraphs = paras.into_iter().map(|p| p.unwrap_or(plain)).map(|p| ParaList { wrap: p.wrap.filter(|w| *w != wrap), ..p }).collect();
        text.fold_paragraph_lists();
        serde_json::to_value(NodeKind::Text(Shared::new(text))).ok()
    }

    /// The base's chars `range` with `edits` (inside it, in text order) applied, each with where it
    /// comes from. Overlapping edits replace the chars they cover together.
    fn apply<'a>(&self, range: Range<usize>, edits: impl Iterator<Item = (Side, &'a Hunk)>) -> Vec<(Styled, Origin)> {
        let kept = |r: Range<usize>| {
            let chars = self.base.get(r.clone()).unwrap_or_default().iter().cloned();
            chars.zip(r).map(|(c, i)| (c, Origin { base: Some(i), side: None }))
        };
        let mut out = Vec::with_capacity(range.len());
        let mut at = range.start;
        for (side, h) in edits {
            out.extend(kept(at..h.start.max(at)));
            let to_base = &self.paras(side).to_base;
            out.extend(
                h.with.iter().cloned().zip(h.at..).map(|(c, j)| (c, Origin { base: to_base.get(j).copied().flatten(), side: Some((side, j)) })),
            );
            at = at.max(h.end);
        }
        out.extend(kept(at..range.end.max(at)));
        out
    }

    /// Base paragraph `k`'s list settings on `side`, with the paragraphs they come from; `None`
    /// where that side deleted it or ran it into another.
    fn para_on(&self, side: Side, k: usize) -> Option<(ParaList, &Paras)> {
        let p = self.paras(side);
        Some((*p.lists.get(p.of_base.get(k).copied().flatten()?)?, p))
    }

    /// Base paragraph `k`'s chars and its opening newline, which runs it into the one before.
    fn span(&self, k: usize) -> Range<usize> {
        self.spans.get(k).cloned().unwrap_or(0..0)
    }

    /// The base paragraphs, in order, that edit `h` of `side` deletes (or runs into another) while
    /// the other side changed their settings: what happens to them follows the first one's conflict.
    fn dropped_by(&self, side: Side, h: &Hunk) -> impl Iterator<Item = usize> + '_ {
        // Spans are in base order, so only those from the first ending after the edit's start on
        // can overlap it.
        let first = self.spans.partition_point(|s| s.end <= h.start);
        let (start, end) = (h.start, h.end);
        (self.spans.iter().enumerate().skip(first))
            .take_while(move |(_, span)| start < end && span.start < end)
            .map(|(k, _)| k)
            .filter(move |&k| self.drops(side, k))
    }

    /// Whether `side` deleted base paragraph `k` (or ran it into another) while the other side
    /// changed its settings.
    fn drops(&self, side: Side, k: usize) -> bool {
        self.paras(side).of_base.get(k) == Some(&None) && self.para_conflicts(k)
    }

    /// The paragraph whose conflict decides base paragraph `k`'s: the first of the paragraphs that
    /// the edits deleting `k` delete together, linked through any they share, else `k`.
    fn lead(&self, k: usize) -> usize {
        self.leads.get(k).copied().unwrap_or(k)
    }

    /// [`lead`](Self::lead) of every base paragraph: the paragraphs each edit deletes joined, as a
    /// union-find whose roots are the first of their group.
    fn leads(&self) -> Vec<usize> {
        fn root(leads: &[usize], mut k: usize) -> usize {
            while let Some(&p) = leads.get(k).filter(|p| **p != k) {
                k = p;
            }
            k
        }
        let mut leads: Vec<usize> = (0..self.spans.len()).collect();
        for g in &self.groups {
            for side in [Side::Branch, Side::Main] {
                for h in g.hunks(side) {
                    let roots: Vec<usize> = self.dropped_by(side, h).map(|k| root(&leads, k)).collect();
                    let Some(&first) = roots.iter().min() else { continue };
                    for r in roots {
                        if let Some(l) = leads.get_mut(r) {
                            *l = first;
                        }
                    }
                }
            }
        }
        (0..leads.len()).map(|k| root(&leads, k)).collect()
    }

    /// Base paragraph `k`'s list settings in the base, on the branch and on main, each with the
    /// wrap style it shows, so a text's wrap style set over a paragraph's own changes nothing it
    /// shows. One that has no wrap style of its own on either side takes the merged text's: the
    /// text's `wrap_style` merges it. A side that deleted it has none.
    fn para_views(&self, k: usize) -> [Option<ParaList>; 3] {
        let o = self.base_paras.lists.get(k).map(|pl| (*pl, &self.base_paras));
        let all = [o, self.para_on(Side::Branch, k), self.para_on(Side::Main, k)];
        let follows = all[1..].iter().flatten().all(|(pl, _)| pl.wrap.is_none());
        all.map(|v| v.map(|(pl, paras)| if follows { ParaList { wrap: None, ..pl } } else { paras.shown(pl) }))
    }

    /// [`para_views`](Self::para_views) split into the list settings (wrap style aside) and the
    /// wrap style, which merge apart.
    fn para_parts(&self, k: usize) -> ([Option<ParaList>; 3], [Option<Option<WrapStyle>>; 3]) {
        let views = self.para_views(k);
        (views.map(|v| v.map(|pl| ParaList { wrap: None, ..pl })), views.map(|v| v.map(|pl| pl.wrap)))
    }

    /// Whether the sides give base paragraph `k` different values `[base, branch, main]` of one
    /// part of its settings, both changed or one changed where the other's text may have moved it.
    /// A side that deleted the paragraph conflicts with the other only where that one changed it.
    fn part_conflicts<T: PartialEq>(&self, k: usize, [o, b, m]: &[Option<T>; 3]) -> bool {
        let unsure = |side: Side| self.paras(side).unsure.get(k).copied().unwrap_or(false);
        b != m
            && match (b, m) {
                (None, _) => m != o,
                (_, None) => b != o,
                _ => (m != o && (b != o || unsure(Side::Branch))) || (unsure(Side::Main) && b != o),
            }
    }

    /// Whether base paragraph `k`'s list settings or its wrap style conflict.
    fn para_conflicts(&self, k: usize) -> bool {
        let (lists, wraps) = self.para_parts(k);
        self.part_conflicts(k, &lists) || self.part_conflicts(k, &wraps)
    }

    /// Base paragraph `k`'s merged value of one part of its settings: a side's change, or the side
    /// `pick` gives the paragraph's conflict; the other side's where that side deleted it but the
    /// merged text keeps it.
    fn merged_part<T: PartialEq>(&self, k: usize, part: [Option<T>; 3], pick: &dyn Fn(&str) -> Option<Side>) -> Option<T> {
        let branch = if self.part_conflicts(k, &part) { pick(&para_name(self.lead(k))) == Some(Side::Branch) } else { part[1] != part[0] };
        let [_, b, m] = part;
        if branch { b.or(m) } else { m.or(b) }
    }

    /// Base paragraph `k`'s merged list settings, its list settings and wrap style merged apart.
    fn merged_para(&self, k: usize, pick: &dyn Fn(&str) -> Option<Side>) -> Option<ParaList> {
        let (lists, wraps) = self.para_parts(k);
        Some(ParaList { wrap: self.merged_part(k, wraps, pick)?, ..self.merged_part(k, lists, pick)? })
    }

    /// The list settings of each paragraph of `merged`: a base paragraph's merged ones, and a
    /// typed paragraph's from the side that typed it (its opening newline, else its first char).
    fn merged_paras(&self, merged: &[(Styled, Origin)], pick: &dyn Fn(&str) -> Option<Side>) -> Vec<Option<ParaList>> {
        let para_of = paragraph_of(merged.iter().map(|((c, _), _)| *c));
        let mut at = vec![None; self.base.len()];
        for (i, (_, o)) in merged.iter().enumerate() {
            if let Some(slot) = o.base.and_then(|b| at.get_mut(b)) {
                *slot = Some(i);
            }
        }
        let count = merged.iter().filter(|((c, _), _)| *c == '\n').count() + 1;
        let starts: Vec<usize> =
            std::iter::once(0).chain(merged.iter().enumerate().filter(|(_, ((c, _), _))| *c == '\n').map(|(i, _)| i + 1)).collect();
        let typed = |p: usize| -> Option<ParaList> {
            let start = starts.get(p).copied().unwrap_or(merged.len());
            let opening = start.checked_sub(1).and_then(|i| merged.get(i)).and_then(|(_, o)| o.side).map(|s| (s, 1));
            let first = merged.get(start).and_then(|(_, o)| o.side).map(|s| (s, 0));
            let ((side, j), next) = opening.or(first)?;
            let list = |side: Side, j: usize| {
                let paras = self.paras(side);
                paras.lists.get(paras.para_of.get(j)? + next).copied()
            };
            let own = list(side, j)?;
            // A paragraph both sides typed alike merges its list settings and wrap style apart.
            let Some((twin, at)) = self.twin(side, j).and_then(|(t, at)| Some((list(side.other(), t)?, at))) else { return Some(own) };
            let (b, m) = if side == Side::Branch { (own, twin) } else { (twin, own) };
            Some(merge_typed(self.base_paras.source(at), b, m, side).0)
        };
        let owners = owners(&self.base, &at, &para_of, count);
        owners.into_iter().enumerate().map(|(p, k)| k.map_or_else(|| typed(p), |k| self.merged_para(k, pick))).collect()
    }

    /// The other side's char typed as `side`'s char `j`, where both sides made the same edits, and
    /// the base char where that edit starts.
    fn twin(&self, side: Side, j: usize) -> Option<(usize, usize)> {
        self.groups.iter().filter(|g| g.branch == g.main).find_map(|g| {
            let mine = g.hunks(side).iter().position(|h| (h.at..h.at + h.with.len()).contains(&j))?;
            let (h, other) = (g.hunks(side).get(mine)?, g.hunks(side.other()).get(mine)?);
            Some((other.at + (j - h.at), h.start))
        })
    }
}

/// Edit `h` split around base chars `cut` (clamped to the chars it replaces), which it no longer
/// touches: its chars lined up (`to_base`, its side's) before them go before, those lined up after
/// them after, and those lined up inside them go, as do all its chars when it replaces only chars
/// of `cut`. Chars typed with none lined up inside `cut` go before it when the edit replaces chars
/// before it, else after.
fn around(h: &Hunk, cut: Range<usize>, to_base: &[Option<usize>]) -> impl Iterator<Item = Hunk> {
    let (start, end) = (cut.start.clamp(h.start, h.end), cut.end.clamp(h.start, h.end));
    let n = h.with.len();
    let base = |i: &usize| to_base.get(h.at + i).copied().flatten();
    let inside = |i: &usize| base(i).is_some_and(|b| start <= b && b < end);
    let (head, tail) = if h.start < h.end && (start, end) == (h.start, h.end) {
        (0, n)
    } else {
        match ((0..n).find(inside), (0..n).rev().find(inside)) {
            (Some(first), Some(last)) => (first, last + 1),
            _ => {
                let split = if h.start < start {
                    (0..n).find(|i| base(i).is_some_and(|b| b >= end)).unwrap_or(n)
                } else {
                    (0..n).rev().find(|i| base(i).is_some_and(|b| b < start)).map_or(0, |i| i + 1)
                };
                (split, split)
            }
        }
    };
    let before = Hunk { start: h.start, end: start, with: h.with.get(..head).unwrap_or_default().to_vec(), at: h.at };
    let after = Hunk { start: end, end: h.end, with: h.with.get(tail..).unwrap_or_default().to_vec(), at: h.at + tail };
    [before, after].into_iter().filter(|h| h.start < h.end || !h.with.is_empty())
}

/// A paragraph both sides typed alike, with list settings `b` on the branch and `m` on main,
/// merged against `o`, those it started with (a copy of the paragraph it was typed in): its wrap
/// style and its other list settings apart, each a side's change, or `side`'s where both changed
/// it differently. Also whether they did.
fn merge_typed(o: ParaList, b: ParaList, m: ParaList, side: Side) -> (ParaList, bool) {
    fn part<T: PartialEq>(o: T, b: T, m: T, side: Side) -> (T, bool) {
        let both = b != m && b != o && m != o;
        let branch = if both { side == Side::Branch } else { b != o };
        (if branch { b } else { m }, both)
    }
    let rest = |pl: ParaList| ParaList { wrap: None, ..pl };
    let (wrap, a) = part(o.wrap, b.wrap, m.wrap, side);
    let (pl, c) = part(rest(o), rest(b), rest(m), side);
    (ParaList { wrap, ..pl }, a || c)
}

/// The name of base paragraph `k`'s conflict: `paragraph_<n>`, `n` counting from 1.
fn para_name(k: usize) -> String {
    format!("paragraph_{}", k + 1)
}

/// The paragraph each of `chars` is in (a newline is in the paragraph it ends).
fn paragraph_of(chars: impl Iterator<Item = char>) -> Vec<usize> {
    chars
        .scan(0, |p, c| {
            let at = *p;
            *p += usize::from(c == '\n');
            Some(at)
        })
        .collect()
}

/// The base paragraph each of a text's `count` paragraphs holds (`None`: one typed since), from
/// the text's char each base char went to (`at`) and the paragraph each of its chars is in. A
/// paragraph holds the first base paragraph whose chars went there; else the first whose opening
/// newline led there (the text's start for the first paragraph). A closing newline only marks
/// where a paragraph's place ends: one whose opening newline and other chars all went is gone.
fn owners(base: &[Styled], at: &[Option<usize>], para_of: &[usize], count: usize) -> Vec<Option<usize>> {
    let para = |i: usize| at.get(i).copied().flatten().and_then(|j| para_of.get(j).copied());
    let (mut by_chars, mut by_opening) = (vec![None; count], vec![None; count]);
    let hold = |v: &mut Vec<Option<usize>>, p: usize, k: usize| {
        if let Some(slot) = v.get_mut(p)
            && slot.is_none()
        {
            *slot = Some(k);
        }
    };
    for (k, (opening, chars)) in base_paragraphs(base).into_iter().enumerate() {
        if let Some(p) = chars.filter(|i| base.get(*i).is_some_and(|(c, _)| *c != '\n')).find_map(para) {
            hold(&mut by_chars, p, k);
        } else if let Some(p) = opening.map_or(Some(0), |n| para(n).map(|p| p + 1)) {
            hold(&mut by_opening, p, k);
        }
    }
    by_chars.into_iter().zip(by_opening).map(|(c, o)| c.or(o)).collect()
}

/// Each base paragraph's opening newline (none for the first) and its chars, its closing newline
/// too.
fn base_paragraphs(base: &[Styled]) -> Vec<(Option<usize>, Range<usize>)> {
    let newlines: Vec<usize> = base.iter().enumerate().filter(|(_, (c, _))| *c == '\n').map(|(i, _)| i).collect();
    (0..=newlines.len())
        .map(|k| {
            let opening = k.checked_sub(1).and_then(|n| newlines.get(n)).copied();
            (opening, opening.map_or(0, |n| n + 1)..newlines.get(k).map_or(base.len(), |n| n + 1))
        })
        .collect()
}

/// The base paragraphs none of whose chars but the closing newline `pairs` lines up (base index,
/// text index) whose place in the text, from their opening newline to their closing one (else the
/// next char kept after them), is more than one paragraph: which of those took their place is
/// unsure.
fn retyped_apart(base: &[Styled], pairs: &[(usize, usize)], para_of: &[usize], count: usize) -> Vec<bool> {
    let para = |j: usize| para_of.get(j).copied();
    base_paragraphs(base)
        .into_iter()
        .map(|(opening, chars)| {
            // `pairs` is in base order: the first kept char from the paragraph's start on. A kept
            // closing newline only marks where the paragraph's place ends.
            let next = pairs.get(pairs.partition_point(|(i, _)| *i < chars.start));
            if next.is_some_and(|(i, _)| chars.contains(i) && base.get(*i).is_some_and(|(c, _)| *c != '\n')) {
                return false;
            }
            let first = match opening {
                None => Some(0),
                Some(n) => pairs.binary_search_by_key(&n, |(i, _)| *i).ok().and_then(|at| pairs.get(at)).and_then(|(_, j)| para(*j)).map(|p| p + 1),
            };
            let last = next.map_or(Some(count.saturating_sub(1)), |(_, j)| para(*j));
            first.zip(last).is_some_and(|(f, l)| l > f)
        })
        .collect()
}

/// `t`'s chars with their own styles.
fn styled(t: &TextData) -> Vec<Styled> {
    let own = t.spans().into_iter().flat_map(|(start, end, s)| std::iter::repeat_n((*s != t.style).then_some(s), end - start));
    t.characters.chars().zip(own).map(|(c, s)| (c, s.cloned())).collect()
}

/// Chars, each with a number for its style.
type Keyed = Vec<(char, usize)>;

/// `a`'s and `b`'s chars, each with a number for its style (equal styles, equal numbers).
fn keyed<'a>(a: &'a [Styled], b: &'a [Styled]) -> (Keyed, Keyed) {
    let mut seen: Vec<&'a Option<TextStyle>> = Vec::new();
    let mut key = |(c, s): &'a Styled| {
        let n = seen.iter().position(|t| *t == s).unwrap_or_else(|| {
            seen.push(s);
            seen.len() - 1
        });
        (*c, n)
    };
    let ka = a.iter().map(&mut key).collect();
    (ka, b.iter().map(&mut key).collect())
}

/// Pairs (index in `a`, index in `b`) of the chars a longest common subsequence of `a` and `b`
/// lines up, in order; of those, one lining up the most chars of the same style. Past
/// [`MAX_CELLS`], only the common start and end line up.
fn common(a: &[Styled], b: &[Styled]) -> Vec<(usize, usize)> {
    let pre = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let rest = a.len().min(b.len()) - pre;
    let suf = a.iter().rev().zip(b.iter().rev()).take(rest).take_while(|(x, y)| x == y).count();
    let (ma, mb) = (a.get(pre..a.len() - suf).unwrap_or_default(), b.get(pre..b.len() - suf).unwrap_or_default());
    let mut out: Vec<(usize, usize)> = (0..pre).map(|i| (i, i)).collect();
    if !ma.is_empty() && !mb.is_empty() && ma.len().saturating_mul(mb.len()) <= MAX_CELLS {
        let (ka, kb) = keyed(ma, mb);
        // A pair of equal chars scores the chars lined up (high half) and those of the same style
        // (low half), so more chars always win and the style only picks among equal lineups.
        let score = |i: usize, j: usize| match (ka.get(i), kb.get(j)) {
            (Some(x), Some(y)) if x.0 == y.0 => Some((1u64 << 32) | u64::from(x.1 == y.1)),
            _ => None,
        };
        // `best[i * w + j]`: the best score lining up `ma[i..]` and `mb[j..]`.
        let w = mb.len() + 1;
        let mut best = vec![0u64; (ma.len() + 1) * w];
        let at = |best: &[u64], i: usize, j: usize| best.get(i * w + j).copied().unwrap_or(0);
        for i in (0..ma.len()).rev() {
            for j in (0..mb.len()).rev() {
                let skip = at(&best, i + 1, j).max(at(&best, i, j + 1));
                let v = score(i, j).map_or(skip, |s| skip.max(at(&best, i + 1, j + 1) + s));
                if let Some(cell) = best.get_mut(i * w + j) {
                    *cell = v;
                }
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < ma.len() && j < mb.len() {
            if score(i, j).is_some_and(|s| at(&best, i, j) == at(&best, i + 1, j + 1) + s) {
                out.push((pre + i, pre + j));
                (i, j) = (i + 1, j + 1);
            } else if at(&best, i + 1, j) >= at(&best, i, j + 1) {
                i += 1;
            } else {
                j += 1;
            }
        }
    }
    out.extend((0..suf).map(|k| (a.len() - suf + k, b.len() - suf + k)));
    out
}

/// [`common`] lined up from the end: where equal chars could line up more than one way, the later
/// ones do (the common end is taken off first).
fn common_late(a: &[Styled], b: &[Styled]) -> Vec<(usize, usize)> {
    let rev = |s: &[Styled]| s.iter().rev().cloned().collect::<Vec<_>>();
    let (n, m) = (a.len(), b.len());
    common(&rev(a), &rev(b)).into_iter().rev().map(|(i, j)| (n - 1 - i, m - 1 - j)).collect()
}

/// `side`'s edits of `base`, in text order, given the chars `pairs` lines up ([`common`]): the
/// chars between lined-up chars replaced, and each lined-up char restyled. Restyled and replaced
/// chars next to each other are one edit; typed text (nothing replaced) stays an edit of its own,
/// as it touches the runs on both sides of it.
fn hunks(base: &[Styled], side: &[Styled], pairs: &[(usize, usize)]) -> Vec<Hunk> {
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
    for (bi, si) in pairs.iter().copied().chain(ends) {
        if bi > i || si > j {
            push(Hunk { start: i, end: bi, with: side.get(j..si).unwrap_or_default().to_vec(), at: j });
        }
        if let (Some(was), Some(now)) = (base.get(bi), side.get(si))
            && was.1 != now.1
        {
            push(Hunk { start: bi, end: bi + 1, with: vec![now.clone()], at: si });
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
            _ => out.push(Group { first, last, start: 0, end: 0, branch: Vec::new(), main: Vec::new(), lists_differ: false }),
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
