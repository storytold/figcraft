//! Replacing a font the document uses with another (`font.replace`): typically a missing family,
//! from the Missing fonts window, with one that is installed. Every text layer (instance layers
//! included), styled range and text style set in the family takes the new one, in the style asked
//! or the new family's style closest to the one it had, in one undo step. Auto-sizing text then
//! measures its box in the new font.

use std::collections::{BTreeMap, BTreeSet};

use figcraft_doc::{Document, ModeId, NodeId, NodeKind, StyleKind, TextStyle, Variable, VariableId, VariableValue, Variables};
use serde_json::{Value, json};

use crate::params::get;
use crate::{Result, Session, bad};

const CMD: &str = "font.replace";

/// A family, and the one style of it when given.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FontRef {
    pub family: String,
    pub style: Option<String>,
}

impl FontRef {
    /// `{family, style?}`, or a family name on its own.
    fn of(p: &Value, key: &str) -> Result<Self> {
        let v = get(p, key).ok_or_else(|| bad(CMD, format!("`{key}` is required: {{family, style?}}")))?;
        let (family, style) = match v {
            Value::String(f) => (Some(f.as_str()), None),
            Value::Object(o) => {
                let text = |k: &str| match o.get(k) {
                    None | Some(Value::Null) => Ok(None),
                    Some(Value::String(s)) => Ok(Some(s.as_str())),
                    Some(_) => Err(bad(CMD, format!("`{key}.{k}` must be a string"))),
                };
                if let Some(other) = o.keys().find(|k| !matches!(k.as_str(), "family" | "style")) {
                    return Err(bad(CMD, format!("`{key}` takes family and style, not `{other}`")));
                }
                (text("family")?, text("style")?)
            }
            _ => return Err(bad(CMD, format!("`{key}` must be {{family, style?}} or a family name"))),
        };
        let family = family.map(str::trim).filter(|f| !f.is_empty()).ok_or_else(|| bad(CMD, format!("`{key}.family` is required")))?;
        let style = style.map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
        Ok(Self { family: family.to_string(), style })
    }

    /// Whether chars in `st` are set in this font (any case; any style when none is given).
    fn sets(&self, st: &TextStyle) -> bool {
        st.font_family.trim().eq_ignore_ascii_case(&self.family) && self.style.as_ref().is_none_or(|s| st.font_style.trim().eq_ignore_ascii_case(s))
    }
}

fn italic_name(style: &str) -> bool {
    let s = style.to_ascii_lowercase();
    s.contains("italic") || s.contains("oblique")
}

/// The style of `styles` (name, weight) closest to `st`'s: the same name (any case), else the same
/// slant with the nearest weight, else the nearest weight. `None` when there are none to pick from.
pub fn closest_style(styles: &[(String, u16)], st: &TextStyle) -> Option<String> {
    if let Some((name, _)) = styles.iter().find(|(name, _)| name.eq_ignore_ascii_case(st.font_style.trim())) {
        return Some(name.clone());
    }
    let (weight, italic) = (i32::from(st.weight()), st.italic());
    styles.iter().min_by_key(|(name, w)| (italic_name(name) != italic, (i32::from(*w) - weight).abs())).map(|(name, _)| name.clone())
}

/// Set `st` in `to`: its family, and the style asked or the closest one `styles` has (its own name
/// when the family lists none). Where a variable sets the style (`style_bound`: a `fontStyle` or
/// `fontWeight` binding) the style stays the variable's; returns false when `to` can't show it as
/// asked: the family lacks it, or another style was asked for.
fn swap(st: &mut TextStyle, to: &FontRef, styles: &[(String, u16)], style_bound: bool) -> bool {
    st.font_family.clone_from(&to.family);
    if style_bound {
        let has = styles.is_empty() || styles.iter().any(|(name, _)| name.eq_ignore_ascii_case(st.font_style.trim()));
        return has && to.style.as_ref().is_none_or(|s| s.eq_ignore_ascii_case(st.font_style.trim()));
    }
    let style = to.style.clone().or_else(|| closest_style(styles, st));
    if let Some(style) = style.filter(|s| *s != st.font_style) {
        st.set_font_style(style);
    }
    true
}

/// Whether a variable sets the style of a layer or text style bound by `bound`.
fn style_bound(bound: &BTreeMap<String, VariableId>) -> bool {
    bound.contains_key("fontStyle") || bound.contains_key("fontWeight")
}

/// `font.replace`: every text layer, styled range and text style set in `from` is set in `to`, and
/// the font family variables holding `from` hold `to`. Read-only library copies keep it (reported).
pub(super) fn replace(s: &mut Session, p: &Value) -> Result<Value> {
    let from = FontRef::of(p, "from")?;
    let to = FontRef::of(p, "to")?;
    if !figcraft_text::has_family(&to.family) {
        return Err(bad(CMD, format!("{} isn't installed: replace a font with one this computer has", to.family)));
    }
    let styles = figcraft_text::family_style_weights(&to.family);
    if let Some(style) = &to.style
        && !styles.is_empty()
        && !styles.iter().any(|(name, _)| name.eq_ignore_ascii_case(style))
    {
        let names: Vec<&str> = styles.iter().map(|(name, _)| name.as_str()).collect();
        return Err(bad(CMD, format!("{} has no style {style}: it has {}", to.family, names.join(", "))));
    }
    // The installed spelling of the style asked for.
    let to = FontRef {
        style: to.style.map(|st| styles.iter().find(|(name, _)| name.eq_ignore_ascii_case(&st)).map(|(name, _)| name.clone()).unwrap_or(st)),
        ..to
    };
    // The same family in the same style (or the closest, which is its own) changes nothing.
    let same_style = match (&from.style, &to.style) {
        (_, None) => true,
        (Some(f), Some(t)) => f.eq_ignore_ascii_case(t),
        (None, Some(_)) => false,
    };
    if from.family.eq_ignore_ascii_case(&to.family) && same_style {
        return Err(bad(CMD, format!("{} is already set in {}", from.family, to.family)));
    }
    let doc = s.doc_mut()?;
    // The variables that set a family (bound to `fontFamily` by a layer or text style, and those
    // they alias) holding `from` in some mode. They change with it, except library copies (read-only)
    // and, when only one style is replaced, every one: a family variable sets all the styles.
    let bound = doc.nodes().map(|n| &n.bound).chain(doc.styles.iter().map(|st| &st.bound));
    let family_vars: BTreeSet<String> = bound.filter_map(|b| b.get("fontFamily")).flat_map(|v| aliased(&doc.variables, v)).collect();
    let holds_from =
        |v: &Variable| v.values.values().any(|val| matches!(val, VariableValue::String(f) if f.trim().eq_ignore_ascii_case(&from.family)));
    let (vars, kept_vars): (Vec<String>, Vec<String>) = doc
        .variables
        .variables
        .iter()
        .filter(|v| family_vars.contains(&v.id) && holds_from(v))
        .map(|v| v.id.clone())
        .partition(|id| from.style.is_none() && doc.libraries.variable_import(id).is_none());
    // A layer or text style bound to a family variable follows the replacement unless one of the
    // variables it reads keeps `from`.
    let follows =
        |b: &BTreeMap<String, VariableId>| b.get("fontFamily").is_none_or(|v| aliased(&doc.variables, v).iter().all(|id| !kept_vars.contains(id)));
    let mut layers = Vec::new();
    let mut kept_layers = Vec::new();
    for n in doc.nodes() {
        if matches!(&n.kind, NodeKind::Text(t) if from.sets(&t.style) || t.runs.iter().any(|r| from.sets(&r.style))) {
            // Library copies are read-only: they change when the library publishes the change.
            if doc.is_remote(n.id) || !follows(&n.bound) { kept_layers.push(n.id) } else { layers.push(n.id) }
        }
    }
    let kept_styles: Vec<String> = doc
        .styles
        .iter()
        .filter(|st| matches!(&st.kind, StyleKind::Text { style, .. } if from.sets(style)))
        .filter(|st| doc.libraries.style_import(&st.id).is_some() || !follows(&st.bound))
        .map(|st| st.id.clone())
        .collect();
    let mut edited = Vec::new();
    for (var, mode, overridden) in value_edits(doc, &vars, &from.family) {
        if let Some(v) = doc.variables.variables.iter_mut().find(|v| v.id == var) {
            v.values.insert(mode.clone(), VariableValue::String(to.family.clone()));
            if overridden {
                v.overrides.insert(mode);
            }
        }
        if !edited.contains(&var) {
            edited.push(var);
        }
    }
    let vars = edited;
    // Those whose style a variable sets and the new family can't show as asked.
    let (mut style_layers, mut style_styles) = (Vec::new(), Vec::new());
    let mut restyled = Vec::new();
    for st in &mut doc.styles {
        let bound = style_bound(&st.bound);
        if let StyleKind::Text { style, .. } = &mut st.kind
            && from.sets(style)
            && !kept_styles.contains(&st.id)
        {
            if !swap(style, &to, &styles, bound) {
                style_styles.push(st.id.clone());
            }
            restyled.push(st.id.clone());
        }
    }
    for id in &layers {
        if let Some(n) = doc.node_mut(*id) {
            let bound = style_bound(&n.bound);
            if let NodeKind::Text(t) = &mut n.kind {
                let mut shown = true;
                if from.sets(&t.style) {
                    shown &= swap(&mut t.style, &to, &styles, bound);
                }
                for r in &mut t.runs {
                    if from.sets(&r.style) {
                        shown &= swap(&mut r.style, &to, &styles, bound);
                    }
                }
                t.normalize();
                if !shown {
                    style_layers.push(*id);
                }
            }
        }
    }
    let what = match &from.style {
        Some(style) => format!("{} {style}", from.family),
        None => from.family.clone(),
    };
    if layers.is_empty() && restyled.is_empty() && vars.is_empty() {
        if kept_layers.is_empty() && kept_styles.is_empty() && kept_vars.is_empty() {
            return Err(bad(CMD, format!("no text layer, text style or font variable is set in {what}")));
        }
        return Err(bad(CMD, format!("{what} is set only where it can't be replaced here: {}", kept(&kept_layers, &kept_styles, &kept_vars))));
    }
    let mut r = json!({"family": to.family, "layers": layers, "styles": restyled, "variables": vars});
    if !(kept_layers.is_empty() && kept_styles.is_empty() && kept_vars.is_empty()) {
        r["kept"] = json!({
            "layers": kept_layers,
            "styles": kept_styles,
            "variables": kept_vars,
            "why": kept(&kept_layers, &kept_styles, &kept_vars),
        });
    }
    if !(style_layers.is_empty() && style_styles.is_empty()) {
        let why = format!(
            "a font style or weight variable sets their style, which {} doesn't have{}: change the variable to a style it has",
            to.family,
            to.style.as_ref().map(|s| format!(" as {s}")).unwrap_or_default()
        );
        r["styleFromVariable"] = json!({"layers": style_layers, "styles": style_styles, "why": why});
    }
    Ok(r)
}

/// Where each value of variables `vars` holding `family` is written: (variable, mode, whether it
/// becomes an override). A mode an inheriting variable (of an extended collection) doesn't
/// override takes its value from the variable it inherits from, so the value changes there,
/// up the chain, and the inheriting ones keep following it. Where that variable is a read-only
/// library copy, the inheriting variable overrides the mode instead.
fn value_edits(doc: &Document, vars: &[String], family: &str) -> Vec<(VariableId, ModeId, bool)> {
    let variables = &doc.variables;
    let mut edits = Vec::new();
    for v in vars.iter().filter_map(|id| variables.get_by_id(id)) {
        for (mode, val) in &v.values {
            if !matches!(val, VariableValue::String(f) if f.trim().eq_ignore_ascii_case(family)) {
                continue;
            }
            let (mut at, mut overridden) = (v, false);
            let mut seen = vec![v.id.as_str()];
            while let Some(parent) = at.extends.as_deref().filter(|_| !at.overrides.contains(mode)) {
                // A loop of extensions inherits nothing.
                if seen.contains(&parent) {
                    break;
                }
                seen.push(parent);
                match variables.get_by_id(parent) {
                    Some(p) if doc.libraries.variable_import(&p.id).is_some() => {
                        overridden = true;
                        break;
                    }
                    Some(p) => at = p,
                    None => break,
                }
            }
            let edit = (at.id.clone(), mode.clone(), overridden);
            if !edits.contains(&edit) {
                edits.push(edit);
            }
        }
    }
    edits
}

/// The variables `id` reads: itself and those it aliases, each once.
fn aliased(vars: &Variables, id: &str) -> Vec<String> {
    let mut seen = Vec::new();
    let mut todo = vec![id.to_string()];
    while let Some(id) = todo.pop() {
        if seen.contains(&id) {
            continue;
        }
        if let Some(var) = vars.get_by_id(&id) {
            todo.extend(var.values.values().filter_map(|v| if let VariableValue::Alias(a) = v { Some(a.clone()) } else { None }));
        }
        seen.push(id);
    }
    seen
}

/// What kept the font, for a person: library copies are read-only, and a family variable sets
/// every style of the family.
fn kept(layers: &[NodeId], styles: &[String], vars: &[String]) -> String {
    let mut parts = Vec::new();
    if !layers.is_empty() {
        parts.push(format!("{} text layers (library copies, or bound to a font variable that keeps it)", layers.len()));
    }
    if !styles.is_empty() {
        parts.push(format!("{} text styles (from a library, or bound to a font variable that keeps it)", styles.len()));
    }
    if !vars.is_empty() {
        parts.push(format!("{} font family variables (from a library, or a style was named: a family variable sets every style)", vars.len()));
    }
    parts.join("; ")
}
