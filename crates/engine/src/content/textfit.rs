//! `text.fit`: text sized to fit its box, for headlines, posts and cards whose copy changes (a
//! carousel filled from data, a translated headline). The largest font size, between a floor and a
//! ceiling, at which the text stays within its box and `maxLines` lines and breaks no word in the
//! middle. The ceiling is the size the text has, unless the call gives a box or a `maxSize`: then
//! the text may grow too. A last line that is a single word (an orphan) can be avoided by shrinking
//! a little more, else by keeping the last two words together with a no-break space. Every style run
//! scales by the same factor, so mixed sizes keep their proportions.
//!
//! `text.measure`: the size a text would have, without a layer for it.

use figcraft_doc::{Document, LetterSpacing, LineHeight, Node, NodeId, NodeKind, Sizing, TextAutoResize, TextData, TextStyle, WrapStyle};
use serde_json::{Map, Value, json};

use crate::cmd::CommandSpec;
use crate::params::{boolean, get, num, req_num, req_targets, string};
use crate::{Result, Session, bad, spec};

const CMD: &str = "text.fit";
const MEASURE: &str = "text.measure";

/// The smallest size a text that may grow gets when the call names none: smaller text can't be read.
const MIN_SIZE: f64 = 8.0;
/// The largest font size a text can have.
const MAX_SIZE: f64 = 5000.0;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        spec!(
            "text.fit",
            "Fit text to its box",
            "{ids? (text layers; default the selection), width?, height? (px: give the text this box first; without height it is as tall as its text), minSize? (smallest font size, px; default 60% of the current, with same of the smallest, or 8 when it may grow), maxSize? (largest font size, px; default the current, or no limit with width or height), maxLines? (default: the layer's own line limit, else only the box height), orphans? (avoid a one-word last line; default true, or false when it may grow), same? (true: one size for all the texts, the largest at which each fits)}  the largest font size at which the text fits and no word is broken. Only shrinks, unless width, height or maxSize is given: then it may grow. Without width the text needs a fixed width (fixed or auto-height text)  → {fitted: [{id, fontSize, lines, width, height (of the drawn text), fits, orphan}], warnings? (which text doesn't fit at minSize, and why; which is smaller than minSize already and may not grow)}",
            true,
            fit
        ),
        spec!(
            "text.measure",
            "Measure text",
            "{text, props? {node.set text keys: fontFamily, fontStyle, fontSize, lineHeight, …}, width? (wrap at this width; default: one line per paragraph)}  changes nothing  → {width, height, lines, warnings? (a word wider than width, a missing font)}",
            false,
            measure_text
        ),
    ]
}

/// How a text lays out at one size.
struct Measured {
    lines: usize,
    width: f64,
    height: f64,
    /// The last line is one word, wrapped from the line above rather than a paragraph of its own
    /// after a hard break, which no size can fix.
    orphan: bool,
    /// The first word a line breaks in the middle.
    broken: Option<String>,
    /// The char each line ends before.
    ends: Vec<usize>,
}

fn measure(t: &TextData, width: f64) -> Measured {
    let mut t = t.clone();
    // Every line counts, not only those the layer's own line limit shows.
    t.max_lines = 0;
    let l = figcraft_text::layout(&t, Some(width), None);
    let orphan = l.lines.len() > 1
        && l.lines.last().is_some_and(|line| {
            let mut before = t.characters.chars().skip(line.char_start.saturating_sub(1));
            let wrapped = line.char_start > 0 && before.next() != Some('\n');
            wrapped
                && t.characters
                    .chars()
                    .skip(line.char_start)
                    .take(line.char_end.saturating_sub(line.char_start))
                    .collect::<String>()
                    .split_whitespace()
                    .count()
                    == 1
        });
    let ends = l.lines.iter().map(|l| l.char_end).collect();
    Measured { lines: l.lines.len(), width: l.width, height: l.height, orphan, broken: broken_word(&t, &l), ends }
}

/// The first word a line of `l`, the layout of `t`, breaks in the middle, without its soft hyphens.
fn broken_word(t: &TextData, l: &figcraft_text::TextLayout) -> Option<String> {
    if !l.lines.iter().any(|line| line.splits_word) {
        return None;
    }
    let chars: Vec<char> = t.characters.chars().collect();
    let word = l.split_words(&chars).into_iter().next()?;
    Some(chars.get(word)?.iter().filter(|c| **c != '\u{AD}').collect())
}

/// What a text has to stay within.
struct Limits {
    width: f64,
    /// Infinite for a text as tall as its lines.
    height: f64,
    lines: Option<usize>,
}

impl Limits {
    /// Why `m` doesn't fit, or `None` when it does.
    fn exceeded(&self, m: &Measured) -> Option<String> {
        if let Some(word) = &m.broken {
            let short: String = word.chars().take(40).collect();
            return Some(format!("\"{short}{}\" is wider than its {} px box", if short.len() < word.len() { "…" } else { "" }, px(self.width)));
        }
        if m.width > self.width + 0.5 {
            return Some(format!("it is {} px wide in a {} px box", px(m.width), px(self.width)));
        }
        if let Some(max) = self.lines.filter(|max| m.lines > *max) {
            return Some(format!("it takes {} lines and maxLines is {max}", m.lines));
        }
        (m.height > self.height + 0.5).then(|| format!("it is {} px tall in a {} px box", px(m.height), px(self.height)))
    }

    fn fits(&self, t: &TextData) -> bool {
        self.exceeded(&measure(t, self.width)).is_none()
    }
}

fn px(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

fn hundredth(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

/// `t` with its own font size set to `size` and every run scaled with it: sizes round to a tenth
/// (the layer's own is exactly `size`), and lengths in pixels (line height, letter spacing) follow.
fn resized(t: &TextData, size: f64) -> TextData {
    let mut t = t.clone();
    let from = t.style.font_size.max(1.0);
    if size == from {
        return t;
    }
    let k = size / from;
    let count = t.char_count();
    t.restyle(0, count, |st| {
        let own = st.font_size == from;
        crate::cmd::arrange::scale_text_style(st, k);
        st.font_size = if own { size } else { px(st.font_size).clamp(1.0, MAX_SIZE) };
        if let LineHeight::Pixels(v) = &mut st.line_height {
            *v = hundredth(*v);
        }
        if let LetterSpacing::Pixels(v) = &mut st.letter_spacing {
            *v = hundredth(*v);
        }
    });
    t
}

/// The options of one call.
struct Options {
    lines: Option<usize>,
    min: Option<f64>,
    max: Option<f64>,
    /// The text may get larger than it is.
    grow: bool,
    orphans: bool,
}

impl Options {
    fn read(cmd: &str, p: &Value, grow: bool) -> Result<Self> {
        let max = match get(p, "maxSize") {
            None => None,
            Some(_) => Some(req_num(cmd, p, "maxSize")?).filter(|v| *v >= 1.0).map(Some).ok_or_else(|| bad(cmd, "`maxSize` must be 1 or more"))?,
        };
        let min = num(p, "minSize").filter(|v| *v >= 1.0);
        if let (Some(min), Some(max)) = (min, max)
            && min > max
        {
            return Err(bad(cmd, format!("`minSize` ({min}) is larger than `maxSize` ({max})")));
        }
        let grow = grow || max.is_some();
        let lines = num(p, "maxLines").filter(|v| *v >= 1.0).map(|v| v.min(1000.0) as usize);
        Ok(Self { lines, min, max, grow, orphans: boolean(p, "orphans").unwrap_or(!grow) })
    }

    /// The smallest and the largest size to try for a text of `size`.
    fn range(&self, size: f64) -> (f64, f64) {
        let max = if self.grow { self.max.unwrap_or(MAX_SIZE) } else { size }.min(MAX_SIZE);
        let min = self.min.unwrap_or(if self.grow { MIN_SIZE } else { size * 0.6 });
        (min.max(1.0).min(max), max)
    }
}

/// A text to fit: what it is, what limits it and the sizes to try.
struct Job {
    id: NodeId,
    text: TextData,
    limits: Limits,
    min: f64,
    max: f64,
    /// What no other text it shares a size with may take it below: the size the call names, or the
    /// one that keeps its smallest style at 1 px.
    floor: f64,
    /// The smallest size the call names, when the text is smaller already and may not grow.
    under: Option<f64>,
    /// Its height is what its siblings leave of their auto layout parent.
    fills: bool,
}

impl Job {
    fn new(cmd: &str, doc: &Document, id: NodeId, o: &Options) -> Result<Self> {
        let n = doc.node(id).ok_or_else(|| bad(cmd, format!("no layer {id}")))?;
        let NodeKind::Text(t) = &n.kind else { return Err(bad(cmd, format!("{id} is not text"))) };
        if t.path.is_some() {
            return Err(bad(cmd, format!("{id} is text on a path, which has no box to fit")));
        }
        if t.auto_resize == TextAutoResize::WidthAndHeight {
            return Err(bad(cmd, format!("{id} grows to its text: pass `width`, or give it a fixed width (auto height or fixed) first")));
        }
        let boxed = matches!(t.auto_resize, TextAutoResize::None | TextAutoResize::Truncate);
        // Lines past the layer's own limit wouldn't show.
        let own = (t.truncates() && t.max_lines > 0).then_some(t.max_lines as usize);
        let lines = o.lines.into_iter().chain(own).min();
        let (width, height) = committed_box(doc, n);
        let fills = boxed && n.child_layout.sizing_v == Sizing::Fill && placed_by_parent(doc, n);
        let limits = Limits { width, height: if boxed { height } else { most_height(doc, n) }, lines };
        let size = t.style.font_size.max(1.0);
        let (min, max) = o.range(size);
        // Room for the largest run to grow in proportion.
        let largest = t.runs.iter().map(|r| r.style.font_size).fold(size, f64::max);
        let max = max.min(MAX_SIZE * size / largest);
        if let Some(asked) = o.min.filter(|m| o.grow && *m > max) {
            return Err(bad(cmd, format!("`minSize` ({asked}) is too large for {id}: its largest style would pass {MAX_SIZE} px above {}", px(max))));
        }
        // And for the smallest to shrink in proportion: no style goes below 1 px.
        let smallest = t.runs.iter().map(|r| r.style.font_size).fold(size, f64::min).max(1.0);
        let least = size / smallest;
        if o.grow && least > max {
            return Err(bad(
                cmd,
                format!("`maxSize` ({}) is too small for {id}: its smallest style would go below 1 px under {}", px(max), px(least)),
            ));
        }
        let min = min.max(least).min(max);
        let floor = o.min.unwrap_or(1.0).max(least);
        if o.grow && o.max.is_none() && limits.lines.is_none() && limits.height.is_infinite() {
            return Err(bad(cmd, format!("nothing limits the size of {id}: pass `height`, `maxLines` or `maxSize`")));
        }
        Ok(Self { id, text: TextData::clone(t), limits, min, max, floor, under: o.min.filter(|m| !o.grow && *m > max), fills })
    }

    /// Nothing to read: fits at any size.
    fn blank(&self) -> bool {
        self.text.characters.trim().is_empty()
    }
}

/// The largest size every one of `jobs` fits at: the ceiling exactly, else a whole tenth, else the
/// floor (which may not fit). Blank text keeps its size, the smallest of them when several do, as
/// far as the floor and the ceiling allow. An error when one text's ceiling is below what another
/// may shrink to.
fn largest(cmd: &str, jobs: &[Job]) -> Result<f64> {
    let (min, max) = shared_range(jobs);
    let floor = jobs.iter().map(|j| j.floor).fold(1.0, f64::max);
    if floor > max && jobs.iter().any(|j| j.text.style.font_size > max) {
        let held = jobs.iter().find(|j| j.max <= max).map_or(NodeId(0), |j| j.id);
        return Err(bad(
            cmd,
            format!(
                "no size suits all of these texts: {held} allows {} px at most and another needs {} px at least; pass a smaller `minSize`, a `maxSize`, or fit them apart",
                px(max),
                px(floor)
            ),
        ));
    }
    if jobs.iter().all(Job::blank) {
        return Ok(jobs.iter().map(|j| j.text.style.font_size).fold(MAX_SIZE, f64::min).max(min).min(max));
    }
    let jobs: Vec<&Job> = jobs.iter().filter(|j| !j.blank()).collect();
    let fits = |size: f64| jobs.iter().all(|j| j.limits.fits(&resized(&j.text, size)));
    if fits(max) {
        return Ok(max);
    }
    // In tenths: `hi` doesn't fit, `lo` stands for the floor.
    let (lo, hi) = ((min * 10.0).floor() as u32, (max * 10.0).ceil() as u32);
    let at = |tenths: u32| (f64::from(tenths) / 10.0).max(min);
    if jobs.iter().any(|j| uneven_lines(&j.text)) {
        return Ok(largest_uneven(&jobs, lo, hi, &at).map_or(min, at));
    }
    Ok(if fits(min) { at(last_true(lo, hi, |t| fits(at(t)))) } else { min })
}

/// The smallest and the largest size to try for `jobs` that share one.
fn shared_range(jobs: &[Job]) -> (f64, f64) {
    let max = jobs.iter().map(|j| j.max).fold(MAX_SIZE, f64::min);
    let floor = jobs.iter().map(|j| j.floor).fold(1.0, f64::max);
    (jobs.iter().map(|j| j.min).fold(MAX_SIZE, f64::min).max(floor).min(max), max)
}

/// The last of `lo..hi` for which `holds`, which is true at `lo` and, once false, stays false.
fn last_true(mut lo: u32, mut hi: u32, holds: impl Fn(u32) -> bool) -> u32 {
    while hi - lo > 1 {
        let mid = lo.midpoint(hi);
        if holds(mid) { lo = mid } else { hi = mid }
    }
    lo
}

/// Whether the lines of `t` can differ in height by the styles on them.
fn uneven_lines(t: &TextData) -> bool {
    let sets = |s: &TextStyle| (s.font_size, s.line_height, s.font_family.clone(), s.font_style.clone());
    let own = sets(&t.style);
    t.runs.iter().any(|r| sets(&r.style) != own)
}

/// [`largest`] for texts with lines of different heights, in tenths (`lo..hi`), or `None` when no
/// size fits. A larger size can fit where a smaller one doesn't: a tall word that moves up to
/// another tall word's line saves a line's height, though every glyph grew. While the lines break at
/// the same places the height only grows with the size, so each such stretch of sizes is searched on
/// its own, from the largest down.
fn largest_uneven(jobs: &[&Job], lo: u32, hi: u32, size: &dyn Fn(u32) -> f64) -> Option<u32> {
    // The least height of a line of each text, as a share of its size.
    let thinnest: Vec<f64> = jobs.iter().map(|j| thinnest_line(&j.text)).collect();
    // What only gets worse with the size, whatever the lines hold.
    let possible = |t: u32| {
        jobs.iter().zip(&thinnest).all(|(j, thin)| {
            let m = measure(&resized(&j.text, size(t)), j.limits.width);
            // A line worked out from the font rounds to whole pixels, down by up to half of one.
            let least = m.lines.saturating_sub(1) as f64 * (thin * size(t) - 0.5).max(0.0);
            let flat = Measured { height: least, ..m };
            j.limits.exceeded(&flat).is_none()
        })
    };
    // Where every line ends, and whether all of it fits.
    let look = |t: u32| {
        let (mut ends, mut fits) = (Vec::new(), true);
        for j in jobs {
            let m = measure(&resized(&j.text, size(t)), j.limits.width);
            fits &= j.limits.exceeded(&m).is_none();
            ends.push(m.ends);
        }
        (ends, fits)
    };
    if !possible(lo) {
        return None;
    }
    // Balanced and pretty lines can break anywhere from one size to the next.
    let steady = jobs.iter().all(|j| j.text.wrap_style == WrapStyle::Auto);
    let mut top = last_true(lo, hi, possible);
    loop {
        let (ends, fits) = look(top);
        if fits {
            return Some(top);
        }
        if steady {
            // The smallest size with these line breaks: twice as far down each time, then between.
            let same = |t: u32| look(t).0 == ends;
            let (mut low, mut step) = (top, 1);
            while low > lo {
                let next = low.saturating_sub(step).max(lo);
                if !same(next) {
                    let up = last_true(0, low - next, |d| same(low - d));
                    low -= up;
                    break;
                }
                (low, step) = (next, step * 2);
            }
            if low < top && look(low).1 {
                return Some(last_true(low, top, |t| look(t).1));
            }
            top = low;
        }
        if top <= lo {
            return None;
        }
        top -= 1;
    }
}

/// The height of the lowest line any style of `t` makes, before it rounds to whole pixels, as a share
/// of the text's own size, less a little for sizes that round.
fn thinnest_line(t: &TextData) -> f64 {
    let line = |style: &TextStyle| {
        // So large that rounding hardly counts.
        const LARGE: f64 = 1000.0;
        let one = resized(&TextData { characters: "x".into(), style: style.clone(), ..Default::default() }, LARGE);
        figcraft_text::layout(&one, None, None).lines.first().map_or(0.0, |l| l.height) * style.font_size.max(1.0) / LARGE
    };
    let least = t.runs.iter().map(|r| line(&r.style)).fold(line(&t.style), f64::min);
    0.9 * least / t.style.font_size.max(1.0)
}

/// Up to 8% smaller than `size` (not below the floor) may pull a word down to an orphaned last
/// line. Only sizes that fit count: with lines of different heights a smaller one may not. The size,
/// and whether an orphan is left (to be kept together with a no-break space).
fn avoid_orphan(job: &Job, size: f64) -> (f64, bool) {
    let orphan = |size: f64| measure(&resized(&job.text, size), job.limits.width).orphan;
    let (mut at, mut left) = (size, orphan(size));
    for step in 1..=8 {
        let smaller = (size * 0.99_f64.powi(step) * 10.0).floor() / 10.0;
        if !left || smaller < job.min {
            break;
        }
        if job.limits.fits(&resized(&job.text, smaller)) {
            (at, left) = (smaller, orphan(smaller));
        }
    }
    (at, left)
}

/// Keep the last two words together with a no-break space, unless that breaks the limits (an
/// orphan is better). Same character count, so style runs keep their ranges.
fn keep_together(t: &mut TextData, limits: &Limits) {
    // Only inside the last paragraph: a space before a hard break joins nothing on the last line.
    let para = t.characters.rfind('\n').map_or(0, |i| i + 1);
    let Some(i) = t.characters.trim_end().get(para..).and_then(|p| p.rfind(' ')).map(|i| para + i) else { return };
    t.characters.replace_range(i..i + 1, "\u{a0}");
    if !limits.fits(t) {
        t.characters.replace_range(i..i + '\u{a0}'.len_utf8(), " ");
    }
}

/// Size `jobs` together (they all get one size). For each, the entry reported and a warning when it
/// doesn't fit.
fn fit_together(cmd: &str, doc: &mut Document, jobs: Vec<Job>, orphans: bool) -> Result<Vec<(Value, Option<String>)>> {
    let mut size = largest(cmd, &jobs)?;
    let mut orphaned = orphans;
    if orphans && let [job] = &jobs[..] {
        (size, orphaned) = avoid_orphan(job, size);
    }
    let mut out = Vec::with_capacity(jobs.len());
    for job in jobs {
        let blank = job.blank();
        let Job { id, text, limits, under, .. } = job;
        let mut t = resized(&text, size);
        if orphaned && measure(&t, limits.width).orphan {
            keep_together(&mut t, &limits);
        }
        // Reported from the final text (rounded sizes, the no-break space), which callers rely on.
        let m = measure(&t, limits.width);
        let why = limits.exceeded(&m).filter(|_| !blank);
        // What shows of it: a line limit or a truncating box may cut text that doesn't fit.
        let drawn = figcraft_text::layout(&t, Some(limits.width), limits.height.is_finite().then_some(limits.height));
        let n = doc.get_mut(id)?;
        let warning = match (&why, under.filter(|_| !blank)) {
            (None, None) => None,
            (Some(why), None) => Some(format!("text \"{}\" ({id}) does not fit at {} px, the smallest size allowed: {why}", n.name.trim(), px(size))),
            (why, Some(min)) => Some(format!(
                "text \"{}\" ({id}) is {} px, smaller than `minSize` ({min}){}; pass `width`, `height` or `maxSize` to let it grow",
                n.name.trim(),
                px(size),
                why.as_ref().map_or(String::new(), |why| format!(", and does not fit: {why}")),
            )),
        };
        out.push((
            json!({"id": id.0, "fontSize": px(t.style.font_size), "lines": m.lines, "width": hundredth(drawn.drawn_width()), "height": hundredth(drawn.height), "fits": why.is_none(), "orphan": orphans && m.orphan}),
            warning,
        ));
        n.kind = NodeKind::Text(t.into());
    }
    Ok(out)
}

/// What a command starts from, to see what the layout makes of its edits before it ends.
struct Start {
    doc: Document,
    bound: Vec<std::sync::Arc<Node>>,
}

impl Start {
    /// Give the texts of `jobs` that fill their parent's height the box they have once `doc`, edited
    /// since, is laid out.
    fn settle_boxes(&self, doc: &Document, jobs: &mut [Job]) {
        let mut laid_out = doc.clone();
        crate::cmd::styles::detach_edited(&mut laid_out, &self.bound);
        crate::normalize(&mut laid_out, &self.doc);
        for job in jobs.iter_mut().filter(|j| j.fills) {
            if let Some(n) = laid_out.node(job.id) {
                (job.limits.width, job.limits.height) = committed_box(&laid_out, n);
            }
        }
    }

    /// Hold `jobs`, which share a size, to the largest at which each fits the box the layout leaves
    /// it: a text that fills its parent has less room the larger its siblings get.
    fn settle_shared(&self, cmd: &str, doc: &Document, jobs: &mut [Job]) -> Result<()> {
        // At most what suits them with all the height there is.
        for job in jobs.iter_mut().filter(|j| j.fills) {
            job.limits.height = f64::INFINITY;
        }
        let most = largest(cmd, jobs)?;
        let (min, _) = shared_range(jobs);
        let mut fits = |size: f64| -> Result<bool> {
            let mut sized = doc.clone();
            for job in jobs.iter() {
                sized.get_mut(job.id)?.kind = NodeKind::Text(resized(&job.text, size).into());
            }
            self.settle_boxes(&sized, jobs);
            Ok(jobs.iter().all(|j| j.blank() || j.limits.fits(&resized(&j.text, size))))
        };
        // In tenths, as in `largest`.
        let (mut lo, mut hi) = ((min * 10.0).floor() as u32, (most * 10.0).ceil() as u32);
        let mut size = most;
        if !fits(most)? {
            size = min;
            if fits(min)? {
                while hi - lo > 1 {
                    let mid = lo.midpoint(hi);
                    if fits((f64::from(mid) / 10.0).max(min))? { lo = mid } else { hi = mid }
                }
                size = (f64::from(lo) / 10.0).max(min);
            }
            fits(size)?;
        }
        for job in jobs {
            job.max = size;
            job.min = job.min.min(size);
        }
        Ok(())
    }
}

/// Give text `id` a box `width` wide and, when given, `height` tall (else as tall as its lines).
fn set_box(cmd: &str, doc: &mut Document, id: NodeId, width: Option<f64>, height: Option<f64>) -> Result<()> {
    let n = doc.node(id).ok_or_else(|| bad(cmd, format!("no layer {id}")))?;
    let NodeKind::Text(t) = &n.kind else { return Err(bad(cmd, format!("{id} is not text"))) };
    if t.path.is_some() {
        return Err(bad(cmd, format!("{id} is text on a path, which has no box to fit")));
    }
    if width.is_none() && t.auto_resize == TextAutoResize::WidthAndHeight {
        return Err(bad(cmd, format!("{id} grows to its text: pass `width` too")));
    }
    let mode = match (height, t.auto_resize) {
        (None, _) => "height",
        // Its line limit still counts once the box is fixed ([`TextData::fix_size`]).
        (Some(_), _) if t.truncates() => "truncate",
        (Some(_), _) => "none",
    };
    // The width it has, when only the height changes: with locked proportions a lone height would
    // scale the width along.
    let sizing = n.child_layout.sizing_h;
    let mut props = Map::new();
    props.insert("textAutoResize".into(), json!(mode));
    props.insert("width".into(), json!(width.unwrap_or(n.width)));
    if let Some(h) = height {
        props.insert("height".into(), json!(h));
    }
    crate::cmd::props::apply(cmd, doc, id, &props)?;
    if width.is_none() {
        doc.get_mut(id)?.child_layout.sizing_h = sizing;
    }
    Ok(())
}

/// A box side from params: a positive number.
fn side(p: &Value, key: &str) -> Result<Option<f64>> {
    if get(p, key).is_none() {
        return Ok(None);
    }
    match req_num(CMD, p, key)? {
        v if v > 0.0 => Ok(Some(v)),
        _ => Err(bad(CMD, format!("`{key}` must be more than 0"))),
    }
}

fn fit(s: &mut Session, p: &Value) -> Result<Value> {
    let mut ids = req_targets(CMD, s, p)?;
    let mut seen = std::collections::HashSet::new();
    ids.retain(|id| seen.insert(*id));
    let (width, height) = (side(p, "width")?, side(p, "height")?);
    let boxed = width.is_some() || height.is_some();
    let options = Options::read(CMD, p, boxed)?;
    let doc = s.doc_mut()?;
    let start = Start { doc: doc.clone(), bound: crate::cmd::styles::bound_before(doc, &ids) };
    if boxed {
        for id in &ids {
            set_box(CMD, doc, *id, width, height)?;
        }
    }
    let jobs = ids.iter().map(|id| Job::new(CMD, doc, *id, &options)).collect::<Result<Vec<_>>>()?;
    let results = if jobs.len() > 1 && boolean(p, "same") == Some(true) {
        let mut jobs = jobs;
        if jobs.iter().any(|j| j.fills) {
            start.settle_shared(CMD, doc, &mut jobs)?;
        }
        fit_together(CMD, doc, jobs, options.orphans)?
    } else {
        // Texts that fill what the others leave come last, in the box they then have.
        let (last, first): (Vec<_>, Vec<_>) = jobs.into_iter().partition(|j| j.fills);
        let mut results = std::collections::HashMap::new();
        let mut fit_each = |doc: &mut Document, jobs: Vec<Job>| -> Result<()> {
            for job in jobs {
                let id = job.id;
                results.extend(fit_together(CMD, doc, vec![job], options.orphans)?.into_iter().map(|r| (id, r)));
            }
            Ok(())
        };
        let mut last = last;
        let changed = !first.is_empty();
        fit_each(doc, first)?;
        if changed && !last.is_empty() {
            start.settle_boxes(doc, &mut last);
        }
        fit_each(doc, last)?;
        ids.iter().filter_map(|id| results.remove(id)).collect()
    };
    let (mut fitted, mut warnings) = (Vec::new(), Vec::new());
    for (entry, warning) in results {
        fitted.push(entry);
        warnings.extend(warning);
    }
    // A size bound to a variable would take the variable's value back.
    crate::cmd::styles::detach_edited(doc, &start.bound);
    let mut out = json!({"fitted": fitted});
    if !warnings.is_empty() {
        out["warnings"] = json!(warnings);
    }
    Ok(out)
}

/// `fit` on a text layer `cmd` is making: `true` or `text.fit`'s options, in the box the layer was
/// given (`height` when the call named one). What `text.fit` reports for it, without the id, and
/// its warning.
pub(crate) fn fit_new(cmd: &str, doc: &mut Document, id: NodeId, options: &Value, height: Option<f64>) -> Result<(Value, Option<String>)> {
    if doc.get(id)?.kind.text().is_none() {
        return Err(bad(cmd, "`fit` is for text"));
    }
    match options {
        Value::Bool(true) => {}
        Value::Object(o) => {
            const TAKES: [&str; 4] = ["minSize", "maxSize", "maxLines", "orphans"];
            if let Some(k) = o.keys().find(|k| !TAKES.contains(&k.as_str())) {
                return Err(bad(
                    cmd,
                    format!("unknown key `{k}` in `fit` (it takes {}; the layer's `width` and `height` are the box)", TAKES.join(", ")),
                ));
            }
        }
        _ => return Err(bad(cmd, format!("`fit` is true or {{minSize?, maxSize?, maxLines?, orphans?}} (got {})", crate::params::shown(options)))),
    }
    // An explicit height is the box, though it be all the room the parent has so far: filling it
    // would shrink the text's box as more layers follow.
    let height = height.filter(|h| *h > 0.0);
    if height.is_some() {
        doc.get_mut(id)?.child_layout.sizing_v = Sizing::Fixed;
    }
    if fills_its_parent(doc, doc.get(id)?) {
        return Err(bad(cmd, "`fit` needs a box, and this text fills its parent, which sizes it later: run text.fit on it in a later step"));
    }
    if let NodeKind::Text(t) = &doc.get(id)?.kind
        && t.auto_resize == TextAutoResize::WidthAndHeight
    {
        return Err(bad(cmd, "`fit` needs a `width`: without one the text's box grows with it"));
    }
    if let Some(h) = height
        && doc.get(id)?.kind.text().is_some_and(|t| t.auto_resize == TextAutoResize::Height)
    {
        set_box(cmd, doc, id, None, Some(h))?;
        doc.get_mut(id)?.child_layout.sizing_v = Sizing::Fixed;
    }
    let options = Options::read(cmd, options, true)?;
    resolve_variables(doc, id);
    let bound = crate::cmd::styles::bound_before(doc, &[id]);
    let job = Job::new(cmd, doc, id, &options)?;
    let (mut entry, warning) = fit_together(cmd, doc, vec![job], options.orphans)?.pop().unwrap_or_default();
    crate::cmd::styles::detach_edited(doc, &bound);
    if let Some(o) = entry.as_object_mut() {
        o.remove("id");
    }
    Ok((entry, warning))
}

/// Give new layer `id` the values of the variables its properties and styles are bound to, as the
/// end of a command does.
fn resolve_variables(doc: &mut Document, id: NodeId) {
    let only = std::collections::BTreeSet::from([id]);
    crate::cmd::styles::apply_bindings_to(doc, Some(&only));
    crate::style_vars::refresh(doc, None, Some(&only));
}

/// Whether an auto layout parent places `n`, and so holds it to its min and max sizes.
fn placed_by_parent(doc: &Document, n: &Node) -> bool {
    n.visible && !n.child_layout.absolute && n.parent.and_then(|p| doc.node(p)).is_some_and(|p| p.layout.is_some())
}

/// The box `n` has once its auto layout parent has held it to its min and max sizes, which happens
/// after the command.
fn committed_box(doc: &Document, n: &Node) -> (f64, f64) {
    if !placed_by_parent(doc, n) {
        return (n.width, n.height);
    }
    let c = &n.child_layout;
    (figcraft_layout::clamp_size(n.width, c.min_w, c.max_w), figcraft_layout::clamp_size(n.height, c.min_h, c.max_h))
}

/// The most height auto layout leaves an auto-height text: its max height, else no limit.
fn most_height(doc: &Document, n: &Node) -> f64 {
    let c = &n.child_layout;
    let most = c.max_h.filter(|h| h.is_finite() && placed_by_parent(doc, n));
    most.map_or(f64::INFINITY, |h| h.max(c.min_h.unwrap_or(0.0)))
}

/// Whether an auto layout parent sets the width or height of `n`.
fn fills_its_parent(doc: &Document, n: &Node) -> bool {
    let fill = n.child_layout.sizing_h == Sizing::Fill || n.child_layout.sizing_v == Sizing::Fill;
    fill && !n.child_layout.absolute && n.parent.and_then(|p| doc.node(p)).is_some_and(|p| p.layout.is_some())
}

fn measure_text(s: &mut Session, p: &Value) -> Result<Value> {
    let text = string(p, "text").ok_or_else(|| bad(MEASURE, "`text` is required"))?;
    let width = side(p, "width")?;
    let page = s.page()?;
    // On a copy of the document (which shares its layers), so props read its variables and styles.
    let mut doc = s.doc()?.clone();
    let id = doc.alloc_id();
    let t = TextData { characters: crate::cmd::props::normalize_line_endings(&text), ..Default::default() };
    doc.insert(Node::new(id, NodeKind::Text(t.into()), "Text", 0.0, 0.0), page, None)?;
    let mut warnings = Vec::new();
    match get(p, "props") {
        None => {}
        Some(Value::Object(props)) => {
            crate::cmd::props::apply(MEASURE, &mut doc, id, props)?;
            warnings = crate::cmd::edit::font_warnings(&doc, &[id], props);
        }
        Some(_) => return Err(bad(MEASURE, "`props` must be an object")),
    }
    resolve_variables(&mut doc, id);
    let Some(t) = doc.get(id)?.kind.text() else { return Err(bad(MEASURE, "not text")) };
    let mut t = t.clone();
    t.path = None;
    t.auto_resize = if width.is_some() { TextAutoResize::Height } else { TextAutoResize::WidthAndHeight };
    let l = figcraft_text::layout(&t, width, None);
    if let (Some(w), Some(word)) = (width, broken_word(&t, &l)) {
        warnings.push(format!("\"{word}\" is wider than {} px, so it breaks in the middle", px(w)));
    }
    let mut out = json!({"width": hundredth(l.drawn_width()), "height": hundredth(l.height), "lines": l.lines.len()});
    if !warnings.is_empty() {
        out["warnings"] = json!(warnings);
    }
    Ok(out)
}
