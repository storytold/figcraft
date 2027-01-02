//! Paints used by the selection, including descendants and effective text-range fills.
//! Targets name paint slots rather than colors: a live edit must not capture other slots when
//! its color happens to become equal to another selection color.

use std::collections::{BTreeMap, BTreeSet};

use figcraft_color::{Paint, PaintKind};
use figcraft_doc::{Collection, Document, Mode, NodeId, NodeKind, Style, StyleKind, Variable, VariableId, VariableType, VariableValue};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::cmd::lists::{BoundList, list_binding, rebind_edited_paint};
use crate::cmd::styles::{rebind_paint_alpha, unbind_slot};
use crate::params::{get, paint_of, parse, req_string, string, targets};
use crate::{CommandSpec, EngineError, Result, Session, bad, spec};

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PaintTarget {
    pub id: NodeId,
    pub fills: bool,
    pub index: usize,
    /// Character offsets, not byte offsets. None means the node's fill or stroke list.
    pub range: Option<(usize, usize)>,
}

impl PaintTarget {
    pub fn paints(&self, doc: &Document) -> Option<Vec<Paint>> {
        let n = doc.node(self.id)?;
        if let Some((start, end)) = self.range {
            let t = n.kind.text()?;
            if !self.fills || start > end || end > t.char_count() || (start == end && end != 0) {
                return None;
            }
            Some(t.style_at(start).fills.clone().unwrap_or_else(|| n.fills.clone()))
        } else {
            Some(if self.fills { n.fills.clone() } else { n.strokes.clone() })
        }
    }

    pub fn paint(&self, doc: &Document) -> Option<Paint> {
        self.paints(doc)?.get(self.index).cloned()
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct SelectionColor {
    pub paint: Paint,
    pub style: Option<String>,
    pub variable: Option<String>,
    pub targets: Vec<PaintTarget>,
}

/// Deterministic order, one target per slot even when a parent and child are both selected.
/// Images and patterns are assets rather than selection colors. Hidden paints are omitted.
pub fn collect(doc: &Document, ids: &[NodeId]) -> Vec<SelectionColor> {
    let mut groups: Vec<SelectionColor> = Vec::new();
    let mut seen = BTreeSet::new();
    let mut by_paint: BTreeMap<(Option<String>, Option<String>, String), usize> = BTreeMap::new();
    let mut pending: Vec<_> = ids.iter().rev().copied().collect();
    while let Some(id) = pending.pop() {
        if !seen.insert(id) {
            continue;
        }
        let Some(n) = doc.node(id) else { continue };
        if n.is_mask && !n.show_mask {
            continue;
        }
        if !matches!(n.kind, NodeKind::BooleanOp { .. }) {
            pending.extend(n.children.iter().rev().copied());
        }
        let mut add = |paints: &[Paint], fills: bool, range: Option<(usize, usize)>| {
            for (index, paint) in paints.iter().enumerate() {
                if !paint.visible || !matches!(paint.kind, PaintKind::Solid { .. } | PaintKind::Gradient(_)) {
                    continue;
                }
                let target = PaintTarget { id, fills, index, range };
                let inherited = range.is_none_or(|(start, _)| n.kind.text().is_some_and(|t| t.style_at(start).fills.is_none()));
                let style = inherited.then(|| if fills { n.styles.fill.clone() } else { n.styles.stroke.clone() }).flatten();
                let list = if fills { BoundList::Fills } else { BoundList::Strokes };
                let variable = inherited
                    .then(|| {
                        n.bound.iter().find_map(|(key, var)| {
                            list_binding(key).filter(|(l, i, field)| *l == list && *i == index && *field == "color").map(|_| var.clone())
                        })
                    })
                    .flatten();
                let Ok(value) = serde_json::to_string(paint) else { continue };
                let key = (style.clone(), variable.clone(), value);
                if let Some(index) = by_paint.get(&key).copied() {
                    if let Some(g) = groups.get_mut(index) {
                        g.targets.push(target);
                    }
                } else {
                    by_paint.insert(key, groups.len());
                    groups.push(SelectionColor { paint: paint.clone(), style, variable, targets: vec![target] });
                }
            }
        };
        if let NodeKind::Text(t) = &n.kind {
            let spans = t.spans();
            if spans.iter().all(|(_, _, style)| style.fills.is_none()) {
                add(&n.fills, true, None);
            } else {
                for (start, end, style) in spans {
                    add(style.fills.as_deref().unwrap_or(&n.fills), true, Some((start, end)));
                }
            }
        } else {
            add(&n.fills, true, None);
        }
        add(&n.strokes, false, None);
    }
    groups
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        spec!(
            "selection.colors",
            "Selection colors",
            "{ids?} → {colors: [{paint, targets}]}; includes descendants and text ranges",
            false,
            |s, p| { Ok(json!({"colors": collect(s.doc()?, &targets(s, p))})) }
        ),
        spec!("selection.setPaint", "Change selection color", "{targets: [{id, fills, index, range: [start,end] | null}], paint}", true, set_paint),
        spec!(
            "selection.applyColorStyle",
            "Apply selection color style",
            "{targets, style (id or name), library? (an enabled library: id, name or path; the style is then one it publishes, copied in linked and read-only)}; applies the color style to matching fill/stroke lists (text ranges keep typography)",
            true,
            apply_style
        ),
        spec!(
            "selection.createColorStyle",
            "Create selection color style",
            "{targets, name, description?} → {id}; makes a color style of the paint the targets share and applies it to them as selection.applyColorStyle does, keeping the variables bound to the paint; a name another style has, a target whose list holds other paints, or targets bound to different variables are refused",
            true,
            create_style
        ),
        spec!(
            "selection.bindColorVariable",
            "Apply selection color variable",
            "{targets, variable (id or name), library? (an enabled library: id, name or path; the variable is then one it publishes, copied in)}; binds the color variable to matching solid fill/stroke slots, replacing a color style there (text ranges with fills of their own take its value in the layer's modes)",
            true,
            bind_variable
        ),
        spec!(
            "selection.createColorVariable",
            "Create selection color variable",
            "{targets, collection? (a local collection: id or name; default: the first, else a new one), name? (default: the next free `Color n` there), description?} → {id, collection}; makes a color variable of the solid color the targets share (its alpha included, in every mode) and binds it to them as selection.bindColorVariable does; gradients and other paints, text ranges with fills of their own (they can't hold a binding), a name the collection has, or targets that no longer share one paint are refused",
            true,
            create_variable
        ),
        spec!(
            "selection.detachColor",
            "Detach selection color",
            "{targets}; unlinks the color style or variable of matching fill/stroke lists, keeping their values",
            true,
            detach
        ),
        spec!(
            "selection.selectColor",
            "Select layers with color",
            "{targets} → {ids}; selects the layers owning these paint slots",
            false,
            select_color
        ),
    ]
}

fn checked_targets(s: &Session, p: &Value, cmd: &str) -> Result<Vec<PaintTarget>> {
    let shape =
        |e: EngineError| bad(cmd, format!("`targets` is a list of paint slots as selection.colors lists them, {{id, fills, index, range}}: {e}"));
    let ts: Vec<PaintTarget> = parse(cmd, p, "targets").map_err(shape)?.ok_or_else(|| bad(cmd, "`targets` is required"))?;
    if ts.is_empty() {
        return Err(bad(cmd, "`targets` must not be empty"));
    }
    for t in &ts {
        if t.paint(s.doc()?).is_none() {
            return Err(bad(cmd, "a selection color target no longer exists"));
        }
    }
    Ok(ts)
}

fn set_paint(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "selection.setPaint";
    let targets = checked_targets(s, p, CMD)?;
    let paint = get(p, "paint").and_then(paint_of).ok_or_else(|| bad(CMD, "`paint` must be a paint"))?;
    for target in &targets {
        edit_slot(s.doc_mut()?, target, CMD, |slot| *slot = paint.clone())?;
    }
    Ok(json!({"ok": true}))
}

/// Edit the paint in `target`'s slot with `f`, writing it back as `selection.setPaint` does: a text
/// range takes the edited list as its own fills; a layer's list leaves its paint style, and the
/// variables bound to the paint detach only where the edit changed their value. Returns whether
/// the paint changed.
pub(crate) fn edit_slot(doc: &mut Document, target: &PaintTarget, cmd: &str, f: impl FnOnce(&mut Paint)) -> Result<bool> {
    let mut paints = target.paints(doc).ok_or_else(|| bad(cmd, "invalid target"))?;
    let Some(slot) = paints.get_mut(target.index) else { return Err(bad(cmd, "invalid paint index")) };
    let old = slot.clone();
    f(slot);
    if *slot == old {
        return Ok(false);
    }
    let n = doc.get_mut(target.id)?;
    // Variables detach only where the edit changed their value; range fills override the node's
    // paints, whose bindings still belong to the other characters.
    if let Some((start, end)) = target.range {
        if let NodeKind::Text(t) = &mut n.kind {
            t.restyle(start, end, |style| style.fills = Some(paints.clone()));
        }
        return Ok(true);
    }
    if target.fills {
        n.fills = paints;
        n.styles.fill = None;
    } else {
        n.strokes = paints;
        n.styles.stroke = None;
    }
    rebind_edited_paint(n, target.fills, target.index, &old);
    Ok(true)
}

/// Like [`edit_slot`], but a text range is edited span by span: each run of characters that share
/// a fill list keeps its own list and has `f` applied to its paint at the target's index, so
/// characters whose paints differ (another crop, adjustments, more fills) keep what is theirs.
/// Spans without a paint at that index are left alone. Returns whether a paint changed.
pub(crate) fn edit_spans(doc: &mut Document, target: &PaintTarget, cmd: &str, f: impl Fn(&mut Paint)) -> Result<bool> {
    let Some((start, end)) = target.range.filter(|(start, end)| start < end) else { return edit_slot(doc, target, cmd, f) };
    target.paints(doc).ok_or_else(|| bad(cmd, "invalid target"))?;
    let n = doc.get(target.id)?;
    let t = n.kind.text().ok_or_else(|| bad(cmd, "invalid target"))?;
    let mut edits = Vec::new();
    for (from, to, style) in t.spans() {
        let (from, to) = (from.max(start), to.min(end));
        if from >= to {
            continue;
        }
        let mut paints = style.fills.clone().unwrap_or_else(|| n.fills.clone());
        let Some(slot) = paints.get_mut(target.index) else { continue };
        let old = slot.clone();
        f(slot);
        if *slot != old {
            edits.push((from, to, paints));
        }
    }
    let changed = !edits.is_empty();
    if let NodeKind::Text(t) = &mut doc.get_mut(target.id)?.kind {
        for (from, to, paints) in edits {
            t.restyle(from, to, |style| style.fills = Some(paints.clone()));
        }
    }
    Ok(changed)
}

fn apply_style(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "selection.applyColorStyle";
    let targets = checked_targets(s, p, CMD)?;
    let name = req_string(CMD, p, "style")?;
    let name = if get(p, "library").is_some() { import_library_style(s, CMD, p, &name)? } else { name };
    let style = s.doc()?.style(&name).cloned().ok_or_else(|| bad(CMD, "no such color style"))?;
    if !matches!(style.kind, StyleKind::Paint { .. }) {
        return Err(bad(CMD, "a color style is required"));
    }
    link_style(s, &targets, &style)?;
    Ok(json!({"ok": true}))
}

/// Copy the color style `key` (id, else name) that the enabled library `library` publishes into the
/// document, linked and read-only, and return the copy's id.
fn import_library_style(s: &mut Session, cmd: &str, p: &Value, key: &str) -> Result<String> {
    let (link, lib) = crate::cmd::library::library(s, cmd, p)?;
    let published = |st: &&Style| lib.manifest.style(&st.id).is_some_and(|x| x.published);
    let styles = || lib.doc.styles.iter().filter(published);
    let style = styles()
        .find(|st| st.id == key)
        .or_else(|| styles().find(|st| st.name == key))
        .ok_or_else(|| bad(cmd, format!("\"{}\" publishes no style `{key}`", link.name)))?;
    if !matches!(style.kind, StyleKind::Paint { .. }) {
        return Err(bad(cmd, "a color style is required"));
    }
    let keys = BTreeSet::from([style.id.clone()]);
    crate::library::import_styles(s.doc_mut()?, &lib, &keys, false)
        .into_values()
        .next()
        .ok_or_else(|| EngineError::Other("the style didn't import".into()))
}

fn create_style(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "selection.createColorStyle";
    let targets = checked_targets(s, p, CMD)?;
    let doc = s.doc()?;
    let paint = targets.first().and_then(|t| t.paint(doc)).ok_or_else(|| bad(CMD, "a selection color target no longer exists"))?;
    if !matches!(paint.kind, PaintKind::Solid { .. } | PaintKind::Gradient(_)) {
        return Err(bad(CMD, "a solid or gradient paint is required"));
    }
    if targets.iter().any(|t| t.paint(doc).as_ref() != Some(&paint)) {
        return Err(bad(CMD, "the targets no longer share one paint"));
    }
    if let Some(why) = create_refusal(doc, &targets) {
        return Err(bad(CMD, why));
    }
    let name = crate::cmd::variables::clean_name(&req_string(CMD, p, "name")?).ok_or_else(|| bad(CMD, "name can't be empty"))?;
    if doc.styles.iter().any(|st| st.name == name) {
        return Err(bad(CMD, format!("a style named `{name}` already exists")));
    }
    let kind = StyleKind::Paint { paints: vec![paint] };
    let bound = targets.first().map(|t| target_bindings(doc, t, &kind)).unwrap_or_default();
    let doc = s.doc_mut()?;
    let id = doc.new_style_id();
    let style =
        Style { id: id.clone(), guid: figcraft_doc::NodeGuid::fresh(), name, description: string(p, "description").unwrap_or_default(), kind, bound };
    doc.styles.push(style.clone());
    link_style(s, &targets, &style)?;
    Ok(json!({"id": id}))
}

/// Why a color style can't be made from `targets` (`selection.createColorStyle`), if it can't: a
/// linked style replaces the whole fill or stroke list, so a target whose list holds other paints
/// would lose them. The new style takes over the variables bound to the paint, so targets bound to
/// different variables are refused too. The Selection colors menu leaves Create style out for such rows.
pub fn create_refusal(doc: &Document, targets: &[PaintTarget]) -> Option<&'static str> {
    if targets.iter().any(|t| t.paints(doc).is_none_or(|paints| paints.len() != 1)) {
        return Some("a style can only be made from a fill or stroke list that holds this one paint");
    }
    let paint = targets.first().and_then(|t| t.paint(doc))?;
    let kind = StyleKind::Paint { paints: vec![paint] };
    let mut bindings = targets.iter().map(|t| target_bindings(doc, t, &kind));
    let first = bindings.next()?;
    bindings.any(|b| b != first).then_some("the targets are bound to different variables")
}

/// The variable bindings a paint style of `kind` made from `target` takes over: those on the fill or
/// stroke list the target stands for. A text range with fills of its own holds none.
fn target_bindings(doc: &Document, target: &PaintTarget, kind: &StyleKind) -> BTreeMap<String, VariableId> {
    if list_field(doc, target).is_none() {
        return BTreeMap::new();
    }
    let field = if target.fills { "fillStyle" } else { "strokeStyle" };
    doc.node(target.id).map(|n| crate::style_vars::from_layer(n, field, kind)).unwrap_or_default()
}

/// Apply paint style `style` to every target: a fill or stroke list is linked to it; a text range
/// takes its resolved paints and keeps its typography.
fn link_style(s: &mut Session, targets: &[PaintTarget], style: &Style) -> Result<()> {
    for target in targets {
        if let Some((start, end)) = target.range {
            // Text ranges have typography-style links, not paint-style links. Copy resolved paint
            // values just as an explicit range fill does; never replace its font or size.
            let StyleKind::Paint { paints } = crate::style_vars::kind_for(s.doc()?, style, target.id).into_owned() else { continue };
            let n = s.doc_mut()?.get_mut(target.id)?;
            if let NodeKind::Text(t) = &mut n.kind {
                t.restyle(start, end, |st| st.fills = Some(paints.clone()));
            }
        } else {
            crate::cmd::styles::apply_style_ref(s.doc_mut()?, target.id, if target.fills { "fillStyle" } else { "strokeStyle" }, Some(&style.id))?;
        }
    }
    Ok(())
}

/// The binding key (`fills/<i>/color` or `strokes/<i>/color`) of the slot a target stands for, when the
/// target is the node's own list or a text range that shows the node's fills. Returns None for a range
/// with fills of its own, since those fills hold no link.
fn list_field(doc: &Document, target: &PaintTarget) -> Option<String> {
    if let Some((start, _)) = target.range
        && doc.node(target.id)?.kind.text()?.style_at(start).fills.is_some()
    {
        return None;
    }
    Some(slot_field(target))
}

/// The binding key of the paint slot `target` stands for: `fills/<i>/color` or `strokes/<i>/color`.
fn slot_field(target: &PaintTarget) -> String {
    let list = if target.fills { BoundList::Fills } else { BoundList::Strokes };
    format!("{}/{}/color", list.prefix(), target.index)
}

/// The variable scopes of the paint slots `targets` stand for, one for each slot that has one: a
/// color variable whose scopes cover them all is offered for the targets.
pub fn scopes(doc: &Document, targets: &[PaintTarget]) -> Vec<&'static str> {
    targets.iter().filter_map(|target| crate::cmd::variables::field_scope(doc, target.id, &slot_field(target))).collect()
}

/// Why `variable` can't be applied to `targets` (`selection.bindColorVariable`), if it can't: a
/// variable that isn't a color, or a gradient. Scopes don't refuse, as with `variable.bind`; they
/// only filter what the menu offers ([`in_scope`]).
pub fn bind_refusal(doc: &Document, targets: &[PaintTarget], variable: &str) -> Option<String> {
    let Some(var) = doc.variables.get(variable) else { return Some("no such variable".into()) };
    if var.kind != VariableType::Color {
        return Some("a color variable is required".into());
    }
    for target in targets {
        if !target.paint(doc).is_some_and(|paint| matches!(paint.kind, PaintKind::Solid { .. })) {
            return Some("color variables bind to solid paints".into());
        }
        let field = slot_field(target);
        if !crate::cmd::variables::field_takes(doc, target.id, &field, var.kind) {
            return Some(format!("`{field}` doesn't take a color variable"));
        }
    }
    None
}

/// Whether `variable`'s scopes cover every slot of `targets` (a variable hidden from pickers has
/// none), so the Selection colors menu offers it there.
pub fn in_scope(doc: &Document, targets: &[PaintTarget], variable: &str) -> bool {
    let Some(var) = doc.variables.get(variable) else { return false };
    scopes(doc, targets).into_iter().all(|scope| var.in_scope(scope))
}

fn bind_variable(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "selection.bindColorVariable";
    let targets = checked_targets(s, p, CMD)?;
    let name = req_string(CMD, p, "variable")?;
    let name = if get(p, "library").is_some() {
        let (lib, key) = crate::cmd::library::variable_arg(s, CMD, p, "variable")?;
        crate::cmd::library::import_variable(s, &lib, &key)?
    } else {
        name
    };
    let doc = s.doc()?;
    if let Some(why) = bind_refusal(doc, &targets, &name) {
        return Err(bad(CMD, why));
    }
    let vid = doc.variables.get(&name).map(|v| v.id.clone()).ok_or_else(|| bad(CMD, "no such variable"))?;
    for target in &targets {
        if let Some(field) = list_field(s.doc()?, target) {
            let n = s.doc_mut()?.get_mut(target.id)?;
            if target.fills {
                n.styles.fill = None;
            } else {
                n.styles.stroke = None;
            }
            if !unbind_slot(n, target.fills, target.index) {
                rebind_paint_alpha(&mut n.fills, &mut n.strokes, &field, true);
            }
            n.bound.insert(field, vid.clone());
            continue;
        }
        // A range's own fills can't hold a binding: they take the value, as a range edit does.
        let doc = s.doc()?;
        let Some(VariableValue::Color(color)) = doc.variables.resolve(&vid, &doc.modes_for(target.id)) else { continue };
        let mut paints = target.paints(doc).ok_or_else(|| bad(CMD, "invalid target"))?;
        let Some(slot) = paints.get_mut(target.index) else { return Err(bad(CMD, "invalid paint index")) };
        let own = if slot.color_alpha > 0.0 { (slot.opacity / slot.color_alpha).clamp(0.0, 1.0) } else { 1.0 };
        slot.kind = PaintKind::Solid { color: color.with_alpha(1.0) };
        slot.opacity = own * color.a;
        slot.color_alpha = color.a;
        let Some((start, end)) = target.range else { continue };
        if let NodeKind::Text(t) = &mut s.doc_mut()?.get_mut(target.id)?.kind {
            t.restyle(start, end, |style| style.fills = Some(paints.clone()));
        }
    }
    Ok(json!({"ok": true}))
}

/// Why a color variable can't be made from `targets` (`selection.createColorVariable`), if it can't:
/// a variable holds one solid color, so every target must still be that same solid paint, in a slot
/// that takes a color variable and can hold a binding: a text range with fills of its own can't, so
/// the new variable would bind nothing there. The style picker leaves Create variable out for such rows.
pub fn create_variable_refusal(doc: &Document, targets: &[PaintTarget]) -> Option<String> {
    let Some(paint) = targets.first().and_then(|t| t.paint(doc)) else { return Some("a selection color target no longer exists".into()) };
    if !matches!(paint.kind, PaintKind::Solid { .. }) {
        return Some("a color variable can only be made from solid paints".into());
    }
    if targets.iter().any(|t| t.paint(doc).as_ref() != Some(&paint)) {
        return Some("the targets no longer share one paint".into());
    }
    if targets.iter().any(|t| list_field(doc, t).is_none()) {
        return Some("a text range with fills of its own can't be bound to a variable".into());
    }
    targets.iter().map(slot_field).zip(targets).find_map(|(field, t)| {
        (!crate::cmd::variables::field_takes(doc, t.id, &field, VariableType::Color)).then(|| format!("`{field}` doesn't take a color variable"))
    })
}

/// `base N` with the smallest N no variable of `collection` is named.
fn next_variable_name(doc: &Document, collection: Option<&str>, base: &str) -> String {
    let taken = |n: &str| doc.variables.variables.iter().any(|v| Some(v.collection.as_str()) == collection && v.name == n);
    (1..).map(|n| format!("{base} {n}")).find(|n| !taken(n)).unwrap_or_else(|| base.to_string())
}

fn create_variable(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "selection.createColorVariable";
    let targets = checked_targets(s, p, CMD)?;
    let doc = s.doc()?;
    if let Some(why) = create_variable_refusal(doc, &targets) {
        return Err(bad(CMD, why));
    }
    let paint = targets.first().and_then(|t| t.paint(doc)).ok_or_else(|| bad(CMD, "a selection color target no longer exists"))?;
    let PaintKind::Solid { color } = paint.kind else { return Err(bad(CMD, "a color variable can only be made from solid paints")) };
    // The alpha the color carries: a bound variable's in the color itself, a typed color's in
    // `color_alpha` (see `Paint::solid`). An opacity of the paint's own stays on the paint.
    let value = VariableValue::Color(color.with_alpha(color.a * paint.color_alpha));
    let collection = match string(p, "collection") {
        Some(c) => Some(
            crate::library::local_collections(doc)
                .find(|x| x.id == c || x.name == c)
                .map(|x| x.id.clone())
                .ok_or_else(|| bad(CMD, format!("no local collection `{c}`")))?,
        ),
        None => crate::library::local_collections(doc).next().map(|x| x.id.clone()),
    };
    let name = match string(p, "name") {
        Some(n) => crate::cmd::variables::clean_name(&n).ok_or_else(|| bad(CMD, "name can't be empty"))?,
        None => next_variable_name(doc, collection.as_deref(), "Color"),
    };
    if doc.variables.variables.iter().any(|v| Some(v.collection.as_str()) == collection.as_deref() && v.name == name) {
        return Err(bad(CMD, format!("a variable named `{name}` already exists in this collection")));
    }
    let doc = s.doc_mut()?;
    let collection = match collection {
        Some(c) => c,
        None => {
            let name = (1..)
                .map(|k| if k == 1 { "Collection".to_string() } else { format!("Collection {k}") })
                .find(|n| doc.variables.collections.iter().all(|c| &c.name != n))
                .unwrap_or_else(|| "Collection".into());
            let id = doc.new_collection_id();
            let modes = vec![Mode { id: format!("{id}/mode1"), name: "Mode 1".into() }];
            doc.variables.collections.push(Collection { id: id.clone(), guid: figcraft_doc::NodeGuid::fresh(), name, modes, extends: None });
            id
        }
    };
    let modes = doc.variables.collection_by_id(&collection).map(|c| c.modes.clone()).unwrap_or_default();
    let id = doc.new_variable_id();
    doc.variables.variables.push(Variable {
        id: id.clone(),
        name,
        collection: collection.clone(),
        kind: VariableType::Color,
        values: modes.into_iter().map(|m| (m.id, value.clone())).collect(),
        description: string(p, "description").unwrap_or_default(),
        scopes: None,
        hidden_from_publishing: false,
        extends: None,
        overrides: Default::default(),
        code_syntax: Default::default(),
    });
    bind_variable(s, &json!({"targets": targets, "variable": id}))?;
    Ok(json!({"id": id, "collection": collection}))
}

fn detach(s: &mut Session, p: &Value) -> Result<Value> {
    let targets = checked_targets(s, p, "selection.detachColor")?;
    for target in &targets {
        let Some(field) = list_field(s.doc()?, target) else { continue };
        let n = s.doc_mut()?.get_mut(target.id)?;
        if target.fills {
            n.styles.fill = None;
        } else {
            n.styles.stroke = None;
        }
        if unbind_slot(n, target.fills, target.index) {
            rebind_paint_alpha(&mut n.fills, &mut n.strokes, &field, false);
        }
    }
    Ok(json!({"ok": true}))
}

fn select_color(s: &mut Session, p: &Value) -> Result<Value> {
    let ts = checked_targets(s, p, "selection.selectColor")?;
    let ids: Vec<_> = ts.iter().map(|t| t.id).collect::<BTreeSet<_>>().into_iter().collect();
    crate::cmd::edit::select_and_page(s, ids.clone())?;
    Ok(json!({"ids": ids}))
}
