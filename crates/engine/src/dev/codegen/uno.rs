//! Uno Platform C# Markup: a layer and its subtree as a fluent C# expression tree of WinUI
//! elements (`Uno.Extensions.Markup`), inside a small `UserControl` class. Lengths are fixed and
//! children sit at their offsets in a `Canvas`, as in the Flutter target before its auto layout
//! code. Whatever has no counterpart is left as a `// not mapped: …` comment in the chain.
//! Instances below the root are constructor calls; in component code (see
//! [`crate::component_codegen`]) the layers bound to a property read the constructor's parameter.

use std::cell::RefCell;
use std::collections::BTreeSet;

use figcraft_color::{BlendMode, Color, ImageScaleMode, PaintKind};
use figcraft_doc::{
    AutoLayout, CellAlign, ContentAlign, CrossAlign, Document, EffectKind, HConstraint, LayoutMode, LetterSpacing, LineHeight, MainAlign, Node,
    NodeId, NodeKind, Sizing, StrokeAlign, TextAlignH, TextAlignV, TextAutoResize, TextCase, TextData, TextDecoration, TextStyle, VConstraint,
};

use super::swift::one_line;
use super::{CodeLang, Ctx, MAX_CHILDREN, first_fill, num, stroke_color};

/// Longest string literal written (characters); the rest is cut.
pub(crate) const MAX_LITERAL: usize = 10_000;
/// Longest layer name written into a comment (characters).
const MAX_COMMENT: usize = 80;
/// Longest identifier or asset name written (characters).
const MAX_IDENT: usize = 40;
/// Most style runs of one text written as `Run`s.
const MAX_RUNS: usize = 200;
/// Where the app keeps the images and vectors the code refers to.
const ASSETS: &str = "ms-appx:///Assets";

/// C# indents by four spaces.
pub(crate) fn uno_indent(depth: usize) -> String {
    "    ".repeat(depth)
}

/// A C# string literal: `"` and `\` escaped, control and line separator characters as escapes,
/// never an interpolated string. Cut at [`MAX_LITERAL`] characters.
pub(crate) fn cs_literal(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars().take(MAX_LITERAL) {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            // Other control characters and the line and paragraph separators end a C# line.
            c if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') => out.push_str(&format!("\\u{:04X}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// C# reserved words, which an identifier may not be (all lowercase, so only camelCase meets them).
const CS_KEYWORDS: &[&str] = &[
    "abstract",
    "as",
    "base",
    "bool",
    "break",
    "byte",
    "case",
    "catch",
    "char",
    "checked",
    "class",
    "const",
    "continue",
    "decimal",
    "default",
    "delegate",
    "do",
    "double",
    "else",
    "enum",
    "event",
    "explicit",
    "extern",
    "false",
    "finally",
    "fixed",
    "float",
    "for",
    "foreach",
    "goto",
    "if",
    "implicit",
    "in",
    "int",
    "interface",
    "internal",
    "is",
    "lock",
    "long",
    "namespace",
    "new",
    "null",
    "object",
    "operator",
    "out",
    "override",
    "params",
    "private",
    "protected",
    "public",
    "readonly",
    "ref",
    "return",
    "sbyte",
    "sealed",
    "short",
    "sizeof",
    "stackalloc",
    "static",
    "string",
    "struct",
    "switch",
    "this",
    "throw",
    "true",
    "try",
    "typeof",
    "uint",
    "ulong",
    "unchecked",
    "unsafe",
    "ushort",
    "using",
    "virtual",
    "void",
    "volatile",
    "while",
];

/// The ASCII alphanumeric words of `name` after transliteration (so non-Latin names stay
/// readable), kept whole up to [`MAX_IDENT`] characters; the first word is kept even when it alone
/// is too long (the caller cuts it).
fn ascii_words(name: &str) -> Vec<String> {
    let mut kept: Vec<String> = Vec::new();
    let mut len = 0;
    for w in deunicode::deunicode(name).split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()) {
        if !kept.is_empty() && len + w.len() > MAX_IDENT {
            break;
        }
        len += w.len();
        kept.push(w.to_string());
    }
    kept
}

/// A C# identifier from a layer name: words joined as PascalCase (`pascal`) or camelCase, cut at
/// [`MAX_IDENT`] characters on a word boundary. A name left with nothing takes `kind`; a leading
/// digit gets a `_` prefix and a reserved word a `_` suffix (never `@`).
pub(crate) fn cs_ident(name: &str, pascal: bool, kind: &str) -> String {
    let mut out = String::new();
    for (i, w) in ascii_words(name).iter().enumerate() {
        let mut cs = w.chars();
        let Some(first) = cs.next() else { continue };
        // The first letter of each word is upper-case (the first word of camelCase lower-case);
        // the rest keeps its case, so `mainCard` stays recognisable.
        if i == 0 && !pascal {
            out.extend(first.to_lowercase());
        } else {
            out.extend(first.to_uppercase());
        }
        out.push_str(cs.as_str());
    }
    let mut out: String = out.chars().take(MAX_IDENT).collect();
    if out.is_empty() {
        let k: String = kind.chars().filter(char::is_ascii_alphanumeric).collect();
        let mut cs = k.chars();
        out = match cs.next() {
            Some(f) if pascal => f.to_uppercase().chain(cs).collect(),
            Some(f) => f.to_lowercase().chain(cs).collect(),
            None => "Layer".into(),
        };
    }
    if out.starts_with(|c: char| c.is_ascii_digit()) {
        out.insert(0, '_');
    }
    if CS_KEYWORDS.contains(&out.as_str()) {
        out.push('_');
    }
    out
}

/// Whether `s` is a dotted C# name (`Acme.Ui.Card`): each part an identifier, none a keyword.
pub(crate) fn cs_qualified(s: &str) -> bool {
    s.split('.').all(|part| {
        let mut cs = part.chars();
        cs.next().is_some_and(|f| f.is_ascii_alphabetic() || f == '_')
            && cs.all(|c| c.is_ascii_alphanumeric() || c == '_')
            && !CS_KEYWORDS.contains(&part)
    })
}

/// A parameter name in C#: a camelCase identifier that is a C# keyword is written verbatim
/// (`@event`), so the name a call passes stays the property's.
pub(crate) fn cs_param(ident: &str) -> String {
    if CS_KEYWORDS.contains(&ident) { format!("@{ident}") } else { ident.to_string() }
}

/// `base` made unique among `used` (C# names are case-sensitive): `Card`, `Card2`, `Card3`, ….
pub(crate) fn cs_unique(base: &str, used: &mut BTreeSet<String>) -> String {
    let name = (1usize..)
        .map(|k| if k == 1 { base.to_string() } else { format!("{base}{k}") })
        .find(|n| !used.contains(n))
        .unwrap_or_else(|| base.to_string());
    used.insert(name.clone());
    name
}

/// The file name (without extension) of the image or vector asset of a layer: lowercase
/// `[a-z0-9_]`, starting with a letter, at most [`MAX_IDENT`] characters, unique among `used`
/// (`logo`, `logo_2`, `logo_3`, …). A name left with nothing takes `kind`.
pub(crate) fn asset_name(name: &str, kind: &str, used: &mut BTreeSet<String>) -> String {
    let mut base = ascii_words(name).iter().map(|w| w.to_ascii_lowercase()).collect::<Vec<_>>().join("_");
    base = base.chars().take(MAX_IDENT).collect();
    let base = base.trim_end_matches('_').to_string();
    let base = if base.is_empty() {
        let k: String = kind.to_ascii_lowercase().chars().filter(char::is_ascii_alphanumeric).collect();
        if k.is_empty() { "image".into() } else { k }
    } else {
        base
    };
    // A digit can't start the name, and Windows keeps device names (`con.png`) for itself.
    let reserved = crate::file_access::device_name(&base);
    let base = if reserved || base.starts_with(|c: char| c.is_ascii_digit()) { format!("img_{base}") } else { base };
    let name =
        (1usize..).map(|k| if k == 1 { base.clone() } else { format!("{base}_{k}") }).find(|n| !used.contains(n)).unwrap_or_else(|| base.clone());
    used.insert(name.clone());
    name
}

/// What a PNG asset the code refers to holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum UnoAssetSource {
    /// The picture of an image fill (the document's image key), for an `ImageBrush`.
    Image(String),
    /// The layer drawn as an image, for an `Image` (what a path can't draw).
    Layer,
}

/// A PNG asset the code refers to, `Assets/<name>.png`, and the layer it comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct UnoAsset {
    pub name: String,
    pub id: NodeId,
    pub source: UnoAssetSource,
}

/// The assets one code generation hands out: names unique across every tree it walks (the view,
/// component definitions and slot content), and the files they stand for.
#[derive(Default)]
struct AssetLog {
    names: BTreeSet<String>,
    assets: Vec<UnoAsset>,
}

thread_local! {
    /// Set while [`with_assets`] runs.
    static ASSET_LOG: RefCell<Option<AssetLog>> = const { RefCell::new(None) };
}

/// Puts back the log that was set before [`with_assets`], also when the generation panics.
struct RestoreLog(Option<AssetLog>);

impl Drop for RestoreLog {
    fn drop(&mut self) {
        let before = self.0.take();
        ASSET_LOG.with(|l| *l.borrow_mut() = before);
    }
}

/// Runs `f` (a code generation) and returns its result with the PNG assets its Uno code refers
/// to, in the order they were named. Their names are unique across the whole run.
pub(crate) fn with_assets<T>(f: impl FnOnce() -> T) -> (T, Vec<UnoAsset>) {
    let restore = RestoreLog(ASSET_LOG.with(|l| l.borrow_mut().replace(AssetLog::default())));
    let out = f();
    let log = ASSET_LOG.with(|l| l.borrow_mut().take()).unwrap_or_default();
    drop(restore);
    (out, log.assets)
}

/// `Color.FromArgb(0xAA, 0xRR, 0xGG, 0xBB)` (needs `using Windows.UI;`).
pub(crate) fn cs_color(c: Color) -> String {
    let [r, g, b, a] = c.to_rgba8();
    format!("Color.FromArgb(0x{a:02X}, 0x{r:02X}, 0x{g:02X}, 0x{b:02X})")
}

/// A layer name for a comment line: one line, cut.
pub(crate) fn comment_name(name: &str) -> String {
    let one = one_line(name);
    let cut: String = one.chars().take(MAX_COMMENT).collect();
    if cut.chars().count() < one.chars().count() { format!("{cut}…") } else { cut }
}

/// One element of the tree before it is written: comment lines above it, the local it is held
/// in, its constructor, the chain of property calls (a call starting with `//` is a comment
/// line) and its children. Children are added with `Children.Add(x)` or `Child = x`, never with
/// the fluent `.Children(…)` / `.Child(…)`, whose load time doubles with every level of nesting.
struct Element {
    lead: Vec<String>,
    var: String,
    ctor: String,
    calls: Vec<String>,
    /// `Child` (a single child, assigned) or `Children` (added one by one), and the children.
    adds: &'static str,
    kids: Vec<Element>,
    /// A slot's parameter and the local its loop names: the content passed in takes the place of
    /// the children, which are the default.
    slot: Option<(String, String)>,
    /// The `Canvas` over a wrapping slot's panel: content passed in that is placed on a canvas
    /// (`Canvas.Left` set) goes there instead of in the panel's lines.
    slot_overlay: Option<String>,
    /// The local this element is added to, when not its parent's (a sibling of the parent).
    into: Option<String>,
    /// Declared ahead of its siblings (another sibling adds to it), still added in its order.
    early: bool,
    /// Statements after its children (lines relative to its indent; not with a slot).
    post: Vec<String>,
}

impl Element {
    fn new(ctor: &str) -> Self {
        Element {
            lead: Vec::new(),
            var: String::new(),
            ctor: ctor.to_string(),
            calls: Vec::new(),
            adds: "Children",
            kids: Vec::new(),
            slot: None,
            slot_overlay: None,
            into: None,
            early: false,
            post: Vec::new(),
        }
    }

    fn call(&mut self, c: impl Into<String>) {
        self.calls.push(c.into());
    }

    fn note(&mut self, what: &str) {
        self.calls.push(format!("// not mapped: {what}"));
    }

    /// The constructor and the chain at `depth`, as an expression without a trailing newline.
    fn expr(&self, depth: usize) -> String {
        let (pad, inner) = (uno_indent(depth), uno_indent(depth + 1));
        let mut out = format!("{pad}{}", self.ctor);
        for c in &self.calls {
            // A call of several lines is indented relative to its first.
            out.push_str(&format!("\n{inner}{}", c.replace('\n', &format!("\n{inner}"))));
        }
        out
    }

    /// The statements for this element and its subtree at `depth`: its comment lines, the
    /// declaration of its local, then each child's statements followed by the line that adds it.
    fn write(&self, depth: usize, out: &mut String) {
        let (pad, inner) = (uno_indent(depth), uno_indent(depth + 1));
        for l in &self.lead {
            out.push_str(&format!("{pad}{l}\n"));
        }
        // A constructor of several lines (a call passing slot content) is indented as the statement.
        out.push_str(&format!("{pad}var {} = {}", self.var, self.ctor.replace('\n', &format!("\n{pad}"))));
        // The semicolon ends the last call, not a `// not mapped` comment after it.
        let last = self.calls.iter().rposition(|c| !c.starts_with("//"));
        if last.is_none() {
            out.push(';');
        }
        for (i, c) in self.calls.iter().enumerate() {
            out.push_str(&format!("\n{inner}{}", c.replace('\n', &format!("\n{inner}"))));
            if last == Some(i) {
                out.push(';');
            }
        }
        out.push('\n');
        let Some((param, item)) = &self.slot else {
            self.write_kids(depth, out);
            for l in &self.post {
                out.push_str(&format!("{pad}{l}\n"));
            }
            return;
        };
        let deeper = uno_indent(depth + 2);
        out.push_str(&format!("{pad}if ({param} is not null)\n{pad}{{\n{inner}foreach (var {item} in {param}())\n{inner}{{\n"));
        match &self.slot_overlay {
            None => out.push_str(&format!("{deeper}{}.Children.Add({item});\n", self.var)),
            Some(over) => {
                let deepest = uno_indent(depth + 3);
                out.push_str(&format!("{deeper}if ({item}.ReadLocalValue(Canvas.LeftProperty) != DependencyProperty.UnsetValue)\n{deeper}{{\n"));
                out.push_str(&format!("{deepest}{over}.Children.Add({item});\n{deeper}}}\n{deeper}else\n{deeper}{{\n"));
                out.push_str(&format!("{deepest}{}.Children.Add({item});\n{deeper}}}\n", self.var));
            }
        }
        out.push_str(&format!("{inner}}}\n{pad}}}\n"));
        if !self.kids.is_empty() {
            out.push_str(&format!("{pad}else\n{pad}{{\n"));
            self.write_kids(depth + 1, out);
            out.push_str(&format!("{pad}}}\n"));
        }
    }

    /// Each child's statements at `depth`, followed by the line that adds it.
    fn write_kids(&self, depth: usize, out: &mut String) {
        let pad = uno_indent(depth);
        for k in self.kids.iter().filter(|k| k.early) {
            k.write(depth, out);
        }
        for k in &self.kids {
            if !k.early {
                k.write(depth, out);
            }
            if let Some(into) = &k.into {
                out.push_str(&format!("{pad}{into}.Children.Add({});\n", k.var));
            } else if self.adds == "Child" {
                out.push_str(&format!("{pad}{}.Child = {};\n", self.var, k.var));
            } else {
                out.push_str(&format!("{pad}{}.Children.Add({});\n", self.var, k.var));
            }
        }
    }
}

/// Where a child sits in its parent: nowhere in particular (the root), at an offset in a
/// `Canvas`, in the flow of an `AutoLayout` (`z` is its paint order when the parent paints the first
/// child on top), over an `AutoLayout` at an offset that ignores it, or in a cell of a `Grid`.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Place {
    Flow,
    /// The layer the code is generated for: placed like `Flow`, but an auto layout frame that hugs
    /// its content keeps hugging (its size then follows the content, as FigCraft's layout does).
    Root,
    At(f64, f64),
    /// `flex`: the parent wraps, so it is a `FlexPanel` and the child takes its attached call.
    Line {
        vertical: bool,
        z: Option<usize>,
        flex: bool,
    },
    Independent {
        x: f64,
        y: f64,
        z: Option<usize>,
    },
    /// In a cell of a `Grid`: row, column, spans and the alignment in the cell.
    Cell {
        row: usize,
        column: usize,
        row_span: usize,
        column_span: usize,
        align: (CellAlign, CellAlign),
    },
    /// Over a `Grid`, across all its cells, at an offset that ignores it.
    Overlay {
        x: f64,
        y: f64,
        rows: usize,
        columns: usize,
    },
}

/// What a tree walk keeps between layers.
struct Gen<'a> {
    ctx: &'a Ctx<'a>,
    /// Asset names given out, so no two layers share a file.
    assets: BTreeSet<String>,
    /// Frames written as a `Canvas` for lack of auto layout (one warning per view says how many).
    free_frames: usize,
    /// The names of the locals given out.
    names: BTreeSet<String>,
}

/// Uno C# Markup for layer `id` and its subtree: a `UserControl` class whose content is the tree.
pub(crate) fn uno(doc: &Document, id: NodeId) -> String {
    let Some(root) = doc.node(id) else { return String::new() };
    // A view named like a WinUI type (`Button`, `Border`) would hide it in the tree below.
    let mut name = cs_ident(&root.name, true, "Layer");
    if !name.ends_with("View") {
        name.push_str("View");
    }
    let class = format!("internal sealed partial class {name} : UserControl");
    uno_class(&Ctx::new(doc, id), &root.name, "", &class, &name, &[], &[])
}

/// A C# file for the tree of `ctx.root`: the usings its code needs, `decls` (enums) in the
/// namespace, then `class` with a constructor named `ctor` taking `params`, whose body runs the
/// `prologue` lines and builds the tree. `comment` is the name above the namespace.
pub(crate) fn uno_class(ctx: &Ctx, comment: &str, decls: &str, class: &str, ctor: &str, params: &[String], prologue: &[String]) -> String {
    let Some(root) = ctx.doc.node(ctx.root) else { return String::new() };
    let mut g = Gen::new(ctx);
    let mut top = match g.layer(root, 0, Place::Root) {
        Some(e) => e,
        None => {
            let mut e = Element::new("new Border()");
            e.var = "root".into();
            e
        }
    };
    if g.free_frames > 0 {
        // One warning per view, above everything else written for the root layer.
        let (count, verb) = if g.free_frames == 1 {
            ("1 frame has".to_string(), "its children are")
        } else {
            (format!("{} frames have", g.free_frames), "children are")
        };
        top.lead.insert(0, format!("// warning: {count} no auto layout: {verb} positioned absolutely and do not adapt to size."));
    }
    // The statements sit two levels in: namespace member, constructor body.
    let mut body: String = prologue.iter().map(|l| format!("{}{l}\n", uno_indent(2))).collect();
    top.write(2, &mut body);
    body.push_str(&format!("{}Content = {};\n", uno_indent(2), top.var));
    let mut out = String::new();
    let mut usings: Vec<&str> = [
        ("using Microsoft.UI.Text;", "FontWeights."),
        ("using Windows.Foundation;", "new Rect("),
        ("using Windows.Foundation;", "new Point("),
        ("using Windows.UI;", "Color.FromArgb("),
        ("using Windows.UI.Text;", "FontStyle."),
        ("using Uno.Toolkit.UI;", "new AutoLayout("),
        ("using Uno.Toolkit.UI;", "new FlexPanel("),
        // A child of a wrapping layout passed in as slot content, without the panel itself.
        ("using Uno.Toolkit.UI;", ".FlexPanel("),
    ]
    .into_iter()
    .filter(|(_, marker)| body.contains(marker))
    .map(|(u, _)| u)
    .collect();
    // One `using` line for several of its markers (they are listed next to each other).
    usings.dedup();
    for u in &usings {
        out.push_str(u);
        out.push('\n');
    }
    if !usings.is_empty() {
        out.push('\n');
    }
    out.push_str(&format!("// {}\nnamespace MyApp;\n\n{decls}", comment_name(comment)));
    let params = params.iter().map(|p| format!("\n        {p}")).collect::<Vec<_>>().join(",");
    out.push_str(&format!("{class}\n{{\n    public {ctor}({params})\n    {{\n{body}    }}\n}}\n"));
    out
}

/// The content an instance puts in a slot, as a C# lambda the slot's parameter takes: the slot
/// layer's children placed as in it, built at `depth` and returned as a collection.
pub(crate) fn uno_slot(doc: &Document, slot: NodeId, depth: usize) -> String {
    let (pad, inner) = (uno_indent(depth), uno_indent(depth + 1));
    let Some(n) = doc.node(slot) else { return "() => []".into() };
    let ctx = Ctx { doc, root: slot, comp: None, base: 0 };
    let mut g = Gen::new(&ctx);
    let (mut body, mut vars) = (String::new(), Vec::new());
    let kids = ctx.kids(n);
    // A wrapping slot takes its content as its frame does its children: the ones that ignore the
    // layout go with a child in the lines, or (with none) are placed on a canvas, which the slot
    // puts in the canvas over its `FlexPanel`.
    if let Some(l) = n.layout.as_ref().filter(|l| l.wrap && l.mode != LayoutMode::Grid) {
        let (items, loose) = g.flex_items(l, &kids, (n.width, n.height), 0);
        for e in items.into_iter().chain(loose) {
            e.write(depth + 1, &mut body);
            vars.push(e.var);
        }
        return format!("() =>\n{pad}{{\n{body}{inner}return [{}];\n{pad}}}", vars.join(", "));
    }
    for k in kids {
        let Some(c) = doc.node(k) else { continue };
        let [_, _, _, _, x, y] = c.transform.as_coeffs();
        let place = match n.layout.as_ref() {
            Some(_) if c.child_layout.absolute => Place::Independent { x, y, z: None },
            Some(l) if l.mode == LayoutMode::Grid => Place::Flow,
            Some(l) => Place::Line { vertical: l.mode == LayoutMode::Vertical, z: None, flex: l.wrap },
            None => Place::At(x, y),
        };
        if let Some(e) = g.layer(c, 1, place) {
            e.write(depth + 1, &mut body);
            vars.push(e.var);
        }
    }
    format!("() =>\n{pad}{{\n{body}{inner}return [{}];\n{pad}}}", vars.join(", "))
}

impl<'a> Gen<'a> {
    /// A walk of `ctx`'s tree; in component code the locals never take a parameter's name.
    fn new(ctx: &'a Ctx<'a>) -> Self {
        let names = ctx.comp.map(|c| c.params.iter().map(|p| p.ident.clone()).collect()).unwrap_or_default();
        Gen { ctx, assets: BTreeSet::new(), free_frames: 0, names }
    }

    /// The name of a PNG asset for layer `n` holding `source`: unique in the view, or across the
    /// whole generation (and logged) while [`with_assets`] runs.
    fn asset_file(&mut self, n: &Node, kind: &str, source: UnoAssetSource) -> String {
        let logged = ASSET_LOG.with(|l| {
            let mut l = l.borrow_mut();
            let log = l.as_mut()?;
            let name = asset_name(&n.name, kind, &mut log.names);
            log.assets.push(UnoAsset { name: name.clone(), id: n.id, source: source.clone() });
            Some(name)
        });
        logged.unwrap_or_else(|| asset_name(&n.name, kind, &mut self.assets))
    }

    /// The parameter a layer's `field` is bound to, as C# names it.
    fn param(&self, n: &Node, field: &str) -> Option<String> {
        self.ctx.param(n, field).map(|p| cs_param(&p.ident))
    }

    /// An instance below the root as the expression that makes it: the instance swap parameter it
    /// is bound to, else a call of its component passing the values it changes (or its connected
    /// snippet). `None` for other layers.
    fn call(&self, n: &Node) -> Option<String> {
        if n.id == self.ctx.root || !matches!(n.kind, NodeKind::Instance { .. }) {
            return None;
        }
        match self.param(n, "mainComponent") {
            Some(p) => Some(p),
            None => self.ctx.call(n, CodeLang::Uno, 0).map(|(code, _)| code.trim().to_string()),
        }
    }

    /// A local name from a layer name, unique in the view (`card`, `card2`, …).
    fn fresh(&mut self, name: &str, kind: &str) -> String {
        let base = cs_ident(name, false, kind);
        cs_unique(&base, &mut self.names)
    }

    /// A layer and its subtree at `depth` (levels of nesting), placed in its parent as `at` says.
    /// `None` for a layer that draws nothing.
    fn layer(&mut self, n: &Node, depth: usize, at: Place) -> Option<Element> {
        if matches!(n.kind, NodeKind::Slice) {
            return None;
        }
        // The parent's name comes before its children's.
        let var = self.fresh(&n.name, n.kind.label());
        if self.ctx.too_deep(depth) {
            let mut e = Element::new("new Border()");
            e.lead.push(format!("// {} …", comment_name(&n.name)));
            e.var = var;
            return Some(e);
        }
        let mut e = match (&n.kind, self.call(n)) {
            // An instance takes its size from its component, so it is only placed.
            (_, Some(call)) => {
                let mut e = Element::new(&call);
                place(&mut e, n, at);
                common(&mut e, n);
                e
            }
            (NodeKind::Text(t), None) => self.text(n, t, at),
            (NodeKind::Ellipse { start, sweep, inner }, None) => self.ellipse(n, (*start, *sweep, *inner), at),
            (NodeKind::Rectangle | NodeKind::Group | NodeKind::Section { .. }, None) => self.boxed(n, depth, at),
            (k, None) if k.is_frame_like() => self.boxed(n, depth, at),
            _ => self.asset(n, at),
        };
        if n.id != self.ctx.root
            && let Some(p) = self.param(n, "visible")
        {
            e.call(format!(".Visibility({p} ? Visibility.Visible : Visibility.Collapsed)"));
        }
        e.var = var;
        // The layer's name is the last comment line above the statement that creates its outermost
        // element, below any `// warning:` line: the plugin that post-processes the code pairs
        // elements with layers by it. `// not mapped:` lines sit in the chain, below the constructor.
        e.lead.push(format!("// {}", comment_name(&n.name)));
        Some(e)
    }

    /// A frame-like layer, group or rectangle. Auto layout is an `AutoLayout` (horizontal,
    /// vertical), a `FlexPanel` (wrapping) or a `Grid` (grid mode); anything else is a `Border` holding a `Canvas` with the
    /// children at their offsets.
    fn boxed(&mut self, n: &Node, depth: usize, at: Place) -> Element {
        match n.layout.as_ref() {
            Some(l) if !matches!(n.kind, NodeKind::Rectangle) => self.auto_layout(n, l, depth, at),
            _ => self.canvas_box(n, depth, at),
        }
    }

    /// A frame with auto layout: an `AutoLayout` (or, in grid mode, a `Grid`) that takes the box
    /// (fill, border, corners) itself. A `Border` pushes its content in by its thickness, so
    /// the padding is written less the stroke weight, as FigCraft's layout ignores strokes (unless
    /// they are included). Where that would be negative the border sits behind the layout in a
    /// `Grid`, as for a frame without auto layout.
    fn auto_layout(&mut self, n: &Node, l: &AutoLayout, depth: usize, at: Place) -> Element {
        let [pt, pr, pb, pl] = l.padding;
        let weights = match (stroke_color(n), n.stroke.sides) {
            (None, _) => [0.0; 4],
            (Some(_), Some(s)) => s,
            (Some(_), None) => [n.stroke.weight; 4],
        };
        let weights = if l.strokes_included { [0.0; 4] } else { weights };
        let pad = [pt - weights[0], pr - weights[1], pb - weights[2], pl - weights[3]];
        let grid = l.mode == LayoutMode::Grid;
        let flex = l.wrap && !grid;
        // A `FlexPanel` has no border or corner radius: a `Border` behind it draws the box.
        let boxed = flex && (stroke_color(n).is_some() || n.corners.radii.iter().any(|r| *r > 0.0));
        let behind = boxed || pad.iter().any(|p| *p < 0.0);
        let mut line = Element::new(if grid {
            "new Grid()"
        } else if flex {
            "new FlexPanel()"
        } else {
            "new AutoLayout()"
        });
        line.slot = self.slot(n);
        let kids = self.ctx.kids(n);
        let vertical = l.mode == LayoutMode::Vertical;
        let mut absolute = false;
        // Grid mode: where FigCraft's own layout puts each child.
        let (cells, rows) =
            if grid { figcraft_layout::grid_place(self.ctx.doc, l, &figcraft_layout::flow_children(self.ctx.doc, n.id)) } else { (Vec::new(), 0) };
        let tracks = GridTracks::new(l, rows);
        let frame_align = (
            match l.main_align {
                MainAlign::Center => CellAlign::Center,
                MainAlign::Max => CellAlign::Max,
                _ => CellAlign::Min,
            },
            match l.cross_align {
                CrossAlign::Center => CellAlign::Center,
                CrossAlign::Max => CellAlign::Max,
                _ => CellAlign::Min,
            },
        );
        let shown = &kids[..kids.len().min(MAX_CHILDREN)];
        let overlay = if flex { self.flex_children(n, l, shown, depth, &mut line) } else { None };
        for (i, k) in shown.iter().enumerate().filter(|_| !flex) {
            let Some(c) = self.ctx.doc.node(*k) else { continue };
            // "First on top": the paint order descends, the order of the children stays.
            let z = (l.reverse_z && !grid).then_some(kids.len() - i);
            let place = if c.child_layout.absolute {
                absolute = true;
                let [_, _, _, _, x, y] = c.transform.as_coeffs();
                if grid {
                    // Against the grid's padded box, the offsets are the frame's less the padding.
                    Place::Overlay {
                        x: x - if behind { pl } else { pad[3] },
                        y: y - if behind { pt } else { pad[0] },
                        rows: tracks.rows,
                        columns: tracks.columns,
                    }
                } else {
                    Place::Independent { x, y, z }
                }
            } else if grid {
                match cells.iter().find(|cell| cell.id == *k) {
                    Some(cell) => {
                        let (cl, cr) = (cell.column.min(tracks.columns - 1), cell.row.min(tracks.rows - 1));
                        Place::Cell {
                            row: cr,
                            column: cl,
                            row_span: cell.row_span.min(tracks.rows - cr),
                            column_span: cell.column_span.min(tracks.columns - cl),
                            align: (c.child_layout.grid_align_h.unwrap_or(frame_align.0), c.child_layout.grid_align_v.unwrap_or(frame_align.1)),
                        }
                    }
                    None => Place::Flow,
                }
            } else {
                Place::Line { vertical, z, flex }
            };
            line.kids.extend(self.layer(c, depth + 1, place));
        }
        // The Toolkit grows a hugging layout to cover a child that ignores it; FigCraft's does not.
        let (aw, ah) = axes(n, at);
        let force = (absolute && aw == Sizing::Hug, absolute && ah == Sizing::Hug);
        let size = |e: &mut Element| {
            dims(e, n, if force.0 { Sizing::Fixed } else { aw }, if force.1 { Sizing::Fixed } else { ah });
            if force.0 || force.1 {
                e.note("hug size fixed: an absolute child would enlarge it");
            }
        };
        let mut outer;
        if behind || overlay.is_some() {
            // In a `Grid`: the border behind the layout (which then keeps the whole padding), the
            // layout, and the canvas over a wrapping layout.
            let mut layers = Vec::new();
            if behind {
                let mut border = Element::new("new Border()");
                self.paint_box(&mut border, n, false, at);
                border.var = self.fresh(&format!("{} border", n.name), "border");
                layers.push(border);
            } else {
                self.paint_box(&mut line, n, false, at);
            }
            // With the border beside it, the layout insets its content as FigCraft's does: the
            // padding, plus an inside stroke when strokes are included.
            let (it, ir, ib, il) = figcraft_layout::insets(n, l);
            let inner = if behind { [it, ir, ib, il] } else { pad };
            if grid {
                grid_calls(&mut line, l, &tracks, inner);
            } else {
                layout_calls(&mut line, l, inner);
            }
            outer = Element::new("new Grid()");
            place(&mut outer, n, at);
            size(&mut outer);
            line.var = self.fresh(&format!("{} layout", n.name), "layout");
            layers.push(line);
            layers.extend(overlay);
            outer.kids = layers;
            common(&mut outer, n);
        } else {
            outer = line;
            place(&mut outer, n, at);
            size(&mut outer);
            self.paint_box(&mut outer, n, false, at);
            if grid {
                grid_calls(&mut outer, l, &tracks, pad);
            } else {
                layout_calls(&mut outer, l, pad);
            }
            common(&mut outer, n);
        }
        if n.clip && n.corners.radii.iter().all(|r| *r <= 0.0) && !n.children.is_empty() {
            clip(&mut outer, n, at);
        }
        outer
    }

    /// `e`, written for layer `c` at its offset on a canvas as large as its frame (`frame` long in
    /// the design): unless it is pinned to the top left, it keeps to its constraints whenever
    /// layout runs, against the canvas it is in. Read from its parent, that works for slot content
    /// too, which is put in the slot's canvas.
    fn pinned(&mut self, mut e: Element, c: &Node, frame: (f64, f64)) -> Element {
        if c.constraints.horizontal == HConstraint::Left && c.constraints.vertical == VConstraint::Top {
            return e;
        }
        let Some(follow) = following(&e, c, (0.0, 0.0)) else { return e };
        let canvas = self.fresh(&format!("{} canvas", e.var), "canvas");
        let (var, i1) = (e.var.clone(), uno_indent(1));
        e.post.push(format!("{var}.LayoutUpdated += (_, _) =>"));
        e.post.push("{".into());
        e.post.push(format!("{i1}if ({var}.Parent is FrameworkElement {canvas})"));
        e.post.push(format!("{i1}{{"));
        let lines = follow_lines(&[follow], frame, &canvas, None);
        e.post.extend(lines.into_iter().map(|l| format!("{}{l}", uno_indent(2))));
        e.post.push(format!("{i1}}}"));
        e.post.push("};".into());
        e
    }

    /// The children of wrapping frame `n` in its `FlexPanel` `line`, and the `Canvas` over the
    /// panel for those that ignore the layout with no child in the lines to go with (see
    /// [`Gen::flex_items`]). A slot's panel always has that canvas: its default content is added to
    /// it from inside the panel's code, where content passed in is routed to it too.
    fn flex_children(&mut self, n: &Node, l: &AutoLayout, kids: &[NodeId], depth: usize, line: &mut Element) -> Option<Element> {
        let mut overlay = Element::new("new Canvas()");
        let routed = line.slot.is_some();
        if routed {
            overlay.var = self.fresh(&format!("{} overlay", n.name), "canvas");
            overlay.early = true;
            line.slot_overlay = Some(overlay.var.clone());
        }
        let (items, loose) = self.flex_items(l, kids, (n.width, n.height), depth);
        line.kids.extend(items);
        for mut e in loose {
            if routed {
                e.into = Some(overlay.var.clone());
                line.kids.push(e);
            } else {
                overlay.kids.push(e);
            }
        }
        if overlay.kids.is_empty() && !routed {
            return None;
        }
        if overlay.var.is_empty() {
            overlay.var = self.fresh(&format!("{} overlay", n.name), "canvas");
        }
        Some(overlay)
    }

    /// The children of a wrapping layout (`kids`, in order) as the items of its `FlexPanel`, and
    /// those that ignore the layout with no child in the lines (at their offsets on a canvas).
    /// A panel has no children out of its lines, so a child that ignores the layout goes with the
    /// child in the lines that paints just under it: a `Grid` takes that child's place in the
    /// line, holding it and a `Canvas` over it with the other at its offset from it. It then takes
    /// no place in the lines and paints over and under the same children as in the design (below
    /// them all, it goes on a canvas under the lowest).
    /// `frame` is the frame's size in the design, against which their constraints apply.
    /// The loose ones keep to their constraints on the canvas they go in (see [`Gen::pinned`]).
    fn flex_items(&mut self, l: &AutoLayout, kids: &[NodeId], frame: (f64, f64), depth: usize) -> (Vec<Element>, Vec<Element>) {
        let doc = self.ctx.doc;
        let nodes: Vec<Option<&Node>> = kids.iter().map(|k| doc.node(*k)).collect();
        let anchors = flex_anchors(&nodes, l.reverse_z);
        let vertical = l.mode == LayoutMode::Vertical;
        let mut built: Vec<Option<Element>> = Vec::new();
        let mut loose = Vec::new();
        for (i, c) in nodes.iter().enumerate() {
            // "First on top": the paint order descends, the order of the children stays.
            let z = l.reverse_z.then_some(kids.len() - i);
            let made = match (c, anchors[i]) {
                (None, _) => None,
                (Some(c), _) if !c.child_layout.absolute => self.layer(c, depth + 1, Place::Line { vertical, z, flex: true }),
                (Some(c), Some((j, _))) => {
                    let [_, _, _, _, x, y] = c.transform.as_coeffs();
                    let [_, _, _, _, ax, ay] = nodes[j].map_or([0.0; 6], |a| a.transform.as_coeffs());
                    self.layer(c, depth + 2, Place::At(x - ax, y - ay))
                }
                (Some(c), None) => {
                    let [_, _, _, _, x, y] = c.transform.as_coeffs();
                    loose.extend(self.layer(c, depth + 1, Place::At(x, y)).map(|e| self.pinned(with_z(e, z), c, frame)));
                    None
                }
            };
            built.push(made);
        }
        let rank = |i: usize| if l.reverse_z { kids.len() - i } else { i };
        let mut items = Vec::new();
        for (j, c) in nodes.iter().enumerate() {
            let Some(c) = c.filter(|c| !c.child_layout.absolute) else { continue };
            let Some(item) = built[j].take() else { continue };
            // The ones going with it, bottom first.
            let mut with: Vec<usize> = (0..kids.len()).filter(|i| anchors[*i].is_some_and(|a| a.0 == j)).collect();
            with.sort_by_key(|i| rank(*i));
            // Their locals, layers and offsets from the frame: the ones written (from `c`, which
            // carry a text's half-leading) plus where `c` is in the design.
            let [_, _, _, _, ax, ay] = c.transform.as_coeffs();
            let mut follow = Vec::new();
            let mut take = |over: bool| -> Vec<Element> {
                with.iter()
                    .filter(|i| anchors[**i].is_some_and(|a| a.1 == over))
                    .filter_map(|i| {
                        let e = built[*i].take()?;
                        follow.extend(nodes[*i].and_then(|n| following(&e, n, (ax, ay))));
                        Some(e)
                    })
                    .collect()
            };
            let (under, over) = (take(false), take(true));
            if under.is_empty() && over.is_empty() {
                items.push(item);
                continue;
            }
            let z = l.reverse_z.then_some(kids.len() - j);
            items.push(self.anchored(c, item, (under, over), (&follow, frame), Place::Line { vertical, z, flex: true }));
        }
        (items, loose)
    }

    /// Child `a` of a wrapping layout (built as `item`) with the children that ignore the layout
    /// and go with it, on canvases under and over it: a `Grid` in its place in the line (`at`),
    /// which takes its attached calls and its name comment.
    /// The others are written at their offsets from `a` as laid out in the design; `follow` (their
    /// locals, layers and offsets from the frame, and the frame's size in the design) keeps them
    /// there when the lines reflow: whenever layout runs, each is placed where its constraints put
    /// it in the panel as sized now, less where the `Grid` sits in the panel.
    fn anchored(
        &mut self,
        a: &Node,
        mut item: Element,
        (under, over): (Vec<Element>, Vec<Element>),
        (follow, frame): (&[Follow], (f64, f64)),
        at: Place,
    ) -> Element {
        let mut wrap = Element::new("new Grid()");
        place(&mut wrap, a, at);
        if item.calls.starts_with(&wrap.calls) {
            item.calls.drain(..wrap.calls.len());
        }
        wrap.lead = std::mem::take(&mut item.lead);
        // Named after the child's local, which tells apart layers of the same name.
        wrap.var = self.fresh(&format!("{} stack", item.var), "stack");
        let base = item.var.clone();
        let mut canvas = |kids: Vec<Element>, what: &str| {
            (!kids.is_empty()).then(|| {
                let mut c = Element::new("new Canvas()");
                c.var = self.fresh(&format!("{base} {what}"), "canvas");
                c.kids = kids;
                c
            })
        };
        let (under, over) = (canvas(under, "under"), canvas(over, "over"));
        wrap.kids.extend(under);
        wrap.kids.push(item);
        wrap.kids.extend(over);
        let (panel, origin) = (self.fresh(&format!("{} panel", wrap.var), "panel"), self.fresh(&format!("{} at", wrap.var), "at"));
        let (w, i1, i2) = (&wrap.var, uno_indent(1), uno_indent(2));
        wrap.post.push(format!("{w}.LayoutUpdated += (_, _) =>"));
        wrap.post.push("{".into());
        wrap.post.push(format!("{i1}if ({w}.Parent is FrameworkElement {panel})"));
        wrap.post.push(format!("{i1}{{"));
        wrap.post.push(format!("{i2}var {origin} = {w}.TransformToVisual({panel}).TransformPoint(new Point(0, 0));"));
        let lines = follow_lines(follow, frame, &panel, Some(&origin));
        wrap.post.extend(lines.into_iter().map(|l| format!("{i2}{l}")));
        wrap.post.push(format!("{i1}}}"));
        wrap.post.push("};".into());
        wrap
    }

    /// A frame-like layer, group or rectangle without a layout of its own to map: a `Border`
    /// with its fill, stroke and corners holding a `Canvas` with the children at their offsets.
    /// With a stroke and children the border sits behind the canvas in a `Grid`, since a `Border`
    /// pushes its content in by its thickness.
    fn canvas_box(&mut self, n: &Node, depth: usize, at: Place) -> Element {
        let mut border = Element::new("new Border()");
        let sized = !matches!(n.kind, NodeKind::Group | NodeKind::Section { .. });
        self.paint_box(&mut border, n, sized, at);
        let mut canvas = Element::new("new Canvas()");
        canvas.slot = self.slot(n);
        for k in self.ctx.kids(n).iter().take(MAX_CHILDREN) {
            let Some(c) = self.ctx.doc.node(*k) else { continue };
            let [_, _, _, _, x, y] = c.transform.as_coeffs();
            canvas.kids.extend(self.layer(c, depth + 1, Place::At(x, y)));
        }
        let has_kids = !canvas.kids.is_empty() || canvas.slot.is_some();
        if has_kids {
            canvas.var = self.fresh(&format!("{} canvas", n.name), "canvas");
            if n.layout.is_none() {
                self.free_frames += 1;
            }
        }
        let mut outer;
        if has_kids && stroke_color(n).is_some() {
            outer = Element::new("new Grid()");
            place(&mut outer, n, at);
            size(&mut outer, n, at);
            border.calls.retain(|c| !c.starts_with(".Width(") && !c.starts_with(".Height("));
            border.var = self.fresh(&format!("{} border", n.name), "border");
            outer.kids = vec![border, canvas];
            common(&mut outer, n);
        } else {
            outer = border;
            place(&mut outer, n, at);
            if has_kids {
                outer.adds = "Child";
                outer.kids = vec![canvas];
            }
            common(&mut outer, n);
        }
        if n.clip && has_kids && n.corners.radii.iter().all(|r| *r <= 0.0) {
            clip(&mut outer, n, at);
        }
        outer
    }

    /// The slot parameter a frame's children give way to, with a local for its loop.
    fn slot(&mut self, n: &Node) -> Option<(String, String)> {
        let p = self.param(n, "slot")?;
        Some((p, self.fresh("item", "item")))
    }

    /// The fill, stroke and corners of a `Border`.
    fn paint_box(&mut self, e: &mut Element, n: &Node, sized: bool, at: Place) {
        if sized {
            size(e, n, at);
        }
        let visible: Vec<_> = n.fills.iter().filter(|p| p.visible).collect();
        match visible.first().map(|p| &p.kind) {
            Some(PaintKind::Image(img)) => {
                let name = self.asset_file(n, "image", UnoAssetSource::Image(img.image.clone()));
                let stretch = match img.scale_mode {
                    ImageScaleMode::Fit => "Uniform",
                    ImageScaleMode::Fill | ImageScaleMode::Crop | ImageScaleMode::Tile => "UniformToFill",
                };
                e.call(format!(".Background(new ImageBrush().ImageSource(\"{ASSETS}/{name}.png\").Stretch(Stretch.{stretch}))"));
                match img.scale_mode {
                    ImageScaleMode::Crop => e.note("image crop (drawn as fill)"),
                    ImageScaleMode::Tile => e.note("tiled image (drawn as fill)"),
                    ImageScaleMode::Fill | ImageScaleMode::Fit => {}
                }
            }
            Some(PaintKind::Gradient(_)) => {
                if let Some(c) = first_fill(n) {
                    e.call(format!(".Background({})", cs_color(c)));
                }
                e.note("gradient fill (its first stop colour is used)");
            }
            Some(PaintKind::Pattern(_)) => e.note("pattern fill"),
            Some(PaintKind::Solid { .. }) => {
                if let Some(c) = first_fill(n) {
                    e.call(format!(".Background({})", cs_color(c)));
                }
            }
            None => {}
        }
        if visible.len() > 1 {
            e.note(&format!("{} more fills (only the first is drawn)", visible.len() - 1));
        }
        if let Some(c) = stroke_color(n) {
            e.call(format!(".BorderBrush({})", cs_color(c)));
            match n.stroke.sides {
                // Per-side weights are top, right, bottom, left; `Thickness` takes left first.
                Some([t, r, b, l]) => e.call(format!(".BorderThickness(new Thickness({}, {}, {}, {}))", num(l), num(t), num(r), num(b))),
                None => e.call(format!(".BorderThickness({})", num(n.stroke.weight))),
            }
            if n.stroke.align != StrokeAlign::Inside {
                e.note("stroke outside or centred (a border is drawn inside)");
            }
        }
        let [tl, tr, br, bl] = n.corners.radii;
        if n.corners.uniform().is_some() {
            if tl > 0.0 {
                e.call(format!(".CornerRadius({})", num(tl)));
            }
        } else {
            e.call(format!(".CornerRadius(new CornerRadius({}, {}, {}, {}))", num(tl), num(tr), num(br), num(bl)));
        }
        if n.corners.smoothing > 0.0 && n.corners.radii.iter().any(|r| *r > 0.0) {
            e.note("corner smoothing");
        }
    }

    /// An ellipse: `Ellipse` with `Fill` and a centred `Stroke`.
    fn ellipse(&mut self, n: &Node, (start, sweep, inner): (f64, f64, f64), at: Place) -> Element {
        let mut e = Element::new("new Ellipse()");
        place(&mut e, n, at);
        size(&mut e, n, at);
        if let Some(c) = first_fill(n) {
            e.call(format!(".Fill({})", cs_color(c)));
        }
        if let Some(c) = stroke_color(n) {
            e.call(format!(".Stroke({})", cs_color(c)));
            e.call(format!(".StrokeThickness({})", num(n.stroke.weight)));
            if n.stroke.align != StrokeAlign::Center {
                e.note("stroke inside or outside (an ellipse stroke is centred)");
            }
        }
        if start != 0.0 || (sweep - std::f64::consts::TAU).abs() > 1e-6 || inner > 0.0 {
            e.note("arc or ring (drawn as a full ellipse)");
        }
        common(&mut e, n);
        e
    }

    /// A vector, shape or other layer without a counterpart: a `Path` with the outline as path
    /// data, which takes the theme's colours; or, when the layer is more than one plain fill and
    /// one plain stroke, the image the app is to hold.
    fn asset(&mut self, n: &Node, at: Place) -> Element {
        if let Some(e) = self.path(n, at) {
            return e;
        }
        let name = self.asset_file(n, n.kind.label(), UnoAssetSource::Layer);
        let mut e = Element::new("new Image()");
        e.lead.push(format!("// {} \"{}\": export it as a PNG to Assets/{name}.png", n.kind.label(), comment_name(&n.name)));
        place(&mut e, n, at);
        e.call(format!(".Source(\"{ASSETS}/{name}.png\")"));
        size(&mut e, n, at);
        e.call(".Stretch(Stretch.Uniform)");
        common(&mut e, n);
        e
    }

    /// The layer's outline as a `Microsoft.UI.Xaml.Shapes.Path` (written in full: the implicit
    /// usings bring in `System.IO`, whose `Path` clashes), with at most one solid fill and one solid
    /// stroke. `None` when the layer needs the image: a gradient, image or pattern paint, several
    /// fills or strokes, effects, no outline, or an outline past [`MAX_PATH_ELEMENTS`].
    fn path(&mut self, n: &Node, at: Place) -> Option<Element> {
        let fills: Vec<_> = n.fills.iter().filter(|p| p.visible).collect();
        let strokes: Vec<_> = n.strokes.iter().filter(|p| p.visible).collect();
        let plain = |ps: &[&figcraft_color::Paint]| ps.iter().all(|p| matches!(p.kind, PaintKind::Solid { .. }));
        if fills.len() > 1 || strokes.len() > 1 || !plain(&fills) || !plain(&strokes) || n.effects.iter().any(|f| f.visible) {
            return None;
        }
        let (outline, rule) = figcraft_render::node_outline(self.ctx.doc, n)?;
        let data = path_data(&outline, rule)?;
        let mut e = Element::new("new Microsoft.UI.Xaml.Shapes.Path()");
        place(&mut e, n, at);
        e.call(format!(".Data({})", cs_literal(&data)));
        if let Some(c) = first_fill(n) {
            e.call(format!(".Fill({})", cs_color(c)));
        }
        if let Some(c) = stroke_color(n) {
            e.call(format!(".Stroke({})", cs_color(c)));
            e.call(format!(".StrokeThickness({})", num(n.stroke.weight)));
            if n.stroke.align != StrokeAlign::Center {
                // A `Path` stroke is centred on the outline.
                e.note("stroke inside or outside (drawn centred)");
            }
        }
        size(&mut e, n, at);
        common(&mut e, n);
        Some(e)
    }

    /// Text: a `TextBlock`, in a `Grid` of the box's height when it is aligned to the middle or
    /// bottom of a fixed box. An explicit line height puts half the leading above the first line in
    /// FigCraft and all of it below in Uno, so the text is moved down by the half-leading.
    fn text(&mut self, n: &Node, t: &TextData, at: Place) -> Element {
        let fixed = matches!(t.auto_resize, TextAutoResize::None | TextAutoResize::Truncate);
        let framed = fixed && t.align_v != TextAlignV::Top;
        let bound = self.param(n, "characters");
        let mut tb = text_block(n, t, bound.as_deref(), !framed, line_axes(n, at));
        let leading = leading(&t.style);
        // In a `Canvas` the offset takes the shift; anywhere else the recipe below does.
        let at_text = match (leading, at) {
            (Leading::Shift(h), Place::At(x, y)) if !framed => Place::At(x, y + h),
            _ => at,
        };
        if !framed {
            place(&mut tb, n, at_text);
            leading_calls(&mut tb, leading, !matches!(at_text, Place::At(..)));
            common(&mut tb, n);
            return tb;
        }
        leading_calls(&mut tb, leading, true);
        tb.call(format!(".VerticalAlignment(VerticalAlignment.{})", if t.align_v == TextAlignV::Middle { "Center" } else { "Bottom" }));
        let mut g = Element::new("new Grid()");
        place(&mut g, n, at);
        size(&mut g, n, at);
        tb.var = self.fresh(&format!("{} text", n.name), "text");
        g.kids = vec![tb];
        common(&mut g, n);
        g
    }
}

/// The calls that address a child in its parent, first in its chain: the `Canvas` offsets, or
/// the attached `AutoLayout` call (fill on an axis, or independent of the layout), the paint
/// order and the size limits.
fn place(e: &mut Element, n: &Node, at: Place) {
    let mut lead: Vec<String> = Vec::new();
    let z = |z: Option<usize>, lead: &mut Vec<String>| {
        if let Some(z) = z {
            lead.push(format!(".Canvas(zIndex: {z})"));
        }
    };
    match at {
        Place::Flow | Place::Root => {}
        // The offsets read as the element's address.
        Place::At(x, y) => lead.push(format!(".Canvas(left: {}, top: {})", num(x), num(y))),
        Place::Line { vertical, z: order, flex } => {
            let cl = &n.child_layout;
            let (primary, counter) = if vertical { (cl.sizing_v, cl.sizing_h) } else { (cl.sizing_h, cl.sizing_v) };
            let mut args: Vec<&str> = Vec::new();
            // In a `FlexPanel` a filling child grows along its line and stretches across it.
            if primary == Sizing::Fill {
                args.push(if flex { "grow: 1" } else { "primaryAlignment: AutoLayoutPrimaryAlignment.Stretch" });
            }
            if counter == Sizing::Fill {
                args.push(if flex { "alignSelf: FlexAlign.Stretch" } else { "counterAlignment: AutoLayoutAlignment.Stretch" });
            }
            if !args.is_empty() {
                lead.push(format!(".{}({})", if flex { "FlexPanel" } else { "AutoLayout" }, args.join(", ")));
            }
            z(order, &mut lead);
            for (name, v) in [("MinWidth", cl.min_w), ("MaxWidth", cl.max_w), ("MinHeight", cl.min_h), ("MaxHeight", cl.max_h)] {
                if let Some(v) = v.filter(|v| v.is_finite()) {
                    lead.push(format!(".{name}({})", num(v)));
                }
            }
        }
        Place::Cell { row, column, row_span, column_span, align } => {
            let mut args = format!("row: {row}, column: {column}");
            if row_span > 1 {
                args.push_str(&format!(", rowSpan: {row_span}"));
            }
            if column_span > 1 {
                args.push_str(&format!(", columnSpan: {column_span}"));
            }
            lead.push(format!(".Grid({args})"));
            cell_alignment(n, align, &mut lead);
            let cl = &n.child_layout;
            for (name, v) in [("MinWidth", cl.min_w), ("MaxWidth", cl.max_w), ("MinHeight", cl.min_h), ("MaxHeight", cl.max_h)] {
                if let Some(v) = v.filter(|v| v.is_finite()) {
                    lead.push(format!(".{name}({})", num(v)));
                }
            }
        }
        Place::Overlay { x, y, rows, columns } => {
            lead.push(format!(".Grid(row: 0, column: 0, rowSpan: {rows}, columnSpan: {columns})"));
            lead.push(".HorizontalAlignment(HorizontalAlignment.Left)".into());
            lead.push(".VerticalAlignment(VerticalAlignment.Top)".into());
            lead.push(format!(".Margin({}, {}, 0, 0)", num(x), num(y)));
            if n.constraints.horizontal != HConstraint::Left || n.constraints.vertical != VConstraint::Top {
                e.note("constraints (the child stays at its top-left offset)");
            }
        }
        Place::Independent { x, y, z: order } => {
            lead.push(".AutoLayout(isIndependentLayout: true)".into());
            z(order, &mut lead);
            lead.push(".HorizontalAlignment(HorizontalAlignment.Left)".into());
            lead.push(".VerticalAlignment(VerticalAlignment.Top)".into());
            lead.push(format!(".Margin({}, {}, 0, 0)", num(x), num(y)));
            if n.constraints.horizontal != HConstraint::Left || n.constraints.vertical != VConstraint::Top {
                e.note("constraints (the child stays at its top-left offset)");
            }
        }
    }
    e.calls.splice(0..0, lead);
}

/// The sizes of a cell child's alignment: a filling axis stretches (the cell's default), any
/// other aligns in its cell.
fn cell_alignment(n: &Node, align: (CellAlign, CellAlign), lead: &mut Vec<String>) {
    let cl = &n.child_layout;
    if cl.sizing_h != Sizing::Fill {
        let a = match align.0 {
            CellAlign::Min => "Left",
            CellAlign::Center => "Center",
            CellAlign::Max => "Right",
        };
        lead.push(format!(".HorizontalAlignment(HorizontalAlignment.{a})"));
    }
    if cl.sizing_v != Sizing::Fill {
        let a = match align.1 {
            CellAlign::Min => "Top",
            CellAlign::Center => "Center",
            CellAlign::Max => "Bottom",
        };
        lead.push(format!(".VerticalAlignment(VerticalAlignment.{a})"));
    }
}

/// Clip content to the layer's box. The clip is a fixed rectangle, so it is written only for a
/// layer that is fixed on both axes; one that hugs or fills would cut its content at the size it has
/// in the design once it grows.
fn clip(e: &mut Element, n: &Node, at: Place) {
    if axes(n, at) == (Sizing::Fixed, Sizing::Fixed) {
        e.call(format!(".Clip(new RectangleGeometry().Rect(new Rect(0, 0, {}, {})))", num(n.width), num(n.height)));
    } else {
        e.note("clip content on a frame that hugs or fills");
    }
}

/// How a layer sizes on each axis: in an auto layout flow as its parent lays it out, as the root by its
/// own hug, and fixed everywhere else.
fn axes(n: &Node, at: Place) -> (Sizing, Sizing) {
    match at {
        Place::Line { .. } | Place::Cell { .. } => (n.child_layout.sizing_h, n.child_layout.sizing_v),
        // With no parent to fill, only a hug of the root's own auto layout is kept.
        Place::Root if n.layout.is_some() && n.kind.is_frame_like() => {
            let own = |s: Sizing| if s == Sizing::Hug { Sizing::Hug } else { Sizing::Fixed };
            (own(n.child_layout.sizing_h), own(n.child_layout.sizing_v))
        }
        _ => (Sizing::Fixed, Sizing::Fixed),
    }
}

/// [`axes`] for a text in a flow (outside one a text sizes itself from its resize mode).
fn line_axes(n: &Node, at: Place) -> Option<(Sizing, Sizing)> {
    matches!(at, Place::Line { .. } | Place::Cell { .. }).then(|| axes(n, at))
}

/// The tracks a grid frame is written with: how many of each, and what had to be cut or rounded.
struct GridTracks {
    columns: usize,
    rows: usize,
    cut: bool,
}

/// Most tracks written per axis.
const MAX_WRITTEN_TRACKS: usize = 64;

impl GridTracks {
    fn new(l: &AutoLayout, rows: usize) -> Self {
        let (columns, rows) = ((l.grid_columns as usize).max(1), rows.max(1));
        GridTracks {
            columns: columns.min(MAX_WRITTEN_TRACKS),
            rows: rows.min(MAX_WRITTEN_TRACKS),
            cut: columns > MAX_WRITTEN_TRACKS || rows > MAX_WRITTEN_TRACKS,
        }
    }
}

/// A `ColumnDefinitions` / `RowDefinitions` string for `count` tracks: fixed ones in pixels, hugging
/// ones `Auto`, filling ones as stars. Uno ignores fractional stars, so the shares of an axis are
/// scaled by the smallest factor up to 100 that makes them whole; the flag says they could not be
/// and were rounded. A track missing from `specs` fills one share.
fn track_string(specs: &[figcraft_doc::GridTrack], count: usize) -> (String, bool) {
    let spec = |i: usize| specs.get(i).copied().unwrap_or_default();
    let share = |t: figcraft_doc::GridTrack| if t.value.is_finite() { t.value.clamp(0.0, 1e6) } else { 0.0 };
    let shares: Vec<f64> = (0..count).map(&spec).filter(|t| t.sizing == Sizing::Fill).map(share).collect();
    let whole = |k: f64| shares.iter().all(|f| (f * k - (f * k).round()).abs() < 1e-6);
    let factor = (1..=100).map(f64::from).find(|k| whole(*k));
    let k = factor.unwrap_or(1.0);
    let out: Vec<String> = (0..count)
        .map(|i| {
            let t = spec(i);
            match t.sizing {
                Sizing::Fixed => num(share(t)),
                Sizing::Hug => "Auto".to_string(),
                Sizing::Fill => format!("{}*", num((share(t) * k).round().max(if factor.is_some() { 0.0 } else { 1.0 }))),
            }
        })
        .collect();
    (out.join(","), factor.is_none())
}

/// The calls a `Grid` takes for its tracks, spacing and padding. In grid mode FigCraft's `gap` is
/// the space between columns and `cross_gap` between rows (`layout_grid` reads them as `gx`, `gy`),
/// and the main and cross alignment are the children's default alignment in their cell.
fn grid_calls(e: &mut Element, l: &AutoLayout, t: &GridTracks, pad: [f64; 4]) {
    let (columns, rounded_c) = track_string(&l.column_tracks, t.columns);
    let (rows, rounded_r) = track_string(&l.row_tracks, t.rows);
    e.call(format!(".ColumnDefinitions({})", cs_literal(&columns)));
    e.call(format!(".RowDefinitions({})", cs_literal(&rows)));
    if l.gap > 0.0 {
        e.call(format!(".ColumnSpacing({})", num(l.gap)));
    }
    if l.cross_gap > 0.0 {
        e.call(format!(".RowSpacing({})", num(l.cross_gap)));
    }
    padding_call(e, pad);
    if rounded_c || rounded_r {
        e.note("fractional grid track sizes (rounded to whole stars)");
    }
    if t.cut {
        e.note(&format!("more than {MAX_WRITTEN_TRACKS} grid tracks (only {MAX_WRITTEN_TRACKS} per axis are written)"));
    }
    if l.reverse_z {
        e.note("first child on top (a grid paints its children in order)");
    }
}

/// `Padding` from top, right, bottom, left: one number when equal, nothing when zero.
fn padding_call(e: &mut Element, pad: [f64; 4]) {
    let [t, r, b, lf] = pad;
    if pad.iter().any(|p| *p != 0.0) {
        if t == r && r == b && b == lf {
            e.call(format!(".Padding({})", num(t)));
        } else {
            e.call(format!(".Padding({}, {}, {}, {})", num(lf), num(t), num(r), num(b)));
        }
    }
}

/// What an explicit line height asks of a text.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Leading {
    /// An automatic line height, or one so close to the font's own that there is nothing to move.
    None,
    /// The text moves down by the half-leading (pixels).
    Shift(f64),
    /// The line height is below the font's natural height: block line stacking draws it as written.
    Tight,
    /// The font family is not installed where the code is written, so its metrics are unknown.
    NoFont,
}

/// The half-leading of a text style: `h = (L - (ascent + descent) / upem * size) / 2` for the
/// explicit line height `L`, from the face FigCraft itself draws with. The number depends on the
/// fonts installed where `inspect.code` runs. `find_face` falls back to the default face, so
/// `has_family` tells whether the family is really here.
fn leading(s: &TextStyle) -> Leading {
    let size = s.font_size;
    if !size.is_finite() || size <= 0.0 {
        return Leading::None;
    }
    let l = match s.line_height {
        LineHeight::Pixels(v) if v > 0.0 && v.is_finite() => v,
        LineHeight::Percent(p) if p > 0.0 && p.is_finite() => p / 100.0 * size,
        _ => return Leading::None,
    };
    if !figcraft_text::has_family(&s.font_family) {
        return Leading::NoFont;
    }
    let Some(face) = figcraft_text::find_face(&s.font_family, &s.font_style) else { return Leading::NoFont };
    if face.upem <= 0.0 || !face.upem.is_finite() {
        return Leading::NoFont;
    }
    let h = (l - (face.ascent + face.descent) / face.upem * size) / 2.0;
    if !h.is_finite() || h.abs() < 0.5 {
        Leading::None
    } else if h < 0.0 {
        // Uno's default stacking never draws a line closer than the font's natural height;
        // `BlockLineHeight` does (measured), so the lines keep `LineHeight` as written.
        Leading::Tight
    } else {
        Leading::Shift(h)
    }
}

/// The calls (or note) a [`Leading`] needs. A tight line height needs no shift, only the stacking
/// strategy (the `LineHeight` call itself comes with the text style). `flow`: the text sits in a panel, where the shift is a
/// top padding with a negative bottom margin that gives the room back (the box keeps its height
/// and the last line is not cut); an existing margin (an independent child's offsets) is merged.
fn leading_calls(e: &mut Element, leading: Leading, flow: bool) {
    match leading {
        Leading::None => {}
        Leading::Tight => e.call(".LineStackingStrategy(LineStackingStrategy.BlockLineHeight)"),
        Leading::NoFont => e.note("line height shift (the font is not installed here, so its metrics are unknown)"),
        Leading::Shift(h) if flow => {
            e.call(format!(".Padding(0, {}, 0, 0)", num(h)));
            match e.calls.iter().position(|c| c.starts_with(".Margin(") && c.ends_with(", 0, 0)")) {
                Some(i) => {
                    if let Some(c) = e.calls.get_mut(i) {
                        let head = c.trim_end_matches(", 0, 0)").to_string();
                        *c = format!("{head}, 0, {})", num(-h));
                    }
                }
                None => e.call(format!(".Margin(0, 0, 0, {})", num(-h))),
            }
        }
        Leading::Shift(_) => {}
    }
}

/// Most elements (moves, lines, curves, closes) of an outline written as path data.
const MAX_PATH_ELEMENTS: usize = 5_000;

/// An outline as the path mini-language of `Path.Data`: a fill rule (`F1` non-zero, `F0` even-odd)
/// then `M x y`, `L x y`, `Q cx cy x y`, `C c1x c1y c2x c2y x y` and `Z`, numbers through [`num`].
/// `None` for an empty outline, one with a coordinate that is not finite, one past
/// [`MAX_PATH_ELEMENTS`], or one whose text is longer than [`MAX_LITERAL`] (which [`cs_literal`]
/// would cut, leaving broken geometry): the layer is then exported as an image.
pub(crate) fn path_data(path: &figcraft_geom::BezPath, rule: figcraft_render::FillRule) -> Option<String> {
    use figcraft_geom::kurbo::PathEl;
    let els = path.elements();
    if els.is_empty() || els.len() > MAX_PATH_ELEMENTS {
        return None;
    }
    let pt = |p: figcraft_geom::Point| (p.x.is_finite() && p.y.is_finite()).then(|| format!("{} {}", num(p.x), num(p.y)));
    let mut out = String::from(if rule == figcraft_render::FillRule::EvenOdd { "F0" } else { "F1" });
    for el in els {
        let part = match *el {
            PathEl::MoveTo(p) => format!("M {}", pt(p)?),
            PathEl::LineTo(p) => format!("L {}", pt(p)?),
            PathEl::QuadTo(c, p) => format!("Q {} {}", pt(c)?, pt(p)?),
            PathEl::CurveTo(c1, c2, p) => format!("C {} {} {}", pt(c1)?, pt(c2)?, pt(p)?),
            PathEl::ClosePath => "Z".to_string(),
        };
        out.push(' ');
        out.push_str(&part);
        if out.len() > MAX_LITERAL {
            return None;
        }
    }
    Some(out)
}

/// The calls an `AutoLayout` takes for its orientation, gap, padding (`pad` is top, right,
/// bottom, left as written) and alignment; a wrapping layout's are [`flex_calls`].
fn layout_calls(e: &mut Element, l: &AutoLayout, pad: [f64; 4]) {
    if l.wrap {
        flex_calls(e, l, pad);
        return;
    }
    e.call(format!(".Orientation(Orientation.{})", if l.mode == LayoutMode::Vertical { "Vertical" } else { "Horizontal" }));
    // The space distributions make the gaps themselves.
    if l.gap != 0.0 && !l.main_align.is_auto_gap() {
        e.call(format!(".Spacing({})", num(l.gap)));
    }
    padding_call(e, pad);
    match l.main_align {
        MainAlign::Min => {}
        MainAlign::Center => e.call(".PrimaryAxisAlignment(AutoLayoutAlignment.Center)"),
        MainAlign::Max => e.call(".PrimaryAxisAlignment(AutoLayoutAlignment.End)"),
        MainAlign::SpaceBetween => e.call(".Justify(AutoLayoutJustify.SpaceBetween)"),
        MainAlign::SpaceAround | MainAlign::SpaceEvenly => {
            e.call(".Justify(AutoLayoutJustify.SpaceBetween)");
            e.note("space around/evenly exported as space between");
        }
    }
    match l.cross_align {
        CrossAlign::Min => {}
        CrossAlign::Center => e.call(".CounterAxisAlignment(AutoLayoutAlignment.Center)"),
        CrossAlign::Max => e.call(".CounterAxisAlignment(AutoLayoutAlignment.End)"),
        CrossAlign::Baseline => e.note("baseline alignment (children are aligned to the start)"),
    }
}

/// For each child of a wrapping layout that ignores it, the child in the lines it goes with and
/// whether it paints over it: the one that paints just under it, else (under them all) the lowest,
/// under which it then paints. `None` for the children in the lines, and for all when none is.
fn flex_anchors(nodes: &[Option<&Node>], reverse_z: bool) -> Vec<Option<(usize, bool)>> {
    // The paint order: higher is on top.
    let rank = |j: usize| if reverse_z { nodes.len() - j } else { j };
    let flow: Vec<usize> = (0..nodes.len()).filter(|j| nodes[*j].is_some_and(|c| !c.child_layout.absolute)).collect();
    (0..nodes.len())
        .map(|i| {
            if !nodes[i].is_some_and(|c| c.child_layout.absolute) {
                return None;
            }
            let below = flow.iter().copied().filter(|j| rank(*j) < rank(i)).max_by_key(|j| rank(*j));
            below.map(|j| (j, true)).or_else(|| flow.iter().copied().min_by_key(|j| rank(*j)).map(|j| (j, false)))
        })
        .collect()
}

/// A child that ignores a wrapping layout, kept in place as the lines reflow: its local, its layer
/// and how far it was written from its place in the design (a text's half-leading).
type Follow<'a> = (String, &'a Node, f64, f64);

/// `e`, written for layer `c` on a canvas whose origin is `origin` in the frame, as a [`Follow`].
fn following<'a>(e: &Element, c: &'a Node, origin: (f64, f64)) -> Option<Follow<'a>> {
    let (x, y) = canvas_offset(e)?;
    let [_, _, _, _, cx, cy] = c.transform.as_coeffs();
    Some((e.var.clone(), c, x + origin.0 - cx, y + origin.1 - cy))
}

/// The statements that place each of `follow` where its constraints put it in a frame `frame`
/// long in the design and as long as `now` (a local) is: its offset, less `origin` (the point of
/// `now` its canvas starts at) when it doesn't start at `now`'s corner, and its size when that
/// changes. Without an `origin`, one pinned to the top left needs nothing.
fn follow_lines(follow: &[Follow], frame: (f64, f64), now: &str, origin: Option<&str>) -> Vec<String> {
    let mut out = Vec::new();
    for (var, c, dx, dy) in follow {
        let (h, v): (Pin, Pin) = (c.constraints.horizontal.into(), c.constraints.vertical.into());
        if origin.is_none() && matches!((h, v), (Pin::Start, Pin::Start)) {
            continue;
        }
        let [_, _, _, _, x, y] = c.transform.as_coeffs();
        let h = constrained(h, (x, c.width), (&format!("{now}.ActualWidth"), frame.0));
        let v = constrained(v, (y, c.height), (&format!("{now}.ActualHeight"), frame.1));
        // The shift is added after the constraint, which moves or scales the layer, not it.
        let at = |e: &str, shift: f64, axis: &str| {
            let mut s = e.to_string();
            if shift != 0.0 {
                s.push_str(&if shift < 0.0 { format!(" - {}", num(-shift)) } else { format!(" + {}", num(shift)) });
            }
            if let Some(o) = origin {
                s.push_str(&format!(" - {o}.{axis}"));
            }
            s
        };
        out.push(format!("Canvas.SetLeft({var}, {});", at(&h.0, *dx, "X")));
        out.push(format!("Canvas.SetTop({var}, {});", at(&v.0, *dy, "Y")));
        if let Some(size) = h.1 {
            out.push(format!("{var}.Width = {size};"));
        }
        if let Some(size) = v.1 {
            out.push(format!("{var}.Height = {size};"));
        }
    }
    out
}

/// What a layer's constraint keeps on one axis as its frame resizes: its offset from the start or
/// the end, both (it stretches), its offset from the centre, or its offset and size in proportion.
#[derive(Clone, Copy)]
enum Pin {
    Start,
    End,
    Both,
    Center,
    Scale,
}

impl From<HConstraint> for Pin {
    fn from(c: HConstraint) -> Self {
        match c {
            HConstraint::Left => Pin::Start,
            HConstraint::Right => Pin::End,
            HConstraint::LeftRight => Pin::Both,
            HConstraint::Center => Pin::Center,
            HConstraint::Scale => Pin::Scale,
        }
    }
}

impl From<VConstraint> for Pin {
    fn from(c: VConstraint) -> Self {
        match c {
            VConstraint::Top => Pin::Start,
            VConstraint::Bottom => Pin::End,
            VConstraint::TopBottom => Pin::Both,
            VConstraint::Center => Pin::Center,
            VConstraint::Scale => Pin::Scale,
        }
    }
}

/// On one axis, the C# expressions for a layer's offset in its frame, and its size when that
/// changes, as the frame is now `now` long (an expression) where the design has it `design`
/// long; `(at, size)` is the layer's offset and size in the design.
fn constrained(pin: Pin, (at, size): (f64, f64), (now, design): (&str, f64)) -> (String, Option<String>) {
    let (at, size, design) = (num(at), num(size), num(design));
    let grow = format!("({now} - {design})");
    match pin {
        Pin::Start => (at, None),
        Pin::End => (format!("{at} + {grow}"), None),
        Pin::Center => (format!("{at} + {grow} / 2"), None),
        Pin::Both => (at, Some(format!("System.Math.Max(0, {size} + {grow})"))),
        // A frame with no length in the design has nothing to scale by.
        Pin::Scale if design == "0" => (at, None),
        Pin::Scale => (format!("{at} * {now} / {design}"), Some(format!("{size} * {now} / {design}"))),
    }
}

/// The offset an element was written at on a canvas (`.Canvas(left:, top:)`), which carries any
/// adjustment its kind made (a text's half-leading).
fn canvas_offset(e: &Element) -> Option<(f64, f64)> {
    let call = e.calls.iter().find_map(|c| c.strip_prefix(".Canvas(left: "))?.strip_suffix(')')?;
    let (left, top) = call.split_once(", top: ")?;
    Some((left.parse().ok()?, top.parse().ok()?))
}

/// `e`, placed on a canvas, with its paint order `z` (when the first child is on top).
fn with_z(mut e: Element, z: Option<usize>) -> Element {
    if let Some(z) = z {
        let at = e.calls.iter().position(|c| c.starts_with(".Canvas(left:")).map_or(0, |p| p + 1);
        e.calls.insert(at, format!(".Canvas(zIndex: {z})"));
    }
    e
}

/// The calls a wrapping layout's `FlexPanel` (Uno Toolkit 10) takes: direction and wrap, the gaps
/// (`gap` along a line, `cross_gap` between lines: column and row gaps in a row, the other way
/// round in a column), padding, and the alignment of the children in a line and of the lines in
/// the frame. FigCraft packs the lines at the cross alignment (`Auto`) or spreads them
/// (`SpaceBetween`). The panel has no border or corner radius: [`Gen::auto_layout`] puts a
/// `Border` behind it for those.
fn flex_calls(e: &mut Element, l: &AutoLayout, pad: [f64; 4]) {
    let vertical = l.mode == LayoutMode::Vertical;
    e.call(format!(".Direction(FlexDirection.{})", if vertical { "Column" } else { "Row" }));
    e.call(".Wrap(FlexWrap.Wrap)");
    let (main, cross) = if vertical { ("RowGap", "ColumnGap") } else { ("ColumnGap", "RowGap") };
    // The space distributions make the gaps along a line themselves.
    if l.gap != 0.0 && !l.main_align.is_auto_gap() {
        e.call(format!(".{main}({})", num(l.gap)));
    }
    // Spread lines take the free space between them as their gap (none when there is none).
    if l.cross_gap != 0.0 && l.content_align != ContentAlign::SpaceBetween {
        e.call(format!(".{cross}({})", num(l.cross_gap)));
    }
    padding_call(e, pad);
    match l.main_align {
        MainAlign::Min => {}
        MainAlign::Center => e.call(".JustifyContent(FlexJustify.Center)"),
        MainAlign::Max => e.call(".JustifyContent(FlexJustify.FlexEnd)"),
        MainAlign::SpaceBetween => e.call(".JustifyContent(FlexJustify.SpaceBetween)"),
        MainAlign::SpaceAround => e.call(".JustifyContent(FlexJustify.SpaceAround)"),
        MainAlign::SpaceEvenly => e.call(".JustifyContent(FlexJustify.SpaceEvenly)"),
    }
    // The children of a line are stretched by default: their alignment is always written.
    let (items, packed) = match l.cross_align {
        CrossAlign::Min => ("FlexStart", "FlexStart"),
        CrossAlign::Center => ("Center", "Center"),
        CrossAlign::Max => ("FlexEnd", "FlexEnd"),
        CrossAlign::Baseline => ("Baseline", "FlexStart"),
    };
    e.call(format!(".AlignItems(FlexAlign.{items})"));
    // The lines are packed at the start by default.
    let lines = if l.content_align == ContentAlign::SpaceBetween { "SpaceBetween" } else { packed };
    if lines != "FlexStart" {
        e.call(format!(".AlignContent(FlexAlign.{lines})"));
    }
}

/// The layer's width and height on the axes where it is fixed (a hugging axis takes its size
/// from the content, a filling one from the parent).
fn size(e: &mut Element, n: &Node, at: Place) {
    let (w, h) = axes(n, at);
    dims(e, n, w, h);
}

fn dims(e: &mut Element, n: &Node, w: Sizing, h: Sizing) {
    if w == Sizing::Fixed {
        e.call(format!(".Width({})", num(n.width)));
    }
    if h == Sizing::Fixed {
        e.call(format!(".Height({})", num(n.height)));
    }
}

/// What every layer shares: opacity, rotation, and the notes for what has no counterpart.
fn common(e: &mut Element, n: &Node) {
    if n.opacity < 1.0 {
        e.call(format!(".Opacity({})", num(f64::from(n.opacity))));
    }
    // Rotation turns counter-clockwise about the top-left corner (the offsets given); a WinUI
    // `RotateTransform` turns clockwise about the element's own origin.
    let rot = figcraft_geom::rotation_degrees(n.transform);
    if rot.abs() > 0.01 && rot.is_finite() {
        e.call(format!(".RenderTransform(new RotateTransform().Angle({}))", num(-rot)));
    }
    if !matches!(n.blend, BlendMode::Normal | BlendMode::PassThrough) {
        e.note(&format!("blend mode {}", n.blend.css()));
    }
    for fx in n.effects.iter().filter(|f| f.visible) {
        e.note(match fx.kind {
            EffectKind::DropShadow(_) => "drop shadow (needs Uno.Toolkit ShadowContainer)",
            EffectKind::InnerShadow(_) => "inner shadow (needs Uno.Toolkit ShadowContainer)",
            EffectKind::LayerBlur(_) => "layer blur",
            EffectKind::BackgroundBlur(_) => "background blur",
            EffectKind::Noise(_) => "noise",
            EffectKind::Texture(_) => "texture",
            EffectKind::Glass(_) => "glass",
            EffectKind::Shader(_) => "shader",
        });
    }
    if n.is_mask {
        e.note("mask");
    }
}

/// `FontWeights.SemiBold` for a weight in hundreds (the nearest).
fn cs_weight(w: u16) -> &'static str {
    match w {
        0..=150 => "Thin",
        151..=250 => "ExtraLight",
        251..=350 => "Light",
        351..=450 => "Normal",
        451..=550 => "Medium",
        551..=650 => "SemiBold",
        651..=750 => "Bold",
        751..=850 => "ExtraBold",
        851..=950 => "Black",
        _ => "ExtraBlack",
    }
}

/// The colour of the first visible solid or gradient paint (a gradient's first stop).
fn paints_color(paints: &[figcraft_color::Paint]) -> Option<Color> {
    paints.iter().filter(|p| p.visible).find_map(|p| match &p.kind {
        PaintKind::Solid { color } => Some(color.with_alpha(color.a * p.opacity)),
        PaintKind::Gradient(g) => g.sorted_stops().first().map(|s| s.color),
        PaintKind::Image(_) | PaintKind::Pattern(_) => None,
    })
}

/// `characters` as a string expression in `case`: the case is applied when the code runs, so the
/// string keeps the original text (and the app can translate it).
fn text_expr(characters: &str, case: TextCase) -> String {
    cased(cs_literal(characters), case)
}

/// A string expression `lit` in `case`.
fn cased(lit: String, case: TextCase) -> String {
    match case {
        TextCase::Original | TextCase::SmallCaps => lit,
        TextCase::Upper => format!("{lit}.ToUpperInvariant()"),
        TextCase::Lower => format!("{lit}.ToLowerInvariant()"),
        TextCase::Title => format!("System.Globalization.CultureInfo.CurrentCulture.TextInfo.ToTitleCase({lit})"),
    }
}

/// The calls a `TextBlock` or `Run` takes for the parts of `s` that differ from `base` (all of
/// them without a base). `fill` is the colour the text is drawn in.
fn style_calls(e: &mut Element, s: &TextStyle, fill: Option<Color>, base: Option<(&TextStyle, Option<Color>)>) {
    if !s.font_family.is_empty() && base.is_none_or(|(b, _)| b.font_family != s.font_family) {
        e.call(format!(".FontFamily({})", cs_literal(&s.font_family)));
    }
    if base.is_none_or(|(b, _)| b.font_size != s.font_size) {
        e.call(format!(".FontSize({})", num(s.font_size)));
    }
    if (base.is_none() && s.weight() != 400) || base.is_some_and(|(b, _)| b.weight() != s.weight()) {
        e.call(format!(".FontWeight(FontWeights.{})", cs_weight(s.weight())));
    }
    if (base.is_none() && s.italic()) || base.is_some_and(|(b, _)| b.italic() != s.italic()) {
        e.call(format!(".FontStyle(FontStyle.{})", if s.italic() { "Italic" } else { "Normal" }));
    }
    if let Some(c) = fill
        && base.is_none_or(|(_, f)| f != fill)
    {
        e.call(format!(".Foreground({})", cs_color(c)));
    }
    if base.is_none() {
        match s.line_height {
            LineHeight::Pixels(v) if v > 0.0 && v.is_finite() => e.call(format!(".LineHeight({})", num(v))),
            LineHeight::Percent(p) if p > 0.0 && p.is_finite() && s.font_size > 0.0 => {
                e.call(format!(".LineHeight({})", num(p / 100.0 * s.font_size)))
            }
            _ => {}
        }
    }
    // `CharacterSpacing` is in thousandths of an em.
    let spacing = |x: &TextStyle| match x.letter_spacing {
        LetterSpacing::Pixels(v) if v.is_finite() && x.font_size > 0.0 => (v / x.font_size * 1000.0).round(),
        LetterSpacing::Percent(p) if p.is_finite() => (p * 10.0).round(),
        _ => 0.0,
    };
    if base.is_none_or(|(b, _)| spacing(b) != spacing(s)) && (base.is_some() || spacing(s) != 0.0) {
        e.call(format!(".CharacterSpacing({})", num(spacing(s))));
    }
    if base.is_none_or(|(b, _)| b.decoration != s.decoration) {
        match s.decoration {
            TextDecoration::None if base.is_some() => e.call(".TextDecorations(Windows.UI.Text.TextDecorations.None)"),
            TextDecoration::None => {}
            TextDecoration::Underline => e.call(".TextDecorations(Windows.UI.Text.TextDecorations.Underline)"),
            TextDecoration::Strikethrough => e.call(".TextDecorations(Windows.UI.Text.TextDecorations.Strikethrough)"),
        }
    }
}

/// A `TextBlock` for a text layer. `with_height` sets the box's height when the text has a fixed
/// box (a text in a `Grid` of that height leaves it to the grid). `bound` is the parameter its
/// characters come from in component code; its style runs, which index the design's characters,
/// are then left out.
fn text_block(n: &Node, t: &TextData, bound: Option<&str>, with_height: bool, axes: Option<(Sizing, Sizing)>) -> Element {
    let mut e = Element::new("new TextBlock()");
    let s = &t.style;
    let fill = first_fill(n);
    // Text in one style is a `Text`; style runs make `Inlines` of `Run`s.
    let runs: Vec<_> = t.runs.iter().filter(|r| r.start < r.end).collect();
    let chars: Vec<char> = t.characters.chars().take(MAX_LITERAL * 10).collect();
    if let Some(p) = bound {
        e.call(format!(".Text({})", cased(p.to_string(), s.case)));
    } else if runs.is_empty() || runs.len() > MAX_RUNS {
        e.call(format!(".Text({})", text_expr(&t.characters, s.case)));
        if !runs.is_empty() {
            e.note("style runs (too many)");
        }
    } else {
        let mut pieces: Vec<String> = Vec::new();
        let mut at = 0;
        let mut run = |from: usize, to: usize, style: &TextStyle, fills: Option<Color>, plain: bool| {
            let part: String = chars.get(from..to.min(chars.len())).unwrap_or_default().iter().collect();
            if part.is_empty() {
                return;
            }
            let mut r = Element::new("new Run()");
            r.call(format!(".Text({})", text_expr(&part, style.case)));
            if !plain {
                style_calls(&mut r, style, fills, Some((s, fill)));
            }
            pieces.push(r.expr(1));
        };
        for r in &runs {
            let (start, end) = (r.start.max(at), r.end.min(chars.len()));
            if start >= end {
                continue;
            }
            run(at, start, s, fill, true);
            let run_fill = r.style.fills.as_deref().and_then(paints_color).or(fill);
            run(start, end, &r.style, run_fill, false);
            at = end;
        }
        run(at, chars.len(), s, fill, true);
        e.call(format!(".Inlines(\n{})", pieces.join(",\n")));
    }
    style_calls(&mut e, s, fill, None);
    match t.align_h {
        TextAlignH::Left => {}
        TextAlignH::Center => e.call(".TextAlignment(TextAlignment.Center)"),
        TextAlignH::Right => e.call(".TextAlignment(TextAlignment.Right)"),
        TextAlignH::Justified => e.call(".TextAlignment(TextAlignment.Justify)"),
    }
    // In a flow the text takes its width from the sizing: hugging is one line, filling wraps at
    // the parent's width, fixed is the box's width.
    let one_line = t.auto_resize == TextAutoResize::WidthAndHeight;
    // Outside a flow the resize mode says it.
    let (width, tall) = axes.unwrap_or((if one_line { Sizing::Hug } else { Sizing::Fixed }, Sizing::Fixed));
    match width {
        Sizing::Hug => e.call(".TextWrapping(TextWrapping.NoWrap)"),
        Sizing::Fill => e.call(".TextWrapping(TextWrapping.Wrap)"),
        Sizing::Fixed => {
            e.call(format!(".Width({})", num(n.width)));
            e.call(format!(".TextWrapping(TextWrapping.{})", if one_line { "NoWrap" } else { "Wrap" }));
        }
    }
    if tall == Sizing::Fixed && with_height && matches!(t.auto_resize, TextAutoResize::None | TextAutoResize::Truncate) {
        e.call(format!(".Height({})", num(n.height)));
    }
    if t.auto_resize == TextAutoResize::Truncate || (t.max_lines > 0 && t.auto_resize != TextAutoResize::WidthAndHeight) {
        e.call(".TextTrimming(TextTrimming.CharacterEllipsis)");
        if t.max_lines > 0 {
            e.call(format!(".MaxLines({})", t.max_lines));
        }
    }
    if s.case == TextCase::SmallCaps {
        e.note("small caps");
    }
    e
}
