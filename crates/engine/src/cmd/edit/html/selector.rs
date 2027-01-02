//! Style rules and the selectors that pick their elements: type, class, id, `*`, descendant,
//! child and next-sibling combinators, and the structural pseudo-classes. A selector with
//! anything else is left out whole and noted, never matched loosely.
use super::dom::{Dom, Element, HTML};
use super::{Notes, parts, pieces};

const MAX_RULES: usize = 5_000;
/// Selector tests one page may take.
const MAX_WORK: usize = 60_000_000;

/// CSS counts only these as white space; a no-break space is part of a name.
const SPACE: [char; 5] = [' ', '\t', '\n', '\r', '\x0c'];

#[derive(Clone, Copy, PartialEq)]
enum Combinator {
    Descendant,
    Child,
    Next,
}

enum Pseudo {
    Root,
    Link,
    Last,
    /// `:nth-child(an+b)`, `:first-child` as 0n+1.
    Nth(i64, i64),
}

#[derive(Default)]
struct Compound {
    tag: Option<String>,
    ids: Vec<String>,
    classes: Vec<String>,
    pseudo: Vec<Pseudo>,
    /// The pseudo-classes as written: `:only-child` is one, tested as two.
    pseudo_count: usize,
}

pub(super) struct Selector {
    /// Each compound with how it relates to the one before it.
    chain: Vec<(Combinator, Compound)>,
    pub weight: (u32, u32, u32),
}

fn name_end(s: &str) -> usize {
    s.find(|c: char| !(c.is_alphanumeric() || c == '-' || c == '_' || !c.is_ascii())).unwrap_or(s.len())
}

fn nth(arg: &str) -> Option<Pseudo> {
    let a: String = arg.chars().filter(|c| !SPACE.contains(c)).collect::<String>().to_ascii_lowercase();
    let (n, b) = match a.as_str() {
        "odd" => (2, 1),
        "even" => (2, 0),
        s => match s.split_once('n') {
            Some((n, b)) => {
                let n = match n {
                    "" | "+" => 1,
                    "-" => -1,
                    n => n.parse::<i32>().ok()?,
                };
                (n, if b.is_empty() { 0 } else { b.parse::<i32>().ok()? })
            }
            None => (0, s.parse::<i32>().ok()?),
        },
    };
    Some(Pseudo::Nth(n.into(), b.into()))
}

impl Compound {
    fn parse(text: &str) -> Option<Self> {
        let mut c = Compound::default();
        let mut rest = text;
        if let Some(r) = rest.strip_prefix('*') {
            rest = r;
        } else {
            let end = name_end(rest);
            if end > 0 {
                c.tag = Some(rest.get(..end)?.to_ascii_lowercase());
                rest = rest.get(end..)?;
            }
        }
        while let Some(kind) = rest.chars().next() {
            let body = rest.get(1..).filter(|_| kind.is_ascii())?;
            let end = name_end(body);
            let name = body.get(..end).filter(|n| !n.is_empty())?;
            rest = body.get(end..)?;
            match kind {
                '.' => c.classes.push(name.to_string()),
                '#' => c.ids.push(name.to_string()),
                ':' => c.pseudo.extend(match name {
                    "root" => vec![Pseudo::Root],
                    "link" => vec![Pseudo::Link],
                    "first-child" => vec![Pseudo::Nth(0, 1)],
                    "last-child" => vec![Pseudo::Last],
                    "only-child" => vec![Pseudo::Nth(0, 1), Pseudo::Last],
                    "nth-child" => {
                        let (arg, after) = rest.strip_prefix('(')?.split_once(')')?;
                        rest = after;
                        vec![nth(arg)?]
                    }
                    _ => return None,
                }),
                _ => return None,
            }
            c.pseudo_count += usize::from(kind == ':');
        }
        Some(c)
    }

    /// Counts its tests in `work` before it makes them, and makes none once that is used up.
    fn matches(&self, dom: &Dom, i: usize, e: &Element, work: &mut usize) -> bool {
        // Eight comparisons of names or places cost about what one step along the tree does.
        let names = self.classes.len().saturating_mul(e.classes.len()).saturating_add(self.ids.len()).saturating_add(self.pseudo.len());
        *work = work.saturating_add(1).saturating_add(names / 8);
        *work <= MAX_WORK
            && self.tag.as_ref().is_none_or(|t| *t == e.tag)
            && self.ids.iter().all(|id| *id == e.id)
            && self.classes.iter().all(|c| e.classes.contains(c))
            && self.pseudo.iter().all(|p| match p {
                Pseudo::Root => i == HTML,
                Pseudo::Link => e.attr("href").is_some(),
                Pseudo::Last => e.parent.is_none_or(|p| dom.child_elements(p).next_back() == Some(i)),
                Pseudo::Nth(a, b) => {
                    let off = e.nth as i64 - b;
                    if *a == 0 { off == 0 } else { off % a == 0 && off / a >= 0 }
                }
            })
    }
}

impl Selector {
    fn parse(text: &str) -> Option<Self> {
        // Combinators stand alone between spaces, except inside `:nth-child(2n + 1)`.
        let mut spaced = String::new();
        let mut depth = 0;
        for c in text.chars() {
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                _ => {}
            }
            if depth == 0 && matches!(c, '>' | '+') {
                spaced.extend([' ', c, ' ']);
            } else if depth == 0 || !SPACE.contains(&c) {
                spaced.push(c);
            }
        }
        let mut chain = Vec::new();
        let mut how = Combinator::Descendant;
        let mut weight = (0, 0, 0);
        for word in spaced.split(SPACE).filter(|w| !w.is_empty()) {
            match word {
                ">" | "+" if chain.is_empty() || how != Combinator::Descendant => return None,
                ">" => how = Combinator::Child,
                "+" => how = Combinator::Next,
                word => {
                    let c = Compound::parse(word)?;
                    weight.0 += c.ids.len() as u32;
                    weight.1 += (c.classes.len() + c.pseudo_count) as u32;
                    weight.2 += u32::from(c.tag.is_some());
                    chain.push((std::mem::replace(&mut how, Combinator::Descendant), c));
                }
            }
        }
        (how == Combinator::Descendant && (1..=16).contains(&chain.len())).then_some(Self { chain, weight })
    }

    /// Whether the selector picks element `i`. The elements each step may stand on are kept as a
    /// set, so nested descendant steps cost their number times the depth, never their product.
    pub fn matches(&self, dom: &Dom, i: usize, work: &mut usize) -> bool {
        if !self.chain.last().zip(dom.els.get(i)).is_some_and(|((_, last), e)| last.matches(dom, i, e, work)) {
            return false;
        }
        let mut at = vec![i];
        // Each compound's combinator leads to the compound before it.
        let before = self.chain.iter().rev().skip(1).map(|(_, compound)| compound);
        for ((how, _), compound) in self.chain.iter().rev().zip(before) {
            let mut next = std::collections::BTreeSet::new();
            for e in at.iter().filter_map(|i| dom.els.get(*i)) {
                match how {
                    Combinator::Child => next.extend(e.parent),
                    Combinator::Next => next.extend(e.prev),
                    Combinator::Descendant => {
                        let mut up = e.parent;
                        while let Some(p) = up.filter(|p| next.insert(*p)) {
                            up = dom.els.get(p).and_then(|e| e.parent);
                        }
                    }
                }
            }
            at = next.into_iter().filter(|i| dom.els.get(*i).is_some_and(|e| compound.matches(dom, *i, e, work))).collect();
            if at.is_empty() {
                return false;
            }
        }
        true
    }
}

#[derive(Clone)]
pub(super) struct Decl {
    pub name: String,
    pub value: String,
    pub important: bool,
}

/// The declarations of a `style` attribute or a rule's braces.
pub(super) fn declarations(text: &str) -> Vec<Decl> {
    parts(text, b';')
        .filter_map(|d| {
            let (name, value) = d.split_once(':')?;
            let (name, mut value) = (name.trim(), value.trim());
            let mut important = false;
            if let Some((v, bang)) = value.rsplit_once('!')
                && bang.trim().eq_ignore_ascii_case("important")
            {
                (value, important) = (v.trim(), true);
            }
            // Custom properties keep their case.
            let name = if name.starts_with("--") { name.to_string() } else { name.to_ascii_lowercase() };
            (!name.is_empty()).then(|| Decl { name, value: value.to_string(), important })
        })
        .collect()
}

pub(super) struct Rule {
    pub selector: Selector,
    pub decls: std::rc::Rc<[Decl]>,
}

pub(super) fn without_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    let mut quote = None;
    while let Some(c) = rest.chars().next() {
        if quote.is_none() && rest.starts_with("/*") {
            rest = rest.get(2..).and_then(|r| r.split_once("*/")).map_or("", |(_, r)| r);
            out.push(' ');
            continue;
        }
        match quote {
            // A string ends with its line: CSS reads an unclosed quote so.
            Some(q) if c == q || c == '\n' => quote = None,
            None if matches!(c, '"' | '\'') => quote = Some(c),
            _ => {}
        }
        out.push(c);
        rest = rest.get(c.len_utf8()..).unwrap_or("");
    }
    out
}

/// The end of the block whose `{` is just before `from`, and whether it holds blocks of its own.
fn block_end(css: &str, from: usize) -> (usize, bool) {
    let (mut depth, mut nested, mut quote) = (1, false, 0);
    for (i, b) in css.bytes().enumerate().skip(from) {
        match b {
            _ if quote != 0 => {
                if b == quote || b == b'\n' {
                    quote = 0;
                }
            }
            b'"' | b'\'' => quote = b,
            b'{' => (depth, nested) = (depth + 1, true),
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return (i, nested);
                }
            }
            _ => {}
        }
    }
    (css.len(), nested)
}

/// The rules of a style sheet, in order.
pub(super) fn rules(css: &str, notes: &mut Notes) -> Result<Vec<Rule>, String> {
    let css = without_comments(css);
    let mut out = Vec::new();
    let mut pos = 0;
    while let Some(open) = css.get(pos..).and_then(|s| s.find(['{', ';'])).map(|i| i + pos) {
        let head = css.get(pos..open).unwrap_or("").trim_matches(SPACE).trim_start_matches('}').trim_matches(SPACE);
        if css.as_bytes().get(open) == Some(&b';') {
            if head.starts_with('@') && !head.starts_with("@charset") {
                notes.add(&format!("`{}` is ignored", head.split_whitespace().next().unwrap_or("@")), "");
            }
            pos = open + 1;
            continue;
        }
        let (end, nested) = block_end(&css, open + 1);
        pos = end + 1;
        if head.starts_with('@') {
            notes.add(&format!("`{}` rules are ignored", head.split(['(', ' ']).next().unwrap_or("@")), "");
            continue;
        }
        if nested {
            notes.add("a rule with rules nested in it is ignored", head);
            continue;
        }
        let decls: std::rc::Rc<[Decl]> = declarations(css.get(open + 1..end).unwrap_or("")).into();
        for text in pieces(head, b',').map(|t| t.trim_matches(SPACE)).filter(|t| !t.is_empty()) {
            match Selector::parse(text) {
                Some(selector) => out.push(Rule { selector, decls: decls.clone() }),
                None => notes.add("a selector is not supported, so its rule is ignored", text),
            }
            if out.len() > MAX_RULES {
                return Err(format!("the style sheet has more than {MAX_RULES} rules"));
            }
        }
    }
    Ok(out)
}

/// Stop a page whose rules and elements multiply past what a layout needs.
pub(super) fn within_budget(work: usize) -> Result<(), String> {
    if work > MAX_WORK { Err("matching the style rules takes too much work: use fewer rules or shorter selectors".into()) } else { Ok(()) }
}
