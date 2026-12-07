//! A forgiving HTML reader: enough of the HTML parsing rules to turn real pages (and the markup a
//! server-rendered app sends) into an element tree. Unknown tags are kept, stray end tags are
//! dropped, unclosed elements close at their parent's end, and the usual optional end tags
//! (`p`, `li`, `td`…) close themselves. Scripts are dropped; `<svg>` keeps its source.

/// The most elements kept; the rest of the page is left out (with a note).
pub(super) const MAX_ELEMENTS: usize = 20_000;
/// The deepest nesting kept; deeper start tags are read as text containers of their parent.
const MAX_DEPTH: usize = 128;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Child {
    Element(Element),
    Text(String),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Element {
    /// Lower case; `#root` for the document itself.
    pub tag: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Child>,
    /// `<svg>`: its source, start and end tags included.
    pub raw: Option<String>,
}

impl Element {
    fn new(tag: &str, attrs: Vec<(String, String)>) -> Self {
        Self { tag: tag.to_string(), attrs, children: Vec::new(), raw: None }
    }

    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    pub fn classes(&self) -> impl Iterator<Item = &str> {
        self.attr("class").unwrap_or("").split_ascii_whitespace()
    }

    /// Every element in and under this one, depth first.
    pub fn walk<'a>(&'a self, f: &mut dyn FnMut(&'a Element)) {
        f(self);
        for c in &self.children {
            if let Child::Element(e) = c {
                e.walk(f);
            }
        }
    }

    /// The first element named `tag` in and under this one.
    pub fn find(&self, tag: &str) -> Option<&Element> {
        if self.tag == tag {
            return Some(self);
        }
        self.children.iter().find_map(|c| match c {
            Child::Element(e) => e.find(tag),
            Child::Text(_) => None,
        })
    }

    /// The text in and under this one, as it stands in the source.
    pub fn text(&self) -> String {
        let mut out = String::new();
        for c in &self.children {
            match c {
                Child::Text(t) => out.push_str(t),
                Child::Element(e) => out.push_str(&e.text()),
            }
        }
        out
    }
}

/// The parsed page and whether it was cut short at [`MAX_ELEMENTS`].
pub(super) struct Parsed {
    pub root: Element,
    pub truncated: bool,
}

const VOID: &[&str] = &["area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source", "track", "wbr"];
/// Elements whose content is text up to their own end tag.
const RAW: &[&str] = &["script", "style", "title", "textarea", "noscript", "template", "svg", "iframe", "xmp", "noembed", "noframes"];
/// Start tags that close an open `p`.
const CLOSES_P: &[&str] = &[
    "address",
    "article",
    "aside",
    "blockquote",
    "details",
    "dialog",
    "div",
    "dl",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hgroup",
    "hr",
    "main",
    "menu",
    "nav",
    "ol",
    "p",
    "pre",
    "section",
    "table",
    "ul",
];

/// Read `src` into an element tree under a `#root` element.
pub(super) fn parse(src: &str) -> Parsed {
    let mut stack: Vec<Element> = vec![Element::new("#root", Vec::new())];
    let mut count = 0usize;
    let mut truncated = false;
    let mut i = 0;
    let bytes = src.as_bytes();
    while i < src.len() {
        let Some(lt) = src[i..].find('<').map(|o| i + o) else {
            push_text(&mut stack, &src[i..]);
            break;
        };
        if lt > i {
            push_text(&mut stack, &src[i..lt]);
        }
        i = lt;
        let rest = &src[i..];
        if rest.starts_with("<!--") {
            i = rest.strip_prefix("<!--").and_then(|r| r.find("-->")).map_or(src.len(), |e| i + 4 + e + 3);
        } else if rest.starts_with("<!") || rest.starts_with("<?") {
            i = rest.find('>').map_or(src.len(), |e| i + e + 1);
        } else if rest.starts_with("</") {
            let (name, end) = tag_name(src, i + 2);
            i = src[end..].find('>').map_or(src.len(), |e| end + e + 1);
            if !name.is_empty() {
                close(&mut stack, &name);
            }
        } else if bytes.get(i + 1).is_some_and(u8::is_ascii_alphabetic) {
            let (name, after_name) = tag_name(src, i + 1);
            let (attrs, self_closing, end) = attributes(src, after_name);
            let start = i;
            i = end;
            if count >= MAX_ELEMENTS {
                truncated = true;
                break;
            }
            count += 1;
            implied_ends(&mut stack, &name);
            let mut el = Element::new(&name, attrs);
            if RAW.contains(&name.as_str()) && !self_closing {
                let close_at = find_end_tag(src, i, &name);
                let content = &src[i..close_at];
                let after = src[close_at..].find('>').map_or(src.len(), |e| close_at + e + 1);
                match name.as_str() {
                    "svg" => el.raw = Some(src[start..after].to_string()),
                    "style" | "title" | "textarea" | "xmp" => el.children.push(Child::Text(content.to_string())),
                    _ => {}
                }
                i = after;
                append(&mut stack, el);
            } else if VOID.contains(&name.as_str()) || self_closing || stack.len() > MAX_DEPTH {
                append(&mut stack, el);
            } else {
                stack.push(el);
            }
        } else {
            push_text(&mut stack, "<");
            i += 1;
        }
    }
    while stack.len() > 1 {
        pop(&mut stack);
    }
    let root = stack.pop().unwrap_or_default();
    Parsed { root, truncated }
}

/// The lower-case tag name starting at `at`, and where it ends.
fn tag_name(src: &str, at: usize) -> (String, usize) {
    let end = src[at..].find(|c: char| c.is_whitespace() || c == '>' || c == '/').map_or(src.len(), |e| at + e);
    (src[at..end].to_ascii_lowercase(), end)
}

/// The attributes from `at` to the end of the tag: (attributes, whether it ends in `/>`, the
/// index after `>`).
fn attributes(src: &str, mut at: usize) -> (Vec<(String, String)>, bool, usize) {
    let b = src.as_bytes();
    let mut attrs: Vec<(String, String)> = Vec::new();
    let mut self_closing = false;
    loop {
        while b.get(at).is_some_and(u8::is_ascii_whitespace) {
            at += 1;
        }
        match b.get(at) {
            None => return (attrs, self_closing, src.len()),
            Some(b'>') => return (attrs, self_closing, at + 1),
            Some(b'/') => {
                self_closing = b.get(at + 1) == Some(&b'>');
                at += 1;
                continue;
            }
            _ => {}
        }
        let name_end = src[at..].find(|c: char| c.is_whitespace() || c == '=' || c == '>' || c == '/').map_or(src.len(), |e| at + e);
        let name = src[at..name_end].to_ascii_lowercase();
        at = name_end.max(at + 1);
        while b.get(at).is_some_and(u8::is_ascii_whitespace) {
            at += 1;
        }
        let mut value = String::new();
        if b.get(at) == Some(&b'=') {
            at += 1;
            while b.get(at).is_some_and(u8::is_ascii_whitespace) {
                at += 1;
            }
            match b.get(at) {
                Some(&q @ (b'"' | b'\'')) => {
                    let end = src[at + 1..].find(q as char).map_or(src.len(), |e| at + 1 + e);
                    value = decode(&src[at + 1..end]);
                    at = (end + 1).min(src.len());
                }
                _ => {
                    let end = src[at..].find(|c: char| c.is_whitespace() || c == '>').map_or(src.len(), |e| at + e);
                    value = decode(&src[at..end]);
                    at = end;
                }
            }
        }
        if !name.is_empty() && !attrs.iter().any(|(k, _)| *k == name) {
            attrs.push((name, value));
        }
    }
}

/// Where `</name` starts at or after `from` (any case), else the end of `src`.
fn find_end_tag(src: &str, from: usize, name: &str) -> usize {
    let lower = src[from..].to_ascii_lowercase();
    let needle = format!("</{name}");
    let mut at = 0;
    while let Some(o) = lower[at..].find(&needle) {
        let end = at + o + needle.len();
        if lower.as_bytes().get(end).is_none_or(|c| c.is_ascii_whitespace() || *c == b'>' || *c == b'/') {
            return from + at + o;
        }
        at = end;
    }
    src.len()
}

fn push_text(stack: &mut [Element], text: &str) {
    if text.is_empty() {
        return;
    }
    let decoded = decode(text);
    if let Some(top) = stack.last_mut() {
        if let Some(Child::Text(t)) = top.children.last_mut() {
            t.push_str(&decoded);
        } else {
            top.children.push(Child::Text(decoded));
        }
    }
}

fn append(stack: &mut [Element], el: Element) {
    if let Some(top) = stack.last_mut() {
        top.children.push(Child::Element(el));
    }
}

fn pop(stack: &mut Vec<Element>) {
    if stack.len() > 1
        && let Some(el) = stack.pop()
    {
        append(stack, el);
    }
}

/// Close the innermost open `name` and everything opened inside it; a stray end tag is dropped.
fn close(stack: &mut Vec<Element>, name: &str) {
    if let Some(at) = stack.iter().rposition(|e| e.tag == name)
        && at > 0
    {
        while stack.len() > at {
            pop(stack);
        }
    }
}

/// Close what a start tag `name` ends on its own: an open `p` before a block, a list item before
/// the next, a table cell before the next cell or row.
fn implied_ends(stack: &mut Vec<Element>, name: &str) {
    let top = |s: &Vec<Element>| s.last().map(|e| e.tag.clone()).unwrap_or_default();
    if CLOSES_P.contains(&name) && top(stack) == "p" {
        pop(stack);
    }
    let close_to = |stack: &mut Vec<Element>, items: &[&str], fence: &[&str]| {
        let found = stack.iter().rposition(|e| items.contains(&e.tag.as_str()) || fence.contains(&e.tag.as_str()));
        if let Some(at) = found
            && items.contains(&stack[at].tag.as_str())
            && at > 0
        {
            while stack.len() > at {
                pop(stack);
            }
        }
    };
    match name {
        "li" => close_to(stack, &["li"], &["ul", "ol", "menu"]),
        "dt" | "dd" => close_to(stack, &["dt", "dd"], &["dl"]),
        "option" => close_to(stack, &["option"], &["select", "datalist"]),
        "td" | "th" => close_to(stack, &["td", "th"], &["tr", "table"]),
        "tr" => close_to(stack, &["tr", "td", "th"], &["table", "tbody", "thead", "tfoot"]),
        "tbody" | "thead" | "tfoot" => close_to(stack, &["tbody", "thead", "tfoot", "tr", "td", "th"], &["table"]),
        _ => {}
    }
}

/// Text with its character references (`&amp;`, `&#169;`, `&#xA9;` and the common names) read.
pub(super) fn decode(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let end = rest[1..].find(|c: char| !(c.is_ascii_alphanumeric() || c == '#')).map_or(rest.len(), |e| e + 1);
        let name = &rest[1..end];
        let ch = if let Some(num) = name.strip_prefix('#') {
            let n = if let Some(hex) = num.strip_prefix('x').or_else(|| num.strip_prefix('X')) {
                u32::from_str_radix(hex, 16).ok()
            } else {
                num.parse().ok()
            };
            n.map(|n| char::from_u32(n).unwrap_or('\u{FFFD}'))
        } else {
            named(name)
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = rest.get(end..).unwrap_or("");
                rest = rest.strip_prefix(';').unwrap_or(rest);
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn named(name: &str) -> Option<char> {
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{A0}',
        "copy" => '©',
        "reg" => '®',
        "trade" => '™',
        "mdash" => '—',
        "ndash" => '–',
        "hellip" => '…',
        "lsquo" => '‘',
        "rsquo" => '’',
        "ldquo" => '“',
        "rdquo" => '”',
        "laquo" => '«',
        "raquo" => '»',
        "middot" => '·',
        "bull" => '•',
        "times" => '×',
        "divide" => '÷',
        "euro" => '€',
        "pound" => '£',
        "yen" => '¥',
        "cent" => '¢',
        "deg" => '°',
        "plusmn" => '±',
        "larr" => '←',
        "rarr" => '→',
        "uarr" => '↑',
        "darr" => '↓',
        "check" => '✓',
        "star" => '☆',
        "hearts" => '♥',
        "zwj" => '\u{200D}',
        "zwnj" => '\u{200C}',
        "shy" => '\u{AD}',
        "ensp" => '\u{2002}',
        "emsp" => '\u{2003}',
        "thinsp" => '\u{2009}',
        _ => return None,
    })
}
