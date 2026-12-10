//! `variable.suggest`: hard-coded values on layers that a variable or style of this file or an
//! enabled library could stand for. Per layer and property it lists the unbound value and the
//! variables and styles that match it, exact matches first, then the nearest within a tolerance,
//! each variable read in the modes the layer resolves to. It changes nothing: binding goes
//! through `variable.bind`, `library.bindVariable` and the style commands.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::Arc;

use figcraft_color::{Color, Paint, PaintKind};
use figcraft_doc::{
    CollectionId, Document, ImportedRecord, LayoutMode, LetterSpacing, LibraryLink, LineHeight, ModeId, Node, NodeId, NodeKind, PublishedLibrary,
    Style, StyleKind, TextStyle, Variable, VariableValue,
};
use serde_json::{Value, json};

use crate::cmd::CommandSpec;
use crate::cmd::lists::{BoundList, paint_binding_key};
use crate::cmd::styles::style_sets;
use crate::cmd::variables::{field_scope, field_takes};
use crate::style_vars::resolved;
use crate::{Result, Session, spec};

/// Colours this close (the largest difference of a channel, 0–255) are near matches.
const COLOR_TOLERANCE: f64 = 8.0;
/// Numbers this close are near matches: 1 px, or this share of the value when that is more.
const NUMBER_TOLERANCE: f64 = 1.0;
const NUMBER_SHARE: f64 = 0.05;

pub fn specs() -> Vec<CommandSpec> {
    vec![spec!(
        "variable.suggest",
        "Suggest variables",
        "{scope?: selection|page|file (default: selection when something is selected, else page; document is the same as file), ids?: [layer ids] (instead of scope)} → {scope, suggestions: [{node, name, property, value, matches: [{type: variable|style, id, name, collection?, library?, libraryName?, value?, exact}]}]}  the hard-coded fill and stroke colours, auto layout gaps (a grid's row gap too) and padding, corner radii, font sizes and line heights and letter spacing in pixels, and unstyled text of the layers, each with the variables and styles of this file and its enabled libraries holding that value: exact first, then the nearest (colours within 8 of 255 per channel, numbers within 1 px or 5%, a zero only by a zero); variables and the variables styles bind are read in the modes the layer resolves to; a paint style is offered only for a layer's only fill or stroke, a text style only when the text shows its typography and paragraph formatting and binds none of what it sets; bound or styled properties and values nothing matches are left out; bind a match with variable.bind (library.bindVariable for a library's) or apply the style; changes nothing",
        false,
        suggest
    )]
}

/// A hard-coded value a variable or style can stand for.
#[derive(Clone, Copy)]
enum Val {
    Color(Color),
    Number(f64),
}

impl Val {
    fn of(v: &VariableValue) -> Option<Val> {
        match v {
            VariableValue::Color(c) => Some(Val::Color(*c)),
            VariableValue::Number(x) if x.is_finite() => Some(Val::Number(*x)),
            _ => None,
        }
    }

    /// How far `other` is from this value; None for another type or one past the tolerance.
    fn distance(self, other: Val) -> Option<f64> {
        let (d, tolerance) = match (self, other) {
            (Val::Color(a), Val::Color(b)) => {
                let d = [a.r - b.r, a.g - b.g, a.b - b.b, a.a - b.a].into_iter().fold(0.0f64, |m, x| m.max(f64::from(x.abs()) * 255.0));
                // Colours the same in 8 bits per channel are the same colour.
                (if d < 0.5 { 0.0 } else { d }, COLOR_TOLERANCE)
            }
            // A zero is "none" (no radius, no padding): only a zero token stands for it.
            (Val::Number(a), Val::Number(b)) => ((a - b).abs(), if a == 0.0 { 0.0 } else { NUMBER_TOLERANCE.max(a.abs() * NUMBER_SHARE) }),
            _ => return None,
        };
        (d <= tolerance).then_some(d)
    }

    fn json(self) -> Value {
        match self {
            Val::Color(c) => json!(c.to_css_hex()),
            Val::Number(x) => json!(x),
        }
    }
}

/// What a value is compared against: the variables and styles of this file (`library` None), or
/// those an enabled library publishes that this file has no copy of (a copy is this file's).
struct Source<'a> {
    library: Option<(&'a LibraryLink, &'a PublishedLibrary)>,
    doc: &'a Document,
}

impl<'a> Source<'a> {
    /// The fields every match of this source carries.
    fn tag(&self, kind: &str, id: &str, name: &str) -> Value {
        let mut m = json!({"type": kind, "id": id, "name": name});
        if let Some((l, _)) = self.library {
            m["library"] = json!(l.id);
            m["libraryName"] = json!(l.name);
        }
        m
    }

    /// Whether this source offers asset `key`: a library's when it is published and not copied in.
    fn offers(&self, key: &str, published: impl Fn(&PublishedLibrary) -> bool, copies: &[ImportedRecord]) -> bool {
        self.library.is_none_or(|(l, lib)| published(lib) && !copies.iter().any(|r| r.library == l.id && r.key == key))
    }

    fn variables(&self, here: &'a Document) -> impl Iterator<Item = &'a Variable> + '_ {
        let copies = &here.libraries.variables;
        self.doc
            .variables
            .variables
            .iter()
            .filter(move |v| self.offers(&v.id, |lib| lib.manifest.variable(&v.id).is_some_and(|x| x.published), copies))
    }

    fn styles(&self, here: &'a Document) -> impl Iterator<Item = &'a Style> + '_ {
        let copies = &here.libraries.styles;
        self.doc.styles.iter().filter(move |st| self.offers(&st.id, |lib| lib.manifest.style(&st.id).is_some_and(|x| x.published), copies))
    }

    /// Style `st` as layer `id` would show it: its bound fields read in the layer's modes.
    fn style_kind<'s>(&self, here: &Document, st: &'s Style, id: NodeId) -> Cow<'s, StyleKind> {
        if st.bound.is_empty() { Cow::Borrowed(&st.kind) } else { Cow::Owned(resolved(&self.doc.variables, st, &self.modes(here, id))) }
    }

    /// Layer `id`'s modes as this source's collections know them (a library's through its copies
    /// here, which keep the library's mode ids).
    fn modes(&self, here: &Document, id: NodeId) -> BTreeMap<CollectionId, ModeId> {
        let modes = here.modes_for(id);
        let Some((l, _)) = self.library else { return modes };
        modes
            .into_iter()
            .filter_map(|(c, m)| here.libraries.collection_import(&c).filter(|r| r.library == l.id).map(|r| (r.key.clone(), m)))
            .collect()
    }
}

/// A property of a layer holding a hard-coded value.
struct Hardcoded {
    field: String,
    value: Val,
    /// The paint, when it is the whole fill or stroke list: only then can a paint style stand for
    /// it, as applying the style replaces the list.
    paint: Option<Paint>,
}

/// The chars of text layer `n` (its own style and its runs') when no text style is linked.
fn unstyled_text(n: &Node) -> Option<Vec<&TextStyle>> {
    let t = n.kind.text().filter(|_| n.styles.text.is_none())?;
    let all: Vec<&TextStyle> = std::iter::once(&t.style).chain(t.runs.iter().map(|r| &r.style)).collect();
    all.iter().all(|s| s.style_id.is_none()).then_some(all)
}

/// The unbound, unstyled values of layer `n`.
fn hardcoded(n: &Node) -> Vec<Hardcoded> {
    let mut out = Vec::new();
    // `keys`: every binding that sets the property.
    let mut number = |field: &str, x: f64, keys: &[&str]| {
        if x.is_finite() && keys.iter().all(|k| !n.bound.contains_key(*k)) {
            out.push(Hardcoded { field: field.to_string(), value: Val::Number(x), paint: None });
        }
    };
    if let Some(l) = &n.layout {
        if !l.main_align.is_auto_gap() {
            number("gap", l.gap, &["gap", "columnGap", "itemSpacing"]);
        }
        // Rows of a wrapping layout, a grid's row gap.
        if l.wrap || l.mode == LayoutMode::Grid {
            number("crossGap", l.cross_gap, &["crossGap", "rowGap", "counterAxisSpacing"]);
        }
        let sides = [
            ("paddingTop", "paddingVertical"),
            ("paddingRight", "paddingHorizontal"),
            ("paddingBottom", "paddingVertical"),
            ("paddingLeft", "paddingHorizontal"),
        ];
        for ((field, axis), x) in sides.into_iter().zip(l.padding) {
            number(field, x, &[field, axis, "padding"]);
        }
    }
    let corners = ["topLeftRadius", "topRightRadius", "bottomRightRadius", "bottomLeftRadius"];
    let r = n.corners.radii;
    if n.kind.has_corner_radius() {
        // One radius for the four corners while none of them is bound on its own.
        if r.iter().all(|x| *x == r[0]) && corners.iter().all(|c| !n.bound.contains_key(*c)) {
            number("cornerRadius", r[0], &["cornerRadius"]);
        } else if n.kind.has_independent_corners() {
            for (field, x) in corners.into_iter().zip(r) {
                number(field, x, &[field, "cornerRadius"]);
            }
        }
    }
    if let Some(all) = unstyled_text(n) {
        // A value is the layer's when every run has it.
        let same = |f: fn(&TextStyle) -> Option<f64>| {
            let first = f(all[0])?;
            all.iter().all(|s| f(s) == Some(first)).then_some(first)
        };
        let px_line = |s: &TextStyle| if let LineHeight::Pixels(x) = s.line_height { Some(x) } else { None };
        let px_spacing = |s: &TextStyle| if let LetterSpacing::Pixels(x) = s.letter_spacing { Some(x) } else { None };
        for (field, x) in [("fontSize", same(|s| Some(s.font_size))), ("lineHeight", same(px_line)), ("letterSpacing", same(px_spacing))] {
            if let Some(x) = x {
                number(field, x, &[field]);
            }
        }
    }
    let lists = [(BoundList::Fills, &n.fills, n.styles.fill.is_some()), (BoundList::Strokes, &n.strokes, n.styles.stroke.is_some())];
    for (list, paints, styled) in lists {
        for (i, p) in paints.iter().enumerate().filter(|_| !styled) {
            if let Some(value) = typed_color(p)
                && p.visible
                && paint_binding_key(n, list == BoundList::Fills, i).is_none()
            {
                out.push(Hardcoded { field: list.key(i, "color"), value, paint: (paints.len() == 1).then(|| p.clone()) });
            }
        }
    }
    out
}

/// A solid paint's colour with its typed alpha: what a colour variable or the colour of a style
/// stands for. An opacity set on its own is not part of it (see [`own_opacity`]).
fn typed_color(p: &Paint) -> Option<Val> {
    match &p.kind {
        PaintKind::Solid { color } => Some(Val::Color(color.with_alpha(color.a * p.color_alpha))),
        _ => None,
    }
}

/// The opacity a paint sets on its own, apart from its colour's typed alpha.
fn own_opacity(p: &Paint) -> f32 {
    if p.color_alpha > 0.0 { p.opacity / p.color_alpha } else { p.opacity }
}

/// The colours of `p` and of a paint style holding one solid paint that would paint like `p` but
/// for the colour: visible as `p` is, in the same blend mode, with the same opacity of its own
/// (applying the style replaces the paint, so only its colour may differ, within the tolerance).
fn style_color(kind: &StyleKind, p: &Paint) -> Option<(Val, Val)> {
    match kind {
        StyleKind::Paint { paints }
            if paints.len() == 1
                && paints[0].visible == p.visible
                && paints[0].blend == p.blend
                && (own_opacity(&paints[0]) - own_opacity(p)).abs() < 1e-4 =>
        {
            Some((typed_color(p)?, typed_color(&paints[0])?))
        }
        _ => None,
    }
}

/// The variables and colour styles of `sources` matching `h` on layer `n`, nearest first.
fn matches(here: &Document, sources: &[Source], n: &Node, h: &Hardcoded) -> Vec<Value> {
    let scope = field_scope(here, n.id, &h.field);
    let mut found: Vec<(f64, Value)> = Vec::new();
    let mut add = |d: f64, x: Val, mut m: Value| {
        m["value"] = x.json();
        m["exact"] = json!(d == 0.0);
        found.push((d, m));
    };
    for src in sources {
        let modes = src.modes(here, n.id);
        let vars = &src.doc.variables;
        for v in src.variables(here) {
            if !scope.is_none_or(|s| v.in_scope(s)) || !field_takes(here, n.id, &h.field, v.kind) {
                continue;
            }
            let Some(x) = vars.resolve(&v.id, &modes).as_ref().and_then(Val::of) else { continue };
            let Some(d) = h.value.distance(x) else { continue };
            let mut m = src.tag("variable", &v.id, &v.name);
            m["collection"] = json!(vars.collection_by_id(&v.collection).map_or(v.collection.as_str(), |c| c.name.as_str()));
            add(d, x, m);
        }
        if let Some(p) = &h.paint {
            for st in src.styles(here) {
                let Some((mine, x)) = style_color(&src.style_kind(here, st, n.id), p) else { continue };
                if let Some(d) = mine.distance(x) {
                    add(d, x, src.tag("style", &st.id, &st.name));
                }
            }
        }
    }
    // Stable: equally near matches keep this file's first.
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    found.into_iter().map(|(_, m)| m).collect()
}

/// The text styles of `sources` that unstyled text layer `n` shows already: every char's
/// typography and the paragraph formatting the style sets, with no variable bound to what the
/// style sets (applying it would drop the binding).
fn text_style_matches(here: &Document, sources: &[Source], n: &Node) -> Vec<Value> {
    let (Some(all), Some(t)) = (unstyled_text(n), n.kind.text()) else { return Vec::new() };
    let mut out = Vec::new();
    for src in sources {
        for st in src.styles(here) {
            let kind = src.style_kind(here, st, n.id);
            if let StyleKind::Text { style, paragraph } = kind.as_ref()
                && all.iter().all(|s| s.text_style_changes(style).is_empty())
                && t.shows_paragraph_style_in(0, t.char_count(), paragraph)
                && !n.bound.keys().any(|k| style_sets("textStyle", &kind, k))
            {
                let mut m = src.tag("style", &st.id, &st.name);
                m["exact"] = json!(true);
                out.push(m);
            }
        }
    }
    out
}

fn suggest(s: &mut Session, p: &Value) -> Result<Value> {
    let (scope, roots, ..) = crate::design::scope_of(s, "variable.suggest", p)?;
    // The enabled libraries this file can read (one that can't be read offers nothing).
    let links = s.doc()?.libraries.enabled.clone();
    let mut libs: Vec<(LibraryLink, Arc<PublishedLibrary>)> = Vec::new();
    for l in links {
        if let Ok(lib) = s.load_library(&l.path)
            && lib.manifest.id == l.id
        {
            libs.push((l, lib));
        }
    }
    let doc = s.doc()?;
    let mut sources = vec![Source { library: None, doc }];
    sources.extend(libs.iter().map(|(l, lib)| Source { library: Some((l, lib.as_ref())), doc: &lib.doc }));
    let mut out = Vec::new();
    for id in roots.iter().flat_map(|r| doc.subtree(*r)) {
        let Some(n) = doc.node(id).filter(|n| !matches!(n.kind, NodeKind::Page { .. })) else { continue };
        let mut row = |property: &str, value: Value, matches: Vec<Value>| {
            if !matches.is_empty() {
                out.push(json!({"node": id.0, "name": n.name, "property": property, "value": value, "matches": matches}));
            }
        };
        for h in hardcoded(n) {
            row(&h.field, h.value.json(), matches(doc, &sources, n, &h));
        }
        if let Some(t) = n.kind.text() {
            let st = &t.style;
            row(
                "textStyle",
                json!({"fontFamily": st.font_family, "fontStyle": st.font_style, "fontSize": st.font_size}),
                text_style_matches(doc, &sources, n),
            );
        }
    }
    Ok(json!({"scope": scope, "suggestions": out}))
}

#[cfg(test)]
mod tests;
