//! Code for a layer, as shown by the Inspect panel and returned by `inspect.code`: CSS for the
//! layer itself, HTML or React for its subtree, and SwiftUI, UIKit, Jetpack Compose, Android view XML,
//! ArkUI (HarmonyOS), Flutter (stacks for auto layout, absolute offsets otherwise) or Uno Platform
//! C# Markup.
//! Components become components whose properties are parameters and instances become calls passing their values (see
//! [`crate::component_codegen`]); variables bound to a layer become CSS custom properties, and
//! their iOS and Android code syntax in SwiftUI, UIKit, Compose and Android XML. The output is a starting point, not a
//! pixel-exact translation.

use figcraft_color::{Color, Gradient, GradientKind, ImagePaint, ImageScaleMode, Paint, PaintKind};
use figcraft_doc::{
    ContentAlign, CrossAlign, Document, EffectKind, LayoutMode, LetterSpacing, LineHeight, MainAlign, Node, NodeId, NodeKind, Shadow, Sizing,
    TextAlignH, TextCase, TextDecoration, Variable, WordBreak,
};
use serde_json::json;

use crate::cmd::CommandSpec;
use crate::component_codegen::{Component, Param};
use crate::params::{get, id_of, num_or, string, targets};
use crate::{bad, spec};

mod android;
mod arkui;
mod comments;
mod compose;
mod css;
mod flutter;
pub(crate) mod html;
pub(crate) mod keyframes;
mod swift;
mod uikit;
mod uno;

use android::android;
pub(crate) use arkui::arkui;
pub use comments::CodeComments;
pub(crate) use compose::{compose, kotlin_color};
pub(crate) use css::Tokens;
#[cfg(test)]
pub(crate) use css::css_decls;
pub use css::{CssNames, css_var_name, css_var_of};
use css::{css, tok};
pub(crate) use flutter::{FLUTTER_IMPORT, Place, flutter, flutter_indent};
use html::html;
pub(crate) use html::{Markup, Names, class_name};
pub(crate) use swift::swift;
use uikit::uikit;
pub(crate) use uno::{
    MAX_LITERAL, UnoAsset, UnoAssetSource, comment_name, cs_color, cs_ident, cs_literal, cs_param, cs_qualified, cs_unique, uno, uno_class, uno_slot,
    with_assets,
};
#[cfg(test)]
pub(crate) use uno::{asset_name, path_data};

/// Installed generators, identified separately from built-in languages and their aliases.
pub fn plugin_languages(s: &crate::Session) -> impl Iterator<Item = (&str, &figcraft_plugin::manifest::Codegen)> {
    s.prefs.plugins.iter().filter_map(|p| Some((p.manifest.id.as_str(), p.manifest.codegen.as_ref()?)))
}

/// A short budget keeps an automatic callback responsive when a generator loops.
const CODEGEN_FUEL: u64 = 10_000_000;

/// Snapshot the document and installation. Loading the module, inspecting the layer and
/// creating its metered sandbox all happen when the caller runs the job.
pub fn plugin_code_job(
    s: &crate::Session,
    id: NodeId,
    plugin_id: &str,
) -> crate::Result<impl FnOnce() -> crate::Result<(String, String)> + Send + 'static + use<>> {
    let cmd = "inspect.code";
    let plugin = crate::plugins::validated_install(s, cmd, plugin_id)?;
    let doc = s.ds()?.doc.clone();
    let memory = s.plugins.modules.get(plugin_id).cloned();
    let install_dir = s.plugins.install_dir.clone();
    let roots = crate::file_access::current();
    Ok(move || {
        let generator = plugin.manifest.codegen.as_ref().ok_or_else(|| bad(cmd, "plugin has no code generator"))?;
        let bytes = crate::file_access::confined(roots.as_ref(), || crate::plugins::load_module(memory, install_dir.as_deref(), &plugin))?;
        let layer = crate::inspect::node_json(&doc, id, 0);
        let limits = figcraft_plugin::Limits { fuel: CODEGEN_FUEL, ..Default::default() };
        let code = figcraft_plugin::generate_code(&bytes, layer, &limits).map_err(|e| crate::plugins::plugin_error(&plugin.manifest.name, e))?;
        Ok((code, generator.extension.clone()))
    })
}

pub fn specs() -> Vec<CommandSpec> {
    vec![spec!(
        "inspect.code",
        "Code for layer",
        "{listLanguages? (return available language ids and labels), id?, includeAnnotations? (layer notes as comments, off by default, except raw templates and plugins), language?: plugin:<plugin-id>|css|html|react|leptos|vue|tailwind|swiftui|uikit|compose|android|arkui|flutter|uno|raw (default css; android is layout XML: LinearLayout for auto layout, ConstraintLayout otherwise; raw is a component's code connect template as written, other layers HTML; html, react, leptos and vue are the whole layer tree; components take their properties as parameters, instances pass their values; a component connected to code (codeConnect.set) gives its import and snippet instead; tailwind is React with Tailwind CSS v4 utilities for pages: fluid auto layout boxes, instances inlined with their overrides, bound variables as theme utilities), mobile? (tailwind: a mobile frame with the same layer names; the code is mobile first with the desktop layer's classes behind lg:), unit?: px|rem (CSS, HTML, React, Leptos and Vue; default px), rootFontSize? (rem: pixels per rem, default 16)} → {code, language, connected}",
        false,
        |s, p| {
            let cmd = "inspect.code";
            if crate::params::boolean(p, "listLanguages") == Some(true) {
                let languages: Vec<_> = CodeLang::ALL
                    .iter()
                    .map(|l| json!({"id": l.id(), "label": l.label()}))
                    .chain(plugin_languages(s).map(|(id, g)| json!({"id": format!("plugin:{id}"), "label": g.language, "extension": g.extension})))
                    .collect();
                return Ok(json!({"languages": languages}));
            }
            let id = targets(s, p).first().copied().ok_or_else(|| bad(cmd, "select a layer"))?;
            let rem = match string(p, "unit").map(|u| u.to_ascii_lowercase()).as_deref() {
                None | Some("px") => None,
                Some("rem") => Some(num_or(p, "rootFontSize", 16.0)).filter(|r| r.is_finite() && *r > 0.0 && *r <= 1000.0),
                Some(_) => return Err(bad(cmd, "unit: px|rem")),
            };
            if string(p, "unit").is_some_and(|u| u.eq_ignore_ascii_case("rem")) && rem.is_none() {
                return Err(bad(cmd, "rootFontSize: a positive number of pixels (up to 1000)"));
            }
            let doc = s.doc()?;
            if !doc.contains(id) {
                return Err(bad(cmd, "no such layer"));
            }
            let language = string(p, "language").unwrap_or_else(|| "css".into());
            let include_notes = crate::params::boolean(p, "includeAnnotations").unwrap_or(false);
            let lang = CodeLang::from_id(&language);
            if include_notes && matches!(lang, None | Some(CodeLang::Raw)) {
                return Err(bad(cmd, "includeAnnotations needs a built-in language with known comment syntax"));
            }
            let Some(lang) = lang else {
                let plugin_id = match language.strip_prefix("plugin:") {
                    Some(id) => id,
                    None => {
                        let mut matches = plugin_languages(s).filter(|(_, g)| g.language.eq_ignore_ascii_case(&language));
                        let (id, _) = matches.next().ok_or_else(|| bad(cmd, "unknown language (use listLanguages for available ids)"))?;
                        if matches.next().is_some() {
                            return Err(bad(cmd, "multiple plugins offer this language (choose an id from listLanguages)"));
                        }
                        id
                    }
                };
                let (code, extension) = plugin_code_job(s, id, plugin_id)?()?;
                return Ok(json!({"code": code, "language": format!("plugin:{plugin_id}"), "extension": extension, "connected": false}));
            };
            let connected = crate::code_connect::link(doc, id, lang).is_some();
            let mobile = match get(p, "mobile") {
                None | Some(serde_json::Value::Null) => None,
                Some(v) => Some(id_of(v).filter(|m| doc.contains(*m)).ok_or_else(|| bad(cmd, "mobile: the id of a mobile frame"))?),
            };
            let code = match (lang, mobile) {
                (CodeLang::Tailwind, Some(m)) => crate::tailwind::code(doc, id, Some(m)),
                _ => code_for(doc, id, lang),
            };
            let code = match rem {
                Some(root) if lang.is_web() => px_to_rem(&code, root),
                _ => code,
            };
            let code = if include_notes { CodeComments::new(doc, id, lang).insert(code) } else { code };
            Ok(json!({"code": code, "language": lang.id(), "connected": connected}))
        }
    )]
}

/// Languages the Inspect panel offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum CodeLang {
    #[default]
    Css,
    /// The whole layer tree as nested HTML elements with a stylesheet.
    Html,
    /// A React function component (TSX) with its stylesheet.
    React,
    /// A Leptos component (`view!` markup) with its stylesheet.
    Leptos,
    /// A Vue single-file component (`<template>`, `<script setup>`, `<style scoped>`).
    Vue,
    /// A React function component styled with Tailwind CSS v4 utilities (no stylesheet).
    Tailwind,
    SwiftUi,
    /// Swift that builds UIKit views: `UIStackView`s for auto layout, frames otherwise.
    UiKit,
    Compose,
    /// Android layout XML: `LinearLayout` for auto layout, `ConstraintLayout` otherwise.
    AndroidXml,
    /// HarmonyOS ArkUI: an ArkTS struct (`@Component`, `build`).
    ArkUi,
    /// A Flutter `StatelessWidget` (Dart) with its widget tree.
    Flutter,
    /// Uno Platform C# Markup (.NET): a fluent C# expression tree of WinUI elements.
    Uno,
    /// A code connect template written out as is (Blade, Django, ERB, Twig…): no import line and
    /// no escaping. A layer not connected in it is HTML + CSS.
    Raw,
}

impl CodeLang {
    pub const ALL: [CodeLang; 14] = [
        CodeLang::Css,
        CodeLang::Html,
        CodeLang::React,
        CodeLang::Leptos,
        CodeLang::Vue,
        CodeLang::Tailwind,
        CodeLang::SwiftUi,
        CodeLang::UiKit,
        CodeLang::Compose,
        CodeLang::AndroidXml,
        CodeLang::ArkUi,
        CodeLang::Flutter,
        CodeLang::Uno,
        CodeLang::Raw,
    ];
    pub fn id(self) -> &'static str {
        match self {
            CodeLang::Css => "css",
            CodeLang::Html => "html",
            CodeLang::React => "react",
            CodeLang::Leptos => "leptos",
            CodeLang::Vue => "vue",
            CodeLang::Tailwind => "tailwind",
            CodeLang::SwiftUi => "swiftui",
            CodeLang::UiKit => "uikit",
            CodeLang::Compose => "compose",
            CodeLang::AndroidXml => "android",
            CodeLang::ArkUi => "arkui",
            CodeLang::Flutter => "flutter",
            CodeLang::Uno => "uno",
            CodeLang::Raw => "raw",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            CodeLang::Css => "CSS",
            CodeLang::Html => "HTML + CSS",
            CodeLang::React => "React",
            CodeLang::Leptos => "Leptos",
            CodeLang::Vue => "Vue",
            CodeLang::Tailwind => "React + Tailwind",
            CodeLang::SwiftUi => "SwiftUI",
            CodeLang::UiKit => "UIKit",
            CodeLang::Compose => "Compose",
            CodeLang::AndroidXml => "Android XML",
            CodeLang::ArkUi => "ArkUI",
            CodeLang::Flutter => "Flutter",
            CodeLang::Uno => "Uno C# Markup",
            CodeLang::Raw => "Raw template",
        }
    }
    /// Languages whose lengths are CSS pixels that can be shown in rem (not Tailwind: its lengths
    /// are utility classes).
    pub fn is_web(self) -> bool {
        matches!(self, CodeLang::Css | CodeLang::Html | CodeLang::React | CodeLang::Leptos | CodeLang::Vue)
    }
    /// Languages whose strings interpolate `$` (Kotlin's `$name`, Dart's `$name`), where a literal
    /// `$` has to be escaped.
    pub fn escapes_dollar(self) -> bool {
        matches!(self, CodeLang::Compose | CodeLang::Flutter)
    }
    pub fn from_id(s: &str) -> Option<CodeLang> {
        if s.eq_ignore_ascii_case("tsx") || s.eq_ignore_ascii_case("jsx") {
            return Some(CodeLang::React);
        }
        if s.eq_ignore_ascii_case("sfc") || s.eq_ignore_ascii_case("vue3") {
            return Some(CodeLang::Vue);
        }
        if s.eq_ignore_ascii_case("arkts") {
            return Some(CodeLang::ArkUi);
        }
        if s.eq_ignore_ascii_case("android-xml") {
            return Some(CodeLang::AndroidXml);
        }
        if s.eq_ignore_ascii_case("dart") {
            return Some(CodeLang::Flutter);
        }
        if ["csharp-markup", "cs-markup"].iter().any(|a| s.eq_ignore_ascii_case(a)) {
            return Some(CodeLang::Uno);
        }
        CodeLang::ALL.into_iter().find(|l| l.id().eq_ignore_ascii_case(s) || l.label().eq_ignore_ascii_case(s))
    }
}

/// Layers deeper than this (or past this many children) are summarised.
const MAX_DEPTH: usize = 12;
const MAX_CHILDREN: usize = 200;

/// `v` without trailing zeros (2 decimals).
pub(crate) fn num(v: f64) -> String {
    if !v.is_finite() {
        return "0".into();
    }
    let scaled = v * 100.0;
    // Past the x100 overflow every value is whole anyway, so keep it as is.
    let r = if scaled.is_finite() { scaled.round() / 100.0 } else { v };
    if (r - r.round()).abs() < 1e-9 {
        // `as i64` saturates past 2^63, so larger whole values are printed from the float.
        if r.abs() < 9e18 { format!("{}", r.round() as i64) } else { format!("{:.0}", r.round()) }
    } else {
        format!("{r}")
    }
}

/// `v` without trailing zeros (6 decimals), for lengths that must convert back to the same pixels.
fn num6(v: f64) -> String {
    let scaled = v * 1_000_000.0;
    // Past the x1e6 overflow every value is whole anyway, so keep it as is.
    let r = if scaled.is_finite() { scaled.round() / 1_000_000.0 } else { v };
    if r.is_finite() && r != 0.0 { format!("{r}") } else { "0".into() }
}

/// `code` with every pixel length (`12px`) in rem of `root` pixels (`0.75rem`); names that end
/// in "px", markup lines (layer text), string literals and comments are left alone.
pub fn px_to_rem(code: &str, root: f64) -> String {
    let mut out = String::with_capacity(code.len());
    let mut in_comment = false;
    for line in code.split_inclusive('\n') {
        if !in_comment && line.trim_start().starts_with('<') {
            out.push_str(line);
            continue;
        }
        // Lengths outside strings and comments convert; `plain` is where that stretch starts.
        let mut plain = 0;
        let mut chars = line.char_indices().peekable();
        while let Some((i, c)) = chars.next() {
            if in_comment {
                if c == '*' && chars.peek().is_some_and(|(_, n)| *n == '/') {
                    chars.next();
                    out.push_str(line.get(plain..i + 2).unwrap_or(""));
                    plain = i + 2;
                    in_comment = false;
                }
            } else if c == '/' && chars.peek().is_some_and(|(_, n)| *n == '*') {
                chars.next();
                out.push_str(&lengths_to_rem(line.get(plain..i).unwrap_or(""), root));
                plain = i;
                in_comment = true;
            } else if c == '"' {
                out.push_str(&lengths_to_rem(line.get(plain..i).unwrap_or(""), root));
                let mut end = line.len();
                while let Some((j, s)) = chars.next() {
                    if s == '\\' {
                        chars.next();
                    } else if s == '"' {
                        end = j + 1;
                        break;
                    }
                }
                out.push_str(line.get(i..end).unwrap_or(""));
                plain = end;
            }
        }
        let rest = line.get(plain..).unwrap_or("");
        if in_comment {
            out.push_str(rest);
        } else {
            out.push_str(&lengths_to_rem(rest, root));
        }
    }
    out
}

/// `code` with every pixel length in rem of `root` pixels; names that end in "px" are left alone.
fn lengths_to_rem(code: &str, root: f64) -> String {
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    let mut out = String::with_capacity(code.len());
    let mut rest = code;
    while let Some(i) = rest.find("px") {
        let (head, tail) = (rest.get(..i).unwrap_or(""), rest.get(i + 2..).unwrap_or(""));
        // The number right before "px".
        let start = head.char_indices().rev().take_while(|(_, c)| c.is_ascii_digit() || *c == '.' || *c == '-').last().map_or(head.len(), |(j, _)| j);
        let (before, number) = (head.get(..start).unwrap_or(""), head.get(start..).unwrap_or(""));
        let free = !before.chars().next_back().is_some_and(ident) && !tail.chars().next().is_some_and(|c| ident(c) || c == '-');
        match number.parse::<f64>() {
            Ok(v) if free && v.is_finite() => {
                out.push_str(before);
                out.push_str(&format!("{}rem", num6(v / root)));
            }
            _ => {
                out.push_str(head);
                out.push_str("px");
            }
        }
        rest = tail;
    }
    out.push_str(rest);
    out
}

pub fn code_for(doc: &Document, id: NodeId, lang: CodeLang) -> String {
    match lang {
        CodeLang::Css => css(doc, id),
        CodeLang::Html => html(doc, id),
        CodeLang::AndroidXml => android(doc, id),
        CodeLang::Raw => crate::code_connect::link(doc, id, lang)
            .and_then(|l| crate::code_connect::connected_code(doc, id, lang, l))
            .unwrap_or_else(|| html(doc, id)),
        CodeLang::Tailwind => crate::tailwind::code(doc, id, None),
        CodeLang::UiKit => uikit(doc, id),
        CodeLang::React
        | CodeLang::Leptos
        | CodeLang::Vue
        | CodeLang::SwiftUi
        | CodeLang::Compose
        | CodeLang::ArkUi
        | CodeLang::Flutter
        | CodeLang::Uno => crate::component_codegen::code(doc, id, lang),
    }
}

/// What a tree walk generates for: the document, the layer the code is for (instances under it
/// become calls), and the component whose properties are parameters.
pub(crate) struct Ctx<'a> {
    pub doc: &'a Document,
    pub root: NodeId,
    pub comp: Option<&'a Component>,
    /// Indentation the walk starts at (the depth cap counts from it).
    pub base: usize,
}

impl<'a> Ctx<'a> {
    pub fn new(doc: &'a Document, root: NodeId) -> Self {
        Ctx { doc, root, comp: None, base: 0 }
    }

    /// The component parameter controlling `field` ("visible", "characters", "mainComponent",
    /// "slot") of `n`.
    pub fn param(&self, n: &Node, field: &str) -> Option<&'a Param> {
        let name = n.prop_refs.get(field)?;
        self.comp?.params.iter().find(|p| &p.prop == name)
    }

    /// Visible children in paint order (bottom first), capped; in component code, hidden layers a
    /// boolean parameter shows are included.
    pub fn kids(&self, n: &Node) -> Vec<NodeId> {
        n.children
            .iter()
            .copied()
            .filter(|c| self.doc.node(*c).is_some_and(|k| k.visible || self.param(k, "visible").is_some()))
            .take(MAX_CHILDREN)
            .collect()
    }

    pub(crate) fn too_deep(&self, depth: usize) -> bool {
        depth > self.base + MAX_DEPTH
    }

    /// A call for an instance below the root (`None` for other layers, or a missing main), with
    /// the CSS its slot content generated.
    fn call(&self, n: &Node, lang: CodeLang, depth: usize) -> Option<(String, String)> {
        if n.id == self.root || !matches!(n.kind, NodeKind::Instance { .. }) {
            return None;
        }
        crate::component_codegen::usage_with_styles(self.doc, n.id, lang, depth)
    }
}

fn first_fill(n: &Node) -> Option<Color> {
    n.fills.iter().filter(|p| p.visible).find_map(|p| match &p.kind {
        PaintKind::Solid { color } => Some(color.with_alpha(color.a * p.opacity)),
        PaintKind::Gradient(g) => g.sorted_stops().first().map(|s| s.color),
        PaintKind::Image(_) | PaintKind::Pattern(_) => None,
    })
}

/// A layer's visible fills with their place in the document. Document order is bottom first, as
/// the renderer paints them; the index tells a target which paint is the bottom one.
fn visible_fills(n: &Node) -> impl DoubleEndedIterator<Item = (usize, &Paint)> {
    n.fills.iter().enumerate().filter(|(_, p)| p.visible)
}

/// A text layer's visible colour and gradient fills, bottom first: the paints native targets can
/// colour glyphs with.
fn text_paints(n: &Node) -> Vec<(usize, &Paint)> {
    visible_fills(n).filter(|(_, p)| matches!(p.kind, PaintKind::Solid { .. } | PaintKind::Gradient(_))).collect()
}

/// The file an image fill's picture is handed over as by `file.exportAssets`, as its name without
/// extension (the start of its content hash) and its extension; `image.png` when the file doesn't
/// hold the picture, as CSS writes it.
fn image_asset(doc: &Document, image: &ImagePaint) -> (String, &'static str) {
    crate::asset_handoff::image_file(doc, &image.image)
        .map_or_else(|_| ("image".to_string(), "png"), |h| (crate::asset_handoff::file_stem(&h.hash).to_string(), h.ext))
}

/// A tiled image's tile scale (image pixels to points) when it isn't the image's own size.
fn tile_scale(image: &ImagePaint) -> Option<f64> {
    (image.scale_mode == ImageScaleMode::Tile && image.scale.is_finite() && image.scale > 0.0 && image.scale != 1.0).then_some(image.scale)
}

/// Where a Crop-mode image lies in a `w` x `h` layer, as `[x, y, width, height]`: its stored crop
/// rectangle, which the layer's box shows part of. `None` without one (the image then covers the
/// box, as Fill does) or for one that turns or mirrors the image, which stays out like rotation.
fn crop_frame(image: &ImagePaint, w: f64, h: f64) -> Option<[f64; 4]> {
    let crop = image.crop.filter(|c| image.scale_mode == ImageScaleMode::Crop && c.iter().all(|v| v.is_finite()) && ImagePaint::is_upright(*c))?;
    let (x0, y0, x1, y1) = ImagePaint::crop_rect(crop);
    Some([x0 * w, y0 * h, (x1 - x0) * w, (y1 - y0) * h])
}

/// A `//` line at `pad` for each visible pattern fill: a pattern's cells are layers, which no native
/// paint can repeat, so the code leaves it out and says so.
fn pattern_notes(n: &Node, pad: &str) -> String {
    visible_fills(n)
        .filter(|(_, p)| matches!(p.kind, PaintKind::Pattern(_)))
        .map(|_| format!("{pad}// pattern fill left out: export the layer as an image for it\n"))
        .collect()
}

/// Whether a layer's fills paint a box of its own: the layers the native targets give fills.
fn paints_a_box(n: &Node) -> bool {
    matches!(n.kind, NodeKind::Ellipse { .. } | NodeKind::Rectangle | NodeKind::Group) || n.kind.is_frame_like()
}

/// Whether an ellipse's box is square and stays so in its layout, so a circle fills it.
fn is_circle(n: &Node) -> bool {
    (n.width - n.height).abs() < 0.01 && n.child_layout.sizing_h != Sizing::Fill && n.child_layout.sizing_v != Sizing::Fill
}

/// A gradient's sorted stops as (position, colour), the paint's opacity folded into each colour.
/// A lone stop is written twice (at 1 as well), since Android and Flutter need two colours.
fn gradient_stops(g: &Gradient, opacity: f32) -> Vec<(f64, Color)> {
    let mut stops: Vec<(f64, Color)> = g.sorted_stops().iter().map(|s| (f64::from(s.position), s.color.with_alpha(s.color.a * opacity))).collect();
    if let [(_, only)] = stops[..] {
        stops.push((1.0, only));
    }
    stops
}

/// A gradient's main axis in pixels on a `w` x `h` box.
fn gradient_axis(g: &Gradient, w: f64, h: f64) -> (f64, f64) {
    ((g.to.0 - g.from.0) * w, (g.to.1 - g.from.1) * h)
}

/// The kind a native target writes: a diamond reads as a radial gradient.
fn native_gradient_kind(g: &Gradient) -> GradientKind {
    match g.kind {
        GradientKind::Diamond => GradientKind::Radial,
        k => k,
    }
}

fn stroke_color(n: &Node) -> Option<Color> {
    if !n.has_visible_stroke() {
        return None;
    }
    n.strokes.iter().filter(|p| p.visible).find_map(|p| p.solid_color())
}

/// The CSS borders a solid stroke makes: one `border`, or with individual stroke sides a border
/// on each side that has a weight.
fn css_borders(doc: &Document, n: &Node, t: &mut Tokens) -> Vec<(String, String)> {
    // A vector's stroke belongs to its path, not to a rectangle around its bounding box.
    if matches!(n.kind, NodeKind::Vector { .. }) {
        return Vec::new();
    }
    let Some(c) = stroke_color(n) else { return Vec::new() };
    let Some(sides) = n.stroke.sides else {
        let weight = tok(doc, n, &["strokeWeight"], format!("{}px", num(n.stroke.weight)), t);
        return vec![("border".into(), format!("{weight} solid {}", tok(doc, n, &["stroke"], c.to_css(), t)))];
    };
    let color = tok(doc, n, &["stroke"], c.to_css(), t);
    let named = ["top", "right", "bottom", "left"].into_iter().zip(crate::cmd::props::STROKE_SIDES);
    named
        .zip(sides)
        .filter(|(_, weight)| *weight > 0.0)
        .map(|((side, field), weight)| {
            (format!("border-{side}"), format!("{} solid {color}", tok(doc, n, &[field], format!("{}px", num(weight)), t)))
        })
        .collect()
}

fn drop_shadow(n: &Node) -> Option<&Shadow> {
    n.effects.iter().filter(|e| e.visible).find_map(|e| match &e.kind {
        EffectKind::DropShadow(s) => Some(s),
        _ => None,
    })
}

/// The fields a padding's top, right, bottom and left can be bound through, closest first.
const PADDING: [[&str; 3]; 4] = [
    ["paddingTop", "paddingVertical", "padding"],
    ["paddingRight", "paddingHorizontal", "padding"],
    ["paddingBottom", "paddingVertical", "padding"],
    ["paddingLeft", "paddingHorizontal", "padding"],
];

/// What code for `platform` (a [`figcraft_doc::CODE_PLATFORMS`] key) writes for a value of `n`: the
/// code syntax of the variable bound to the first of `fields` that has one, else `value`. Without a
/// code syntax the value stays: a name made up here wouldn't exist in the code it lands in.
fn named(doc: &Document, n: &Node, platform: &str, fields: &[&str], value: String) -> String {
    fields
        .iter()
        .find_map(|f| crate::devinspect::bound_variable(doc, n, f))
        .and_then(|v| v.code_syntax.get(platform))
        .map(|name| name.trim().chars().filter(|c| !c.is_control()).collect::<String>())
        .filter(|name| !name.is_empty())
        .unwrap_or(value)
}

fn radius(n: &Node) -> f64 {
    n.corners.uniform().unwrap_or_else(|| n.corners.radii.iter().copied().fold(0.0, f64::max))
}

/// Text content as a string literal (escaped for Swift; Kotlin also escapes `$`).
pub(crate) fn literal(s: &str, kotlin: bool) -> String {
    let mut out = String::from("\"");
    for c in s.chars().take(10_000) {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' | '\u{2028}' => out.push_str("\\n"),
            '\r' => {}
            '\t' => out.push_str("\\t"),
            '$' if kotlin => out.push_str("\\$"),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

pub(crate) fn indent(depth: usize) -> String {
    "    ".repeat(depth)
}

/// The index of `markup`'s first tag-closing `>`, skipping `>` inside quoted attribute values.
fn tag_end(markup: &str) -> Option<usize> {
    let mut quote = None;
    for (i, c) in markup.char_indices() {
        match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                }
            }
            None => match c {
                '"' | '\'' => quote = Some(c),
                '>' => return Some(i),
                _ => {}
            },
        }
    }
    None
}

/// `markup`'s first element with a Vue `v-if` attribute (a call with no placing wrapper).
fn with_v_if(markup: &str, guard: Option<&str>) -> String {
    let Some(guard) = guard else { return markup.to_string() };
    let Some(end) = tag_end(markup) else { return markup.to_string() };
    let before = markup[..end].trim_end();
    let at = if before.ends_with('/') { before.len() - 1 } else { end };
    format!("{} v-if=\"{guard}\"{}", &markup[..at], &markup[at..])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Session;
    use crate::params::id_of;
    use serde_json::json;

    /// A gradient from opaque black to transparent black, the ramp the expected code is written for.
    fn fade(kind: figcraft_color::GradientKind) -> figcraft_color::Gradient {
        let mut g = figcraft_color::Gradient::default_for(kind, Color::BLACK);
        g.stops[1].color = Color::BLACK.with_alpha(0.0);
        g
    }

    #[test]
    fn num_keeps_finite_values_past_the_x100_overflow() {
        for v in [1e307, -1e307, f64::MAX] {
            let s = num(v);
            assert_eq!(s, format!("{v:.0}"));
            assert_eq!(s.parse::<f64>(), Ok(v));
        }
    }

    #[test]
    fn num6_keeps_finite_values_past_the_x1e6_overflow() {
        assert_eq!(num6(1e305).parse::<f64>(), Ok(1e305));
        assert_eq!(num6(0.1234567), "0.123457");
    }

    #[test]
    fn num_keeps_huge_whole_numbers() {
        assert_eq!(num(1e20), "100000000000000000000");
        assert_eq!(num(-1e20), "-100000000000000000000");
        assert_eq!(num(1e18), "1000000000000000000");
        assert_eq!(num(-0.0), "0");
    }

    fn card(s: &mut Session) -> NodeId {
        let f = id_of(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 200, "height": 100, "name": "Card"})).unwrap()["id"]).unwrap();
        s.execute("node.set", &json!({"id": f, "props": {"fills": ["#FFFFFF"], "cornerRadius": 12}})).unwrap();
        s.execute("text.create", &json!({"text": "Say \"hi\" $5\nnow", "x": 0, "y": 0, "parent": f})).unwrap();
        s.execute("shape.ellipse", &json!({"x": 0, "y": 0, "width": 24, "height": 24, "parent": f})).unwrap();
        s.execute("layout.add", &json!({"ids": [f]})).unwrap();
        f
    }

    #[test]
    fn css_gradient_folds_in_paint_opacity() {
        let mut s = Session::new();
        let f = id_of(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 200, "height": 100})).unwrap()["id"]).unwrap();
        let mut p = figcraft_color::Paint::gradient(fade(figcraft_color::GradientKind::Linear));
        p.opacity = 0.5;
        s.doc_mut().unwrap().get_mut(f).unwrap().fills = vec![p];
        let css = code_for(s.doc().unwrap(), f, CodeLang::Css);
        assert!(css.contains("rgba(0, 0, 0, 0.50) 0%"), "{css}");
        assert!(!css.contains("#000000 0%"), "{css}");
    }

    /// The measured frame: white at the bottom, a 20% gradient above it, 50% black on top.
    fn layered_frame(s: &mut Session) -> figcraft_doc::NodeId {
        let f = id_of(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 200, "height": 120})).unwrap()["id"]).unwrap();
        let mut g = figcraft_color::Paint::gradient(fade(figcraft_color::GradientKind::Linear));
        g.opacity = 0.2;
        let mut top = figcraft_color::Paint::solid(Color::BLACK);
        top.opacity = 0.5;
        s.doc_mut().unwrap().get_mut(f).unwrap().fills = vec![figcraft_color::Paint::solid(Color::WHITE), g, top];
        f
    }

    #[test]
    fn several_fills_are_one_layered_background_top_first() {
        let mut s = Session::new();
        let f = layered_frame(&mut s);
        let css = code_for(s.doc().unwrap(), f, CodeLang::Css);
        let bg: Vec<&str> = css.lines().filter(|l| l.starts_with("background:")).collect();
        assert_eq!(bg.len(), 1, "{css}");
        let v = bg[0];
        assert!(
            v.starts_with(
                "background: linear-gradient(0deg, rgba(0, 0, 0, 0.50), rgba(0, 0, 0, 0.50)), linear-gradient(180deg, rgba(0, 0, 0, 0.20) 0%, "
            ),
            "{v}"
        );
        assert!(v.ends_with(", #FFFFFF;"), "{v}");
    }

    #[test]
    fn one_solid_fill_stays_a_plain_colour() {
        let mut s = Session::new();
        let f = id_of(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 200, "height": 100})).unwrap()["id"]).unwrap();
        s.doc_mut().unwrap().get_mut(f).unwrap().fills = vec![figcraft_color::Paint::solid(Color::WHITE)];
        let css = code_for(s.doc().unwrap(), f, CodeLang::Css);
        assert!(css.contains("background: #FFFFFF;\n"), "{css}");
        assert!(!css.contains("gradient"), "{css}");
    }

    fn embedded_svgs(code: &str) -> Vec<String> {
        use base64::Engine as _;
        code.split("data:image/svg+xml;base64,")
            .skip(1)
            .map(|rest| {
                let b64 = rest.split('"').next().unwrap();
                String::from_utf8(base64::engine::general_purpose::STANDARD.decode(b64).unwrap()).unwrap()
            })
            .collect()
    }

    #[test]
    fn vector_code_uses_its_svg_asset_not_a_box_border() {
        let mut s = Session::new();
        let icon =
            id_of(&s.execute("frame.create", &json!({"name": "icon", "width": 24, "height": 24, "props": {"fill": "none"}})).unwrap()["id"]).unwrap();
        let check = id_of(&s.execute("vector.create", &json!({"path": "M4 12 L10 18 L20 6", "parent": icon, "name": "check", "props": {"fill": "none", "stroke": "#1F3A68", "strokeWeight": 2}})).unwrap()["id"]).unwrap();
        s.doc_mut().unwrap().get_mut(check).unwrap().fills = vec![Paint::solid(Color::WHITE)];
        let doc = s.doc().unwrap();
        let html = code_for(doc, icon, CodeLang::Html);
        assert!(html.contains("<div class=\"check\">"), "node wrapper: {html}");
        assert!(html.contains("<img class=\"check-asset\" src=\"data:image/svg+xml;base64,"), "{html}");
        assert!(html.contains("alt=\"check\""), "{html}");
        assert!(!html.contains("border: 2px solid"), "{html}");
        assert!(!html.contains("background:"), "the vector's fill belongs to its SVG, not its box: {html}");
        let opaque = embedded_svgs(&html);
        assert_eq!(opaque.len(), 1, "{html}");
        assert!(opaque[0].contains("<path") && opaque[0].contains("#1F3A68"), "{:?}", opaque[0]);
        for lang in [CodeLang::React, CodeLang::Vue, CodeLang::Leptos, CodeLang::Tailwind] {
            let code = code_for(doc, icon, lang);
            assert!(code.contains("<img") && code.contains("src=\"data:image/svg+xml;base64,"), "{}: {code}", lang.id());
            assert!(!code.contains("border: 2px solid") && !code.contains("border-[2px]"), "{}: {code}", lang.id());
        }
        let css = code_for(doc, icon, CodeLang::Css);
        assert!(!css.contains("border: 2px solid"), "{css}");
        let swift = code_for(doc, icon, CodeLang::SwiftUi);
        assert!(swift.contains("Image(\"check\")"), "{swift}");
        assert!(!swift.contains(".overlay(RoundedRectangle"), "{swift}");
        let ark = code_for(doc, icon, CodeLang::ArkUi);
        assert!(!ark.contains(".border({"), "{ark}");

        // CSS owns the node's rotation and opacity, so the embedded asset must not bake them in.
        s.doc_mut().unwrap().get_mut(check).unwrap().opacity = 0.5;
        s.doc_mut().unwrap().get_mut(check).unwrap().transform = figcraft_geom::Affine::rotate(30f64.to_radians());
        let transformed = code_for(s.doc().unwrap(), icon, CodeLang::Html);
        assert!(transformed.contains("opacity: 0.5;"), "{transformed}");
        assert!(transformed.contains("transform: rotate("), "{transformed}");
        assert_eq!(embedded_svgs(&transformed), opaque, "the asset stays node-local and opaque: {transformed}");

        let rectangle =
            id_of(&s.execute("shape.rectangle", &json!({"parent": icon, "props": {"stroke": "#1F3A68", "strokeWeight": 2}})).unwrap()["id"]).unwrap();
        assert!(code_for(s.doc().unwrap(), rectangle, CodeLang::Css).contains("border: 2px solid"), "box strokes remain");
    }

    #[test]
    fn vector_assets_are_self_contained_and_leptos_literals_escape() {
        let mut s = Session::new();
        let icon = id_of(&s.execute("frame.create", &json!({"name": "Icons", "width": 24, "height": 24})).unwrap()["id"]).unwrap();
        for name in ["Check Icon", "Check Icon", r"icon\q", "check#dark"] {
            s.execute("vector.create", &json!({"path": "M4 12 L10 18 L20 6", "parent": icon, "name": name, "props": {"fill": "none"}})).unwrap();
        }
        let html = code_for(s.doc().unwrap(), icon, CodeLang::Html);
        assert_eq!(embedded_svgs(&html).len(), 4, "nested vectors need no separate filesystem export: {html}");
        assert!(!html.contains("src=\"check#dark.svg\""), "{html}");
        let leptos = code_for(s.doc().unwrap(), icon, CodeLang::Leptos);
        assert!(leptos.contains("alt=\"icon\\\\q\""), "{leptos}");
    }

    #[test]
    fn vector_asset_keeps_stroke_overflow_inside_a_node_sized_wrapper() {
        let mut s = Session::new();
        let badge = id_of(
            &s.execute(
                "vector.create",
                &json!({"path": "M0 0 H24 V24 H0 Z", "name": "badge", "props": {"fill": "none", "stroke": "#1F3A68", "strokeWeight": 4}}),
            )
            .unwrap()["id"],
        )
        .unwrap();
        s.doc_mut().unwrap().get_mut(badge).unwrap().stroke.miter_limit = 1.0;
        let html = code_for(s.doc().unwrap(), badge, CodeLang::Html);
        assert!(html.contains("<div class=\"badge\">"), "node-sized wrapper: {html}");
        assert!(html.contains("<img class=\"badge-asset\""), "inner asset: {html}");
        assert!(html.contains("overflow: visible;"), "stroke is not clipped: {html}");
        assert!(html.contains("left: -2px;") && html.contains("top: -2px;"), "asset offset: {html}");
        assert!(html.contains("width: 28px;") && html.contains("height: 28px;"), "asset keeps its bounds: {html}");
        assert!(html.contains("max-width: none;"), "the wrapper cannot shrink the asset: {html}");
        let svg = embedded_svgs(&html);
        assert_eq!(svg.len(), 1, "{html}");
        assert!(svg[0].contains("width=\"28\" height=\"28\""), "{}", svg[0]);
        let tailwind = code_for(s.doc().unwrap(), badge, CodeLang::Tailwind);
        assert!(tailwind.contains("overflow-visible") && tailwind.contains("max-w-none"), "{tailwind}");
        assert!(tailwind.contains("w-7") && tailwind.contains("h-7"), "28px on the spacing scale: {tailwind}");
    }

    #[test]
    fn vector_markup_does_not_duplicate_svg_effects() {
        let mut s = Session::new();
        let vector = id_of(
            &s.execute("vector.create", &json!({"path": "M0 0 H24 V24 H0 Z", "name": "effect icon", "props": {"fill": "#FFFFFF"}})).unwrap()["id"],
        )
        .unwrap();
        s.doc_mut().unwrap().get_mut(vector).unwrap().effects = vec![
            figcraft_doc::Effect { kind: EffectKind::LayerBlur(figcraft_doc::Blur::uniform(8.0)), visible: true },
            figcraft_doc::Effect { kind: EffectKind::DropShadow(Shadow { radius: 4.0, offset: (3.0, 4.0), ..Default::default() }), visible: true },
        ];
        let html = code_for(s.doc().unwrap(), vector, CodeLang::Html);
        assert!(!html.contains("filter: blur(") && !html.contains("box-shadow:"), "the SVG owns these effects: {html}");
        let svg = embedded_svgs(&html);
        assert_eq!(svg.len(), 1, "{html}");
        assert!(svg[0].contains("feGaussianBlur") && svg[0].contains("feOffset"), "{}", svg[0]);
        let standalone = code_for(s.doc().unwrap(), vector, CodeLang::Css);
        assert!(standalone.contains("filter: blur(4px)") && standalone.contains("box-shadow:"), "standalone CSS is unchanged: {standalone}");

        let rectangle = id_of(&s.execute("shape.rectangle", &json!({"name": "ordinary", "width": 24, "height": 24})).unwrap()["id"]).unwrap();
        s.doc_mut().unwrap().get_mut(rectangle).unwrap().effects = s.doc().unwrap().node(vector).unwrap().effects.clone();
        let ordinary = code_for(s.doc().unwrap(), rectangle, CodeLang::Html);
        assert!(ordinary.contains("filter: blur(4px)") && ordinary.contains("box-shadow:"), "ordinary shapes keep CSS effects: {ordinary}");
    }

    #[test]
    fn swiftui_and_compose_for_an_auto_layout_card() {
        let mut s = Session::new();
        let f = card(&mut s);
        let doc = s.doc().unwrap();
        let sw = code_for(doc, f, CodeLang::SwiftUi);
        assert!(sw.contains("Stack(alignment:"), "{sw}");
        assert!(sw.contains("Text(\"Say \\\"hi\\\" $5\\nnow\")"), "escaped: {sw}");
        assert!(sw.contains("Ellipse()"));
        assert!(sw.contains(".clipShape(RoundedRectangle(cornerRadius: 12))"));
        let kt = code_for(doc, f, CodeLang::Compose);
        assert!(kt.contains("Arrangement.spacedBy("), "{kt}");
        assert!(kt.contains("\\$5"), "Kotlin escapes $: {kt}");
        assert!(kt.contains("CircleShape"));
        assert!(kt.contains("RoundedCornerShape(12.dp)"));
        let css = code_for(doc, f, CodeLang::Css);
        assert!(css.contains("display: flex;") && css.contains("border-radius: 12px;"));
        // Through the command.
        let v = s.execute("inspect.code", &json!({"id": f, "language": "compose"})).unwrap();
        assert_eq!(v["code"].as_str().unwrap(), kt);
        assert!(s.execute("inspect.code", &json!({"id": f, "language": "cobol"})).is_err());
    }

    /// A 300 x 200 auto layout frame (gap 8) with three boxes, aligned as asked, as `lang` code.
    fn aligned(layout: &str, main: &str, cross: &str, lang: CodeLang) -> String {
        let mut s = Session::new();
        let f = id_of(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 300, "height": 200, "name": "Bar"})).unwrap()["id"]).unwrap();
        for _ in 0..3 {
            s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 40, "height": 30, "parent": f})).unwrap();
        }
        s.execute("layout.add", &json!({"ids": [f]})).unwrap();
        let props = json!({"layout": layout, "mainAlign": main, "crossAlign": cross, "gap": 8});
        s.execute("node.set", &json!({"id": f, "props": props})).unwrap();
        code_for(s.doc().unwrap(), f, lang)
    }

    #[test]
    fn compose_aligns_an_auto_layout_frame_as_the_canvas_does() {
        for (layout, main, cross, want) in [
            ("horizontal", "min", "min", ["horizontalArrangement = Arrangement.spacedBy(8.dp)", "verticalAlignment = Alignment.Top"]),
            (
                "horizontal",
                "center",
                "center",
                [
                    "horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterHorizontally)",
                    "verticalAlignment = Alignment.CenterVertically",
                ],
            ),
            (
                "horizontal",
                "max",
                "max",
                ["horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.End)", "verticalAlignment = Alignment.Bottom"],
            ),
            ("vertical", "min", "min", ["verticalArrangement = Arrangement.spacedBy(8.dp)", "horizontalAlignment = Alignment.Start"]),
            (
                "vertical",
                "center",
                "center",
                [
                    "verticalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterVertically)",
                    "horizontalAlignment = Alignment.CenterHorizontally",
                ],
            ),
            ("vertical", "max", "max", ["verticalArrangement = Arrangement.spacedBy(8.dp, Alignment.Bottom)", "horizontalAlignment = Alignment.End"]),
            // An auto gap comes from the free space, so the frame's own gap isn't written.
            ("horizontal", "spaceBetween", "min", ["horizontalArrangement = Arrangement.SpaceBetween", "verticalAlignment = Alignment.Top"]),
            ("vertical", "spaceAround", "min", ["verticalArrangement = Arrangement.SpaceAround", "horizontalAlignment = Alignment.Start"]),
            ("vertical", "spaceEvenly", "min", ["verticalArrangement = Arrangement.SpaceEvenly", "horizontalAlignment = Alignment.Start"]),
        ] {
            let code = aligned(layout, main, cross, CodeLang::Compose);
            for line in want {
                assert!(code.contains(&format!("\n    {line},\n")), "{layout} {main} {cross}, {line}:\n{code}");
            }
            assert!(!code.contains("left out"), "{code}");
        }
        // Baselines are aligned child by child: the code says it doesn't.
        let code = aligned("horizontal", "min", "baseline", CodeLang::Compose);
        assert!(code.starts_with("// baseline alignment left out: ") && code.contains("verticalAlignment = Alignment.Top"), "{code}");
    }

    #[test]
    fn swiftui_aligns_an_auto_layout_frame_as_the_canvas_does() {
        for (layout, main, cross, stack, frame) in [
            ("horizontal", "min", "min", "HStack(alignment: .top, spacing: 8)", ".topLeading"),
            ("horizontal", "center", "center", "HStack(alignment: .center, spacing: 8)", ".center"),
            ("horizontal", "max", "min", "HStack(alignment: .top, spacing: 8)", ".topTrailing"),
            ("horizontal", "min", "max", "HStack(alignment: .bottom, spacing: 8)", ".bottomLeading"),
            ("horizontal", "min", "baseline", "HStack(alignment: .firstTextBaseline, spacing: 8)", ".topLeading"),
            ("vertical", "min", "center", "VStack(alignment: .center, spacing: 8)", ".top"),
            ("vertical", "center", "min", "VStack(alignment: .leading, spacing: 8)", ".leading"),
            ("vertical", "max", "max", "VStack(alignment: .trailing, spacing: 8)", ".bottomTrailing"),
        ] {
            let code = aligned(layout, main, cross, CodeLang::SwiftUi);
            assert!(code.starts_with(stack), "{layout} {main} {cross}:\n{code}");
            assert!(code.contains(&format!("alignment: {frame})")), "{layout} {main} {cross}:\n{code}");
            assert!(!code.contains("Spacer"), "{code}");
        }
    }

    /// The order of the boxes (`B`) and spacers (`-`) in SwiftUI `code`.
    fn spread(code: &str) -> String {
        code.lines()
            .filter_map(|l| match l.trim() {
                "Spacer(minLength: 0)" => Some('-'),
                l if l.starts_with("RoundedRectangle(") => Some('B'),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn swiftui_spreads_an_auto_gap_with_spacers() {
        for (main, want) in [("spaceBetween", "B-B-B"), ("spaceAround", "-B--B--B-"), ("spaceEvenly", "-B-B-B-")] {
            let code = aligned("horizontal", main, "center", CodeLang::SwiftUi);
            assert!(code.starts_with("HStack(alignment: .center, spacing: 0)"), "{main}:\n{code}");
            assert_eq!(spread(&code), want, "{main}:\n{code}");
        }
    }

    const ANDROID: &str = "http://schemas.android.com/apk/res/android";
    const APP: &str = "http://schemas.android.com/apk/res-auto";

    /// The `android:` attribute `name` of `node`.
    fn android_attr<'a>(node: roxmltree::Node<'a, '_>, name: &str) -> Option<&'a str> {
        node.attribute((ANDROID, name))
    }

    #[test]
    fn android_xml_writes_an_auto_layout_frame_as_a_linear_layout() {
        let mut s = Session::new();
        let f = card(&mut s);
        s.execute("node.set", &json!({"id": f, "props": {"gap": 8, "paddingLeft": 16, "paddingTop": 4}})).unwrap();
        let xml = code_for(s.doc().unwrap(), f, CodeLang::AndroidXml);
        let parsed = roxmltree::Document::parse(&xml).unwrap_or_else(|e| panic!("{e}: {xml}"));
        let root = parsed.root_element();
        assert_eq!(root.tag_name().name(), "LinearLayout", "{xml}");
        assert_eq!(android_attr(root, "orientation"), Some("horizontal"));
        assert_eq!(android_attr(root, "paddingStart"), Some("16dp"));
        assert_eq!(android_attr(root, "paddingTop"), Some("4dp"));
        assert!(android_attr(root, "layout_width").is_some_and(|w| w.ends_with("dp")), "{xml}");
        let kids: Vec<_> = root.children().filter(|c| c.is_element()).collect();
        let [text, dot] = kids[..] else { panic!("two children: {xml}") };
        assert_eq!(text.tag_name().name(), "TextView");
        assert_eq!(android_attr(text, "text"), Some("Say \\\"hi\\\" $5\\nnow"), "Android escapes, XML unescaped");
        assert!(android_attr(text, "textSize").is_some_and(|v| v.ends_with("sp")), "{xml}");
        assert_eq!(android_attr(text, "layout_marginStart"), None, "no gap before the first child");
        assert_eq!(android_attr(dot, "layout_marginStart"), Some("8dp"), "the gap before the next one");
        assert!(xml.contains("<!-- needs a background drawable for an oval"), "{xml}");
        // Listed, and through the command.
        assert!(CodeLang::ALL.contains(&CodeLang::AndroidXml));
        assert_eq!(CodeLang::from_id("Android XML"), Some(CodeLang::AndroidXml));
        let v = s.execute("inspect.code", &json!({"id": f, "language": "android"})).unwrap();
        assert_eq!((v["code"].as_str(), v["language"].as_str()), (Some(xml.as_str()), Some("android")));
    }

    #[test]
    fn android_xml_pins_free_children_and_escapes_hostile_text() {
        let mut s = Session::new();
        let f = id_of(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 200, "height": 100, "name": "a --> b"})).unwrap()["id"]).unwrap();
        s.execute("shape.rectangle", &json!({"x": 10, "y": 20, "width": 40, "height": 30, "parent": f})).unwrap();
        let t =
            id_of(&s.execute("text.create", &json!({"text": "@<&>'\"\u{7}\u{FFFE}\u{FFFF}", "x": 0, "y": 50, "parent": f})).unwrap()["id"]).unwrap();
        let kept = s.doc().unwrap().node(t).is_some_and(|n| matches!(&n.kind, NodeKind::Text(d) if d.characters.contains('\u{FFFF}')));
        assert!(kept, "the text keeps the characters XML forbids");
        s.execute("shape.star", &json!({"x": 0, "y": 0, "width": 10, "height": 10, "parent": f, "name": "--><x/>"})).unwrap();
        let xml = code_for(s.doc().unwrap(), f, CodeLang::AndroidXml);
        let parsed = roxmltree::Document::parse(&xml).unwrap_or_else(|e| panic!("{e}: {xml}"));
        let root = parsed.root_element();
        assert_eq!(root.tag_name().name(), "androidx.constraintlayout.widget.ConstraintLayout", "{xml}");
        let rect = root.children().find(|c| c.has_tag_name("View")).expect("the rectangle");
        assert_eq!((android_attr(rect, "layout_marginStart"), android_attr(rect, "layout_marginTop")), (Some("10dp"), Some("20dp")));
        assert_eq!(rect.attribute((APP, "layout_constraintTop_toTopOf")), Some("parent"));
        let text = root.children().find(|c| c.has_tag_name("TextView")).expect("the text");
        assert_eq!(android_attr(text, "text"), Some("\\@<&>\\'\\\""), "not a resource reference");
        assert!(code_for(s.doc().unwrap(), NodeId(999_999), CodeLang::AndroidXml).is_empty());
    }

    #[test]
    fn android_xml_names_bound_variables_by_their_android_code_syntax() {
        let mut s = Session::new();
        let f = card(&mut s);
        s.execute("variable.createCollection", &json!({"name": "Tokens"})).unwrap();
        for (name, kind, value, android) in [("brand", "color", json!("#0d99ff"), "@color/brand"), ("space", "number", json!(0), "@dimen/space_md")] {
            s.execute("variable.create", &json!({"collection": "Tokens", "name": name, "type": kind, "value": value})).unwrap();
            s.execute("variable.update", &json!({"variable": name, "codeSyntax": {"ANDROID": android}})).unwrap();
        }
        for (field, variable) in [("gap", "space"), ("padding", "space"), ("fill", "brand")] {
            s.execute("variable.bind", &json!({"ids": [f], "field": field, "variable": variable})).unwrap();
        }
        let xml = code_for(s.doc().unwrap(), f, CodeLang::AndroidXml);
        let parsed = roxmltree::Document::parse(&xml).unwrap_or_else(|e| panic!("{e}: {xml}"));
        let root = parsed.root_element();
        assert_eq!(android_attr(root, "background"), Some("@color/brand"), "{xml}");
        assert_eq!(android_attr(root, "paddingEnd"), Some("@dimen/space_md"), "{xml}");
        let dot = root.children().filter(|c| c.is_element()).nth(1).expect("second child");
        assert_eq!(android_attr(dot, "layout_marginStart"), Some("@dimen/space_md"), "a zero gap keeps its name: {xml}");
    }

    #[test]
    fn android_xml_pins_children_a_linear_layout_cant_place() {
        let mut s = Session::new();
        let row = card(&mut s);
        s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10, "parent": row})).unwrap();
        s.execute("variable.createCollection", &json!({"name": "Tokens"})).unwrap();
        s.execute("variable.create", &json!({"collection": "Tokens", "name": "space", "type": "number", "value": 8})).unwrap();
        s.execute("variable.update", &json!({"variable": "space", "codeSyntax": {"ANDROID": "@dimen/space_md"}})).unwrap();
        for field in ["gap", "padding"] {
            s.execute("variable.bind", &json!({"ids": [row], "field": field, "variable": "space"})).unwrap();
        }
        s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10, "parent": row})).unwrap();
        let kids = s.doc().unwrap().node(row).unwrap().children.clone();
        // Where each view lands, worked out from its XML as Android does (`@dimen/space_md` is 8):
        // chained views after the view they follow, the others at their margins inside the padding.
        // Each must be where the auto layout put its layer; returns how many views are chained.
        let check = |s: &Session| {
            let xml = code_for(s.doc().unwrap(), row, CodeLang::AndroidXml);
            let parsed = roxmltree::Document::parse(&xml).unwrap_or_else(|e| panic!("{e}: {xml}"));
            let root = parsed.root_element();
            assert_ne!(root.tag_name().name(), "LinearLayout", "{xml}");
            let len = |v: Option<&str>| match v {
                None => 0.0,
                Some("@dimen/space_md") => 8.0,
                Some(dp) => dp.strip_suffix("dp").and_then(|n| n.parse().ok()).unwrap_or_else(|| panic!("{dp}: {xml}")),
            };
            assert_eq!(android_attr(root, "paddingStart"), Some("@dimen/space_md"), "padding keeps its name: {xml}");
            let mut placed: std::collections::HashMap<String, [f64; 4]> = Default::default();
            let mut chained = 0;
            let views: Vec<_> = root.children().filter(|c| c.is_element()).collect();
            assert_eq!(views.len(), kids.len(), "{xml}");
            for (v, kid) in views.iter().zip(&kids) {
                let (w, h) = (len(android_attr(*v, "layout_width")), len(android_attr(*v, "layout_height")));
                let after = |attr: &str| v.attribute((APP, attr)).and_then(|p| p.strip_prefix("@id/")).map(|p| placed[p]);
                let x = len(android_attr(*v, "layout_marginStart")) + after("layout_constraintStart_toEndOf").map_or(8.0, |[px, _, pw, _]| px + pw);
                let y = len(android_attr(*v, "layout_marginTop")) + after("layout_constraintTop_toBottomOf").map_or(8.0, |[_, py, _, ph]| py + ph);
                let gap = match (after("layout_constraintStart_toEndOf"), after("layout_constraintTop_toBottomOf")) {
                    (Some(_), _) => Some("layout_marginStart"),
                    (_, Some(_)) => Some("layout_marginTop"),
                    _ => None,
                };
                if let Some(gap) = gap {
                    assert_eq!(android_attr(*v, gap), Some("@dimen/space_md"), "the gap keeps its name: {xml}");
                    chained += 1;
                }
                let [_, _, _, _, kx, ky] = s.doc().unwrap().node(*kid).unwrap().transform.as_coeffs();
                assert!((x - kx).abs() < 0.01 && (y - ky).abs() < 0.01, "({x}, {y}) is not ({kx}, {ky}): {xml}");
                let id = android_attr(*v, "id").and_then(|i| i.strip_prefix("@+id/")).expect("an id");
                placed.insert(id.to_string(), [x, y, w, h]);
            }
            chained
        };
        s.execute("node.set", &json!({"id": row, "props": {"mainAlign": "spaceBetween"}})).unwrap();
        check(&s);
        s.execute("node.set", &json!({"id": row, "props": {"mainAlign": "min"}})).unwrap();
        // The text ignores the auto layout: the ellipse starts the row, the rectangles follow it by the gap.
        s.execute("node.set", &json!({"id": kids[0], "props": {"absolute": true}})).unwrap();
        assert_eq!(check(&s), 2, "a row");
        s.execute("node.set", &json!({"id": row, "props": {"layout": "vertical"}})).unwrap();
        assert_eq!(check(&s), 2, "a column");
        // 42 inside the padding holds the ellipse (24) and a rectangle (10) 8 apart; the other wraps.
        s.execute("node.set", &json!({"id": row, "props": {"layout": "horizontal", "wrap": true, "sizingH": "fixed", "width": 58}})).unwrap();
        let [_, _, _, _, _, second_line] = s.doc().unwrap().node(kids[3]).unwrap().transform.as_coeffs();
        assert!(second_line > 8.0, "the last rectangle wraps");
        assert_eq!(check(&s), 1, "a wrapping row chains the neighbours on one line");
    }

    #[test]
    fn android_xml_names_a_shared_text_style_as_a_text_appearance() {
        let mut s = Session::new();
        let t = id_of(&s.execute("text.create", &json!({"text": "Title", "x": 0, "y": 0})).unwrap()["id"]).unwrap();
        let st = s.execute("style.create", &json!({"type": "text", "name": "Heading/Large 1", "from": t})).unwrap()["id"].clone();
        s.execute("style.apply", &json!({"style": st, "ids": [t]})).unwrap();
        let xml = code_for(s.doc().unwrap(), t, CodeLang::AndroidXml);
        let parsed = roxmltree::Document::parse(&xml).unwrap_or_else(|e| panic!("{e}: {xml}"));
        assert_eq!(android_attr(parsed.root_element(), "textAppearance"), Some("@style/TextAppearance.Heading.Large_1"), "{xml}");
    }

    #[test]
    fn arkui_for_an_auto_layout_card() {
        let mut s = Session::new();
        let f = card(&mut s);
        let doc = s.doc().unwrap();
        // Add auto layout hugs the height: the taller of the 24 ellipse and the text line (30).
        assert_eq!(doc.node(f).map(|n| n.height), Some(30.0));
        let ark = code_for(doc, f, CodeLang::ArkUi);
        for want in [
            "Row({ space: ",
            "Text(\"Say \\\"hi\\\" $5\\nnow\")",
            ".fontSize(",
            ".fontWeight(",
            "Ellipse({ width: 24, height: 24 })",
            ".backgroundColor('#FFFFFF')",
            ".borderRadius(12)",
            ".width(",
            ".height(30)",
            ".clip(true)",
        ] {
            assert!(ark.contains(want), "ArkUI has {want:?}:\n{ark}");
        }
        // Through the command, and "arkts" reads as ArkUI too.
        let v = s.execute("inspect.code", &json!({"id": f, "language": "arkui"})).unwrap();
        assert_eq!(v["code"].as_str().unwrap(), ark);
        assert_eq!(v["language"], "arkui");
        assert_eq!(s.execute("inspect.code", &json!({"id": f, "language": "arkts"})).unwrap()["language"], "arkui");
    }

    #[test]
    fn free_children_get_offsets_and_deep_trees_are_capped() {
        let mut s = Session::new();
        let mut parent = id_of(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 50, "height": 50})).unwrap()["id"]).unwrap();
        let root = parent;
        s.execute("shape.rectangle", &json!({"x": 7, "y": 9, "width": 5, "height": 5, "parent": root})).unwrap();
        for _ in 0..20 {
            parent = id_of(&s.execute("frame.create", &json!({"x": 1, "y": 1, "width": 40, "height": 40, "parent": parent})).unwrap()["id"]).unwrap();
        }
        let doc = s.doc().unwrap();
        let sw = code_for(doc, root, CodeLang::SwiftUi);
        assert!(sw.contains(".offset(x: 7, y: 9)"), "{sw}");
        assert!(sw.contains("…"), "depth capped");
        let kt = code_for(doc, root, CodeLang::Compose);
        assert!(kt.contains("Modifier.offset(7.dp, 9.dp)"));
        let ark = code_for(doc, root, CodeLang::ArkUi);
        assert!(ark.contains(".position({ x: 7, y: 9 })"), "{ark}");
        assert!(ark.contains("…"), "depth capped");
        assert!(code_for(doc, NodeId(999_999), CodeLang::Css).is_empty());
    }

    #[test]
    fn arkui_aligned_text_gets_the_layers_width() {
        let mut s = Session::new();
        let f = id_of(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 200, "height": 100})).unwrap()["id"]).unwrap();
        let t = id_of(&s.execute("text.create", &json!({"text": "Hi", "x": 0, "y": 0, "parent": f})).unwrap()["id"]).unwrap();
        s.execute("node.set", &json!({"id": t, "props": {"textAlign": "center", "width": 120.0}})).unwrap();
        let doc = s.doc().unwrap();
        let ark = code_for(doc, f, CodeLang::ArkUi);
        assert!(ark.contains(".textAlign(TextAlign.Center)"), "{ark}");
        let width = doc.node(t).map(|n| n.width).unwrap_or_default();
        assert!(ark.contains(&format!(".width({})", num(width))), "the alignment has a box: {ark}");
    }

    #[test]
    fn arkui_percent_line_height_and_letter_spacing_are_absolute_numbers() {
        // ArkUI's `letterSpacing` falls back to the default for a percent string, and `lineHeight`
        // takes no percent at all: both are numbers of vp, a percent being of the font size.
        let mut s = Session::new();
        let f = id_of(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 200, "height": 100})).unwrap()["id"]).unwrap();
        let t = id_of(&s.execute("text.create", &json!({"text": "Hi", "x": 0, "y": 0, "parent": f})).unwrap()["id"]).unwrap();
        s.execute("node.set", &json!({"id": t, "props": {"fontSize": 20.0, "lineHeight": "150%", "letterSpacing": "10%"}})).unwrap();
        let doc = s.doc().unwrap();
        let ark = code_for(doc, f, CodeLang::ArkUi);
        assert!(ark.contains(".lineHeight(30)"), "{ark}");
        assert!(ark.contains(".letterSpacing(2)"), "{ark}");
        assert!(!ark.contains('%'), "no percent strings: {ark}");
    }

    #[test]
    fn arkui_places_a_child_that_ignores_its_auto_layout_parent() {
        let mut s = Session::new();
        let f = id_of(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 200, "height": 100})).unwrap()["id"]).unwrap();
        let c = id_of(&s.execute("shape.rectangle", &json!({"x": 7, "y": 9, "width": 20, "height": 20, "parent": f})).unwrap()["id"]).unwrap();
        s.execute("node.set", &json!({"id": c, "props": {"absolute": true}})).unwrap();
        s.execute("layout.add", &json!({"ids": [f]})).unwrap();
        let doc = s.doc().unwrap();
        let [_, _, _, _, x, y] = doc.node(c).unwrap().transform.as_coeffs();
        let ark = code_for(doc, f, CodeLang::ArkUi);
        assert!(ark.contains("Row(") || ark.contains("Column("), "the parent is still auto layout: {ark}");
        assert!(ark.contains(&format!(".position({{ x: {}, y: {} }})", num(x), num(y))), "the absolute child keeps its place: {ark}");
    }

    #[test]
    fn flutter_builds_a_widget_tree() {
        let mut s = Session::new();
        let f = card(&mut s);
        let doc = s.doc().unwrap();
        let dart = code_for(doc, f, CodeLang::Flutter);
        // The card hugs its content, so its width is the layout's, not the 200 it was created with.
        let w = doc.node(f).map(|n| n.width).unwrap_or_default();
        assert_eq!(doc.node(f).map(|n| n.height), Some(30.0), "hugs the taller of the ellipse and the text line");
        assert!(dart.starts_with(&format!("Container(\n  width: {},\n  height: 30,\n", num(w))), "{dart}");
        assert!(dart.contains("borderRadius: BorderRadius.circular(12)"), "{dart}");
        assert!(dart.contains("child: Row(\n"), "{dart}");
        assert!(dart.contains("      Text(\n        \"Say \\\"hi\\\" \\$5\\nnow\",\n"), "escaped: {dart}");
        assert!(dart.contains("fontWeight: FontWeight.w400,"), "{dart}");
        assert!(dart.contains("shape: OvalBorder()"), "{dart}");
        assert!(dart.ends_with(')'), "a bare expression, like the other native targets: {dart}");
        // Through the command: `dart` names the same language, and rem is for the web only.
        let v = s.execute("inspect.code", &json!({"id": f, "language": "flutter"})).unwrap();
        assert_eq!(v["code"].as_str().unwrap(), dart);
        assert_eq!(v["language"], "flutter");
        assert_eq!(s.execute("inspect.code", &json!({"id": f, "language": "dart"})).unwrap()["language"], "flutter");
        let rem = s.execute("inspect.code", &json!({"id": f, "language": "flutter", "unit": "rem"})).unwrap();
        assert_eq!(rem["code"].as_str().unwrap(), dart, "rem doesn't apply to Dart");
    }

    #[test]
    fn flutter_positions_free_children_and_bounds_the_tree() {
        let mut s = Session::new();
        let root = id_of(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 50, "height": 50})).unwrap()["id"]).unwrap();
        s.execute("shape.rectangle", &json!({"x": 7, "y": 9, "width": 5, "height": 5, "parent": root})).unwrap();
        let mut parent = root;
        for _ in 0..20 {
            parent = id_of(&s.execute("frame.create", &json!({"x": 1, "y": 1, "width": 40, "height": 40, "parent": parent})).unwrap()["id"]).unwrap();
        }
        let dart = code_for(s.doc().unwrap(), root, CodeLang::Flutter);
        assert!(dart.contains("Stack(\n    alignment: Alignment.topLeft,\n"), "{dart}");
        assert!(dart.contains("Positioned(\n        left: 7,\n        top: 9,\n"), "{dart}");
        // A wrapper's closing parenthesis sits on its own line, not glued to the widget's.
        assert!(dart.contains("        )\n      ),\n"), "{dart}");
        assert!(dart.contains("…"), "the depth is capped: {dart}");
        assert!(dart.contains("const SizedBox()"), "a capped layer is still a widget in the list: {dart}");
    }

    #[test]
    fn flutter_keeps_a_capped_layers_name_on_its_comment_line() {
        let mut s = Session::new();
        let root = id_of(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 50, "height": 50})).unwrap()["id"]).unwrap();
        let mut parent = root;
        for _ in 0..20 {
            let p = json!({"x": 1, "y": 1, "width": 40, "height": 40, "parent": parent, "name": "deep\nvoid main() {}"});
            parent = id_of(&s.execute("frame.create", &p).unwrap()["id"]).unwrap();
        }
        let dart = code_for(s.doc().unwrap(), root, CodeLang::Flutter);
        assert!(dart.contains("…"), "the depth is capped: {dart}");
        assert!(!dart.lines().any(|l| l.trim_start().starts_with("void main()")), "a name never leaves its comment: {dart}");
    }

    #[test]
    fn flutter_writes_no_spacing_for_the_space_distributions() {
        // The space distributions spread the children themselves; a `spacing:` beside them would
        // add the gap on top.
        let mut s = Session::new();
        let row = id_of(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 300, "height": 40})).unwrap()["id"]).unwrap();
        s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 50, "height": 20, "parent": row})).unwrap();
        s.execute("shape.rectangle", &json!({"x": 60, "y": 0, "width": 50, "height": 20, "parent": row})).unwrap();
        s.execute("layout.add", &json!({"ids": [row], "direction": "horizontal"})).unwrap();
        for (align, flutter) in [("spaceBetween", "spaceBetween"), ("spaceAround", "spaceAround"), ("spaceEvenly", "spaceEvenly")] {
            s.execute("node.set", &json!({"id": row, "props": {"gap": 10, "mainAlign": align}})).unwrap();
            let dart = code_for(s.doc().unwrap(), row, CodeLang::Flutter);
            assert!(dart.contains(&format!("mainAxisAlignment: MainAxisAlignment.{flutter},")), "{dart}");
            assert!(!dart.contains("spacing:"), "{align} spreads the children itself: {dart}");
        }
        // A packed line keeps its gap.
        s.execute("node.set", &json!({"id": row, "props": {"gap": 10, "mainAlign": "center"}})).unwrap();
        let dart = code_for(s.doc().unwrap(), row, CodeLang::Flutter);
        assert!(dart.contains("spacing: 10,"), "{dart}");
    }

    #[test]
    fn flutter_expands_and_stretches_fill_children() {
        let mut s = Session::new();
        let row = id_of(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 200, "height": 40})).unwrap()["id"]).unwrap();
        let a = id_of(&s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 50, "height": 20, "parent": row})).unwrap()["id"]).unwrap();
        s.execute("shape.rectangle", &json!({"x": 60, "y": 0, "width": 50, "height": 20, "parent": row})).unwrap();
        s.execute("layout.add", &json!({"ids": [row], "direction": "horizontal"})).unwrap();
        s.execute("node.set", &json!({"id": a, "props": {"sizingH": "fill", "sizingV": "fill"}})).unwrap();
        let dart = code_for(s.doc().unwrap(), row, CodeLang::Flutter);
        assert!(dart.contains("child: Row(\n"), "{dart}");
        assert!(dart.contains("Expanded(\n"), "a child filling the main axis takes the room left: {dart}");
        assert!(dart.contains("crossAxisAlignment: CrossAxisAlignment.stretch,"), "a child filling the cross axis stretches the line: {dart}");
    }

    #[test]
    fn flutter_lifts_a_child_that_ignores_its_auto_layout_parent_out_of_the_line() {
        let mut s = Session::new();
        let row = id_of(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 200, "height": 40})).unwrap()["id"]).unwrap();
        let flow = id_of(&s.execute("shape.rectangle", &json!({"x": 4, "y": 4, "width": 50, "height": 20, "parent": row})).unwrap()["id"]).unwrap();
        let over = id_of(&s.execute("shape.ellipse", &json!({"x": 150, "y": 6, "width": 30, "height": 30, "parent": row})).unwrap()["id"]).unwrap();
        s.execute("layout.add", &json!({"ids": [row], "direction": "horizontal"})).unwrap();
        s.execute("node.set", &json!({"id": row, "props": {"padding": [4, 4, 4, 4]}})).unwrap();
        // It asks for both axes, which the line would read as "stretch me and take the room left".
        s.execute("node.set", &json!({"id": over, "props": {"absolute": true, "sizingH": "fill", "sizingV": "fill"}})).unwrap();
        let doc = s.doc().unwrap();
        let dart = code_for(doc, row, CodeLang::Flutter);
        let at = |needle: &str| dart.find(needle).unwrap_or_else(|| panic!("no {needle:?}: {dart}"));
        // Over the line, in a Stack at the parent's own box, at its own offsets.
        let [_, _, _, _, x, y] = doc.node(over).unwrap().transform.as_coeffs();
        assert!(
            dart.contains(&format!("Positioned(\n        left: {},\n        top: {},\n", num(x), num(y))),
            "the absolute child keeps its place: {dart}"
        );
        let stack = at("child: Stack(\n");
        let fill = at("Positioned.fill(\n");
        let padding = at("padding: EdgeInsets.all(4),");
        let line = at("child: Row(\n");
        assert!(stack < fill && fill < padding && padding < line, "the line sits in the Stack, padded: {dart}");
        assert!(!dart[..padding].contains("padding: "), "the parent's padding would offset the absolute child: {dart}");
        // Only the flow child is in the line, so neither `Expanded` nor a stretch comes from it.
        let over_at = at("\n      Positioned(\n");
        let line_part = &dart[line..over_at];
        assert!(line_part.contains("width: 50,"), "the flow child is in the line: {dart}");
        assert!(!line_part.contains("width: 30,"), "the absolute child left the line: {dart}");
        assert!(!dart.contains("Expanded(\n"), "it takes no room in the line either: {dart}");
        assert!(dart.contains("crossAxisAlignment: CrossAxisAlignment.start,"), "{dart}");
        assert!(doc.node(flow).is_some());
    }

    #[test]
    fn arkui_wraps_a_positioned_instance_swap_so_the_position_lands_on_a_container() {
        let mut s = Session::new();
        let icon = id_of(&s.execute("frame.create", &json!({"x": 0, "y": 400, "width": 24, "height": 24, "name": "Icon"})).unwrap()["id"]).unwrap();
        s.execute("shape.star", &json!({"x": 0, "y": 0, "width": 24, "height": 24, "parent": icon})).unwrap();
        let heart = id_of(&s.execute("component.create", &json!({"ids": [icon]})).unwrap()["id"]).unwrap();
        let f = id_of(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 120, "height": 40, "name": "Chip"})).unwrap()["id"]).unwrap();
        let nested = id_of(&s.execute("instance.create", &json!({"component": heart, "x": 8, "y": 8, "parent": f})).unwrap()["id"]).unwrap();
        let chip = id_of(&s.execute("component.create", &json!({"ids": [f]})).unwrap()["id"]).unwrap();
        s.execute("component.addProperty", &json!({"id": chip, "name": "Icon", "type": "instanceSwap", "default": heart, "layer": nested})).unwrap();
        let doc = s.doc().unwrap();
        let ark = code_for(doc, chip, CodeLang::ArkUi);
        assert!(ark.contains("Stack() {\n"), "the builder is wrapped: {ark}");
        assert!(ark.contains("this.icon()"), "{ark}");
        // The position follows the wrapper's closing brace, not the void builder call.
        let lines: Vec<&str> = ark.lines().collect();
        let at = lines.iter().position(|l| l.contains(".position({ x: 8, y: 8 })")).unwrap_or_else(|| panic!("no position: {ark}"));
        assert_eq!(lines[at - 1].trim(), "}", "the position is on a container: {ark}");
    }

    #[test]
    fn too_deep_placeholder_keeps_a_multiline_layer_name_in_the_comment() {
        let mut s = Session::new();
        let name = "deep\nevil()\r\u{2028}more()";
        let mut parent = id_of(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 50, "height": 50, "name": name})).unwrap()["id"]).unwrap();
        let root = parent;
        for _ in 0..16 {
            parent =
                id_of(&s.execute("frame.create", &json!({"x": 1, "y": 1, "width": 40, "height": 40, "parent": parent, "name": name})).unwrap()["id"])
                    .unwrap();
        }
        let doc = s.doc().unwrap();
        for lang in [CodeLang::SwiftUi, CodeLang::Compose, CodeLang::ArkUi] {
            let code = code_for(doc, root, lang);
            assert!(code.contains("// deep evil()  more() …\n"), "{code}");
            for line in code.lines() {
                let t = line.trim_start();
                assert!(!t.starts_with("evil()") && !t.starts_with("more()"), "layer name leaked as code:\n{code}");
            }
        }
    }

    /// White, a 20% linear fade of black, then 50% black: bottom to top.
    fn three_fills() -> Vec<figcraft_color::Paint> {
        let mut gradient = figcraft_color::Paint::gradient(fade(figcraft_color::GradientKind::Linear));
        gradient.opacity = 0.2;
        let mut top = figcraft_color::Paint::solid(Color::BLACK);
        top.opacity = 0.5;
        vec![figcraft_color::Paint::solid(Color::WHITE), gradient, top]
    }

    /// A 200 x `h` layer of `kind` (`frame`, `rectangle` or `ellipse`, a rectangle with corner
    /// radius 8) with exactly `fills`.
    fn fill_layer(s: &mut Session, kind: &str, h: f64, fills: Vec<figcraft_color::Paint>) -> NodeId {
        let id = match kind {
            "frame" => id_of(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 200, "height": h})).unwrap()["id"]).unwrap(),
            _ => id_of(&s.execute(&format!("shape.{kind}"), &json!({"x": 0, "y": 0, "width": 200, "height": h})).unwrap()["id"]).unwrap(),
        };
        if kind == "rectangle" {
            s.execute("node.set", &json!({"id": id, "props": {"cornerRadius": 8}})).unwrap();
        }
        s.doc_mut().unwrap().get_mut(id).unwrap().fills = fills;
        id
    }

    fn one_gradient(s: &mut Session, g: figcraft_color::Gradient) -> NodeId {
        fill_layer(s, "frame", 120.0, vec![figcraft_color::Paint::gradient(g)])
    }

    const SWIFT_WHITE: &str = "Color(red: 1, green: 1, blue: 1, opacity: 1)";
    const SWIFT_HALF: &str = "Color(red: 0, green: 0, blue: 0, opacity: 0.5)";
    const SWIFT_GRADIENT: &str = "LinearGradient(stops: [Gradient.Stop(color: Color(red: 0, green: 0, blue: 0, opacity: 0.2), location: 0), Gradient.Stop(color: Color(red: 0, green: 0, blue: 0, opacity: 0), location: 1)], startPoint: UnitPoint(x: 0.5, y: 0), endPoint: UnitPoint(x: 0.5, y: 1))";

    #[test]
    fn swiftui_writes_every_fill_top_first() {
        let mut s = Session::new();
        let f = fill_layer(&mut s, "frame", 120.0, three_fills());
        let code = code_for(s.doc().unwrap(), f, CodeLang::SwiftUi);
        let backgrounds: Vec<&str> = code.lines().map(str::trim).filter(|l| l.starts_with(".background(")).collect();
        let want = [format!(".background({SWIFT_HALF})"), format!(".background({SWIFT_GRADIENT})"), format!(".background({SWIFT_WHITE})")];
        assert_eq!(backgrounds, want.iter().map(String::as_str).collect::<Vec<_>>(), "{code}");
    }

    #[test]
    fn swiftui_shapes_fill_with_the_bottom_paint_and_overlay_the_rest() {
        let mut s = Session::new();
        let r = fill_layer(&mut s, "rectangle", 120.0, three_fills());
        let code = code_for(s.doc().unwrap(), r, CodeLang::SwiftUi);
        let mods: Vec<&str> = code.lines().map(str::trim).filter(|l| l.starts_with('.')).collect();
        let want = [
            format!(".fill({SWIFT_WHITE})"),
            format!(".overlay(RoundedRectangle(cornerRadius: 8).fill({SWIFT_GRADIENT}))"),
            format!(".overlay(RoundedRectangle(cornerRadius: 8).fill({SWIFT_HALF}))"),
            ".frame(width: 200, height: 120)".to_string(),
        ];
        assert_eq!(mods, want.iter().map(String::as_str).collect::<Vec<_>>(), "{code}");
        assert!(!code.contains(".background("), "{code}");
        let mut half = figcraft_color::Paint::solid(Color::BLACK);
        half.opacity = 0.5;
        let e = fill_layer(&mut s, "ellipse", 120.0, vec![figcraft_color::Paint::solid(Color::WHITE), half]);
        let code = code_for(s.doc().unwrap(), e, CodeLang::SwiftUi);
        assert!(code.contains(&format!(".overlay(Ellipse().fill({SWIFT_HALF}))")), "{code}");
    }

    #[test]
    fn compose_writes_every_fill_bottom_first() {
        let mut s = Session::new();
        let f = fill_layer(&mut s, "frame", 120.0, three_fills());
        let code = code_for(s.doc().unwrap(), f, CodeLang::Compose);
        let want = "Modifier.size(200.dp, 120.dp).background(Color(0xFFFFFFFF), RectangleShape).background(Brush.linearGradient(0f to Color(0x33000000), 1f to Color(0x00000000), start = Offset(0f, 0f), end = Offset(0f, Float.POSITIVE_INFINITY)), RectangleShape).background(Color(0x80000000), RectangleShape)";
        assert!(code.contains(want), "{code}");
        let r = fill_layer(&mut s, "rectangle", 120.0, three_fills());
        let code = code_for(s.doc().unwrap(), r, CodeLang::Compose);
        assert_eq!(code.matches(".background(").count(), 3, "{code}");
        assert_eq!(code.matches(", RoundedCornerShape(8.dp))").count(), 3, "{code}");
        assert!(code.contains(".background(Color(0xFFFFFFFF), RoundedCornerShape(8.dp)).background(Brush."), "{code}");
    }

    #[test]
    fn flutter_nests_a_box_per_fill_bottom_outermost() {
        let mut s = Session::new();
        let f = fill_layer(&mut s, "frame", 120.0, three_fills());
        let code = code_for(s.doc().unwrap(), f, CodeLang::Flutter);
        let want = "DecoratedBox(
  decoration: BoxDecoration(
    color: Color(0xFFFFFFFF),
  ),
  child: DecoratedBox(
    decoration: BoxDecoration(
      gradient: LinearGradient(begin: Alignment(0, -1), end: Alignment(0, 1), colors: [Color(0x33000000), Color(0x00000000)], stops: [0, 1]),
    ),
    child: Container(
      width: 200,
      height: 120,
      decoration: BoxDecoration(
        color: Color(0x80000000),
      ),
    )
  )
)";
        assert_eq!(code, want);
    }

    #[test]
    fn flutter_keeps_the_shadow_under_every_fill() {
        let mut s = Session::new();
        let f = fill_layer(&mut s, "frame", 120.0, three_fills());
        s.execute("effect.add", &json!({"ids": [f], "type": "dropShadow"})).unwrap();
        let code = code_for(s.doc().unwrap(), f, CodeLang::Flutter);
        assert_eq!(code.matches("boxShadow:").count(), 1, "{code}");
        let (shadow, gradient) = (code.find("boxShadow:").unwrap(), code.find("gradient:").unwrap());
        assert!(shadow < gradient, "the shadow is on the outermost box: {code}");
        let r = fill_layer(&mut s, "rectangle", 120.0, three_fills());
        let code = code_for(s.doc().unwrap(), r, CodeLang::Flutter);
        assert_eq!(code.matches("borderRadius: BorderRadius.circular(8)").count(), 3, "{code}");
    }

    #[test]
    fn native_gradients_are_written_as_gradients() {
        use figcraft_color::GradientKind;
        let mut s = Session::new();
        let radial = one_gradient(&mut s, fade(GradientKind::Radial));
        let doc = s.doc().unwrap();
        let sw = code_for(doc, radial, CodeLang::SwiftUi);
        assert!(sw.contains("RadialGradient(stops: ["), "{sw}");
        assert!(sw.contains("center: UnitPoint(x: 0.5, y: 0.5), startRadius: 0, endRadius: 60)"), "{sw}");
        let kt = code_for(doc, radial, CodeLang::Compose);
        assert!(kt.contains(".background(Brush.radialGradient(0f to Color(0xFF000000), 1f to Color(0x00000000)), RectangleShape)"), "{kt}");
        let dart = code_for(doc, radial, CodeLang::Flutter);
        assert!(
            dart.contains(
                "gradient: RadialGradient(center: Alignment(0, 0), radius: 0.5, colors: [Color(0xFF000000), Color(0x00000000)], stops: [0, 1])"
            ),
            "{dart}"
        );
        let angular = one_gradient(&mut s, fade(GradientKind::Angular));
        let doc = s.doc().unwrap();
        assert!(code_for(doc, angular, CodeLang::SwiftUi).contains("angle: .degrees(90))"));
        assert!(code_for(doc, angular, CodeLang::Compose).contains("Brush.sweepGradient("));
        assert!(code_for(doc, angular, CodeLang::Flutter).contains("transform: GradientRotation(1.57))"));
        // Compose snaps a linear gradient to one of eight directions.
        let mut directed = |from: (f64, f64), to: (f64, f64)| {
            let mut g = fade(GradientKind::Linear);
            (g.from, g.to) = (from, to);
            let id = one_gradient(&mut s, g);
            code_for(s.doc().unwrap(), id, CodeLang::Compose)
        };
        let up = directed((0.5, 1.0), (0.5, 0.0));
        assert!(up.contains("start = Offset(0f, Float.POSITIVE_INFINITY), end = Offset(0f, 0f)"), "{up}");
        let right = directed((0.0, 0.5), (1.0, 0.5));
        assert!(right.contains("end = Offset(Float.POSITIVE_INFINITY, 0f)"), "{right}");
        let corner = directed((0.0, 0.0), (1.0, 1.0));
        assert!(corner.contains("end = Offset(Float.POSITIVE_INFINITY, Float.POSITIVE_INFINITY)"), "{corner}");
        // A single stop is written twice, since a brush needs two colours.
        let mut one = fade(GradientKind::Linear);
        one.stops.truncate(1);
        let id = one_gradient(&mut s, one);
        let kt = code_for(s.doc().unwrap(), id, CodeLang::Compose);
        assert_eq!(kt.matches(" to Color(").count(), 2, "{kt}");
    }

    const ARK_GRADIENT: &str = ".linearGradient({ angle: 180, colors: [['#33000000', 0], ['#00000000', 1]] })";

    #[test]
    fn arkui_stacks_a_box_per_fill_under_the_content_bottom_first() {
        let mut s = Session::new();
        let f = fill_layer(&mut s, "frame", 120.0, three_fills());
        s.execute("node.set", &json!({"id": f, "props": {"cornerRadius": 4}})).unwrap();
        let code = code_for(s.doc().unwrap(), f, CodeLang::ArkUi);
        let want = format!(
            "Stack() {{
    Column()
        .width(200)
        .height(120)
        .backgroundColor('#FFFFFF')
    Column()
        .width(200)
        .height(120)
        {ARK_GRADIENT}
    Column()
        .width(200)
        .height(120)
        .backgroundColor('#80000000')
    Stack({{ alignContent: Alignment.TopStart }}) {{
    }}
        .width(200)
        .height(120)
}}
    .width(200)
    .height(120)
    .clip(true)
    .borderRadius(4)
"
        );
        assert_eq!(code, want);
        // A rectangle stacks its fills the same way, clipped to its corners.
        let r = fill_layer(&mut s, "rectangle", 120.0, three_fills());
        let code = code_for(s.doc().unwrap(), r, CodeLang::ArkUi);
        assert!(code.starts_with("Stack() {\n    Column()\n"), "{code}");
        let (white, gradient, half) = (at(&code, "'#FFFFFF'"), at(&code, ARK_GRADIENT), at(&code, "'#80000000'"));
        assert!(white < gradient && gradient < half, "{code}");
        assert!(code.ends_with("}\n    .clip(true)\n    .borderRadius(8)\n    .width(200)\n    .height(120)\n"), "{code}");
        // An ellipse clips its stack to the ellipse and draws its stroke over the fills.
        let e = fill_layer(&mut s, "ellipse", 120.0, three_fills());
        s.execute("node.set", &json!({"id": e, "props": {"strokes": [{"type": "solid", "color": "#FF0000"}], "strokeWeight": 2}})).unwrap();
        let code = code_for(s.doc().unwrap(), e, CodeLang::ArkUi);
        assert_eq!(code.matches("Column()").count(), 3, "{code}");
        let stroke = at(&code, "    Ellipse({ width: 200, height: 120 })\n        .fill(Color.Transparent)\n        .stroke('#FF0000')");
        assert!(at(&code, "'#80000000'") < stroke, "{code}");
        assert!(code.contains("}\n    .width(200)\n    .height(120)\n    .clip(new Ellipse({ width: 200, height: 120 }))\n"), "{code}");
    }

    #[test]
    fn arkui_writes_a_frames_and_a_groups_children_above_their_fills() {
        let mut s = Session::new();
        let f = fill_layer(&mut s, "frame", 120.0, three_fills());
        let a = id_of(&s.execute("shape.rectangle", &json!({"x": 10, "y": 20, "width": 30, "height": 40, "parent": f})).unwrap()["id"]).unwrap();
        let b = id_of(&s.execute("shape.ellipse", &json!({"x": 50, "y": 60, "width": 24, "height": 24, "parent": f})).unwrap()["id"]).unwrap();
        let code = code_for(s.doc().unwrap(), f, CodeLang::ArkUi);
        // The fills, bottom first, then the content container with the children in order, each at
        // its position, one step inside the fill Stack.
        let half = at(&code, "'#80000000'");
        let content = at(&code, "\n    Stack({ alignContent: Alignment.TopStart }) {\n");
        let (rect, ellipse) = (at(&code, "\n        Column()\n"), at(&code, "\n        Ellipse({ width: 24, height: 24 })\n"));
        assert!(at(&code, "'#FFFFFF'") < at(&code, ARK_GRADIENT) && half < content, "{code}");
        assert!(content < rect && rect < ellipse, "{code}");
        assert!(code.contains("            .position({ x: 10, y: 20 })\n"), "{code}");
        assert!(code.contains("            .position({ x: 50, y: 60 })\n"), "{code}");
        assert!(code.ends_with("    }\n        .width(200)\n        .height(120)\n}\n    .width(200)\n    .height(120)\n"), "{code}");
        // A group stacks its fills under its children the same way.
        let g = id_of(&s.execute("object.group", &json!({"ids": [a, b]})).unwrap()["id"]).unwrap();
        s.doc_mut().unwrap().get_mut(g).unwrap().fills = three_fills();
        let code = code_for(s.doc().unwrap(), g, CodeLang::ArkUi);
        assert!(code.starts_with("Stack() {\n    Column()\n"), "{code}");
        assert_eq!(code.matches("\n    Column()\n").count(), 3, "{code}");
        let content = at(&code, "\n    Stack({ alignContent: Alignment.TopStart }) {\n");
        assert!(at(&code, "'#80000000'") < content && content < at(&code, "Ellipse({ width: 24, height: 24 })"), "{code}");
        assert_eq!(code.matches(".position({").count(), 2, "{code}");
    }

    #[test]
    fn arkui_fill_stacks_keep_every_nested_layer() {
        // Fourteen nested frames: the fill Stacks around them cost none of the depth limit.
        let mut s = Session::new();
        let nest = |s: &mut Session, fills: fn() -> Vec<figcraft_color::Paint>| {
            let root = fill_layer(s, "frame", 120.0, fills());
            let mut parent = root;
            for i in 0..14 {
                parent = id_of(
                    &s.execute("frame.create", &json!({"x": 1, "y": 1, "width": 40, "height": 40, "parent": parent, "name": format!("level {i}")}))
                        .unwrap()["id"],
                )
                .unwrap();
                s.doc_mut().unwrap().get_mut(parent).unwrap().fills = fills();
            }
            root
        };
        let one = nest(&mut s, || vec![figcraft_color::Paint::solid(Color::WHITE)]);
        let many = nest(&mut s, three_fills);
        let doc = s.doc().unwrap();
        let (one, many) = (code_for(doc, one, CodeLang::ArkUi), code_for(doc, many, CodeLang::ArkUi));
        let cut = |code: &str| code.lines().map(str::trim).find(|l| l.starts_with("// level")).map(str::to_string);
        assert!(cut(&one).is_some(), "{one}");
        assert_eq!(cut(&many), cut(&one), "{many}");
        let containers = |code: &str| code.matches("Stack({ alignContent: Alignment.TopStart })").count();
        assert_eq!(containers(&many), containers(&one), "{many}");
    }

    #[test]
    fn arkui_writes_a_lone_gradient_as_a_gradient() {
        use figcraft_color::GradientKind;
        let mut s = Session::new();
        let mut g = fade(GradientKind::Linear);
        g.stops[0].color = Color::WHITE;
        let f = one_gradient(&mut s, g.clone());
        let code = code_for(s.doc().unwrap(), f, CodeLang::ArkUi);
        // On the layer itself: no fill boxes, and no first-stop colour.
        assert_eq!(
            code,
            "Stack({ alignContent: Alignment.TopStart }) {\n}\n    .width(200)\n    .height(120)\n    .linearGradient({ angle: 180, colors: [['#FFFFFF', 0], ['#00000000', 1]] })\n"
        );
        let r = fill_layer(&mut s, "rectangle", 120.0, vec![figcraft_color::Paint::gradient(g.clone())]);
        let code = code_for(s.doc().unwrap(), r, CodeLang::ArkUi);
        assert!(code.starts_with("Column()\n    .linearGradient({ angle: 180,"), "{code}");
        // An ellipse can't fill its shape with a gradient: a box clipped to the ellipse carries it.
        let e = fill_layer(&mut s, "ellipse", 120.0, vec![figcraft_color::Paint::gradient(g)]);
        let code = code_for(s.doc().unwrap(), e, CodeLang::ArkUi);
        assert!(code.starts_with("Stack() {\n    Column()\n        .width(200)\n        .height(120)\n        .linearGradient("), "{code}");
        assert!(code.contains(".clip(new Ellipse({ width: 200, height: 120 }))"), "{code}");
        assert!(!code.contains(".fill("), "{code}");
        // Radial and angular gradients sit at their start handle, in vp from the top left.
        let radial = one_gradient(&mut s, fade(GradientKind::Radial));
        let code = code_for(s.doc().unwrap(), radial, CodeLang::ArkUi);
        assert!(code.contains(".radialGradient({ center: [100, 60], radius: 60, colors: [['#000000', 0], ['#00000000', 1]] })"), "{code}");
        let angular = one_gradient(&mut s, fade(GradientKind::Angular));
        let code = code_for(s.doc().unwrap(), angular, CodeLang::ArkUi);
        assert!(code.contains(".sweepGradient({ center: [100, 60], start: 0, end: 360, rotation: 90, colors: ["), "{code}");
        // A gradient running to the right is a 90 degree one.
        g = fade(GradientKind::Linear);
        (g.from, g.to) = ((0.0, 0.5), (1.0, 0.5));
        let right = one_gradient(&mut s, g);
        assert!(code_for(s.doc().unwrap(), right, CodeLang::ArkUi).contains(".linearGradient({ angle: 90, "));
    }

    #[test]
    fn arkui_one_solid_fill_is_unchanged() {
        let mut s = Session::new();
        let fills = || vec![figcraft_color::Paint::solid(Color::WHITE)];
        let f = fill_layer(&mut s, "frame", 100.0, fills());
        let r = fill_layer(&mut s, "rectangle", 100.0, fills());
        let e = fill_layer(&mut s, "ellipse", 100.0, fills());
        let doc = s.doc().unwrap();
        assert_eq!(
            code_for(doc, f, CodeLang::ArkUi),
            "Stack({ alignContent: Alignment.TopStart }) {\n}\n    .width(200)\n    .height(100)\n    .backgroundColor('#FFFFFF')\n"
        );
        assert_eq!(
            code_for(doc, r, CodeLang::ArkUi),
            "Column()\n    .backgroundColor('#FFFFFF')\n    .borderRadius(8)\n    .width(200)\n    .height(100)\n"
        );
        assert_eq!(code_for(doc, e, CodeLang::ArkUi), "Ellipse({ width: 200, height: 100 })\n    .fill('#FFFFFF')\n");
    }

    /// A radius of half the shorter side makes a pill, and a circle fits the shorter side: neither
    /// is the ellipse of a box whose sides differ.
    #[test]
    fn an_ellipse_wider_than_tall_is_no_pill_or_circle_in_code() {
        let mut s = Session::new();
        let oval = fill_layer(&mut s, "ellipse", 100.0, vec![figcraft_color::Paint::solid(Color::WHITE)]);
        let circle = fill_layer(&mut s, "ellipse", 200.0, vec![figcraft_color::Paint::solid(Color::WHITE)]);
        let doc = s.doc().unwrap();
        for (lang, round, elliptical) in [
            (CodeLang::Tailwind, "rounded-full", "rounded-[50%]"),
            (CodeLang::Compose, "CircleShape", "addOval("),
            (CodeLang::Flutter, "BoxShape.circle", "OvalBorder("),
        ] {
            let code = code_for(doc, oval, lang);
            assert!(!code.contains(round) && code.contains(elliptical), "{code}");
        }
        assert!(code_for(doc, circle, CodeLang::Compose).contains("CircleShape"));
    }

    /// The row sets the width of an ellipse that fills it: its shape follows that box, not the
    /// design's size, and keeps its stroke.
    #[test]
    fn an_ellipse_that_fills_a_row_stays_an_ellipse_in_code() {
        let mut s = Session::new();
        let row = id_of(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 300, "height": 100})).unwrap()["id"]).unwrap();
        let kids = [(200, 100), (100, 100)].map(|(width, height)| {
            let at = json!({"x": 0, "y": 0, "width": width, "height": height, "parent": row});
            id_of(&s.execute("shape.ellipse", &at).unwrap()["id"]).unwrap()
        });
        s.execute("node.set", &json!({"id": row, "props": {"layoutMode": "HORIZONTAL"}})).unwrap();
        for id in kids {
            let props = json!({"layoutSizingHorizontal": "FILL", "fills": ["#FFFFFF"], "strokes": ["#000000"], "strokeWeight": 3});
            s.execute("node.set", &json!({"id": id, "props": props})).unwrap();
        }
        let code = code_for(s.doc().unwrap(), row, CodeLang::Flutter);
        assert_eq!(code.matches("Expanded(").count(), 2, "{code}");
        assert_eq!(code.matches("shape: OvalBorder(side: BorderSide(color: Color(0xFF000000), width: 3))").count(), 2, "{code}");
        assert!(!code.contains("Radius") && !code.contains("BoxShape") && !code.contains("border: "), "{code}");
        let compose = code_for(s.doc().unwrap(), row, CodeLang::Compose);
        assert!(compose.contains("addOval(") && !compose.contains("CircleShape"), "{compose}");
    }

    /// An `OvalBorder` with a side clips its decoration's image to the line's inner edge, so a photo
    /// under a see-through line is painted by a borderless oval of its own.
    #[test]
    fn an_ellipse_keeps_its_photo_under_a_see_through_stroke() {
        let mut s = Session::new();
        let (id, _) = photo_under_overlay(&mut s, "ellipse", figcraft_color::ImageScaleMode::Fill);
        for opacity in [0.5, 1.0] {
            let n = s.doc_mut().unwrap().node_mut(id).unwrap();
            n.fills.truncate(2);
            let mut line = figcraft_color::Paint::solid(Color::BLACK);
            line.opacity = opacity;
            n.strokes = vec![line];
            n.stroke.weight = 8.0;
            let code = code_for(s.doc().unwrap(), id, CodeLang::Flutter);
            let (photo, line) = (at(&code, "DecorationImage("), at(&code, "OvalBorder(side: "));
            let between = &code[photo..line];
            assert_eq!(between.contains("ShapeDecoration("), opacity < 1.0, "{code}");
            assert_eq!(code.matches("OvalBorder(side: ").count(), 1, "{code}");
        }
    }

    #[test]
    fn one_solid_fill_is_unchanged_in_native_code() {
        let mut hidden = figcraft_color::Paint::solid(Color::BLACK);
        hidden.visible = false;
        let mut s = Session::new();
        for fills in [vec![figcraft_color::Paint::solid(Color::WHITE)], vec![figcraft_color::Paint::solid(Color::WHITE), hidden]] {
            let f = fill_layer(&mut s, "frame", 100.0, fills);
            let doc = s.doc().unwrap();
            let sw = code_for(doc, f, CodeLang::SwiftUi);
            let backgrounds: Vec<&str> = sw.lines().map(str::trim).filter(|l| l.starts_with(".background(")).collect();
            assert_eq!(backgrounds, [format!(".background({SWIFT_WHITE})")], "{sw}");
            assert!(!sw.contains("Gradient"), "{sw}");
            let kt = code_for(doc, f, CodeLang::Compose);
            assert!(kt.contains("Modifier.size(200.dp, 100.dp).background(Color(0xFFFFFFFF), RectangleShape))"), "{kt}");
            assert!(!kt.contains("Brush"), "{kt}");
            let dart = code_for(doc, f, CodeLang::Flutter);
            assert!(
                dart.starts_with("Container(\n  width: 200,\n  height: 100,\n  decoration: BoxDecoration(\n    color: Color(0xFFFFFFFF),\n  ),\n)"),
                "{dart}"
            );
            assert!(!dart.contains("DecoratedBox"), "{dart}");
            assert!(code_for(doc, f, CodeLang::ArkUi).contains(".backgroundColor('#FFFFFF')"));
        }
    }

    /// White, a photo, then 50% black (bottom to top) on a layer of `kind`, and the name the photo's
    /// file goes by in the asset handoff.
    fn photo_under_overlay(s: &mut Session, kind: &str, mode: figcraft_color::ImageScaleMode) -> (NodeId, String) {
        let bytes = b"\x89PNG\r\n\x1a\nphoto".to_vec();
        let hash = figcraft_format::image_hash(&bytes);
        let data = figcraft_doc::ImageData::new(std::sync::Arc::new(bytes), 4, 3);
        s.doc_mut().unwrap().images.insert(hash.clone(), data);
        let mut overlay = figcraft_color::Paint::solid(Color::BLACK);
        overlay.opacity = 0.5;
        let fills = vec![figcraft_color::Paint::solid(Color::WHITE), figcraft_color::Paint::image(hash.clone(), mode), overlay];
        (fill_layer(s, kind, 120.0, fills), crate::asset_handoff::file_stem(&hash).to_string())
    }

    /// Where `needle` first appears in `code`, failing when it doesn't.
    fn at(code: &str, needle: &str) -> usize {
        code.find(needle).unwrap_or_else(|| panic!("no {needle} in:\n{code}"))
    }

    #[test]
    fn native_code_keeps_an_image_fill_between_the_fills_around_it() {
        use figcraft_color::ImageScaleMode;
        let mut s = Session::new();
        for kind in ["frame", "rectangle"] {
            let (id, stem) = photo_under_overlay(&mut s, kind, ImageScaleMode::Fill);
            let doc = s.doc().unwrap();
            // SwiftUI writes backgrounds top first and overlays bottom first.
            let sw = code_for(doc, id, CodeLang::SwiftUi);
            let (white, photo, half) = (at(&sw, SWIFT_WHITE), at(&sw, &format!("Image(\"{stem}\").resizable().scaledToFill()")), at(&sw, SWIFT_HALF));
            if kind == "frame" {
                assert!(half < photo && photo < white, "{sw}");
            } else {
                assert!(white < photo && photo < half, "{sw}");
            }
            assert!(sw.contains(".clip"), "the photo is clipped to the layer: {sw}");
            // Compose and Flutter paint bottom first.
            let kt = code_for(doc, id, CodeLang::Compose);
            let photo = at(&kt, &format!("painterResource(R.drawable.image_{stem}), contentScale = ContentScale.Crop"));
            assert!(at(&kt, "Color(0xFFFFFFFF)") < photo && photo < at(&kt, "Color(0x80000000)"), "{kt}");
            let dart = code_for(doc, id, CodeLang::Flutter);
            let photo = at(&dart, &format!("image: DecorationImage(image: AssetImage(\"{stem}.png\"), fit: BoxFit.cover)"));
            assert!(at(&dart, "color: Color(0xFFFFFFFF)") < photo && photo < at(&dart, "color: Color(0x80000000)"), "{dart}");
        }
    }

    #[test]
    fn native_image_fills_follow_their_scale_mode_and_opacity() {
        use figcraft_color::ImageScaleMode;
        let mut s = Session::new();
        let (fit, stem) = photo_under_overlay(&mut s, "frame", ImageScaleMode::Fit);
        let (tile, _) = photo_under_overlay(&mut s, "frame", ImageScaleMode::Tile);
        s.doc_mut().unwrap().get_mut(tile).unwrap().fills[1].opacity = 0.25;
        let doc = s.doc().unwrap();
        assert!(code_for(doc, fit, CodeLang::SwiftUi).contains(".scaledToFit()"));
        assert!(code_for(doc, fit, CodeLang::Compose).contains("ContentScale.Fit"));
        assert!(code_for(doc, fit, CodeLang::Flutter).contains("BoxFit.contain"));
        let sw = code_for(doc, tile, CodeLang::SwiftUi);
        assert!(sw.contains(&format!("Image(\"{stem}\").resizable(resizingMode: .tile).opacity(0.25)")), "{sw}");
        let kt = code_for(doc, tile, CodeLang::Compose);
        assert!(kt.contains("TileMode.Repeated") && kt.contains("alpha = 0.25f"), "{kt}");
        let dart = code_for(doc, tile, CodeLang::Flutter);
        assert!(dart.contains("repeat: ImageRepeat.repeat, opacity: 0.25"), "{dart}");
    }

    #[test]
    fn native_tiled_image_fills_keep_their_tile_scale() {
        use figcraft_color::{ImageScaleMode, PaintKind};
        let mut s = Session::new();
        let (tile, stem) = photo_under_overlay(&mut s, "frame", ImageScaleMode::Tile);
        // 121 high, which the 2 x 1.5 tiles don't divide, so a tiling from the centre would be shifted.
        let n = s.doc_mut().unwrap().get_mut(tile).unwrap();
        n.height = 121.0;
        if let PaintKind::Image(img) = &mut n.fills[1].kind {
            img.scale = 0.5;
        }
        let doc = s.doc().unwrap();
        // Tiles twice the 200 x 121 box at their own size, then shrinks the tiling into it.
        let sw = code_for(doc, tile, CodeLang::SwiftUi);
        let tiled = format!(
            "Image(\"{stem}\").resizable(resizingMode: .tile).frame(width: 400, height: 242).scaleEffect(0.5, anchor: .topLeading).frame(width: 200, height: 121, alignment: .topLeading)"
        );
        assert!(sw.contains(&tiled), "{sw}");
        let kt = code_for(doc, tile, CodeLang::Compose);
        assert!(kt.contains("TileMode.Repeated).apply { setLocalMatrix(android.graphics.Matrix().apply { setScale(0.5f, 0.5f) }) })"), "{kt}");
        let dart = code_for(doc, tile, CodeLang::Flutter);
        assert!(dart.contains("fit: BoxFit.none, alignment: Alignment.topLeft, repeat: ImageRepeat.repeat, scale: 2)"), "{dart}");
    }

    #[test]
    fn native_cropped_image_fills_show_the_cropped_part() {
        use figcraft_color::{ImagePaint, ImageScaleMode, PaintKind};
        let mut s = Session::new();
        let (id, stem) = photo_under_overlay(&mut s, "frame", ImageScaleMode::Crop);
        let set_crop = |s: &mut Session, crop| {
            if let PaintKind::Image(img) = &mut s.doc_mut().unwrap().get_mut(id).unwrap().fills[1].kind {
                img.crop = crop;
            }
        };
        // Without a crop rectangle the image covers the box, as before.
        let doc = s.doc().unwrap();
        assert!(code_for(doc, id, CodeLang::SwiftUi).contains(".resizable().scaledToFill()"));
        assert!(code_for(doc, id, CodeLang::Compose).contains("contentScale = ContentScale.Crop"));
        assert!(code_for(doc, id, CodeLang::Flutter).contains("fit: BoxFit.cover)"));
        // The 4 x 3 picture at 400 x 300, 100 left of and 60 above the 200 x 120 box.
        set_crop(&mut s, Some(ImagePaint::crop_from_rect(-0.5, -0.5, 1.5, 2.0)));
        let doc = s.doc().unwrap();
        let sw = code_for(doc, id, CodeLang::SwiftUi);
        let cropped = format!(
            "Image(\"{stem}\").resizable().frame(width: 400, height: 300).offset(x: -100, y: -60).frame(width: 200, height: 120, alignment: .topLeading)"
        );
        assert!(sw.contains(&cropped) && sw.contains(".clipped()"), "{sw}");
        let kt = code_for(doc, id, CodeLang::Compose);
        let drawn = format!(
            ".clip(RectangleShape).then(painterResource(R.drawable.image_{stem}).let {{ p -> Modifier.drawBehind {{ translate(-100.dp.toPx(), -60.dp.toPx()) {{ with(p) {{ draw(Size(400.dp.toPx(), 300.dp.toPx())) }} }} }} }})"
        );
        assert!(kt.contains(&drawn), "{kt}");
        let dart = code_for(doc, id, CodeLang::Flutter);
        let placed =
            format!("image: DecorationImage(image: AssetImage(\"{stem}.png\"), fit: BoxFit.none, alignment: Alignment(0, -0.333333), scale: 0.01)");
        assert!(dart.contains(&placed) && !dart.contains("crop left out"), "{dart}");
        // A crop that stretches the picture is beyond a DecorationImage: Flutter says it covers instead.
        set_crop(&mut s, Some(ImagePaint::crop_from_rect(0.0, 0.0, 1.0, 1.0)));
        let dart = code_for(s.doc().unwrap(), id, CodeLang::Flutter);
        assert!(dart.contains("// image crop left out") && dart.contains("fit: BoxFit.cover)"), "{dart}");
        // A smaller picture inside the box, the rest of the box left empty: 100 x 75 at (50, 0).
        set_crop(&mut s, Some(ImagePaint::crop_from_rect(0.25, 0.0, 0.75, 0.625)));
        let dart = code_for(s.doc().unwrap(), id, CodeLang::Flutter);
        assert!(dart.contains("fit: BoxFit.none, alignment: Alignment(0, -1), scale: 0.04)") && !dart.contains("crop left out"), "{dart}");
        // Moved half out of the box, 100 x 75 at (150, 0): an alignment past 1 would paint it past
        // the layer's edge, unclipped, so Flutter says it covers instead.
        set_crop(&mut s, Some(ImagePaint::crop_from_rect(0.75, 0.0, 1.25, 0.625)));
        let dart = code_for(s.doc().unwrap(), id, CodeLang::Flutter);
        assert!(dart.contains("// image crop left out") && dart.contains("fit: BoxFit.cover)") && !dart.contains("Alignment(2"), "{dart}");
        // As wide as the box but moved 50 right: every alignment puts it at the left edge, so Flutter
        // says it covers instead.
        set_crop(&mut s, Some(ImagePaint::crop_from_rect(0.25, 0.0, 1.25, 1.25)));
        let doc = s.doc().unwrap();
        let dart = code_for(doc, id, CodeLang::Flutter);
        assert!(dart.contains("// image crop left out") && dart.contains("fit: BoxFit.cover)"), "{dart}");
        assert!(code_for(doc, id, CodeLang::SwiftUi).contains(".frame(width: 200, height: 150).offset(x: 50, y: 0)"));
    }

    /// A text layer "Hi" with exactly `fills`.
    fn text_with(s: &mut Session, fills: Vec<figcraft_color::Paint>) -> NodeId {
        let t = id_of(&s.execute("text.create", &json!({"text": "Hi", "x": 0, "y": 0})).unwrap()["id"]).unwrap();
        s.doc_mut().unwrap().get_mut(t).unwrap().fills = fills;
        t
    }

    /// White under a 20% linear fade of black, bottom to top.
    fn white_under_fade() -> Vec<figcraft_color::Paint> {
        let mut fills = three_fills();
        fills.truncate(2);
        fills
    }

    #[test]
    fn native_code_keeps_every_fill_of_a_text() {
        let mut s = Session::new();
        let t = text_with(&mut s, white_under_fade());
        let doc = s.doc().unwrap();
        let (w, h) = doc.node(t).map(|n| (num(n.width), num(n.height))).unwrap();
        // SwiftUI colours the text with the bottom fill and lays the gradient, masked by the text, over it.
        let sw = code_for(doc, t, CodeLang::SwiftUi);
        let font = ".font(.custom(";
        let mods: Vec<&str> = sw.lines().map(str::trim).filter(|l| l.starts_with('.')).collect();
        assert_eq!(mods.len(), 3, "{sw}");
        assert!(mods[0].starts_with(font), "{sw}");
        assert_eq!(mods[1], format!(".foregroundStyle({SWIFT_WHITE})"), "{sw}");
        assert_eq!(mods[2], format!(".overlay({SWIFT_GRADIENT}.mask(Text(\"Hi\"){}))", mods[0]), "{sw}");
        assert!(!sw.contains(".foregroundColor("), "{sw}");
        // Compose stacks the same text in a Box, bottom first, the gradient as a brush in the
        // inherited style, and reads out only the bottom copy.
        let kt = code_for(doc, t, CodeLang::Compose);
        assert!(kt.starts_with("Box {\n    Text(\n        text = \"Hi\",\n"), "{kt}");
        assert_eq!(kt.matches("Text(").count(), 2, "{kt}");
        assert!(!kt.contains("TextStyle("), "no fresh style that drops the inherited typography: {kt}");
        let semantics = "modifier = Modifier.clearAndSetSemantics {},";
        assert_eq!(kt.matches(semantics).count(), 1, "{kt}");
        // Apart from their paint and semantics, both copies are the same text.
        let copies: Vec<Vec<&str>> = kt
            .split("    Text(\n")
            .skip(1)
            .map(|c| c.lines().map(str::trim).filter(|l| !l.starts_with("color =") && !l.starts_with("style =") && *l != semantics).collect())
            .collect();
        assert_eq!(copies.len(), 2, "{kt}");
        assert_eq!(copies[0][..4], copies[1][..4], "{kt}");
        let brush = "style = LocalTextStyle.current.copy(brush = Brush.linearGradient(0f to Color(0x33000000), 1f to Color(0x00000000), start = Offset(0f, 0f), end = Offset(0f, Float.POSITIVE_INFINITY))),";
        assert!(at(&kt, "color = Color(0xFFFFFFFF),") < at(&kt, semantics) && at(&kt, semantics) < at(&kt, brush), "{kt}");
        assert!(kt.ends_with("    )\n}\n"), "{kt}");
        // Flutter stacks the same text, bottom first, the gradient as a foreground shader over the
        // layer's box, and leaves the copy above the bottom out of the semantics tree.
        let dart = code_for(doc, t, CodeLang::Flutter);
        assert!(dart.starts_with("Stack(\n  children: [\n    Text(\n      \"Hi\",\n"), "{dart}");
        assert_eq!(dart.matches("Text(").count(), 2, "{dart}");
        let shader = format!(
            "foreground: Paint()..shader = LinearGradient(begin: Alignment(0, -1), end: Alignment(0, 1), colors: [Color(0x33000000), Color(0x00000000)], stops: [0, 1]).createShader(Rect.fromLTWH(0, 0, {w}, {h})),"
        );
        assert_eq!(dart.matches("ExcludeSemantics(").count(), 1, "{dart}");
        let quiet = at(&dart, "    ExcludeSemantics(\n      child: Text(\n        \"Hi\",\n");
        assert!(at(&dart, "color: Color(0xFFFFFFFF),") < quiet && quiet < at(&dart, &shader), "{dart}");
        assert!(dart.ends_with("      ),\n    ),\n  ],\n)"), "{dart}");
    }

    #[test]
    fn native_code_writes_a_lone_text_gradient_as_a_gradient() {
        let mut s = Session::new();
        let t = text_with(&mut s, three_fills().into_iter().skip(1).take(1).collect());
        let doc = s.doc().unwrap();
        let sw = code_for(doc, t, CodeLang::SwiftUi);
        assert!(sw.contains(&format!(".foregroundStyle({SWIFT_GRADIENT})")), "{sw}");
        assert!(!sw.contains(".overlay(") && !sw.contains(".foregroundColor("), "{sw}");
        let kt = code_for(doc, t, CodeLang::Compose);
        assert!(kt.starts_with("Text(\n") && kt.contains("    style = LocalTextStyle.current.copy(brush = Brush.linearGradient("), "{kt}");
        assert!(!kt.contains("Box") && !kt.contains("color =") && !kt.contains("Semantics"), "{kt}");
        let dart = code_for(doc, t, CodeLang::Flutter);
        assert!(dart.starts_with("Text(\n") && dart.contains("foreground: Paint()..shader = LinearGradient("), "{dart}");
        assert!(!dart.contains("Stack") && !dart.contains("color:") && !dart.contains("Semantics"), "{dart}");
    }

    #[test]
    fn native_code_for_a_text_with_one_solid_fill_is_unchanged() {
        let mut hidden = figcraft_color::Paint::solid(Color::BLACK);
        hidden.visible = false;
        let mut s = Session::new();
        for fills in [vec![figcraft_color::Paint::solid(Color::WHITE)], vec![figcraft_color::Paint::solid(Color::WHITE), hidden]] {
            let t = text_with(&mut s, fills);
            let doc = s.doc().unwrap();
            let sw = code_for(doc, t, CodeLang::SwiftUi);
            assert!(sw.contains(&format!("\n    .foregroundColor({SWIFT_WHITE})\n")), "{sw}");
            assert!(!sw.contains(".foregroundStyle(") && !sw.contains(".overlay("), "{sw}");
            let kt = code_for(doc, t, CodeLang::Compose);
            assert!(kt.starts_with("Text(\n    text = \"Hi\",\n") && kt.contains("    color = Color(0xFFFFFFFF),\n)\n"), "{kt}");
            assert!(!kt.contains("Box") && !kt.contains("Brush"), "{kt}");
            let dart = code_for(doc, t, CodeLang::Flutter);
            assert!(dart.starts_with("Text(\n  \"Hi\",\n") && dart.contains("    color: Color(0xFFFFFFFF),\n"), "{dart}");
            assert!(!dart.contains("Stack") && !dart.contains("foreground:"), "{dart}");
        }
    }

    #[test]
    fn native_code_says_a_pattern_fill_is_left_out() {
        let mut s = Session::new();
        let f = fill_layer(&mut s, "frame", 120.0, vec![figcraft_color::Paint::solid(Color::WHITE), figcraft_color::Paint::pattern(1)]);
        let doc = s.doc().unwrap();
        for lang in [CodeLang::SwiftUi, CodeLang::Compose, CodeLang::Flutter] {
            let code = code_for(doc, f, lang);
            assert_eq!(code.matches("// pattern fill left out").count(), 1, "{code}");
            assert!(code.contains("FFFFFF") || code.contains("red: 1"), "the other fill stays: {code}");
        }
    }
}
