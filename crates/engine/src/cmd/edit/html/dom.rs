//! The element tree of an HTML page or fragment, built on craft-html's tokenizer. Scripts never
//! run; what is not laid out (scripts, forms' controls, media) is left out and noted.
use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

use craft_html::{Lexer, Options, Tag, Token, escape_dq, unescape};

use super::Notes;

pub(super) const MAX_ELEMENTS: usize = 5_000;
pub(super) const MAX_DEPTH: usize = 64;
/// The elements every page has, tags or not.
pub(super) const HTML: usize = 0;
pub(super) const BODY: usize = 1;

pub(super) enum Child {
    Text(String),
    El(usize),
}

#[derive(Default)]
pub(super) struct Element {
    pub tag: String,
    pub id: String,
    pub classes: Vec<String>,
    pub attrs: BTreeMap<String, String>,
    pub parent: Option<usize>,
    pub children: Vec<Child>,
    /// The element before it in its parent, and its place among the parent's elements (from 1).
    pub prev: Option<usize>,
    pub nth: usize,
    /// An `svg` element's own markup, for the SVG importer.
    pub svg: Option<String>,
}

impl Element {
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.get(name).map(String::as_str)
    }

    /// The element as a person names it: `p.note`, `div#hero`.
    pub fn label(&self) -> String {
        let more = if self.id.is_empty() { self.classes.first().map(|c| format!(".{c}")) } else { Some(format!("#{}", self.id)) };
        format!("{}{}", self.tag, more.unwrap_or_default()).chars().take(60).collect()
    }

    fn take_attrs(&mut self, tag: &Tag<'_>) {
        for (name, value) in tag.attributes() {
            // Of an attribute written twice the first counts.
            let Entry::Vacant(free) = self.attrs.entry(name.to_ascii_lowercase()) else { continue };
            match free.key().as_str() {
                "id" => self.id = value.trim().to_string(),
                "class" => self.classes = value.split_ascii_whitespace().map(str::to_string).collect(),
                _ => {}
            }
            free.insert(value);
        }
    }
}

pub(super) struct Dom {
    pub els: Vec<Element>,
    pub css: String,
    /// The source has a `<body>` of its own: a page, not a fragment.
    pub is_page: bool,
}

impl Dom {
    pub fn child_elements(&self, el: usize) -> impl DoubleEndedIterator<Item = usize> + '_ {
        self.els.get(el).into_iter().flat_map(|e| &e.children).filter_map(|c| if let Child::El(i) = c { Some(*i) } else { None })
    }
}

fn is_void(tag: &str) -> bool {
    matches!(tag, "area" | "base" | "br" | "col" | "embed" | "hr" | "img" | "input" | "link" | "meta" | "param" | "source" | "track" | "wbr")
}

/// Elements whose content is not laid out.
fn is_left_out(tag: &str) -> bool {
    matches!(tag, "script" | "noscript" | "template" | "iframe" | "video" | "audio" | "canvas" | "object" | "select" | "textarea" | "math")
}

/// Open elements a start tag closes, up to one of the `within` elements.
fn implied_ends(tag: &str) -> (&'static [&'static str], &'static [&'static str]) {
    match tag {
        "li" => (&["li"], &["ul", "ol"]),
        "dt" | "dd" => (&["dt", "dd"], &["dl"]),
        "tr" => (&["tr"], &["table"]),
        "td" | "th" => (&["td", "th"], &["tr", "table"]),
        "tbody" | "thead" | "tfoot" => (&["tbody", "thead", "tfoot"], &["table"]),
        "address" | "article" | "aside" | "blockquote" | "div" | "dl" | "fieldset" | "figure" | "footer" | "form" | "h1" | "h2" | "h3" | "h4"
        | "h5" | "h6" | "header" | "hr" | "main" | "nav" | "ol" | "p" | "pre" | "section" | "table" | "ul" => (&["p"], &["button", "td", "th"]),
        _ => (&[], &[]),
    }
}

struct Builder<'n> {
    dom: Dom,
    /// The open elements, outermost first.
    open: Vec<usize>,
    notes: &'n mut Notes,
}

impl Builder<'_> {
    fn tag(&self, el: usize) -> &str {
        self.dom.els.get(el).map_or("", |e| e.tag.as_str())
    }

    fn close(&mut self, names: &[&str], within: &[&str]) {
        for (i, el) in self.open.iter().enumerate().skip(2).rev() {
            if names.contains(&self.tag(*el)) {
                self.open.truncate(i);
                return;
            }
            if within.contains(&self.tag(*el)) {
                return;
            }
        }
    }

    fn text(&mut self, mut text: String) {
        let Some(e) = self.open.last().and_then(|i| self.dom.els.get_mut(*i)) else { return };
        // The line break after `<pre>` is not part of it.
        if e.tag == "pre" && e.children.is_empty() {
            let line = text.strip_prefix("\r\n").or_else(|| text.strip_prefix('\n')).map(str::to_string);
            text = line.unwrap_or(text);
        }
        if let Some(Child::Text(t)) = e.children.last_mut() {
            t.push_str(&text);
        } else {
            e.children.push(Child::Text(text));
        }
    }

    fn element(&mut self, tag: &Tag<'_>, svg: Option<String>) -> Result<(), String> {
        let (names, within) = implied_ends(&tag.name);
        self.close(names, within);
        if self.dom.els.len() >= MAX_ELEMENTS {
            return Err(format!("the HTML has more than {MAX_ELEMENTS} elements: split it into several calls"));
        }
        let parent = self.open.last().copied().unwrap_or(BODY);
        let index = self.dom.els.len();
        let prev = self.dom.child_elements(parent).next_back();
        let nth = prev.and_then(|p| self.dom.els.get(p)).map_or(1, |p| p.nth + 1);
        let holds = svg.is_none() && !is_void(&tag.name);
        let mut e = Element { tag: tag.name.clone(), parent: Some(parent), prev, nth, svg, ..Element::default() };
        e.take_attrs(tag);
        self.dom.els.push(e);
        if let Some(p) = self.dom.els.get_mut(parent) {
            p.children.push(Child::El(index));
        }
        if holds {
            self.open.push(index);
            if self.open.len() > MAX_DEPTH {
                return Err(format!("the HTML nests elements more than {MAX_DEPTH} deep"));
            }
        }
        Ok(())
    }
}

/// The markup of the `svg` element whose start tag was just read, up to its end tag.
fn svg_markup(lexer: &mut Lexer<'_, '_>, src: &str, tag: &Tag<'_>) -> String {
    let mut out = String::from("<svg");
    let mut seen = std::collections::BTreeSet::new();
    for (name, value) in
        tag.attributes().filter(|(n, _)| !matches!(n.to_ascii_lowercase().as_str(), "class" | "style" | "width" | "height" | "color"))
    {
        // XML refuses an attribute written twice.
        if !seen.insert(name.to_string()) {
            continue;
        }
        out.push_str(&format!(" {name}=\"{}\"", escape_dq(&value)));
    }
    if !tag.has("xmlns") {
        out.push_str(" xmlns=\"http://www.w3.org/2000/svg\"");
    }
    out.push('>');
    let start = lexer.pos();
    let mut end = start;
    let mut depth = usize::from(!tag.self_close);
    while depth > 0 {
        end = lexer.pos();
        match lexer.next() {
            Some(Token::Start(t)) if matches!(t.name.as_str(), "style" | "script") && !t.self_close => {
                let _ = lexer.raw_content(&t.name);
            }
            Some(Token::Start(t)) if t.name == "svg" && !t.self_close => depth += 1,
            Some(Token::End(n)) if n == "svg" => depth -= 1,
            Some(_) => {}
            None => {
                end = src.len();
                break;
            }
        }
    }
    out.push_str(src.get(start..end).unwrap_or(""));
    out.push_str("</svg>");
    out
}

/// Skip the content of the `name` element whose start tag was just read. Elements of the same name
/// nest, except in those that hold plain text.
fn skip(lexer: &mut Lexer<'_, '_>, name: &str) {
    if matches!(name, "script" | "noscript" | "iframe" | "textarea") {
        let _ = lexer.raw_content(name);
        return;
    }
    let mut depth = 1;
    while depth > 0 {
        match lexer.next() {
            Some(Token::Start(t)) if matches!(t.name.as_str(), "style" | "script") && !t.self_close => {
                let _ = lexer.raw_content(&t.name);
            }
            Some(Token::Start(t)) if t.name == name && !t.self_close => depth += 1,
            Some(Token::End(n)) if n == name => depth -= 1,
            Some(_) => {}
            None => return,
        }
    }
}

pub(super) fn parse(src: &str, notes: &mut Notes) -> Result<Dom, String> {
    let root = |tag: &str, parent| Element { tag: tag.into(), parent, nth: 1, ..Element::default() };
    let mut els = vec![root("html", None), root("body", Some(HTML))];
    if let Some(html) = els.first_mut() {
        html.children.push(Child::El(BODY));
    }
    let mut b = Builder { dom: Dom { els, css: String::new(), is_page: false }, open: vec![HTML, BODY], notes };
    let mut lexer = Lexer::with(src, Options { drop: &["title"], ..Options::default() });
    while let Some(token) = lexer.next() {
        let tag = match token {
            Token::Text(t) => {
                b.text(unescape(t));
                continue;
            }
            Token::End(name) => {
                if !matches!(name.as_str(), "html" | "body") {
                    b.close(&[name.as_str()], &[]);
                }
                continue;
            }
            Token::Start(tag) => tag,
        };
        match tag.name.as_str() {
            "html" | "body" => {
                let page = tag.name == "body";
                b.dom.is_page |= page;
                if let Some(e) = b.dom.els.get_mut(if page { BODY } else { HTML }) {
                    e.take_attrs(&tag);
                }
            }
            "style" => {
                b.dom.css.push_str(lexer.raw_content("style"));
                b.dom.css.push('\n');
            }
            "link" if tag.attr("rel").is_some_and(|r| r.to_ascii_lowercase().contains("stylesheet")) => {
                b.notes.add("a linked style sheet is not loaded: put its CSS in a <style> element", &tag.attr("href").unwrap_or_default());
            }
            "head" | "meta" | "link" | "base" | "title" | "wbr" | "col" | "colgroup" | "source" | "track" | "param" => {}
            "svg" => {
                let markup = svg_markup(&mut lexer, src, &tag);
                b.element(&tag, Some(markup))?;
            }
            name if is_left_out(name) => {
                b.notes.add(&format!("<{name}> is left out"), "");
                if !tag.self_close {
                    skip(&mut lexer, name);
                }
            }
            "input" | "embed" => b.notes.add(&format!("<{}> is left out", tag.name), ""),
            _ => b.element(&tag, None)?,
        }
    }
    Ok(b.dom)
}
