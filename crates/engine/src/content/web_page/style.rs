//! The cascade: which declarations win for an element (origin, `!important`, specificity, order,
//! the `style` attribute), shorthands read into their parts, inheritance, `var()`, and the font
//! size every `em` is measured against.

use std::collections::HashMap;

use super::css::{self, Decl, Rule, Viewport};
use super::html::Element;

/// The browser's own styles every page starts from (ours, written from the HTML rendering rules).
pub(super) const DEFAULT_SHEET: &str = "
html, body, address, article, aside, blockquote, center, details, dialog, dd, div, dl, dt, fieldset,
figcaption, figure, footer, form, h1, h2, h3, h4, h5, h6, header, hgroup, hr, main, menu, nav, ol, p,
pre, section, summary, ul, legend, optgroup, search { display: block }
li { display: list-item }
head, script, style, title, meta, link, template, noscript, base, datalist, param, source, track,
area, map, [hidden] { display: none }
table { display: table }
caption { display: table-caption }
thead, tbody, tfoot { display: table-row-group }
tr { display: table-row }
td, th { display: table-cell; padding: 1px }
body { margin: 8px }
h1 { font-size: 2em; font-weight: bold; margin: 0.67em 0 }
h2 { font-size: 1.5em; font-weight: bold; margin: 0.83em 0 }
h3 { font-size: 1.17em; font-weight: bold; margin: 1em 0 }
h4 { font-weight: bold; margin: 1.33em 0 }
h5 { font-size: 0.83em; font-weight: bold; margin: 1.67em 0 }
h6 { font-size: 0.67em; font-weight: bold; margin: 2.33em 0 }
p, blockquote, figure, dl, pre { margin: 1em 0 }
ul, ol, menu { margin: 1em 0; padding-left: 40px }
blockquote, figure { margin-left: 40px; margin-right: 40px }
dd { margin-left: 40px }
b, strong, th { font-weight: bold }
i, em, cite, var, dfn, address { font-style: italic }
a:link { color: #0000EE; text-decoration: underline }
u, ins { text-decoration: underline }
s, del, strike { text-decoration: line-through }
code, kbd, samp, pre, tt { font-family: monospace }
small { font-size: 0.83em }
sub, sup { font-size: 0.83em }
pre { white-space: pre }
th { text-align: center }
center { text-align: center }
mark { background-color: #FFFF00 }
hr { border-top: 1px solid #808080; margin: 0.5em 0 }
img, svg, video, canvas, iframe, object, embed, picture { display: inline-block }
button, input, select, textarea { display: inline-block; font-size: 13.33px; border: 1px solid #767676; border-radius: 2px }
button { padding: 1px 6px; background-color: #EFEFEF }
input, select { padding: 1px 2px; background-color: #FFFFFF }
textarea { padding: 2px; background-color: #FFFFFF }
";

/// Properties a child takes from its parent unless it sets them.
const INHERITED: &[&str] = &[
    "color",
    "font-family",
    "font-size",
    "font-style",
    "font-weight",
    "letter-spacing",
    "line-height",
    "list-style-type",
    "text-align",
    "text-transform",
    "visibility",
    "white-space",
    "word-spacing",
];

/// A style sheet's rules with where they come from: 0 the defaults, 1 the page.
pub(super) struct Sheet {
    pub origin: u8,
    pub rules: Vec<Rule>,
}

/// An element's computed values, by property name (lower case; custom properties as written).
#[derive(Clone, Debug, Default)]
pub(super) struct Style {
    pub props: HashMap<String, String>,
    /// The font size in pixels.
    pub font: f64,
}

impl Style {
    /// The root's parent: a 16 px font, black text.
    pub fn initial() -> Self {
        let mut props = HashMap::new();
        props.insert("color".into(), "#000000".into());
        props.insert("font-size".into(), "16px".into());
        Self { props, font: 16.0 }
    }

    /// The value of `name`, with `var()` read; `None` when not set.
    pub fn get(&self, name: &str) -> Option<String> {
        let v = self.props.get(name)?;
        let v = self.resolve_vars(v, 0)?;
        let v = v.trim();
        (!v.is_empty()).then(|| v.to_string())
    }

    pub fn is(&self, name: &str, value: &str) -> bool {
        self.get(name).is_some_and(|v| v.eq_ignore_ascii_case(value))
    }

    fn resolve_vars(&self, v: &str, depth: usize) -> Option<String> {
        if !v.contains("var(") {
            return Some(v.to_string());
        }
        if depth > 16 {
            return None;
        }
        let mut out = String::new();
        let mut rest = v;
        while let Some(at) = rest.find("var(") {
            out.push_str(&rest[..at]);
            let inner_start = at + 4;
            let mut depth_paren = 1;
            let mut end = rest.len();
            for (i, c) in rest[inner_start..].char_indices() {
                match c {
                    '(' => depth_paren += 1,
                    ')' => {
                        depth_paren -= 1;
                        if depth_paren == 0 {
                            end = inner_start + i;
                            break;
                        }
                    }
                    _ => {}
                }
            }
            let inner = &rest[inner_start..end];
            let (name, fallback) = match inner.split_once(',') {
                Some((n, f)) => (n.trim(), Some(f.trim())),
                None => (inner.trim(), None),
            };
            let value = self.props.get(name).map(String::as_str).filter(|s| !s.trim().is_empty()).or(fallback)?;
            out.push_str(&self.resolve_vars(value, depth + 1)?);
            rest = rest.get(end + 1..).unwrap_or("");
        }
        out.push_str(rest);
        Some(out)
    }
}

/// Which declaration wins, the larger one: (important, origin, specificity, order).
type Precedence = (bool, u8, (u32, u32, u32), usize);

/// The style of `el` (whose ancestors are `ancestors`, the outermost first) under `parent`'s.
pub(super) fn compute(el: &Element, ancestors: &[&Element], parent: &Style, sheets: &[Sheet], vp: Viewport, root_font: f64) -> Style {
    // (important, origin, specificity, order) — later wins.
    let mut found: Vec<(Precedence, &Decl)> = Vec::new();
    let mut order = 0usize;
    for sheet in sheets {
        for rule in &sheet.rules {
            order += 1;
            let best = rule.selectors.iter().filter(|s| s.matches(el, ancestors)).map(|s| s.specificity).max();
            if let Some(spec) = best {
                for d in &rule.decls {
                    found.push(((d.important, sheet.origin, spec, order), d));
                }
            }
        }
    }
    let inline = el.attr("style").map(css::parse_decls).unwrap_or_default();
    for d in &inline {
        order += 1;
        found.push(((d.important, 2, (u32::MAX, 0, 0), order), d));
    }
    found.sort_by_key(|f| f.0);

    let mut props: HashMap<String, String> = HashMap::new();
    for (k, v) in &parent.props {
        if k.starts_with("--") || INHERITED.contains(&k.as_str()) {
            props.insert(k.clone(), v.clone());
        }
    }
    // Custom properties first, so a shorthand reads the `var()`s in it before it is split up.
    let (custom, normal): (Vec<_>, Vec<_>) = found.into_iter().partition(|(_, d)| d.name.starts_with("--"));
    for (_, d) in custom.into_iter().chain(normal) {
        let value = d.value.trim();
        match value.to_ascii_lowercase().as_str() {
            "inherit" => {
                if let Some(pv) = parent.props.get(&d.name) {
                    props.insert(d.name.clone(), pv.clone());
                }
                continue;
            }
            "initial" | "unset" | "revert" | "revert-layer" => {
                props.remove(&d.name);
                continue;
            }
            _ => {}
        }
        if !d.name.starts_with("--") && value.contains("var(") {
            // A value whose variables can't be read is left out, as CSS makes it unset.
            let Some(read) = (Style { props: props.clone(), font: parent.font }).resolve_vars(value, 0) else { continue };
            expand(&d.name, read.trim(), &mut props);
        } else {
            expand(&d.name, value, &mut props);
        }
    }
    let mut style = Style { props, font: parent.font };
    // The font size, in pixels, for the `em`s of this element and the inherited value.
    if let Some(size) = style.get("font-size") {
        let font = font_size_px(&size, parent.font, root_font, vp).unwrap_or(parent.font);
        style.font = font.clamp(1.0, 5000.0);
        style.props.insert("font-size".into(), format!("{}px", style.font));
    }
    // A line height in lengths is inherited as the length; a bare number as the number.
    if let Some(lh) = style.get("line-height")
        && let Some(px) = css::length_px(&lh, style.font, root_font, vp).or_else(|| css::percent(&lh).map(|p| p / 100.0 * style.font))
    {
        style.props.insert("line-height".into(), format!("{px}px"));
    }
    style
}

fn font_size_px(v: &str, parent: f64, root: f64, vp: Viewport) -> Option<f64> {
    let keyword = match v.to_ascii_lowercase().as_str() {
        "xx-small" => Some(9.0),
        "x-small" => Some(10.0),
        "small" => Some(13.0),
        "medium" => Some(16.0),
        "large" => Some(18.0),
        "x-large" => Some(24.0),
        "xx-large" => Some(32.0),
        "xxx-large" => Some(48.0),
        "smaller" => Some(parent / 1.2),
        "larger" => Some(parent * 1.2),
        _ => None,
    };
    keyword.or_else(|| css::length_px(v, parent, root, vp)).or_else(|| css::percent(v).map(|p| p / 100.0 * parent))
}

/// Set `name: value` in `props`, a shorthand as its longhands.
fn expand(name: &str, value: &str, props: &mut HashMap<String, String>) {
    fn set_in(props: &mut HashMap<String, String>, k: &str, v: &str) {
        props.insert(k.to_string(), v.to_string());
    }
    macro_rules! set {
        ($k:expr, $v:expr) => {
            set_in(props, $k, $v)
        };
    }
    let words = || css::split_top(value, ' ').into_iter().map(str::trim).filter(|w| !w.is_empty()).collect::<Vec<_>>();
    match name {
        "margin" | "padding" => {
            if let Some([t, r, b, l]) = four(&words()) {
                for (side, v) in [("top", t), ("right", r), ("bottom", b), ("left", l)] {
                    set!(&format!("{name}-{side}"), v);
                }
            }
        }
        "margin-inline" | "padding-inline" | "margin-block" | "padding-block" => {
            let (base, sides) = name.split_once('-').map_or((name, ""), |(b, s)| (b, s));
            let w = words();
            let (a, b) = (w.first().copied().unwrap_or("0"), w.get(1).or(w.first()).copied().unwrap_or("0"));
            let (s1, s2) = if sides == "inline" { ("left", "right") } else { ("top", "bottom") };
            set!(&format!("{base}-{s1}"), a);
            set!(&format!("{base}-{s2}"), b);
        }
        "border" | "border-top" | "border-right" | "border-bottom" | "border-left" => {
            let sides: &[&str] = match name {
                "border" => &["top", "right", "bottom", "left"],
                n => &[&n[7..]],
            };
            let (mut width, mut style, mut color) = ("medium".to_string(), "none".to_string(), "currentcolor".to_string());
            for w in words() {
                let lw = w.to_ascii_lowercase();
                if is_border_style(&lw) {
                    style = lw;
                } else if lw.starts_with(|c: char| c.is_ascii_digit() || c == '.') || matches!(lw.as_str(), "thin" | "medium" | "thick") {
                    width = w.to_string();
                } else {
                    color = w.to_string();
                }
            }
            for side in sides {
                set!(&format!("border-{side}-width"), &width);
                set!(&format!("border-{side}-style"), &style);
                set!(&format!("border-{side}-color"), &color);
            }
        }
        "border-width" | "border-style" | "border-color" => {
            let part = &name[7..];
            if let Some([t, r, b, l]) = four(&words()) {
                for (side, v) in [("top", t), ("right", r), ("bottom", b), ("left", l)] {
                    set!(&format!("border-{side}-{part}"), v);
                }
            }
        }
        "border-radius" => {
            let first = value.split('/').next().unwrap_or(value);
            let w: Vec<&str> = first.split_whitespace().collect();
            if let Some([tl, tr, br, bl]) = four(&w) {
                for (corner, v) in [("top-left", tl), ("top-right", tr), ("bottom-right", br), ("bottom-left", bl)] {
                    set!(&format!("border-{corner}-radius"), v);
                }
            }
        }
        "background" => {
            // The colour of the last layer; images and gradients are noted by the builder.
            let last = css::split_top(value, ',').last().map(|s| s.trim().to_string()).unwrap_or_default();
            let color = css::split_top(&last, ' ').into_iter().map(str::trim).find(|w| figcraft_color::Color::parse_css(w).is_some());
            set!("background-color", color.unwrap_or("transparent"));
            if value.contains("url(") || value.contains("gradient(") {
                set!("background-image", value);
            } else {
                props.remove("background-image");
            }
        }
        "gap" | "grid-gap" => {
            let w = words();
            let row = w.first().copied().unwrap_or("0");
            set!("row-gap", row);
            set!("column-gap", w.get(1).copied().unwrap_or(row));
        }
        "grid-row-gap" => set!("row-gap", value),
        "grid-column-gap" => set!("column-gap", value),
        "flex" => {
            let w = words();
            let grow = match w.as_slice() {
                ["none"] => "0",
                ["auto"] => "1",
                [g, ..] if g.parse::<f64>().is_ok() => g,
                _ => "0",
            };
            set!("flex-grow", grow);
        }
        "flex-flow" => {
            for w in words() {
                if w.contains("wrap") {
                    set!("flex-wrap", w);
                } else {
                    set!("flex-direction", w);
                }
            }
        }
        "place-items" => {
            let w = words();
            set!("align-items", w.first().copied().unwrap_or("normal"));
            set!("justify-items", w.get(1).or(w.first()).copied().unwrap_or("normal"));
        }
        "place-content" => {
            let w = words();
            set!("align-content", w.first().copied().unwrap_or("normal"));
            set!("justify-content", w.get(1).or(w.first()).copied().unwrap_or("normal"));
        }
        "list-style" => {
            let none = words().iter().any(|w| w.eq_ignore_ascii_case("none"));
            set!("list-style-type", if none { "none" } else { value });
        }
        "text-decoration" => set!("text-decoration-line", value),
        "inset" => {
            if let Some([t, r, b, l]) = four(&words()) {
                for (side, v) in [("top", t), ("right", r), ("bottom", b), ("left", l)] {
                    set!(side, v);
                }
            }
        }
        "font" => font_shorthand(value, props),
        _ => set!(name, value),
    }
}

fn is_border_style(w: &str) -> bool {
    matches!(w, "none" | "hidden" | "solid" | "dashed" | "dotted" | "double" | "groove" | "ridge" | "inset" | "outset")
}

/// One to four values as top, right, bottom, left.
fn four<'a>(w: &[&'a str]) -> Option<[&'a str; 4]> {
    Some(match *w {
        [a] => [a, a, a, a],
        [a, b] => [a, b, a, b],
        [a, b, c] => [a, b, c, b],
        [a, b, c, d, ..] => [a, b, c, d],
        [] => return None,
    })
}

/// `font: italic 700 16px/1.5 Inter, sans-serif`.
fn font_shorthand(value: &str, props: &mut HashMap<String, String>) {
    let words: Vec<&str> = value.split_whitespace().collect();
    let Some(size_at) = words.iter().position(|w| w.starts_with(|c: char| c.is_ascii_digit() || c == '.') && !w.chars().all(|c| c.is_ascii_digit()))
    else {
        return;
    };
    for w in &words[..size_at] {
        let lw = w.to_ascii_lowercase();
        if lw == "italic" || lw == "oblique" {
            props.insert("font-style".into(), lw);
        } else if lw == "bold" || lw == "bolder" || lw == "lighter" || lw.chars().all(|c| c.is_ascii_digit()) {
            props.insert("font-weight".into(), lw);
        }
    }
    let (size, line) = words[size_at].split_once('/').map_or((words[size_at], None), |(s, l)| (s, Some(l)));
    props.insert("font-size".into(), size.to_string());
    props.insert("line-height".into(), line.unwrap_or("normal").to_string());
    let family = words[size_at + 1..].join(" ");
    if !family.is_empty() {
        props.insert("font-family".into(), family);
    }
}
