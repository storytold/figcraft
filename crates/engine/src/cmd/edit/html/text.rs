//! Runs of inline content as one text layer: white space as CSS collapses it, a style per run.
use figcraft_color::Paint;
use figcraft_doc::{ParaList, StyleRun, TextAlignH, TextData, TextPosition, TextStyle};

use super::style::Style;
use super::{Notes, quoted, typography};

/// A piece of inline content: text styled by element `usize`, a line break, or a box in the line.
pub(super) enum Piece {
    Text(String, usize),
    Break,
    Atom(usize),
}

const GENERIC: &[&str] = &[
    "serif",
    "sans-serif",
    "monospace",
    "cursive",
    "fantasy",
    "system-ui",
    "ui-serif",
    "ui-sans-serif",
    "ui-monospace",
    "ui-rounded",
    "-apple-system",
    "blinkmacsystemfont",
    "math",
    "emoji",
];

fn text_style(s: &Style, link: Option<String>, notes: &mut Notes, who: &str) -> TextStyle {
    let mut t = TextData::default();
    if let Some(v) = s.get("font-family") {
        let named: Vec<&str> = super::parts(v, b',').filter(|f| !GENERIC.contains(&quoted(f).to_ascii_lowercase().as_str())).collect();
        if named.is_empty() {
            let family = &t.style.font_family;
            notes.add(&format!("`font-family: {v}` names no font: its text draws in {family}"), who);
        } else {
            let _ = typography::apply(&mut t, "font-family", &named.join(","));
        }
    }
    for key in ["font-size", "font-style", "font-weight", "line-height", "letter-spacing", "text-transform", "text-decoration-line"] {
        let value = match (key, s.get(key)) {
            (_, None) => continue,
            ("font-weight", Some("bolder")) => "bold",
            ("font-weight", Some("lighter")) => "300",
            ("font-style", Some("oblique")) => "italic",
            (_, Some(v)) => v,
        };
        if typography::apply(&mut t, key, value).is_none() {
            notes.add(&format!("`{key}: {value}` is not supported"), who);
        }
    }
    t.style.position = match s.get("vertical-align") {
        Some("super") => TextPosition::Superscript,
        Some("sub") => TextPosition::Subscript,
        _ => TextPosition::None,
    };
    t.style.link = link;
    t.style
}

/// Text being put together: the characters so far and which element styles which of them.
#[derive(Default)]
struct Run {
    chars: String,
    count: usize,
    /// (first char, element).
    spans: Vec<(usize, usize)>,
    /// How many of the characters stay as written (`white-space: pre`): trimming ends there.
    kept: usize,
}

impl Run {
    fn push(&mut self, c: char, el: usize) {
        if self.spans.last().is_none_or(|(_, e)| *e != el) {
            self.spans.push((self.count, el));
        }
        self.chars.push(c);
        self.count += 1;
    }

    fn trim_end(&mut self) {
        while self.count > self.kept && self.chars.ends_with(' ') {
            self.chars.pop();
            self.count -= 1;
        }
        while self.spans.last().is_some_and(|(at, _)| *at >= self.count) {
            self.spans.pop();
        }
    }
}

/// The text `pieces` make in block `el`, or `None` when they are white space. `link` gives the
/// address an element's text leads to, `ink` how much of its colour shows (its opacity).
pub(super) fn text(
    pieces: &[Piece],
    el: usize,
    styles: &[Style],
    link: &dyn Fn(usize) -> Option<String>,
    ink: &dyn Fn(usize) -> f32,
    notes: &mut Notes,
    who: &str,
) -> Option<TextData> {
    let mut run = Run::default();
    for piece in pieces {
        match piece {
            Piece::Break => {
                run.trim_end();
                run.push('\n', el);
            }
            Piece::Atom(_) => {}
            Piece::Text(t, by) => {
                let space = styles.get(*by).and_then(|s| s.get("white-space")).unwrap_or("normal");
                let (keep, lines) = (matches!(space, "pre" | "pre-wrap" | "break-spaces"), space.starts_with("pre"));
                for c in t.chars().filter(|c| *c != '\r') {
                    match c {
                        '\n' if lines => {
                            if !keep {
                                run.trim_end();
                            }
                            run.push('\n', *by);
                        }
                        c if matches!(c, ' ' | '\t' | '\n' | '\x0c') && !keep => {
                            if !run.chars.is_empty() && !run.chars.ends_with([' ', '\n']) {
                                run.push(' ', *by);
                            }
                        }
                        c => run.push(c, *by),
                    }
                    if keep {
                        run.kept = run.count;
                    }
                }
            }
        }
    }
    run.trim_end();
    // A break that ends the block opens no line of its own, in preformatted text neither.
    if run.chars.ends_with('\n') {
        run.chars.pop();
        run.count -= 1;
        run.kept = run.kept.min(run.count);
        run.trim_end();
    }
    if run.chars.trim().is_empty() {
        return None;
    }
    let block = styles.get(el)?;
    let mut t = TextData { characters: run.chars, style: text_style(block, link(el), notes, who), ..TextData::default() };
    for (i, (start, by)) in run.spans.iter().enumerate() {
        let end = run.spans.get(i + 1).map_or(run.count, |(at, _)| *at);
        let Some(own) = styles.get(*by).filter(|_| *by != el) else { continue };
        let mut style = text_style(own, link(*by), notes, who);
        let mut color = own.color();
        color.a *= ink(*by);
        if color != block.color() {
            style.fills = Some(vec![Paint::solid(color)]);
        }
        if style != t.style {
            t.runs.push(StyleRun { start: *start, end, style });
        }
    }
    t.align_h = match block.get("text-align") {
        Some("center") => TextAlignH::Center,
        Some("right" | "end") => TextAlignH::Right,
        Some("justify") => TextAlignH::Justified,
        _ => TextAlignH::Left,
    };
    t.normalize();
    Some(t)
}

/// Make the first paragraph of `t` a list item, its marker outside the box as in a page.
pub(super) fn list_item(t: &mut TextData, list: figcraft_doc::ListStyle, before: u32) {
    t.hanging_list = true;
    t.paragraphs = vec![ParaList { list, start_offset: before, ..ParaList::default() }];
}
