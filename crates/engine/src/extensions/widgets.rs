//! Widgets: layers on the canvas that a plugin draws (plugin API 3). A widget is a frame owned by
//! its plugin: the plugin describes it ([`WidgetRender`]: frames with auto layout, text, shapes and
//! images) and FigCraft builds the layers inside it, locked, so the widget moves as one layer.
//! Each widget keeps its plugin's id and a small state (a JSON object) in its own layer data, so it
//! is saved, copied, undone, exported and synced in a live session like any layer. Clicking a part
//! of it the plugin named as a target calls the plugin back with that state, in a fresh sandbox
//! (deterministic: the state is all it remembers), as one undo step; the plugin hands back the new
//! state and layers. A callback can only rebuild its own widget; other layers change only through
//! the commands its manifest permits. Since API 4 a text layer can be an editable field (edited on
//! the canvas like any text, or with `widget.setText`: the value goes into the state under the
//! field's name and the plugin is called back), and a widget can have a small property menu
//! (actions, toggles, a colour from a few) shown while it's selected (`widget.menu`). Since API 5 a
//! callback can open the plugin's panel, whose callbacks get the widget and can redraw it
//! ([`panel_callback`]). Since API 13 a callback can ask to be called back once more after a delay
//! (a timer: [`PendingTimer`], fired by [`Session::widget_timers_tick`] or `widget.fireTimers`).
//! Since API 14 a field can have a placeholder (drawn dimmer while it's empty, never its value), a
//! `maxLength` and `singleLine` ([`field_options`]), which typing on the canvas and
//! `widget.setText` both keep. See `docs/plugins.md`.

use std::time::Duration;

use figcraft_color::{ImageScaleMode, Paint};
use figcraft_doc::{Document, Node, NodeId, NodeKind, TextData};
use figcraft_geom::{Affine, Point};
use figcraft_plugin::widget::{MAX_IMAGE_BYTES, MAX_NODES, MAX_STATE_BYTES, MAX_TIMERS, check_menu, check_state, clean_field};
pub use figcraft_plugin::{FieldOptions, MenuItem, MenuKind};
use figcraft_plugin::{Instance, Manifest, RunOutput, UiChange, WidgetHover, WidgetKind, WidgetNode, WidgetRender, WidgetTimer};
use serde_json::{Map, Value, json};
use web_time::Instant;

use crate::cmd::CommandSpec;
use crate::params::{id, num, string};
use crate::plugins::{InstalledPlugin, call_plugin, close_panel, installed, limits, module_of, open_panel, output_error, plugin_error};
use crate::{Result, Session, bad, spec};

/// Layer data FigCraft keeps for widgets starts with this; plugins can't write it.
pub const DATA_PREFIX: &str = "figcraft.widget";
/// On a widget's own layer: its plugin's id, and its state (JSON).
const PLUGIN: &str = "figcraft.widget";
const STATE: &str = "figcraft.widget.state";
/// On a widget's own layer: its property menu (JSON).
const MENU: &str = "figcraft.widget.menu";
/// On a layer inside a widget: the name its plugin gets when it's clicked.
const TARGET: &str = "figcraft.widget.target";
/// On a text layer inside a widget: the name of the editable field it is.
const FIELD: &str = "figcraft.widget.field";
/// On a widget or a layer inside one: how it looks while the pointer is over it (JSON).
const HOVER: &str = "figcraft.widget.hover";
/// On an editable field's text layer: its settings (API 14: placeholder, length, single line; JSON).
const FIELD_OPTIONS: &str = "figcraft.widget.field.options";
/// On an editable field's text layer while it shows its placeholder: the field is empty.
const PLACEHOLDER: &str = "figcraft.widget.field.placeholder";
/// A placeholder is drawn in the field's own colours at this share of their opacity.
const PLACEHOLDER_DIM: f32 = 0.5;
/// Images in a widget are at most this many pixels on a side.
const MAX_IMAGE_SIDE: u32 = 4096;
/// All images of one widget together are at most this many pixels once decoded (four of the largest).
const MAX_IMAGES_PIXELS: u64 = 4 * 4096 * 4096;

/// Whether `n` is a widget's own layer.
pub fn is_widget(n: &Node) -> bool {
    matches!(n.kind, NodeKind::Frame) && n.plugin_data.contains_key(PLUGIN)
}

/// The widget layer `id` is, or is inside (the innermost).
pub fn widget_of(doc: &Document, id: NodeId) -> Option<NodeId> {
    std::iter::once(id).chain(doc.ancestors(id)).find(|a| doc.node(*a).is_some_and(is_widget))
}

/// The part of a widget at page point `p` marked with layer data `key`, given the layer a click
/// there hits: the widget, the part and its name. The layers inside a widget are locked, so the
/// hit stops at the widget itself; the front-most part whose box holds the point wins.
fn part_at(doc: &Document, hit: NodeId, p: Point, key: &str) -> Option<(NodeId, NodeId, String)> {
    let w = widget_of(doc, hit)?;
    doc.subtree(w)
        .into_iter()
        .filter(|i| doc.world_bounds(*i).is_some_and(|b| b.contains(p)))
        .filter_map(|i| Some((w, i, doc.node(i).filter(|n| n.visible)?.plugin_data.get(key).cloned()?)))
        .last()
}

/// The clickable part of a widget at page point `p`, given the layer a click there hits: the widget
/// and its target.
pub fn target_at(doc: &Document, hit: NodeId, p: Point) -> Option<(NodeId, String)> {
    part_at(doc, hit, p, TARGET).map(|(w, _, t)| (w, t))
}

/// The editable text field of a widget at page point `p`, given the layer a click there hits: its
/// text layer.
pub fn field_at(doc: &Document, hit: NodeId, p: Point) -> Option<NodeId> {
    part_at(doc, hit, p, FIELD).map(|(_, f, _)| f).filter(|f| field_of(doc, *f).is_some())
}

/// The widget and field name text layer `id` is the editable field of.
pub fn field_of(doc: &Document, id: NodeId) -> Option<(NodeId, String)> {
    let field = doc.node(id).filter(|n| matches!(n.kind, NodeKind::Text(_)))?.plugin_data.get(FIELD)?.clone();
    Some((widget_of(doc, id)?, field))
}

/// The settings of editable field `id` (a text layer): none when it has none or they're unusable
/// (they may come from a file).
pub fn field_options(doc: &Document, id: NodeId) -> FieldOptions {
    doc.node(id)
        .and_then(|n| n.plugin_data.get(FIELD_OPTIONS))
        .filter(|s| s.len() <= MAX_STATE_BYTES)
        .and_then(|s| serde_json::from_str::<FieldOptions>(s).ok())
        .filter(|o| o.check().is_ok())
        .unwrap_or_default()
}

/// The text layers inside widget `w` that show its field `field`.
fn field_layers(doc: &Document, w: NodeId, field: &str) -> Vec<NodeId> {
    doc.subtree(w)
        .into_iter()
        .filter(|l| doc.node(*l).is_some_and(|n| n.plugin_data.get(FIELD).is_some_and(|f| f == field) && matches!(n.kind, NodeKind::Text(_))))
        .collect()
}

/// Where editable field `id` (a text layer) is in its widget: the widget, the field's name and
/// which of the layers showing that field it is. It names the field across a redraw, which makes
/// new layers.
pub fn field_place(doc: &Document, id: NodeId) -> Option<(NodeId, String, usize)> {
    let (w, field) = field_of(doc, id)?;
    let nth = field_layers(doc, w, &field).iter().position(|l| *l == id)?;
    Some((w, field, nth))
}

/// The text layer at `place` (see [`field_place`]) as widget `w` is now.
pub fn field_layer(doc: &Document, (w, field, nth): (NodeId, &str, usize)) -> Option<NodeId> {
    field_layers(doc, w, field).get(nth).copied().filter(|l| field_of(doc, *l).is_some())
}

/// The settings layers `layers` of one field take a value under: a single line when any of them is
/// one and the shortest `maxLength` of them, so no layer gets a value its own settings refuse (a
/// plugin can't describe a field whose layers differ, but a file can carry anything). The
/// placeholder is `own`'s, the layer being edited.
fn strictest(doc: &Document, layers: &[NodeId], own: Option<NodeId>) -> FieldOptions {
    let mut o = own.map(|l| field_options(doc, l)).unwrap_or_default();
    for l in layers {
        let each = field_options(doc, *l);
        o.single_line |= each.single_line;
        o.max_length = match (o.max_length, each.max_length) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
    }
    o
}

/// The settings typing into editable field `id` (a text layer) keeps: its own, made as strict as
/// those of the other layers showing the same field.
pub fn field_limits(doc: &Document, id: NodeId) -> FieldOptions {
    match field_of(doc, id) {
        Some((w, field)) => strictest(doc, &field_layers(doc, w, &field), Some(id)),
        None => field_options(doc, id),
    }
}

/// The value editable field `id` shows: its text, or nothing while it shows its placeholder.
pub fn field_value(doc: &Document, id: NodeId) -> Option<String> {
    let n = doc.node(id)?;
    let t = n.kind.text()?;
    Some(if n.plugin_data.contains_key(PLACEHOLDER) { String::new() } else { t.characters.clone() })
}

/// Show `value` in editable field `id`, or its placeholder (in its colours, dimmer) when `value` is
/// empty and it has one. The placeholder is only drawn: the field's value stays empty.
pub(crate) fn show_value(doc: &mut Document, id: NodeId, value: &str, cmd: &str) -> Result<()> {
    let placeholder = field_options(doc, id).placeholder;
    let shows = value.is_empty() && !placeholder.is_empty();
    let text = Map::from_iter([("characters".to_string(), Value::String(if shows { placeholder } else { value.to_string() }))]);
    crate::cmd::props::apply(cmd, doc, id, &text)?;
    let n = doc.get_mut(id)?;
    let dim: Option<Vec<Paint>> = shows.then(|| n.fills.iter().map(|p| Paint { opacity: p.opacity * PLACEHOLDER_DIM, ..p.clone() }).collect());
    let was = if shows { n.plugin_data.insert(PLACEHOLDER.into(), "1".into()) } else { n.plugin_data.remove(PLACEHOLDER) };
    if let NodeKind::Text(t) = &mut n.kind
        && (shows || was.is_some())
    {
        let len = t.char_count();
        t.restyle(0, len, |s| s.fills.clone_from(&dim));
    }
    Ok(())
}

/// Take the placeholder out of editable field `id` when it shows it, so typing starts in an empty
/// field in the field's own colours. Whether it showed one.
pub(crate) fn clear_placeholder(doc: &mut Document, id: NodeId) -> bool {
    let Ok(n) = doc.get_mut(id) else { return false };
    if n.plugin_data.remove(PLACEHOLDER).is_none() {
        return false;
    }
    if let NodeKind::Text(t) = &mut n.kind {
        let len = t.char_count();
        t.replace_range(0, len, "");
        t.restyle(0, 0, |s| s.fills = None);
    }
    true
}

/// The layers of a widget under page point `p` that change while the pointer is over them (the
/// widget itself among them), given the layer the pointer hits, outermost first.
pub fn hovered_at(doc: &Document, hit: NodeId, p: Point) -> Vec<NodeId> {
    let Some(w) = widget_of(doc, hit) else { return Vec::new() };
    doc.subtree(w)
        .into_iter()
        .filter(|i| doc.node(*i).is_some_and(|n| n.visible && n.plugin_data.contains_key(HOVER)))
        .filter(|i| doc.world_bounds(*i).is_some_and(|b| b.contains(p)))
        .collect()
}

/// What layer `n` sets while the pointer is over it, as `node.set` properties (none when it has no
/// usable hover style: the layer data may come from a file).
fn hover_props(n: &Node) -> Option<Map<String, Value>> {
    let text = n.plugin_data.get(HOVER).filter(|s| s.len() <= MAX_STATE_BYTES)?;
    let mut h: WidgetHover = serde_json::from_str(text).ok()?;
    h.check(if matches!(n.kind, NodeKind::Text(_)) { WidgetKind::Text } else { WidgetKind::Rectangle }).ok()?;
    let mut p = Map::new();
    if let Some(c) = h.fill.or(h.color) {
        p.insert("fills".into(), json!([c]));
    }
    if let Some(c) = h.stroke {
        p.insert("strokes".into(), json!([c]));
    }
    if let Some(o) = h.opacity {
        p.insert("opacity".into(), json!(o));
    }
    Some(p)
}

impl Session {
    /// Show the hover styles of widget layers `ids` as a live preview (none: end the one showing):
    /// nothing is undone, saved or sent to a live session, and the next command puts the document
    /// back first. Layers without a hover style are left as they are.
    pub fn widget_hover(&mut self, ids: &[NodeId]) -> Result<bool> {
        let cmd = "widget.hover";
        crate::textpreview::end(self);
        let doc = self.doc()?;
        let changes: Vec<(NodeId, Map<String, Value>)> =
            ids.iter().filter(|i| widget_of(doc, **i).is_some()).filter_map(|i| Some((*i, hover_props(doc.node(*i)?)?))).collect();
        if changes.is_empty() {
            return Ok(false);
        }
        crate::textpreview::show_change(self, cmd, |doc| changes.iter().try_for_each(|(id, p)| crate::cmd::props::apply(cmd, doc, *id, p)))?;
        Ok(true)
    }
}

/// Widget `w`'s property menu (empty when it has none or it's unusable: it may come from a file).
pub fn menu_of(doc: &Document, w: NodeId) -> Vec<MenuItem> {
    doc.node(w)
        .and_then(|n| n.plugin_data.get(MENU))
        .filter(|s| s.len() <= MAX_STATE_BYTES)
        .and_then(|s| serde_json::from_str::<Vec<MenuItem>>(s).ok())
        .and_then(|mut m| check_menu(&mut m).is_ok().then_some(m))
        .unwrap_or_default()
}

/// A widget's state (an empty object when it has none or it's unusable).
fn state_of(doc: &Document, w: NodeId) -> Map<String, Value> {
    doc.node(w)
        .and_then(|n| n.plugin_data.get(STATE))
        .filter(|s| s.len() <= MAX_STATE_BYTES)
        .and_then(|s| serde_json::from_str::<Value>(s).ok())
        .and_then(|v| match v {
            Value::Object(m) => Some(m),
            _ => None,
        })
        .unwrap_or_default()
}

/// The names of the parts inside widget `w` marked with layer data `key` (its targets or its
/// fields), each once, in layer order.
fn names(doc: &Document, w: NodeId, key: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for t in doc.subtree(w).into_iter().filter_map(|i| doc.node(i)?.plugin_data.get(key).cloned()) {
        if seen.insert(t.clone()) {
            out.push(t);
        }
    }
    out
}

/// Installed widget plugin `plugin`, its manifest checked again (the preferences may have been
/// edited by hand).
fn widget_plugin(s: &Session, cmd: &str, plugin: &str) -> Result<InstalledPlugin> {
    let mut p = installed(s, cmd, plugin)?.clone();
    p.manifest = Manifest::from_value(&json!(p.manifest)).map_err(|e| bad(cmd, e))?;
    if !p.manifest.widget {
        return Err(bad(cmd, format!("{} doesn't draw a widget", p.manifest.name)));
    }
    Ok(p)
}

/// Call widget `w`'s plugin `p` back (`event`: what happened, a click, an edit or a menu item;
/// none when it's inserted) and build what it hands back. Part of the caller's undo step; a failure
/// rolls the whole step back.
fn callback(s: &mut Session, p: &InstalledPlugin, w: NodeId, event: Option<Value>, fuel: Option<f64>) -> Result<RunOutput> {
    let m = &p.manifest;
    let wasm = module_of(s, p)?;
    let inserting = event.is_none();
    let state = state_of(s.doc()?, w);
    let input = crate::plugins::with_clock(
        m.api,
        json!({"api": m.api, "command": "widget", "params": {}, "selection": s.selection(), "widget": {"id": w, "state": state, "event": event}}),
    );
    let mut instance = Instance::new(&wasm, &limits(fuel)).map_err(|e| plugin_error(s, &m.name, e))?;
    let file = s.ds()?.uid;
    let mut out = call_plugin(s, m, &m.name, &mut instance, &input.to_string()).map_err(|(e, _)| e)?;
    let drawn = match out.widget.take() {
        Some(r) if m.api < 4 && r.uses_api_4() => Err(bad("widget.render", format!("{}: fields and menus need plugin API 4", m.name))),
        Some(r) if m.api < 6 && r.uses_api_6() => Err(bad("widget.render", format!("{}: lines and SVG need plugin API 6", m.name))),
        Some(r) if m.api < 14 && r.uses_api_14() => {
            Err(bad("widget.render", format!("{}: a field's placeholder, maxLength and singleLine need plugin API 14", m.name)))
        }
        Some(r) => build(s, &m.id, w, &r),
        None if inserting => Err(bad("widget.insert", format!("{} drew no widget", m.name))),
        None => Ok(()),
    };
    drawn.and_then(|()| schedule(s, m, w, std::mem::take(&mut out.timers))).map_err(|e| output_error(s, &m.name, e))?;
    // API 5: a widget can open its plugin's panel (an older one's `ui_show` is ignored, as before);
    // the module stays loaded for the panel's callbacks, which can redraw this widget.
    match out.ui.take() {
        Some(UiChange::Show(panel)) if m.api >= 5 => open_panel(s, m, ("widget", json!({}), m.name.clone()), panel, instance, Some((file, w))),
        Some(UiChange::Close) if m.api >= 5 => close_panel(s, &m.id),
        _ => {}
    }
    Ok(out)
}

/// A callback of a panel widget `w` opened: the input gets the widget (its id and state, no
/// `event` of its own), and what the plugin draws rebuilds it, all in one undo step.
pub(crate) fn panel_callback(
    s: &mut Session,
    m: &Manifest,
    label: &str,
    instance: &mut Instance,
    mut input: Value,
    w: NodeId,
) -> std::result::Result<RunOutput, (crate::EngineError, bool)> {
    // Only a crash or a spent budget unloads the module; a failed redraw keeps the panel.
    let mut usable = true;
    s.grouped(label, |s| {
        if let Some(o) = input.as_object_mut() {
            o.insert("widget".into(), json!({"id": w, "state": state_of(s.doc()?, w)}));
        }
        let mut out = call_plugin(s, m, label, instance, &input.to_string()).map_err(|(e, u)| {
            usable = u;
            e
        })?;
        let drawn = match out.widget.take() {
            Some(r) if m.api < 14 && r.uses_api_14() => {
                Err(bad("widget.render", format!("{}: a field's placeholder, maxLength and singleLine need plugin API 14", m.name)))
            }
            Some(r) => build(s, &m.id, w, &r),
            None => Ok(()),
        };
        drawn.and_then(|()| schedule(s, m, w, std::mem::take(&mut out.timers))).map_err(|e| output_error(s, &m.name, e))?;
        Ok(out)
    })
    .map_err(|e| (e, usable))
}

/// Rebuild widget `w` of `plugin` from `r`: its own look and state, and new locked layers inside.
fn build(s: &mut Session, plugin: &str, w: NodeId, r: &WidgetRender) -> Result<()> {
    let cmd = "widget.render";
    let ds = s.ds_mut()?;
    let before = ds.doc.clone();
    let doc = ds.doc_mut();
    let n = doc.get(w).map_err(|_| bad(cmd, "the widget was removed while its plugin ran"))?;
    if !is_widget(n) || n.plugin_data.get(PLUGIN).map(String::as_str) != Some(plugin) {
        return Err(bad(cmd, "the layer is no longer this plugin's widget"));
    }
    doc.remove_children(w)?;
    crate::cmd::props::apply(cmd, doc, w, &props(&r.root, true))?;
    let n = doc.get_mut(w)?;
    n.locked = false;
    if !r.root.name.is_empty() {
        n.name = r.root.name.clone();
    }
    if let Some(state) = &r.state {
        n.plugin_data.insert(STATE.into(), Value::Object(state.clone()).to_string());
    }
    match serde_json::to_string(&r.menu) {
        Ok(menu) if !r.menu.is_empty() => n.plugin_data.insert(MENU.into(), menu),
        _ => n.plugin_data.remove(MENU),
    };
    set_hover(n, r.root.hover.as_ref());
    let mut pixels = 0;
    for c in &r.root.children {
        add(doc, w, c, cmd, &mut pixels)?;
    }
    // An SVG brings as many layers as it describes.
    if doc.subtree(w).len() > MAX_NODES {
        return Err(bad(cmd, format!("the widget has more than {MAX_NODES} layers")));
    }
    crate::normalize(doc, &before);
    Ok(())
}

/// Add layer `d` (and what it holds) inside `parent`, locked.
fn add(doc: &mut Document, parent: NodeId, d: &WidgetNode, cmd: &str, pixels: &mut u64) -> Result<()> {
    let (kind, name) = match d.kind {
        WidgetKind::Frame => (NodeKind::Frame, "Frame"),
        WidgetKind::Text => (NodeKind::Text((TextData { characters: d.text.clone(), ..TextData::default() }).into()), "Text"),
        WidgetKind::Rectangle => (NodeKind::Rectangle, "Rectangle"),
        WidgetKind::Ellipse => (NodeKind::Ellipse { start: 0.0, sweep: std::f64::consts::TAU, inner: 0.0 }, "Ellipse"),
        WidgetKind::Image => (NodeKind::Rectangle, "Image"),
        WidgetKind::Line => (NodeKind::Line, "Line"),
        WidgetKind::Svg => return add_svg(doc, parent, d, cmd),
    };
    let name = if d.name.is_empty() { name.to_string() } else { d.name.clone() };
    let id = doc.alloc_id();
    let height = if d.kind == WidgetKind::Line { 0.0 } else { d.height.unwrap_or(100.0) };
    let mut n = Node::new(id, kind, name, d.width.unwrap_or(100.0), height);
    mark(&mut n, d);
    if d.kind == WidgetKind::Image {
        use base64::Engine as _;
        let bytes = base64::engine::general_purpose::STANDARD.decode(d.data.trim()).map_err(|e| bad(cmd, format!("an image's `data`: {e}")))?;
        if bytes.len() > MAX_IMAGE_BYTES {
            return Err(bad(cmd, format!("an image is larger than {} KB", MAX_IMAGE_BYTES / 1024)));
        }
        // From the header, before anything is decoded: a small file can hold billions of pixels.
        if let Some((w, h)) = figcraft_render::images::dimensions(&bytes) {
            if w > MAX_IMAGE_SIDE || h > MAX_IMAGE_SIDE {
                return Err(bad(cmd, format!("an image is larger than {MAX_IMAGE_SIDE} pixels on a side")));
            }
            *pixels += u64::from(w) * u64::from(h);
            if *pixels > MAX_IMAGES_PIXELS {
                return Err(bad(cmd, format!("the images are larger than {MAX_IMAGES_PIXELS} pixels together")));
            }
        }
        let (hash, iw, ih) = crate::cmd::create::add_readable_image(doc, bytes).map_err(|e| bad(cmd, e))?;
        if iw > MAX_IMAGE_SIDE || ih > MAX_IMAGE_SIDE {
            return Err(bad(cmd, format!("an image is larger than {MAX_IMAGE_SIDE} pixels on a side")));
        }
        n.width = d.width.unwrap_or(f64::from(iw));
        n.height = d.height.unwrap_or(f64::from(ih));
        n.fills = vec![Paint::image(hash, ImageScaleMode::Fill)];
    }
    doc.insert(n, parent, None)?;
    crate::cmd::props::apply(cmd, doc, id, &props(d, false))?;
    // Once it has its colours, an empty field shows its placeholder.
    if d.kind == WidgetKind::Text && d.options.is_set() {
        show_value(doc, id, &d.text, cmd)?;
    }
    d.children.iter().try_for_each(|c| add(doc, id, c, cmd, pixels))
}

/// Add SVG layer `d` inside `parent`: a frame of the picture's own size holding its layers, locked
/// like the rest. A `width` or `height` scales the picture to fit, keeping its proportions.
fn add_svg(doc: &mut Document, parent: NodeId, d: &WidgetNode, cmd: &str) -> Result<()> {
    let name = if d.name.is_empty() { "SVG" } else { &d.name };
    let id = figcraft_svg::import_svg(doc, d.src.as_bytes(), parent, 0.0, 0.0, name).map_err(|e| bad(cmd, e.to_string()))?;
    let n = doc.get(id)?;
    let scales = [d.width.map(|w| w / n.width), d.height.map(|h| h / n.height)];
    if let Some(k) = scales.into_iter().flatten().reduce(f64::min) {
        crate::cmd::arrange::scale_node(doc, id, k)?;
    }
    for i in doc.subtree(id) {
        doc.get_mut(i)?.locked = true;
    }
    mark(doc.get_mut(id)?, d);
    crate::cmd::props::apply(cmd, doc, id, &props(d, false))
}

/// Give layer `n` what description `d` says of every kind of layer: its place, its lock and its
/// layer data.
fn mark(n: &mut Node, d: &WidgetNode) {
    let turn = -d.rotation.unwrap_or(0.0).to_radians();
    n.transform = Affine::translate((d.x.unwrap_or(0.0), d.y.unwrap_or(0.0))) * Affine::rotate(turn);
    n.locked = true;
    if !d.target.is_empty() {
        n.plugin_data.insert(TARGET.into(), d.target.clone());
    }
    if !d.field.is_empty() {
        n.plugin_data.insert(FIELD.into(), d.field.clone());
    }
    if let Some(o) = d.options.is_set().then(|| serde_json::to_string(&d.options).ok()).flatten() {
        n.plugin_data.insert(FIELD_OPTIONS.into(), o);
    }
    set_hover(n, d.hover.as_ref());
}

/// Keep layer `n`'s hover style (validated already) with it, or drop the one it had.
fn set_hover(n: &mut Node, hover: Option<&WidgetHover>) {
    match hover.and_then(|h| serde_json::to_string(h).ok()) {
        Some(h) => n.plugin_data.insert(HOVER.into(), h),
        None => n.plugin_data.remove(HOVER),
    };
}

/// `node.set` properties for described layer `d` (validated already); `root`: the widget itself,
/// which keeps its place and size unless the description gives one.
fn props(d: &WidgetNode, root: bool) -> Map<String, Value> {
    let mut p = Map::new();
    let mut set = |k: &str, v: Value| {
        p.insert(k.into(), v);
    };
    match d.kind {
        WidgetKind::Text => {
            if let Some(c) = &d.color {
                set("fills", json!([c]));
            }
            set("fontSize", json!(d.size.unwrap_or(14.0)));
            if d.bold {
                set("fontStyle", json!("Bold"));
            }
            // A text with a width wraps; one without grows with its text.
            set("textAutoResize", json!(if d.width.is_some() { "height" } else { "widthAndHeight" }));
        }
        WidgetKind::Image | WidgetKind::Svg => {}
        _ => set("fills", json!(d.fill.iter().collect::<Vec<_>>())),
    }
    let line = d.kind == WidgetKind::Line;
    if let Some(c) = d.stroke.as_deref().or(line.then_some("#000000")) {
        set("strokes", json!([c]));
        set("strokeWeight", json!(d.stroke_weight.unwrap_or(1.0)));
    } else if root {
        set("strokes", json!([]));
    }
    if matches!(d.kind, WidgetKind::Frame | WidgetKind::Rectangle | WidgetKind::Image) {
        set("cornerRadius", json!(d.radius.unwrap_or(0.0)));
    }
    set("opacity", json!(d.opacity.unwrap_or(1.0)));
    if d.kind == WidgetKind::Frame {
        match d.layout {
            Some(l) => {
                set("layout", json!(l));
                set("gap", json!(d.gap.unwrap_or(0.0)));
                set("padding", json!(d.padding.unwrap_or(0.0)));
                set("crossAlign", json!(d.align.map_or(json!("center"), |a| json!(a))));
                set("mainAlign", json!(d.justify.map_or(json!("min"), |a| json!(a))));
                set("sizingH", json!(if d.width.is_some() { "fixed" } else { "hug" }));
                set("sizingV", json!(if d.height.is_some() { "fixed" } else { "hug" }));
            }
            None => set("layout", Value::Null),
        }
    }
    // A new layer got its size when it was made.
    if root {
        for (k, v) in [("width", d.width), ("height", d.height)] {
            if let Some(v) = v {
                set(k, json!(v));
            }
        }
    }
    p
}

/// A widget's timer waiting to fire (API 13): one call back, kept for the session only (a saved
/// file, a copy or a live session doesn't carry it).
#[derive(Clone, Debug, PartialEq)]
pub struct PendingTimer {
    /// The open file (its `uid`), the widget and the plugin that asked, and which install of it
    /// (see [`generation`]).
    doc: u64,
    widget: NodeId,
    plugin: String,
    install: u64,
    name: String,
    due: Instant,
    while_presenting: bool,
}

impl PendingTimer {
    /// Whether it may fire now: it is due and, while a prototype is presented, it asked to.
    fn ready(&self, now: Instant, presenting: bool) -> bool {
        self.due <= now && (self.while_presenting || !presenting)
    }

    /// Whether the install of the plugin that asked for it is still the one in `s`: not removed,
    /// nor replaced (even by the same id again).
    fn current(&self, s: &Session) -> bool {
        s.prefs.plugins.iter().any(|p| p.manifest.id == self.plugin) && generation(s, &self.plugin) == self.install
    }

    fn describe(&self, now: Instant) -> Value {
        let ms = u64::try_from(self.due.saturating_duration_since(now).as_millis()).unwrap_or(u64::MAX);
        json!({"id": self.widget, "timer": self.name, "dueInMs": ms, "whilePresenting": self.while_presenting})
    }
}

/// Keep the timers callback of plugin `m` on widget `w` asked for, each replacing a pending one of
/// the same name; part of the callback's undo step, which fails when the widget would have more
/// than [`MAX_TIMERS`] pending.
fn schedule(s: &mut Session, m: &Manifest, w: NodeId, timers: Vec<WidgetTimer>) -> Result<()> {
    let cmd = "widget.timer";
    if timers.is_empty() {
        return Ok(());
    }
    if m.api < 13 {
        return Err(bad(cmd, format!("{}: timers need plugin API 13", m.name)));
    }
    let (doc, install) = (s.ds()?.uid, generation(s, &m.id));
    let pending = &mut s.plugins.timers;
    let mine = |p: &PendingTimer| p.doc == doc && p.widget == w;
    let added = timers.iter().filter(|t| !pending.iter().any(|p| mine(p) && p.name == t.name)).count();
    if pending.iter().filter(|p| mine(p)).count() + added > MAX_TIMERS {
        return Err(bad(cmd, format!("{}: a widget can have at most {MAX_TIMERS} timers pending", m.name)));
    }
    let now = Instant::now();
    for t in timers {
        pending.retain(|p| !(mine(p) && p.name == t.name));
        let due = now + Duration::from_secs_f64(t.after_ms / 1000.0);
        pending.push(PendingTimer { doc, widget: w, plugin: m.id.clone(), install, name: t.name, due, while_presenting: t.while_presenting });
    }
    Ok(())
}

/// Forget the timers whose file closed or whose widget was deleted (or is no longer that plugin's
/// widget). A file showing an earlier version keeps its timers for when it comes back.
pub(crate) fn prune_timers(s: &mut Session) {
    if s.plugins.timers.is_empty() {
        return;
    }
    let docs = &s.docs;
    s.plugins.timers.retain(|t| {
        docs.iter().find(|d| d.uid == t.doc).is_some_and(|d| {
            d.preview.is_some() || d.doc.node(t.widget).is_some_and(|n| is_widget(n) && n.plugin_data.get(PLUGIN) == Some(&t.plugin))
        })
    });
}

/// Forget plugin `id`'s timers (it was removed or replaced).
pub(crate) fn drop_timers(s: &mut Session, id: &str) {
    s.plugins.timers.retain(|t| t.plugin != id);
}

/// Put back the timers `before` that were pending when a failed group began: the ones it fired or
/// cancelled come back, the ones it asked for go. Those of a plugin no longer installed stay
/// gone (removing a plugin isn't rolled back), and so do those whose widget or file is.
pub(crate) fn restore_timers(s: &mut Session, before: Vec<PendingTimer>) {
    let kept: Vec<PendingTimer> = before.into_iter().filter(|t| t.current(s)).collect();
    s.plugins.timers = kept;
    prune_timers(s);
}

/// Which install of plugin `id` is the current one (see `Runtime::generations`).
fn generation(s: &Session, id: &str) -> u64 {
    s.plugins.generations.get(id).copied().unwrap_or(0)
}

/// The widget timers of a prototype's own copy of a file (the player's, see [`click_on`]): they
/// fire on that copy, never on the file. The copy lives only while it is presented, so only the
/// timers that asked to fire while presenting are kept.
#[derive(Clone, Debug, Default)]
pub struct CopyTimers(Vec<PendingTimer>);

impl CopyTimers {
    /// How long until the next one is due (none: none is pending).
    pub fn next(&self) -> Option<Duration> {
        let now = Instant::now();
        self.0.iter().map(|t| t.due.saturating_duration_since(now)).min()
    }

    /// Whether one is due now ([`fire_on`]).
    pub fn due(&self) -> bool {
        let now = Instant::now();
        self.0.iter().any(|t| t.due <= now)
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// A session of its own for a prototype's copy `doc`, with `s`'s plugins and the copy's `timers`,
/// less those of a plugin removed or replaced since they were asked for.
fn copy_session(s: &Session, doc: Document, timers: &CopyTimers) -> Session {
    let mut scratch = Session::with_document(doc);
    scratch.prefs.plugins.clone_from(&s.prefs.plugins);
    scratch.plugins.modules.clone_from(&s.plugins.modules);
    scratch.plugins.generations.clone_from(&s.plugins.generations);
    if let Ok(uid) = scratch.ds().map(|d| d.uid) {
        scratch.plugins.timers = timers.0.iter().filter(|t| t.current(s)).map(|t| PendingTimer { doc: uid, ..t.clone() }).collect();
    }
    scratch
}

/// Run `f` on a [`copy_session`] of `doc`. What its plugin logged or failed with joins `s`'s
/// console whether or not it succeeded; the copy's edits stay in the returned scratch session.
fn on_copy<T>(s: &mut Session, doc: Document, timers: &CopyTimers, f: impl FnOnce(&mut Session) -> Result<T>) -> (Session, Result<T>) {
    let mut scratch = copy_session(s, doc, timers);
    let out = f(&mut scratch);
    s.plugins.adopt_console(&mut scratch.plugins);
    (scratch, out)
}

/// The copy back from `scratch`, and in `timers` its timers that fire while presenting.
fn copy_back(mut scratch: Session, timers: &mut CopyTimers) -> Result<Document> {
    prune_timers(&mut scratch);
    timers.0 = std::mem::take(&mut scratch.plugins.timers).into_iter().filter(|t| t.while_presenting).collect();
    let ds = scratch.docs.pop().ok_or(crate::EngineError::NoDocument)?;
    Ok(std::sync::Arc::unwrap_or_clone(ds.doc))
}

/// Fire the due timers of a prototype's copy `doc` (`timers`, as [`click_on`] left them), as
/// `widget.fireTimers` does while presenting, on the copy only. Returns the copy and what fired
/// (`[{id, timer, state…} | {id, timer, error}]`).
pub fn fire_on(s: &mut Session, doc: Document, timers: &mut CopyTimers) -> Result<(Document, Vec<Value>)> {
    let (scratch, r) = on_copy(s, doc, timers, |scratch| fire_timers(scratch, &json!({"presenting": true})));
    let r = r.inspect_err(|_| {
        // One call back each, even when it couldn't be made.
        let now = Instant::now();
        timers.0.retain(|t| t.due > now);
    })?;
    let fired = r["fired"].as_array().cloned().unwrap_or_default();
    Ok((copy_back(scratch, timers)?, fired))
}

/// Why open file `uid` holds its timers now, if it does: it is read-only (a live session you only
/// view, an earlier version shown, Dev Mode) or busy with a gesture or a text edit.
fn held(s: &Session, uid: u64) -> Option<&'static str> {
    let ds = s.docs.iter().find(|d| d.uid == uid)?;
    s.live_read_only(uid)
        .or_else(|| ds.preview.is_some().then_some(crate::PREVIEW_READ_ONLY))
        .or_else(|| s.tool.dev_mode.then_some("Dev Mode only inspects the file"))
        .or_else(|| (ds.interaction.is_some() || ds.text_edit.is_some()).then_some("an edit is in progress"))
}

/// The active file's pending timers (of widget `only`), soonest first.
fn pending(s: &Session, uid: u64, only: Option<NodeId>, now: Instant) -> Vec<Value> {
    let mut list: Vec<&PendingTimer> = s.plugins.timers.iter().filter(|t| t.doc == uid && only.is_none_or(|w| t.widget == w)).collect();
    list.sort_by_key(|t| t.due);
    list.into_iter().map(|t| t.describe(now)).collect()
}

fn fire_timers(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "widget.fireTimers";
    let flag = |k: &str| p.get(k).and_then(Value::as_bool).unwrap_or(false);
    let (all, presenting) = (flag("all"), flag("presenting"));
    let only = if p.get("id").is_some() { Some(widget_param(s, cmd, p)?) } else { None };
    prune_timers(s);
    let uid = s.ds()?.uid;
    let why = held(s, uid);
    let now = Instant::now();
    let mut fired = Vec::new();
    if why.is_none() {
        let mut due: Vec<PendingTimer> = s
            .plugins
            .timers
            .iter()
            .filter(|t| t.doc == uid && only.is_none_or(|w| t.widget == w))
            .filter(|t| t.ready(now, presenting) || (all && (t.while_presenting || !presenting)))
            .cloned()
            .collect();
        due.sort_by_key(|t| t.due);
        for t in due {
            // One call back: it goes before the callback, which may ask for it again. An earlier
            // callback may have replaced or dropped it.
            let Some(i) = s.plugins.timers.iter().position(|x| *x == t) else { continue };
            s.plugins.timers.remove(i);
            let r = event(s, cmd, t.widget, json!({"timer": t.name}), p, |_| Ok(()));
            fired.push(match r {
                Ok(v) => json!({"id": t.widget, "timer": t.name, "state": v["state"], "output": v["output"], "logs": v["logs"]}),
                Err(e) => json!({"id": t.widget, "timer": t.name, "error": e.to_string()}),
            });
            prune_timers(s);
        }
    }
    Ok(json!({"fired": fired, "pending": pending(s, uid, only, Instant::now()), "held": why}))
}

impl Session {
    /// Fire the widget timers that are due in every open file, each call back one undo step (when
    /// it edits), as `widget.fireTimers` does. `presented`: the open files (uids) a prototype of
    /// is playing, in any window; in those only the timers that asked to fire then do. A file that
    /// holds its timers (read-only, or in the middle of an edit) fires them once it no longer
    /// does. Returns the files whose timers fired (to draw again), and how long until the next is
    /// due (none: nothing is waiting). A failed callback is the session's message.
    pub fn widget_timers_tick(&mut self, presented: &[u64]) -> (Vec<u64>, Option<Duration>) {
        prune_timers(self);
        let now = Instant::now();
        let mut docs: Vec<u64> = self.plugins.timers.iter().filter(|t| t.ready(now, presented.contains(&t.doc))).map(|t| t.doc).collect();
        docs.sort_unstable();
        docs.dedup();
        let mut fired = Vec::new();
        for uid in docs {
            if held(self, uid).is_some() {
                continue;
            }
            // Each file's timers fire in that file; the tab in front stays in front.
            let Ok(front) = self.bring_forward(&json!(uid)) else { continue };
            let r = self.execute("widget.fireTimers", &json!({"presenting": presented.contains(&uid)}));
            self.put_back(front);
            let list = r.as_ref().ok().and_then(|v| v["fired"].as_array());
            if list.is_some_and(|l| !l.is_empty()) {
                fired.push(uid);
            }
            if let Some(e) = list.into_iter().flatten().find_map(|f| f["error"].as_str()) {
                self.message = Some(e.to_string());
            }
        }
        (fired, self.widget_timers_wait(presented))
    }

    /// How long until the next widget timer that may fire is due (zero: one is due now; none:
    /// none is waiting), `presented` as for [`Self::widget_timers_tick`].
    pub fn widget_timers_wait(&self, presented: &[u64]) -> Option<Duration> {
        let now = Instant::now();
        let waiting = self.plugins.timers.iter().filter(|t| (t.while_presenting || !presented.contains(&t.doc)) && held(self, t.doc).is_none());
        waiting.map(|t| t.due.saturating_duration_since(now)).min()
    }
}

/// What `widget.insert` and the callbacks return.
fn report(s: &Session, w: NodeId, m: &Manifest, out: RunOutput) -> Result<Value> {
    let doc = s.doc()?;
    let output = serde_json::from_str::<Value>(&out.output).unwrap_or(Value::String(out.output));
    let (targets, fields, menu) = (names(doc, w, TARGET), names(doc, w, FIELD), menu_of(doc, w));
    Ok(
        json!({"id": w, "plugin": m.id, "state": state_of(doc, w), "targets": targets, "fields": fields, "menu": menu, "output": output, "logs": out.logs, "calls": out.calls, "fuel": out.fuel}),
    )
}

fn insert(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "widget.insert";
    let fuel = num(p, "fuel");
    let plugin = string(p, "plugin").ok_or_else(|| bad(cmd, "`plugin` required (a widget plugin's id; see plugin.list)"))?;
    let wp = widget_plugin(s, cmd, &plugin)?;
    let m = &wp.manifest;
    let (x, y) = (num(p, "x").filter(|v| v.abs() < 1e7), num(p, "y").filter(|v| v.abs() < 1e7));
    let page = s.page()?;
    let (cx, cy) = {
        let v = &s.ds()?.view;
        (v.cx, v.cy)
    };
    let (w, out) = s.grouped(&m.name, |s| {
        let doc = s.ds_mut()?.doc_mut();
        let w = doc.alloc_id();
        let mut n = Node::new(w, NodeKind::Frame, m.name.clone(), 100.0, 100.0);
        n.transform = Affine::translate((x.unwrap_or(cx), y.unwrap_or(cy)));
        n.fills.clear();
        n.plugin_data.insert(PLUGIN.into(), m.id.clone());
        doc.insert(n, page, None)?;
        let out = callback(s, &wp, w, None, fuel)?;
        let ds = s.ds_mut()?;
        // Without a position, centred in the view on whole pixels.
        if x.is_none() && y.is_none() {
            let (ww, wh) = ds.doc.node(w).map_or((0.0, 0.0), |n| (n.width, n.height));
            ds.doc_mut().get_mut(w)?.transform = Affine::translate(((cx - ww / 2.0).round(), (cy - wh / 2.0).round()));
        }
        ds.selection = vec![w];
        Ok((w, out))
    })?;
    report(s, w, m, out)
}

/// The widget param `id` is, or is inside.
fn widget_param(s: &Session, cmd: &str, p: &Value) -> Result<NodeId> {
    let nid = id(p, "id").ok_or_else(|| bad(cmd, "`id` required (a widget, or a layer in one)"))?;
    widget_of(s.doc()?, nid).ok_or_else(|| bad(cmd, format!("{nid} isn't a widget or inside one")))
}

/// Call widget `w`'s plugin back with `ev`, after `prep` (which may change the widget first), as
/// one undo step.
fn event(s: &mut Session, cmd: &str, w: NodeId, ev: Value, p: &Value, prep: impl FnOnce(&mut Session) -> Result<()>) -> Result<Value> {
    let plugin = s.doc()?.node(w).and_then(|n| n.plugin_data.get(PLUGIN)).cloned().unwrap_or_default();
    let wp = widget_plugin(s, cmd, &plugin)?;
    let out = s.grouped(&wp.manifest.name, |s| {
        prep(s)?;
        callback(s, &wp, w, Some(ev), num(p, "fuel"))
    })?;
    report(s, w, &wp.manifest, out)
}

fn click(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "widget.click";
    let w = widget_param(s, cmd, p)?;
    let target = string(p, "target").ok_or_else(|| bad(cmd, "`target` required (see widget.list)"))?;
    let all = names(s.doc()?, w, TARGET);
    if !all.contains(&target) {
        return Err(bad(cmd, format!("the widget has no `{target}` to click (it has: {})", all.join(", "))));
    }
    event(s, cmd, w, json!({"target": target}), p, |_| Ok(()))
}

fn set_text(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "widget.setText";
    let w = widget_param(s, cmd, p)?;
    let field = string(p, "field").ok_or_else(|| bad(cmd, "`field` required (see widget.list)"))?;
    let all = names(s.doc()?, w, FIELD);
    if !all.contains(&field) {
        return Err(bad(cmd, format!("the widget has no field `{field}` (it has: {})", all.join(", "))));
    }
    // The field's layers (more than one may show it): the value must suit all of them, so the
    // strictest of their settings apply (API 14).
    let layers = field_layers(s.doc()?, w, &field);
    let options = strictest(s.doc()?, &layers, None);
    let value = match p.get("value") {
        Some(Value::String(v)) if options.is_set() => options.clean(v).map_err(|e| bad(cmd, e))?,
        Some(Value::String(v)) => clean_field(v).map_err(|e| bad(cmd, e))?,
        _ => return Err(bad(cmd, "`value` required (text)")),
    };
    let ev = json!({"field": field, "value": value});
    // The value goes into the state and the field's text before the plugin hears of it, so a
    // plugin that doesn't redraw still keeps (and shows) it.
    event(s, cmd, w, ev, p, |s| {
        let ds = s.ds_mut()?;
        let before = ds.doc.clone();
        let mut state = state_of(&ds.doc, w);
        state.insert(field.clone(), Value::String(value.clone()));
        check_state(&state).map_err(|e| bad(cmd, e))?;
        let doc = ds.doc_mut();
        for l in &layers {
            show_value(doc, *l, &value, cmd)?;
        }
        doc.get_mut(w)?.plugin_data.insert(STATE.into(), Value::Object(state).to_string());
        crate::normalize(doc, &before);
        Ok(())
    })
}

fn menu(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "widget.menu";
    let w = widget_param(s, cmd, p)?;
    let item = string(p, "item").ok_or_else(|| bad(cmd, "`item` required (see widget.list)"))?;
    let all = menu_of(s.doc()?, w);
    let Some(m) = all.iter().find(|m| m.item == item) else {
        let names: Vec<&str> = all.iter().map(|m| m.item.as_str()).collect();
        return Err(bad(cmd, format!("the widget has no menu item `{item}` (it has: {})", names.join(", "))));
    };
    let value = match m.kind {
        MenuKind::Action => Value::Null,
        MenuKind::Toggle => json!(p.get("value").and_then(Value::as_bool).unwrap_or(!m.checked)),
        MenuKind::Color => {
            let hex = string(p, "value").filter(|v| v.len() <= 9).and_then(|v| figcraft_color::Color::from_hex(&v)).map(|c| c.to_css_hex());
            json!(hex.filter(|h| m.options.contains(h)).ok_or_else(|| bad(cmd, format!("`value` must be one of {}", m.options.join(", "))))?)
        }
    };
    event(s, cmd, w, json!({"menu": item, "value": value}), p, |_| Ok(()))
}

/// Click `target` of the widget `id` is (or is in) on `doc`, a document that isn't one of the
/// session's: the prototype player's copy. The same callback as on the canvas, with the session's
/// installed plugins and the same sandbox limits, but the widget's state and layers are the
/// copy's, nothing reaches the session's documents and there is no undo step. Returns the
/// document as the callback left it (on failure the caller keeps its copy as it was) and what
/// `widget.click` returns. `timers` are the copy's: the timers the callback asks for that fire
/// while presenting join them, for [`fire_on`] (on failure they stay as they were).
pub fn click_on(s: &mut Session, doc: Document, id: NodeId, target: &str, timers: &mut CopyTimers) -> Result<(Document, Value)> {
    let (scratch, out) = on_copy(s, doc, timers, |scratch| click(scratch, &json!({"id": id, "target": target})));
    let out = out?;
    Ok((copy_back(scratch, timers)?, out))
}

/// Set editable field `id` (a text layer in a widget) to `value` on `doc`, a document that isn't
/// one of the session's: the prototype player's copy, as [`click_on`] clicks one. The same as
/// `widget.setText` (the value is checked against the field's settings and the plugin is called
/// back), but nothing reaches the session's documents and there is no undo step. `timers` are the
/// copy's, as for [`click_on`].
pub fn set_text_on(s: &mut Session, doc: Document, id: NodeId, value: &str, timers: &mut CopyTimers) -> Result<(Document, Value)> {
    let (w, field) = field_of(&doc, id).ok_or_else(|| bad("widget.setText", format!("{id} isn't a widget's field")))?;
    let (scratch, out) = on_copy(s, doc, timers, |scratch| set_text(scratch, &json!({"id": w, "field": field, "value": value})));
    let out = out?;
    Ok((copy_back(scratch, timers)?, out))
}

fn list(s: &mut Session, _p: &Value) -> Result<Value> {
    prune_timers(s);
    let (doc, uid, now) = (s.doc()?, s.ds()?.uid, Instant::now());
    let widgets: Vec<Value> = doc
        .ids()
        .filter_map(|i| {
            let n = doc.node(i).filter(|n| is_widget(n))?;
            let state = Value::Object(state_of(doc, i));
            let (targets, fields, menu) = (names(doc, i, TARGET), names(doc, i, FIELD), menu_of(doc, i));
            let timers = pending(s, uid, Some(i), now);
            Some(
                json!({"id": i, "plugin": n.plugin_data.get(PLUGIN), "name": n.name, "page": doc.page_of(i), "state": state, "targets": targets, "fields": fields, "menu": menu, "timers": timers}),
            )
        })
        .collect();
    Ok(json!({"widgets": widgets}))
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        spec!(
            "widget.insert",
            "Insert widget",
            "{plugin (a widget plugin's id), x?, y? (top-left; default: centred in the view), fuel?} the plugin draws it; one undo step → {id, plugin, state, targets, output, logs, calls, fuel}",
            false,
            insert
        ),
        spec!(
            "widget.click",
            "Click widget",
            "{id (a widget or a layer in one), target (see widget.list), fuel?} calls the widget's plugin back, which redraws it; one undo step → like widget.insert",
            false,
            click
        ),
        spec!(
            "widget.setText",
            "Edit widget field",
            "{id (a widget or a layer in one), field (see widget.list), value (text, up to 1000 characters or the field's maxLength; line breaks become spaces in a single-line field), fuel?} sets an editable field as typing in it would: the value goes into the state under the field's name and the plugin is called back; one undo step → like widget.insert",
            false,
            set_text
        ),
        spec!(
            "widget.menu",
            "Widget menu",
            "{id (a widget or a layer in one), item (see widget.list), value? (a toggle: on or off, default the opposite of now; a colour: one of its options), fuel?} picks an item of the widget's property menu: the plugin is called back; one undo step → like widget.insert",
            false,
            menu
        ),
        spec!(
            "widget.hover",
            "Hover widget",
            "{ids? [layers of widgets]} shows their hover styles, as the canvas does while the pointer is over a widget: a live preview without an undo step, which the next command (or no ids) ends → {hovering}",
            false,
            |s, p| {
                let ids: Vec<NodeId> =
                    p.get("ids").and_then(Value::as_array).map(|a| a.iter().filter_map(crate::params::id_of).collect()).unwrap_or_default();
                Ok(json!({"hovering": s.widget_hover(&ids)?}))
            }
        ),
        spec!("widget.list", "List widgets", "{} → {widgets: [{id, plugin, name, page, state, targets, fields, menu, timers}]}", false, list),
        spec!(
            "widget.fireTimers",
            "Fire widget timers",
            "{id? (a widget or a layer in one; default: every widget of the file), all? (true: every pending timer now, not only the due ones), presenting? (true: a prototype is presented, so only timers that fire while presenting do), fuel?} calls the widgets back for their timers, as the app does when they are due; each callback one undo step → {fired: [{id, timer, state, output, logs} | {id, timer, error}], pending: [{id, timer, dueInMs, whilePresenting}], held (why the file holds its timers, or null)}",
            false,
            fire_timers
        ),
    ]
}

#[cfg(test)]
mod pixel_budget_tests {
    use super::*;
    use base64::Engine as _;

    /// A `side` x `side` blank PNG (a few KB however many pixels).
    fn png(side: u32) -> String {
        let pix = figcraft_render::Pixmap::new(side, side).unwrap();
        base64::engine::general_purpose::STANDARD.encode(figcraft_render::encode_png(&pix).unwrap())
    }

    #[test]
    fn images_of_a_widget_share_a_decoded_pixel_budget() {
        let mut doc = Document::new("t");
        let page = doc.first_page().unwrap();
        let data = png(4096);
        let image = |i: usize| serde_json::from_value::<WidgetNode>(json!({"type": "image", "name": format!("I{i}"), "data": data})).unwrap();
        let mut pixels = 0;
        for i in 0..4 {
            add(&mut doc, page, &image(i), "widget.insert", &mut pixels).unwrap();
        }
        let err = add(&mut doc, page, &image(4), "widget.insert", &mut pixels).unwrap_err().to_string();
        assert!(err.contains("together"), "{err}");
        // A header past the side limit is refused before it is decoded.
        let wide = serde_json::from_value::<WidgetNode>(json!({"type": "image", "data": png(4097)})).unwrap();
        assert!(add(&mut doc, page, &wide, "widget.insert", &mut 0).unwrap_err().to_string().contains("pixels on a side"));
    }
}
