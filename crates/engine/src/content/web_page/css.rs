//! The CSS a page is drawn with: style sheets read into rules, the selectors they match, the
//! media queries that apply at the viewport's size, and the lengths in their values.
//!
//! Selectors: type, `.class`, `#id`, `[attr]`, `[attr=value]` (and `~=`, `^=`, `$=`, `*=`),
//! `*`, `:root`, descendant and child combinators. A selector with anything else (sibling
//! combinators, states like `:hover`, structural pseudo-classes, pseudo-elements) never matches,
//! so the rule is left out rather than applied to the wrong elements.

use super::html::Element;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Decl {
    pub name: String,
    pub value: String,
    pub important: bool,
}

#[derive(Clone, Debug)]
pub(super) struct Rule {
    pub selectors: Vec<Selector>,
    pub decls: Vec<Decl>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Compound {
    tag: Option<String>,
    id: Option<String>,
    classes: Vec<String>,
    attrs: Vec<(String, AttrOp, String)>,
    root: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum AttrOp {
    Exists,
    Equals,
    Word,
    Prefix,
    Suffix,
    Contains,
    Dash,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Combinator {
    Descendant,
    Child,
}

/// A complex selector, right-most compound last; each compound but the first with how it relates
/// to the one before it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Selector {
    parts: Vec<(Combinator, Compound)>,
    /// (ids, classes and attributes, types).
    pub specificity: (u32, u32, u32),
}

/// The viewport media queries are evaluated against.
#[derive(Clone, Copy, Debug)]
pub(super) struct Viewport {
    pub width: f64,
    pub height: f64,
}

/// What reading a style sheet found besides its rules.
#[derive(Default)]
pub(super) struct SheetNotes {
    /// `@import` addresses, in order.
    pub imports: Vec<String>,
    /// Rules whose selectors can't be matched on a still page (left out).
    pub unmatched_rules: usize,
}

/// The rules of style sheet `src` that apply at `vp`.
pub(super) fn parse_sheet(src: &str, vp: Viewport, notes: &mut SheetNotes) -> Vec<Rule> {
    let src = strip_comments(src);
    let mut rules = Vec::new();
    parse_block(&src, vp, notes, &mut rules, 0);
    rules
}

fn parse_block(src: &str, vp: Viewport, notes: &mut SheetNotes, rules: &mut Vec<Rule>, depth: usize) {
    let mut rest = src;
    loop {
        rest = rest.trim_start();
        if rest.is_empty() {
            return;
        }
        let Some(at) = find_top(rest, &['{', ';']) else { return };
        let prelude = rest[..at].trim();
        if rest.as_bytes()[at] == b';' {
            if let Some(rest) = prelude.strip_prefix("@import") {
                // A conditional import is read only when its media query matches the viewport.
                let (url, cond) = import_parts(rest);
                if !url.is_empty() && media_matches(cond, vp) {
                    notes.imports.push(url);
                }
            }
            rest = &rest[at + 1..];
            continue;
        }
        let close = matching_brace(rest, at);
        let body = &rest[at + 1..close];
        rest = rest.get(close + 1..).unwrap_or("");
        if let Some(at_rule) = prelude.strip_prefix('@') {
            let name = at_rule.split(|c: char| c.is_whitespace() || c == '(').next().unwrap_or("").to_ascii_lowercase();
            let cond = at_rule[name.len()..].trim();
            let nested = match name.as_str() {
                "media" => media_matches(cond, vp),
                "supports" | "layer" | "container" | "document" | "scope" => true,
                _ => false,
            };
            if nested && depth < 16 {
                parse_block(body, vp, notes, rules, depth + 1);
            }
            continue;
        }
        let decls = parse_decls(body);
        let selectors: Vec<Selector> = split_top(prelude, ',').iter().filter_map(|s| parse_selector(s)).collect();
        if selectors.is_empty() {
            notes.unmatched_rules += 1;
        } else if !decls.is_empty() {
            rules.push(Rule { selectors, decls });
        }
    }
}

/// An `@import`'s address and its media query (`""` when it has none): what follows the address,
/// less a `layer`/`layer(…)` and a `supports(…)` condition (read as met).
fn import_parts(s: &str) -> (String, &str) {
    let s = s.trim();
    let (url, rest) = if s.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("url(")) {
        match s.find(')') {
            Some(end) => (&s[4..end], &s[end + 1..]),
            None => (&s[4..], ""),
        }
    } else if let Some(q) = s.chars().next().filter(|c| *c == '"' || *c == '\'') {
        match s[1..].find(q) {
            Some(end) => (&s[..end + 2], &s[end + 2..]),
            None => (s, ""),
        }
    } else {
        s.split_once(char::is_whitespace).unwrap_or((s, ""))
    };
    let url = url.trim().trim_matches(|c| c == '"' || c == '\'').to_string();
    let mut cond = rest.trim_start();
    loop {
        let lower = cond.to_ascii_lowercase();
        if lower.starts_with("layer(") || lower.starts_with("supports(") {
            let open = cond.find('(').unwrap_or(0);
            cond = match closing_paren(cond, open) {
                Some(close) => cond[close + 1..].trim_start(),
                // Unclosed: the import is malformed, and browsers ignore it.
                None => return (String::new(), ""),
            };
        } else if lower == "layer" || lower.starts_with("layer ") {
            cond = cond[5..].trim_start();
        } else {
            return (url, cond.trim());
        }
    }
}

/// The `)` that closes the `(` at byte `open` of `s`, past nested brackets and quoted text.
fn closing_paren(s: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (i, c) in s.get(open..)?.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match (quote, c) {
            (_, '\\') => escaped = true,
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '(') => depth += 1,
            (None, ')') => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(open + i);
                }
            }
            _ => {}
        }
    }
    None
}

fn strip_comments(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    let mut rest = src;
    while let Some(at) = rest.find("/*") {
        out.push_str(&rest[..at]);
        rest = rest[at + 2..].find("*/").map_or("", |e| &rest[at + 2 + e + 2..]);
    }
    out.push_str(rest);
    out
}

/// The first of `chars` in `s` outside quotes and brackets.
fn find_top(s: &str, chars: &[char]) -> Option<usize> {
    let mut depth = 0i32;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (i, c) in s.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match (quote, c) {
            (_, '\\') => escaped = true,
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '(' | '[') => depth += 1,
            (None, ')' | ']') => depth -= 1,
            (None, c) if depth <= 0 && chars.contains(&c) => return Some(i),
            _ => {}
        }
    }
    None
}

/// The `}` that closes the `{` at `open`, else the end of `s`.
fn matching_brace(s: &str, open: usize) -> usize {
    let mut depth = 0i32;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (i, c) in s[open..].char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match (quote, c) {
            (_, '\\') => escaped = true,
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '{') => depth += 1,
            (None, '}') => {
                depth -= 1;
                if depth == 0 {
                    return open + i;
                }
            }
            _ => {}
        }
    }
    s.len()
}

/// `s` split at `sep` outside quotes and brackets.
pub(super) fn split_top(s: &str, sep: char) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = s;
    while let Some(at) = find_top(rest, &[sep]) {
        out.push(&rest[..at]);
        rest = &rest[at + sep.len_utf8()..];
    }
    out.push(rest);
    out
}

/// The declarations of a block or a `style` attribute.
pub(super) fn parse_decls(body: &str) -> Vec<Decl> {
    let mut out = Vec::new();
    for d in split_top(body, ';') {
        let Some((name, value)) = d.split_once(':') else { continue };
        let name = name.trim();
        if name.is_empty() || name.contains(['{', '}']) {
            continue;
        }
        let name = if name.starts_with("--") { name.to_string() } else { name.to_ascii_lowercase() };
        let mut value = value.trim();
        let mut important = false;
        if let Some(at) = value.to_ascii_lowercase().rfind("!important") {
            important = true;
            value = value[..at].trim_end();
        }
        out.push(Decl { name, value: value.to_string(), important });
    }
    out
}

// ---- Selectors --------------------------------------------------------------------------------

/// Read one complex selector; `None` when it uses something a still page can't match.
fn parse_selector(s: &str) -> Option<Selector> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    let chars: Vec<char> = s.chars().collect();
    let mut parts: Vec<(Combinator, Compound)> = Vec::new();
    let mut i = 0;
    let mut comb = Combinator::Descendant;
    while i < chars.len() {
        while chars.get(i).is_some_and(|c| c.is_whitespace()) {
            i += 1;
        }
        match chars.get(i) {
            None => break,
            Some('>') => {
                comb = Combinator::Child;
                i += 1;
                continue;
            }
            Some('+' | '~') => return None,
            _ => {}
        }
        let (compound, next) = parse_compound(&chars, i)?;
        if next == i {
            return None;
        }
        parts.push((comb, compound));
        comb = Combinator::Descendant;
        i = next;
    }
    if parts.is_empty() {
        return None;
    }
    let mut spec = (0, 0, 0);
    for (_, c) in &parts {
        spec.0 += u32::from(c.id.is_some());
        spec.1 += (c.classes.len() + c.attrs.len()) as u32 + u32::from(c.root);
        spec.2 += u32::from(c.tag.is_some());
    }
    Some(Selector { parts, specificity: spec })
}

fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '-' || c == '_' || !c.is_ascii()
}

/// An identifier from `i`, its escapes read (`\:` → `:`, `\31 ` → `1`).
fn ident(chars: &[char], mut i: usize) -> (String, usize) {
    let mut out = String::new();
    while let Some(&c) = chars.get(i) {
        if c == '\\' {
            let mut j = i + 1;
            let mut hex = String::new();
            while hex.len() < 6 && chars.get(j).is_some_and(char::is_ascii_hexdigit) {
                hex.push(chars[j]);
                j += 1;
            }
            if hex.is_empty() {
                if let Some(&e) = chars.get(j) {
                    out.push(e);
                    j += 1;
                }
            } else {
                out.push(u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32).unwrap_or('\u{FFFD}'));
                if chars.get(j).is_some_and(|c| c.is_whitespace()) {
                    j += 1;
                }
            }
            i = j;
        } else if is_ident_char(c) {
            out.push(c);
            i += 1;
        } else {
            break;
        }
    }
    (out, i)
}

fn parse_compound(chars: &[char], mut i: usize) -> Option<(Compound, usize)> {
    let mut c = Compound::default();
    if chars.get(i) == Some(&'*') {
        i += 1;
    } else if chars.get(i).is_some_and(|&ch| is_ident_char(ch) || ch == '\\') {
        let (name, next) = ident(chars, i);
        c.tag = Some(name.to_ascii_lowercase());
        i = next;
    }
    loop {
        match chars.get(i) {
            Some('.') => {
                let (name, next) = ident(chars, i + 1);
                if name.is_empty() {
                    return None;
                }
                c.classes.push(name);
                i = next;
            }
            Some('#') => {
                let (name, next) = ident(chars, i + 1);
                if name.is_empty() {
                    return None;
                }
                c.id = Some(name);
                i = next;
            }
            Some('[') => {
                let end = (i..chars.len()).find(|&j| chars[j] == ']')?;
                let inner: String = chars[i + 1..end].iter().collect();
                c.attrs.push(parse_attr(&inner)?);
                i = end + 1;
            }
            Some(':') => {
                if chars.get(i + 1) == Some(&':') {
                    return None;
                }
                let (name, next) = ident(chars, i + 1);
                match name.to_ascii_lowercase().as_str() {
                    "root" => c.root = true,
                    // A link is what an unvisited link looks like on a page just opened.
                    "link" | "any-link" => c.attrs.push(("href".into(), AttrOp::Exists, String::new())),
                    _ => return None,
                }
                if chars.get(next) == Some(&'(') {
                    return None;
                }
                i = next;
            }
            _ => break,
        }
    }
    Some((c, i))
}

fn parse_attr(inner: &str) -> Option<(String, AttrOp, String)> {
    let inner = inner.trim();
    let ops =
        [("~=", AttrOp::Word), ("^=", AttrOp::Prefix), ("$=", AttrOp::Suffix), ("*=", AttrOp::Contains), ("|=", AttrOp::Dash), ("=", AttrOp::Equals)];
    for (tok, op) in ops {
        if let Some((name, value)) = inner.split_once(tok) {
            let value = value.trim();
            // A trailing case flag (` i`) is read case-sensitively anyway.
            let value = value.strip_suffix(" i").or_else(|| value.strip_suffix(" s")).unwrap_or(value).trim();
            let value = value.trim_matches(|c| c == '"' || c == '\'');
            return Some((name.trim().to_ascii_lowercase(), op, value.to_string()));
        }
    }
    (!inner.is_empty()).then(|| (inner.to_ascii_lowercase(), AttrOp::Exists, String::new()))
}

fn compound_matches(c: &Compound, el: &Element, is_root: bool) -> bool {
    if c.root && !is_root {
        return false;
    }
    if c.tag.as_ref().is_some_and(|t| *t != el.tag) {
        return false;
    }
    if c.id.as_ref().is_some_and(|id| el.attr("id") != Some(id.as_str())) {
        return false;
    }
    if !c.classes.iter().all(|cl| el.classes().any(|x| x == cl)) {
        return false;
    }
    c.attrs.iter().all(|(name, op, value)| {
        let Some(have) = el.attr(name) else { return false };
        match op {
            AttrOp::Exists => true,
            AttrOp::Equals => have == value,
            AttrOp::Word => have.split_ascii_whitespace().any(|w| w == value),
            AttrOp::Prefix => !value.is_empty() && have.starts_with(value.as_str()),
            AttrOp::Suffix => !value.is_empty() && have.ends_with(value.as_str()),
            AttrOp::Contains => !value.is_empty() && have.contains(value.as_str()),
            AttrOp::Dash => have == value || have.starts_with(&format!("{value}-")),
        }
    })
}

impl Selector {
    /// Whether this selects `el`, whose ancestors are `ancestors` (the outermost first).
    pub fn matches(&self, el: &Element, ancestors: &[&Element]) -> bool {
        let Some(((_, last), rest)) = self.parts.split_last() else { return false };
        if !compound_matches(last, el, el.tag == "html") {
            return false;
        }
        let comb = self.parts.last().map_or(Combinator::Descendant, |p| p.0);
        match_up(rest, comb, ancestors)
    }
}

/// Whether `parts` (the compounds left of one already matched, which relates to them by `comb`)
/// match among `ancestors`.
fn match_up(parts: &[(Combinator, Compound)], comb: Combinator, ancestors: &[&Element]) -> bool {
    let Some(((next_comb, c), rest)) = parts.split_last() else { return true };
    match comb {
        Combinator::Child => {
            let Some((parent, above)) = ancestors.split_last() else { return false };
            compound_matches(c, parent, parent.tag == "html") && match_up(rest, *next_comb, above)
        }
        Combinator::Descendant => (0..ancestors.len()).rev().any(|i| {
            let a = ancestors[i];
            compound_matches(c, a, a.tag == "html") && match_up(rest, *next_comb, &ancestors[..i])
        }),
    }
}

// ---- Media queries ----------------------------------------------------------------------------

/// Whether media query list `cond` applies to a screen of `vp`'s size.
pub(super) fn media_matches(cond: &str, vp: Viewport) -> bool {
    let cond = cond.trim().to_ascii_lowercase();
    if cond.is_empty() {
        return true;
    }
    split_top(&cond, ',').iter().any(|q| query_matches(q, vp))
}

fn query_matches(q: &str, vp: Viewport) -> bool {
    let q = q.trim();
    let (negated, q) = match q.strip_prefix("not ") {
        Some(rest) => (true, rest.trim()),
        None => (false, q.strip_prefix("only ").unwrap_or(q).trim()),
    };
    let mut ok = true;
    for part in q.split(" and ") {
        let part = part.trim();
        let part_ok = match part {
            "all" | "screen" => true,
            "print" | "speech" => false,
            p if p.starts_with('(') && p.ends_with(')') => feature_matches(&p[1..p.len() - 1], vp),
            _ => false,
        };
        ok &= part_ok;
    }
    ok != negated
}

fn feature_matches(f: &str, vp: Viewport) -> bool {
    let f = f.trim();
    if let Some((name, value)) = f.split_once(':') {
        let (name, value) = (name.trim(), value.trim());
        let px = || length_px(value, 16.0, 16.0, vp);
        return match name {
            "min-width" => px().is_some_and(|v| vp.width >= v),
            "max-width" => px().is_some_and(|v| vp.width <= v),
            "min-height" => px().is_some_and(|v| vp.height >= v),
            "max-height" => px().is_some_and(|v| vp.height <= v),
            "orientation" => (value == "landscape") == (vp.width > vp.height),
            "hover" | "pointer" | "any-hover" | "any-pointer" => value != "none" && value != "coarse",
            "prefers-color-scheme" => value == "light",
            "prefers-reduced-motion" | "prefers-contrast" | "forced-colors" | "prefers-reduced-transparency" => {
                value == "no-preference" || value == "none"
            }
            _ => false,
        };
    }
    // Range syntax: `width >= 768px`, `400px < width`.
    for (op, flip) in [(">=", "<="), ("<=", ">="), (">", "<"), ("<", ">")] {
        if let Some((l, r)) = f.split_once(op) {
            let (l, r) = (l.trim(), r.trim());
            let (feature, value, op) = if l == "width" || l == "height" { (l, r, op) } else { (r, l, flip) };
            let have = if feature == "width" { vp.width } else { vp.height };
            let Some(v) = length_px(value, 16.0, 16.0, vp) else { return false };
            return match op {
                ">=" => have >= v,
                "<=" => have <= v,
                ">" => have > v,
                _ => have < v,
            };
        }
    }
    // A feature on its own (`(hover)`, `(color)`) is true on a screen.
    matches!(f, "hover" | "pointer" | "color" | "grid")
}

// ---- Values -----------------------------------------------------------------------------------

/// A length in pixels: `px`, `em` (of `font`), `rem` (of `root`), `pt`, `pc`, `in`, `cm`, `mm`,
/// `vw`, `vh`, `vmin`, `vmax`, `ch`, `ex`, or a unitless `0`. Percentages are not lengths here.
pub(super) fn length_px(v: &str, font: f64, root: f64, vp: Viewport) -> Option<f64> {
    let v = v.trim().to_ascii_lowercase();
    if let Some(inner) = v.strip_prefix("calc(").and_then(|r| r.strip_suffix(')')) {
        return calc_px(inner, font, root, vp);
    }
    let num_end = v.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-' || c == '+' || c == 'e')).unwrap_or(v.len());
    // `e` belongs to the number only when a digit follows (`1e3`), not in `em`/`ex`.
    let num_end = match v[..num_end].rfind('e') {
        Some(e) if !v[e + 1..].starts_with(|c: char| c.is_ascii_digit() || c == '-' || c == '+') => e,
        _ => num_end,
    };
    let n: f64 = v[..num_end].parse().ok()?;
    let px = match &v[num_end..] {
        "px" => n,
        "" if n == 0.0 => 0.0,
        "em" => n * font,
        "rem" => n * root,
        "pt" => n * 4.0 / 3.0,
        "pc" => n * 16.0,
        "in" => n * 96.0,
        "cm" => n * 96.0 / 2.54,
        "mm" => n * 96.0 / 25.4,
        "q" => n * 96.0 / 101.6,
        "vw" | "svw" | "lvw" | "dvw" => n * vp.width / 100.0,
        "vh" | "svh" | "lvh" | "dvh" => n * vp.height / 100.0,
        "vmin" => n * vp.width.min(vp.height) / 100.0,
        "vmax" => n * vp.width.max(vp.height) / 100.0,
        "ch" | "ex" => n * font * 0.5,
        _ => return None,
    };
    px.is_finite().then_some(px)
}

/// `calc()` of lengths added and subtracted, each maybe multiplied or divided by a number.
fn calc_px(inner: &str, font: f64, root: f64, vp: Viewport) -> Option<f64> {
    let mut total = 0.0;
    let mut sign = 1.0;
    for tok in inner.split_whitespace() {
        match tok {
            "+" => sign = 1.0,
            "-" => sign = -1.0,
            t => {
                let term = if let Some((a, b)) = t.split_once('*') {
                    let (a, b) = (a.trim(), b.trim());
                    match (a.parse::<f64>(), b.parse::<f64>()) {
                        (Ok(k), _) => k * length_px(b, font, root, vp)?,
                        (_, Ok(k)) => k * length_px(a, font, root, vp)?,
                        _ => return None,
                    }
                } else if let Some((a, b)) = t.split_once('/') {
                    length_px(a, font, root, vp)? / b.trim().parse::<f64>().ok().filter(|d| *d != 0.0)?
                } else {
                    length_px(t, font, root, vp)?
                };
                total += sign * term;
                sign = 1.0;
            }
        }
    }
    Some(total)
}

/// A percentage's number (`50%` → 50).
pub(super) fn percent(v: &str) -> Option<f64> {
    v.trim().strip_suffix('%')?.trim().parse().ok().filter(|n: &f64| n.is_finite())
}
