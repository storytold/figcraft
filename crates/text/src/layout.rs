//! Text layout: shaping styled spans, fallback fonts, bidirectional text, line breaking,
//! alignment and decorations.

use std::collections::HashMap;
use std::sync::Arc;

use figcraft_doc::{
    DecorationLength, DecorationStyle, LeadingTrim, LetterSpacing, LineHeight, ListStyle, ParaList, TextAlignH, TextAutoResize, TextCase, TextData,
    TextDecoration, TextDirection, TextPosition, TextStyle, WordBreak, WrapStyle, color::PaintKind, valid_feature_tag,
};
use figcraft_geom::{Affine, BezPath, Rect};
use harfrust::{Direction, Feature, ShapeOptions, ShaperInstance, Tag, UnicodeBuffer, Variation};

use crate::breaks::SOFT_HYPHEN;
use crate::color::{ColorInk, MAX_PX_PER_EM};
use crate::fontdb::{Coords, Face, db, no_coords};

/// A positioned glyph (pen position on the baseline, layout coordinates, y down).
#[derive(Clone, Debug)]
pub struct Glyph {
    pub face: Arc<Face>,
    /// Variable font coordinates (empty = the face's default instance).
    pub coords: Coords,
    pub gid: u32,
    pub x: f64,
    pub y: f64,
    pub size: f64,
    pub advance: f64,
    /// Source char range of the glyph's cluster.
    pub char_start: usize,
    pub char_end: usize,
    /// Index into [`TextLayout::styles`].
    pub style: usize,
    /// Part of a right-to-left run: its first char sits at the glyph's right edge.
    pub rtl: bool,
    /// Moves the placed glyph onto the text's path (identity without one).
    pub warp: Affine,
}

impl Glyph {
    /// The glyph outline placed in layout coordinates.
    pub fn path(&self) -> BezPath {
        self.layer_path(self.gid)
    }

    /// The outline of one of the face's glyphs (a COLR layer), placed like this glyph.
    pub fn layer_path(&self, gid: u32) -> BezPath {
        let s = self.size / self.face.upem;
        let mut p = (*self.face.outline_at(gid, &self.coords)).clone();
        p.apply_affine(self.warp * Affine::new([s, 0.0, 0.0, s, self.x, self.y]));
        p
    }

    /// The glyph's colour ink at `scale` device pixels per layout unit, placed in layout
    /// coordinates (a bitmap's pixels map through the affine; COLR layers are drawn like the
    /// outline). `None` — the usual case — means the outline is what draws.
    pub fn color(&self, scale: f64) -> Option<ColorInk> {
        if !scale.is_finite() || scale <= 0.0 {
            return None;
        }
        if let Some(layers) = self.face.color_layers(self.gid) {
            return Some(ColorInk::Layers(layers));
        }
        // Whole device pixels per em: rasters stay on the pixel grid and the cache stays small.
        let px = (self.size * scale).round().clamp(1.0, MAX_PX_PER_EM);
        let bitmap = self.face.color_bitmap(self.gid, &self.coords, px)?;
        let s = px / self.size;
        let place = self.warp * Affine::translate((self.x + bitmap.left / s, self.y + bitmap.top / s)) * Affine::scale(1.0 / s);
        Some(ColorInk::Bitmap(bitmap, place))
    }
}

#[derive(Clone, Debug)]
pub struct Line {
    /// Glyph index range.
    pub glyph_start: usize,
    pub glyph_end: usize,
    pub char_start: usize,
    pub char_end: usize,
    pub top: f64,
    pub height: f64,
    pub baseline: f64,
    pub width: f64,
    pub x: f64,
    /// The line ends a paragraph (hard break or end of text).
    pub para_end: bool,
    /// The line ends with a line break char: a newline, or a line separator (U+2028) that breaks
    /// the line inside its paragraph.
    pub break_after: bool,
    /// The paragraph runs right to left (its first strong character is right-to-left).
    pub rtl: bool,
    /// The line ends in the middle of a word, where neither a space nor a hyphen (nor the word
    /// boundaries of text written without spaces) lets a line break: the word is wider than its box.
    pub splits_word: bool,
}

/// A decoration line (underline/strikethrough) to paint with the style's fills.
#[derive(Clone, Debug)]
pub struct Decoration {
    /// Everything the line paints (a wavy line's band includes its swing).
    pub rect: Rect,
    pub style: usize,
    pub kind: DecorationStyle,
    pub thickness: f64,
}

/// Most dots or wave samples drawn for one decoration.
const MAX_DECO_STEPS: usize = 2_500;

/// Most dots and wave samples all the decorations of one layout may draw together; a decoration
/// past it is drawn as a solid line, so many long dotted or wavy lines can't add up to unbounded
/// geometry (a page of ordinary dotted underlines stays far below it).
const MAX_LAYOUT_DECO_STEPS: usize = 400_000;

impl Decoration {
    /// This decoration, drawn solid when it would take the layout past [`MAX_LAYOUT_DECO_STEPS`];
    /// `used` is what the layout's earlier ones took.
    pub(crate) fn within_budget(mut self, used: &mut usize) -> Decoration {
        *used = used.saturating_add(self.steps());
        if *used > MAX_LAYOUT_DECO_STEPS {
            if self.kind == DecorationStyle::Wavy {
                let cy = self.rect.center().y;
                self.rect.y0 = cy - self.thickness / 2.0;
                self.rect.y1 = cy + self.thickness / 2.0;
            }
            self.kind = DecorationStyle::Solid;
        }
        self
    }

    /// About how many dots or wave samples [`path`](Self::path) makes (none for a solid line).
    fn steps(&self) -> usize {
        let th = self.thickness.max(1e-5);
        match self.kind {
            DecorationStyle::Solid => 0,
            DecorationStyle::Dotted => (((self.rect.width() - th) / (th * 2.0)).max(0.0).ceil() as usize).saturating_add(1).min(MAX_DECO_STEPS),
            // Both edges include their first and last sample.
            DecorationStyle::Wavy => 2 * (self.wave_geometry().2 + 1),
        }
    }

    fn wave_geometry(&self) -> (f64, f64, usize) {
        let amp = ((self.rect.height() - self.thickness.max(1e-5)) / 2.0).max(1e-5);
        let period = amp * 6.0;
        let segments = (((self.rect.width() / period) * 8.0).ceil() as usize).clamp(2, MAX_DECO_STEPS);
        (amp, period, segments)
    }

    /// The line's outline: a bar, a row of dots or a wave, `thickness` thick.
    pub fn path(&self) -> BezPath {
        use figcraft_geom::kurbo::Shape;
        let (r, th) = (self.rect, self.thickness.max(1e-5));
        let cy = r.center().y;
        match self.kind {
            DecorationStyle::Solid => r.to_path(0.1),
            DecorationStyle::Dotted => {
                let mut p = BezPath::new();
                let mut x = r.x0 + th / 2.0;
                for _ in 0..self.steps() {
                    if x > r.x1 - th / 2.0 + 1e-9 && !p.elements().is_empty() {
                        break;
                    }
                    p.extend(figcraft_geom::kurbo::Circle::new((x, cy), th / 2.0).to_path((th / 10.0).min(0.05)));
                    x += th * 2.0;
                }
                p
            }
            DecorationStyle::Wavy => {
                let (amp, period, n) = self.wave_geometry();
                let at = |i: usize, side: f64| {
                    let x = r.x0 + r.width() * i as f64 / n as f64;
                    figcraft_geom::Point::new(x, cy + amp * (std::f64::consts::TAU * (x - r.x0) / period).sin() + side * th / 2.0)
                };
                let mut p = BezPath::new();
                p.move_to(at(0, -1.0));
                for i in 1..=n {
                    p.line_to(at(i, -1.0));
                }
                for i in (0..=n).rev() {
                    p.line_to(at(i, 1.0));
                }
                p.close_path();
                p
            }
        }
    }
}

/// A decoration length in px (`auto`: what the font says).
fn deco_len(m: DecorationLength, size: f64, auto: f64) -> f64 {
    let v = match m {
        DecorationLength::Auto => auto,
        DecorationLength::Pixels(v) => v,
        DecorationLength::Percent(p) => size * p / 100.0,
    };
    if v.is_finite() { v } else { auto }
}

/// The line separator (U+2028): a line break inside a paragraph, as `.fig` files store a soft
/// break (imported text keeps it; typed text has newlines only).
const LINE_SEPARATOR: char = '\u{2028}';

/// A char that ends its line: a newline (which also ends the paragraph) or a line separator.
fn is_line_break(c: char) -> bool {
    c == '\n' || c == LINE_SEPARATOR
}

/// Opening punctuation, which hangs outside a line's start.
fn opens(c: char) -> bool {
    matches!(c, '"' | '\'' | '\u{201C}' | '\u{2018}' | '\u{201E}' | '\u{201A}' | '\u{00AB}' | '\u{2039}' | '(' | '[' | '{' | '\u{00BF}' | '\u{00A1}')
}

/// Closing punctuation and stops, which hang outside a line's end.
fn closes(c: char) -> bool {
    matches!(
        c,
        '.' | ','
            | ':'
            | ';'
            | '!'
            | '?'
            | '"'
            | '\''
            | '\u{201D}'
            | '\u{2019}'
            | '\u{00BB}'
            | '\u{203A}'
            | ')'
            | ']'
            | '}'
            | '-'
            | '\u{2013}'
            | '\u{2014}'
            | '\u{2026}'
    )
}

#[derive(Clone, Debug, Default)]
pub struct TextLayout {
    pub glyphs: Vec<Glyph>,
    pub lines: Vec<Line>,
    pub decorations: Vec<Decoration>,
    /// The distinct styles the glyphs refer to.
    pub styles: Vec<TextStyle>,
    /// Size of the laid-out content.
    pub width: f64,
    pub height: f64,
    /// Whether text was cut off (truncation).
    pub truncated: bool,
    /// Where the text sits on its path (text on a path).
    pub on_path: Option<crate::onpath::OnPath>,
}

/// Ratio of the "Auto" line height to the font size (font ascent+descent+gap, per face).
fn natural_ratio(face: &Face) -> f64 {
    ((face.ascent + face.descent + face.line_gap.max(0.0)) / face.upem).max(0.5)
}

/// A line's ascent, descent, height and cap height, the largest of the styles on the line (or of
/// the style at the break, for an empty line), and the line height in pixels every one of them
/// sets, when they all set the same one (none when any is Auto, a percentage or another height).
fn line_metrics(
    items: &[Item],
    s: usize,
    e: usize,
    metrics: &dyn Fn(usize) -> [f64; 4],
    fixed_px: &dyn Fn(usize) -> Option<f64>,
) -> ([f64; 4], Option<f64>) {
    let mut m = [0.0_f64; 4];
    let mut seen = usize::MAX;
    let (mut shared, mut mixed) = (None, false);
    for st in items.get(s..e).unwrap_or(&[]).iter().map(|it| it.style) {
        if st != seen {
            seen = st;
            for (a, b) in m.iter_mut().zip(metrics(st)) {
                *a = a.max(b);
            }
            match (fixed_px(st), shared) {
                (Some(h), None) => shared = Some(h),
                (Some(h), Some(p)) if h == p => {}
                _ => mixed = true,
            }
        }
    }
    if seen == usize::MAX {
        let st = items.get(s.saturating_sub(1)).map_or(0, |it| it.style);
        return (metrics(st), fixed_px(st));
    }
    (m, shared.filter(|_| !mixed))
}

/// A line's height: one given in pixels as it is (22.5 px lines stay 22.5 apart, as the reference
/// tool lays them out), one worked out from the font (Auto or a percentage) in whole pixels, halves
/// rounding up. Heights under a pixel stay as they are, so tiny text keeps its lines apart.
fn line_px(line_height: LineHeight, size: f64, natural: f64) -> f64 {
    let h = line_height.resolve(size, natural);
    if matches!(line_height, LineHeight::Pixels(_)) || h < 1.0 { h } else { (h + 0.5).floor() }
}

/// A text box's height: the lines' height rounded up to a whole pixel (lines a fraction of a pixel
/// tall add up to that), as the reference tool sizes it. Under a pixel it stays as it is.
fn box_px(h: f64) -> f64 {
    if h >= 1.0 { (h - 1e-6).ceil() } else { h }
}

/// Advances sit on a grid of this many steps per em, then scale with the font size.
const ADVANCE_GRID: f64 = 1024.0;

/// `units` (font units) on the advance grid, in ems.
fn on_grid(units: f64, upem: f64) -> f64 {
    (units * ADVANCE_GRID / upem).round() / ADVANCE_GRID
}

struct Item {
    face: Arc<Face>,
    coords: Coords,
    /// Glyph scale relative to the style's size (synthesised small caps).
    scale: f64,
    gid: u32,
    adv: f64,
    /// The letter spacing included in `adv` (none after a line's last visible glyph).
    spacing: f64,
    dx: f64,
    dy: f64,
    char_start: usize,
    char_end: usize,
    style: usize,
    ch: char,
    /// Bidi embedding level (odd = right to left).
    level: u8,
    /// A soft hyphen a line may end at: the glyph and advance of the hyphen it then shows.
    hyphen: Option<(u32, f64)>,
}

impl Item {
    /// A soft hyphen that draws nothing (one no line ends at).
    fn is_hidden(&self) -> bool {
        self.ch == SOFT_HYPHEN && self.gid == 0
    }
    /// Its advance as the last item of a line that breaks after it: a soft hyphen shows its hyphen.
    fn end_adv(&self) -> f64 {
        self.hyphen.map_or(self.adv, |(_, adv)| adv)
    }
    fn is_space(&self) -> bool {
        crate::breaks::is_space(self.ch)
    }
    /// A space justified text widens: not U+200B, which only marks where a line may break (between
    /// the words of Thai, Lao, Khmer or Burmese text, written without spaces).
    fn stretches(&self) -> bool {
        self.is_space() && self.ch != '\u{200B}'
    }
}

/// Bidi embedding levels per char, and whether each char's paragraph runs right to left;
/// `rtl_para` has one more entry, for the position after the last char (an empty last paragraph).
pub(crate) struct Bidi {
    pub(crate) levels: Vec<u8>,
    pub(crate) rtl_para: Vec<bool>,
}

impl Bidi {
    /// None when the text has nothing right to left and no paragraph forces its direction (the
    /// common case costs one scan). `forced`, by paragraph: `Some(true)` runs right to left and
    /// `Some(false)` left to right whatever the letters, `None` goes by the first letter with a
    /// direction (Text ▸ Text direction, #1830).
    pub(crate) fn of(text: &str, forced: &[Option<bool>]) -> Option<Bidi> {
        if forced.iter().all(Option::is_none) && !text.chars().any(is_rtl_char) {
            return None;
        }
        let n = text.chars().count();
        let (mut levels, mut rtl_para) = (Vec::with_capacity(n), Vec::with_capacity(n));
        // Paragraph by paragraph (the algorithm starts over at each one), so each can be given its
        // base level.
        for (p, para) in text.split_inclusive('\n').enumerate() {
            let base = forced.get(p).copied().flatten().map(|rtl| if rtl { unicode_bidi::Level::rtl() } else { unicode_bidi::Level::ltr() });
            let info = unicode_bidi::BidiInfo::new(para, base);
            let mut paras = info.paragraphs.iter().peekable();
            for (b, _) in para.char_indices() {
                while paras.peek().is_some_and(|q| q.range.end <= b) {
                    paras.next();
                }
                levels.push(info.levels.get(b).map(|l| l.number()).unwrap_or(0));
                rtl_para.push(paras.peek().is_some_and(|q| q.level.is_rtl()));
            }
        }
        // The position after the last char: in the last paragraph, or in the empty one after a
        // final newline (its forced direction, else left to right), so an empty last line knows
        // its direction too.
        let after = if text.is_empty() || text.ends_with('\n') {
            forced.get(text.matches('\n').count()).copied().flatten().unwrap_or(false)
        } else {
            rtl_para.last().copied().unwrap_or(false)
        };
        rtl_para.push(after);
        Some(Bidi { levels, rtl_para })
    }
}

/// Characters of right-to-left scripts and the explicit right-to-left marks.
pub(crate) fn is_rtl_char(c: char) -> bool {
    matches!(c as u32, 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF | 0x10800..=0x10FFF | 0x1E800..=0x1EFFF | 0x200F | 0x202B | 0x202E | 0x2067)
}

/// Which visual positions of a line's items (in `visual_order(levels)`) a justify gap follows. The
/// gap after logical item k (`after[k]`) is reordered like a glyph of no width at the lower of its
/// two neighbours' levels, as rule N1 resolves a space between them: between logically neighbouring
/// glyphs it opens where they are, and where runs meet it opens beside the run it belongs to, so a
/// gap beside a Hebrew word in Chinese text opens beside the word, not inside it, and so does one
/// beside a Chinese word within that Hebrew. From item `trailing` on (a line's trailing spaces) a
/// gap opens after the item itself.
fn visual_gaps(levels: &[u8], after: &[bool], trailing: usize) -> Vec<bool> {
    let gap_after = |k: usize| after.get(k).copied().unwrap_or(false);
    let level = |k: usize| levels.get(k).copied().unwrap_or(0);
    // Items at the even indices, the gap after item k at 2k + 1 (a gap's level never exceeds its
    // neighbours', so every run reversed starts and ends on an item and the two keep alternating).
    let mut both = Vec::with_capacity(after.len() * 2);
    for k in 0..after.len() {
        if k > 0 {
            both.push(level(k).min(level(k - 1)));
        }
        both.push(level(k));
    }
    let order = visual_order(&both);
    (0..after.len())
        .map(|i| {
            let k = order.get(2 * i).copied().unwrap_or(0) / 2;
            if k >= trailing {
                return gap_after(k);
            }
            order.get(2 * i + 1).is_some_and(|&g| g % 2 == 1 && g / 2 < trailing && gap_after(g / 2))
        })
        .collect()
}

/// Visual order of a line's items from their levels (rule L2: from the highest level down to the
/// lowest odd one, reverse every run at that level or above).
pub(crate) fn visual_order(levels: &[u8]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..levels.len()).collect();
    let Some(lowest_odd) = levels.iter().copied().filter(|l| l % 2 == 1).min() else { return order };
    let highest = levels.iter().copied().max().unwrap_or(0);
    let level = |order: &[usize], i: usize| order.get(i).and_then(|k| levels.get(*k)).copied().unwrap_or(0);
    for lvl in (lowest_odd..=highest).rev() {
        let mut i = 0;
        while i < order.len() {
            if level(&order, i) < lvl {
                i += 1;
                continue;
            }
            let start = i;
            while i < order.len() && level(&order, i) >= lvl {
                i += 1;
            }
            if let Some(run) = order.get_mut(start..i) {
                run.reverse();
            }
        }
    }
    order
}

struct ShapedText {
    chars: Vec<char>,
    styles: Vec<TextStyle>,
    faces: Vec<Option<Arc<Face>>>,
    fallbacks: Vec<Arc<Face>>,
    items: Vec<Item>,
    bidi: Option<Bidi>,
    /// For each char, whether it starts a grapheme cluster.
    cluster_start: Vec<bool>,
    /// For each char, whether a Thai, Lao, Khmer or Burmese word starts there (empty without them).
    word_breaks: Vec<bool>,
    /// Whether a style's own family isn't installed and a stand-in draws it.
    stand_in: bool,
}

/// Zero-sized; only its address is used: a per-process seed for style fingerprints, so
/// document-supplied names can't precompute hash collisions (ASLR varies it across runs).
struct FingerprintSeed;
static FINGERPRINT_SEED: FingerprintSeed = FingerprintSeed;

/// `x`'s bits, with −0.0 folded onto 0.0 so the fingerprint merges what `PartialEq` does
/// (`-0.0 == 0.0` is true, their bits differ).
fn float_key(x: f64) -> u64 {
    if x == 0.0 { 0 } else { x.to_bits() }
}

/// The FNV-1a 64-bit offset basis and prime (Fowler–Noll–Vo), a published pair that spreads
/// short inputs evenly with one multiply and one xor per byte. Any well-mixed pair would do;
/// these are the standard ones, so the arithmetic is recognisable.
const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0100_0000_01b3;

/// Mix `w` into the FNV-1a state `h`.
fn mix(h: u64, w: u64) -> u64 {
    (h ^ w).wrapping_mul(FNV_PRIME)
}

/// Base for the "some other paint kind" tags below: the values mean nothing, they only differ.
const PAINT_KIND_TAG: u64 = 0x5157_0000;

/// A cheap fingerprint of the fields that usually tell two styles apart. Only the equality run
/// after it decides matches, so this may skip any field: skipping one just sends two different
/// styles to the same bucket. Keep the cheap discriminators here so the common distinct styles
/// land in different buckets — and when `TextStyle` grows a usually-discriminating field, mix
/// it in too.
fn style_fingerprint(s: &TextStyle, seed: u64) -> u64 {
    let mut h = seed ^ FNV_OFFSET_BASIS;
    // A separator between the two names, so ("ab", "c") and ("a", "bc") differ; any byte a
    // family or style name cannot contain would do.
    const SEPARATOR: u64 = 0xff;
    for b in s.font_family.bytes() {
        h = mix(h, b as u64);
    }
    h = mix(h, SEPARATOR);
    for b in s.font_style.bytes() {
        h = mix(h, b as u64);
    }
    h = mix(h, SEPARATOR);
    h = mix(h, float_key(s.font_size));
    // The enum variants below key their payload's number into disjoint ranges (Auto 0, odd,
    // even) so one variant's payload never reads as another's.
    h = mix(
        h,
        match &s.line_height {
            LineHeight::Auto => 0,
            LineHeight::Pixels(px) => float_key(*px).wrapping_mul(2).wrapping_add(1),
            LineHeight::Percent(p) => float_key(*p).wrapping_mul(2).wrapping_add(2),
        },
    );
    h = mix(
        h,
        match &s.letter_spacing {
            LetterSpacing::Pixels(px) => float_key(*px).wrapping_mul(2).wrapping_add(1),
            LetterSpacing::Percent(p) => float_key(*p).wrapping_mul(2).wrapping_add(2),
        },
    );
    h = mix(h, s.case as u64);
    h = mix(h, s.decoration as u64);
    h = mix(h, s.fills.as_ref().map_or(0, Vec::len) as u64);
    if let Some(fills) = &s.fills {
        // Solid colours discriminate the everyday case; other paint kinds by their kind tag.
        for p in fills {
            match &p.kind {
                PaintKind::Solid { color } => {
                    let [r, g, b, a] = color.to_rgba8();
                    h = mix(h, ((r as u64) << 24) | ((g as u64) << 16) | ((b as u64) << 8) | a as u64);
                }
                PaintKind::Gradient(_) => h = mix(h, PAINT_KIND_TAG + 1),
                PaintKind::Image(_) => h = mix(h, PAINT_KIND_TAG + 2),
                PaintKind::Pattern(_) => h = mix(h, PAINT_KIND_TAG + 3),
            }
        }
    }
    h = mix(h, s.variations.len() as u64);
    h
}

/// Shape `text`: each span split by paragraph, bidi run and face into glyphs (items, in logical
/// order), with the grapheme cluster starts and word breaks line breaking needs.
fn shape_text(text: &TextData) -> ShapedText {
    let chars: Vec<char> = text.characters.chars().collect();
    let spans = text.spans();
    let mut styles: Vec<TextStyle> = Vec::new();
    let mut span_style: Vec<usize> = Vec::with_capacity(spans.len());
    // Dedupe spans into styles: the last two styles again (spans run in blocks of one style, and
    // alternate between a few), then buckets keyed by a cheap fingerprint of discriminating
    // fields, each bucket resolved with the full `PartialEq`. Bucketing never merges what the
    // equality wouldn't (a collision only splits the scan it replaces), so the result is the
    // scan's, in O(spans) for names and sizes that differ (the audit's O(spans × styles),
    // #1102). The seed comes from the address space, so document-supplied
    // family names can't precompute collisions; the worst an adversarial document does is fall
    // back to the full scan it started with.
    let seed = std::ptr::from_ref(&FINGERPRINT_SEED) as u64;
    let mut last: [Option<usize>; 2] = [None, None];
    let mut buckets: HashMap<u64, Vec<usize>> = HashMap::new();
    for (_, _, s) in &spans {
        let idx = match last.iter().find_map(|i| i.filter(|&i| &styles[i] == *s)) {
            Some(i) => i,
            None => {
                let fp = style_fingerprint(s, seed);
                let bucket = buckets.entry(fp).or_default();
                match bucket.iter().find(|&&i| &styles[i] == *s) {
                    Some(&i) => i,
                    None => {
                        styles.push((*s).clone());
                        let i = styles.len() - 1;
                        bucket.push(i);
                        i
                    }
                }
            }
        };
        last = [Some(idx), last[0]];
        span_style.push(idx);
    }
    let mut dbw = db().write().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut fallbacks = dbw.fallbacks();
    let mut faces: Vec<Option<Arc<Face>>> = Vec::with_capacity(styles.len());
    let mut style_fallbacks: Vec<Vec<Arc<Face>>> = Vec::with_capacity(styles.len());
    let mut stand_in = false;
    for s in &styles {
        let own = dbw.find(&s.font_family, &s.font_style);
        stand_in |= own.is_none();
        faces.push(own.or_else(|| dbw.stand_in(&s.font_family, &s.font_style)));
        style_fallbacks.push(dbw.fallbacks_for(&s.font_style));
    }
    // Colour emoji are their own, large faces (Apple Color Emoji is ~180 MB): they are read only
    // for a text with emoji, or with characters nothing above covers.
    let covered =
        |c: char| is_line_break(c) || c == SOFT_HYPHEN || faces.iter().flatten().any(|f| f.has_char(c)) || fallbacks.iter().any(|f| f.has_char(c));
    let emoji = if chars.iter().any(|c| is_emoji(*c) || !covered(*c)) { dbw.emoji_fallbacks() } else { Vec::new() };
    fallbacks.extend(emoji.iter().cloned());
    drop(dbw);

    // OpenType features the user toggled (global for the node).
    let features: Vec<Feature> = text
        .features
        .iter()
        .filter(|(k, _)| valid_feature_tag(k))
        .filter_map(|(k, on)| <[u8; 4]>::try_from(k.as_bytes()).ok().map(|t| Feature::new(Tag::new(&t), u32::from(*on), ..)))
        .collect();

    // Shape each span, split by paragraph, bidi run and fallback face. A paragraph's direction is
    // its letters' unless forced (Text ▸ Text direction).
    let forced: Vec<Option<bool>> = if text.paragraphs.is_empty() {
        Vec::new()
    } else {
        (0..text.paragraph_count())
            .map(|p| match text.para_list(p).direction {
                TextDirection::Auto => None,
                TextDirection::Ltr => Some(false),
                TextDirection::Rtl => Some(true),
            })
            .collect()
    };
    let bidi = Bidi::of(&text.characters, &forced);
    let level_at = |i: usize| bidi.as_ref().and_then(|b| b.levels.get(i)).copied().unwrap_or(0);
    // A grapheme cluster (emoji sequence, letter with marks) is shaped with one face.
    let cluster_start = crate::breaks::grapheme_starts(&text.characters);
    let soft_hyphens = crate::breaks::soft_hyphens(&chars);
    let mut items: Vec<Item> = Vec::with_capacity(chars.len());
    for (si, (start, end, _)) in spans.iter().enumerate() {
        let st_idx = span_style.get(si).copied().unwrap_or(0);
        let Some(style) = styles.get(st_idx) else { continue };
        let Some(Some(primary)) = faces.get(st_idx) else { continue };
        let size = sanitize_size(style.font_size);
        let spacing = style.letter_spacing.resolve(size);
        let span_fallbacks = style_fallbacks.get(st_idx).unwrap_or(&fallbacks).as_slice();
        // Each char's fallback order: a CJK run's ideographs come from one fallback, moved to the
        // front (#1223). One order per moved fallback, looked up by char, so lookups stay constant.
        let first_face = ideograph_faces(chars.get(*start..*end).unwrap_or(&[]), primary, span_fallbacks, |f, c| f.has_char(c));
        let mut orders: HashMap<usize, Vec<Arc<Face>>> = HashMap::new();
        for &i in first_face.iter().flatten() {
            orders.entry(i).or_insert_with(|| {
                let mut order = span_fallbacks.to_vec();
                order.get_mut(..=i).into_iter().for_each(|s| s.rotate_right(1));
                order
            });
        }
        // The face for the grapheme cluster starting at `i` (clipped to the span).
        let face_at = |i: usize| {
            let to = (i + 1..*end).find(|&j| cluster_start.get(j).copied().unwrap_or(true)).unwrap_or(*end);
            let order = first_face.get(i - start).copied().flatten().and_then(|k| orders.get(&k)).map_or(span_fallbacks, Vec::as_slice);
            cluster_face(chars.get(i..to).unwrap_or(&[]), primary, &emoji, order)
        };
        // Segment by face.
        let mut seg_start = *start;
        while seg_start < *end {
            let first = chars.get(seg_start).copied().unwrap_or(' ');
            let face = face_at(seg_start);
            let level = level_at(seg_start);
            let mut seg_end = seg_start + 1;
            while seg_end < *end
                && chars.get(seg_end).is_some_and(|c| {
                    !is_line_break(*c)
                        && !is_line_break(first)
                        && (!cluster_start.get(seg_end).copied().unwrap_or(true)
                            || (*c == SOFT_HYPHEN && hyphen_gid(&face).is_some())
                            || face_at(seg_end).id == face.id)
                })
                && level_at(seg_end) == level
            {
                seg_end += 1;
            }
            if is_line_break(first) {
                items.push(Item {
                    face: face.clone(),
                    coords: no_coords(),
                    scale: 1.0,
                    gid: 0,
                    adv: 0.0,
                    spacing: 0.0,
                    dx: 0.0,
                    dy: 0.0,
                    char_start: seg_start,
                    char_end: seg_start + 1,
                    style: st_idx,
                    ch: first,
                    level,
                    hyphen: None,
                });
            } else {
                let seg = Segment { start: seg_start, end: seg_end, style, size, spacing, st_idx, level };
                shape_segment(&chars, &seg, &face, &features, &soft_hyphens, &mut items);
            }
            seg_start = seg_end;
        }
    }

    let word_breaks = crate::breaks::word_breaks(&chars);
    ShapedText { chars, styles, faces, fallbacks, items, bidi, cluster_start, word_breaks, stand_in }
}

/// The glyph a soft hyphen shows at the end of a line in `face`.
fn hyphen_gid(face: &Face) -> Option<u32> {
    ['-', '\u{2010}'].into_iter().map(|c| face.glyph_for(c)).find(|g| *g != 0)
}

/// The face a grapheme cluster `cl` is shaped with (a soft hyphen: one with a hyphen). A letter and its marks come from one face that
/// has them all: a mark the letter's face lacks would draw as a missing glyph beside it, and a mark
/// from another face would sit apart from it (#1478).
fn cluster_face(cl: &[char], primary: &Arc<Face>, emoji: &[Arc<Face>], fallbacks: &[Arc<Face>]) -> Arc<Face> {
    let has = |f: &Arc<Face>, c: char| if c == SOFT_HYPHEN { hyphen_gid(f).is_some() } else { f.has_char(c) };
    pick_cluster_face(cl, primary, emoji, fallbacks, has, |f| f.has_color()).clone()
}

/// [`cluster_face`]'s rule over any kind of face (`has`: whether a face has a char's glyph,
/// `color`: whether it has colour glyphs), so it can be checked without fonts.
pub(crate) fn pick_cluster_face<'a, F>(
    cl: &[char],
    primary: &'a F,
    emoji: &'a [F],
    fallbacks: &'a [F],
    has: impl Fn(&F, char) -> bool,
    color: impl Fn(&F) -> bool,
) -> &'a F {
    let c = cl.first().copied().unwrap_or(' ');
    // Emoji take a colour face before a face without colour glyphs (the style's own or a symbol
    // font), which would draw them in one colour.
    if is_emoji(c)
        && !color(primary)
        && let Some(f) = emoji.iter().find(|f| has(f, c))
    {
        return f;
    }
    // Joiners and variation selectors need no glyph: shaping hides them.
    let covers = |f: &F| {
        cl.iter().all(|&m| has(f, m) || matches!(m, '\u{034F}' | '\u{200C}' | '\u{200D}' | '\u{FE00}'..='\u{FE0F}' | '\u{E0100}'..='\u{E01EF}'))
    };
    if is_line_break(c) || covers(primary) {
        return primary;
    }
    // No face has the whole cluster: the letter's own face, as for a lone letter.
    let own = || if has(primary, c) { Some(primary) } else { fallbacks.iter().find(|f| has(f, c)) };
    fallbacks.iter().find(|f| covers(f)).or_else(own).unwrap_or(primary)
}

/// For each of `chars`, the fallback its run of CJK text (ideographs, kana, hangul and CJK
/// punctuation, ended by any other char or after 。, ！ or ？) takes its ideographs from when
/// that isn't the first ([`ideograph_face`]), else `None`. Each run decides alone, so a Japanese
/// sentence and a Chinese one in one style each keep their own design.
pub(crate) fn ideograph_faces<F>(chars: &[char], primary: &F, fallbacks: &[F], has: impl Fn(&F, char) -> bool) -> Vec<Option<usize>> {
    let mut faces = Vec::with_capacity(chars.len());
    for run in chars.chunk_by(|&a, &b| is_cjk(a) == is_cjk(b) && !matches!(a, '。' | '！' | '？' | '｡')) {
        let face = run.first().is_some_and(|&c| is_cjk(c)).then(|| ideograph_face(run, primary, fallbacks, &has)).flatten().filter(|&i| i > 0);
        faces.extend(std::iter::repeat_n(face, run.len()));
    }
    faces
}

/// Of `fallbacks`, the one to try first for a run of CJK `chars`: the face with the most of the
/// ideographs its own face lacks, the earliest of those as good (#1223). Tried one by one, the
/// first fallback with each ideograph mixed fonts within a word: a Japanese face has 灯 and 置
/// but not the simplified 组 and 设, which then came from a Chinese face of another design.
/// `None` when the own face has them all, or when the run has kana or hangul: Japanese or Korean
/// text keeps the fallback order, so one Chinese-only character can't hand the ideographs it
/// shares with them to a Chinese design.
pub(crate) fn ideograph_face<F>(chars: &[char], primary: &F, fallbacks: &[F], has: impl Fn(&F, char) -> bool) -> Option<usize> {
    if chars.iter().any(|&c| is_kana_or_hangul(c)) {
        return None;
    }
    let lacking: Vec<char> = chars.iter().copied().filter(|&c| is_ideograph(c) && !has(primary, c)).collect();
    if lacking.is_empty() {
        return None;
    }
    let count = |f: &F| lacking.iter().filter(|&&c| has(f, c)).count();
    let (i, n) = fallbacks.iter().map(count).enumerate().min_by_key(|&(i, n)| (std::cmp::Reverse(n), i))?;
    (n > 0).then_some(i)
}

/// A Han ideograph (the CJK Unified Ideographs and compatibility blocks).
fn is_ideograph(c: char) -> bool {
    matches!(c, '\u{3400}'..='\u{4DBF}' | '\u{4E00}'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}' | '\u{20000}'..='\u{3FFFF}')
}

/// Kana (Japanese) or hangul (Korean): text with them isn't Chinese.
fn is_kana_or_hangul(c: char) -> bool {
    matches!(c, '\u{3040}'..='\u{30FF}' | '\u{31F0}'..='\u{31FF}' | '\u{FF66}'..='\u{FF9F}' | '\u{1100}'..='\u{11FF}' | '\u{3130}'..='\u{318F}' | '\u{AC00}'..='\u{D7AF}')
}

/// A char of CJK text: an ideograph, kana, hangul, or CJK or full-width punctuation.
fn is_cjk(c: char) -> bool {
    is_ideograph(c) || is_kana_or_hangul(c) || matches!(c, '\u{3000}'..='\u{303F}' | '\u{FF00}'..='\u{FFEF}')
}

fn line_break_after(items: &[Item], end: usize) -> bool {
    end.checked_sub(1).and_then(|i| items.get(i)).is_some_and(|item| is_line_break(item.ch))
}

/// Where a line breaking before item `brk` may break: even an emergency break inside a word keeps a
/// letter with its trailing mark and a leading vowel with the consonant after it (#1219). Backs up
/// to such a boundary after `line_start`, or, when the line's first character is in one, carries it
/// over to the next line with it.
fn safe_break_index(items: &[Item], chars: &[char], cluster_start: &[bool], line_start: usize, brk: usize) -> usize {
    let safe = |k: usize| -> bool {
        let (Some(a), Some(b)) = (items.get(k.wrapping_sub(1)), items.get(k)) else { return true };
        let at = b.char_start;
        let Some(&before) = at.checked_sub(1).and_then(|c| chars.get(c)) else { return true };
        // A break can only fall between two glyphs that are not the same cluster.
        a.char_end <= at
            && cluster_start.get(at).copied().unwrap_or(true)
            && crate::breaks::safe_emergency_break(before, chars.get(at).copied().unwrap_or(before))
    };
    if safe(brk) {
        return brk;
    }
    // Moved, a break leaves a soft hyphen with the letter before it.
    let moved = |k: usize| safe(k) && !items.get(k).is_some_and(Item::is_hidden);
    // Capped: a malformed run of thousands of marks must not make layout quadratic.
    let carry = (brk + 1..items.len().min(brk + 257))
        .take_while(|&k| items.get(k).is_some_and(|it| it.ch != '\n' && it.ch != LINE_SEPARATOR))
        .find(|&k| moved(k));
    (line_start + 1..brk).rev().find(|&k| moved(k)).or(carry).unwrap_or(brk)
}

/// Where a line overflowing at item `i` with no place to break breaks inside a word: before `i`, or,
/// when that is after a soft hyphen whose hyphen has no room, before the letter that leaves it
/// some. `first`: the first item the line shows, which stays on it.
fn emergency_break(items: &[Item], first: usize, i: usize) -> usize {
    let mut brk = i;
    while brk.checked_sub(1).and_then(|k| items.get(k)).is_some_and(|it| it.hyphen.is_some()) {
        let Some(letter) = (first + 1..brk).rev().find(|&k| items.get(k).is_some_and(|it| !it.is_hidden())) else { break };
        brk = letter;
    }
    brk
}

/// `brk`, or, when the line would end there at a soft hyphen whose hyphen doesn't fit (`fits`: the
/// item and the width before it), the place before that soft hyphen: it opens the next line, unseen.
fn break_without_hyphen(items: &[Item], line_start: usize, brk: usize, fits: impl Fn(&Item, f64) -> bool) -> usize {
    let Some(end) = brk.checked_sub(1) else { return brk };
    let Some(it) = items.get(end).filter(|it| it.hyphen.is_some()) else { return brk };
    let line = items.get(line_start..end).unwrap_or(&[]);
    if fits(it, line.iter().map(|it| it.adv).sum()) {
        return brk;
    }
    line.iter().rposition(|it| !it.is_hidden()).map_or(brk, |k| line_start + k + 1)
}

/// Whether the hyphen of `it` (true for any item but a soft hyphen) fits a line `room` wide, `x` of
/// it taken.
fn hyphen_fits(it: &Item, x: f64, room: f64, hang: Hang, rtl: bool) -> bool {
    it.hyphen.is_none_or(|(_, adv)| x + adv <= room + if hang.closes(it, rtl) { adv } else { 0.0 } + 1e-6)
}

/// `items` with the hyphen drawn at each soft hyphen one of `lines` breaks at.
fn show_hyphens(mut items: Vec<Item>, lines: &[LineRange]) -> Vec<Item> {
    for &(s, e, para_end, _) in lines {
        if !para_end
            && s < e
            && let Some(it) = items.get_mut(e - 1)
            && let Some((gid, adv)) = it.hyphen
        {
            (it.gid, it.adv) = (gid, adv);
        }
    }
    items
}

/// How much wider than its box a saved line may come out in the text's own fonts before the saved
/// breaks are given up: past that the installed font isn't the version the file was laid out
/// with, and the text wraps by its own measure.
const SAVED_LINE_SLACK: f64 = 1.03;

/// How much taller than its box, as the file saved it, a truncating text's saved lines may come
/// out in a stand-in font and still be drawn closer together to fit it rather than cut: the file's
/// own font fitted them, and a stand-in's natural line height can run this much taller (a UI
/// font's ~1.2 against ~1.35).
const STAND_IN_HEIGHT_SLACK: f64 = 1.2;

/// Saved line starts being followed ([`TextData::saved_breaks_for`]).
struct SavedStarts<'a> {
    starts: &'a [usize],
    next: usize,
    /// A stand-in draws a font that isn't installed: the saved lines hold however wide it sets
    /// them (a line wider than its box is condensed to fit, in [`layout`]), so the text keeps the
    /// file's lines and box instead of wrapping into more lines (cut with an ellipsis in a
    /// truncating box) by a font the file never used.
    any_width: bool,
}

impl SavedStarts<'_> {
    /// Whether a line starting at char `from` breaks before char `at`: a saved start lies in
    /// `(from, at]` (one inside a cluster or a run of spaces breaks at the next glyph after it).
    fn due(&mut self, from: usize, at: usize) -> bool {
        while self.starts.get(self.next).is_some_and(|s| *s <= from) {
            self.next += 1;
        }
        self.starts.get(self.next).is_some_and(|s| *s <= at)
    }
}

/// Where a line may break beyond [`crate::breaks::break_between`]: at the word starts `words`
/// marks (Thai, Lao, Khmer and Burmese words, #1219), and `keep_all` holds Korean words whole
/// (#1233, [`crate::breaks::keep_all_holds`]) — a word wider than the box still breaks.
#[derive(Clone, Copy)]
struct BreakPolicy<'a> {
    words: &'a [bool],
    held: &'a [bool],
}

impl BreakPolicy<'_> {
    /// Whether keep-all holds `b` to the char before it.
    fn holds(self, b: &Item) -> bool {
        self.held.get(b.char_start).copied().unwrap_or(false)
    }

    /// Whether a line may break between `a` and the `b` after it. A word starts at `b` only if
    /// `b` starts a new cluster (marks are glyphs of their letter's cluster).
    fn allows(self, a: &Item, b: &Item) -> bool {
        // A soft hyphen only breaks a line that can show its hyphen.
        !(self.holds(b) || a.ch == SOFT_HYPHEN && a.hyphen.is_none())
            && (crate::breaks::break_between(a.ch, b.ch) || (a.char_end <= b.char_start && self.words.get(b.char_start).copied().unwrap_or(false)))
    }

    /// Whether a line breaking between `a` and the `b` after it splits a word ([`Line::splits_word`]).
    fn splits(self, chars: &[char], a: &Item, b: &Item) -> bool {
        !(a.is_space() || is_line_break(a.ch) || self.allows(a, b)) && (self.holds(b) || crate::breaks::inside_word(chars, b.char_start))
    }
}

/// The lines (item range, paragraph end, paragraph), wrapped to `wrap_of` (the width for each line
/// of each paragraph; None: no wrapping) or at `saved` line starts;
/// None when a saved line would overflow its box by more than [`SAVED_LINE_SLACK`]. Lines break
/// where [`crate::breaks::break_between`] allows, and between the words the policy marks.
fn break_lines(
    items: &[Item],
    chars: &[char],
    cluster_start: &[bool],
    policy: BreakPolicy,
    wrap_of: &WidthOf<'_>,
    line_indent_of: &impl Fn(usize, bool, usize) -> f64,
    rtl_para_at: &impl Fn(usize) -> bool,
    hang: Hang,
    mut saved: Option<SavedStarts>,
) -> Option<Vec<(usize, usize, bool, usize)>> {
    let mut lines: Vec<(usize, usize, bool, usize)> = Vec::new(); // item range, paragraph end, paragraph
    let mut line_start = 0;
    let mut i = 0;
    let mut x = 0.0;
    let mut last_break: Option<usize> = None;
    // The first item the line shows (one before `line_start` is an earlier line's): soft hyphens
    // that draw nothing make no line of their own.
    let mut first_shown: Option<usize> = None;
    let mut para_first_line = true;
    let mut para = 0;
    let mut line_in_para = 0;
    while i < items.len() {
        let Some(it) = items.get(i) else { break };
        if it.ch == '\n' {
            lines.push((line_start, i + 1, true, para));
            i += 1;
            line_start = i;
            x = 0.0;
            last_break = None;
            para_first_line = true;
            para += 1;
            line_in_para = 0;
            continue;
        }
        // A line separator (a soft break) breaks the line inside its paragraph: no
        // paragraph spacing and no new list marker after it.
        if it.ch == LINE_SEPARATOR {
            lines.push((line_start, i + 1, false, para));
            i += 1;
            line_start = i;
            x = 0.0;
            last_break = None;
            para_first_line = false;
            line_in_para += 1;
            continue;
        }
        let line_indent = line_indent_of(para, para_first_line, it.char_start);
        let w = it.adv;
        // Hanging punctuation takes no room inside the box.
        let rtl = rtl_para_at(it.char_start);
        let first = first_shown.filter(|f| *f >= line_start);
        let hung_start = items.get(first.unwrap_or(i)).filter(|f| hang.opens(f, rtl)).map_or(0.0, |f| f.adv);
        let hung = hung_start + if hang.closes(it, rtl) { w } else { 0.0 };
        if let Some(maxw) = wrap_of(para, line_in_para)
            && let Some(first) = first
            && !it.is_space()
            && !it.is_hidden()
        {
            let (width, room) = (x + w - it.spacing, maxw - line_indent + hung);
            let line_char = items.get(line_start).map_or(0, |f| f.char_start);
            let any_width = saved.as_ref().is_some_and(|s| s.any_width);
            let brk = match saved.as_mut().map(|s| s.due(line_char, it.char_start)) {
                // As wide as the saved lines may be, the hyphen a line ends with needs room too.
                Some(true) => {
                    let room = (maxw - line_indent + hung_start) * SAVED_LINE_SLACK + 1.0;
                    let end = i.checked_sub(1).and_then(|k| items.get(k));
                    if !any_width && end.is_some_and(|end| !hyphen_fits(end, x, room, hang, rtl)) {
                        return None;
                    }
                    Some(i)
                }
                Some(false) if !any_width && width > room * SAVED_LINE_SLACK + 1.0 => return None,
                Some(false) => None,
                None => (width > room + 1e-6).then(|| {
                    let brk = last_break.filter(|b| *b >= line_start).map_or_else(|| emergency_break(items, first, i), |b| b + 1);
                    let brk = safe_break_index(items, chars, cluster_start, first, brk);
                    break_without_hyphen(items, line_start, brk, |it, x| hyphen_fits(it, x, maxw - line_indent + hung_start, hang, rtl))
                }),
            };
            if let Some(brk) = brk {
                lines.push((line_start, brk, false, para));
                line_start = brk;
                i = brk;
                x = 0.0;
                last_break = None;
                para_first_line = false;
                line_in_para += 1;
                continue;
            }
        }
        x += w;
        if !it.is_hidden() && first_shown.is_none_or(|f| f < line_start) {
            first_shown = Some(i);
        }
        // A soft hyphen breaks the line only after text and where its hyphen still fits.
        let ends = it.hyphen.is_none()
            || (first_shown.is_some_and(|f| f >= line_start)
                && wrap_of(para, line_in_para).is_none_or(|maxw| hyphen_fits(it, x, maxw - line_indent + hung_start, hang, rtl)));
        if ends && items.get(i + 1).is_some_and(|next| policy.allows(it, next)) {
            last_break = Some(i);
        }
        i += 1;
    }
    if line_start < items.len() || lines.is_empty() || lines.last().is_some_and(|l| l.2 || line_break_after(items, l.1)) {
        lines.push((line_start, items.len(), true, para));
    }

    Some(lines)
}

/// A line as [`break_lines`] gives it: item range, paragraph end, paragraph.
type LineRange = (usize, usize, bool, usize);

/// The width a line wraps to (its paragraph, the line's index in it); None: no wrapping.
type WidthOf<'a> = dyn Fn(usize, usize) -> Option<f64> + 'a;

/// [`break_lines`] with the widths and the saved starts to follow, the rest bound.
type Breaker<'a> = dyn Fn(&WidthOf<'_>, Option<SavedStarts<'_>>) -> Option<Vec<LineRange>> + 'a;

/// What a paragraph's lines wrap to under Balance or Pretty: the paragraph's width, and a
/// narrower one for a single line (the line Pretty has give a word away).
#[derive(Clone, Copy)]
struct ParaWidth {
    width: f64,
    line: Option<(usize, f64)>,
}

/// Whether the line's text is one word: no break opportunity between its items, its soft hyphens,
/// trailing spaces and the paragraph's line break aside.
fn single_word(items: &[Item], policy: BreakPolicy, (start, end, _, _): LineRange) -> bool {
    let Some(last) = (start..end).rev().find(|&k| items.get(k).is_some_and(|it| !it.is_space() && !is_line_break(it.ch))) else {
        return false;
    };
    !(start..last).any(|k| {
        let (Some(a), Some(b)) = (items.get(k), items.get(k + 1)) else { return false };
        !a.is_hidden() && policy.allows(a, b)
    })
}

/// How many of `lines` end inside a word: emergency breaks, made where no word boundary fitted
/// the width. Balance and Pretty never add one (a word that fits the box stays whole).
fn emergency_breaks(items: &[Item], policy: BreakPolicy, lines: &[LineRange]) -> usize {
    lines
        .iter()
        .filter(|&&(_, end, para_end, _)| {
            if para_end {
                return false;
            }
            let (Some(a), Some(b)) = (end.checked_sub(1).and_then(|k| items.get(k)), items.get(end)) else { return false };
            !(a.is_space() || is_line_break(a.ch) || policy.allows(a, b))
        })
        .count()
}

/// What a line's hanging punctuation adds to the room [`break_lines`] gives it (its opening mark
/// at the start, its closing one at the end), so Pretty narrows a line by its text as the breaker
/// measures it.
fn hung_width(items: &[Item], (s, e, para_end, _): LineRange, hang: Hang, rtl_para_at: &dyn Fn(usize) -> bool) -> f64 {
    let rtl = items.get(s).is_some_and(|it| rtl_para_at(it.char_start));
    // Soft hyphens that draw nothing at either end aside.
    let shown = |k: &usize| items.get(*k).is_some_and(|it| !it.is_hidden());
    let start = (s..e).find(shown).unwrap_or(s);
    let first = items.get(start).filter(|it| hang.opens(it, rtl)).map_or(0.0, |it| it.adv);
    let end = if para_end { (s..e).rev().find(shown) } else { e.checked_sub(1) };
    let last = end
        .filter(|k| *k > start)
        .and_then(|k| items.get(k))
        .filter(|it| hang.closes(it, rtl))
        .map_or(0.0, |it| if para_end { it.adv } else { it.end_adv() });
    first + last
}

/// Where punctuation hangs outside the box: at a line's start edge (an opening mark) when the
/// line is start-aligned, at its end edge (a closing mark) when it is end-aligned; justified and
/// centred lines hang at both, a centred line staying centred on its letters. The start edge is
/// the paragraph's: the left left to right, the right right to left.
#[derive(Clone, Copy)]
struct Hang {
    on: bool,
    align: TextAlignH,
}

impl Hang {
    /// Whether punctuation hangs at the start edge and at the end edge of a line of a
    /// right-to-left (`rtl`) or left-to-right paragraph.
    fn edges(self, rtl: bool) -> (bool, bool) {
        let (start, end) = if rtl { (TextAlignH::Right, TextAlignH::Left) } else { (TextAlignH::Left, TextAlignH::Right) };
        let both = matches!(self.align, TextAlignH::Justified | TextAlignH::Center);
        (self.on && (both || self.align == start), self.on && (both || self.align == end))
    }

    /// Whether `it`, a line's first item, hangs at the line's start edge: an opening mark at the
    /// paragraph's own bidi level, which the visual order keeps at that edge (one inside a run of
    /// the other direction is drawn inside the line).
    fn opens(self, it: &Item, rtl: bool) -> bool {
        self.edges(rtl).0 && opens(it.ch) && it.level == u8::from(rtl)
    }

    /// Whether `it`, a line's last visible item, hangs at the line's end edge: a closing mark at
    /// the paragraph's own bidi level, or the hyphen a soft hyphen shows there.
    fn closes(self, it: &Item, rtl: bool) -> bool {
        self.edges(rtl).1 && (closes(it.ch) || it.hyphen.is_some()) && it.level == u8::from(rtl)
    }

    /// How far a line's punctuation hangs past its visual left and right edges: its visible text
    /// is items `s..vis_end` (past soft hyphens that draw nothing), its first an opening mark, its
    /// last a closing one.
    fn sides(self, items: &[Item], s: usize, vis_end: usize, rtl: bool) -> (f64, f64) {
        let s = (s..vis_end).find(|k| items.get(*k).is_some_and(|it| !it.is_hidden())).unwrap_or(s);
        let start = items.get(s).filter(|it| vis_end > s && self.opens(it, rtl)).map_or(0.0, |it| it.adv);
        let end = items.get(vis_end.wrapping_sub(1)).filter(|it| vis_end > s + 1 && self.closes(it, rtl)).map_or(0.0, |it| it.adv);
        if rtl { (end, start) } else { (start, end) }
    }
}

/// The width of the line's text, its trailing spaces and line break aside, as the breaker
/// measures it (with the hyphen of a soft hyphen the line ends at).
fn line_width(items: &[Item], (start, end, para_end, _): LineRange) -> f64 {
    let mut x = 0.0;
    let mut width = 0.0;
    for it in items.get(start..end).unwrap_or(&[]) {
        if is_line_break(it.ch) {
            break;
        }
        x += it.adv;
        if !it.is_space() && !it.is_hidden() {
            width = x - it.spacing;
        }
    }
    match end.checked_sub(1).and_then(|k| items.get(k)).and_then(|it| it.hyphen) {
        Some((_, adv)) if !para_end => x + adv,
        _ => width,
    }
}

/// Balance and Pretty: the greedy `lines` of a box `w` wide, re-broken paragraph by paragraph.
/// Balance narrows a paragraph as far as it goes without another line, so its lines come out
/// close to the same length ("distributes text as evenly as possible across every line, so each
/// line is close to the same length"; what browsers do for `text-wrap: balance`). Pretty leaves
/// lines full but, when the last line is one word, narrows one of the last four lines just enough
/// to give a word to the lines after it ("keeps each line full, but adjusts the last four lines to
/// avoid an orphan"). `rebreak` lays the text out again with a width per paragraph and line.
fn restyle_breaks(
    style_of: &dyn Fn(usize) -> WrapStyle,
    w: f64,
    lines: Vec<LineRange>,
    items: &[Item],
    policy: BreakPolicy,
    line_indent_of: &dyn Fn(usize, bool, usize) -> f64,
    hung_of: &dyn Fn(LineRange) -> f64,
    rebreak: &dyn Fn(&WidthOf<'_>) -> Vec<LineRange>,
) -> Vec<LineRange> {
    let paragraphs = lines.last().map_or(0, |l| l.3 + 1);
    // Every pass lays the whole text out again: a very long text keeps its greedy lines.
    if items.len().saturating_mul(paragraphs) > 2_000_000 {
        return lines;
    }
    let mut plan = vec![ParaWidth { width: w, line: None }; paragraphs];
    // The lines with paragraph `p` wrapped to `pw` and the others as planned.
    let with = |plan: &[ParaWidth], p: usize, pw: ParaWidth| {
        let width_of = move |q: usize, li: usize| {
            let pw = if q == p { pw } else { plan.get(q).copied().unwrap_or(ParaWidth { width: w, line: None }) };
            Some(match pw.line {
                Some((j, narrow)) if li == j => narrow,
                _ => pw.width,
            })
        };
        rebreak(&width_of)
    };
    let of = |ls: &[LineRange], p: usize| -> Vec<LineRange> { ls.iter().copied().filter(|l| l.3 == p).collect() };
    let mut current = lines;
    for p in 0..paragraphs {
        let para = of(&current, p);
        let n = para.len();
        if n < 2 {
            continue;
        }
        // Words wider than the box break where they must; the re-breaking adds no such break.
        let base = emergency_breaks(items, policy, &para);
        match style_of(p) {
            WrapStyle::Auto => {}
            WrapStyle::Balance => {
                // The narrowest width that still gives `n` lines, to half a pixel.
                let (mut lo, mut hi) = (0.0, w);
                while hi - lo > 0.5 {
                    let mid = (lo + hi) / 2.0;
                    let ls = of(&with(&plan, p, ParaWidth { width: mid, line: None }), p);
                    if ls.len() == n && emergency_breaks(items, policy, &ls) <= base {
                        hi = mid;
                    } else {
                        lo = mid;
                    }
                }
                let pw = ParaWidth { width: hi, line: None };
                current = with(&plan, p, pw);
                if let Some(slot) = plan.get_mut(p) {
                    *slot = pw;
                }
            }
            WrapStyle::Pretty => {
                if !para.last().is_some_and(|l| single_word(items, policy, *l)) {
                    continue;
                }
                // The line before the last, back to the fourth from the end: narrowed to just under
                // its text, its last word goes to the lines after it (which stay full); a word or
                // two more if the last line is still alone. A line that would rather start another
                // line can't give a word away.
                'lines: for j in (n.saturating_sub(4)..n - 1).rev() {
                    let Some(&line) = para.get(j) else { continue };
                    let indent = line_indent_of(p, j == 0, items.get(line.0).map_or(0, |it| it.char_start));
                    let mut narrow = line_width(items, line) - hung_of(line);
                    for _ in 0..3 {
                        narrow -= 0.5;
                        if narrow <= 0.0 {
                            break;
                        }
                        let pw = ParaWidth { width: w, line: Some((j, narrow + indent)) };
                        let ls = with(&plan, p, pw);
                        let after = of(&ls, p);
                        if after.len() != n || emergency_breaks(items, policy, &after) > base {
                            break;
                        }
                        if !after.last().is_some_and(|l| single_word(items, policy, *l)) {
                            current = ls;
                            if let Some(slot) = plan.get_mut(p) {
                                *slot = pw;
                            }
                            break 'lines;
                        }
                        narrow = after.get(j).map_or(0.0, |l| line_width(items, *l) - hung_of(*l));
                    }
                }
            }
        }
    }
    current
}

/// Pins a breaking closure to the signature [`wrapped_lines`] takes: a closure whose parameter
/// borrows a trait object is otherwise inferred for one lifetime, not any.
fn breaker<F>(f: F) -> F
where
    F: Fn(&WidthOf<'_>, Option<SavedStarts<'_>>) -> Option<Vec<LineRange>>,
{
    f
}

/// The lines of a text wrapped to `wrap`: the file's saved breaks while they hold, else greedy
/// ones, re-broken for Balance or Pretty. `breaks` runs [`break_lines`] with a width per line and
/// the saved starts to follow. Also whether the saved breaks were followed.
fn wrapped_lines(
    text: &TextData,
    wrap: Option<f64>,
    items: &[Item],
    policy: BreakPolicy,
    line_indent_of: &dyn Fn(usize, bool, usize) -> f64,
    hung_of: &dyn Fn(LineRange) -> f64,
    breaks: &Breaker<'_>,
) -> (Vec<LineRange>, bool) {
    // Where the file saved its line breaks, they win while the text and box are as saved.
    let saved = wrap.and_then(|w| text.saved_breaks_for(w)).map(|starts| SavedStarts { starts, next: 0, any_width: false });
    let from_saved = saved.and_then(|s| breaks(&|_, _| wrap, Some(s)));
    let followed = from_saved.is_some();
    let lines = from_saved.or_else(|| breaks(&|_, _| wrap, None)).unwrap_or_default();
    // Balance and Pretty re-break the paragraphs at narrower widths (never saved breaks).
    let lines = match wrap {
        Some(w) if !followed && (0..text.paragraph_count()).any(|p| text.para_wrap_style(p) != WrapStyle::Auto) => {
            restyle_breaks(&|p| text.para_wrap_style(p), w, lines, items, policy, line_indent_of, hung_of, &|wrap_of| {
                breaks(wrap_of, None).unwrap_or_default()
            })
        }
        _ => lines,
    };
    (lines, followed)
}

#[derive(Clone, Copy)]
struct LayoutFinish<'a> {
    text: &'a TextData,
    box_width: Option<f64>,
    box_height: Option<f64>,
    wrap: Option<f64>,
    lines: &'a [(usize, usize, bool, usize)],
    items: &'a [Item],
    styles: &'a [TextStyle],
    faces: &'a [Option<Arc<Face>>],
    first_cap: f64,
    flow_height: f64,
    /// The file's saved lines, drawn in a stand-in font ([`STAND_IN_HEIGHT_SLACK`]).
    stand_in_saved: bool,
    /// The size the file saved for this auto-size text, while it holds and a stand-in draws it.
    saved_box: Option<(f64, f64)>,
}

fn glyph_at(styles: &[TextStyle], item: &Item, pen: f64, baseline: f64) -> Option<Glyph> {
    let size = styles.get(item.style).map(|st| sanitize_size(st.font_size)).unwrap_or(12.0) * item.scale;
    (item.gid != 0 || !(item.is_space() || item.is_hidden())).then(|| Glyph {
        face: item.face.clone(),
        coords: item.coords.clone(),
        gid: item.gid,
        x: pen + item.dx,
        y: baseline - item.dy,
        size,
        advance: item.adv,
        char_start: item.char_start,
        char_end: item.char_end,
        style: item.style,
        rtl: item.level % 2 == 1,
        warp: Affine::IDENTITY,
    })
}

/// The height a stand-in's lines are fitted to: the box the file saved for them. A truncating
/// box's saved lines may run a little taller than the box the file's own font fitted them in;
/// while the box is the height the file saved they fit it instead of being cut into an ellipsis
/// (a box resized since cuts them as usual). An auto-size text keeps the size the file saved
/// while the text is as saved ([`TextData::saved_size_for`]): its lines fit that.
fn saved_fit_height(out: &TextLayout, finish: &LayoutFinish<'_>) -> Option<f64> {
    let LayoutFinish { text, box_height, wrap, stand_in_saved, saved_box, .. } = *finish;
    let h = match text.auto_resize {
        TextAutoResize::Truncate => {
            let (h, saved) = (box_height?, wrap.and_then(|w| text.saved_breaks_height(w))?);
            let fits = stand_in_saved && (h - saved).abs() <= 1e-6 * h.abs().max(1.0) && out.height <= h * STAND_IN_HEIGHT_SLACK;
            fits.then_some(h)?
        }
        TextAutoResize::Height | TextAutoResize::WidthAndHeight => saved_box?.1,
        TextAutoResize::None => return None,
    };
    (h > 0.0 && out.height > h + 0.5).then_some(h)
}

/// Draw the lines closer together, and their glyphs shorter, to fit the box the file saved for a
/// stand-in's lines ([`saved_fit_height`]). Returns how much they were scaled (1: not at all).
fn fit_saved_height(out: &mut TextLayout, finish: &LayoutFinish<'_>) -> f64 {
    let Some(h) = saved_fit_height(out, finish) else { return 1.0 };
    let k = h / out.height;
    for li in 0..out.lines.len() {
        let Some(l) = out.lines.get_mut(li) else { continue };
        let old = l.baseline;
        (l.top, l.height, l.baseline) = (l.top * k, l.height * k, l.baseline * k);
        let (baseline, gs, ge) = (l.baseline, l.glyph_start, l.glyph_end);
        // The glyphs shrink with their lines, about their baseline, so their ink stays as far
        // inside the box as the stand-in's lines would have it; a glyph set above or below the
        // baseline (a mark, a superscript) keeps its offset in proportion.
        for g in out.glyphs.get_mut(gs..ge).unwrap_or(&mut []) {
            g.y = baseline + (g.y - old) * k;
            g.warp = Affine::translate((0.0, g.y)) * Affine::scale_non_uniform(1.0, k) * Affine::translate((0.0, -g.y)) * g.warp;
        }
    }
    out.height *= k;
    k
}

/// Draw the glyphs truncation added to the last line (the ellipsis, chars borrowed from the line
/// cut after it) as short as [`fit_saved_height`] drew the line's own: those all carry its
/// squeeze in their warp, the added ones none yet.
fn squeeze_added_glyphs(out: &mut TextLayout, k: f64) {
    if k == 1.0 {
        return;
    }
    let Some(line) = out.lines.last() else { return };
    let (baseline, gs, ge) = (line.baseline, line.glyph_start, line.glyph_end);
    for g in out.glyphs.get_mut(gs..ge).unwrap_or(&mut []).iter_mut().filter(|g| g.warp == Affine::IDENTITY) {
        g.y = baseline + (g.y - baseline) * k;
        g.warp = Affine::translate((0.0, g.y)) * Affine::scale_non_uniform(1.0, k) * Affine::translate((0.0, -g.y));
    }
}

/// Condense the ellipsis ending the last line when even alone it runs past `width`, the width the
/// file saved for an auto-width text a stand-in draws: a stand-in's ellipsis can be wider than
/// the whole box the file's own font set the text in.
fn condense_ellipsis(out: &mut TextLayout, width: f64) {
    let Some(ge) = out.lines.last().map(|l| l.glyph_end) else { return };
    let Some(g) = ge.checked_sub(1).and_then(|i| out.glyphs.get_mut(i)) else { return };
    let room = width - g.x;
    if g.advance <= 0.0 || g.x + g.advance <= width + 1e-6 || room <= 0.0 {
        return;
    }
    let k = room / g.advance;
    g.advance = room;
    g.warp = Affine::translate((g.x, 0.0)) * Affine::scale_non_uniform(k, 1.0) * Affine::translate((-g.x, 0.0)) * g.warp;
    let end = g.x + g.advance;
    if let Some(l) = out.lines.last_mut() {
        l.width = end;
    }
}

/// Take the hyphen off the last line shown when text was cut after it: the ellipsis says that the
/// word goes on. What stands to its right (right to left, the whole line) closes up.
fn drop_end_hyphen(out: &mut TextLayout, lines: &[LineRange], items: &[Item]) {
    let end = out.lines.len().checked_sub(1).and_then(|li| lines.get(li)).and_then(|l| items.get(l.1.checked_sub(1)?));
    let Some(line) = out.lines.last_mut() else { return };
    line.splits_word = false;
    let Some(it) = end.filter(|it| it.hyphen.is_some() && it.gid != 0) else { return };
    let glyphs = out.glyphs.get(line.glyph_start..line.glyph_end).unwrap_or(&[]);
    let Some(at) = glyphs.iter().position(|g| g.char_start == it.char_start && g.char_end > g.char_start) else { return };
    let hyphen = out.glyphs.remove(line.glyph_start + at);
    line.glyph_end -= 1;
    for g in out.glyphs.get_mut(line.glyph_start..line.glyph_end).unwrap_or(&mut []).iter_mut().filter(|g| g.x > hyphen.x) {
        shift_glyph(g, -hyphen.advance);
    }
}

/// Move `g` by `dx` along its line; a condensed glyph's warp moves with it.
fn shift_glyph(g: &mut Glyph, dx: f64) {
    g.x += dx;
    if g.warp != Affine::IDENTITY {
        g.warp = Affine::translate((dx, 0.0)) * g.warp * Affine::translate((-dx, 0.0));
    }
}

fn truncate_layout(out: &mut TextLayout, finish: &LayoutFinish<'_>, squeeze: f64) {
    let LayoutFinish { text, box_height, wrap, lines, items, styles, saved_box, .. } = *finish;
    let trim = text.leading_trim == LeadingTrim::CapHeight && text.path.is_none();
    let bottom = |line: &Line| if trim { line.baseline } else { line.top + line.height };
    // Truncation by height.
    if matches!(text.auto_resize, TextAutoResize::Truncate)
        && let Some(h) = box_height
        && out.height > h + 0.5
    {
        let keep = out.lines.iter().take_while(|l| bottom(l) <= h + 0.5).count().max(1);
        if keep < out.lines.len() {
            out.lines.truncate(keep);
            let gend = out.lines.last().map(|l| l.glyph_end).unwrap_or(0);
            out.glyphs.truncate(gend);
            out.truncated = true;
            // Rounded up as the self-sizing box is (cap-height trimmed text ends at its baseline).
            out.height = out.lines.last().map_or(0.0, |l| if trim { l.baseline } else { box_px(l.top + l.height) });
        }
    }
    if out.truncated {
        drop_end_hyphen(out, lines, items);
        // The last line shown runs on into the line cut after it, so the ellipsis fills the line
        // ("Lorem consec…") instead of following the last whole word ("Lorem…").
        let last = out.lines.len().checked_sub(1);
        let wrapped_on = last.and_then(|li| Some((out.lines.get(li)?, lines.get(li)?, lines.get(li + 1)?)));
        if let (Some(maxw), Some((line, &(_, e, para_end, _), &(ns, ne, _, _)))) = (wrap, wrapped_on)
            && !para_end
            && !line_break_after(items, e)
            && !line.rtl
        {
            let baseline = line.baseline;
            let mut pen = out.glyphs.get(line.glyph_start..line.glyph_end).and_then(<[Glyph]>::last).map_or(line.width, |g| g.x + g.advance);
            for it in items.get(ns..ne).unwrap_or(&[]) {
                if pen > maxw {
                    break;
                }
                // (Not the hyphen that line ends with: the ellipsis stands for it too.)
                if !is_line_break(it.ch) && it.ch != SOFT_HYPHEN {
                    out.glyphs.extend(glyph_at(styles, it, pen, baseline));
                    pen += it.adv;
                }
            }
            let gend = out.glyphs.len();
            if let Some(l) = out.lines.last_mut() {
                l.glyph_end = gend;
            }
        }
        // An auto-width text a stand-in condensed to the width its file saved keeps its ellipsis
        // inside that width too.
        let saved_width = saved_box.filter(|_| text.auto_resize == TextAutoResize::WidthAndHeight).map(|(w, _)| w);
        add_ellipsis(out, wrap.or(saved_width));
        squeeze_added_glyphs(out, squeeze);
        if wrap.is_none()
            && let Some(w) = saved_width
        {
            condense_ellipsis(out, w);
        }
        // The ellipsis can make the last line the widest: an auto-width box hugs it too.
        out.width = out.width.max(out.lines.last().map_or(0.0, |l| l.width));
        // Carets and selections reach every char the line shows, borrowed ones included.
        if let Some(l) = out.lines.last() {
            let shown =
                out.glyphs.get(l.glyph_start..l.glyph_end).unwrap_or(&[]).iter().filter(|g| g.char_end > g.char_start).map(|g| g.char_end).max();
            if let (Some(shown), Some(l)) = (shown, out.lines.last_mut()) {
                l.char_end = l.char_end.max(shown);
            }
        }
    }
}

fn finish_layout(out: &mut TextLayout, finish: LayoutFinish<'_>) {
    let LayoutFinish { text, box_width, faces, first_cap, flow_height, .. } = finish;
    // Vertical trim: the box starts at the first line's cap height and ends at the last baseline.
    let trim = text.leading_trim == LeadingTrim::CapHeight && text.path.is_none();
    if trim && let Some(first) = out.lines.first() {
        let shift = first.baseline - first_cap;
        for l in &mut out.lines {
            l.top -= shift;
            l.baseline -= shift;
        }
        for g in &mut out.glyphs {
            g.y -= shift;
        }
    }
    let bottom = |l: &Line| if trim { l.baseline } else { box_px(l.top + l.height) };
    out.height = out.lines.last().map_or(flow_height, bottom).max(0.0);

    let squeeze = fit_saved_height(out, &finish);
    truncate_layout(out, &finish, squeeze);

    // Horizontal alignment within the box.
    let align_width = match text.auto_resize {
        TextAutoResize::WidthAndHeight => out.width,
        _ => box_width.unwrap_or(out.width),
    };
    for li in 0..out.lines.len() {
        let Some(line) = out.lines.get(li) else { continue };
        let dx = match text.align_h {
            TextAlignH::Left | TextAlignH::Justified => 0.0,
            TextAlignH::Center => (align_width - line.width) / 2.0,
            TextAlignH::Right => align_width - line.width,
        };
        if dx != 0.0 {
            let (gs, ge) = (line.glyph_start, line.glyph_end);
            for g in out.glyphs.get_mut(gs..ge).unwrap_or(&mut []) {
                shift_glyph(g, dx);
            }
            if let Some(l) = out.lines.get_mut(li) {
                l.x = dx;
            }
        }
    }

    // Decorations per contiguous glyph run of the same style on a line; a decoration colour
    // paints with a style of its own, added after the glyphs' styles.
    let mut decos = Vec::new();
    let mut deco_steps = 0usize;
    let mut deco_styles: Vec<TextStyle> = Vec::new();
    for line in &out.lines {
        let gl = out.glyphs.get(line.glyph_start..line.glyph_end).unwrap_or(&[]);
        let mut j = 0;
        while j < gl.len() {
            let Some(g0) = gl.get(j) else { break };
            // List markers and the ellipsis are not decorated.
            if g0.char_end == g0.char_start {
                j += 1;
                continue;
            }
            let st = out.styles.get(g0.style).cloned().unwrap_or_default();
            let mut k = j + 1;
            while gl.get(k).is_some_and(|g| g.style == g0.style && g.char_end > g.char_start) {
                k += 1;
            }
            if st.decoration != TextDecoration::None
                && let Some(last) = gl.get(k - 1)
            {
                let x0 = g0.x;
                let x1 = last.x + last.advance;
                // The style's own font and size (not a fallback face or a small-cap scale), so the
                // line runs at one height and weight through mixed scripts.
                let f = faces.get(g0.style).and_then(Option::as_ref).unwrap_or(&g0.face);
                let size = sanitize_size(st.font_size);
                let s = size / f.upem;
                let look = st.look();
                // The least lengths of a line, in units; they shrink with text under 12 units.
                let least = |units: f64| units * (size / 12.0).min(1.0);
                let th = deco_len(look.thickness, size, (f.underline_thickness * s).max(least(0.5))).clamp(least(0.1), size);
                let underline = st.decoration == TextDecoration::Underline;
                // The line's top edge (an underline's own offset is measured from the baseline).
                let top = match look.offset {
                    DecorationLength::Auto => line.baseline - if underline { f.underline_pos } else { f.strike_pos } * s - th / 2.0,
                    m if underline => line.baseline + deco_len(m, size, 0.0).clamp(-size, size),
                    _ => line.baseline - f.strike_pos * s - th / 2.0,
                };
                // Lines drawn closer together to fit a saved box shrink their decorations with
                // their glyphs: thinner, and nearer the baseline.
                let (th, top) = (th * squeeze, line.baseline + (top - line.baseline) * squeeze);
                let style = match look.color {
                    Some(c) => {
                        let own = TextStyle { fills: Some(vec![figcraft_doc::color::Paint::solid(c)]), ..st.clone() };
                        let k = deco_styles.iter().position(|d| *d == own).unwrap_or_else(|| {
                            deco_styles.push(own);
                            deco_styles.len() - 1
                        });
                        out.styles.len() + k
                    }
                    None => g0.style,
                };
                let swing = if look.style == DecorationStyle::Wavy { th * 0.75 + least(0.5) } else { 0.0 };
                // Skip ink: the underline stops a little before each glyph crossing it.
                let gap = th.max(least(1.0));
                let cuts = if underline && look.skip_ink {
                    ink_cuts(gl.get(j..k).unwrap_or(&[]), top - gap / 2.0 - swing, top + th + gap / 2.0 + swing, gap)
                } else {
                    Vec::new()
                };
                let mut from = x0;
                for (c0, c1) in cuts.into_iter().chain([(x1, x1)]) {
                    if c0.min(x1) > from + least(0.5) {
                        let rect = Rect::new(from, top - swing, c0.min(x1), top + th + swing);
                        decos.push(Decoration { rect, style, kind: look.style, thickness: th }.within_budget(&mut deco_steps));
                    }
                    from = from.max(c1);
                }
            }
            j = k;
        }
    }
    out.decorations = decos;
    out.styles.extend(deco_styles);
    if let Some(tp) = &text.path {
        crate::onpath::place(out, tp, text.align_h);
    }
}

/// The size the file saved for an auto-size text in a box `box_width` wide, while it holds
/// ([`TextData::saved_size_for`]).
fn saved_box(text: &TextData, box_width: Option<f64>) -> Option<(f64, f64)> {
    text.saved_size_for(box_width.unwrap_or(f64::NAN))
}

/// The width the file saved for an auto-width text a stand-in draws: its lines are condensed to
/// fit it, so the text keeps the file's box instead of running over the layers beside it.
fn saved_auto_width(text: &TextData, box_width: Option<f64>, stand_in: bool) -> Option<f64> {
    let auto_width = stand_in && text.auto_resize == TextAutoResize::WidthAndHeight;
    auto_width.then(|| saved_box(text, box_width)).flatten().map(|(w, _)| w)
}

/// How much a line `width` wide is condensed to fit `room` (1: it fits, or there is no room to
/// fit).
fn condense_factor(width: f64, room: Option<f64>) -> f64 {
    match room {
        Some(room) if room > 0.0 && width > room + 1e-6 => room / width,
        _ => 1.0,
    }
}

/// Condense a line's `glyphs` horizontally by `k` (< 1) from where its visible text starts
/// (`x0`, its visual left): their positions and advances, and their outlines through each
/// glyph's warp.
fn condense_glyphs(glyphs: &mut [Glyph], x0: f64, k: f64) {
    if k >= 1.0 {
        return;
    }
    for g in glyphs {
        g.x = x0 + (g.x - x0) * k;
        g.advance *= k;
        g.warp = Affine::translate((g.x, 0.0)) * Affine::scale_non_uniform(k, 1.0) * Affine::translate((-g.x, 0.0));
    }
}

/// Lay out `text` for a box of `box_width` (used when the text wraps or aligns; for auto width
/// pass `None`). `box_height` is used for truncation only.
pub fn layout(text: &TextData, box_width: Option<f64>, box_height: Option<f64>) -> TextLayout {
    let ShapedText { chars, styles, faces, fallbacks, items, bidi, cluster_start, word_breaks, stand_in } = shape_text(text);
    let rtl_para_at = |i: usize| bidi.as_ref().and_then(|b| b.rtl_para.get(i)).copied().unwrap_or(false);

    // List markers sit in a gutter (one more per nesting level) and wrapped lines hang at the
    // text start; a hanging list puts the outermost gutter outside the box. Paragraph indent
    // applies to plain paragraphs only. Right-to-left paragraphs mirror both: the gutter and the
    // indent are on the right, the text ends where they start.
    let lists: Vec<ParaList> = (0..text.paragraph_count()).map(|p| text.para_list(p)).collect();
    let markers = list_markers(&lists);
    let step = list_step(&lists, &markers, styles.first(), faces.first().cloned().flatten().as_ref());
    let hang_list = if text.hanging_list { step } else { 0.0 };
    // Paragraph indent applies to start-aligned text only (left, or right for a right-to-left paragraph).
    let indent_px = if text.paragraph_indent.is_finite() { text.paragraph_indent.clamp(0.0, 10_000.0) } else { 0.0 };
    let indent_at = |char_idx: usize| {
        let start_aligned = if rtl_para_at(char_idx) { text.align_h == TextAlignH::Right } else { text.align_h == TextAlignH::Left };
        if start_aligned { indent_px } else { 0.0 }
    };
    let list_of = |p: usize| lists.get(p).copied().unwrap_or_default();
    // The start indent of a line of paragraph `p` (`first`: its first line, starting at char `ci`).
    let line_indent_of = |p: usize, first: bool, ci: usize| {
        let pl = list_of(p);
        let level = step * (f64::from(pl.indent) + 1.0) - hang_list;
        match pl.list {
            // A plain paragraph that kept its level on leaving a list starts where that level's
            // item text does; paragraph indent goes on its first line as on any plain paragraph.
            ListStyle::None => (if pl.indent > 0 { level } else { 0.0 }) + if first { indent_at(ci) } else { 0.0 },
            _ => level,
        }
    };
    let hang = Hang { on: text.hanging_punctuation, align: text.align_h };

    let wrap = match text.auto_resize {
        TextAutoResize::WidthAndHeight => None,
        _ => box_width.filter(|w| w.is_finite() && *w > 0.0),
    };
    let held = if text.word_break == WordBreak::KeepAll { crate::breaks::keep_all_holds(&chars) } else { Vec::new() };
    let policy = BreakPolicy { words: &word_breaks, held: &held };
    let breaks = breaker(|wrap_of, saved| {
        let saved = saved.map(|s| SavedStarts { any_width: stand_in, ..s });
        break_lines(&items, &chars, &cluster_start, policy, wrap_of, &line_indent_of, &rtl_para_at, hang, saved)
    });
    let hung_of = |l: LineRange| hung_width(&items, l, hang, &rtl_para_at);
    let (lines, followed) = wrapped_lines(text, wrap, &items, policy, &line_indent_of, &hung_of, &breaks);
    let items = show_hyphens(items, &lines);
    // The box width a stand-in following the saved lines condenses a wider line to.
    let condense_to = wrap.filter(|_| followed && stand_in).or_else(|| saved_auto_width(text, box_width, stand_in));
    // Line metrics and positions.
    let default_style = styles.first().cloned().unwrap_or_default();
    let default_face = faces.first().cloned().flatten();
    let mut out = TextLayout { styles: styles.clone(), ..Default::default() };
    let mut y = 0.0;
    let mut para_start_line = true;
    let max_lines = if text.max_lines > 0 && text.truncates() { text.max_lines as usize } else { usize::MAX };
    // A style's vertical metrics (ascent, descent, line height, cap height) come from its own
    // font, never a fallback face, so lines mixing scripts keep the spacing of lines that don't.
    let metrics = |st_idx: usize| -> [f64; 4] {
        let st = styles.get(st_idx).unwrap_or(&default_style);
        let size = sanitize_size(st.font_size);
        match faces.get(st_idx).and_then(Option::as_ref).or(default_face.as_ref()) {
            Some(f) => {
                let k = size / f.upem;
                [f.ascent * k, f.descent * k, line_px(st.line_height, size, natural_ratio(f)), f.cap_height * k]
            }
            None => [size * 0.8, size * 0.2, line_px(st.line_height, size, 1.2), size * 0.7],
        }
    };
    let fixed_px = |st_idx: usize| match styles.get(st_idx).unwrap_or(&default_style).line_height {
        LineHeight::Pixels(v) => Some(v),
        _ => None,
    };
    let mut first_cap = 0.0;
    // The pixel line height all the last line's styles shared, when they did, and how far its
    // baseline sat below its centre (half its ascent less its descent).
    let mut prev_fixed: Option<(f64, f64)> = None;
    for (li, (s, e, para_end, para)) in lines.iter().enumerate() {
        if li >= max_lines {
            out.truncated = true;
            break;
        }
        let ([asc, desc, lh, cap], shared_px) = line_metrics(&items, *s, *e, &metrics, &fixed_px);
        if li == 0 {
            first_cap = cap;
        }
        if para_start_line && li > 0 {
            // Between two items of a list: the list spacing.
            let in_list = |p: usize| list_of(p).list != ListStyle::None;
            let gap = if in_list(*para) && para.checked_sub(1).is_some_and(in_list) { text.list_spacing } else { text.paragraph_spacing };
            y += if gap.is_finite() { gap.clamp(0.0, 10_000.0) } else { 0.0 };
        }
        // A line height given in pixels is the distance between baselines whatever the fonts: a
        // line whose styles all set the pixel height all the line before's set leans from its
        // centre as that one did, so a font that sits higher or lower in its em doesn't move it
        // (a paragraph or list gap still adds to the distance). Any other line (a style with
        // another height, Auto or a percentage) centres its own font in its own line.
        let lean = match (prev_fixed, shared_px) {
            (Some((h, lean)), Some(px)) if h == px => lean,
            _ => (asc - desc) / 2.0,
        };
        prev_fixed = shared_px.map(|px| (px, lean));
        let baseline = y + lh / 2.0 + lean;
        // Trailing spaces (and soft hyphens that draw nothing) don't count for width/alignment.
        let mut vis_end = *e;
        while vis_end > *s && items.get(vis_end - 1).is_some_and(|it| it.is_space() || it.is_hidden() || is_line_break(it.ch)) {
            vis_end -= 1;
        }
        // Letter spacing separates glyphs: none after the line's last visible one.
        let end_spacing = vis_end.checked_sub(1).filter(|i| *i >= *s).and_then(|i| items.get(i)).map_or(0.0, |it| it.spacing);
        let mut width: f64 = items.get(*s..vis_end).unwrap_or(&[]).iter().map(|it| it.adv).sum::<f64>() - end_spacing;
        // An empty last line has no item: the position after the last char is its paragraph's.
        let first_char = items.get(*s).map_or(chars.len(), |it| it.char_start);
        let rtl_line = rtl_para_at(first_char);
        let line_indent = line_indent_of(*para, para_start_line, first_char);
        // Hanging punctuation at the line's edges (the visible text's first and last chars), on
        // the visual left and right: a right-to-left line starts on the right.
        let (hung_l, hung_r) = hang.sides(&items, *s, vis_end, rtl_line);
        // A stand-in keeps the file's saved lines however wide it sets them ([`SavedStarts`]); a
        // line wider than the box the file's own font fitted it in is condensed to the box, so
        // the text keeps the file's bounds instead of running over the layers beside it. Its
        // letters fill the box; the hanging marks, condensed with them, hang outside it.
        let condense = condense_factor(width - hung_l - hung_r, condense_to.map(|maxw| maxw - line_indent));
        width *= condense;
        let (hang_l, hang_r) = (hung_l * condense, hung_r * condense);
        let gstart = out.glyphs.len();
        // Justify: extra space per gap (a space, or between ideographs, whose text has no spaces;
        // never inside a grapheme cluster, so a mark stays on its base).
        let widens = |k: usize| {
            items.get(k).is_some_and(|it| {
                it.stretches()
                    || (k + 1 < vis_end
                        && items.get(k + 1).is_some_and(|next| {
                            next.char_start > it.char_start
                                && cluster_start.get(next.char_start).copied().unwrap_or(true)
                                && crate::breaks::justify_between(it.ch, next.ch)
                                && !policy.holds(next)
                        }))
            })
        };
        let gaps = (*s..vis_end).filter(|k| widens(*k)).count();
        let justify_extra = match (text.align_h, wrap) {
            (TextAlignH::Justified, Some(maxw)) if !para_end && !line_break_after(&items, *e) && gaps > 0 => {
                ((maxw - line_indent + hang_l + hang_r - width) / gaps as f64).max(0.0)
            }
            _ => 0.0,
        };
        // Where the visible text ends once justified.
        let text_end = width + justify_extra * gaps as f64;
        // A right-to-left line's trailing spaces sit at its visual left (rule L1, below) and hang
        // outside it, so its visible text spans [0, text_end] with the gutter and indent after it.
        let trailing: f64 = items
            .get(vis_end..*e)
            .unwrap_or(&[])
            .iter()
            .filter(|it| !is_line_break(it.ch))
            .map(|it| it.adv + if it.stretches() { justify_extra } else { 0.0 })
            .sum();
        // The letters start at the indent (at 0 right to left); the glyphs are placed as shaped
        // and condensed from there.
        let letters_x = if rtl_line { 0.0 } else { line_indent };
        let mut pen = if rtl_line { -trailing } else { line_indent } - hung_l;
        // Right to left, where the letters end (the hanging start mark aside): the gutter and
        // indent come after it.
        let text_end = if rtl_line { text_end - hang_l - hang_r } else { text_end };
        // List marker (before the line's text; zero-length char range so carets skip it).
        let pl = list_of(*para);
        if para_start_line && pl.list != ListStyle::None {
            let marker = markers.get(*para).cloned().unwrap_or_default();
            let st_idx = items.get(*s).map(|it| it.style).unwrap_or(0);
            let at = items.get(*s).map(|it| it.char_start).unwrap_or(chars.len());
            // The marker takes the paragraph style's own font (not a fallback the line's first
            // char needed, e.g. for Hebrew), so every bullet and number of a list matches; a
            // nested bullet the font lacks comes from a fallback font.
            let has = |f: &Arc<Face>| marker.chars().all(|c| f.has_char(c));
            let own = faces.get(st_idx).cloned().flatten().filter(has);
            let marker_face = match (own, styles.get(st_idx)) {
                (Some(f), Some(st)) => {
                    let coords = f.coords(&f.axis_values(st));
                    Some((f, coords))
                }
                _ => fallbacks
                    .iter()
                    .find(|f| has(f))
                    .map(|f| (f.clone(), no_coords()))
                    .or_else(|| items.get(*s).map(|it| (it.face.clone(), it.coords.clone())))
                    .or_else(|| default_face.clone().map(|f| (f, no_coords()))),
            };
            if let (Some(st), Some((face, coords))) = (styles.get(st_idx), marker_face) {
                let size = sanitize_size(st.font_size);
                let k = size / face.upem;
                let numbered = pl.list == ListStyle::Numbered;
                // Right to left, the number reads "1." with its full stop on the left (".1").
                let marker = if rtl_line && numbered { format!(".{}", marker.trim_end_matches('.')) } else { marker };
                let advance = marker_advance(&face, &coords, &marker, size);
                // Numbers end (start, right to left) half an em from the text; bullets sit at the
                // gutter's outer edge.
                let gutter = step * f64::from(pl.indent) - hang_list;
                let mut mx = match (rtl_line, numbered) {
                    (false, true) => gutter + (step - size * 0.5 - advance).max(0.0),
                    (false, false) => gutter,
                    (true, true) => text_end + size * 0.5,
                    (true, false) => text_end + (step - advance).max(0.0),
                };
                for c in marker.chars() {
                    let gid = face.glyph_for(c);
                    let adv = face.advance_at(gid, &coords) * k;
                    out.glyphs.push(Glyph {
                        face: face.clone(),
                        coords: coords.clone(),
                        gid,
                        x: mx,
                        y: baseline,
                        size,
                        advance: adv,
                        char_start: at,
                        char_end: at,
                        style: st_idx,
                        rtl: false,
                        warp: Affine::IDENTITY,
                    });
                    mx += adv;
                }
            }
        }
        // Right-to-left runs are placed in visual order; trailing spaces take the paragraph's
        // direction (rule L1).
        let line_items = items.get(*s..*e).unwrap_or(&[]);
        let para_level = u8::from(rtl_line);
        let levels: Vec<u8> = line_items.iter().enumerate().map(|(k, it)| if *s + k >= vis_end { para_level } else { it.level }).collect();
        let order = visual_order(&levels);
        // Each gap opens at its visual boundary; trailing spaces widen where they are.
        let after: Vec<bool> = (0..line_items.len()).map(|k| widens(*s + k)).collect();
        let gaps_at = visual_gaps(&levels, &after, vis_end - *s);
        let text_start = out.glyphs.len();
        for (i, &k) in order.iter().enumerate() {
            let Some(it) = line_items.get(k) else { continue };
            if is_line_break(it.ch) {
                continue;
            }
            out.glyphs.extend(glyph_at(&styles, it, pen, baseline));
            pen += it.adv;
            if gaps_at.get(i).copied().unwrap_or(false) {
                pen += justify_extra;
            }
        }
        condense_glyphs(out.glyphs.get_mut(text_start..).unwrap_or(&mut []), letters_x, condense);
        let char_start = items.get(*s).map(|it| it.char_start).unwrap_or_else(|| chars.len());
        let char_end = items.get(e.saturating_sub(1)).map(|it| it.char_end).unwrap_or(char_start).max(char_start);
        out.lines.push(Line {
            glyph_start: gstart,
            glyph_end: out.glyphs.len(),
            char_start,
            char_end,
            top: y,
            height: lh,
            baseline,
            width: width + line_indent - hang_l - hang_r,
            x: 0.0,
            para_end: *para_end,
            break_after: line_break_after(&items, *e),
            rtl: rtl_line,
            splits_word: !para_end
                && e.checked_sub(1).and_then(|k| items.get(k)).zip(items.get(*e)).is_some_and(|(a, b)| policy.splits(&chars, a, b)),
        });
        y += lh;
        para_start_line = *para_end;
    }
    out.width = out.lines.iter().map(|l| l.width).fold(0.0, f64::max);
    finish_layout(
        &mut out,
        LayoutFinish {
            text,
            box_width,
            box_height,
            wrap,
            lines: &lines,
            items: &items,
            styles: &styles,
            faces: &faces,
            first_cap,
            flow_height: y,
            stand_in_saved: followed && stand_in,
            saved_box: stand_in.then(|| saved_box(text, box_width)).flatten(),
        },
    );

    out
}

/// The markers of a text's paragraphs ("" for plain ones). Numbers count the items of one list at
/// one level, restarting after a plain paragraph, a shallower item or the other kind of list,
/// from the first item's start number; levels go 1. a. i., then round again; bullets are • at
/// every level.
pub(crate) fn list_markers(lists: &[ParaList]) -> Vec<String> {
    // "Figma bullets will keep the same styling at all levels of indentation." (Create bulleted
    // and numbered lists)
    const BULLET: &str = "\u{2022}";
    let starts = figcraft_doc::list_item_starts_counting(lists);
    let mut count = [0usize; figcraft_doc::MAX_LIST_INDENT as usize + 1];
    lists
        .iter()
        .zip(starts)
        .map(|(pl, starts)| {
            if pl.list == ListStyle::None {
                count.fill(0);
                return String::new();
            }
            let d = usize::from(pl.indent).min(count.len() - 1);
            for c in count.iter_mut().skip(d + 1) {
                *c = 0;
            }
            let Some(c) = count.get_mut(d) else { return String::new() };
            let first = usize::try_from(pl.start_offset).unwrap_or(usize::MAX).saturating_add(1);
            *c = if starts { first } else { c.saturating_add(1) };
            match (pl.list, d % 3) {
                (ListStyle::Numbered, 1) => format!("{}.", alpha(*c)),
                (ListStyle::Numbered, 2) => format!("{}.", roman(*c)),
                (ListStyle::Numbered, _) => format!("{}.", *c),
                _ => BULLET.to_string(),
            }
        })
        .collect()
}

/// a, b, ... z, aa, ab, ...
fn alpha(mut n: usize) -> String {
    let mut out = Vec::new();
    while n > 0 {
        n -= 1;
        out.push(char::from(b'a' + (n % 26) as u8));
        n /= 26;
    }
    out.iter().rev().collect()
}

/// Lower-case roman numerals (past 3999: the number).
fn roman(mut n: usize) -> String {
    if n == 0 || n > 3999 {
        return n.to_string();
    }
    let mut out = String::new();
    for (v, r) in [
        (1000, "m"),
        (900, "cm"),
        (500, "d"),
        (400, "cd"),
        (100, "c"),
        (90, "xc"),
        (50, "l"),
        (40, "xl"),
        (10, "x"),
        (9, "ix"),
        (5, "v"),
        (4, "iv"),
        (1, "i"),
    ] {
        while n >= v {
            out.push_str(r);
            n -= v;
        }
    }
    out
}

/// The width of one list level's gutter: room for the widest number plus half an em, at least one
/// and a half ems (0 without lists, or plain paragraphs that kept a list level).
fn list_step(lists: &[ParaList], markers: &[String], style: Option<&TextStyle>, face: Option<&Arc<Face>>) -> f64 {
    if lists.iter().all(|l| l.list == ListStyle::None && l.indent == 0) {
        return 0.0;
    }
    let size = style.map(|s| sanitize_size(s.font_size)).unwrap_or(12.0);
    let widest = lists
        .iter()
        .zip(markers)
        .filter(|(l, _)| l.list == ListStyle::Numbered)
        .map(|(_, m)| face.map(|f| marker_advance(f, &no_coords(), m, size)).unwrap_or(size * 0.6 * m.chars().count() as f64))
        .fold(0.0, f64::max);
    (widest + size * 0.5).max(size * 1.5)
}

fn marker_advance(face: &Face, coords: &Coords, s: &str, size: f64) -> f64 {
    let k = size / face.upem;
    s.chars().map(|c| face.advance_at(face.glyph_for(c), coords) * k).sum()
}

/// Where glyphs' outlines cross the band `y0..y1`: one x range per glyph, widened by `gap`.
fn ink_cuts(glyphs: &[Glyph], y0: f64, y1: f64, gap: f64) -> Vec<(f64, f64)> {
    let mut cuts: Vec<(f64, f64)> = Vec::new();
    for g in glyphs {
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        let mut prev: Option<figcraft_geom::Point> = None;
        figcraft_geom::kurbo::flatten(g.path().iter(), 0.25, |el| {
            use figcraft_geom::kurbo::PathEl;
            let p = match el {
                PathEl::MoveTo(p) => {
                    prev = Some(p);
                    return;
                }
                PathEl::LineTo(p) => p,
                _ => return,
            };
            if let Some(a) = prev {
                // The part of segment a-p inside the band.
                let (t0, t1) = if (p.y - a.y).abs() < 1e-12 {
                    if (y0..=y1).contains(&a.y) { (0.0, 1.0) } else { (1.0, 0.0) }
                } else {
                    let (ta, tb) = ((y0 - a.y) / (p.y - a.y), (y1 - a.y) / (p.y - a.y));
                    (ta.min(tb).max(0.0), ta.max(tb).min(1.0))
                };
                if t0 <= t1 {
                    for t in [t0, t1] {
                        let x = a.x + (p.x - a.x) * t;
                        (lo, hi) = (lo.min(x), hi.max(x));
                    }
                }
            }
            prev = Some(p);
        });
        if lo <= hi {
            cuts.push((lo - gap, hi + gap));
        }
    }
    cuts.sort_by(|a, b| a.0.total_cmp(&b.0));
    cuts
}

fn add_ellipsis(out: &mut TextLayout, wrap: Option<f64>) {
    let Some(line) = out.lines.last().cloned() else { return };
    let Some(last) = out.glyphs.get(line.glyph_end.saturating_sub(1)).cloned() else { return };
    let face = last.face.clone();
    let gid = face.glyph_for('…');
    let gid = if gid == 0 { face.glyph_for('.') } else { gid };
    let k = last.size / face.upem;
    let adv = face.advance_at(gid, &last.coords) * k;
    let limit = wrap.unwrap_or(f64::INFINITY);
    // Drop glyphs until the ellipsis fits, then any trailing spaces ("word…", not "word …").
    while out.glyphs.len() > line.glyph_start && out.glyphs.last().is_some_and(|g| g.x + g.advance + adv > limit) {
        out.glyphs.pop();
    }
    while out.glyphs.len() > line.glyph_start && out.glyphs.last().is_some_and(|g| g.char_end > g.char_start && g.gid == g.face.glyph_for(' ')) {
        out.glyphs.pop();
    }
    let x = out.glyphs.last().filter(|_| out.glyphs.len() > line.glyph_start).map(|g| g.x + g.advance).unwrap_or(0.0);
    out.glyphs.push(Glyph {
        face,
        coords: last.coords.clone(),
        gid,
        x,
        y: line.baseline,
        size: last.size,
        advance: adv,
        char_start: last.char_end,
        char_end: last.char_end,
        style: last.style,
        rtl: false,
        warp: Affine::IDENTITY,
    });
    if let Some(l) = out.lines.last_mut() {
        l.glyph_end = out.glyphs.len();
        l.width = x + adv;
    }
}

fn sanitize_size(s: f64) -> f64 {
    if s.is_finite() { s.clamp(figcraft_doc::MIN_DRAWN_SIZE, figcraft_doc::MAX_DRAWN_SIZE) } else { 12.0 }
}

/// A character drawn as a colour emoji by default: flags and the pictograph blocks.
/// shortcut: the older symbols (U+2600–U+27BF) keep their text look even before U+FE0F; read the
/// emoji presentation data if they should turn colour too.
fn is_emoji(c: char) -> bool {
    matches!(c, '\u{1F1E6}'..='\u{1F1FF}' | '\u{1F300}'..='\u{1FAFF}')
}

/// The lower case of the capital sigma at `i`: the final form ς or σ, chosen from the letters
/// around it in the whole text (as lower-casing the whole string would), not from the lone char.
fn lower_sigma(chars: &[char], i: usize) -> char {
    // Enough context to step over any realistic run of combining marks next to the sigma.
    const CONTEXT: usize = 32;
    let before: String = chars.get(i.saturating_sub(CONTEXT)..i).unwrap_or(&[]).iter().collect();
    let after: String = chars.iter().skip(i + 1).take(CONTEXT).collect();
    let lower = format!("{before}\u{3A3}{after}").to_lowercase();
    // Only the sigma's lower case depends on context, so the text before it keeps its length.
    lower.get(before.to_lowercase().len()..).and_then(|s| s.chars().next()).unwrap_or('σ')
}

/// One run of chars shaped with a single face and style.
struct Segment<'a> {
    start: usize,
    end: usize,
    style: &'a TextStyle,
    size: f64,
    spacing: f64,
    st_idx: usize,
    /// Bidi level (odd: shaped right to left).
    level: u8,
}

/// Synthesised small caps: lower-case letters drawn as capitals at this fraction of the size.
const SMALL_CAP_SCALE: f64 = 0.72;

/// Shape `seg` into `items`. Its soft hyphens are kept from the shaper, so the letters round one
/// kern and join as without it, and become items of their own that draw nothing; `soft_hyphens`
/// tells which of them a line may end at ([`crate::breaks::soft_hyphens`]).
fn shape_segment(chars: &[char], seg: &Segment, face: &Arc<Face>, features: &[Feature], soft_hyphens: &[bool], items: &mut Vec<Item>) {
    let (start, end, style) = (seg.start, seg.end, seg.style);
    let k = seg.size / face.upem;
    let small_caps = style.case == TextCase::SmallCaps;
    let native_smcp = small_caps && face.has_feature(b"smcp");
    // Map each source char through the case (title case looks at the char before the segment, so
    // a word split across styled runs is capitalised once) and remember synthesised small caps.
    let mut mapped: Vec<(char, usize, bool)> = Vec::with_capacity(end.saturating_sub(start));
    // A segment of soft hyphens alone maps nothing: looking back from each of a long run of them
    // would be quadratic.
    let blank = chars.get(start..end).unwrap_or(&[]).iter().all(|c| *c == SOFT_HYPHEN);
    let (mut prev, mut before) = if blank { (None, None) } else { crate::breaks::chars_before(chars, start) };
    for (i, c) in chars.get(start..end).unwrap_or(&[]).iter().enumerate() {
        let src = start + i;
        if *c == SOFT_HYPHEN {
            continue;
        }
        if small_caps && !native_smcp && c.is_lowercase() {
            for u in c.to_uppercase() {
                mapped.push((u, src, true));
            }
        } else if style.case == TextCase::Lower && *c == 'Σ' {
            mapped.push((lower_sigma(chars, src), src, false));
        } else {
            let mut buf = [0u8; 4];
            for u in style.case.apply_between(c.encode_utf8(&mut buf), before, prev).chars() {
                mapped.push((u, src, false));
            }
        }
        before = prev;
        prev = Some(*c);
    }
    let mut small = vec![false; end.saturating_sub(start)];
    for (_, src, sm) in &mapped {
        if *sm && let Some(f) = small.get_mut(src - start) {
            *f = true;
        }
    }
    let small_at = |src: usize| src.checked_sub(start).and_then(|i| small.get(i)).copied().unwrap_or(false);
    let mut feats: Vec<Feature> = features.to_vec();
    // These chars' own position wins over the layer's `sups` / `subs` (#2338).
    let run_script = match style.position {
        TextPosition::None => None,
        TextPosition::Superscript => Some(b"sups"),
        TextPosition::Subscript => Some(b"subs"),
    };
    if let Some(tag) = run_script {
        feats.retain(|f| f.tag != Tag::new(b"sups") && f.tag != Tag::new(b"subs"));
        feats.push(Feature::new(Tag::new(tag), 1, ..));
    }
    if native_smcp {
        feats.push(Feature::new(Tag::new(b"smcp"), 1, ..));
    }
    // Variable fonts: the axis values the style asks for (named instance, implied weight, custom).
    let values = face.axis_values(style);
    let coords = face.coords(&values);
    let shape = |feats: &[Feature]| -> Vec<(u32, u32, i32, i32, i32)> {
        let mut raw = Vec::new();
        if let Some(hb) = face.hb() {
            let instance = (!coords.is_empty()).then(|| {
                let vars = face
                    .axes
                    .iter()
                    .zip(&values)
                    .filter_map(|(a, v)| <[u8; 4]>::try_from(a.tag.as_bytes()).ok().map(|t| Variation { tag: Tag::new(&t), value: *v as f32 }));
                ShaperInstance::from_variations(&hb, vars)
            });
            let shaper = face.shaper.shaper(&hb).instance(instance.as_ref()).build();
            let mut buf = UnicodeBuffer::new();
            for (u, src, _) in &mapped {
                buf.add(*u, *src as u32);
            }
            let rtl = seg.level % 2 == 1;
            buf.set_direction(if rtl { Direction::RightToLeft } else { Direction::LeftToRight });
            buf.guess_segment_properties();
            let gb = shaper.shape(buf, ShapeOptions::new().features(feats));
            for (info, pos) in gb.glyph_infos().iter().zip(gb.glyph_positions()) {
                raw.push((info.glyph_id, info.cluster, pos.x_advance, pos.x_offset, pos.y_offset));
            }
            // Right-to-left glyphs come out in visual order; items are kept in logical order
            // (lines put runs back in visual order).
            if rtl {
                raw.reverse();
            }
        } else {
            for (u, src, _) in &mapped {
                let gid = face.glyph_for(*u);
                raw.push((gid, *src as u32, face.advance_at(gid, &coords) as i32, 0, 0));
            }
        }
        raw
    };
    // Cluster end: the next larger cluster value, else the segment end, without the soft hyphens
    // before it. A glyph in the same cluster as the next one shares its end, so many glyphs of one
    // cluster aren't rescanned.
    let cluster_ends = |raw: &[(u32, u32, i32, i32, i32)]| -> Vec<usize> {
        let mut cends = vec![0usize; raw.len()];
        for gi in (0..raw.len()).rev() {
            let Some(&(_, cl, ..)) = raw.get(gi) else { continue };
            let cl = cl as usize;
            let shared = raw.get(gi + 1).filter(|r| r.1 as usize == cl).and_then(|_| cends.get(gi + 1).copied());
            let cend = shared.unwrap_or_else(|| {
                let next = raw.iter().skip(gi + 1).map(|r| r.1 as usize).find(|c| *c > cl).unwrap_or(end).max(cl + 1);
                (cl + 1..next).rev().find(|&k| chars.get(k).is_some_and(|c| *c != SOFT_HYPHEN)).map_or(cl + 1, |k| k + 1)
            });
            if let Some(slot) = cends.get_mut(gi) {
                *slot = cend;
            }
        }
        cends
    };
    let mut raw = if mapped.is_empty() { Vec::new() } else { shape(&feats) };
    // A ligature over a soft hyphen ("fl" in "Auf|lage") could not break there: its letters are
    // shaped apart.
    if chars.get(start..end).unwrap_or(&[]).contains(&SOFT_HYPHEN) {
        let over = |r: &(usize, usize)| chars.get(r.0..r.1).unwrap_or(&[]).contains(&SOFT_HYPHEN);
        let mut joined: Vec<(usize, usize)> = raw.iter().map(|r| r.1 as usize).zip(cluster_ends(&raw)).collect();
        joined.dedup();
        joined.retain(over);
        // Each range costs a pass over the text: many of them share one.
        if let (true, Some(&(first, _)), Some(&(_, last))) = (joined.len() > 64, joined.first(), joined.last()) {
            joined = vec![(first, last)];
        }
        if !joined.is_empty() {
            for (from, to) in joined {
                feats.extend([b"liga", b"clig", b"dlig", b"hlig"].map(|tag| Feature::new(Tag::new(tag), 0, from..to)));
            }
            raw = shape(&feats);
        }
    }
    // Superscript or subscript (`sups` / `subs` on the node): the face's own glyphs where it has
    // the feature and every letter or digit here got one; otherwise synthesised from the standard
    // glyphs, shrunk and shifted ("Figma draws a synthesized version by using the font's standard
    // version of the character, shrinking it, and positioning it accordingly"; a run mixing
    // available and unavailable glyphs is synthesised whole, "for consistency").
    let script = [(b"sups", true), (b"subs", false)].into_iter().find(|(tag, _)| feats.iter().any(|f| f.tag == Tag::new(tag) && f.value != 0));
    // The glyph a cluster's character has on its own, after the case mapping shaping saw.
    let plain_gid = |cl: usize| mapped.iter().find(|(_, src, _)| *src == cl).map(|(u, _, _)| face.glyph_for(*u));
    let unchanged = |raw: &[(u32, u32, i32, i32, i32)]| {
        raw.iter().any(|&(gid, cl, ..)| {
            let cl = cl as usize;
            chars.get(cl).is_some_and(|c| c.is_alphanumeric()) && plain_gid(cl) == Some(gid)
        })
    };
    let synth = script.filter(|(tag, _)| !face.has_feature(tag) || unchanged(&raw));
    if let Some((tag, _)) = synth
        && face.has_feature(tag)
    {
        let plain: Vec<Feature> = feats.iter().filter(|f| f.tag != Tag::new(tag)).cloned().collect();
        raw = shape(&plain);
    }
    let (script_scale, script_shift) = synth.map_or((1.0, 0.0), |(_, up)| if up { face.superscript } else { face.subscript });
    let n = raw.len();
    let cends = cluster_ends(&raw);
    // The soft hyphens from char `at` on, up to the next other char.
    let hyphen = hyphen_gid(face).map(|gid| (gid, on_grid(face.advance_at(gid, &coords), face.upem) * seg.size * script_scale));
    let push_soft_hyphens = |items: &mut Vec<Item>, at: usize| {
        for c in (at..end).take_while(|&c| chars.get(c) == Some(&SOFT_HYPHEN)) {
            items.push(Item {
                face: face.clone(),
                coords: coords.clone(),
                scale: script_scale,
                gid: 0,
                adv: 0.0,
                spacing: 0.0,
                dx: 0.0,
                dy: script_shift * k,
                char_start: c,
                char_end: c + 1,
                style: seg.st_idx,
                ch: SOFT_HYPHEN,
                level: seg.level,
                hyphen: hyphen.filter(|_| soft_hyphens.get(c).copied().unwrap_or(false)),
            });
        }
    };
    push_soft_hyphens(items, start);
    for gi in 0..n {
        let Some(&(gid, cl, xa, xo, yo)) = raw.get(gi) else { continue };
        let cl = cl as usize;
        let cend = cends.get(gi).copied().unwrap_or(cl + 1);
        let last_in_cluster = raw.get(gi + 1).is_none_or(|r| r.1 as usize != cl);
        let ch = chars.get(cl).copied().unwrap_or(' ');
        let scale = if small_at(cl) { SMALL_CAP_SCALE } else { 1.0 } * script_scale;
        let letters = || chars.get(cl..cend).unwrap_or(&[]).iter().filter(|c| **c != SOFT_HYPHEN).count();
        let spacing = if last_in_cluster { seg.spacing * letters() as f64 } else { 0.0 };
        // The glyph's own advance and what shaping added to it (kerning) each land on the grid.
        let own = face.advance_at(gid, &coords);
        let adv = (on_grid(own, face.upem) + on_grid(f64::from(xa) - own, face.upem)) * seg.size * scale + spacing;
        items.push(Item {
            face: face.clone(),
            coords: coords.clone(),
            scale,
            gid,
            adv,
            spacing,
            dx: f64::from(xo) * k * scale,
            dy: f64::from(yo) * k * scale + script_shift * k,
            char_start: cl,
            char_end: cend,
            style: seg.st_idx,
            ch,
            level: seg.level,
            hyphen: None,
        });
        if last_in_cluster {
            push_soft_hyphens(items, cend);
        }
    }
}

#[cfg(test)]
thread_local! {
    pub(super) static CARET_POSITIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(super) static CARET_EDGES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl TextLayout {
    /// A box (layout coordinates) holding everything the text paints: each glyph's advance box,
    /// grown by half its size for ascenders, descenders and overhangs, plus decorations. None when
    /// nothing is laid out.
    pub fn ink_bounds(&self) -> Option<Rect> {
        let lines = self.lines.iter().map(|l| (l, self.glyphs.get(l.glyph_start..l.glyph_end).unwrap_or(&[])));
        let glyphs = lines.flat_map(|(l, gs)| {
            gs.iter().map(move |g| {
                let pad = g.size.abs() * 0.5;
                let r = Rect::new(g.x.min(g.x + g.advance) - pad, l.top - pad, g.x.max(g.x + g.advance) + pad, l.top + l.height + pad);
                // Off a path a warp only condenses a glyph whose advance and line are already
                // condensed with it: the box holds it as is.
                if self.on_path.is_some() { figcraft_geom::transform_rect_bbox(g.warp, r) } else { r }
            })
        });
        glyphs.chain(self.decorations.iter().map(|d| d.rect)).filter(|r| r.x0.is_finite() && r.y1.is_finite()).reduce(|a, b| a.union(b))
    }

    /// The caret position (x, line index) before char `index`.
    pub fn caret(&self, index: usize) -> (f64, usize) {
        for (li, line) in self.lines.iter().enumerate() {
            let last_line = li + 1 == self.lines.len();
            // A caret at a line's end belongs to the next line, whether the line wraps or ends with a
            // line break (before the break it is still on this line: past its glyphs).
            let in_line = index >= line.char_start && (index < line.char_end || (last_line && index <= line.char_end));
            if !in_line {
                continue;
            }
            let gl = self.glyphs.get(line.glyph_start..line.glyph_end).unwrap_or(&[]);
            for g in gl {
                if g.char_end == g.char_start {
                    continue;
                }
                if index >= g.char_start && index < g.char_end {
                    let frac = (index - g.char_start) as f64 / (g.char_end - g.char_start) as f64;
                    let frac = if g.rtl { 1.0 - frac } else { frac };
                    return (g.x + g.advance * frac, li);
                }
            }
            // A soft hyphen draws nothing: the caret before it is the one before the next char.
            let next = gl.iter().filter(|g| g.char_end > g.char_start && g.char_start > index).min_by_key(|g| g.char_start);
            return (next.map_or_else(|| self.line_end_x(line), |g| if g.rtl { g.x + g.advance } else { g.x }), li);
        }
        let li = self.lines.len().saturating_sub(1);
        (self.lines.last().map(|l| self.line_end_x(l)).unwrap_or(0.0), li)
    }

    /// The caret one step left or right of `index` on screen, for lines with right-to-left runs
    /// (None on plain left-to-right lines: there a step is one char). At the line's edge it moves
    /// on logically, to the neighbouring line.
    pub fn visual_step(&self, index: usize, right: bool) -> Option<usize> {
        let (x, li) = self.caret(index);
        let line = self.lines.get(li)?;
        let gl = self.glyphs.get(line.glyph_start..line.glyph_end)?;
        if !line.rtl && !gl.iter().any(|g| g.rtl) {
            return None;
        }
        // The caret can't sit after a line's break on its own line.
        let end = if line.break_after && li + 1 < self.lines.len() { line.char_end.saturating_sub(1) } else { line.char_end };
        // Each position's caret x, from one pass over the line's glyphs (what `caret` finds for it:
        // the first glyph holding it); a position that is the end of a line that goes on belongs
        // to the next line, so `caret` answers for it.
        let from = line.char_start;
        let last_line = li + 1 == self.lines.len();
        let mut at: Vec<Option<f64>> = vec![None; end.max(from) - from + 1];
        // Combining marks can all share one large cluster. Visit each position only
        // for the first glyph covering it, including when clusters partially overlap.
        let mut pending: std::collections::BTreeSet<usize> = (from..from + at.len()).collect();
        // A break can split a cluster. As in caret(), the earliest line that
        // contains a character owns it, even if the next line repeats its glyph.
        for owner in self.lines.iter().take(li + 1) {
            if owner.char_end <= from || owner.char_start > end {
                continue;
            }
            let glyphs = self.glyphs.get(owner.glyph_start..owner.glyph_end).unwrap_or(&[]);
            for g in glyphs.iter().filter(|g| g.char_end > g.char_start) {
                let stop = g.char_end.min(owner.char_end);
                while let Some(i) = pending.range(g.char_start.max(owner.char_start)..).next().copied().filter(|i| *i < stop) {
                    #[cfg(test)]
                    CARET_POSITIONS.set(CARET_POSITIONS.get() + 1);
                    pending.remove(&i);
                    if let Some(slot) = at.get_mut(i - from) {
                        let frac = (i - g.char_start) as f64 / (g.char_end - g.char_start) as f64;
                        let frac = if g.rtl { 1.0 - frac } else { frac };
                        *slot = Some(g.x + g.advance * frac);
                    }
                }
            }
            self.fill_caret_gaps(owner, glyphs, &mut pending, &mut at, from);
        }
        let line_end = self.line_end_x(line);
        let next = (from..=end.max(from))
            .filter(|i| *i != index)
            .map(|i| {
                let cx = if i >= line.char_end && !last_line { self.caret(i).0 } else { at.get(i - from).copied().flatten().unwrap_or(line_end) };
                (i, cx)
            })
            .filter(|(_, cx)| if right { *cx > x + 0.01 } else { *cx < x - 0.01 })
            .min_by(|a, b| (a.1 - x).abs().total_cmp(&(b.1 - x).abs()).then(a.0.cmp(&b.0)))
            .map(|(i, _)| i);
        // At the edge: on to the next line in reading order.
        Some(next.unwrap_or(if right != line.rtl { index + 1 } else { index.saturating_sub(1) }))
    }

    /// A gap such as a hidden soft hyphen uses the next logical glyph's leading edge, or the
    /// line's trailing edge when there is none. Visit gaps and glyph starts in order, keeping
    /// the first glyph at each start as `caret` does, rather than scanning all glyphs per gap.
    fn fill_caret_gaps(&self, owner: &Line, glyphs: &[Glyph], pending: &mut std::collections::BTreeSet<usize>, at: &mut [Option<f64>], from: usize) {
        if owner.char_start >= owner.char_end || pending.range(owner.char_start..owner.char_end).next().is_none() {
            return;
        }
        let mut logical: Vec<_> = glyphs.iter().filter(|g| g.char_end > g.char_start).collect();
        logical.sort_by_key(|g| g.char_start);
        let mut starts = logical.into_iter().peekable();
        let mut edge = None;
        while let Some(i) = pending.range(owner.char_start..owner.char_end).next().copied() {
            pending.remove(&i);
            while starts.peek().is_some_and(|g| g.char_start <= i) {
                starts.next();
            }
            at[i - from] = Some(
                starts.peek().map_or_else(|| *edge.get_or_insert_with(|| self.line_end_x(owner)), |g| if g.rtl { g.x + g.advance } else { g.x }),
            );
        }
    }

    /// Left edge of a left-to-right line's first char (its end when it has none).
    fn line_start_x(&self, line: &Line) -> f64 {
        let gl = self.glyphs.get(line.glyph_start..line.glyph_end).unwrap_or(&[]);
        gl.iter().find(|g| g.char_end > g.char_start).map_or_else(|| self.line_end_x(line), |g| g.x)
    }

    /// Where a line's text ends: its right edge, or its left edge for a right-to-left paragraph.
    fn line_end_x(&self, line: &Line) -> f64 {
        #[cfg(test)]
        CARET_EDGES.set(CARET_EDGES.get() + 1);
        let glyphs = self.glyphs.get(line.glyph_start..line.glyph_end).unwrap_or(&[]).iter().filter(|g| g.char_end > g.char_start);
        if line.rtl {
            glyphs.map(|g| g.x).fold(f64::INFINITY, f64::min).min(line.x + line.width)
        } else {
            glyphs.map(|g| g.x + g.advance).fold(line.x, f64::max)
        }
    }

    /// Whether char `k` is the last of `line` and has a glyph there: a soft hyphen that shows its hyphen.
    fn ends_drawn(&self, line: &Line, k: usize) -> bool {
        k + 1 == line.char_end && self.glyphs.get(line.glyph_start..line.glyph_end).unwrap_or(&[]).iter().any(|g| g.char_start == k && g.char_end > k)
    }

    /// Whether the soft hyphen at char `k` shows a hyphen (a line breaks at it).
    pub(crate) fn shows_hyphen(&self, k: usize) -> bool {
        let line = self.lines.partition_point(|l| l.char_end <= k);
        self.lines.get(line).is_some_and(|l| self.ends_drawn(l, k))
    }

    /// The chars of `range` on `line` as drawn: a soft hyphen is left out, or a hyphen where the line
    /// breaks at it (`chars`: the laid-out text).
    pub fn drawn_text(&self, line: &Line, chars: &[char], range: std::ops::Range<usize>) -> String {
        let drawn = |(k, &c): (usize, &char)| if c != SOFT_HYPHEN { Some(c) } else { self.ends_drawn(line, k).then_some('-') };
        (range.start..).zip(chars.get(range).unwrap_or(&[])).filter_map(drawn).collect()
    }

    /// The words of the laid-out text `chars` that a line breaks in the middle, where neither a space
    /// nor a hyphen allows it ([`Line::splits_word`]), in reading order.
    pub fn split_words(&self, chars: &[char]) -> Vec<std::ops::Range<usize>> {
        let mut words: Vec<std::ops::Range<usize>> = Vec::new();
        for at in self.lines.iter().filter(|l| l.splits_word).map(|l| l.char_end) {
            // A word broken over many lines is one word (and is looked up once).
            if words.last().is_none_or(|w| at >= w.end) {
                words.push(crate::breaks::word_around(chars, at));
            }
        }
        words
    }

    /// Layout point `(x, y)` where it shows: moved onto the path for text on a path.
    pub fn warp_point(&self, x: f64, y: f64) -> figcraft_geom::Point {
        let p = figcraft_geom::Point::new(x, y);
        let Some(on) = &self.on_path else { return p };
        let baseline = self.lines.iter().find(|l| y <= l.top + l.height).or(self.lines.last()).map_or(y, |l| l.baseline);
        on.frame(x, baseline).map_or(p, |f| f * p)
    }

    /// Text on a path: the char nearest to where `(x, y)` shows, by the glyph it falls nearest to.
    fn hit_on_path(&self, x: f64, y: f64) -> usize {
        let p = figcraft_geom::Point::new(x, y);
        let near = self.glyphs.iter().filter(|g| g.char_end > g.char_start && g.warp.determinant().abs() > 1e-12).map(|g| {
            let q = g.warp.inverse() * p;
            let mid = g.x + g.advance / 2.0;
            ((q - figcraft_geom::Point::new(mid, g.y - g.size / 3.0)).hypot(), if q.x < mid { g.char_start } else { g.char_end })
        });
        near.min_by(|a, b| a.0.total_cmp(&b.0)).map_or(0, |(_, i)| i)
    }

    /// The char index nearest to `(x, y)` (layout coordinates).
    pub fn hit(&self, x: f64, y: f64) -> usize {
        if self.on_path.is_some() {
            return self.hit_on_path(x, y);
        }
        let Some((li, line)) =
            self.lines.iter().enumerate().find(|(_, l)| y < l.top + l.height).or_else(|| self.lines.iter().enumerate().next_back())
        else {
            return 0;
        };
        let gl = self.glyphs.get(line.glyph_start..line.glyph_end).unwrap_or(&[]);
        for g in gl {
            if g.char_end <= g.char_start {
                continue;
            }
            if x < g.x + g.advance / 2.0 {
                // A right-to-left glyph's left half is after it.
                return if g.rtl { g.char_end } else { g.char_start };
            }
        }
        let last_line = li + 1 == self.lines.len();
        let end = if line.break_after && !last_line { line.char_end.saturating_sub(1).max(line.char_start) } else { line.char_end };
        // Right of a right-to-left line is its start.
        if line.rtl { line.char_start } else { end }
    }

    /// Selection rectangles for chars `start..end`.
    pub fn selection_rects(&self, start: usize, end: usize) -> Vec<Rect> {
        let (a, b) = (start.min(end), start.max(end));
        let mut out = Vec::new();
        for (li, line) in self.lines.iter().enumerate() {
            let last = li + 1 == self.lines.len();
            // The empty line after a trailing break has no chars, but a selection reaching the
            // end of the text covers it: it shows a paragraph-break mark at the line's start.
            let trailing_empty = last && a < b && b >= line.char_start && line.char_start == line.char_end;
            if (b <= line.char_start && !trailing_empty) || a > line.char_end || (a == line.char_end && !last) {
                continue;
            }
            if trailing_empty {
                let x = self.line_end_x(line);
                out.push(Rect::new(x, line.top, x + 4.0, line.top + line.height));
                continue;
            }
            let gl = self.glyphs.get(line.glyph_start..line.glyph_end).unwrap_or(&[]);
            if line.rtl || gl.iter().any(|g| g.rtl) {
                out.extend(Self::mixed_selection(gl, a, b, line));
                continue;
            }
            // From the line's own start.
            let x0 = if a <= line.char_start { self.line_start_x(line) } else { self.caret(a).0 };
            let x1 = if b >= line.char_end {
                // The last line has no paragraph break to show, so it ends at its glyphs.
                self.line_end_x(line) + if line.break_after && !last && b > line.char_end.saturating_sub(1) { 4.0 } else { 0.0 }
            } else {
                self.caret(b).0
            };
            out.push(Rect::new(x0, line.top, x1.max(x0 + 1.0), line.top + line.height));
        }
        out
    }

    /// Selection rectangles on a line with right-to-left runs: the selected part of each glyph
    /// (they're in visual order), merged where they touch.
    fn mixed_selection(gl: &[Glyph], a: usize, b: usize, line: &Line) -> Vec<Rect> {
        let mut spans: Vec<(f64, f64)> = Vec::new();
        for g in gl.iter().filter(|g| g.char_end > g.char_start) {
            let (ga, gb) = (g.char_start.max(a), g.char_end.min(b));
            if ga >= gb {
                continue;
            }
            let n = (g.char_end - g.char_start) as f64;
            let (f0, f1) = ((ga - g.char_start) as f64 / n, (gb - g.char_start) as f64 / n);
            let (x0, x1) =
                if g.rtl { (g.x + g.advance * (1.0 - f1), g.x + g.advance * (1.0 - f0)) } else { (g.x + g.advance * f0, g.x + g.advance * f1) };
            match spans.last_mut() {
                Some(last) if (x0 - last.1).abs() < 0.5 => last.1 = last.1.max(x1),
                _ => spans.push((x0, x1)),
            }
        }
        spans.into_iter().map(|(x0, x1)| Rect::new(x0, line.top, x1.max(x0 + 1.0), line.top + line.height)).collect()
    }

    /// All glyph outlines as one path (for outline/flatten and boolean ops).
    pub fn to_path(&self) -> BezPath {
        let mut p = BezPath::new();
        for g in &self.glyphs {
            p.extend(g.path());
        }
        for d in &self.decorations {
            p.extend(d.path());
        }
        p
    }
}
