//! A design snippet is a list of declarations per layer, optionally wrapped in selector braces.
//! This intentionally does not resolve a stylesheet against an HTML tree.
use std::collections::{BTreeMap, BTreeSet};
pub(super) const MAX_BYTES: usize = 16 * 1024 * 1024;

#[derive(Default)]
pub(super) struct Block<'a> {
    pub name: &'a str,
    pub props: Vec<(String, &'a str)>,
}

impl<'a> Block<'a> {
    pub fn values(&self) -> BTreeMap<&str, &'a str> {
        self.props.iter().map(|(key, value)| (key.as_str(), *value)).collect()
    }
}

// Use one scanner for declaration boundaries, paint lists and function arguments. Quoted
// punctuation and punctuation inside a function (including a data URL) stay in the value.
#[derive(Default)]
struct Context {
    depth: usize,
    quote: u8,
    escaped: bool,
}

impl Context {
    fn at_top(&mut self, byte: u8) -> bool {
        if self.escaped {
            self.escaped = false;
        } else if byte == b'\\' {
            self.escaped = true;
        } else if self.quote != 0 {
            if byte == self.quote {
                self.quote = 0;
            }
        } else {
            match byte {
                b'\'' | b'"' => self.quote = byte,
                b'(' => self.depth += 1,
                b')' => self.depth = self.depth.saturating_sub(1),
                _ => return self.depth == 0,
            }
        }
        false
    }

    fn complete(&self) -> bool {
        self.quote == 0 && self.depth == 0 && !self.escaped
    }
}

pub(super) fn parts(text: &str, delimiter: u8) -> impl Iterator<Item = &str> {
    fields(text, delimiter).filter(|s| !s.is_empty())
}

// A missing comma-separated layer invalidates the whole declaration.
pub(super) fn fields(text: &str, delimiter: u8) -> impl Iterator<Item = &str> {
    let mut context = Context::default();
    // str::split asks the predicate about each character in order.
    text.split(move |c: char| {
        let byte = u8::try_from(c as u32).unwrap_or(0);
        context.at_top(byte) && if delimiter == b' ' { byte.is_ascii_whitespace() } else { byte == delimiter }
    })
    .map(str::trim)
}

fn annotation(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    matches!(lower.as_str(), "auto layout" | "inside auto layout" | "layout properties")
        || ["identical to ", "same as ", "or ", "note:"].iter().any(|prefix| lower.starts_with(prefix))
}

struct Reader<'a> {
    blocks: Vec<Block<'a>>,
    current: Block<'a>,
    keys: BTreeSet<String>,
    label: Option<&'a str>,
    in_rule: bool,
    declarations: usize,
    syntax: bool,
}

impl<'a> Reader<'a> {
    fn finish(&mut self) {
        if !self.current.props.is_empty() {
            self.blocks.push(std::mem::take(&mut self.current));
            self.keys.clear();
        }
    }

    fn declaration(&mut self, text: &'a str) -> Option<()> {
        if text.trim().is_empty() {
            return Some(());
        }
        let (key, value) = text.trim().split_once(':')?;
        let key = key.trim();
        if key.is_empty() || key.len() > 128 || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') || value.trim().is_empty() {
            return None;
        }
        let key = key.to_ascii_lowercase();
        if let Some(name) = self.label.take() {
            // Design notes between properties are common. A layer heading starts another box
            // when a recognized declaration follows it or it restarts a property.
            if !self.current.props.is_empty() && (super::supported_property(&key) || self.keys.contains(&key)) {
                self.finish();
            }
            if self.current.props.is_empty() {
                self.current.name = name;
            }
        }
        self.declarations += 1;
        if self.declarations > 32768 || self.blocks.len() >= 2048 {
            return None;
        }
        self.keys.insert(key.clone());
        self.current.props.push((key, value.trim()));
        Some(())
    }
}

// Mask comments within declarations without splitting the declaration or joining tokens.
// Keep standalone headings for Reader, and never rewrite a quoted string or data URL.
pub(super) fn without_inline_comments(text: &str) -> std::borrow::Cow<'_, str> {
    use std::borrow::Cow;
    if text.len() > MAX_BYTES || !text.contains("/*") {
        return Cow::Borrowed(text);
    }
    let mut out = String::new();
    let mut context = Context::default();
    let (mut start, mut i) = (0, 0);
    let mut in_declaration = false;
    let mut url_depth = None;
    let bytes = text.as_bytes();
    while i < bytes.len() {
        let b = bytes[i];
        let literal = context.quote != 0 || context.escaped;
        if !literal && url_depth.is_none() && b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            let Some(end) = text[i + 2..].find("*/") else { return Cow::Borrowed(text) };
            if in_declaration || context.depth > 0 {
                out.push_str(&text[start..i]);
                out.push(' ');
                start = i + end + 4;
            }
            i += end + 4;
            continue;
        }
        if context.at_top(b) {
            match b {
                b';' | b'{' | b'}' => in_declaration = false,
                _ if !b.is_ascii_whitespace() => in_declaration = true,
                _ => {}
            }
        } else if !literal {
            if b == b'(' && url_depth.is_none() && bytes[i.saturating_sub(3)..i].eq_ignore_ascii_case(b"url") {
                url_depth = Some(context.depth);
            } else if url_depth.is_some_and(|depth| context.depth < depth) {
                url_depth = None;
            }
        }
        i += 1;
    }
    if start == 0 {
        return Cow::Borrowed(text);
    }
    out.push_str(&text[start..]);
    Cow::Owned(out)
}

pub(super) fn read(text: &str) -> Option<Vec<Block<'_>>> {
    if text.len() > MAX_BYTES || !text.contains([';', '{']) {
        return None;
    }
    let mut r =
        Reader { blocks: Vec::new(), current: Block::default(), keys: BTreeSet::new(), label: None, in_rule: false, declarations: 0, syntax: false };
    let bytes = text.as_bytes();
    let (mut start, mut i) = (0, 0);
    let mut line_has_content = false;
    let mut context = Context::default();
    while i < bytes.len() {
        let b = bytes[i];
        if context.at_top(b) {
            match b {
                b'/' if bytes.get(i + 1) == Some(&b'*') => {
                    let end = i + 2 + text[i + 2..].find("*/")?;
                    // Inline comments have already been replaced with whitespace.
                    r.declaration(&text[start..i])?;
                    let comment = text[i + 2..end].trim();
                    if !r.in_rule && !comment.is_empty() && comment.len() <= 512 && !annotation(comment) && !line_has_content {
                        r.label = Some(comment);
                    }
                    line_has_content = true;
                    i = end + 2;
                    start = i;
                    continue;
                }
                b'{' if !r.in_rule => {
                    let selector = text[start..i].trim();
                    if selector.is_empty() || selector.len() > 512 || selector.starts_with('@') || selector.contains([';', '"', '\'', '=']) {
                        return None;
                    }
                    r.finish();
                    r.current.name = r.label.take().unwrap_or(selector);
                    r.in_rule = true;
                    r.syntax = true;
                    start = i + 1;
                }
                b';' | b'}' => {
                    r.declaration(&text[start..i])?;
                    if b == b'}' {
                        if !r.in_rule {
                            return None;
                        }
                        r.finish();
                        r.in_rule = false;
                    }
                    r.syntax = true;
                    start = i + 1;
                }
                b'{' => return None,
                _ => {}
            }
        }
        if b == b'\n' {
            line_has_content = false;
        } else if !b.is_ascii_whitespace() {
            line_has_content = true;
        }
        i += 1;
    }
    if !context.complete() || r.in_rule {
        return None;
    }
    r.declaration(&text[start..])?;
    r.finish();
    let design_value = |key: &str, v: &str| match key {
        "position" => matches!(v, "absolute" | "relative" | "static" | "fixed" | "sticky"),
        "display" => matches!(v, "flex" | "inline-flex" | "block" | "grid" | "inline-block" | "none"),
        "left" | "top" | "width" | "height" | "font-size" | "border-radius" => {
            v == "auto"
                || v.starts_with("calc(")
                || v.starts_with("var(")
                || v.split_ascii_whitespace().next().is_some_and(|n| {
                    super::px(n).is_some()
                        || (matches!(key, "width" | "height" | "left" | "top") && super::number(n).is_some())
                        || n.strip_suffix('%').and_then(super::number).is_some()
                })
        }
        "color" | "background-color" | "background" | "background-image" => {
            super::css_color(v).is_some()
                || v == "none"
                || v.starts_with("var(")
                || parts(v, b' ').any(|t| t.starts_with("url("))
                || v.contains("gradient(")
        }
        "content" => super::quoted(v).len() < v.len(),
        "font-style" | "text-transform" | "text-decoration" | "text-decoration-line" => {
            super::typography::apply(&mut Default::default(), key, v).is_some()
        }
        "font-family" => v.starts_with(['\'', '"']) || r.declarations > 1,
        "text-align" => matches!(v, "left" | "start" | "center" | "right" | "end" | "justify"),
        "letter-spacing" => v == "normal" || super::px(v).is_some() || v.strip_suffix("em").and_then(super::number).is_some(),
        "font-weight" => matches!(v, "normal" | "bold") || v.parse::<u16>().is_ok_and(|n| (1..=1000).contains(&n)),
        "border" | "box-shadow" => parts(v, b' ').any(|token| super::px(token).is_some()),
        "padding" => super::sides(v).is_some(),
        "padding-left" | "padding-right" | "padding-top" | "padding-bottom" | "column-gap" | "row-gap" => super::px(v).is_some_and(|n| n >= 0.0),
        "visibility" => matches!(v, "visible" | "hidden"),
        "filter" | "backdrop-filter" => v == "none" || super::paint::function(v, "blur").and_then(super::px).is_some(),
        "line-height" => v == "normal" || super::px(v).or_else(|| super::number(v.trim_end_matches('%'))).is_some_and(|n| n >= 0.0),
        "opacity" => super::number(v.trim_end_matches('%')).is_some(),
        _ => false,
    };
    (r.syntax && r.blocks.iter().any(|b| b.props.iter().any(|(key, v)| design_value(key, v)))).then_some(r.blocks)
}
