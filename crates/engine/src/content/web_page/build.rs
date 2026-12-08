//! From styled elements to layers: block boxes become auto layout frames (vertical, or the
//! direction of a flex container; a grid of its column count), runs of inline content become
//! text layers with styled ranges, images and other embedded content become placeholders, and
//! inline SVG is imported as vectors.
//!
//! Two passes: [`Builder::gather`] reads the elements into boxes with their styles, then
//! [`Builder::place`] sizes each box in its parent, top down. A box fills its parent's width only
//! where that width is known (a fixed frame, or one filling a known width): auto layout can't
//! fill along a size that comes from the children, so inside a frame that hugs, children hug.

use figcraft_color::Color;
use serde_json::{Map, Value, json};

use super::css::{self, Viewport};
use super::html::{Child, Element};
use super::style::{self, Sheet, Style};
use crate::cmd::props::{styled_name, weight_name};

/// The most layers one page makes; the rest is left out (with a note).
pub(super) const MAX_LAYERS: usize = 5_000;
/// The deepest nesting of layers made; deeper content is left out.
const MAX_NESTING: usize = 64;
/// The placeholder colour of images and embedded content that isn't fetched.
const PLACEHOLDER: &str = "#E3E3E3";
/// Text longer than this (characters) in a row takes the row's free width and wraps, as a
/// shrinking flex item does, instead of running on in one line.
const LONG_TEXT: usize = 40;

/// A layer to make: `node.create` params without `children`, what is set on it after it is made,
/// and the layers inside it.
#[derive(Debug, Default)]
pub(super) struct Plan {
    /// `node.create` params but `props` and `children`.
    pub params: Map<String, Value>,
    /// Its `props` (`node.set` keys).
    pub props: Map<String, Value>,
    /// Text ranges styled after the text is made (`node.set` props with `start` and `end`).
    pub runs: Vec<Map<String, Value>>,
    /// Inline SVG source to import into the frame.
    pub svg: Option<String>,
    pub children: Vec<Plan>,
}

impl Plan {
    /// The `node.create` params of this layer and the ones inside it.
    pub fn create_params(&self) -> Value {
        let mut p = self.params.clone();
        if !self.props.is_empty() {
            p.insert("props".into(), Value::Object(self.props.clone()));
        }
        if !self.children.is_empty() {
            p.insert("children".into(), Value::Array(self.children.iter().map(Plan::create_params).collect()));
        }
        Value::Object(p)
    }
}

/// Counts of what the conversion left out or replaced.
#[derive(Debug, Default)]
pub(super) struct Notes {
    pub images: usize,
    pub backgrounds: usize,
    pub floats: usize,
    pub transforms: usize,
    pub layers_cut: bool,
    pub too_deep: bool,
    /// The page's `html` or `body` is `display: none`: nothing of it shows.
    pub page_hidden: bool,
    pub missing_fonts: std::collections::BTreeSet<String>,
}

impl Notes {
    pub fn messages(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.images > 0 {
            out.push(format!(
                "{} image{s} and embedded item{s} became grey placeholders: images aren't downloaded",
                self.images,
                s = plural(self.images)
            ));
        }
        if self.backgrounds > 0 {
            out.push(format!("{} background image{s} and gradient{s} were left out", self.backgrounds, s = plural(self.backgrounds)));
        }
        if self.floats > 0 {
            out.push(format!("{} floated element{} were placed in the flow instead", self.floats, plural(self.floats)));
        }
        if self.transforms > 0 {
            out.push(format!("{} CSS transform{} were left out", self.transforms, plural(self.transforms)));
        }
        if self.layers_cut {
            out.push(format!("the page makes more than {MAX_LAYERS} layers: the rest was left out"));
        }
        if self.too_deep {
            out.push(format!("content nested more than {MAX_NESTING} levels deep was left out"));
        }
        if self.page_hidden {
            out.push("the page's html or body element is display: none, so its content was left out".into());
        }
        if !self.missing_fonts.is_empty() {
            let list: Vec<&str> = self.missing_fonts.iter().map(String::as_str).collect();
            out.push(format!("fonts that aren't installed: {} (the text keeps their names)", list.join(", ")));
        }
        out
    }
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Dir {
    Vertical,
    Horizontal,
    Grid,
}

/// What a child needs to know of the frame it goes in.
#[derive(Clone, Copy, Debug)]
struct Parent {
    dir: Dir,
    /// Its content width is known (it is fixed, or fills a frame whose width is known).
    definite_w: bool,
    /// That width, when it can be told.
    width: Option<f64>,
    /// Its children wrap (a wrapping flex row, or inline content).
    wrap: bool,
    /// Its children keep their own width across the flow (`align-items` other than stretch).
    cross_hug: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Width {
    Auto,
    Px(f64),
    Percent(f64),
}

/// A box read from an element, before it is sized in its parent.
struct Built {
    plan: Plan,
    /// Inline-level: flows with text rather than stacking.
    inline: bool,
    /// Margins, top, right, bottom, left (negative ones read as 0).
    margin: [f64; 4],
    /// Centred by `margin: auto` on both sides.
    centred: bool,
    width: Width,
    fixed_h: bool,
    /// `flex-grow` above 0.
    grow: bool,
    /// Taken out of the flow (`position: absolute` or `fixed`).
    absolute: bool,
    /// Characters of text in it.
    text_len: usize,
    /// A rule (`hr`): as wide as its parent.
    rule: bool,
    /// A frame's content; `None` for a layer that has none (a placeholder, an SVG).
    frame: Option<Frame>,
}

/// A frame's content and how it lays it out.
struct Frame {
    items: Vec<Item>,
    dir: Dir,
    flex: bool,
    wrap: bool,
    cross_hug: bool,
    /// Padding plus borders, top, right, bottom, left.
    inset: [f64; 4],
    /// The CSS gap along and across the flow, if set.
    gap: Option<f64>,
    cross_gap: Option<f64>,
    /// Grid: its column count.
    columns: u32,
}

/// One flow item of a frame: inline content gathered into one text, or a layer of its own.
enum Item {
    Text(Vec<Span>),
    Layer(Box<Built>),
}

#[derive(Clone, Debug, PartialEq)]
struct SpanStyle {
    color: String,
    size: f64,
    weight: u16,
    italic: bool,
    family: Option<String>,
    line: Option<Value>,
    spacing: Option<f64>,
    decoration: Option<&'static str>,
    case: Option<&'static str>,
    link: Option<String>,
    align: &'static str,
    /// `visibility: hidden`: it keeps its place in the line but isn't drawn (its colour is clear).
    hidden: bool,
}

impl SpanStyle {
    /// Its text properties as `node.set` takes them, every one of them.
    fn props(&self) -> Map<String, Value> {
        let mut p = Map::new();
        p.insert("fontFamily".into(), json!(self.family.clone().unwrap_or_else(|| figcraft_doc::TextStyle::default().font_family)));
        p.insert("fontSize".into(), json!((self.size * 100.0).round() / 100.0));
        p.insert("fontStyle".into(), json!(styled_name(weight_name(self.weight), self.italic)));
        p.insert("lineHeight".into(), self.line.clone().unwrap_or_else(|| json!("auto")));
        p.insert("letterSpacing".into(), json!(self.spacing.unwrap_or(0.0)));
        p.insert("textDecoration".into(), json!(self.decoration.unwrap_or("none")));
        p.insert("textCase".into(), json!(self.case.unwrap_or("original")));
        p.insert("hyperlink".into(), self.link.clone().map_or(Value::Null, Value::String));
        p
    }
}

#[derive(Clone, Debug)]
struct Span {
    text: String,
    style: SpanStyle,
}

#[derive(Clone, Copy, PartialEq)]
enum Space {
    Collapse,
    /// Spaces collapse, line breaks stay.
    Lines,
    Keep,
}

/// Inline content of one frame being gathered.
#[derive(Default)]
struct Gather {
    items: Vec<Item>,
    spans: Vec<Span>,
}

impl Gather {
    fn ends_in_space(&self) -> bool {
        self.spans.last().and_then(|s| s.text.chars().last()).is_none_or(|c| c == ' ' || c == '\n')
    }

    fn push(&mut self, text: &str, style: &SpanStyle) {
        if text.is_empty() {
            return;
        }
        match self.spans.last_mut() {
            Some(last) if last.style == *style => last.text.push_str(text),
            _ => self.spans.push(Span { text: text.to_string(), style: style.clone() }),
        }
    }

    fn text(&mut self, t: &str, style: &SpanStyle, space: Space) {
        let mut out = String::new();
        let mut at_space = self.ends_in_space();
        for c in t.chars() {
            let c = if c == '\r' { '\n' } else { c };
            match (space, c) {
                (Space::Keep, c) => {
                    out.push(c);
                    at_space = c == ' ' || c == '\n';
                }
                (Space::Lines, '\n') => {
                    out.push('\n');
                    at_space = true;
                }
                (_, c) if c.is_ascii_whitespace() => {
                    if !at_space {
                        out.push(' ');
                        at_space = true;
                    }
                }
                (_, c) => {
                    out.push(c);
                    at_space = false;
                }
            }
        }
        self.push(&out, style);
    }

    fn line_break(&mut self, style: &SpanStyle) {
        if let Some(last) = self.spans.last_mut() {
            let kept = last.text.trim_end_matches(' ').len();
            last.text.truncate(kept);
        }
        self.push("\n", style);
    }

    /// The gathered text as an item, if it has anything to show.
    fn flush(&mut self) {
        let mut spans = std::mem::take(&mut self.spans);
        while let Some(last) = spans.last_mut() {
            let kept = last.text.trim_end_matches([' ', '\n']).len();
            last.text.truncate(kept);
            if last.text.is_empty() {
                spans.pop();
            } else {
                break;
            }
        }
        while spans.first().is_some_and(|s| s.text.trim_start_matches(' ').is_empty()) {
            spans.remove(0);
        }
        if let Some(first) = spans.first_mut() {
            first.text = first.text.trim_start_matches(' ').to_string();
        }
        if !spans.is_empty() {
            self.items.push(Item::Text(spans));
        }
    }
}

pub(super) struct Builder<'a> {
    sheets: &'a [Sheet],
    vp: Viewport,
    root_font: f64,
    layers: usize,
    /// The page's address, for its links.
    base: Option<&'a str>,
    pub notes: Notes,
    families: std::collections::HashMap<String, Option<String>>,
}

impl<'a> Builder<'a> {
    pub fn new(sheets: &'a [Sheet], vp: Viewport, base: Option<&'a str>) -> Self {
        Self { sheets, vp, root_font: 16.0, layers: 0, base, notes: Notes::default(), families: Default::default() }
    }

    /// The page as one frame `vp.width` wide named `name`.
    pub fn page(&mut self, html: &Element, body: &Element, name: &str) -> Plan {
        let html_style = style::compute(html, &[], &Style::initial(), self.sheets, self.vp, 16.0);
        self.root_font = html_style.font;
        let body_style = style::compute(body, &[html], &html_style, self.sheets, self.vp, self.root_font);
        let side = |k: &str| {
            self.len(&body_style, &format!("margin-{k}")).unwrap_or(0.0).max(0.0)
                + self.len(&body_style, &format!("padding-{k}")).unwrap_or(0.0).max(0.0)
        };
        let inset = [side("top"), side("right"), side("bottom"), side("left")];
        let none = |s: &Style| s.get("display").is_some_and(|d| d.split_whitespace().next().is_some_and(|d| d.eq_ignore_ascii_case("none")));
        // A hidden root shows nothing: an empty page in the default background.
        let hidden = none(&html_style) || none(&body_style);
        let fill = if hidden { None } else { background(&body_style).or_else(|| background(&html_style)) };
        let fill = fill.unwrap_or_else(|| "#FFFFFF".into());
        self.layers += 1;
        let display = body_style.get("display").map(|d| d.to_ascii_lowercase()).unwrap_or_default();
        // The page is a block, whatever level the body asks for: it keeps the viewport's width.
        let display = blockified(display.split_whitespace().next().unwrap_or("block")).to_string();
        let display = if hidden { "block".to_string() } else { display };
        let items = if hidden {
            self.notes.page_hidden = true;
            Vec::new()
        } else {
            self.gather(body, &[html], &body_style, &display, None, 1)
        };
        let mut plan = Plan::default();
        plan.params.insert("type".into(), json!("frame"));
        plan.params.insert("name".into(), json!(name));
        plan.params.insert("x".into(), json!(0));
        plan.params.insert("y".into(), json!(0));
        plan.params.insert("width".into(), json!(self.vp.width));
        plan.params.insert("height".into(), json!(self.vp.height));
        plan.params.insert("select".into(), json!(false));
        let props = &mut plan.props;
        props.insert("fill".into(), json!(fill));
        props.insert("clip".into(), json!(true));
        props.insert("sizingV".into(), json!("hug"));
        // Laid out as the body asks (a flex row, a grid), at the viewport's width.
        let frame = self.flow(&body_style, &display, items, inset, &mut plan.props);
        self.lay_out(&mut plan, frame, true, Some(self.vp.width));
        plan
    }

    fn len(&self, s: &Style, k: &str) -> Option<f64> {
        s.get(k).and_then(|v| css::length_px(&v, s.font, self.root_font, self.vp))
    }

    // ---- Pass 1: elements to boxes --------------------------------------------------------------

    /// The flow items of `el`'s content (its ancestors `ancestors`, outermost first), `el` being
    /// displayed as `display`. A flex or grid container's child elements are items of their own;
    /// elsewhere inline elements join the text around them.
    fn gather(&mut self, el: &Element, ancestors: &[&Element], style: &Style, display: &str, link: Option<&str>, depth: usize) -> Vec<Item> {
        let mut g = Gather::default();
        let items_apart = display.ends_with("flex") || display.ends_with("grid");
        self.gather_into(&mut g, el, ancestors, style, link, depth, items_apart);
        g.flush();
        // Text layers count toward the budget too; past it, no more of them are made.
        let mut items = g.items;
        let mut kept = Vec::with_capacity(items.len());
        for item in items.drain(..) {
            if matches!(item, Item::Text(_)) {
                if self.layers >= MAX_LAYERS {
                    self.notes.layers_cut = true;
                    continue;
                }
                self.layers += 1;
            }
            kept.push(item);
        }
        kept
    }

    /// [`Self::gather`] into `g`; `items_apart`: `el`'s children are flex or grid items.
    #[allow(clippy::too_many_arguments)]
    fn gather_into(
        &mut self,
        g: &mut Gather,
        el: &Element,
        ancestors: &[&Element],
        style: &Style,
        link: Option<&str>,
        depth: usize,
        items_apart: bool,
    ) {
        let span = self.span_style(style, link);
        let space = match style.get("white-space").as_deref() {
            Some("pre" | "pre-wrap" | "break-spaces") => Space::Keep,
            Some("pre-line") => Space::Lines,
            _ => Space::Collapse,
        };
        let mut inner: Vec<&Element> = ancestors.to_vec();
        inner.push(el);
        let mut list_items = 0usize;
        for child in &el.children {
            match child {
                Child::Text(t) => g.text(t, &span, space),
                Child::Element(c) => {
                    if c.tag == "br" {
                        g.line_break(&span);
                        continue;
                    }
                    if c.tag == "input" && c.attr("type").is_some_and(|t| t.eq_ignore_ascii_case("hidden")) {
                        continue;
                    }
                    let cs = style::compute(c, &inner, style, self.sheets, self.vp, self.root_font);
                    let display = cs.get("display").map(|d| d.to_ascii_lowercase()).unwrap_or_else(|| "inline".into());
                    let mut display = display.split_whitespace().next().unwrap_or("inline").to_string();
                    if display == "none" {
                        continue;
                    }
                    // Inline with no box of its own: styled text, not a frame.
                    let plain_inline = display == "inline" && !is_replaced(&c.tag) && !self.has_box(&cs);
                    if items_apart {
                        // Flex and grid items are blocks (CSS "blockifies" them), each a layer.
                        display = blockified(&display).to_string();
                    }
                    let c_link = if c.tag == "a" { c.attr("href").and_then(|h| self.link(h)) } else { link.map(str::to_string) };
                    if depth >= MAX_NESTING {
                        self.notes.too_deep = true;
                        continue;
                    }
                    if display == "contents" {
                        // Its children take its place, as items of `el` still.
                        self.gather_into(g, c, &inner, &cs, c_link.as_deref(), depth + 1, items_apart);
                        continue;
                    }
                    if plain_inline {
                        // In a flex or grid container it is an item of its own (a text layer, its
                        // text not joined to its neighbours'); elsewhere it joins the text around it.
                        if items_apart {
                            g.flush();
                        }
                        self.gather_into(g, c, &inner, &cs, c_link.as_deref(), depth + 1, false);
                        if items_apart {
                            g.flush();
                        }
                        continue;
                    }
                    g.flush();
                    let marker = if display == "list-item" {
                        list_items += 1;
                        list_marker(el, &cs, list_items)
                    } else {
                        None
                    };
                    if let Some(built) = self.element(c, &inner, &cs, &display, c_link.as_deref(), marker, depth + 1) {
                        g.items.push(Item::Layer(Box::new(built)));
                    }
                }
            }
        }
    }

    /// Whether an inline element draws a box of its own (a background, a border or padding), so
    /// it becomes a frame rather than styled text.
    fn has_box(&self, s: &Style) -> bool {
        background(s).is_some()
            || ["top", "right", "bottom", "left"]
                .iter()
                .any(|k| self.len(s, &format!("padding-{k}")).is_some_and(|p| p > 0.0) || self.border_width(s, k) > 0.0)
    }

    /// A link the text keeps: an absolute address, or one read against the page's.
    fn link(&self, href: &str) -> Option<String> {
        let h = href.trim();
        let lower = h.to_ascii_lowercase();
        if lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("mailto:") || lower.starts_with("tel:") {
            return Some(h.to_string());
        }
        if lower.starts_with("javascript:") || lower.starts_with('#') || h.is_empty() {
            return None;
        }
        self.base.and_then(|b| super::resolve_url(b, h))
    }

    fn span_style(&mut self, s: &Style, link: Option<&str>) -> SpanStyle {
        let hidden = s.is("visibility", "hidden") || s.is("visibility", "collapse");
        let color = color_of(s, "color").unwrap_or(Color::BLACK);
        let color = if hidden { color.with_alpha(0.0) } else { color }.to_css_hex();
        let weight = match s.get("font-weight").map(|w| w.to_ascii_lowercase()).as_deref() {
            Some("bold" | "bolder") => 700,
            Some("lighter") => 300,
            Some(w) => w.parse::<f64>().map_or(400, |n| n.clamp(100.0, 900.0) as u16),
            None => 400,
        };
        let italic = s.get("font-style").is_some_and(|v| v.starts_with("italic") || v.starts_with("oblique"));
        let family = s.get("font-family").and_then(|f| self.family(&f));
        let line = s.get("line-height").and_then(|lh| {
            if let Some(px) = lh.strip_suffix("px").and_then(|n| n.trim().parse::<f64>().ok()) {
                Some(json!((px.max(0.0) * 100.0).round() / 100.0))
            } else {
                lh.parse::<f64>().ok().filter(|n| n.is_finite() && *n > 0.0).map(|n| json!(format!("{}%", (n * 100.0).round())))
            }
        });
        let spacing = self.len(s, "letter-spacing").filter(|v| *v != 0.0);
        let deco = s.get("text-decoration-line").map(|d| d.to_ascii_lowercase()).unwrap_or_default();
        let decoration = if deco.contains("underline") {
            Some("underline")
        } else if deco.contains("line-through") {
            Some("strikethrough")
        } else {
            None
        };
        let case = match s.get("text-transform").map(|t| t.to_ascii_lowercase()).as_deref() {
            Some("uppercase") => Some("upper"),
            Some("lowercase") => Some("lower"),
            Some("capitalize") => Some("title"),
            _ => None,
        };
        let align = match s.get("text-align").map(|t| t.to_ascii_lowercase()).as_deref() {
            Some("center" | "-webkit-center") => "center",
            Some("right" | "end" | "-webkit-right") => "right",
            Some("justify") => "justified",
            _ => "left",
        };
        SpanStyle { color, size: s.font, weight, italic, family, line, spacing, decoration, case, link: link.map(str::to_string), align, hidden }
    }

    /// The family a `font-family` list draws with: the first one installed, else the first named
    /// one (kept, and listed as missing), else the default.
    fn family(&mut self, list: &str) -> Option<String> {
        if let Some(found) = self.families.get(list) {
            return found.clone();
        }
        let names: Vec<String> =
            list.split(',').map(|f| f.trim().trim_matches(|c| c == '"' || c == '\'').trim().to_string()).filter(|f| !f.is_empty()).collect();
        let installed = names.iter().find(|f| !is_generic(f) && figcraft_text::fontdb::has_family(f)).cloned();
        let found = installed.or_else(|| match names.iter().find(|f| !is_generic(f)) {
            Some(first) => {
                self.notes.missing_fonts.insert(first.clone());
                Some(first.clone())
            }
            None if names.iter().any(|f| f.eq_ignore_ascii_case("monospace") || f.eq_ignore_ascii_case("ui-monospace")) => {
                ["Roboto Mono", "JetBrains Mono", "Consolas", "Menlo", "DejaVu Sans Mono", "Courier New"]
                    .iter()
                    .find(|f| figcraft_text::fontdb::has_family(f))
                    .map(|f| f.to_string())
            }
            None => None,
        });
        self.families.insert(list.to_string(), found.clone());
        found
    }

    /// The box of element `el` (displayed as `display`).
    #[allow(clippy::too_many_arguments)]
    fn element(
        &mut self,
        el: &Element,
        ancestors: &[&Element],
        s: &Style,
        display: &str,
        link: Option<&str>,
        marker: Option<String>,
        depth: usize,
    ) -> Option<Built> {
        if self.layers >= MAX_LAYERS {
            self.notes.layers_cut = true;
            return None;
        }
        self.layers += 1;
        let blockified = display.starts_with("block") || display == "flex" || display == "grid" || display == "list-item";
        let inline = display.starts_with("inline") || (is_replaced(&el.tag) && !blockified);
        let margin_of = |k: &str| self.len(s, &format!("margin-{k}")).unwrap_or(0.0).max(0.0);
        let margin = [margin_of("top"), margin_of("right"), margin_of("bottom"), margin_of("left")];
        let centred = s.is("margin-left", "auto") && s.is("margin-right", "auto");
        if s.get("float").is_some_and(|f| f != "none") {
            self.notes.floats += 1;
        }
        if s.get("transform").is_some_and(|t| t != "none") {
            self.notes.transforms += 1;
        }
        let absolute = matches!(s.get("position").as_deref(), Some("absolute" | "fixed"));
        let grow = s.get("flex-grow").and_then(|g| g.parse::<f64>().ok()).is_some_and(|g| g > 0.0);
        let mut plan = Plan::default();
        plan.params.insert("name".into(), json!(layer_name(el)));
        {
            let props = &mut plan.props;
            if let Some(o) = s.get("opacity").and_then(|o| o.parse::<f64>().ok().or_else(|| css::percent(&o).map(|p| p / 100.0))) {
                props.insert("opacity".into(), json!(o.clamp(0.0, 1.0)));
            }
            if s.is("visibility", "hidden") || s.is("visibility", "collapse") {
                props.insert("visible".into(), json!(false));
            }
        }
        if absolute {
            plan.props.insert("absolute".into(), json!(true));
            plan.params.insert("x".into(), json!(self.len(s, "left").unwrap_or(0.0)));
            plan.params.insert("y".into(), json!(self.len(s, "top").unwrap_or(0.0)));
        }
        let mut built =
            Built { plan, inline, margin, centred, width: Width::Auto, fixed_h: false, grow, absolute, text_len: 0, rule: false, frame: None };
        if let Some((w, h)) = self.leaf_kind(el, s, &mut built) {
            return Some(leaf(built, w, h));
        }
        self.frame_box(el, ancestors, s, display, link, marker, depth, &mut built);
        Some(built)
    }

    /// The size of a layer drawn as something other than a frame of content (a placeholder,
    /// an SVG, a rule, a check box), set up in `b`; `None` for a frame.
    fn leaf_kind(&mut self, el: &Element, s: &Style, b: &mut Built) -> Option<(f64, f64)> {
        match el.tag.as_str() {
            "img" | "video" | "canvas" | "iframe" | "object" | "embed" | "audio" => {
                self.notes.images += 1;
                let (w, h) = self.replaced_size(el, s, if el.tag == "img" { (100.0, 100.0) } else { (300.0, 150.0) });
                b.plan.params.insert("type".into(), json!("rectangle"));
                if let Some(alt) = el.attr("alt").map(str::trim).filter(|a| !a.is_empty()) {
                    b.plan.params.insert("name".into(), json!(format!("img: {alt}")));
                }
                b.plan.props.insert("fill".into(), json!(PLACEHOLDER));
                self.corners(s, &mut b.plan.props, Some(w.min(h)));
                Some((w, h))
            }
            "svg" => {
                let (w, h) = self.replaced_size(el, s, svg_size(el).unwrap_or((24.0, 24.0)));
                b.plan.params.insert("type".into(), json!("frame"));
                b.plan.props.insert("fills".into(), json!([]));
                b.plan.props.insert("clip".into(), json!(false));
                let color = color_of(s, "color").unwrap_or(Color::BLACK).to_css_hex();
                b.plan.svg = el.raw.as_deref().map(|raw| with_current_color(raw, &color));
                Some((w, h))
            }
            "hr" => {
                let w = Some(self.border_width(s, "top")).filter(|w| *w > 0.0).unwrap_or(1.0);
                b.plan.params.insert("type".into(), json!("rectangle"));
                let c = color_of(s, "border-top-color").unwrap_or(Color::from_rgba8(128, 128, 128, 255));
                b.plan.props.insert("fill".into(), json!(c.to_css_hex()));
                b.rule = true;
                b.inline = false;
                Some((self.len(s, "width").unwrap_or(100.0), w))
            }
            "input" if matches!(el.attr("type").map(str::to_ascii_lowercase).as_deref(), Some("checkbox" | "radio")) => {
                let radio = el.attr("type").is_some_and(|t| t.eq_ignore_ascii_case("radio"));
                b.plan.params.insert("type".into(), json!(if radio { "ellipse" } else { "rectangle" }));
                let checked = el.attr("checked").is_some();
                let props = &mut b.plan.props;
                props.insert("fill".into(), json!(if checked { "#0075FF" } else { "#FFFFFF" }));
                props.insert("stroke".into(), json!("#767676"));
                props.insert("strokeWeight".into(), json!(1));
                props.insert("strokeAlign".into(), json!("inside"));
                if !radio {
                    props.insert("cornerRadius".into(), json!(2));
                }
                b.inline = true;
                Some((13.0, 13.0))
            }
            _ => None,
        }
    }

    /// `b` as a frame of `el`'s content.
    #[allow(clippy::too_many_arguments)]
    fn frame_box(
        &mut self,
        el: &Element,
        ancestors: &[&Element],
        s: &Style,
        display: &str,
        link: Option<&str>,
        marker: Option<String>,
        depth: usize,
        b: &mut Built,
    ) {
        // A frame.
        b.plan.params.insert("type".into(), json!("frame"));
        let mut items = match el.tag.as_str() {
            "input" | "textarea" | "select" => self.field_text(el, s),
            _ => self.gather(el, ancestors, s, display, link, depth),
        };
        if let Some(m) = marker {
            let span = self.span_style(s, link);
            match items.first_mut() {
                Some(Item::Text(spans)) => spans.insert(0, Span { text: m, style: span }),
                _ => items.insert(0, Item::Text(vec![Span { text: m, style: span }])),
            }
        }
        b.text_len = items
            .iter()
            .map(|i| match i {
                Item::Text(spans) => spans.iter().map(|s| s.text.chars().count()).sum(),
                Item::Layer(b) => b.text_len,
            })
            .sum();
        self.paint(s, &mut b.plan.props);
        let border = ["top", "right", "bottom", "left"].map(|k| self.border_width(s, k));
        self.strokes(s, border, &mut b.plan.props);
        let pad = ["top", "right", "bottom", "left"].map(|k| self.len(s, &format!("padding-{k}")).unwrap_or(0.0).max(0.0));
        let inset = [pad[0] + border[0], pad[1] + border[1], pad[2] + border[2], pad[3] + border[3]];
        self.frame_size(s, inset, b);
        b.frame = Some(self.flow(s, display, items, inset, &mut b.plan.props));
    }

    /// How a frame displayed as `display` lays out `items`: its direction, wrapping, alignment
    /// (in `props`) and gaps; `inset` is its padding and borders.
    fn flow(&self, s: &Style, display: &str, items: Vec<Item>, inset: [f64; 4], props: &mut Map<String, Value>) -> Frame {
        let flex = display.ends_with("flex");
        let grid = display.ends_with("grid");
        let mut dir = if flex {
            let d = s.get("flex-direction").unwrap_or_default().to_ascii_lowercase();
            if d.starts_with("column") { Dir::Vertical } else { Dir::Horizontal }
        } else if grid && grid_columns(s) > 1 {
            Dir::Grid
        } else if display == "table-row" {
            Dir::Horizontal
        } else {
            Dir::Vertical
        };
        // Inline content with boxes in it (a sentence with a button) lines up in a wrapping row.
        let inline_row = !flex
            && dir == Dir::Vertical
            && items.iter().all(|i| matches!(i, Item::Text(_)) || matches!(i, Item::Layer(b) if b.inline))
            && items.iter().any(|i| matches!(i, Item::Layer(_)));
        if inline_row {
            dir = Dir::Horizontal;
        }
        let wrap = inline_row || (flex && s.get("flex-wrap").is_some_and(|w| w.starts_with("wrap")));
        let cross_hug = frame_align(s, flex, grid, inline_row, props);
        let (row_gap, col_gap) = (self.len(s, "row-gap").map(|g| g.max(0.0)), self.len(s, "column-gap").map(|g| g.max(0.0)));
        let (gap, cross_gap) = match (dir, flex || grid) {
            (Dir::Vertical, true) => (row_gap, col_gap),
            (Dir::Horizontal, true) => (col_gap, row_gap),
            (Dir::Grid, _) => (col_gap, row_gap),
            // Words and inline boxes are a space apart.
            (_, false) if inline_row => (Some((s.font * 0.25).round()), Some(0.0)),
            _ => (None, None),
        };
        Frame { items, dir, flex: flex || grid, wrap, cross_hug, inset, gap, cross_gap, columns: grid_columns(s) }
    }

    /// A frame's own size, clipping and limits: CSS sizes the content box unless
    /// `box-sizing: border-box`; `inset` is its padding and borders.
    fn frame_size(&self, s: &Style, inset: [f64; 4], b: &mut Built) {
        let border_box = s.is("box-sizing", "border-box");
        let extra_w = if border_box { 0.0 } else { inset[1] + inset[3] };
        let extra_h = if border_box { 0.0 } else { inset[0] + inset[2] };
        b.width = match s.get("width") {
            Some(w) => match css::length_px(&w, s.font, self.root_font, self.vp) {
                Some(px) => Width::Px((px + extra_w).max(0.0)),
                None => css::percent(&w).map_or(Width::Auto, Width::Percent),
            },
            None => Width::Auto,
        };
        let height = self.len(s, "height").map(|h| (h + extra_h).max(0.0));
        b.fixed_h = height.is_some();
        b.plan.params.insert("height".into(), json!(height.unwrap_or(0.0)));
        let fixed_w = match b.width {
            Width::Px(w) => Some(w),
            _ => None,
        };
        let props = &mut b.plan.props;
        props.insert("clip".into(), json!(matches!(s.get("overflow").as_deref(), Some("hidden" | "clip" | "auto" | "scroll"))));
        if !b.fixed_h {
            props.insert("sizingV".into(), json!("hug"));
        }
        for (k, prop) in [("min-width", "minWidth"), ("max-width", "maxWidth"), ("min-height", "minHeight"), ("max-height", "maxHeight")] {
            if let Some(v) = s.get(k).and_then(|v| css::length_px(&v, s.font, self.root_font, self.vp)).filter(|v| *v > 0.0) {
                props.insert(prop.into(), json!(v));
            }
        }
        self.corners(s, &mut b.plan.props, fixed_w.zip(height).map(|(w, h)| w.min(h)));
    }
}

/// A flex or grid container's alignment, or an inline row's (from `text-align`), in `props`;
/// whether its children keep their own width across the flow (`align-items` other than stretch).
fn frame_align(s: &Style, flex: bool, grid: bool, inline_row: bool, props: &mut Map<String, Value>) -> bool {
    let mut cross_hug = false;
    if flex || grid {
        let main = match s.get("justify-content").unwrap_or_default().to_ascii_lowercase().as_str() {
            "center" => "center",
            "flex-end" | "end" | "right" => "max",
            "space-between" => "spaceBetween",
            "space-around" => "spaceAround",
            "space-evenly" => "spaceEvenly",
            _ => "min",
        };
        let cross = match s.get("align-items").unwrap_or_default().to_ascii_lowercase().as_str() {
            "center" => "center",
            "flex-end" | "end" => "max",
            "baseline" if flex => "baseline",
            "flex-start" | "start" => "min",
            _ => "",
        };
        cross_hug = !cross.is_empty();
        props.insert("mainAlign".into(), json!(main));
        props.insert("crossAlign".into(), json!(if cross.is_empty() { "min" } else { cross }));
    } else if inline_row {
        props.insert("crossAlign".into(), json!("center"));
        let align = match s.get("text-align").map(|t| t.to_ascii_lowercase()).as_deref() {
            Some("center") => "center",
            Some("right" | "end") => "max",
            _ => "min",
        };
        props.insert("mainAlign".into(), json!(align));
    }
    cross_hug
}

impl Builder<'_> {
    /// The text of a form field: its value, else its placeholder (greyed), else the chosen option.
    fn field_text(&mut self, el: &Element, s: &Style) -> Vec<Item> {
        let mut span = self.span_style(s, None);
        let text = match el.tag.as_str() {
            "textarea" => el.text(),
            "select" => {
                let mut chosen = None;
                el.walk(&mut |e| {
                    if e.tag == "option" && (chosen.is_none() || e.attr("selected").is_some()) {
                        chosen = Some(e.text());
                    }
                });
                format!("{}  ▾", chosen.unwrap_or_default().trim())
            }
            _ => match el.attr("value").filter(|v| !v.is_empty()) {
                Some(v) => v.to_string(),
                None => {
                    span.color = "#757575".into();
                    el.attr("placeholder").unwrap_or("").to_string()
                }
            },
        };
        let text = text.trim();
        if text.is_empty() {
            return Vec::new();
        }
        vec![Item::Text(vec![Span { text: text.to_string(), style: span }])]
    }

    /// The size of an image, a video or an SVG: its CSS size, else its `width` and `height`
    /// attributes, else `default`; with one side given, the other keeps `default`'s proportions.
    fn replaced_size(&self, el: &Element, s: &Style, default: (f64, f64)) -> (f64, f64) {
        let attr = |k: &str| el.attr(k).and_then(|v| v.trim().trim_end_matches("px").parse::<f64>().ok()).filter(|v| v.is_finite() && *v >= 0.0);
        let w = self.len(s, "width").or_else(|| attr("width"));
        let h = self.len(s, "height").or_else(|| attr("height"));
        let ratio = if default.0 > 0.0 { default.1 / default.0 } else { 1.0 };
        let (w, h) = match (w, h) {
            (Some(w), Some(h)) => (w, h),
            (Some(w), None) => (w, w * ratio),
            (None, Some(h)) => (if ratio > 0.0 { h / ratio } else { h }, h),
            (None, None) => default,
        };
        (w.clamp(0.0, 100_000.0), h.clamp(0.0, 100_000.0))
    }

    /// A border side's width: 0 when its style draws none.
    fn border_width(&self, s: &Style, side: &str) -> f64 {
        let style = s.get(&format!("border-{side}-style")).unwrap_or_else(|| "none".into());
        if matches!(style.to_ascii_lowercase().as_str(), "none" | "hidden") {
            return 0.0;
        }
        match s.get(&format!("border-{side}-width")).map(|w| w.to_ascii_lowercase()).as_deref() {
            None | Some("medium") => 3.0,
            Some("thin") => 1.0,
            Some("thick") => 5.0,
            Some(w) => css::length_px(w, s.font, self.root_font, self.vp).unwrap_or(0.0).max(0.0),
        }
    }

    /// The borders as inside strokes.
    fn strokes(&self, s: &Style, w: [f64; 4], props: &mut Map<String, Value>) {
        let Some(i) = w.iter().position(|x| *x > 0.0) else { return };
        let side = ["top", "right", "bottom", "left"][i];
        let color = color_of(s, &format!("border-{side}-color")).unwrap_or_else(|| color_of(s, "color").unwrap_or(Color::BLACK));
        props.insert("stroke".into(), json!(color.to_css_hex()));
        props.insert("strokeAlign".into(), json!("inside"));
        let max = w.iter().copied().fold(0.0, f64::max);
        props.insert("strokeWeight".into(), json!(max));
        if w.iter().any(|x| *x != max) {
            props.insert("strokeSides".into(), json!(w));
        }
        match s.get(&format!("border-{side}-style")).map(|v| v.to_ascii_lowercase()).as_deref() {
            Some("dashed") => {
                props.insert("dashes".into(), json!([max * 3.0, max * 3.0]));
            }
            Some("dotted") => {
                props.insert("dashes".into(), json!([max, max]));
            }
            _ => {}
        }
    }

    /// Background colour, clipping and shadows.
    fn paint(&mut self, s: &Style, props: &mut Map<String, Value>) {
        match background(s) {
            Some(c) => props.insert("fill".into(), json!(c)),
            None => props.insert("fills".into(), json!([])),
        };
        if s.get("background-image").is_some_and(|b| b != "none") {
            self.notes.backgrounds += 1;
        }
        if let Some(shadow) = s.get("box-shadow").filter(|b| b != "none") {
            let effects: Vec<Value> = css::split_top(&shadow, ',').iter().filter_map(|one| self.shadow(one, s)).collect();
            if !effects.is_empty() {
                props.insert("effects".into(), Value::Array(effects));
            }
        }
    }

    /// One `box-shadow` as an effect: `[inset] x y [blur [spread]] colour`.
    fn shadow(&self, one: &str, s: &Style) -> Option<Value> {
        let mut inset = false;
        let mut lens = Vec::new();
        let mut color = None;
        for w in css::split_top(one.trim(), ' ').into_iter().map(str::trim).filter(|w| !w.is_empty()) {
            if w.eq_ignore_ascii_case("inset") {
                inset = true;
            } else if let Some(px) = css::length_px(w, s.font, self.root_font, self.vp) {
                lens.push(px);
            } else if let Some(c) = parse_color(w, s) {
                color = Some(c);
            }
        }
        if lens.len() < 2 {
            return None;
        }
        let color = color.unwrap_or_else(|| color_of(s, "color").unwrap_or(Color::BLACK));
        Some(json!({
            "type": if inset { "innerShadow" } else { "dropShadow" },
            "color": color.to_css_hex(),
            "offset": [lens[0], lens[1]],
            "radius": lens.get(2).copied().unwrap_or(0.0).max(0.0),
            "spread": lens.get(3).copied().unwrap_or(0.0),
        }))
    }

    /// Corner radii; a percentage is of `side` (the smaller side, when known), 50% and more
    /// round the whole side.
    fn corners(&self, s: &Style, props: &mut Map<String, Value>, side: Option<f64>) {
        let r = ["top-left", "top-right", "bottom-right", "bottom-left"].map(|c| {
            let v = s.get(&format!("border-{c}-radius")).unwrap_or_default();
            let v = v.split_whitespace().next().unwrap_or("");
            css::length_px(v, s.font, self.root_font, self.vp)
                .or_else(|| {
                    css::percent(v).map(|p| match side {
                        Some(side) => side * p.min(50.0) / 100.0,
                        None if p >= 50.0 => 9999.0,
                        None => 0.0,
                    })
                })
                .unwrap_or(0.0)
                .clamp(0.0, 9999.0)
        });
        if r.iter().all(|x| *x == 0.0) {
            return;
        }
        if r.iter().all(|x| *x == r[0]) {
            props.insert("cornerRadius".into(), json!(r[0]));
        } else {
            props.insert("cornerRadius".into(), json!(r));
        }
    }

    // ---- Pass 2: boxes to layers ----------------------------------------------------------------

    /// Size `b` in `parent` and lay out what is in it.
    fn place(&mut self, mut b: Built, parent: &Parent) -> Plan {
        let main_fill_ok = parent.definite_w && !parent.wrap;
        let fill = if b.absolute {
            false
        } else {
            match (b.width, parent.dir) {
                (Width::Px(_), _) => false,
                (Width::Percent(p), _) if p >= 100.0 => parent.definite_w,
                (Width::Percent(_), _) => false,
                (Width::Auto, Dir::Vertical | Dir::Grid) => parent.definite_w && !parent.cross_hug && !b.inline && (b.frame.is_some() || b.rule),
                (Width::Auto, Dir::Horizontal) => main_fill_ok && (b.grow || (b.frame.is_some() && b.text_len > LONG_TEXT)),
            }
        };
        let width = match b.width {
            Width::Px(w) => Some(w),
            Width::Percent(p) if !fill => parent.width.map(|pw| pw * p / 100.0),
            _ if fill && parent.dir != Dir::Horizontal => parent.width,
            _ => None,
        };
        if let Some(w) = width {
            b.plan.params.insert("width".into(), json!(w));
        }
        let Some(frame) = b.frame.take() else {
            if fill {
                b.plan.props.insert("sizingH".into(), json!("fill"));
            }
            return b.plan;
        };
        let pinned = matches!(b.width, Width::Px(_) | Width::Percent(_)) && !fill && width.is_some();
        let sizing = if fill {
            "fill"
        } else if pinned {
            "fixed"
        } else {
            "hug"
        };
        b.plan.props.insert("sizingH".into(), json!(sizing));
        let definite = fill || pinned;
        let mut plan = b.plan;
        self.lay_out(&mut plan, frame, definite, if definite { width } else { None });
        plan
    }

    /// Lay `frame`'s items out in `plan`: its direction, padding and gap, and each item sized in it.
    /// `width`: the frame's outer width when known.
    fn lay_out(&mut self, plan: &mut Plan, frame: Frame, definite: bool, width: Option<f64>) {
        let inner_w = width.map(|w| (w - frame.inset[1] - frame.inset[3]).max(0.0));
        let ctx = Parent { dir: frame.dir, definite_w: definite, width: inner_w, wrap: frame.wrap, cross_hug: frame.cross_hug };
        // Margins between items: collapsed (the larger) in a block, added in a flex container.
        let mut spaces = Vec::new();
        let mut prev: Option<[f64; 4]> = None;
        let mut centred = false;
        let mut children = Vec::new();
        for item in frame.items {
            match item {
                Item::Text(spans) => {
                    if let Some(p) = prev.take() {
                        spaces.push(if frame.dir == Dir::Horizontal { p[1] } else { p[2] });
                    }
                    prev = Some([0.0; 4]);
                    children.push(self.text(spans, &ctx));
                }
                Item::Layer(b) => {
                    if b.absolute {
                        children.push(self.place(*b, &ctx));
                        continue;
                    }
                    let m = b.margin;
                    if let Some(p) = prev {
                        spaces.push(match (frame.dir, frame.flex) {
                            (Dir::Horizontal, _) => p[1] + m[3],
                            (_, true) => p[2] + m[0],
                            _ => p[2].max(m[0]),
                        });
                    }
                    prev = Some(m);
                    centred |= b.centred && !b.inline;
                    children.push(self.place(*b, &ctx));
                }
            }
        }
        plan.children = children;
        let props = &mut plan.props;
        props.insert(
            "layout".into(),
            json!(match frame.dir {
                Dir::Vertical => "vertical",
                Dir::Horizontal => "horizontal",
                Dir::Grid => "grid",
            }),
        );
        if frame.dir == Dir::Grid {
            props.insert("gridColumns".into(), json!(frame.columns));
        }
        if frame.wrap {
            props.insert("wrap".into(), json!(true));
        }
        props.insert("padding".into(), json!(frame.inset));
        props.insert("strokesIncluded".into(), json!(true));
        // A CSS gap, else the spacing most items keep (the margins between them).
        let gap = frame.gap.unwrap_or_else(|| most_common(&spaces));
        props.insert("gap".into(), json!(gap));
        if let Some(g) = frame.cross_gap {
            props.insert("crossGap".into(), json!(g));
        }
        if centred && !frame.flex && frame.dir == Dir::Vertical {
            props.insert("crossAlign".into(), json!("center"));
        }
    }

    /// A text layer of `spans`, sized in `parent`.
    fn text(&mut self, spans: Vec<Span>, parent: &Parent) -> Plan {
        let Some(base) = spans.first().map(|s| s.style.clone()) else { return Plan::default() };
        let chars: String = spans.iter().map(|s| s.text.as_str()).collect();
        let len = chars.chars().count();
        let fill = match parent.dir {
            Dir::Vertical | Dir::Grid => parent.definite_w && !parent.cross_hug,
            Dir::Horizontal => parent.definite_w && !parent.wrap && len > LONG_TEXT,
        } || (parent.wrap && parent.definite_w && len > LONG_TEXT * 2);
        let mut props = base.props();
        props.insert("fill".into(), json!(base.color));
        props.insert("textAlign".into(), json!(base.align));
        if fill {
            props.insert("sizingH".into(), json!("fill"));
            props.insert("textAutoResize".into(), json!("height"));
        } else {
            props.insert("textAutoResize".into(), json!("widthAndHeight"));
        }
        if base.link.is_none() {
            props.remove("hyperlink");
        }
        // Text that is hidden throughout (a hidden flex item) is fully transparent but stays
        // visible to auto layout, which skips hidden layers: `visibility: hidden` keeps its space.
        if spans.iter().all(|s| s.style.hidden) {
            props.insert("opacity".into(), json!(0));
        }
        let mut plan = Plan::default();
        plan.params.insert("type".into(), json!("text"));
        plan.params.insert("text".into(), json!(chars));
        plan.props = props;
        // Ranges that differ from the first.
        let base_props = base.props();
        let mut at = 0usize;
        for span in &spans {
            let n = span.text.chars().count();
            if span.style != base {
                let mut run = Map::new();
                for (k, v) in span.style.props() {
                    if base_props.get(&k) != Some(&v) {
                        run.insert(k, v);
                    }
                }
                if span.style.color != base.color {
                    run.insert("textFills".into(), json!([span.style.color]));
                }
                if !run.is_empty() {
                    run.insert("start".into(), json!(at));
                    run.insert("end".into(), json!(at + n));
                    plan.runs.push(run);
                }
            }
            at += n;
        }
        plan
    }
}

/// The display of a flex or grid item displayed as `display`: inline-level ones become block-level.
fn blockified(display: &str) -> &str {
    match display {
        "inline" | "inline-block" => "block",
        "inline-flex" => "flex",
        "inline-grid" => "grid",
        "inline-table" => "table",
        other => other,
    }
}

/// A placeholder, SVG or rule of size `w` × `h`.
fn leaf(mut b: Built, w: f64, h: f64) -> Built {
    b.plan.params.insert("width".into(), json!(w));
    b.plan.params.insert("height".into(), json!(h));
    if !b.rule {
        b.width = Width::Px(w);
    }
    b.fixed_h = true;
    b
}

/// The value most of `spaces` share (the larger of equally common ones); 0 without any.
fn most_common(spaces: &[f64]) -> f64 {
    let mut counts: Vec<(f64, usize)> = Vec::new();
    for s in spaces {
        let s = (s * 100.0).round() / 100.0;
        match counts.iter_mut().find(|(v, _)| *v == s) {
            Some((_, n)) => *n += 1,
            None => counts.push((s, 1)),
        }
    }
    counts.into_iter().max_by(|a, b| a.1.cmp(&b.1).then(a.0.total_cmp(&b.0))).map_or(0.0, |(v, _)| v)
}

fn is_generic(f: &str) -> bool {
    let l = f.to_ascii_lowercase();
    l.starts_with('-')
        || matches!(
            l.as_str(),
            "serif"
                | "sans-serif"
                | "monospace"
                | "cursive"
                | "fantasy"
                | "system-ui"
                | "ui-sans-serif"
                | "ui-serif"
                | "ui-monospace"
                | "ui-rounded"
                | "math"
                | "emoji"
                | "fangsong"
                | "blinkmacsystemfont"
                | "inherit"
                | "initial"
        )
}

/// Elements drawn as something other than their content.
fn is_replaced(tag: &str) -> bool {
    matches!(tag, "img" | "svg" | "video" | "canvas" | "iframe" | "object" | "embed" | "audio" | "input" | "textarea" | "select" | "button")
}

/// A layer's name: its tag, with its id or first class.
fn layer_name(el: &Element) -> String {
    if let Some(id) = el.attr("id").map(str::trim).filter(|i| !i.is_empty()) {
        return format!("{}#{id}", el.tag);
    }
    match el.classes().next() {
        Some(c) => format!("{}.{c}", el.tag),
        None => el.tag.clone(),
    }
}

/// The marker of the `n`th item of list `list`: a bullet, or its number in an `ol`.
fn list_marker(list: &Element, s: &Style, n: usize) -> Option<String> {
    let kind = s.get("list-style-type").unwrap_or_default().to_ascii_lowercase();
    if kind.contains("none") {
        return None;
    }
    let numbered = kind.contains("decimal") || (list.tag == "ol" && kind.is_empty());
    if numbered {
        let start = list.attr("start").and_then(|v| v.trim().parse::<i64>().ok()).unwrap_or(1);
        return Some(format!("{}. ", start + n as i64 - 1));
    }
    if list.tag == "ul" || list.tag == "menu" || !kind.is_empty() {
        return Some("• ".into());
    }
    None
}

/// The number of columns `grid-template-columns` lays out (1 when it can't be told).
fn grid_columns(s: &Style) -> u32 {
    let Some(t) = s.get("grid-template-columns") else { return 1 };
    let t = t.trim();
    if let Some(inner) = t.strip_prefix("repeat(").and_then(|r| r.strip_suffix(')')) {
        return inner.split(',').next().and_then(|n| n.trim().parse::<u32>().ok()).unwrap_or(1).clamp(1, 24);
    }
    if t == "none" {
        return 1;
    }
    (css::split_top(t, ' ').into_iter().filter(|w| !w.trim().is_empty() && !w.trim().starts_with('[')).count() as u32).clamp(1, 24)
}

/// An SVG's own size: its `width` and `height`, else its `viewBox`.
fn svg_size(el: &Element) -> Option<(f64, f64)> {
    let num = |k: &str| el.attr(k).and_then(|v| v.trim().trim_end_matches("px").parse::<f64>().ok());
    if let (Some(w), Some(h)) = (num("width"), num("height")) {
        return Some((w, h));
    }
    let vb: Vec<f64> = el.attr("viewbox")?.split(|c: char| c == ',' || c.is_whitespace()).filter_map(|n| n.parse().ok()).collect();
    match vb.as_slice() {
        [_, _, w, h] if *w > 0.0 && *h > 0.0 => Some(match num("width").or(num("height")) {
            Some(side) if num("width").is_some() => (side, side * h / w),
            Some(side) => (side * w / h, side),
            None => (*w, *h),
        }),
        _ => None,
    }
}

/// SVG source with `currentColor` read as the colour it is drawn in.
fn with_current_color(raw: &str, color: &str) -> String {
    raw.replace("currentColor", color).replace("currentcolor", color)
}

fn parse_color(v: &str, s: &Style) -> Option<Color> {
    if v.eq_ignore_ascii_case("currentcolor") {
        return s.get("color").and_then(|c| Color::parse_css(&c));
    }
    Color::parse_css(v)
}

fn color_of(s: &Style, k: &str) -> Option<Color> {
    parse_color(&s.get(k)?, s)
}

/// A background colour that shows, as hex.
fn background(s: &Style) -> Option<String> {
    color_of(s, "background-color").filter(|c| c.a > 0.0).map(Color::to_css_hex)
}
