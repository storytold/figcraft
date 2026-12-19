//! Markdown documents (gap 31): a frame holding Markdown source ([`crate::Node::markdown`]), drawn
//! as the blocks the source reads as: headings, paragraphs, lists and fenced code. Pure data: the
//! engine builds the document's layers from [`md_blocks`] and [`md_inline`] and keeps them in step
//! with the source. What is not read as one of those (a quote, a table, a rule) shows as written.

use std::collections::BTreeMap;

use figcraft_color::Color;

use crate::{CodeLanguage, MAX_LIST_INDENT, NodeId};

/// The most characters a document's source holds.
pub const MD_MAX_CHARS: usize = 200_000;
/// A new document's width.
pub const MD_WIDTH: f64 = 640.0;
/// Room around the blocks, on every side.
pub const MD_PAD: f64 = 32.0;
/// Room between two blocks.
pub const MD_GAP: f64 = 16.0;
pub const MD_RADIUS: f64 = 8.0;
/// The size of paragraphs and list items.
pub const MD_TEXT_SIZE: f64 = 16.0;
/// The page the document is written on.
pub const MD_PAPER: Color = Color::WHITE;
/// Its text: 16.7:1 on the paper.
pub const MD_INK: Color = Color::from_rgb8_const(0x1E, 0x1E, 0x1E);
/// Its links: 6.7:1 on the paper, and underlined, so colour is not the only sign.
pub const MD_LINK: Color = Color::from_rgb8_const(0x0A, 0x55, 0xC8);
/// A link to a layer or variable that is gone: 6.5:1 on the paper, and struck through, so colour
/// is not the only sign.
pub const MD_BROKEN: Color = Color::from_rgb8_const(0xB3, 0x26, 0x1E);
/// What a link to a variable starts with: `figcraft://variable/<id>` (a layer's is
/// [`NodeId::LINK_PREFIX`]).
pub const MD_VARIABLE_LINK: &str = "figcraft://variable/";

/// What a document's link points at in its own file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MdTarget {
    /// A layer (a component is one) by id.
    Layer(NodeId),
    /// A variable by id.
    Variable(String),
    /// A layer or variable link whose id can't be one.
    Bad,
}

/// The layer or variable link `url` is (`figcraft://node/<id>`, `figcraft://variable/<id>`); None
/// for any other address.
pub fn md_target(url: &str) -> Option<MdTarget> {
    if let Some(id) = url.strip_prefix(NodeId::LINK_PREFIX) {
        return Some(id.parse().map_or(MdTarget::Bad, MdTarget::Layer));
    }
    let id = url.strip_prefix(MD_VARIABLE_LINK)?;
    Some(if id.is_empty() { MdTarget::Bad } else { MdTarget::Variable(id.to_string()) })
}

/// The text size of a heading of `level` (1 the largest).
pub fn md_heading_size(level: u8) -> f64 {
    match level {
        1 => 32.0,
        2 => 24.0,
        3 => 20.0,
        4 => 18.0,
        5 => 16.0,
        _ => 14.0,
    }
}

/// A block of a document, in the order the source has them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MdBlock {
    /// `#` to `######`, or a line underlined with `=` (1) or `-` (2): its level and inline source.
    Heading { level: u8, text: String },
    /// Lines joined by spaces; a line ending in two spaces or `\` breaks the line there.
    Paragraph(String),
    /// Items next to each other (blank lines between them included).
    List(Vec<MdItem>),
    /// A block fenced by ```` ``` ```` or `~~~` (an unclosed fence runs to the end), and the
    /// language its info string names (plain text when none or one unknown).
    Code { language: CodeLanguage, code: String },
}

/// One list item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MdItem {
    /// Numbered (`1.` or `1)`) rather than bulleted (`-`, `*`, `+`).
    pub ordered: bool,
    /// Nesting, 0 the outermost (at most [`MAX_LIST_INDENT`]).
    pub level: u8,
    /// The number written before a numbered item (0 for a bullet).
    pub number: u32,
    /// Its inline source, continuation lines joined by spaces.
    pub text: String,
}

/// How a stretch of inline text is set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MdStyle {
    Strong,
    Emphasis,
    Code,
    /// A link to the address given.
    Link(String),
}

/// Inline source read: the text shown and its styled stretches (char ranges, end exclusive; they
/// nest, and none is empty).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MdInline {
    pub text: String,
    pub spans: Vec<(usize, usize, MdStyle)>,
}

/// The blocks `src` reads as.
pub fn md_blocks(src: &str) -> Vec<MdBlock> {
    parse_blocks(src, |_, _| {})
}

/// Report each inline region by its half-open range of source lines. Code
/// spans may cross continuation lines, but never a block or item boundary.
fn parse_blocks(src: &str, mut inline: impl FnMut(usize, usize)) -> Vec<MdBlock> {
    let lines: Vec<&str> = src.lines().collect();
    let mut out = Vec::new();
    let mut para: Vec<&str> = Vec::new();
    let mut i = 0;
    while let Some(&line) = lines.get(i) {
        i += 1;
        if line.trim().is_empty() {
            flush(&mut para, &mut out, i - 1, &mut inline);
            continue;
        }
        // Four columns in, a line starts no block (it goes on the paragraph).
        let t = line.trim_start();
        let opens = indent(line) < 4;
        if let Some((ch, len, info)) = fence(t).filter(|_| opens) {
            flush(&mut para, &mut out, i - 1, &mut inline);
            let mut code = Vec::new();
            while let Some(&l) = lines.get(i) {
                i += 1;
                let c = l.trim();
                if c.chars().count() >= len && c.chars().all(|x| x == ch) {
                    break;
                }
                code.push(l);
            }
            out.push(MdBlock::Code { language: md_language(info), code: code.join("\n") });
            continue;
        }
        if let Some((level, text)) = atx(t).filter(|_| opens) {
            flush(&mut para, &mut out, i - 1, &mut inline);
            inline(i - 1, i);
            out.push(MdBlock::Heading { level, text: text.to_string() });
            continue;
        }
        if let Some(level) = setext(t).filter(|_| opens && !para.is_empty()) {
            inline(i - 1 - para.len(), i - 1);
            out.push(MdBlock::Heading { level, text: join_lines(&para) });
            para.clear();
            continue;
        }
        if let Some(first) = list_item(line) {
            flush(&mut para, &mut out, i - 1, &mut inline);
            let (mut items, mut stack) = (Vec::new(), Vec::new());
            let mut start = i - 1;
            push_item(&mut items, &mut stack, first);
            while let Some(&l) = lines.get(i) {
                if l.trim().is_empty() {
                    // Blank lines end the list unless another item follows them.
                    let next = lines.get(i..).and_then(|rest| rest.iter().position(|l| !l.trim().is_empty())).map(|k| i + k);
                    match next {
                        Some(j) if lines.get(j).is_some_and(|l| list_item(l).is_some()) => i = j,
                        _ => break,
                    }
                    continue;
                }
                if let Some(item) = list_item(l) {
                    inline(start, i);
                    start = i;
                    push_item(&mut items, &mut stack, item);
                    i += 1;
                    continue;
                }
                let lt = l.trim_start();
                if indent(l) < 4 && (fence(lt).is_some() || atx(lt).is_some()) {
                    break;
                }
                // A line that starts no block goes on the last item.
                if let Some(last) = items.last_mut() {
                    if !last.text.is_empty() {
                        last.text.push(' ');
                    }
                    last.text.push_str(l.trim());
                }
                i += 1;
            }
            inline(start, i);
            out.push(MdBlock::List(items));
            continue;
        }
        para.push(t);
    }
    flush(&mut para, &mut out, i, &mut inline);
    out
}

/// The paragraph gathered so far, as a block.
fn flush(para: &mut Vec<&str>, out: &mut Vec<MdBlock>, end: usize, inline: &mut impl FnMut(usize, usize)) {
    if !para.is_empty() {
        inline(end - para.len(), end);
        out.push(MdBlock::Paragraph(join_lines(para)));
        para.clear();
    }
}

/// Paragraph lines joined by spaces, or by a line break after a line ending in two spaces or `\`.
fn join_lines(lines: &[&str]) -> String {
    let mut out = String::new();
    let last = lines.len().saturating_sub(1);
    for (k, l) in lines.iter().enumerate() {
        if k == last {
            out.push_str(l.trim());
            break;
        }
        let (l, hard) = match l.strip_suffix('\\') {
            Some(l) => (l, true),
            None => (*l, l.ends_with("  ")),
        };
        out.push_str(l.trim());
        out.push(if hard { '\n' } else { ' ' });
    }
    out
}

/// The columns of white space `line` starts with (a tab is four).
fn indent(line: &str) -> usize {
    line.chars().take_while(|c| *c == ' ' || *c == '\t').map(|c| if c == '\t' { 4 } else { 1 }).sum()
}

/// An opening fence: its character, its length and the info string after it.
fn fence(t: &str) -> Option<(char, usize, &str)> {
    let ch = t.chars().next().filter(|c| *c == '`' || *c == '~')?;
    let len = t.chars().take_while(|c| *c == ch).count();
    let info = t.get(len..).unwrap_or("");
    (len >= 3 && !(ch == '`' && info.contains('`'))).then_some((ch, len, info.trim()))
}

/// A `#` heading: its level and text (a closing run of `#` after a space is not text).
fn atx(t: &str) -> Option<(u8, &str)> {
    let level = t.chars().take_while(|c| *c == '#').count();
    let rest = t.get(level..)?;
    if !(1..=6).contains(&level) || !(rest.is_empty() || rest.starts_with([' ', '\t'])) {
        return None;
    }
    let rest = rest.trim();
    let body = rest.trim_end_matches('#');
    let text = if body.is_empty() || body.ends_with([' ', '\t']) { body.trim_end() } else { rest };
    Some((u8::try_from(level).ok()?, text))
}

/// A line underlining the paragraph above as a heading: `===` (1) or `---` (2).
fn setext(t: &str) -> Option<u8> {
    let t = t.trim_end();
    if !t.is_empty() && t.chars().all(|c| c == '=') {
        Some(1)
    } else if !t.is_empty() && t.chars().all(|c| c == '-') {
        Some(2)
    } else {
        None
    }
}

/// A list item's line: its indent, whether it is numbered, its number and its text.
fn list_item(line: &str) -> Option<(usize, bool, u32, &str)> {
    let t = line.trim_start_matches([' ', '\t']);
    // A rule (`***`, `- - -`) is no item.
    let marks: String = t.chars().filter(|c| !c.is_whitespace()).collect();
    if marks.chars().count() >= 3 && ['-', '*', '_'].iter().any(|m| marks.chars().all(|c| c == *m)) {
        return None;
    }
    let (ordered, number, rest) = match t.strip_prefix(['-', '*', '+']) {
        Some(rest) => (false, 0, rest),
        None => {
            let digits = t.chars().take_while(char::is_ascii_digit).count();
            let rest = t.get(digits..)?.strip_prefix(['.', ')']).filter(|_| (1..=9).contains(&digits))?;
            (true, t.get(..digits)?.parse().ok()?, rest)
        }
    };
    (rest.is_empty() || rest.starts_with([' ', '\t'])).then(|| (indent(line), ordered, number, rest.trim()))
}

/// Add item `(indent, ordered, number, text)`; `stack` holds the indents of the levels open, so an
/// item nests under one less indented than itself, however many columns it is in.
fn push_item(items: &mut Vec<MdItem>, stack: &mut Vec<usize>, (d, ordered, number, text): (usize, bool, u32, &str)) {
    while stack.last().is_some_and(|top| *top > d) {
        stack.pop();
    }
    if stack.last() != Some(&d) {
        stack.push(d);
    }
    let level = stack.len().saturating_sub(1).min(usize::from(MAX_LIST_INDENT));
    items.push(MdItem { ordered, level: u8::try_from(level).unwrap_or(MAX_LIST_INDENT), number, text: text.to_string() });
}

/// The language a fence's info string names: its first word, by id, name or a usual short name
/// (`js`, `py`, `sh`); plain text when none or one unknown.
pub fn md_language(info: &str) -> CodeLanguage {
    let word = info.split_whitespace().next().unwrap_or("");
    let short = match word.to_ascii_lowercase().as_str() {
        "js" | "jsx" | "mjs" => Some(CodeLanguage::Javascript),
        "ts" | "tsx" => Some(CodeLanguage::Typescript),
        "py" => Some(CodeLanguage::Python),
        "sh" | "shell" | "zsh" => Some(CodeLanguage::Bash),
        "rs" => Some(CodeLanguage::Rust),
        "c" | "cc" | "h" | "hpp" => Some(CodeLanguage::Cpp),
        "kt" => Some(CodeLanguage::Kotlin),
        "rb" => Some(CodeLanguage::Ruby),
        "gql" => Some(CodeLanguage::Graphql),
        _ => None,
    };
    short.or_else(|| CodeLanguage::from_id(word)).unwrap_or(CodeLanguage::PlainText)
}

/// How deep links and emphasis nest before their marks show as written.
const MAX_NEST: usize = 8;

/// Inline source `src` read: `**strong**`, `*emphasis*` (or with `_`, not inside a word),
/// `` `code` ``, `[text](address)` and `\` escapes. A mark with no partner shows as written.
pub fn md_inline(src: &str) -> MdInline {
    let chars: Vec<char> = src.chars().collect();
    let (mut text, mut spans) = (Vec::new(), Vec::new());
    inline_into(&chars, 0, &mut text, &mut spans, &mut |_, _| {});
    MdInline { text: text.into_iter().collect(), spans }
}

/// Rewrite inline link destinations while preserving the Markdown source around
/// them. Fenced code, inline code and escaped marks keep their literal text.
pub fn md_rewrite_links(source: &str, mut replace: impl FnMut(&str) -> Option<String>) -> Option<String> {
    let mut edits = Vec::new();
    if !source.contains("](") {
        return None;
    }
    let offsets: Vec<_> = std::iter::once(0).chain(source.match_indices('\n').map(|(i, _)| i + 1)).chain([source.len()]).collect();
    parse_blocks(source, |first, end| {
        let (Some(&from), Some(&to)) = (offsets.get(first), offsets.get(end)) else { return };
        let Some(block) = source.get(from..to).filter(|part| part.contains("](")) else { return };
        let chars: Vec<char> = block.chars().collect();
        let positions: Vec<_> = block.char_indices().map(|(i, _)| from + i).chain([to]).collect();
        inline_into(&chars, 0, &mut Vec::new(), &mut Vec::new(), &mut |at, url| {
            if let Some(updated) = replace(url)
                && let (Some(&left), Some(&right)) = (positions.get(at), positions.get(at + url.chars().count()))
            {
                edits.push((left, right, updated));
            }
        });
    });
    if edits.is_empty() {
        return None;
    }
    let mut updated = source.to_string();
    edits.sort_unstable_by_key(|(start, _, _)| *start);
    for (start, end, link) in edits.into_iter().rev() {
        updated.replace_range(start..end, &link);
    }
    Some(updated)
}

fn inline_into(c: &[char], depth: usize, text: &mut Vec<char>, spans: &mut Vec<(usize, usize, MdStyle)>, link: &mut dyn FnMut(usize, &str)) {
    let mut closers = Closers::default();
    let mut i = 0;
    while let Some(&ch) = c.get(i) {
        let next = c.get(i + 1).copied();
        if ch == '\\' && next.is_some_and(|n| n.is_ascii_punctuation()) {
            text.extend(next);
            i += 2;
            continue;
        }
        // Only marks are counted as runs: counting every character's would be quadratic.
        let run = if matches!(ch, '`' | '*' | '_') { c.get(i..).map_or(1, |r| r.iter().take_while(|x| **x == ch).count()) } else { 1 };
        if ch == '`' {
            if let Some(j) = closers.find(c, i + run, '`', run) {
                let mut inner = c.get(i + run..j).unwrap_or(&[]);
                // One space at each end is padding, so code can start or end with a backtick.
                if inner.len() >= 2 && inner.first() == Some(&' ') && inner.last() == Some(&' ') && inner.iter().any(|x| *x != ' ') {
                    inner = inner.get(1..inner.len() - 1).unwrap_or(inner);
                }
                let start = text.len();
                text.extend_from_slice(inner);
                if text.len() > start {
                    spans.push((start, text.len(), MdStyle::Code));
                }
                i = j + run;
            } else {
                text.extend(std::iter::repeat_n(ch, run));
                i += run;
            }
            continue;
        }
        if depth < MAX_NEST
            && ch == '['
            && let Some(close) = closers.find(c, i + 1, ']', 1)
            && c.get(close + 1) == Some(&'(')
            && let Some(first) = closers.find(c, close + 2, ')', 1)
        {
            let (dest_end, end) = link_dest(c, close + 2).unwrap_or((first, first));
            let dest: String = c.get(close + 2..dest_end).unwrap_or(&[]).iter().collect();
            let trimmed = dest.trim_start();
            let address = trimmed.split_whitespace().next().unwrap_or("");
            let url = address.trim_start_matches('<').trim_end_matches('>');
            let url_at = close + 2 + dest.chars().count() - trimmed.chars().count() + address.chars().count()
                - address.trim_start_matches('<').chars().count();
            let start = text.len();
            inline_into(c.get(i + 1..close).unwrap_or(&[]), depth + 1, text, spans, &mut |at, url| link(i + 1 + at, url));
            if text.len() > start {
                link(url_at, url);
                spans.push((start, text.len(), MdStyle::Link(url.to_string())));
            }
            i = end + 1;
            continue;
        }
        if ch == '*' || ch == '_' {
            let prev = i.checked_sub(1).and_then(|p| c.get(p));
            let opens = depth < MAX_NEST
                && run <= 3
                && c.get(i + run).is_some_and(|n| !n.is_whitespace())
                && (ch == '*' || !prev.is_some_and(|p| p.is_alphanumeric()));
            if let Some(j) = closers.find(c, i + run + 1, ch, run).filter(|_| opens) {
                let start = text.len();
                inline_into(c.get(i + run..j).unwrap_or(&[]), depth + 1, text, spans, &mut |at, url| link(i + run + at, url));
                if text.len() > start {
                    if run != 1 {
                        spans.push((start, text.len(), MdStyle::Strong));
                    }
                    if run != 2 {
                        spans.push((start, text.len(), MdStyle::Emphasis));
                    }
                }
                i = j + run;
            } else {
                text.extend(std::iter::repeat_n(ch, run));
                i += run;
            }
            continue;
        }
        text.push(ch);
        i += 1;
    }
}

/// The longest link address looked through for parentheses that pair up, so text with many
/// unclosed links is not scanned again for each.
const MAX_DEST: usize = 2048;

/// A link's address starting at `from`, its parentheses paired up
/// (`https://example.com/Guide_(beta)`), then an optional title in `"…"` or `'…'`: where the address
/// ends and where the `)` closing the link is. None when the parentheses don't pair up or the link
/// doesn't close within [`MAX_DEST`] characters.
fn link_dest(c: &[char], from: usize) -> Option<(usize, usize)> {
    let limit = c.len().min(from + MAX_DEST);
    let (mut depth, mut j) = (0usize, from);
    let dest_end = loop {
        if j >= limit {
            return None;
        }
        match c.get(j)? {
            '\\' => j += 1,
            '(' => depth += 1,
            ')' if depth == 0 => return Some((j, j)),
            ')' => depth -= 1,
            ch if ch.is_whitespace() && depth == 0 => break j,
            ch if ch.is_whitespace() => return None,
            _ => {}
        }
        j += 1;
    };
    let skip_space = |mut k: usize| {
        while k < limit && c.get(k).is_some_and(|ch| ch.is_whitespace()) {
            k += 1;
        }
        k
    };
    let mut k = skip_space(dest_end);
    if let Some(&quote) = c.get(k).filter(|q| matches!(**q, '"' | '\'')) {
        k += 1;
        while k < limit && c.get(k) != Some(&quote) {
            k += if c.get(k) == Some(&'\\') { 2 } else { 1 };
        }
        k = skip_space(k + 1);
    }
    (k < limit && c.get(k) == Some(&')')).then_some((dest_end, k))
}

/// Where the first closing mark of each kind (its char and run length) at or after a point is,
/// remembered: an opener whose search starts between the last search's start and what it found
/// reuses it, so a stretch of text is scanned about once per kind however many openers it has.
#[derive(Default)]
struct Closers(BTreeMap<(char, usize), (usize, Option<usize>)>);

impl Closers {
    fn find(&mut self, c: &[char], from: usize, ch: char, run: usize) -> Option<usize> {
        if let Some(&(f, found)) = self.0.get(&(ch, run))
            && f <= from
            && found.is_none_or(|j| j >= from)
        {
            return found;
        }
        let found = (from..c.len()).find(|&j| closes(c, j, ch, run));
        self.0.insert((ch, run), (from, found));
        found
    }
}

/// Whether a closing mark (`ch`, `run` long) is at `j`: `]` and `)` unescaped; backticks and
/// emphasis marks as a run of exactly that length, emphasis right after text (not a space or an
/// escape) and `_` not inside a word.
fn closes(c: &[char], j: usize, ch: char, run: usize) -> bool {
    let at = |k: usize| c.get(k).copied();
    let prev = j.checked_sub(1).and_then(at);
    match ch {
        ']' | ')' => at(j) == Some(ch) && prev != Some('\\'),
        _ => {
            (0..run).all(|k| at(j + k) == Some(ch))
                && at(j + run) != Some(ch)
                && prev != Some(ch)
                && (ch == '`'
                    || (prev.is_some_and(|p| !p.is_whitespace() && p != '\\') && (ch != '_' || !at(j + run).is_some_and(char::is_alphanumeric))))
        }
    }
}

#[test]
fn rewriting_links_observes_the_same_inline_boundaries_as_rendering() {
    for source in ["`\n# [go](old)`", "- `\n- [go](old)`", "`\n===\n[go](old)`", "# `\r\n[go](old)`"] {
        assert_eq!(md_rewrite_links(source, |_| Some("new".into())), Some(source.replace("old", "new")));
    }
    for source in ["`\n[go](old)`", "- `\n  [go](old)`", "```\n[go](old)\n```"] {
        assert_eq!(md_rewrite_links(source, |_| Some("new".into())), None);
    }
}
