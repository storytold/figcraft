//! What each element looks like: the cascade, inheritance, custom properties, shorthands taken
//! apart and lengths turned into px. Properties nothing here reads are noted by name.
use std::collections::BTreeMap;
use std::rc::Rc;

use figcraft_color::Color;

use super::dom::Dom;
use super::selector::{Decl, declarations, rules, within_budget, without_comments};
use super::{Notes, css_color, number, parts};

type Vars = BTreeMap<String, String>;

/// Expansions of `var()` one page may take, and the longest value one may give.
const MAX_VAR_STEPS: usize = 500_000;
const MAX_VAR_BYTES: usize = 32 * 1024 * 1024;
/// What the styles of all elements may hold together, each value counted for every element it reaches.
const MAX_STYLE_BYTES: usize = 64 * 1024 * 1024;
/// The longest colour `currentColor` stands for: a value may name it many times.
const MAX_COLOR_BYTES: usize = 128;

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
    // Not inherited by the letter of CSS, but a box's line is drawn through all the text in it.
    "text-decoration-line",
    "text-transform",
    "visibility",
    "white-space",
];

/// The properties (shorthands taken apart) the layer builder reads, beside [`INHERITED`].
const KNOWN: &[&str] = &[
    "align-items",
    "align-self",
    "aspect-ratio",
    "background-color",
    "background-image",
    "background-size",
    "box-shadow",
    "box-sizing",
    "column-gap",
    "display",
    "flex-basis",
    "flex-direction",
    "flex-grow",
    "flex-shrink",
    "flex-wrap",
    "grid-column",
    "grid-row",
    "grid-template-columns",
    "grid-template-rows",
    "height",
    "justify-content",
    "justify-items",
    "justify-self",
    "max-height",
    "max-width",
    "min-height",
    "min-width",
    "object-fit",
    "opacity",
    "order",
    "overflow",
    "position",
    "row-gap",
    "text-shadow",
    "transform",
    "vertical-align",
    "width",
    "z-index",
];

pub(super) const SIDES: [&str; 4] = ["top", "right", "bottom", "left"];
const CORNERS: [&str; 4] = ["border-top-left-radius", "border-top-right-radius", "border-bottom-right-radius", "border-bottom-left-radius"];

fn is_known(name: &str) -> bool {
    let side = |rest: &str| SIDES.contains(&rest);
    INHERITED.contains(&name)
        || KNOWN.contains(&name)
        || CORNERS.contains(&name)
        || side(name)
        || name.strip_prefix("margin-").is_some_and(side)
        || name.strip_prefix("padding-").is_some_and(side)
        || name
            .strip_prefix("border-")
            .and_then(|r| r.split_once('-'))
            .is_some_and(|(s, what)| side(s) && matches!(what, "width" | "style" | "color"))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Len {
    Px(f64),
    Pct(f64),
}

impl Len {
    /// In px, against `whole` when it is a percentage.
    pub fn of(self, whole: Option<f64>) -> Option<f64> {
        match self {
            Len::Px(v) => Some(v),
            Len::Pct(p) => whole.map(|w| w * p / 100.0),
        }
    }
}

pub(super) fn length(v: &str) -> Option<Len> {
    if let Some(p) = v.strip_suffix('%') {
        return number(p).map(Len::Pct);
    }
    super::px(v).map(Len::Px)
}

/// The sizes relative units stand for.
#[derive(Clone, Copy)]
struct Units {
    em: f64,
    rem: f64,
    view: (f64, Option<f64>),
}

impl Units {
    fn px_per(&self, unit: &str) -> Option<f64> {
        Some(match unit {
            "px" => 1.0,
            "pt" => 96.0 / 72.0,
            "pc" => 16.0,
            "in" => 96.0,
            "cm" => 96.0 / 2.54,
            "mm" => 96.0 / 25.4,
            "em" => self.em,
            "rem" => self.rem,
            // Half an em: the width of a zero is a font's own.
            "ch" | "ex" => self.em / 2.0,
            "vw" => self.view.0 / 100.0,
            "vh" => self.view.1? / 100.0,
            "vmin" => self.view.0.min(self.view.1?) / 100.0,
            "vmax" => self.view.0.max(self.view.1?) / 100.0,
            _ => return None,
        })
    }
}

/// `v` with every length in px, `currentColor` as `color`, and keywords in lower case. Strings,
/// `url()` and names keep what they say.
fn resolved(v: &str, units: Units, color: &str) -> String {
    let mut out = String::with_capacity(v.len());
    let mut rest = v;
    while let Some(c) = rest.chars().next() {
        let numeric = |s: &str| s.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(s.len());
        let word = |s: &str| s.find(|c: char| !(c.is_alphanumeric() || matches!(c, '-' | '_' | '#'))).unwrap_or(s.len());
        let signed = usize::from(matches!(c, '+' | '-'));
        let digits = numeric(rest.get(signed..).unwrap_or(""));
        let taken = if matches!(c, '"' | '\'') {
            let end = rest.get(1..).and_then(|r| r.find(c)).map_or(rest.len(), |i| i + 2);
            out.push_str(rest.get(..end).unwrap_or(""));
            end
        } else if digits > 0 && rest.get(signed..signed + digits).is_some_and(|d| d.contains(|c: char| c.is_ascii_digit())) {
            let end = signed + digits;
            let (n, tail) = rest.split_at_checked(end).unwrap_or((rest, ""));
            let unit = tail.get(..word(tail)).unwrap_or("");
            match n.parse::<f64>().ok().zip(units.px_per(&unit.to_ascii_lowercase())) {
                Some((n, k)) => out.push_str(&format!("{}px", (n * k * 1e4).round() / 1e4)),
                None => out.extend([n, unit]),
            }
            end + unit.len()
        } else if c.is_alphabetic() || matches!(c, '#' | '-' | '_') {
            let end = word(rest).max(c.len_utf8());
            let name = rest.get(..end).unwrap_or("");
            if name.eq_ignore_ascii_case("url") && rest.get(end..).is_some_and(|r| r.starts_with('(')) {
                let end = rest.find(')').map_or(rest.len(), |i| i + 1);
                out.push_str(rest.get(..end).unwrap_or(""));
                end
            } else {
                if name.eq_ignore_ascii_case("currentcolor") {
                    out.push_str(color)
                } else {
                    out.push_str(&name.to_lowercase())
                }
                end
            }
        } else {
            out.push(c);
            c.len_utf8()
        };
        rest = rest.get(taken..).unwrap_or("");
    }
    out
}

/// One element's computed style.
#[derive(Clone, Default)]
pub(super) struct Style {
    props: BTreeMap<String, String>,
    vars: Rc<Vars>,
    pub font_size: f64,
}

impl Style {
    pub fn get(&self, name: &str) -> Option<&str> {
        self.props.get(name).map(String::as_str)
    }

    pub fn is(&self, name: &str, value: &str) -> bool {
        self.get(name) == Some(value)
    }

    pub fn len(&self, name: &str) -> Option<Len> {
        self.get(name).and_then(length)
    }

    pub fn px(&self, name: &str) -> f64 {
        self.len(name).and_then(|l| l.of(None)).unwrap_or(0.0)
    }

    pub fn num(&self, name: &str) -> Option<f64> {
        self.get(name).and_then(number)
    }

    pub fn color(&self) -> Color {
        self.get("color").and_then(css_color).unwrap_or(Color::BLACK)
    }

    /// From 0 to 1; `visibility` is not in it.
    pub fn opacity(&self) -> f64 {
        let v = self.get("opacity").and_then(|o| o.strip_suffix('%').and_then(number).map(|p| p / 100.0).or_else(|| number(o)));
        v.unwrap_or(1.0).clamp(0.0, 1.0)
    }

    pub fn display(&self) -> &str {
        self.get("display").unwrap_or("inline")
    }

    /// Turn percentages of the padding into px: all four sides are parts of the container's `width`.
    pub fn resolve_padding(&mut self, width: f64) {
        for side in SIDES {
            let name = format!("padding-{side}");
            if let Some(Len::Pct(p)) = self.len(&name) {
                self.props.insert(name, format!("{}px", width * p / 100.0));
            }
        }
    }

    /// Whether there is padding on `side`, also where its width isn't known yet.
    pub fn is_padded(&self, side: &str) -> bool {
        matches!(self.len(&format!("padding-{side}")), Some(Len::Px(v) | Len::Pct(v)) if v > 0.0)
    }

    pub fn padding(&self) -> [f64; 4] {
        SIDES.map(|s| self.px(&format!("padding-{s}")).max(0.0))
    }

    pub fn borders(&self) -> [f64; 4] {
        SIDES.map(|s| {
            let drawn = self.get(&format!("border-{s}-style")).is_some_and(|v| !matches!(v, "none" | "hidden"));
            if !drawn {
                return 0.0;
            }
            match self.get(&format!("border-{s}-width")) {
                None | Some("medium") => 3.0,
                Some("thin") => 1.0,
                Some("thick") => 5.0,
                Some(v) => super::px(v).unwrap_or(0.0).max(0.0),
            }
        })
    }

    pub fn radii(&self) -> [Len; 4] {
        CORNERS.map(|c| self.len(c).unwrap_or(Len::Px(0.0)))
    }

    pub fn has_background(&self) -> bool {
        self.get("background-image").is_some_and(|v| v != "none") || self.get("background-color").and_then(css_color).is_some_and(|c| c.a > 0.0)
    }

    /// Whether the element draws or spaces a box of its own around its content.
    pub fn has_box(&self) -> bool {
        self.has_background()
            || SIDES.iter().any(|s| self.is_padded(s))
            || self.borders().iter().any(|v| *v > 0.0)
            || self.get("box-shadow").is_some_and(|v| v != "none")
    }

    fn set(&mut self, name: &str, value: &str, notes: &mut Notes, who: &str) {
        if is_known(name) {
            self.props.insert(name.to_string(), value.to_string());
        } else {
            notes.add(&format!("`{name}` is ignored"), who);
        }
    }
}

fn four(v: &str) -> [&str; 4] {
    let w: Vec<&str> = parts(v, b' ').collect();
    let at = |i: usize, or: usize, last: usize| w.get(i).or(w.get(or)).or(w.get(last)).copied().unwrap_or("");
    [at(0, 0, 0), at(1, 0, 0), at(2, 0, 0), at(3, 1, 0)]
}

/// The longhands a shorthand stands for, or the declaration itself.
fn longhands(name: &str, value: &str, notes: &mut Notes, who: &str) -> Vec<(String, String)> {
    let one = |n: &str, v: &str| (n.to_string(), v.to_string());
    let words: Vec<&str> = parts(value, b' ').collect();
    let word = |i: usize| words.get(i).copied();
    let pair = |a: &str, b: &str| match word(0) {
        Some(first) => vec![one(a, first), one(b, word(1).unwrap_or(first))],
        None => Vec::new(),
    };
    let sides = |make: &dyn Fn(&str) -> String| SIDES.iter().zip(four(value)).map(|(s, v)| (make(s), v.to_string())).collect::<Vec<_>>();
    match name {
        "margin" | "padding" => sides(&|s| format!("{name}-{s}")),
        "inset" => sides(&|s| s.to_string()),
        "border-width" | "border-style" | "border-color" => {
            let what = name.trim_start_matches("border-");
            sides(&|s| format!("border-{s}-{what}"))
        }
        "margin-inline" => pair("margin-left", "margin-right"),
        "margin-block" => pair("margin-top", "margin-bottom"),
        "padding-inline" => pair("padding-left", "padding-right"),
        "padding-block" => pair("padding-top", "padding-bottom"),
        "inset-inline" => pair("left", "right"),
        "inset-block" => pair("top", "bottom"),
        "border" => SIDES.iter().flat_map(|s| border_side(s, &words)).collect(),
        "border-top" | "border-right" | "border-bottom" | "border-left" => border_side(name.trim_start_matches("border-"), &words),
        "border-radius" => {
            if value.contains('/') {
                notes.add("`border-radius`: elliptical corners are drawn round", who);
            }
            CORNERS.iter().zip(four(value.split('/').next().unwrap_or(""))).map(|(c, v)| one(c, v)).collect()
        }
        "background" => background(value, notes, who),
        "font" => font(value),
        "flex" => {
            let (grow, shrink, basis) = match words.as_slice() {
                ["none"] => ("0", "0", "auto"),
                ["auto"] => ("1", "1", "auto"),
                ["initial"] => ("0", "1", "auto"),
                [g] if number(g).is_some() => (*g, "1", "0px"),
                [b] => ("1", "1", *b),
                [g, s] if number(s).is_some() => (*g, *s, "0px"),
                [g, b] => (*g, "1", *b),
                [g, s, b, ..] => (*g, *s, *b),
                [] => return Vec::new(),
            };
            vec![one("flex-grow", grow), one("flex-shrink", shrink), one("flex-basis", basis)]
        }
        "flex-flow" => words.iter().map(|w| one(if w.contains("wrap") { "flex-wrap" } else { "flex-direction" }, w)).collect(),
        "gap" | "grid-gap" => pair("row-gap", "column-gap"),
        "place-items" => pair("align-items", "justify-items"),
        "place-self" => pair("align-self", "justify-self"),
        "list-style" => {
            let kind = words.iter().find(|w| !matches!(**w, "inside" | "outside") && !w.starts_with("url("));
            kind.map(|k| one("list-style-type", k)).into_iter().collect()
        }
        "text-decoration" => {
            let line = words.iter().find(|w| matches!(**w, "none" | "underline" | "line-through"));
            line.map_or_else(|| vec![one("text-decoration-line", value)], |l| vec![one("text-decoration-line", l)])
        }
        "overflow-x" | "overflow-y" => vec![one("overflow", value)],
        _ => vec![one(name, value)],
    }
}

fn border_side(side: &str, words: &[&str]) -> Vec<(String, String)> {
    let mut out: BTreeMap<&str, &str> = [("style", "none"), ("width", "medium"), ("color", "currentcolor")].into();
    for w in words {
        let what = match *w {
            "none" | "hidden" | "solid" | "dashed" | "dotted" | "double" | "groove" | "ridge" | "inset" | "outset" => "style",
            "thin" | "medium" | "thick" => "width",
            w if w.starts_with(|c: char| c.is_ascii_digit() || c == '.') => "width",
            _ => "color",
        };
        out.insert(what, w);
    }
    out.into_iter().map(|(what, v)| (format!("border-{side}-{what}"), v.to_string())).collect()
}

fn background(value: &str, notes: &mut Notes, who: &str) -> Vec<(String, String)> {
    let (mut images, mut color, mut size) = (Vec::new(), "transparent", None);
    for word in parts(value, b',').flat_map(|layer| parts(layer, b' ')) {
        let lower = word.to_ascii_lowercase();
        if lower.starts_with("url(") || lower.contains("gradient(") {
            images.push(word);
        } else if css_color(word).is_some() || lower == "currentcolor" {
            color = word;
        } else if let Some(s) = ["cover", "contain"].into_iter().find(|s| lower == *s || lower.ends_with(&format!("/{s}"))) {
            size = Some(s);
        } else if !matches!(lower.as_str(), "none" | "no-repeat" | "center" | "/" | "50%" | "center/") {
            notes.add("`background`: position, repeat and other sizes than cover and contain are ignored", who);
        }
    }
    let images = if images.is_empty() { "none".to_string() } else { images.join(", ") };
    let mut out = vec![("background-color".to_string(), color.to_string()), ("background-image".to_string(), images)];
    out.extend(size.map(|s| ("background-size".to_string(), s.to_string())));
    out
}

fn font(value: &str) -> Vec<(String, String)> {
    let words: Vec<&str> = parts(value, b' ').collect();
    let is_size = |w: &&str| w.starts_with(|c: char| c.is_ascii_digit() || c == '.') && number(w).is_none();
    let Some(at) = words.iter().position(is_size) else { return vec![("font".into(), value.into())] };
    let mut out = vec![("font-style".to_string(), "normal".to_string()), ("font-weight".to_string(), "normal".to_string())];
    for w in words.iter().take(at) {
        let name = match *w {
            "italic" | "oblique" => "font-style",
            w if matches!(w, "bold" | "bolder" | "lighter") || number(w).is_some() => "font-weight",
            _ => continue,
        };
        out.push((name.into(), (*w).to_string()));
    }
    let (size, line) = words.get(at).and_then(|w| w.split_once('/')).unwrap_or((words.get(at).copied().unwrap_or(""), "normal"));
    out.push(("font-size".into(), size.into()));
    out.push(("line-height".into(), line.into()));
    out.push(("font-family".into(), words.get(at + 1..).unwrap_or_default().join(" ")));
    out
}

/// Replaces `var(--x, fallback)`.
struct Substitution<'a> {
    vars: &'a Vars,
    steps: &'a mut usize,
}

impl Substitution<'_> {
    fn apply(&mut self, value: &str, depth: usize) -> Option<String> {
        let mut out = String::new();
        let mut rest = value;
        while let Some((before, after)) = rest.split_once("var(") {
            *self.steps += 1;
            if depth > 16 || *self.steps > MAX_VAR_STEPS {
                return None;
            }
            let mut open = 1;
            let end = after.char_indices().find(|(_, c)| {
                open += i32::from(*c == '(') - i32::from(*c == ')');
                open == 0
            })?;
            let args = after.get(..end.0)?;
            let (name, fallback) = args.split_once(',').map_or((args, None), |(n, f)| (n, Some(f)));
            let with = match self.vars.get(name.trim()) {
                Some(v) => self.apply(v, depth + 1).or_else(|| self.apply(fallback?, depth + 1)),
                None => self.apply(fallback?, depth + 1),
            }?;
            out.push_str(before);
            out.push_str(with.trim());
            *self.steps += with.len() / 4096;
            if out.len() > MAX_VAR_BYTES {
                return None;
            }
            rest = after.get(end.0 + 1..)?;
        }
        out.push_str(rest);
        Some(out)
    }
}

fn font_size(v: &str, parent: f64) -> Option<f64> {
    let named = |k: f64| Some(16.0 * k);
    match v {
        "xx-small" => named(0.5625),
        "x-small" => named(0.625),
        "small" => named(0.8125),
        "medium" => named(1.0),
        "large" => named(1.125),
        "x-large" => named(1.5),
        "xx-large" => named(2.0),
        "smaller" => Some(parent / 1.2),
        "larger" => Some(parent * 1.2),
        v => length(v)?.of(Some(parent)).filter(|s| *s > 0.0),
    }
}

/// Count `bytes` more of computed styles, before they are copied.
fn spend(held: &mut usize, bytes: usize) -> Result<(), String> {
    *held = held.saturating_add(bytes);
    if *held > MAX_STYLE_BYTES {
        return Err(format!("the styles of all elements together take more than {} MB: use shorter values or fewer elements", MAX_STYLE_BYTES >> 20));
    }
    Ok(())
}

/// What decides between declarations: `!important`, where they come from, how exact the selector is.
type Strength = (bool, u8, (u32, u32, u32));

/// Every element's computed style, in the order of `dom.els`.
pub(super) fn compute(dom: &Dom, view: (f64, Option<f64>), notes: &mut Notes) -> Result<Vec<Style>, String> {
    let builtin = rules(include_str!("ua.css"), &mut Notes::default())?;
    let own = rules(&dom.css, notes)?;
    let mut out: Vec<Style> = Vec::with_capacity(dom.els.len());
    let (mut work, mut steps, mut held, mut root_size) = (0, 0, 0, 16.0);
    for (i, e) in dom.els.iter().enumerate() {
        let parent = e.parent.and_then(|p| out.get(p));
        let who = e.label();
        // The declarations that apply, weakest first.
        let mut hits: Vec<(Strength, Rc<[Decl]>)> = Vec::new();
        // A drawing's `color` attribute counts less than any rule of the page.
        if let Some(value) = e.attr("color").filter(|_| e.tag == "svg") {
            let color = Decl { name: "color".into(), value: value.trim().to_string(), important: false };
            hits.push(((false, 1, (0, 0, 0)), [color].into()));
        }
        for (origin, rule) in builtin.iter().map(|r| (0, r)).chain(own.iter().map(|r| (1, r))) {
            if rule.selector.matches(dom, i, &mut work) {
                hits.push(((false, origin, rule.selector.weight), rule.decls.clone()));
            }
        }
        within_budget(work)?;
        if let Some(inline) = e.attr("style") {
            hits.push(((false, 2, (0, 0, 0)), declarations(&without_comments(inline)).into()));
        }
        for (_, ds) in &hits {
            spend(&mut held, ds.iter().map(|d| d.name.len() + d.value.len() + 16).sum())?;
        }
        let mut decls: Vec<_> = hits.iter().flat_map(|(key, ds)| ds.iter().map(move |d| ((d.important, key.1, key.2), d))).collect();
        decls.sort_by_key(|(key, _)| *key);

        let mut style = Style { font_size: parent.map_or(16.0, |p| p.font_size), ..Style::default() };
        if let Some(p) = parent {
            style.vars = p.vars.clone();
            spend(&mut held, INHERITED.iter().filter_map(|k| p.props.get(*k)).map(String::len).sum())?;
            style.props.extend(INHERITED.iter().filter_map(|k| Some(((*k).to_string(), p.props.get(*k)?.clone()))));
        }
        // An element with variables of its own gets a copy of those above it.
        if decls.iter().any(|(_, d)| d.name.starts_with("--")) {
            spend(&mut held, style.vars.iter().map(|(k, v)| k.len() + v.len() + 16).sum())?;
        }
        for (_, d) in decls.iter().filter(|(_, d)| d.name.starts_with("--")) {
            Rc::make_mut(&mut style.vars).insert(d.name.clone(), d.value.clone());
        }
        let vars = style.vars.clone();
        for (_, d) in decls.iter().filter(|(_, d)| !d.name.starts_with("--")) {
            let Some(value) = Substitution { vars: &vars, steps: &mut steps }.apply(&d.value, 0) else {
                notes.add(&format!("`{}` uses a variable that has no value", d.name), &who);
                continue;
            };
            for (name, value) in longhands(&d.name, &value, notes, &who) {
                spend(&mut held, value.len())?;
                match value.to_ascii_lowercase().as_str() {
                    "inherit" => match parent.and_then(|p| p.get(&name)) {
                        Some(v) => style.set(&name, v, notes, &who),
                        None => drop(style.props.remove(&name)),
                    },
                    "initial" => match name.as_str() {
                        // Without a value these take the parent's, or none.
                        "color" => style.set(&name, "#000000", notes, &who),
                        "font-size" => style.set(&name, "medium", notes, &who),
                        "list-style-type" => style.set(&name, "disc", notes, &who),
                        _ => drop(style.props.remove(&name)),
                    },
                    "unset" | "revert" => match parent.and_then(|p| p.get(&name)).filter(|_| INHERITED.contains(&name.as_str())) {
                        Some(v) => style.set(&name, v, notes, &who),
                        None => drop(style.props.remove(&name)),
                    },
                    _ => style.set(&name, &value, notes, &who),
                }
            }
        }
        settle(&mut style, parent, (&mut root_size, i == 0), view, notes, &who);
        out.push(style);
    }
    Ok(out)
}

/// Turn `style`'s relative values into px and plain colours, the font size first: the others lean
/// on it.
fn settle(style: &mut Style, parent: Option<&Style>, root: (&mut f64, bool), view: (f64, Option<f64>), notes: &mut Notes, who: &str) {
    let above = parent.map_or(16.0, |p| p.font_size);
    let units = Units { em: above, rem: *root.0, view };
    if let Some(v) = style.get("font-size").map(|v| resolved(v, units, "")) {
        match font_size(&v, above) {
            Some(s) => style.font_size = s,
            None => notes.add(&format!("`font-size: {v}` is not supported"), who),
        }
    }
    style.props.insert("font-size".into(), format!("{}px", style.font_size));
    if root.1 {
        *root.0 = style.font_size;
    }
    let units = Units { em: style.font_size, rem: *root.0, view };
    let inherited = parent.and_then(|p| p.get("color")).unwrap_or("#000000").to_string();
    let color = style.get("color").map_or_else(|| inherited.clone(), |v| resolved(v, units, &inherited));
    let usable = color.len() <= MAX_COLOR_BYTES && css_color(&color).is_some();
    if !usable {
        notes.add(&format!("`color: {color}` is not supported"), who);
    }
    style.props.insert("color".into(), if usable { color.clone() } else { inherited.clone() });
    let color = if usable { color } else { inherited };
    let lengths: Vec<String> = style.props.keys().filter(|k| !matches!(k.as_str(), "font-family" | "font-size" | "color")).cloned().collect();
    for name in lengths {
        let Some(v) = style.props.get(&name).map(|v| resolved(v, units, &color)) else { continue };
        let math = v.replace("minmax(", "");
        if name != "background-image" && ["calc(", "clamp(", "min(", "max("].iter().any(|f| math.contains(f)) {
            notes.add(&format!("`{name}`: calc(), min(), max() and clamp() are ignored"), who);
            style.props.remove(&name);
            continue;
        }
        // A percentage of the text is a length for the texts inside.
        let v = match (name.as_str(), length(&v)) {
            ("line-height", Some(Len::Pct(p))) => format!("{}px", style.font_size * p / 100.0),
            _ => v,
        };
        style.props.insert(name, v);
    }
}
