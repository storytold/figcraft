//! Text node data: characters plus a base style and styled runs.

use std::ops::Range;

use figcraft_color::{Color, Paint};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "unit", content = "value", rename_all = "camelCase")]
#[derive(Default)]
pub enum LineHeight {
    #[default]
    Auto,
    Pixels(f64),
    Percent(f64),
}

impl LineHeight {
    /// Resolved line height in px for `font_size` (`auto` uses the font's natural ratio).
    pub fn resolve(self, font_size: f64, natural_ratio: f64) -> f64 {
        match self {
            LineHeight::Auto => font_size * natural_ratio,
            LineHeight::Pixels(v) => v.max(0.0),
            LineHeight::Percent(p) => font_size * p.max(0.0) / 100.0,
        }
    }
    pub fn label(self) -> String {
        match self {
            LineHeight::Auto => "Auto".into(),
            LineHeight::Pixels(v) => trim_num(v),
            LineHeight::Percent(p) => format!("{}%", trim_num(p)),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "unit", content = "value", rename_all = "camelCase")]
pub enum LetterSpacing {
    Pixels(f64),
    Percent(f64),
}

impl Default for LetterSpacing {
    fn default() -> Self {
        LetterSpacing::Percent(0.0)
    }
}

impl LetterSpacing {
    pub fn resolve(self, font_size: f64) -> f64 {
        match self {
            LetterSpacing::Pixels(v) => v,
            LetterSpacing::Percent(p) => font_size * p / 100.0,
        }
    }
    pub fn label(self) -> String {
        match self {
            LetterSpacing::Pixels(v) => trim_num(v),
            LetterSpacing::Percent(p) => format!("{}%", trim_num(p)),
        }
    }
}

pub fn trim_num(v: f64) -> String {
    if v.abs() >= 9.0e18 {
        return format!("{v}");
    }
    let r = (v * 100.0).round() / 100.0;
    if r.fract().abs() < 1e-9 { format!("{}", r as i64) } else { format!("{r}") }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum TextDecoration {
    #[default]
    None,
    Underline,
    Strikethrough,
}

/// How an underline or strikethrough is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum DecorationStyle {
    #[default]
    Solid,
    Dotted,
    Wavy,
}

/// A decoration length: `Auto` (the font's own value), pixels, or a percentage of the font size.
pub type DecorationLength = LineHeight;

/// How a decoration line looks; the default is the font's own solid line in the text's colour.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct DecorationLook {
    pub style: DecorationStyle,
    pub thickness: DecorationLength,
    /// Underlines: from the baseline down to the line's top edge (negative: above the baseline).
    pub offset: DecorationLength,
    /// Underlines break where descenders cross them.
    pub skip_ink: bool,
    /// The line's own colour (None: the text's fills).
    pub color: Option<Color>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum TextCase {
    #[default]
    Original,
    Upper,
    Lower,
    Title,
    SmallCaps,
}

/// Where characters sit on the line: superscript (smaller and raised) or subscript (smaller and
/// lowered), drawn with the font's `sups` / `subs` glyphs or synthesised without them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum TextPosition {
    #[default]
    None,
    Superscript,
    Subscript,
}

impl TextCase {
    pub fn apply(self, s: &str) -> String {
        self.apply_after(s, None)
    }

    /// Apply the case to `s`, which follows `prev` in the text (so title case only capitalises
    /// the first letter of each word even when a word spans several styled runs). An apostrophe
    /// as `prev` is taken to continue a word.
    pub fn apply_after(self, s: &str, prev: Option<char>) -> String {
        self.apply_impl(s, prev, prev.is_some_and(is_word_char))
    }

    /// Like [`apply_after`](Self::apply_after), also given the char `before` `prev`: an apostrophe
    /// only continues a word when a letter or digit precedes it.
    pub fn apply_between(self, s: &str, before: Option<char>, prev: Option<char>) -> String {
        // A soft hyphen is inside its word: the char before it counts.
        let (before, prev) = if prev == Some(SOFT_HYPHEN) { (None, before) } else { (before, prev) };
        let continues = prev.is_some_and(|c| is_word_char(c) && (c.is_alphanumeric() || before.is_some_and(char::is_alphanumeric)));
        self.apply_impl(s, prev, continues)
    }

    /// `in_word` says whether `prev` continues a word (rather than a new word starting here).
    fn apply_impl(self, s: &str, prev: Option<char>, in_word: bool) -> String {
        match self {
            TextCase::Original | TextCase::SmallCaps => s.to_string(),
            TextCase::Upper => s.to_uppercase(),
            TextCase::Lower => s.to_lowercase(),
            TextCase::Title => {
                let mut out = String::with_capacity(s.len());
                let mut start = !in_word;
                let mut last = prev;
                for ch in s.chars() {
                    if ch == SOFT_HYPHEN {
                        out.push(ch);
                        continue;
                    }
                    if start && ch.is_alphanumeric() {
                        out.extend(ch.to_uppercase());
                        start = false;
                    } else {
                        out.push(ch);
                        // An apostrophe only continues a word right after a letter or digit.
                        let opening_apostrophe =
                            matches!(ch, '\'' | '\u{2019}') && !last.is_some_and(|c| c.is_alphanumeric() || is_combining_mark(c));
                        // A combining mark attaches to the char before it and never changes word state.
                        if !is_combining_mark(ch) {
                            start = !is_word_char(ch) || opening_apostrophe;
                        }
                    }
                    last = Some(ch);
                }
                out
            }
        }
    }

    /// Whether the char at a position preceded by `prev` starts a word (for title case).
    pub fn starts_word(prev: Option<char>) -> bool {
        prev.is_none_or(|c| !is_word_char(c))
    }
}

/// The soft hyphen, which marks where a word may break and draws nothing inside it.
const SOFT_HYPHEN: char = '\u{AD}';

/// Letters, digits, combining marks and apostrophes continue a word (so "don't" stays "Don't"
/// and decomposed accents stay inside their word).
fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || is_combining_mark(c) || matches!(c, '\'' | '\u{2019}')
}

/// Combining marks such as the U+0301 accent in decomposed text: non-alphanumeric chars that
/// extend the grapheme of the char before them.
fn is_combining_mark(c: char) -> bool {
    use unicode_segmentation::UnicodeSegmentation;
    if c.is_ascii() || c.is_alphanumeric() {
        return false;
    }
    let mut buf = [0u8; 8];
    buf[0] = b'a';
    let end = 1 + c.encode_utf8(&mut buf[1..]).len();
    std::str::from_utf8(&buf[..end]).is_ok_and(|s| s.graphemes(true).count() == 1)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum TextAlignH {
    #[default]
    Left,
    Center,
    Right,
    Justified,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum TextAlignV {
    #[default]
    Top,
    Middle,
    Bottom,
}

/// Whether Korean text wraps word by word instead of between Hangul syllables.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum WordBreak {
    #[default]
    Normal,
    #[serde(alias = "keep-all")]
    KeepAll,
}

/// How a text box resizes as its content changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum TextAutoResize {
    /// Auto width: one line per paragraph, box grows both ways.
    #[default]
    WidthAndHeight,
    /// Fixed width, height grows.
    Height,
    /// Fixed size.
    None,
    /// Fixed size, truncate with an ellipsis.
    Truncate,
}

/// Vertical trim: what bounds a text box vertically.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum LeadingTrim {
    /// The full line height of the first and last lines.
    #[default]
    None,
    /// From the first line's cap height to the last line's baseline.
    CapHeight,
}

/// Where lines break when text wraps to more than one line ("Wrap style controls where lines
/// break when text wraps to more than one line", Explore text properties).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum WrapStyle {
    /// "Figma fits as many words as possible on each line before wrapping to the next."
    #[default]
    Auto,
    /// "Figma distributes text as evenly as possible across every line, so each line is close to
    /// the same length."
    Balance,
    /// "Figma keeps each line full, but adjusts the last four lines to avoid an orphan -- a single
    /// word stranded alone on the last line."
    Pretty,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum ListStyle {
    #[default]
    None,
    Bulleted,
    Numbered,
}

/// A paragraph's base direction: by its letters, or forced ("controls are available to override
/// text direction per paragraph", Add right-to-left text).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum TextDirection {
    /// The first letter with a direction decides (Unicode rules P2 and P3).
    #[default]
    Auto,
    /// Left to right, whatever the letters.
    Ltr,
    /// Right to left, whatever the letters.
    Rtl,
}

/// Deepest list nesting (levels 0..=MAX_LIST_INDENT).
pub const MAX_LIST_INDENT: u8 = 8;

/// For each paragraph, whether it is an item where a list starts counting. Numbers count the items
/// of one list at one level and restart after a plain paragraph, a shallower item or the other
/// kind of list; the first item of such a run starts counting (and takes its own start number).
/// The layout numbers by this rule.
pub fn list_item_starts_counting(lists: &[ParaList]) -> Vec<bool> {
    let mut run = [ListStyle::None; MAX_LIST_INDENT as usize + 1];
    lists
        .iter()
        .map(|pl| {
            if pl.list == ListStyle::None {
                run.fill(ListStyle::None);
                return false;
            }
            let d = usize::from(pl.indent).min(run.len() - 1);
            for c in run.iter_mut().skip(d + 1) {
                *c = ListStyle::None;
            }
            let Some(c) = run.get_mut(d) else { return false };
            let starts = *c != pl.list;
            *c = pl.list;
            starts
        })
        .collect()
}

/// One paragraph's list settings and base direction.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ParaList {
    pub list: ListStyle,
    /// Nesting level (0 = outermost). A plain paragraph is 0, except one that left its list by
    /// Backspace or Delete at its start ([`TextData::unlist_keeping_levels`]): it keeps the level
    /// it had and starts where that level's item text does ("delete the counter, but keep the
    /// same level of indentation").
    pub indent: u8,
    /// A numbered list that starts counting at this paragraph counts from `start_offset + 1`
    /// (items that go on counting ignore it; other paragraphs are always 0).
    #[serde(skip_serializing_if = "crate::node::is_default")]
    pub start_offset: u32,
    /// The paragraph's base direction (Text ▸ Text direction); `Auto` follows its letters.
    #[serde(skip_serializing_if = "crate::node::is_default")]
    pub direction: TextDirection,
    /// The paragraph's own wrap style (a wrap style can be set on the text layer, a paragraph or a
    /// text style); `None` follows the layer's [`TextData::wrap_style`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wrap: Option<WrapStyle>,
}

/// Character style. In runs, every field is an override; `None` means "inherit the base".
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TextStyle {
    pub font_family: String,
    /// The style name, e.g. "Regular", "Bold", "Semi Bold Italic".
    pub font_style: String,
    pub font_size: f64,
    pub line_height: LineHeight,
    pub letter_spacing: LetterSpacing,
    pub decoration: TextDecoration,
    /// How the decoration looks (None: the default look; boxed to keep styles small).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decoration_look: Option<Box<DecorationLook>>,
    pub case: TextCase,
    /// Superscript or subscript for these chars; `None` leaves the layer's `sups` / `subs`.
    #[serde(skip_serializing_if = "crate::node::is_default")]
    pub position: TextPosition,
    /// Run fills (None = node fills).
    pub fills: Option<Vec<Paint>>,
    /// Hyperlink.
    pub link: Option<String>,
    /// The person these chars @mention (board text): they read `@` and the name, and stop being a
    /// mention when edited to read anything else ([`TextData::normalize`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mention: Option<Box<Mention>>,
    /// Variable font axis values in user space, keyed by 4-char OpenType axis tag (e.g. `wght`:
    /// 550, `wdth`: 85). Empty = what the style name implies; axes the face lacks are ignored.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub variations: std::collections::BTreeMap<String, f64>,
    /// The text style (shared style id) these chars are linked to. A layer's chars can link to
    /// different styles; what the chars set unlike their style are local changes on top of it
    /// ([`TextStyle::text_style_changes`]), and the style still sets the rest.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub style_id: Option<String>,
}

/// An @mention on chars of a text ([`TextStyle::mention`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Mention {
    pub name: String,
    /// Tells this mention from another beside it with the same name (unique in its text).
    #[serde(skip_serializing_if = "crate::node::is_default")]
    pub key: u32,
    /// What the mention's look replaced on its chars, given back when it stops being a mention, so
    /// the rest of their formatting stays as it is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fills: Option<Vec<Paint>>,
    pub font_style: String,
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub variations: std::collections::BTreeMap<String, f64>,
}

impl TextStyle {
    /// These chars as they were before their mention: its look given back, the mention gone.
    pub fn unmention(&mut self) {
        if let Some(m) = self.mention.take() {
            let m = *m;
            (self.fills, self.font_style, self.variations) = (m.fills, m.font_style, m.variations);
        }
    }

    /// Apply `f` to these chars and, when they are a mention, to what its look covers too, so they
    /// keep the change when they stop being a mention ([`TextStyle::unmention`]).
    pub fn edit_with_mention(&mut self, f: impl Fn(&mut TextStyle)) {
        let under = self.mention.as_deref().map(|m| {
            let mut u = TextStyle {
                fills: m.fills.clone(),
                font_style: m.font_style.clone(),
                variations: m.variations.clone(),
                mention: None,
                ..self.clone()
            };
            f(&mut u);
            u
        });
        f(self);
        if let (Some(u), Some(m)) = (under, self.mention.as_deref_mut()) {
            (m.fills, m.font_style, m.variations) = (u.fills, u.font_style, u.variations);
        }
    }
}

/// What a text style sets at the paragraph and layer level, beside its character style
/// ([`TextStyle`]): paragraph spacing and indent, the list style and the OpenType features
/// ("Supported in text styles": "Paragraph spacing and indentation", "Lists", "OpenType
/// features", Create and apply text styles).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ParagraphStyle {
    #[serde(skip_serializing_if = "crate::node::is_default")]
    pub paragraph_spacing: f64,
    #[serde(skip_serializing_if = "crate::node::is_default")]
    pub paragraph_indent: f64,
    #[serde(skip_serializing_if = "crate::node::is_default")]
    pub list: ListStyle,
    /// The wrap style (Auto asks nothing).
    #[serde(skip_serializing_if = "crate::node::is_default")]
    pub wrap_style: WrapStyle,
    #[serde(skip_serializing_if = "crate::node::is_default")]
    pub features: std::collections::BTreeMap<String, bool>,
}

/// The font new text starts in. A build can name another (`FIGCRAFT_DEFAULT_FONT="Noto Sans Thai"`,
/// for a distribution whose users mostly write a script Inter lacks); empty means Inter.
pub const DEFAULT_FONT: &str = match option_env!("FIGCRAFT_DEFAULT_FONT") {
    Some(family) if !family.is_empty() => family,
    _ => "Inter",
};

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            font_family: DEFAULT_FONT.into(),
            font_style: "Regular".into(),
            font_size: 12.0,
            line_height: LineHeight::Auto,
            letter_spacing: LetterSpacing::default(),
            decoration: TextDecoration::None,
            decoration_look: None,
            case: TextCase::Original,
            position: TextPosition::None,
            fills: None,
            link: None,
            mention: None,
            variations: std::collections::BTreeMap::new(),
            style_id: None,
        }
    }
}

/// What a text style sets on chars, each with its command field name (fills and hyperlinks stay
/// the chars' own): `$m!` runs over them.
macro_rules! text_style_fields {
    ($m:ident) => {
        $m!(font_family "fontFamily", font_style "fontStyle", font_size "fontSize", line_height "lineHeight",
            letter_spacing "letterSpacing", decoration "decoration", decoration_look "decorationLook", case "case",
            variations "variations")
    };
}

/// Axes a style name implies (weight, italic, slant): picking a named style clears their custom values.
pub const STYLE_AXES: [&str; 3] = ["wght", "ital", "slnt"];

impl TextStyle {
    /// Numeric weight: a custom `wght` axis value, else the one implied by the style name.
    pub fn weight(&self) -> u16 {
        match self.variations.get("wght") {
            Some(w) if w.is_finite() => w.round().clamp(1.0, 1000.0) as u16,
            _ => style_weight(&self.font_style),
        }
    }
    pub fn italic(&self) -> bool {
        self.font_style.to_ascii_lowercase().contains("italic")
            || self.variations.get("ital").is_some_and(|v| *v >= 0.5)
            || self.variations.get("slnt").is_some_and(|v| *v != 0.0)
    }

    /// Take what text style `def` sets (font, size, line height, letter spacing, decoration, case,
    /// a position when it has one, and axis values) and link to it as `id`; fills, hyperlinks and
    /// a position the style doesn't set stay.
    pub fn take_text_style(&mut self, def: &TextStyle, id: &str) {
        let position = if def.position == TextPosition::None { self.position } else { def.position };
        *self = TextStyle {
            fills: self.fills.take(),
            link: self.link.take(),
            mention: self.mention.take(),
            style_id: Some(id.to_string()),
            position,
            ..def.clone()
        };
    }

    /// Whether these chars show what text style `def` sets.
    pub fn shows_text_style(&self, def: &TextStyle) -> bool {
        self.text_style_changes(def).is_empty()
    }

    /// What these chars set unlike text style `def` (their local changes on top of it), by the
    /// command field names.
    pub fn text_style_changes(&self, def: &TextStyle) -> Vec<&'static str> {
        let mut out = Vec::new();
        macro_rules! diff {
            ($($f:ident $name:literal),*) => { $( if self.$f != def.$f { out.push($name); } )* };
        }
        text_style_fields!(diff);
        // A style without a position leaves the chars' own (#2338).
        if def.position != TextPosition::None && self.position != def.position {
            out.push("textPosition");
        }
        out
    }

    /// Follow a text style's change from `old` to `new`: what these chars set unlike `old` (a
    /// local change) stays, the rest takes `new`'s value.
    pub fn follow_text_style(&mut self, old: &TextStyle, new: &TextStyle) {
        // Axes follow one by one, so a local value of one axis doesn't hold the others back. A
        // local style name (Bold on a Regular style) implies its own weight, slant and italic: the
        // style's values for those don't reach it, though its other axes do.
        let own_style = self.font_style != old.font_style;
        let mut variations = self.variations.clone();
        for axis in old.variations.keys().chain(new.variations.keys()) {
            if (own_style && STYLE_AXES.contains(&axis.as_str())) || variations.get(axis) != old.variations.get(axis) {
                continue;
            }
            match new.variations.get(axis) {
                Some(v) => variations.insert(axis.clone(), *v),
                None => variations.remove(axis),
            };
        }
        macro_rules! follow {
            ($($f:ident $name:literal),*) => { $( if self.$f == old.$f { self.$f.clone_from(&new.$f); } )* };
        }
        text_style_fields!(follow);
        self.variations = variations;
        if self.position == old.position && new.position != TextPosition::None {
            self.position = new.position;
        }
    }

    /// This style as a text style's definition (linked to nothing).
    pub fn as_text_style(&self) -> TextStyle {
        TextStyle { style_id: None, link: None, mention: None, ..self.clone() }
    }

    /// How the decoration looks.
    pub fn look(&self) -> DecorationLook {
        self.decoration_look.as_deref().copied().unwrap_or_default()
    }

    /// Change how the decoration looks (the default look is stored as None).
    pub fn set_look(&mut self, f: impl FnOnce(&mut DecorationLook)) {
        let mut look = self.look();
        f(&mut look);
        self.decoration_look = (look != DecorationLook::default()).then(|| Box::new(look));
    }

    /// Switch to the named style, dropping custom values of the axes the name implies.
    pub fn set_font_style(&mut self, name: impl Into<String>) {
        self.font_style = name.into();
        for tag in STYLE_AXES {
            self.variations.remove(tag);
        }
    }
}

/// Weight from a style name ("Semi Bold Italic" → 600).
pub fn style_weight(style: &str) -> u16 {
    let s = style.to_ascii_lowercase().replace([' ', '-'], "");
    // A weight number ("600", "600 Italic"), as some apps name styles.
    let digits: String = s.chars().take_while(char::is_ascii_digit).collect();
    if let Ok(n) = digits.parse::<u16>()
        && (1..=1000).contains(&n)
    {
        return n;
    }
    let table: [(&str, u16); 11] = [
        ("thin", 100),
        ("hairline", 100),
        ("extralight", 200),
        ("ultralight", 200),
        ("light", 300),
        ("medium", 500),
        ("semibold", 600),
        ("demibold", 600),
        ("extrabold", 800),
        ("ultrabold", 800),
        ("black", 900),
    ];
    for (k, w) in table {
        if s.contains(k) {
            return w;
        }
    }
    if s.contains("bold") {
        return 700;
    }
    if s.contains("heavy") {
        return 900;
    }
    400
}

/// A styled range of characters (char indices, end exclusive).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StyleRun {
    pub start: usize,
    pub end: usize,
    pub style: TextStyle,
}

/// Text node content.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct TextData {
    pub characters: String,
    pub style: TextStyle,
    /// Ranges whose style differs from `style`; full styles (already merged), non-overlapping, sorted.
    #[serde(skip_serializing_if = "crate::node::is_default")]
    pub runs: Vec<StyleRun>,
    #[serde(skip_serializing_if = "crate::node::is_default")]
    pub auto_resize: TextAutoResize,
    #[serde(skip_serializing_if = "crate::node::is_default")]
    pub align_h: TextAlignH,
    #[serde(skip_serializing_if = "crate::node::is_default")]
    pub align_v: TextAlignV,
    #[serde(skip_serializing_if = "crate::node::is_default")]
    pub paragraph_spacing: f64,
    #[serde(skip_serializing_if = "crate::node::is_default")]
    pub paragraph_indent: f64,
    /// The list style of paragraphs `paragraphs` doesn't cover (all of them when it's empty).
    #[serde(skip_serializing_if = "crate::node::is_default")]
    pub list: ListStyle,
    /// Per-paragraph list settings, by paragraph index; empty when every paragraph is `list` at
    /// level 0. Kept in step with the characters by [`TextData::replace_range`].
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub paragraphs: Vec<ParaList>,
    /// Space between two items of a list (px), in place of the paragraph spacing.
    #[serde(skip_serializing_if = "crate::node::is_default")]
    pub list_spacing: f64,
    /// Opening and closing punctuation at a line's aligned edge sits outside the box.
    #[serde(skip_serializing_if = "crate::node::is_default")]
    pub hanging_punctuation: bool,
    /// List bullets and numbers sit outside the box; item text lines up with plain paragraphs.
    #[serde(skip_serializing_if = "crate::node::is_default")]
    pub hanging_list: bool,
    /// Korean keeps whole words on a line (CSS `word-break: keep-all`): lines break at spaces and
    /// punctuation, not between Hangul syllables (#1233). A word wider than the box still breaks
    /// (`overflow-wrap: break-word`).
    #[serde(skip_serializing_if = "crate::node::is_default")]
    pub word_break: WordBreak,
    /// Vertical trim (`capHeight`: the box runs from the first line's cap height to the last
    /// line's baseline).
    #[serde(skip_serializing_if = "crate::node::is_default")]
    pub leading_trim: LeadingTrim,
    /// Max lines when truncating, or before an auto-height text ends in an ellipsis (0 = as many
    /// as fit).
    #[serde(skip_serializing_if = "crate::node::is_default")]
    pub max_lines: u32,
    /// Where lines break when the text wraps: greedily (Auto), as evenly as the words allow
    /// (Balance), or full with no one word alone on the last line (Pretty).
    #[serde(skip_serializing_if = "crate::node::is_default")]
    pub wrap_style: WrapStyle,
    /// OpenType feature toggles (e.g. "liga": false).
    #[serde(skip_serializing_if = "crate::node::is_default")]
    pub features: std::collections::BTreeMap<String, bool>,
    /// The path the text follows (text on a path); `None`: lines in the box. Boxed to keep text
    /// data small.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<Box<TextPath>>,
    /// Where the file this text came from wrapped its lines (an imported `.fig`'s saved layout).
    /// Layout follows them only while the box width and everything that moves a line break are
    /// as they were saved, so an edit that could change the wrap drops them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub saved_breaks: Option<Box<SavedBreaks>>,
    /// The box size the file this auto-size text came from saved (an imported `.fig`'s measure,
    /// made with its own fonts). The box keeps it while the text is as saved, so a font version
    /// that sets it slightly wider doesn't move it and the layers around it on the next edit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub saved_size: Option<Box<SavedSize>>,
    /// Lines are measured as the system's own text layout measures them, which the app this text
    /// came from used (set by the `.sketch` import): letters advance by the font's exact widths,
    /// the letter spacing after a line's last letter counts, auto-width text is aligned in its box,
    /// a whole number of pixels wide, a font's ascent and descent are whole pixels, and a line whose
    /// height goes by its font has the descent at its bottom. Its letters are drawn on the pixels
    /// the system's text drawing puts them on.
    #[serde(skip_serializing_if = "crate::node::is_default")]
    pub system_text: bool,
    /// Whether a [`Self::system_text`]'s app draws its letters as shapes (set by the `.sketch`
    /// import).
    #[serde(skip_serializing_if = "crate::node::is_default")]
    pub outlined: TextOutlined,
}

/// How a text's letters are drawn as the outlines they are, wherever those fall between pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum TextOutlined {
    /// They aren't: the system's text drawing puts them on whole pixels.
    #[default]
    No,
    /// The text's letters are its paint's shape, in the text's box.
    Letters,
    /// The text is a combined shape's only path: a layout takes it for as large as its letters.
    Shape,
}

/// Line breaks a file saved with a text: the chars that start a wrapped line (not those after a
/// hard break), for the box width and the content ([`TextData::layout_key`]) they were made for.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SavedBreaks {
    pub starts: Vec<usize>,
    pub width: f64,
    pub for_text: u64,
    /// The height of the box the file showed these lines in (0: not saved).
    #[serde(skip_serializing_if = "crate::node::is_default")]
    pub height: f64,
    /// The content `height` was saved for ([`TextData::size_key`]): the vertical settings
    /// (paragraph and list spacing, trim, line limit) count too, as they move the lines down.
    #[serde(skip_serializing_if = "crate::node::is_default")]
    pub height_for: u64,
}

/// An auto-size text's box size a file saved, for the content ([`TextData::size_key`]) it was
/// measured with.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SavedSize {
    pub width: f64,
    pub height: f64,
    pub for_text: u64,
}

/// Text on a path: the baseline follows `d`. The text starts at `start` (aligned there by the
/// horizontal alignment: left starts, centre centres, right ends at it); glyphs past an open
/// path's ends are hidden, a closed path wraps them around.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct TextPath {
    /// SVG path data in the layer's own space.
    pub d: String,
    /// Where the text starts along the path, 0..1 by length.
    pub start: f64,
    /// On the other side of the path, running the other way.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub flip: bool,
}

impl TextPath {
    /// A text path following `path` (layer space).
    pub fn new(path: &figcraft_geom::BezPath) -> Self {
        Self { d: path.to_svg(), start: 0.0, flip: false }
    }

    /// The path (empty when `d` doesn't parse).
    pub fn path(&self) -> figcraft_geom::BezPath {
        figcraft_geom::svg_path(&self.d).unwrap_or_default()
    }

    /// The start offset clamped into 0..1 (NaN: 0).
    pub fn start(&self) -> f64 {
        if self.start.is_finite() { self.start.clamp(0.0, 1.0) } else { 0.0 }
    }

    /// Scale the path by `sx`, `sy` (the layer was resized).
    pub fn scale(&mut self, sx: f64, sy: f64) {
        if sx.is_finite() && sy.is_finite() {
            let mut p = self.path();
            p.apply_affine(figcraft_geom::Affine::scale_non_uniform(sx, sy));
            self.d = p.to_svg();
        }
    }
}

/// Whether `tag` is a valid OpenType feature tag (four printable ASCII chars).
pub fn valid_feature_tag(tag: &str) -> bool {
    tag.len() == 4 && tag.bytes().all(|b| (0x20..0x7f).contains(&b))
}

/// Whether `tag` is a valid OpenType variation axis tag (same shape as a feature tag).
pub fn valid_axis_tag(tag: &str) -> bool {
    valid_feature_tag(tag)
}

impl TextData {
    pub fn new(characters: impl Into<String>) -> Self {
        Self { characters: characters.into(), ..Default::default() }
    }

    /// A stable hash of what decides where lines break: everything but paints, links, style links,
    /// decorations, vertical settings and the saved layout itself (FNV-1a over the JSON, so it
    /// stays the same across builds and can be saved).
    pub fn layout_key(&self) -> u64 {
        self.key(false)
    }

    /// [`Self::layout_key`] plus the vertical settings that change an auto-size box's height.
    pub fn size_key(&self) -> u64 {
        self.key(true)
    }

    fn key(&self, vertical: bool) -> u64 {
        let clear = |s: &mut TextStyle| {
            (s.fills, s.link, s.mention, s.style_id, s.decoration, s.decoration_look) = (None, None, None, None, TextDecoration::None, None);
        };
        let mut t = TextData { saved_breaks: None, saved_size: None, ..self.clone() };
        if !vertical {
            (t.align_v, t.paragraph_spacing, t.list_spacing, t.leading_trim, t.max_lines) = Default::default();
        }
        clear(&mut t.style);
        t.runs.iter_mut().for_each(|r| clear(&mut r.style));
        t.normalize();
        serde_json::to_vec(&t).unwrap_or_default().iter().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3))
    }

    /// Keep `width` × `height` as this auto-size text's saved box size.
    pub fn save_size(&mut self, width: f64, height: f64) {
        self.saved_size = Some(Box::new(SavedSize { width, height, for_text: self.size_key() }));
    }

    /// The saved box size while it still holds: auto width, or auto height in a box `width` wide as
    /// saved, with the content as saved and a usable size.
    pub fn saved_size_for(&self, width: f64) -> Option<(f64, f64)> {
        let s = self.saved_size.as_deref()?;
        let same_box = match self.auto_resize {
            TextAutoResize::WidthAndHeight => true,
            TextAutoResize::Height => (s.width - width).abs() <= 1e-6 * width.abs().max(1.0),
            TextAutoResize::None | TextAutoResize::Truncate => false,
        };
        let usable = [s.width, s.height].iter().all(|v| v.is_finite() && *v >= 1.0);
        (same_box && usable && self.path.is_none() && s.for_text == self.size_key()).then_some((s.width, s.height))
    }

    /// Keep `starts` (chars that start a wrapped line) as this text's saved line breaks in a box
    /// `width` wide.
    pub fn save_breaks(&mut self, starts: Vec<usize>, width: f64) {
        self.save_breaks_in(starts, width, 0.0);
    }

    /// [`Self::save_breaks`] for a box `width` × `height` as the file showed the lines in.
    pub fn save_breaks_in(&mut self, starts: Vec<usize>, width: f64, height: f64) {
        let height = if height.is_finite() && height > 0.0 { height } else { 0.0 };
        let height_for = if height > 0.0 { self.size_key() } else { 0 };
        self.saved_breaks = Some(Box::new(SavedBreaks { starts, width, for_text: self.layout_key(), height, height_for }));
    }

    /// The height of the box the saved lines were shown in, while they hold for a box `width`
    /// wide ([`Self::saved_breaks_for`]) and nothing that moves them down (paragraph spacing, say)
    /// changed since ([`Self::size_key`]); None when no height was saved.
    pub fn saved_breaks_height(&self, width: f64) -> Option<f64> {
        self.saved_breaks_for(width)?;
        let b = self.saved_breaks.as_deref()?;
        (b.height.is_finite() && b.height > 0.0 && b.height_for == self.size_key()).then_some(b.height)
    }

    /// The saved line starts (empty: no wrapped line) while they still hold: the same box width and
    /// layout content, and starts increasing inside the text.
    pub fn saved_breaks_for(&self, width: f64) -> Option<&[usize]> {
        let b = self.saved_breaks.as_deref()?;
        let inside = b.starts.first().is_none_or(|s| *s > 0) && b.starts.last().is_none_or(|s| *s < self.char_count());
        let same_box = (b.width - width).abs() <= 1e-6 * width.abs().max(1.0);
        (inside && same_box && b.starts.is_sorted_by(|a, b| a < b) && b.for_text == self.layout_key()).then_some(b.starts.as_slice())
    }

    /// How far text on a path paints past its path's box (glyphs stand on the path, lines after
    /// the first run beside it): about one and a half of the largest size per line; 0 off a path.
    pub fn path_reach(&self) -> f64 {
        if self.path.is_none() {
            return 0.0;
        }
        let lines = self.characters.lines().count().clamp(1, 10_000) as f64;
        self.max_size() * 1.5 * lines
    }

    /// How far vertically trimmed text paints past its box (descenders below the last baseline,
    /// accents above the first cap height): half the largest size; 0 untrimmed.
    pub fn trim_reach(&self) -> f64 {
        if self.leading_trim == LeadingTrim::None { 0.0 } else { self.max_size() * 0.5 }
    }

    /// The largest font size used (capped like layout caps it).
    fn max_size(&self) -> f64 {
        self.spans().iter().map(|(_, _, s)| s.font_size).filter(|v| v.is_finite()).fold(0.0, f64::max).min(5000.0)
    }

    pub fn char_count(&self) -> usize {
        self.characters.chars().count()
    }

    /// Whether text that runs out of room ends in an ellipsis: a truncating box, or auto height
    /// or auto width with a line limit (the box hugs up to `max_lines` lines: "Max lines is
    /// available only if truncate text is enabled, and: Text resizing is set to auto height or
    /// auto width").
    pub fn truncates(&self) -> bool {
        match self.auto_resize {
            TextAutoResize::Truncate => true,
            TextAutoResize::Height | TextAutoResize::WidthAndHeight => self.max_lines > 0,
            TextAutoResize::None => false,
        }
    }

    /// The resize mode once the box is given an explicit `width` and/or `height`: an explicit
    /// height fixes the box, an explicit width turns auto width into auto height, and truncating
    /// text keeps truncating.
    pub fn fix_size(&mut self, width: bool, height: bool) {
        self.auto_resize = match self.auto_resize {
            _ if height && self.truncates() => TextAutoResize::Truncate,
            _ if height => TextAutoResize::None,
            TextAutoResize::WidthAndHeight if width => TextAutoResize::Height,
            mode => mode,
        };
    }

    /// Where chars styled `s` sit: their own position, else the layer's `sups` / `subs` (`sups`
    /// first, as drawn).
    pub fn position_of(&self, s: &TextStyle) -> TextPosition {
        let on = |tag: &str| self.features.get(tag).copied().unwrap_or(false);
        match s.position {
            TextPosition::None if on("sups") => TextPosition::Superscript,
            TextPosition::None if on("subs") => TextPosition::Subscript,
            p => p,
        }
    }

    /// Set chars `start..end` to `position`. The layer's `sups` / `subs` move onto its chars
    /// first, so a range set to none is drawn on the line.
    pub fn set_position(&mut self, start: usize, end: usize, position: TextPosition) {
        let layer = self.position_of(&TextStyle::default());
        self.features.remove("sups");
        self.features.remove("subs");
        if layer != TextPosition::None {
            self.restyle(0, self.char_count(), |s| {
                if s.position == TextPosition::None {
                    s.position = layer;
                }
            });
        }
        self.restyle(start, end, |s| s.position = position);
    }

    /// The style at char index `i`.
    pub fn style_at(&self, i: usize) -> &TextStyle {
        self.runs.iter().find(|r| r.start <= i && i < r.end).map(|r| &r.style).unwrap_or(&self.style)
    }

    /// Spans of uniform style covering the whole text: (start, end, style).
    pub fn spans(&self) -> Vec<(usize, usize, &TextStyle)> {
        let n = self.char_count();
        let mut out = Vec::new();
        let mut pos = 0;
        let mut runs: Vec<&StyleRun> = self.runs.iter().filter(|r| r.start < r.end && r.start < n).collect();
        runs.sort_by_key(|r| r.start);
        for r in runs {
            let start = r.start.max(pos);
            let end = r.end.min(n);
            if start >= end {
                continue;
            }
            if start > pos {
                out.push((pos, start, &self.style));
            }
            out.push((start, end, &r.style));
            pos = end;
        }
        if pos < n || out.is_empty() {
            out.push((pos, n, &self.style));
        }
        out
    }

    /// Apply `f` to the style of chars `start..end` (all text when the range is the whole text or
    /// empty text), splitting runs as needed and merging equal neighbours.
    pub fn restyle(&mut self, start: usize, end: usize, f: impl Fn(&mut TextStyle)) {
        let f = |s: &mut TextStyle| s.edit_with_mention(&f);
        let n = self.char_count();
        let (start, end) = (start.min(n), end.min(n));
        if n == 0 || (start == 0 && end >= n) {
            f(&mut self.style);
            for r in &mut self.runs {
                f(&mut r.style);
            }
            self.normalize();
            return;
        }
        self.restyle_chars(start, end, f);
    }

    /// Apply `f` to the style of chars `start..end` as runs, never to the base style.
    fn restyle_chars(&mut self, start: usize, end: usize, f: impl Fn(&mut TextStyle)) {
        let n = self.char_count();
        let (start, end) = (start.min(n), end.min(n));
        if start >= end {
            return;
        }
        // Expand to per-char styles, modify, re-compress.
        let mut per: Vec<TextStyle> = (0..n).map(|i| self.style_at(i).clone()).collect();
        for s in per.iter_mut().take(end).skip(start) {
            f(s);
        }
        self.runs.clear();
        let mut i = 0;
        while i < n {
            let Some(s) = per.get(i) else { break };
            let mut j = i + 1;
            while per.get(j).is_some_and(|t| t == s) {
                j += 1;
            }
            if *s != self.style {
                self.runs.push(StyleRun { start: i, end: j, style: s.clone() });
            }
            i = j;
        }
    }

    /// Make chars `start..end` an @mention of `name`, styled by `look` (the base style is left as
    /// it is, so a text that is only the mention keeps its own style around it).
    pub fn mark_mention(&mut self, start: usize, end: usize, name: &str, look: impl Fn(&mut TextStyle)) {
        let key = self.next_mention_key();
        self.restyle_chars(start, end, |s| {
            let m =
                Mention { name: name.to_string(), key, fills: s.fills.clone(), font_style: s.font_style.clone(), variations: s.variations.clone() };
            look(s);
            s.mention = Some(Box::new(m));
        });
    }

    /// The `@query` typed just before char `caret` that can become a mention: the `@`'s char index
    /// and what follows it. None when there is none, or its `@` already starts a mention.
    pub fn mention_trigger(&self, caret: usize) -> Option<(usize, &str)> {
        let (a, b) = crate::mention_query(&self.characters, caret)?;
        let at = self.characters.get(..a)?.chars().count();
        if self.style_at(at).mention.is_some() {
            return None;
        }
        Some((at, self.characters.get(a + 1..b)?))
    }

    /// A mention key no mention in this text has.
    pub fn next_mention_key(&self) -> u32 {
        let keys = self.runs.iter().map(|r| &r.style).chain([&self.style]).filter_map(|s| s.mention.as_ref().map(|m| m.key));
        keys.max().map_or(0, |k| k.saturating_add(1))
    }

    /// Give chars `start..end` the style `f` makes of theirs, as runs: unlike [`Self::restyle`], never
    /// the base style, even when the range is the whole text (what a mention needs).
    pub fn restyle_runs(&mut self, start: usize, end: usize, f: impl Fn(&mut TextStyle)) {
        self.restyle_chars(start, end, f);
    }

    /// The @mentions in this text: each one's char range and the name it mentions, in order.
    pub fn mentions(&self) -> Vec<(Range<usize>, &str)> {
        self.mention_spans().into_iter().map(|(r, m)| (r, m.name.as_str())).collect()
    }

    /// [`Self::mentions`] with each one's record.
    fn mention_spans(&self) -> Vec<(Range<usize>, &Mention)> {
        if self.runs.iter().all(|r| r.style.mention.is_none()) {
            return Vec::new();
        }
        let mut out: Vec<(Range<usize>, &Mention)> = Vec::new();
        for (a, b, s) in self.spans() {
            let Some(m) = s.mention.as_deref() else { continue };
            match out.last_mut() {
                // A mention restyled in part is split into runs: they are still one mention. One
                // beside it with the same name has a key of its own.
                Some((r, prev)) if r.end == a && prev.name == m.name && prev.key == m.key => r.end = b,
                _ => out.push((a..b, m)),
            }
        }
        out
    }

    /// Drop empty/out-of-range runs and runs equal to the base style, and merge touching equal runs.
    /// An @mention whose chars no longer read `@` and its name stops being one: its look goes, the
    /// rest of its chars' formatting stays.
    pub fn normalize(&mut self) {
        let n = self.char_count();
        // The base style covers whatever no run does, which is never one whole mention.
        self.style.unmention();
        let base = self.style.clone();
        if self.runs.iter().any(|r| r.style.mention.is_some()) {
            let chars: Vec<char> = self.characters.chars().collect();
            let broken: Vec<(Range<usize>, String, u32)> = self
                .mention_spans()
                .into_iter()
                .filter(|(r, m)| chars.get(r.clone()).is_none_or(|c| c.first() != Some(&'@') || !c.iter().skip(1).copied().eq(m.name.chars())))
                .map(|(r, m)| (r, m.name.clone(), m.key))
                .collect();
            // A run of a broken mention may start before what it still shows (a run ahead of it grew
            // over its first chars): any run of that mention reaching into it goes plain.
            for r in &mut self.runs {
                let of_broken = broken.iter().any(|(b, name, key)| {
                    r.start < b.end && b.start < r.end && r.style.mention.as_deref().is_some_and(|m| m.name == *name && m.key == *key)
                });
                if of_broken {
                    r.style.unmention();
                }
            }
        }
        self.runs.retain(|r| r.start < r.end && r.start < n && r.style != base);
        for r in &mut self.runs {
            r.end = r.end.min(n);
        }
        self.runs.sort_by_key(|r| r.start);
        let mut merged: Vec<StyleRun> = Vec::with_capacity(self.runs.len());
        for mut r in std::mem::take(&mut self.runs) {
            // Runs never overlap: a later run starts where the previous one ends at the earliest.
            if let Some(prev) = merged.last() {
                r.start = r.start.max(prev.end);
                if r.start >= r.end {
                    continue;
                }
            }
            match merged.last_mut() {
                Some(prev) if prev.end == r.start && prev.style == r.style => prev.end = r.end,
                _ => merged.push(r),
            }
        }
        self.runs = merged;
    }

    /// Replace chars `start..end` with `text`, shifting runs (inserted text takes the style at `start`).
    pub fn replace_range(&mut self, start: usize, end: usize, text: &str) {
        let n = self.char_count();
        let (start, end) = (start.min(n), end.min(n).max(start.min(n)));
        let byte = |i: usize| self.characters.char_indices().nth(i).map(|(b, _)| b).unwrap_or(self.characters.len());
        let (bs, be) = (byte(start), byte(end));
        if !self.paragraphs.is_empty() {
            // Paragraphs merged by removed newlines take the first one's list; new ones copy it.
            let p = self.para_of(start);
            let removed = self.characters.get(bs..be).unwrap_or("").matches('\n').count();
            let added = text.matches('\n').count();
            self.fill_paragraphs();
            let at = self.para_list(p);
            let tail = (p + 1).min(self.paragraphs.len());
            self.paragraphs.drain(tail..(p + 1 + removed).min(self.paragraphs.len()));
            self.paragraphs.splice(tail..tail, std::iter::repeat_n(at, added));
        }
        let mut s = String::with_capacity(self.characters.len() + text.len());
        s.push_str(self.characters.get(..bs).unwrap_or(""));
        s.push_str(text);
        s.push_str(self.characters.get(be..).unwrap_or(""));
        self.characters = s;
        let inserted = text.chars().count();
        let removed = end - start;
        for r in &mut self.runs {
            let shift = |p: usize| -> usize {
                if p <= start {
                    p
                } else if p >= end {
                    // Runs of a file that reach past the text (nothing clamps them on load)
                    // would otherwise overflow here; `normalize` below drops what is left.
                    p.saturating_sub(removed).saturating_add(inserted)
                } else {
                    start + inserted
                }
            };
            // A run touching the insertion point at its end grows with the typed text; an @mention
            // grows at neither end, so what is typed beside it isn't part of it.
            let mention = r.style.mention.is_some();
            let new_start = if mention && r.start == start && start == end { start + inserted } else { shift(r.start) };
            let new_end = if r.end == start && r.start < start && !mention { start + inserted } else { shift(r.end) };
            r.start = new_start;
            r.end = new_end;
        }
        self.normalize();
    }

    pub fn paragraph_count(&self) -> usize {
        self.characters.matches('\n').count() + 1
    }

    /// The paragraph char index `i` is in.
    pub fn para_of(&self, i: usize) -> usize {
        self.characters.chars().take(i).filter(|c| *c == '\n').count()
    }

    /// Paragraph `p`'s list settings.
    pub fn para_list(&self, p: usize) -> ParaList {
        self.paragraphs.get(p).copied().unwrap_or(ParaList { list: self.list, ..ParaList::default() })
    }

    /// Paragraph `p`'s wrap style: its own, else the layer's.
    pub fn para_wrap_style(&self, p: usize) -> WrapStyle {
        self.paragraphs.get(p).and_then(|pl| pl.wrap).unwrap_or(self.wrap_style)
    }

    /// The layer level: every paragraph takes wrap style `w` (their own overrides go).
    pub fn set_wrap_style(&mut self, w: WrapStyle) {
        self.wrap_style = w;
        // Every paragraph by index: `para_span` leaves out an empty one after a final newline.
        let last = self.paragraph_count() - 1;
        self.set_para_lists_between(0, last, false, |pl| pl.wrap = None);
    }

    /// The paragraph level: the paragraphs chars `start..end` touch take wrap style `w`; one equal
    /// to the layer's is no override.
    pub fn set_para_wrap_styles(&mut self, start: usize, end: usize, w: WrapStyle) {
        let layer = self.wrap_style;
        self.set_para_lists(start, end, |pl| pl.wrap = (w != layer).then_some(w));
    }

    /// The effective wrap style the paragraphs chars `start..end` touch share, or None when they differ.
    pub fn common_wrap_style(&self, start: usize, end: usize) -> Option<WrapStyle> {
        let (a, b) = self.para_span(start, end);
        let first = self.para_wrap_style(a);
        (a..=b).all(|p| self.para_wrap_style(p) == first).then_some(first)
    }

    /// Spell out every paragraph's list settings in `paragraphs` (and drop extra entries).
    fn fill_paragraphs(&mut self) {
        let n = self.paragraph_count();
        let fill = ParaList { list: self.list, ..ParaList::default() };
        self.paragraphs.resize(n, fill);
    }

    /// The paragraphs chars `start..end` touch (a caret: its paragraph; a selection ending just
    /// after a newline leaves the next paragraph out).
    pub fn para_span(&self, start: usize, end: usize) -> (usize, usize) {
        let (s, e) = (start.min(end), start.max(end));
        let (a, b) = (self.para_of(s), self.para_of(e));
        let ends_at_start = e > s && b > a && self.characters.chars().nth(e - 1) == Some('\n');
        (a, if ends_at_start { b - 1 } else { b })
    }

    /// Apply `f` to the list settings of the paragraphs chars `start..end` touch (plain
    /// paragraphs stay at level 0, only numbered ones keep a start, levels stop at
    /// [`MAX_LIST_INDENT`]); one style for all with no nesting or start folds back into `list`.
    pub fn set_para_lists(&mut self, start: usize, end: usize, f: impl Fn(&mut ParaList)) {
        self.set_para_lists_with(start, end, false, f);
    }

    /// Take the list items among the paragraphs chars `start..end` touch out of their list at the
    /// level they had, as Backspace or Delete at an item's start does: "delete the counter, but
    /// keep the same level of indentation" (Create bulleted and numbered lists).
    pub fn unlist_keeping_levels(&mut self, start: usize, end: usize) {
        self.set_para_lists_with(start, end, true, |pl| pl.list = ListStyle::None);
    }

    fn set_para_lists_with(&mut self, start: usize, end: usize, keep_levels: bool, f: impl Fn(&mut ParaList)) {
        let (a, b) = self.para_span(start, end);
        self.set_para_lists_between(a, b, keep_levels, f);
    }

    /// As [`set_para_lists`](Self::set_para_lists), for paragraphs `a..=b` addressed directly.
    fn set_para_lists_between(&mut self, a: usize, b: usize, keep_levels: bool, f: impl Fn(&mut ParaList)) {
        self.fill_paragraphs();
        for pl in self.paragraphs.get_mut(a..=b).unwrap_or(&mut []) {
            f(pl);
            if pl.list == ListStyle::None && !keep_levels {
                pl.indent = 0;
            }
            if pl.list != ListStyle::Numbered {
                pl.start_offset = 0;
            }
            pl.indent = pl.indent.min(MAX_LIST_INDENT);
        }
        self.fold_paragraph_lists();
    }

    /// Give paragraphs `a..=b` (by index) no start number of their own, as an item made by Enter
    /// has none. Touches nothing else: a plain paragraph keeps its level, a bullet its settings.
    /// One pass over the range, and nothing at all when no paragraph carries a start.
    pub fn clear_list_starts(&mut self, a: usize, b: usize) {
        if self.paragraphs.iter().all(|p| p.start_offset == 0) {
            return;
        }
        self.fill_paragraphs();
        for pl in self.paragraphs.get_mut(a..=b).unwrap_or(&mut []) {
            pl.start_offset = 0;
        }
        self.fold_paragraph_lists();
    }

    /// Keep a start number only on the item where a numbered list starts counting, and give every
    /// item that goes on counting 0 (the rule the layout numbers by, [`list_item_starts_counting`]).
    /// An imported file may carry the list's start on every line; once the list is split, the
    /// items after the split must restart at 1, not at the old start.
    pub fn keep_list_starts_where_counting_starts(&mut self) {
        if self.paragraphs.iter().all(|p| p.start_offset == 0) {
            return;
        }
        self.fill_paragraphs();
        let starts = list_item_starts_counting(&self.paragraphs);
        for (pl, starts) in self.paragraphs.iter_mut().zip(starts) {
            if !starts {
                pl.start_offset = 0;
            }
        }
        self.fold_paragraph_lists();
    }

    /// One style for all paragraphs with no nesting or start folds back into `list`.
    fn fold_paragraph_lists(&mut self) {
        if let Some(first) = self.paragraphs.first().copied()
            && first == (ParaList { list: first.list, ..ParaList::default() })
            && self.paragraphs.iter().all(|p| *p == first)
        {
            self.list = first.list;
            self.paragraphs.clear();
        }
    }

    /// The list style and level shared by the paragraphs chars `start..end` touch (the first
    /// one's settings), or None when they differ. Start numbers don't count.
    pub fn common_para_list(&self, start: usize, end: usize) -> Option<ParaList> {
        let (a, b) = self.para_span(start, end);
        let first = self.para_list(a);
        (a..=b).all(|p| self.para_list(p).list == first.list && self.para_list(p).indent == first.indent).then_some(first)
    }

    /// What a text style made from this text sets at the paragraph and layer level: the paragraph
    /// spacing and indent, the list style (the one every paragraph shares; the base one when they
    /// differ) and the OpenType features.
    pub fn paragraph_style(&self) -> ParagraphStyle {
        let list = match self.paragraphs.first() {
            Some(first) if self.paragraphs.iter().all(|p| p.list == first.list) => first.list,
            _ => self.list,
        };
        // Every paragraph by index: `para_span` leaves out an empty one after a final newline.
        let first = self.para_wrap_style(0);
        let wrap_style = if (1..self.paragraph_count()).all(|p| self.para_wrap_style(p) == first) { first } else { self.wrap_style };
        ParagraphStyle {
            paragraph_spacing: self.paragraph_spacing,
            paragraph_indent: self.paragraph_indent,
            list,
            wrap_style,
            features: self.features.clone(),
        }
    }

    /// Take what text style `ps` sets at the paragraph and layer level: the spacing, indent and
    /// features on the layer, the list style on every paragraph.
    pub fn take_paragraph_style(&mut self, ps: &ParagraphStyle) {
        self.paragraph_spacing = ps.paragraph_spacing;
        self.paragraph_indent = ps.paragraph_indent;
        self.features.clone_from(&ps.features);
        // Every paragraph by index: `para_span` leaves out an empty one after a final newline.
        let last = self.paragraph_count() - 1;
        self.set_para_lists_between(0, last, false, |pl| pl.list = ps.list);
        self.set_wrap_style(ps.wrap_style);
    }

    /// As [`take_paragraph_style`](Self::take_paragraph_style), with the list style going to the
    /// paragraphs chars `start..end` touch only; the spacing, indent and features are the
    /// layer's, as in Figma.
    pub fn take_paragraph_style_in(&mut self, start: usize, end: usize, ps: &ParagraphStyle) {
        self.paragraph_spacing = ps.paragraph_spacing;
        self.paragraph_indent = ps.paragraph_indent;
        self.features.clone_from(&ps.features);
        self.set_para_lists(start, end, |pl| pl.list = ps.list);
        self.set_para_wrap_styles(start, end, ps.wrap_style);
    }

    /// Follow text style `id`'s paragraph-level definition wherever chars link to it.
    pub fn update_paragraph_style(&mut self, id: &str, ps: &ParagraphStyle) {
        let linked: Vec<(usize, usize)> =
            self.spans().into_iter().filter(|(_, _, s)| s.style_id.as_deref() == Some(id)).map(|(a, b, _)| (a, b)).collect();
        for (a, b) in linked {
            self.take_paragraph_style_in(a, b, ps);
        }
    }

    /// Whether chars `start..end` show what text style `ps` sets at the paragraph and layer
    /// level: the layer's spacing, indent and features, and their paragraphs' list style.
    pub fn shows_paragraph_style_in(&self, start: usize, end: usize, ps: &ParagraphStyle) -> bool {
        self.paragraph_spacing == ps.paragraph_spacing
            && self.paragraph_indent == ps.paragraph_indent
            && self.features == ps.features
            && self.common_para_list(start, end).is_some_and(|pl| pl.list == ps.list)
            && self.common_wrap_style(start, end) == Some(ps.wrap_style)
    }

    /// Whether the whole text shows what text style `ps` sets at the paragraph and layer level.
    pub fn shows_paragraph_style(&self, ps: &ParagraphStyle) -> bool {
        self.shows_paragraph_style_in(0, self.char_count(), ps)
    }

    /// Link chars `start..end` (all of them when the range is empty or the whole text) to text
    /// style `id`, defined as `def`.
    pub fn link_text_style(&mut self, start: usize, end: usize, def: &TextStyle, id: &str) {
        let (start, end) = if start == end { (0, self.char_count()) } else { (start, end) };
        self.restyle(start, end, |s| s.take_text_style(def, id));
    }

    /// Unlink chars `start..end` (all when empty or whole) from their text styles; values stay.
    pub fn unlink_text_style(&mut self, start: usize, end: usize) {
        let (start, end) = if start == end { (0, self.char_count()) } else { (start, end) };
        self.restyle(start, end, |s| s.style_id = None);
    }

    /// The text style every char is linked to: `Some(None)` when none is, None when they differ.
    pub fn text_style_link(&self) -> Option<Option<&str>> {
        let mut spans = self.spans().into_iter().map(|(_, _, s)| s.style_id.as_deref());
        let first = spans.next()?;
        spans.all(|s| s == first).then_some(first)
    }

    /// Apply `f` to every distinct style (the base and each run) and merge runs that became equal.
    pub(crate) fn each_style(&mut self, mut f: impl FnMut(&mut TextStyle)) {
        f(&mut self.style);
        for r in &mut self.runs {
            f(&mut r.style);
        }
        self.normalize();
    }

    /// Whether any char links to text style `id`.
    pub fn links_text_style(&self, id: &str) -> bool {
        std::iter::once(&self.style).chain(self.runs.iter().map(|r| &r.style)).any(|s| s.style_id.as_deref() == Some(id))
    }

    /// Follow text style `id`'s new definition `def` wherever chars link to it. Given the one it
    /// replaces (`old`), the chars' local changes stay; without it they take all of `def`.
    pub fn update_text_style(&mut self, id: &str, old: Option<&TextStyle>, def: &TextStyle) {
        self.each_style(|s| {
            if s.style_id.as_deref() == Some(id) {
                s.edit_with_mention(|s| match old {
                    Some(old) => s.follow_text_style(old, def),
                    None => s.take_text_style(def, id),
                });
            }
        });
    }

    /// Point text style links elsewhere: `f(id)` gives the new id, None unlinks (values stay).
    pub fn map_text_styles(&mut self, f: impl Fn(&str) -> Option<String>) {
        self.each_style(|s| s.style_id = s.style_id.as_deref().and_then(&f));
    }

    /// Unlink chars whose style is gone (`exists` says no); edited chars stay linked, their edits
    /// local changes on top of the style.
    pub fn check_text_styles(&mut self, exists: impl Fn(&str) -> bool) {
        self.each_style(|s| {
            if s.style_id.as_deref().is_some_and(|id| !exists(id)) {
                s.style_id = None;
            }
        });
    }

    /// Whether every char shares one style (the panel shows "Mixed" otherwise).
    pub fn is_uniform(&self) -> bool {
        self.runs.is_empty()
    }
}

#[cfg(test)]
mod case_tests {
    use super::*;

    #[test]
    fn trim_num_prints_huge_whole_numbers() {
        assert_eq!(trim_num(1e19), "10000000000000000000");
        assert_eq!(trim_num(-1e19), "-10000000000000000000");
        assert_eq!(trim_num(12.0), "12");
        let v = 12345678901234567890.0_f64;
        assert_eq!(trim_num(v).parse::<f64>().unwrap(), v);
    }

    #[test]
    fn title_case_respects_context() {
        assert_eq!(TextCase::Title.apply("hello wORLD don't 3d x-ray"), "Hello WORLD Don't 3d X-Ray");
        // Continuing a word from a previous run: no capital.
        assert_eq!(TextCase::Title.apply_after("lo world", Some('l')), "lo World");
        assert_eq!(TextCase::Title.apply_after("lo", Some(' ')), "Lo");
        assert_eq!(TextCase::Upper.apply_after("ß", Some('a')), "SS");
        assert!(valid_feature_tag("liga") && valid_feature_tag("ss01"));
        assert!(!valid_feature_tag("lig") && !valid_feature_tag("ligatures") && !valid_feature_tag("li\u{e9}"));
    }

    #[test]
    fn new_text_starts_in_the_builds_default_font() {
        // Inter, unless the build names another with `FIGCRAFT_DEFAULT_FONT` (empty means Inter).
        let named = option_env!("FIGCRAFT_DEFAULT_FONT").filter(|f| !f.is_empty());
        assert_eq!(DEFAULT_FONT, named.unwrap_or("Inter"));
        let st = TextStyle::default();
        assert_eq!(st.font_family, DEFAULT_FONT);
        // The family is always written, so a saved file keeps it in a build with another default.
        let saved = serde_json::to_value(&st).unwrap();
        assert_eq!(saved["font_family"], DEFAULT_FONT);
    }

    #[test]
    fn variations_are_backward_compatible_and_imply_weight() {
        // Files written before variable fonts load with no custom axes, and stay byte-identical.
        let old = r#"{"font_family":"Inter","font_style":"Bold","font_size":12.0}"#;
        let st: TextStyle = serde_json::from_str(old).unwrap();
        assert!(st.variations.is_empty());
        assert!(!serde_json::to_string(&st).unwrap().contains("variations"));
        let mut st = TextStyle { font_style: "Regular".into(), ..Default::default() };
        st.variations.insert("wght".into(), 640.0);
        st.variations.insert("wdth".into(), 80.0);
        assert_eq!(st.weight(), 640);
        assert!(!st.italic());
        st.variations.insert("slnt".into(), -8.0);
        assert!(st.italic());
        let round: TextStyle = serde_json::from_str(&serde_json::to_string(&st).unwrap()).unwrap();
        assert_eq!(round, st);
        // Picking a named style drops the axes its name implies, keeps the others.
        st.set_font_style("Bold");
        assert_eq!(st.weight(), 700);
        assert_eq!(st.variations.keys().collect::<Vec<_>>(), ["wdth"]);
        assert!(valid_axis_tag("wght") && !valid_axis_tag("weight"));
    }

    #[test]
    fn list_starts_load_from_old_files_and_follow_edits() {
        use ListStyle::{Bulleted as B, None as P, Numbered as N};
        // Files written before start numbers load with none, and write the same bytes.
        let old = r#"{"list":"numbered","indent":1}"#;
        let pl: ParaList = serde_json::from_str(old).unwrap();
        assert_eq!(pl, ParaList { list: N, indent: 1, start_offset: 0, ..ParaList::default() });
        assert_eq!(serde_json::to_string(&pl).unwrap(), old);
        // One numbered paragraph with a start keeps it (it doesn't fold into `list`).
        let mut t = TextData { characters: "Next".into(), ..Default::default() };
        t.set_para_lists(0, 0, |p| *p = ParaList { list: N, indent: 0, start_offset: 1, ..ParaList::default() });
        assert_eq!(t.para_list(0), ParaList { list: N, indent: 0, start_offset: 1, ..ParaList::default() });
        // Enter copies it to the new item; different starts don't make the list mixed.
        t.replace_range(4, 4, "\nMore");
        assert_eq!(t.para_list(1).start_offset, 1);
        t.set_para_lists(5, 5, |p| p.start_offset = 0);
        assert!(t.common_para_list(0, t.char_count()).is_some_and(|p| p.list == N));
        // Bullets have no number, so no start.
        t.set_para_lists(0, 0, |p| *p = ParaList { list: B, indent: 1, start_offset: 4, ..ParaList::default() });
        assert_eq!(t.para_list(0), ParaList { list: B, indent: 1, start_offset: 0, ..ParaList::default() });
        // A plain paragraph has none.
        t.set_para_lists(0, 0, |p| p.list = P);
        assert_eq!(t.para_list(0), ParaList::default());
    }

    #[test]
    fn wrap_style_per_paragraph_loads_from_old_files_and_folds() {
        use WrapStyle::{Auto, Balance, Pretty};
        let old = r#"{"list":"numbered","indent":1}"#;
        assert_eq!(serde_json::from_str::<ParaList>(old).unwrap().wrap, None);
        let mut t = TextData::new("a\nb");
        let key = t.layout_key();
        t.set_para_wrap_styles(0, 0, Balance);
        assert_eq!((t.para_wrap_style(0), t.para_wrap_style(1)), (Balance, Auto));
        assert_ne!(t.layout_key(), key);
        let back: TextData = serde_json::from_str(&serde_json::to_string(&t).unwrap()).unwrap();
        assert_eq!(back, t);
        t.set_para_wrap_styles(0, 0, Auto);
        assert!(t.paragraphs.is_empty());
        t.set_para_wrap_styles(0, 0, Balance);
        t.set_wrap_style(Pretty);
        assert!(t.paragraphs.is_empty());
        assert_eq!((t.para_wrap_style(0), t.para_wrap_style(1)), (Pretty, Pretty));
    }

    #[test]
    fn wrap_style_loads_from_old_paragraph_styles_and_texts() {
        use WrapStyle::Auto;
        // A paragraph style saved before it carried a wrap style.
        let old = r#"{"paragraph_spacing":4.0,"list":"bulleted"}"#;
        let ps: ParagraphStyle = serde_json::from_str(old).unwrap();
        assert_eq!((ps.wrap_style, ps.paragraph_spacing, ps.list), (Auto, 4.0, ListStyle::Bulleted));
        assert!(!serde_json::to_string(&ParagraphStyle::default()).unwrap().contains("wrap_style"), "Auto is not saved");
        // A text saved before its paragraphs carried a wrap style.
        let mut t = TextData::new("a\nb");
        t.set_para_lists(0, 0, |p| p.list = ListStyle::Bulleted);
        let mut v = serde_json::to_value(&t).unwrap();
        for p in v["paragraphs"].as_array_mut().unwrap() {
            assert!(p.as_object_mut().unwrap().remove("wrap").is_none(), "Auto is not saved");
        }
        v.as_object_mut().unwrap().remove("wrap_style");
        let old: TextData = serde_json::from_value(v).unwrap();
        assert_eq!(old.wrap_style, Auto);
        assert_eq!(old.paragraphs.len(), 2);
        assert!(old.paragraphs.iter().all(|p| p.wrap.is_none()));
        assert_eq!((old.para_wrap_style(0), old.para_wrap_style(1)), (Auto, Auto));
        assert_eq!(old, t);
    }

    #[test]
    fn set_wrap_style_clears_an_override_on_the_empty_last_paragraph() {
        use WrapStyle::{Auto, Balance, Pretty};
        let mut t = TextData::new("ab\n");
        assert_eq!(t.paragraph_count(), 2);
        // The empty paragraph after the final newline: a caret there reaches it.
        t.set_para_wrap_styles(3, 3, Balance);
        assert_eq!((t.para_wrap_style(0), t.para_wrap_style(1)), (Auto, Balance));
        t.set_wrap_style(Pretty);
        assert!(t.paragraphs.is_empty(), "{:?}", t.paragraphs);
        assert_eq!((t.para_wrap_style(0), t.para_wrap_style(1)), (Pretty, Pretty));
        // Back to the layer's own style: no override is left on either paragraph.
        t.set_para_wrap_styles(3, 3, Auto);
        assert_eq!(t.para_wrap_style(1), Auto);
        t.set_wrap_style(Auto);
        assert!(t.paragraphs.is_empty());
        assert_eq!(t.common_wrap_style(0, t.char_count()), Some(Auto));
    }

    #[test]
    fn clear_list_starts_touches_only_starts() {
        use ListStyle::{None as P, Numbered as N};
        let mut t = TextData { characters: "a\nb\nc".into(), ..Default::default() };
        t.paragraphs = vec![
            ParaList { list: N, start_offset: 4, ..ParaList::default() },
            ParaList { list: P, indent: 1, ..ParaList::default() },
            ParaList { list: N, indent: 2, start_offset: 7, ..ParaList::default() },
        ];
        t.clear_list_starts(1, 2);
        assert_eq!(t.para_list(0).start_offset, 4, "outside the range");
        assert_eq!(t.para_list(1), ParaList { list: P, indent: 1, ..ParaList::default() }, "a plain paragraph keeps its level");
        assert_eq!(t.para_list(2), ParaList { list: N, indent: 2, start_offset: 0, ..ParaList::default() });
        // Out of range and no-start cases leave it alone.
        t.clear_list_starts(5, 9);
        t.clear_list_starts(0, 0);
        assert_eq!(t.para_list(0).start_offset, 0);
    }

    #[test]
    fn list_starts_stay_only_where_counting_starts() {
        use ListStyle::{Bulleted as B, None as P, Numbered as N};
        let pl = |list, indent, start_offset| ParaList { list, indent, start_offset, ..ParaList::default() };
        // (paragraphs, the starts kept, derivation)
        let cases: Vec<(Vec<ParaList>, Vec<u32>, &str)> = vec![
            (vec![pl(N, 0, 4), pl(N, 0, 4), pl(N, 0, 4)], vec![4, 0, 0], "items that go on counting lose theirs"),
            (vec![pl(N, 0, 4), pl(P, 0, 0), pl(N, 0, 6)], vec![4, 0, 6], "a list after a plain paragraph keeps its own"),
            (vec![pl(N, 0, 4), pl(B, 0, 0), pl(N, 0, 6)], vec![4, 0, 6], "and one after a bullet item"),
            (
                vec![pl(N, 0, 4), pl(N, 1, 2), pl(N, 1, 2), pl(N, 0, 4)],
                vec![4, 2, 0, 0],
                "a nested level keeps its first item's; the outer count goes on",
            ),
            (vec![pl(N, 0, 1), pl(N, 1, 2), pl(N, 0, 9), pl(N, 1, 3)], vec![1, 2, 0, 3], "a shallower item starts the deeper count again"),
            (vec![pl(N, 255, 4), pl(N, 9, 4), pl(N, 8, 4)], vec![4, 0, 0], "levels past the deepest count as the deepest"),
        ];
        for (paragraphs, want, why) in cases {
            let characters = vec!["x"; paragraphs.len()].join("\n");
            let mut t = TextData { characters, paragraphs, ..TextData::new("") };
            t.keep_list_starts_where_counting_starts();
            let got: Vec<u32> = (0..t.paragraph_count()).map(|p| t.para_list(p).start_offset).collect();
            assert_eq!(got, want, "{why}");
        }
        // No start anywhere: nothing is spelled out.
        let mut t = TextData { list: N, ..TextData::new("a\nb") };
        t.keep_list_starts_where_counting_starts();
        assert!(t.paragraphs.is_empty());
        // More entries than paragraphs, and an empty last paragraph.
        let mut t = TextData { paragraphs: vec![pl(N, 0, 4); 5], ..TextData::new("a\n") };
        t.keep_list_starts_where_counting_starts();
        assert_eq!((t.para_list(0).start_offset, t.para_list(1).start_offset), (4, 0));
        assert!(list_item_starts_counting(&[]).is_empty());
    }
}

#[cfg(test)]
mod title_case_tests {
    use super::TextCase;

    #[test]
    fn title_case_after_opening_apostrophe() {
        assert_eq!(TextCase::Title.apply("'hello world'"), "'Hello World'");
        assert_eq!(TextCase::Title.apply("say 'hi'"), "Say 'Hi'");
        assert_eq!(TextCase::Title.apply("don't"), "Don't");
        assert_eq!(TextCase::Title.apply("\u{2019}hello"), "\u{2019}Hello");
    }

    #[test]
    fn title_case_between_runs_sees_char_before_apostrophe() {
        assert_eq!(TextCase::Title.apply_after("t", Some('\'')), "t");
        assert_eq!(TextCase::Title.apply_between("hello", None, Some('\'')), "Hello");
        assert_eq!(TextCase::Title.apply_between("t", Some('n'), Some('\'')), "t");
        assert_eq!(TextCase::Title.apply_between("t", Some(' '), Some('\u{2019}')), "T");
        assert_eq!(TextCase::Title.apply("donau\u{AD}dampf"), "Donau\u{AD}dampf", "a soft hyphen is inside its word");
        assert_eq!(TextCase::Title.apply_between("dampf", Some('u'), Some('\u{AD}')), "dampf");
    }

    #[test]
    fn title_case_combining_marks_do_not_break_words() {
        assert_eq!(TextCase::Title.apply("re\u{301}sume\u{301}"), "Re\u{301}sume\u{301}");
        assert_eq!(TextCase::Title.apply("re\u{301}sume\u{301} bon"), "Re\u{301}sume\u{301} Bon");
        assert_eq!(TextCase::Title.apply("a \u{301}b"), "A \u{301}B");
        assert_eq!(TextCase::Title.apply("cafe\u{301}'s"), "Cafe\u{301}'s");
    }
}

#[cfg(test)]
mod whole_text_paragraph_style_tests {
    use super::*;

    #[test]
    fn a_text_style_on_the_whole_layer_reaches_a_trailing_empty_paragraph() {
        let ps = ParagraphStyle { list: ListStyle::Bulleted, ..Default::default() };
        let mut t = TextData::new("a\nb\n");
        t.take_paragraph_style(&ps);
        assert_eq!(t.paragraph_count(), 3);
        assert_eq!(t.para_list(2).list, ListStyle::Bulleted);
        assert_eq!(t.list, ListStyle::Bulleted);
        assert!(t.paragraphs.is_empty());
        let mut plain = TextData::new("a\nb");
        plain.take_paragraph_style(&ps);
        assert_eq!((plain.list, plain.paragraphs.len()), (t.list, t.paragraphs.len()));
    }

    #[test]
    fn a_style_made_from_the_whole_layer_counts_a_trailing_empty_paragraphs_wrap_style() {
        // The first two paragraphs are Balance, the empty one after the final newline keeps the
        // layer's Auto: they differ, so the style takes the layer's wrap style, not Balance.
        let mut t = TextData::new("a\nb\n");
        t.set_para_wrap_styles(0, 3, WrapStyle::Balance);
        assert_eq!((t.para_wrap_style(0), t.para_wrap_style(1), t.para_wrap_style(2)), (WrapStyle::Balance, WrapStyle::Balance, WrapStyle::Auto));
        assert_eq!(t.paragraph_style().wrap_style, WrapStyle::Auto);
        t.set_para_wrap_styles(4, 4, WrapStyle::Balance);
        assert_eq!(t.paragraph_style().wrap_style, WrapStyle::Balance, "all three Balance");
    }
}
