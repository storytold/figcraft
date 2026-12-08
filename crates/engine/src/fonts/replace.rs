//! Replacing a font the document uses with another (`font.replace`): typically a missing family,
//! from the Missing fonts window, with one that is installed. Every text layer (instance layers
//! included), styled range and text style set in the family takes the new one, in the style asked
//! or the new family's style closest to the one it had, in one undo step. Auto-sizing text then
//! measures its box in the new font.

use figcraft_doc::{NodeId, NodeKind, StyleKind, TextStyle};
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
/// when the family lists none).
fn swap(st: &mut TextStyle, to: &FontRef, styles: &[(String, u16)]) {
    let style = to.style.clone().or_else(|| closest_style(styles, st));
    st.font_family.clone_from(&to.family);
    if let Some(style) = style.filter(|s| *s != st.font_style) {
        st.set_font_style(style);
    }
}

/// `font.replace`: every text layer, styled range and text style set in `from` is set in `to`.
/// A layer or text style whose family comes from a variable keeps it: the variable sets it.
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
    let free = |bound: &std::collections::BTreeMap<String, figcraft_doc::VariableId>| !bound.contains_key("fontFamily");
    let layers: Vec<NodeId> = doc
        .nodes()
        .filter(|n| free(&n.bound))
        .filter(|n| matches!(&n.kind, NodeKind::Text(t) if from.sets(&t.style) || t.runs.iter().any(|r| from.sets(&r.style))))
        .map(|n| n.id)
        .collect();
    let mut restyled = Vec::new();
    for st in &mut doc.styles {
        if let StyleKind::Text { style, .. } = &mut st.kind
            && free(&st.bound)
            && from.sets(style)
        {
            swap(style, &to, &styles);
            restyled.push(st.id.clone());
        }
    }
    for id in &layers {
        if let Some(n) = doc.node_mut(*id)
            && let NodeKind::Text(t) = &mut n.kind
        {
            if from.sets(&t.style) {
                swap(&mut t.style, &to, &styles);
            }
            for r in &mut t.runs {
                if from.sets(&r.style) {
                    swap(&mut r.style, &to, &styles);
                }
            }
            t.normalize();
        }
    }
    if layers.is_empty() && restyled.is_empty() {
        let what = match &from.style {
            Some(style) => format!("{} {style}", from.family),
            None => from.family.clone(),
        };
        return Err(bad(CMD, format!("no text layer or text style is set in {what}")));
    }
    Ok(json!({"family": to.family, "layers": layers, "styles": restyled}))
}
