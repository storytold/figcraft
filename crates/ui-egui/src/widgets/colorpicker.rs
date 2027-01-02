//! The colour picker popover: paint type, saturation/brightness square, hue and alpha sliders,
//! hex and RGB fields, gradient stops, image and pattern fills and document colours.

use crate::controls::EditorUi as _;
use std::sync::Arc;

use egui::{Color32, CornerRadius, Id, Mesh, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use figcraft_color::{
    BlendMode, Color, ColorProfile, ColorStop, Gradient, GradientKind, Hsb, ImageFilters, ImagePaint, ImageScaleMode, Paint, PaintKind, PatternAlign,
    PatternPaint, PatternTile,
};
use figcraft_doc::{NodeId, NodeKind};
use figcraft_engine::contrast::Category;
use serde_json::json;

use crate::FigApp;
use crate::a11y::Tip;
use crate::i18n::{tr, tr_noop, trf};
use crate::icons::{self, Icon};
use crate::popover::{Hold, Open, Popover};
use crate::theme::{Tokens, doc_c32, regular, semibold};
use crate::widgets;

#[derive(Clone, Debug, PartialEq)]
pub enum PickerTarget {
    PageBackground,
    SelectionColor {
        targets: Vec<figcraft_engine::selection_colors::PaintTarget>,
        selection: Vec<NodeId>,
        document: u64,
    },
    Paint {
        fills: bool,
        index: usize,
        ids: Vec<NodeId>,
    },
    Effect {
        ids: Vec<NodeId>,
        index: usize,
        /// A duo noise's second colour.
        secondary: bool,
    },
    /// The colour of layout grid `index` of the layers, made with [`grid_target`].
    Grid {
        ids: Vec<NodeId>,
        index: usize,
        /// The list's other grids, in order, when it was opened: while the layers' list differs
        /// from them (an undo reordered it), `index` may be another grid, and the picker closes.
        others: Vec<figcraft_doc::LayoutGrid>,
        /// Each layer's grid variable bindings (`layoutGrids/<i>/<field>`) when it was opened: a
        /// reorder moves them too, so equal grids moved back show here.
        bound: Vec<Vec<(String, figcraft_doc::VariableId)>>,
        /// The document the layers are in (node ids repeat across open files).
        document: u64,
    },
    /// The fill of a character range of a text layer being edited.
    TextRange {
        id: NodeId,
        start: usize,
        end: usize,
    },
    /// A colour variable's value in one mode.
    Variable {
        id: String,
        mode: String,
    },
    /// One paint of a colour style (edited from the style picker).
    Style {
        id: String,
        index: usize,
    },
    /// The ink a drawing tool's new strokes get (`tool.ink`).
    Ink {
        tool: figcraft_engine::ToolId,
    },
    /// The background behind an Open overlay action's overlay: the action at `slot` of a layer's
    /// interaction, written with `proto.action.set` as the panel's hex field does. It belongs to
    /// `document` (its uid) and the interaction editor open on that interaction.
    OverlayBackground {
        slot: crate::proto_editor::Slot,
        document: u64,
        owner: OverlayOwner,
    },
    /// A colour field of a plugin's panel or parameters form. A drag only shows `pending`; the
    /// plugin hears of the colour when the drag ends.
    PluginField {
        plugin: String,
        control: String,
        pending: Option<String>,
    },
}

/// Snapshots of every layer an edit of an action slot writes to (the layers edited together), as
/// the last accepted edit left them. Interactions have no persistent id, so a change to a list can
/// put a different interaction or action in the same slot, even an equal one. Holding a snapshot
/// makes any edit of its layer copy it, so the same snapshots mean no edit since; any other edit
/// of those layers dismisses the picker.
#[derive(Clone, Debug)]
pub struct OverlayOwner(Vec<Arc<figcraft_doc::Node>>);

impl OverlayOwner {
    pub(crate) fn for_slot(app: &FigApp, slot: &crate::proto_editor::Slot) -> Option<Self> {
        let doc = app.session.doc().ok()?;
        crate::proto_panel::targets_for(app, slot.node).into_iter().map(|id| doc.node_arc(id).cloned()).collect::<Option<_>>().map(Self)
    }
}

impl PartialEq for OverlayOwner {
    fn eq(&self, other: &Self) -> bool {
        self.0.len() == other.0.len() && self.0.iter().zip(&other.0).all(|(a, b)| Arc::ptr_eq(a, b))
    }
}

/// The paints of colour style `id`.
fn style_paints(doc: &figcraft_doc::Document, id: &str) -> Option<Vec<Paint>> {
    match &crate::style_picker::by_id(doc, id)?.kind {
        figcraft_doc::StyleKind::Paint { paints } => Some(paints.clone()),
        _ => None,
    }
}

/// The picker of grid `index` of `ids` in the active document, whose shared grid list is `list`.
pub fn grid_target(app: &FigApp, ids: Vec<NodeId>, list: &[figcraft_doc::LayoutGrid], index: usize) -> PickerTarget {
    let others = list.iter().enumerate().filter(|(k, _)| *k != index).map(|(_, g)| g.clone()).collect();
    let (bound, document) = app.session.ds().map_or((Vec::new(), 0), |ds| (grid_bindings(&ds.doc, &ids), ds.uid));
    PickerTarget::Grid { ids, index, others, bound, document }
}

/// Whether the open picker is grid `index` of `ids` in the active document (so its swatch
/// refreshes the anchor without building a new target).
pub(crate) fn is_grid_picker(app: &FigApp, ids: &[NodeId], index: usize) -> bool {
    let uid = app.session.ds().map(|ds| ds.uid).ok();
    matches!(&app.ui.picker, Some(PickerTarget::Grid { ids: i, index: k, document, .. }) if *k == index && i == ids && Some(*document) == uid)
}

/// Each of `ids`' layout grid variable bindings.
fn grid_bindings(doc: &figcraft_doc::Document, ids: &[NodeId]) -> Vec<Vec<(String, figcraft_doc::VariableId)>> {
    let prefix = format!("{}/", figcraft_engine::cmd::lists::BoundList::Grids.prefix());
    ids.iter()
        .map(|id| {
            doc.node(*id)
                .map_or_else(Vec::new, |n| n.bound.iter().filter(|(k, _)| k.starts_with(&prefix)).map(|(k, v)| (k.clone(), v.clone())).collect())
        })
        .collect()
}

/// The grid list a [`PickerTarget::Grid`]'s layers share, while it, their grid bindings and the
/// active document are still the ones it was opened on.
fn grid_list(app: &FigApp, target: &PickerTarget) -> Option<Vec<figcraft_doc::LayoutGrid>> {
    let PickerTarget::Grid { ids, index, others, bound, document } = target else { return None };
    let ds = app.session.ds().ok().filter(|ds| ds.uid == *document)?;
    let doc = &ds.doc;
    let list = &doc.node(*ids.first()?)?.grids;
    let same = ids.iter().all(|id| doc.node(*id).is_some_and(|n| n.grids == *list));
    let unchanged =
        *index < list.len() && list.len() == others.len() + 1 && list.iter().enumerate().filter(|(k, _)| k != index).map(|(_, g)| g).eq(others);
    (same && unchanged && grid_bindings(doc, ids) == *bound).then(|| list.clone())
}

/// Keep an open grid picker on its grid after the panel moved or removed grids: `to` maps its old
/// index to the new one (`None`: its grid went, and the picker closes, as it does in another file).
pub(crate) fn follow_grid(app: &mut FigApp, to: impl FnOnce(usize) -> Option<usize>) {
    let Some(PickerTarget::Grid { ids, index, document, .. }) = &app.ui.picker else { return };
    let (ids, index, document) = (ids.clone(), *index, *document);
    let list = app.session.ds().ok().filter(|ds| ds.uid == document).and_then(|ds| Some(ds.doc.node(*ids.first()?)?.grids.clone()));
    let Some((new_index, list)) = to(index).zip(list) else {
        close_picker(app);
        return;
    };
    if new_index != index {
        // The swatch's widget ID includes its grid index. Let the new row supply its anchor.
        app.ui.picker_button_id = None;
        app.ui.picker_button = None;
    }
    app.ui.picker = Some(grid_target(app, ids, &list, new_index));
}

/// The fills a text range paints with (its own, else the layer's).
pub fn range_fills(doc: &figcraft_doc::Document, id: NodeId, start: usize) -> Option<Vec<Paint>> {
    let n = doc.node(id)?;
    let t = n.kind.text()?;
    Some(t.style_at(start).fills.clone().unwrap_or_else(|| n.fills.clone()))
}

fn current_paint(app: &FigApp, target: &PickerTarget) -> Option<Paint> {
    let ds = app.session.ds().ok()?;
    // Show the document itself, not a live hover preview over it (e.g. blend menu hover).
    let doc = ds.text_preview.as_deref().unwrap_or(&ds.doc);
    match target {
        PickerTarget::SelectionColor { targets, selection, document } => {
            if ds.uid != *document || ds.selection != *selection {
                return None;
            }
            targets.first()?.paint(doc)
        }
        PickerTarget::PageBackground => match &doc.node(app.session.page().ok()?)?.kind {
            NodeKind::Page { background, .. } => Some(Paint::solid(*background)),
            _ => None,
        },
        PickerTarget::Paint { fills, index, ids } => {
            let n = doc.node(*ids.first()?)?;
            // Regions selected in vector edit mode: the picker edits their own fills (#1875).
            if *fills && let Some(Some(list)) = figcraft_engine::vectoredit::selected_regions_fills_in(&app.session, doc, ids) {
                return list.get(*index).cloned();
            }
            // A text's fills are its characters' (none to pick while they differ, #1856).
            let list = if *fills { figcraft_engine::cmd::lists::character_fills(n)? } else { n.strokes.clone() };
            list.get(*index).cloned()
        }
        PickerTarget::Effect { ids, index, secondary } => doc.node(*ids.first()?)?.effects.get(*index)?.color(*secondary).map(Paint::solid),
        PickerTarget::Grid { index, .. } => Some(Paint::solid(grid_list(app, target)?.get(*index)?.color)),
        PickerTarget::TextRange { id, start, .. } => range_fills(doc, *id, *start)?.into_iter().next(),
        PickerTarget::Variable { id, mode } => match doc.variables.get_by_id(id)?.values.get(mode)? {
            figcraft_doc::VariableValue::Color(c) => {
                let mut p = Paint::solid(c.with_alpha(1.0));
                p.opacity = c.a;
                Some(p)
            }
            _ => None,
        },
        PickerTarget::Style { id, index } => style_paints(doc, id)?.get(*index).cloned(),
        PickerTarget::Ink { tool } => {
            let ink = app.session.tool.ink(*tool)?;
            Some(Paint::solid(ink.color.unwrap_or(figcraft_engine::tools::PENCIL_STROKE.0)))
        }
        PickerTarget::OverlayBackground { slot, document, owner } => match owned_overlay(app, slot, *document, owner)? {
            figcraft_doc::proto::Action::OpenOverlay { background, .. } => background.map(Paint::solid),
            _ => None,
        },
        PickerTarget::PluginField { plugin, control, pending } => {
            let hex = match pending {
                Some(hex) => hex.clone(),
                None => crate::plugins_ui::field_value(app, plugin, control)?,
            };
            let c = Color::from_hex(&hex)?;
            let mut p = Paint::solid(c.with_alpha(1.0));
            p.opacity = c.a;
            Some(p)
        }
    }
}

/// The command and its params that write `paint` to `target`, when the target can take it.
fn paint_command(app: &FigApp, target: &PickerTarget, paint: &Paint) -> Option<(&'static str, serde_json::Value)> {
    Some(match target {
        PickerTarget::PluginField { .. } => return None,
        PickerTarget::SelectionColor { targets, .. } => ("selection.setPaint", json!({"targets": targets, "paint": paint})),
        PickerTarget::PageBackground => {
            let c = paint.solid_color().unwrap_or(Color::DEFAULT_PAGE);
            ("page.setBackground", json!({"color": c.to_css_hex()}))
        }
        PickerTarget::Paint { fills, index, ids } => {
            (if *fills { "fill.set" } else { "stroke.set" }, json!({"ids": ids, "index": index, "paint": paint}))
        }
        PickerTarget::Effect { ids, index, secondary } => {
            let mut e = ids.first().and_then(|i| app.session.doc().ok()?.node(*i)?.effects.get(*index).cloned())?;
            if let Some(c) = e.color_mut(*secondary) {
                *c = paint.solid_color().unwrap_or(Color::BLACK);
            }
            ("effect.set", json!({"ids": ids, "index": index, "effect": e}))
        }
        // The grid list the layers share, still the one the picker was opened on, with grid
        // `index` in the new colour.
        PickerTarget::Grid { ids, index, .. } => {
            let mut grids = grid_list(app, target)?;
            grids.get_mut(*index)?.color = paint.solid_color().unwrap_or(Color::BLACK);
            ("node.set", json!({"ids": ids, "props": {"grids": grids}}))
        }
        PickerTarget::TextRange { id, start, end } => {
            let parts = crate::right::paints::range_parts(app.session.doc().ok()?, *id, *start, *end);
            let mut fills = vec![paint];
            if let [(_, _, shared)] = parts.as_slice() {
                fills.extend(shared.iter().skip(1));
            }
            ("text.style", json!({"id": id, "start": start, "end": end, "textFills": fills}))
        }
        PickerTarget::Variable { id, mode } => {
            let c = paint.solid_color().unwrap_or(Color::BLACK);
            ("variable.set", json!({"variable": id, "mode": mode, "value": c.to_css_hex()}))
        }
        PickerTarget::Style { id, index } => {
            let mut paints = app.session.doc().ok().and_then(|d| style_paints(d, id))?;
            if let Some(slot) = paints.get_mut(*index) {
                *slot = paint.clone();
            }
            ("style.update", json!({"style": id, "value": paints}))
        }
        PickerTarget::Ink { tool } => {
            let c = paint.solid_color().unwrap_or(Color::BLACK);
            ("tool.ink", json!({"tool": tool.id(), "color": c.to_css_hex()}))
        }
        PickerTarget::OverlayBackground { slot, document, owner } => {
            let mut action = owned_overlay(app, slot, *document, owner)?.clone();
            let figcraft_doc::proto::Action::OpenOverlay { background: Some(bg), .. } = &mut action else { return None };
            *bg = paint.solid_color().unwrap_or(*bg);
            crate::proto_editor::set_action_command(app, slot, &action)
        }
    })
}

/// The action at the picker's slot while it still belongs to the same file and interaction.
fn owned_overlay<'a>(
    app: &FigApp,
    slot: &crate::proto_editor::Slot,
    document: u64,
    owner: &'a OverlayOwner,
) -> Option<&'a figcraft_doc::proto::Action> {
    if app.session.ds().ok()?.uid != document || OverlayOwner::for_slot(app, slot)? != *owner {
        return None;
    }
    let node = owner.0.iter().find(|n| n.id == slot.node)?;
    figcraft_engine::cmd::proto_actions::action_at(&node.interactions.get(slot.k)?.actions, &slot.path)
}

/// Write `paint` to the target. `live` edits are part of an ongoing drag.
fn write(app: &mut FigApp, target: &PickerTarget, paint: &Paint, live: bool) {
    if let PickerTarget::PluginField { plugin, control, .. } = target {
        let hex = paint.solid_color().unwrap_or(Color::BLACK).to_css_hex();
        let (plugin, control) = (plugin.clone(), control.clone());
        if !live {
            crate::plugins_ui::set_field(app, &plugin, &control, &hex);
        }
        app.ui.picker = Some(PickerTarget::PluginField { plugin, control, pending: live.then_some(hex) });
        return;
    }
    // Multiple picker controls can write in one frame. Read the owner from the open picker so
    // each write is checked against the last successful one, including earlier writes this frame.
    let write_target = if let PickerTarget::OverlayBackground { slot, document, .. } = target {
        let Some(open @ PickerTarget::OverlayBackground { slot: own_slot, document: own_doc, .. }) = &app.ui.picker else { return };
        if slot != own_slot || document != own_doc {
            return;
        }
        open
    } else {
        target
    };
    let Some((cmd, params)) = paint_command(app, write_target, paint) else { return };
    if live {
        let _ = app.session.begin_interaction("Color");
    }
    if let Err(e) = app.session.execute(cmd, &params) {
        app.toast_engine(&e);
    } else if let PickerTarget::OverlayBackground { slot, .. } = target
        && let Some(result) = OverlayOwner::for_slot(app, slot)
        && let Some(PickerTarget::OverlayBackground { owner, .. }) = &mut app.ui.picker
    {
        *owner = result;
    }
    // Drag previews (`live`) are not choices: a drag records only the colour it ends on. Not "an
    // interaction is open": editing text holds one, and its colour clicks are choices.
    if !live && let Some(c) = paint.solid_color() {
        remember_recent(app, c);
    }
}

/// Show the target's paint with `blend` on the canvas while its blend mode row is hovered.
pub(crate) fn preview_blend(app: &mut FigApp, ctx: &egui::Context, target: &PickerTarget, paint: &Paint, blend: BlendMode) {
    let mut p = paint.clone();
    p.blend = blend;
    if let Some((cmd, params)) = paint_command(app, target, &p) {
        app.preview_text(ctx, cmd, params);
    }
}

fn remember_recent(app: &mut FigApp, c: Color) {
    // By 8-bit value: a document stores colours rounded to 8 bits, so the colour picked and the one read
    // back differ by a fraction and would show as two identical swatches.
    app.session.recent_colors.retain(|x| x.to_rgba8() != c.to_rgba8());
    app.session.recent_colors.insert(0, c);
    app.session.recent_colors.truncate(16);
}

fn finish(app: &mut FigApp) {
    finish_with(app, true);
}

/// Finish the picker's edit. `record`: the colour it ends on is a choice for the recent colours
/// (not when the picker was only closed because its layers went away or changed).
fn finish_with(app: &mut FigApp, record: bool) {
    if let Some(PickerTarget::Grid { document, .. }) = app.ui.picker
        && !app.session.ds().is_ok_and(|ds| ds.uid == document)
    {
        finish_document(app, document);
        return;
    }
    if let Some(PickerTarget::PluginField { plugin, control, pending: Some(hex) }) = app.ui.picker.clone() {
        crate::plugins_ui::set_field(app, &plugin, &control, &hex);
        app.ui.picker = Some(PickerTarget::PluginField { plugin, control, pending: None });
    }
    // Any open interaction counts for the recent colours: editing text holds an "Edit text" one, and
    // the colour a drag ends on is still a choice. Closing the picker commits what it holds open (a
    // gradient handle drag too); closing it because its layers changed commits only a colour
    // interaction, leaving the press that changed them (a move) alone.
    let label = app.session.ds().ok().and_then(|d| d.interaction.as_ref().map(|interaction| interaction.label.clone()));
    if let Some(label) = label {
        if record
            && let Some(t) = app.ui.picker.clone()
            && !matches!(t, PickerTarget::PluginField { .. })
            && let Some(c) = current_paint(app, &t).and_then(|p| p.solid_color())
        {
            remember_recent(app, c);
        }
        if record || label == "Color" {
            let _ = app.session.commit_interaction();
        }
    }
}

/// Finish a colour interaction in its owning document after the active tab changed.
fn finish_document(app: &mut FigApp, uid: u64) {
    if let Some(PickerTarget::PluginField { plugin, control, pending: Some(hex) }) = app.ui.picker.clone() {
        crate::plugins_ui::set_field(app, &plugin, &control, &hex);
    }
    let Some(index) = app.session.docs.iter().position(|doc| doc.uid == uid) else { return };
    if !app.session.docs[index].interaction.as_ref().is_some_and(|interaction| interaction.label == "Color") {
        return;
    }
    let active = app.session.active;
    app.session.active = index;
    let _ = app.session.commit_interaction();
    app.session.active = active;
}

/// The same layers, in any order.
fn same_layers(a: &[NodeId], b: &[NodeId]) -> bool {
    a.len() == b.len() && a.iter().all(|id| b.contains(id))
}

fn clear_picker_ui(app: &mut FigApp) {
    app.ui.picker = None;
    app.ui.picker_context = None;
    app.ui.picker_popover = None;
    app.ui.stop_picker_popover = None;
    app.ui.stop_picker_anchor = None;
    app.ui.picker_button = None;
    app.ui.picker_button_id = None;
}

/// Close the picker, committing a colour interaction it still has open, without recording a recent colour.
fn close_picker(app: &mut FigApp) {
    finish_with(app, false);
    clear_picker_ui(app);
}

/// Keep an open image-adjustment picker attached to the selected image layer.
/// Other picker targets retain their existing selection ownership.
fn sync_picker_target(app: &mut FigApp) -> bool {
    let Some(target) = app.ui.picker.clone() else {
        app.ui.picker_context = None;
        return false;
    };
    let Ok(ds) = app.session.ds() else {
        close_picker(app);
        return false;
    };
    let (uid, page) = (ds.uid, ds.page);
    if matches!(target, PickerTarget::Style { .. })
        && let Some(owner) = app.ui.style_picker.as_ref().map(|p| p.doc)
        && owner != uid
    {
        finish_document(app, owner);
        clear_picker_ui(app);
        return false;
    }
    if let Some((_, owner_uid, _, true)) = app.ui.picker_context.clone()
        && owner_uid != uid
    {
        finish_document(app, owner_uid);
        clear_picker_ui(app);
        return false;
    }
    if let Some((owner_target, owner_uid, owner_page, image_owner)) = app.ui.picker_context.clone()
        && owner_target == target
        && owner_uid == uid
        && image_owner
        && owner_page != page
    {
        close_picker(app);
        return false;
    }
    let image_owner =
        matches!(target, PickerTarget::Paint { .. }) && current_paint(app, &target).is_some_and(|paint| matches!(paint.kind, PaintKind::Image(_)));
    app.ui.picker_context = Some((target.clone(), uid, page, image_owner));

    let (fills, index, ids) = match &target {
        PickerTarget::Paint { fills, index, ids } => (*fills, *index, ids.clone()),
        _ => return true,
    };
    let original_is_image = ids.first().and_then(|id| app.session.doc().ok()?.node(*id)).is_some_and(|node| {
        let paints = if fills { &node.fills } else { &node.strokes };
        matches!(paints.get(index).map(|paint| &paint.kind), Some(PaintKind::Image(_)))
    });
    if !original_is_image {
        return true;
    }

    let selected = app.session.selection();
    // The popup was opened for these layers (several can share one image paint): keep editing them all.
    if same_layers(&ids, &selected) {
        return true;
    }
    if selected.len() != 1 {
        close_picker(app);
        return false;
    }
    let selected_id = selected[0];
    let Some(node) = app.session.doc().ok().and_then(|doc| doc.node(selected_id)) else {
        close_picker(app);
        return false;
    };
    let target_image = |fills: bool, index: usize| {
        let paints = if fills { &node.fills } else { &node.strokes };
        matches!(paints.get(index).map(|paint| &paint.kind), Some(PaintKind::Image(_)))
    };
    let (fills, index) = if target_image(fills, index) {
        (fills, index)
    } else if let Some(index) = node.fills.iter().position(|paint| matches!(paint.kind, PaintKind::Image(_))) {
        (true, index)
    } else if let Some(index) = node.strokes.iter().position(|paint| matches!(paint.kind, PaintKind::Image(_))) {
        (false, index)
    } else {
        close_picker(app);
        return false;
    };
    let next = PickerTarget::Paint { fills, index, ids: selected };
    if next == target {
        return true;
    }
    finish_with(app, false);
    if let Some(pop) = app.ui.picker_popover.as_mut() {
        pop.clear_anchor();
    }
    app.ui.picker_context = Some((next.clone(), uid, page, true));
    app.ui.picker = Some(next);
    true
}

/// The selected gradient stop in the picker (shared with the on-canvas stops).
pub fn stop_id() -> Id {
    Id::unique("cp_stop")
}

/// Apply a swatch colour: a solid paint's colour, or the selected gradient stop's.
fn set_color(app: &mut FigApp, target: &PickerTarget, paint: &mut Paint, c: Color, stop: Id, ui: &Ui) {
    match &mut paint.kind {
        PaintKind::Solid { color } => {
            *color = c.with_alpha(1.0);
            paint.opacity = c.a;
        }
        PaintKind::Gradient(g) => {
            let sel: usize = ui.data(|d| d.get_temp(stop)).unwrap_or(0);
            if let Some(s) = g.stops.get_mut(sel) {
                s.color = c;
            }
        }
        PaintKind::Image(_) | PaintKind::Pattern(_) => return,
    }
    write(app, target, paint, false);
}

/// The page's most used solid colours, recomputed only when the document snapshot changes.
fn page_colors(app: &FigApp, ui: &Ui) -> Vec<Color> {
    let Ok(ds) = app.session.ds() else { return vec![] };
    let key = (std::sync::Arc::as_ptr(&ds.doc) as usize, ds.page);
    let cache_id = Id::unique("cp_doc_colors");
    if let Some((k, colors)) = ui.data(|d| d.get_temp::<((usize, figcraft_doc::NodeId), Vec<Color>)>(cache_id))
        && k == key
    {
        return colors;
    }
    let colors: Vec<Color> = figcraft_engine::cmd::styles::document_colors(&ds.doc, ds.page).into_iter().take(21).map(|(c, _)| c).collect();
    ui.data_mut(|d| d.insert_temp(cache_id, (key, colors.clone())));
    colors
}

/// Colour models the value row can show.
const MODELS: [&str; 7] = ["Hex", "RGB", "HSL", "HSB", "LCH", "OKLCH", "CSS"];

/// The model dropdown with its fields and the alpha field. When editing a gradient stop, `scope`
/// isolates field IDs per stop so a pending edit cannot spill onto another stop after switching.
/// Returns a new colour and whether the edit is done (false while a field is being scrubbed).
fn model_fields(ui: &mut Ui, c: Color, scope: Option<usize>) -> Option<(Color, bool)> {
    let field_id = |base: &'static str| match scope {
        Some(i) => Id::unique((base, "stop", i)),
        None => Id::unique(base),
    };
    let model_id = Id::unique("cp_model");
    let model: usize = ui.data(|d| d.get_temp(model_id)).unwrap_or(0).min(MODELS.len() - 1);
    let mut out: Option<Color> = None;
    let mut done = true;
    widgets::start_row(ui, 16.0, |ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        // "LCH" and "OKLCH" need a wider dropdown; their fields and alpha give up the room.
        let wide = matches!(MODELS.get(model).copied(), Some("LCH" | "OKLCH"));
        let resp = widgets::start_dropdown(ui, MODELS.get(model).copied().unwrap_or("Hex"), if wide { 66.0 } else { 52.0 }, None);
        crate::right::menu_popup(&resp).show(|ui| {
            for (i, m) in MODELS.iter().enumerate() {
                if crate::right::menu_item(ui, m, "") {
                    ui.data_mut(|d| d.insert_temp(model_id, i));
                    ui.close();
                }
            }
        });
        // `decimals` places shown; `step` is what a scrub or arrow moves by.
        let num = |ui: &mut Ui, id: &str, v: f64, w: f32, decimals: i32, step: f64| {
            let p = 10f64.powi(decimals);
            let fid = match scope {
                Some(i) => Id::unique(("cp_f", "stop", i, id)),
                None => Id::unique(("cp_f", id)),
            };
            match widgets::number_field(ui, fid, widgets::Lead::None, Some((v * p).round() / p), "", w, step) {
                Some(widgets::FieldEdit::Set(x)) => Some((x, true)),
                Some(widgets::FieldEdit::Scrub(x, end)) => Some((x, end)),
                None => None,
            }
        };
        let name = MODELS.get(model).copied().unwrap_or("Hex");
        match name {
            "RGB" => {
                let [r, g, b, _] = c.to_rgba8();
                let vals = [f64::from(r), f64::from(g), f64::from(b)];
                for (k, v) in vals.iter().enumerate() {
                    if let Some((x, end)) = num(ui, ["r", "g", "b"][k.min(2)], *v, 31.0, 0, 1.0) {
                        done = end;
                        let mut rgb = vals;
                        if let Some(slot) = rgb.get_mut(k) {
                            *slot = x.clamp(0.0, 255.0);
                        }
                        out = Some(Color::new(rgb[0] as f32 / 255.0, rgb[1] as f32 / 255.0, rgb[2] as f32 / 255.0, c.a));
                    }
                }
            }
            "HSL" | "HSB" | "LCH" | "OKLCH" => {
                let Some(spec) = Polar::of(name) else { return };
                // The values last shown or typed stay while the colour is theirs: a chroma lowered to
                // fit sRGB, or a hue on a grey, isn't read back from the colour on the next frame.
                let kept_id = field_id("cp_polar");
                let rgba = c.to_rgba8();
                let vals = ui
                    .data(|d| d.get_temp::<(&'static str, [f64; 3], [u8; 4])>(kept_id))
                    .filter(|(m, _, k)| *m == name && *k == rgba)
                    .map_or_else(|| spec.values(c), |(_, v, _)| v);
                let mut kept = vals;
                for (k, (v, f)) in vals.iter().zip(spec.fields()).enumerate() {
                    let w = if !wide {
                        31.0
                    } else if f.decimals > 0 {
                        30.0
                    } else {
                        27.0
                    };
                    if let Some((x, end)) = num(ui, f.id, *v, w, f.decimals, f.step) {
                        done = end;
                        let mut v3 = vals;
                        if let Some(slot) = v3.get_mut(k) {
                            *slot = if f.wraps { x.rem_euclid(360.0) } else { x.clamp(0.0, f.max) };
                        }
                        let col = spec.color(v3).with_alpha(c.a);
                        kept = v3;
                        out = Some(col);
                    }
                }
                let shown = out.unwrap_or(c).to_rgba8();
                ui.data_mut(|d| d.insert_temp(kept_id, (name, kept, shown)));
            }
            "CSS" => {
                if let Some(text) = widgets::text_field(ui, field_id("cp_css"), &c.to_css(), 152.0, "") {
                    out = Color::parse_css(&text);
                }
            }
            _ => {
                if let Some(h) = widgets::text_field(ui, field_id("cp_hex"), &c.to_hex(), 101.0, "") {
                    out = Color::from_hex_or_name(&h).map(|h| h.with_alpha(if h.a < 1.0 { h.a } else { c.a }));
                }
            }
        }
        if MODELS.get(model) != Some(&"CSS") {
            let alpha = Some((f64::from(out.unwrap_or(c).a) * 100.0).round());
            let edit = match widgets::number_field(ui, field_id("cp_a"), widgets::Lead::None, alpha, "%", if wide { 40.0 } else { 44.0 }, 1.0) {
                Some(widgets::FieldEdit::Set(v)) => Some((v, true)),
                Some(widgets::FieldEdit::Scrub(v, end)) => Some((v, end)),
                None => None,
            };
            if let Some((v, end)) = edit {
                done = end;
                out = Some(out.unwrap_or(c).with_alpha((v / 100.0).clamp(0.0, 1.0) as f32));
            }
        }
    });
    out.map(|c| (c, done))
}

/// One field of a [`Polar`] model: its id, decimals shown, scrub/arrow step and range (0..=max,
/// or a hue that wraps at 360).
struct PolarField {
    id: &'static str,
    decimals: i32,
    step: f64,
    max: f64,
    wraps: bool,
}

const fn field(id: &'static str, decimals: i32, step: f64, max: f64) -> PolarField {
    PolarField { id, decimals, step, max, wraps: false }
}

const fn hue(id: &'static str) -> PolarField {
    PolarField { id, decimals: 0, step: 1.0, max: 360.0, wraps: true }
}

/// The three-field models: HSL, HSB, LCH and OKLCH, shown in their CSS units (percentages for
/// saturation and lightness, OKLCH lightness in percent).
#[derive(Clone, Copy)]
enum Polar {
    Hsl,
    Hsb,
    Lch,
    Oklch,
}

impl Polar {
    fn of(name: &str) -> Option<Self> {
        Some(match name {
            "HSL" => Self::Hsl,
            "HSB" => Self::Hsb,
            "LCH" => Self::Lch,
            "OKLCH" => Self::Oklch,
            _ => return None,
        })
    }

    const HSL_FIELDS: [PolarField; 3] = [hue("hsl_h"), field("hsl_s", 0, 1.0, 100.0), field("hsl_l", 0, 1.0, 100.0)];
    const HSB_FIELDS: [PolarField; 3] = [hue("hsb_h"), field("hsb_s", 0, 1.0, 100.0), field("hsb_b", 0, 1.0, 100.0)];
    const LCH_FIELDS: [PolarField; 3] = [field("lch_l", 0, 1.0, 100.0), field("lch_c", 0, 1.0, 230.0), hue("lch_h")];
    const OKLCH_FIELDS: [PolarField; 3] = [field("oklch_l", 0, 1.0, 100.0), field("oklch_c", 2, 0.01, 0.5), hue("oklch_h")];

    const fn fields(self) -> &'static [PolarField; 3] {
        match self {
            Self::Hsl => &Self::HSL_FIELDS,
            Self::Hsb => &Self::HSB_FIELDS,
            Self::Lch => &Self::LCH_FIELDS,
            Self::Oklch => &Self::OKLCH_FIELDS,
        }
    }

    fn values(self, c: Color) -> [f64; 3] {
        let v = match self {
            Self::Hsl => {
                let x = figcraft_color::Hsl::from_color(c);
                [x.h, x.s * 100.0, x.l * 100.0]
            }
            Self::Hsb => {
                let x = Hsb::from_color(c);
                [x.h, x.s * 100.0, x.b * 100.0]
            }
            Self::Lch => {
                let x = figcraft_color::Lch::from_color(c);
                [x.l, x.c, x.h]
            }
            Self::Oklch => {
                let x = figcraft_color::Oklch::from_color(c);
                [x.l * 100.0, x.c, x.h]
            }
        };
        v.map(f64::from)
    }

    /// Opaque.
    fn color(self, v: [f64; 3]) -> Color {
        let [a, b, d] = v.map(|v| v as f32);
        match self {
            Self::Hsl => figcraft_color::Hsl { h: a, s: b / 100.0, l: d / 100.0 }.to_color(),
            Self::Hsb => Hsb { h: a, s: b / 100.0, b: d / 100.0 }.to_color(),
            Self::Lch => figcraft_color::Lch { l: a, c: b, h: d }.to_color(),
            Self::Oklch => figcraft_color::Oklch { l: a / 100.0, c: b, h: d }.to_color(),
        }
    }
}

fn hue_color(ctx: &egui::Context, h: f32) -> Color32 {
    doc_c32(ctx, Hsb { h, s: 1.0, b: 1.0 }.to_color())
}

/// Side of the saturation/brightness square: the picker's width less 16 points on either side.
const AREA: f32 = 208.0;

/// Draw the saturation/value square, `lines` over it (saturation, brightness, both 0..=1) and its
/// knob, updating `hsb.s` and `hsb.b` on click or drag; returns `(changed, done)`.
struct SvContrastOverlay<'a> {
    lines: &'a [Vec<(f32, f32)>],
    probe: Option<&'a figcraft_engine::contrast::FillProbe>,
    alpha: f32,
    needed: f32,
    /// Nearest passing `(s, b, color)` previewed while hovering the failing contrast badge.
    fix_preview: Option<(f32, f32, Color)>,
    reduce_motion: bool,
}

const SV_RADIUS: f32 = 6.0;

fn sv_square(ui: &mut Ui, rect: Rect, hsb: &mut Hsb, overlay: &SvContrastOverlay<'_>) -> (bool, bool) {
    // White → hue horizontally, then transparent → black vertically, clipped to rounded corners.
    let mut m = Mesh::default();
    let hc = hue_color(ui.ctx(), hsb.h);
    let corners = [(rect.left_top(), Color32::WHITE), (rect.right_top(), hc), (rect.right_bottom(), hc), (rect.left_bottom(), Color32::WHITE)];
    for (p, c) in corners {
        m.colored_vertex(p, c);
    }
    m.add_triangle(0, 1, 2);
    m.add_triangle(0, 2, 3);
    ui.painter().add(widgets::rounded::clip_mesh_to_rounded_rect(&m, rect, SV_RADIUS));
    let mut m2 = Mesh::default();
    for (p, c) in [
        (rect.left_top(), Color32::TRANSPARENT),
        (rect.right_top(), Color32::TRANSPARENT),
        (rect.right_bottom(), Color32::BLACK),
        (rect.left_bottom(), Color32::BLACK),
    ] {
        m2.colored_vertex(p, c);
    }
    m2.add_triangle(0, 1, 2);
    m2.add_triangle(0, 2, 3);
    ui.painter().add(widgets::rounded::clip_mesh_to_rounded_rect(&m2, rect, SV_RADIUS));
    // Subtle dot grid across the low-contrast (failing) region of the SV square.
    if let Some(probe) = overlay.probe {
        const DOT_STEP: f32 = 6.0;
        const DOT_RADIUS: f32 = 0.9;
        let dot_color = Color32::from_white_alpha(90);
        let mut y = rect.min.y + DOT_STEP * 0.5;
        while y <= rect.max.y - 1.5 {
            let b = (1.0 - (y - rect.min.y) / rect.height()).clamp(0.0, 1.0);
            let mut x = rect.min.x + DOT_STEP * 0.5;
            while x <= rect.max.x - 1.5 {
                let p = pos2(x, y);
                if widgets::rounded::point_in_rounded_rect(p, rect, SV_RADIUS) {
                    let s = ((x - rect.min.x) / rect.width()).clamp(0.0, 1.0);
                    let c = Hsb { h: hsb.h, s, b }.to_color().with_alpha(overlay.alpha);
                    if probe.contrast(c).ratio < overlay.needed {
                        ui.painter().circle_filled(p, DOT_RADIUS, dot_color);
                    }
                }
                x += DOT_STEP;
            }
            y += DOT_STEP;
        }
    }
    // A white line with a dark edge, seen on any hue and brightness.
    for line in overlay.lines {
        let points: Vec<_> = line.iter().map(|&(s, b)| pos2(rect.min.x + s * rect.width(), rect.min.y + (1.0 - b) * rect.height())).collect();
        let dark = widgets::rounded::clipped_polyline_stroke_mesh(&points, 3.0, Color32::from_black_alpha(80), rect, SV_RADIUS);
        if !dark.is_empty() {
            ui.painter().add(dark);
        }
        let light = widgets::rounded::clipped_polyline_stroke_mesh(&points, 1.5, Color32::WHITE, rect, SV_RADIUS);
        if !light.is_empty() {
            ui.painter().add(light);
        }
    }
    ui.painter().rect_stroke(rect, CornerRadius::same(SV_RADIUS as u8), Stroke::new(1.0, Tokens::get(ui.ctx()).border), StrokeKind::Inside);
    let resp = ui.interact(rect, Id::unique("cp_sv"), Sense::click_and_drag());
    let mut changed = false;
    if (resp.dragged() || resp.clicked() || resp.drag_started())
        && let Some(p) = resp.interact_pointer_pos()
    {
        hsb.s = ((p.x - rect.min.x) / rect.width()).clamp(0.0, 1.0);
        hsb.b = 1.0 - ((p.y - rect.min.y) / rect.height()).clamp(0.0, 1.0);
        changed = true;
    }
    let knob = pos2(rect.min.x + hsb.s * rect.width(), rect.min.y + (1.0 - hsb.b) * rect.height());
    // When hovering the failing contrast badge, animate a preview ring from the knob to the nearest passing color.
    let anim_id = Id::unique("cp_contrast_fix_hover_t");
    if let Some((ts, tb, target_color)) = overlay.fix_preview {
        let reduce_motion = overlay.reduce_motion || ui.style().animation_time == 0.0;
        let eased = if reduce_motion {
            1.0
        } else {
            let now = ui.input(|i| i.time);
            let start = ui.data_mut(|d| *d.get_temp_mut_or(anim_id, now));
            let raw_t = ((now - start) as f32 / 0.35).clamp(0.0, 1.0);
            if raw_t < 1.0 {
                ui.ctx().request_repaint();
            }
            1.0 - (1.0 - raw_t).powi(3)
        };
        let target_pos = pos2(rect.min.x + ts * rect.width(), rect.min.y + (1.0 - tb) * rect.height());
        let preview_pos = knob.lerp(target_pos, eased);
        ui.painter().circle_filled(preview_pos, 4.0, doc_c32(ui.ctx(), target_color));
        ui.painter().circle_stroke(preview_pos, 4.5, Stroke::new(1.5, Color32::WHITE));
        ui.painter().circle_stroke(preview_pos, 5.5, Stroke::new(1.0, Color32::from_black_alpha(90)));
    } else {
        ui.data_mut(|d| d.remove_temp::<f64>(anim_id));
    }
    ui.painter().circle_stroke(knob, 6.0, Stroke::new(2.0, Color32::WHITE));
    ui.painter().circle_stroke(knob, 7.0, Stroke::new(1.0, Color32::from_black_alpha(80)));
    (changed, resp.drag_stopped() || resp.clicked())
}

/// Draw the hue gradient and knob, updating `hsb.h` clamped below 360; returns
/// `(changed, done)`.
fn hue_slider(ui: &mut Ui, rect: Rect, hsb: &mut Hsb) -> (bool, bool) {
    let r = rect.height() * 0.5;
    let ctx = ui.ctx().clone();
    let m = widgets::rounded::gradient_strip_mesh(rect, r, 12, |t| hue_color(&ctx, t * 360.0));
    ui.painter().add(m);
    ui.painter().rect_stroke(rect, CornerRadius::same(r.round() as u8), Stroke::new(1.0, Tokens::get(ui.ctx()).border), StrokeKind::Inside);
    slider_knob(ui, rect, hsb.h / 360.0, Id::unique("cp_hue"))
        .map(|(t, done)| {
            hsb.h = (t * 360.0).clamp(0.0, 359.9);
            (true, done)
        })
        .unwrap_or((false, false))
}

fn slider_knob(ui: &mut Ui, rect: Rect, t: f32, id: Id) -> Option<(f32, bool)> {
    let resp = ui.interact(rect.expand(4.0), id, Sense::click_and_drag());
    let x = rect.min.x + t.clamp(0.0, 1.0) * rect.width();
    ui.painter().circle_stroke(pos2(x, rect.center().y), rect.height() / 2.0 + 1.0, Stroke::new(2.0, Color32::WHITE));
    ui.painter().circle_stroke(pos2(x, rect.center().y), rect.height() / 2.0 + 2.0, Stroke::new(1.0, Color32::from_black_alpha(80)));
    if (resp.dragged() || resp.clicked() || resp.drag_started())
        && let Some(p) = resp.interact_pointer_pos()
    {
        return Some((((p.x - rect.min.x) / rect.width()).clamp(0.0, 1.0), resp.drag_stopped() || resp.clicked()));
    }
    if resp.drag_stopped() {
        return Some((t, true));
    }
    None
}

/// Draw the checkerboard and transparent-to-opaque alpha gradient with a knob; returns the
/// new alpha and done state, or `None` when the slider is not interacting.
fn alpha_slider(ui: &mut Ui, rect: Rect, color: Color) -> Option<(f32, bool)> {
    let r = rect.height() * 0.5;
    widgets::checker_rounded(ui.painter(), rect, rect.height() / 2.0, r);
    let mut m = Mesh::default();
    let opaque = doc_c32(ui.ctx(), color.with_alpha(1.0));
    for (p, c) in [
        (rect.left_top(), Color32::TRANSPARENT),
        (rect.right_top(), opaque),
        (rect.right_bottom(), opaque),
        (rect.left_bottom(), Color32::TRANSPARENT),
    ] {
        m.colored_vertex(p, c);
    }
    m.add_triangle(0, 1, 2);
    m.add_triangle(0, 2, 3);
    ui.painter().add(widgets::rounded::clip_mesh_to_rounded_rect(&m, rect, r));
    ui.painter().rect_stroke(rect, CornerRadius::same(r.round() as u8), Stroke::new(1.0, Tokens::get(ui.ctx()).border), StrokeKind::Inside);
    slider_knob(ui, rect, color.a, Id::unique("cp_alpha"))
}

/// The image files the picker offers.
pub(crate) const IMAGE_FILES: [&str; 10] = ["png", "jpg", "jpeg", "webp", "gif", "tif", "tiff", "heic", "heif", "avif"];

fn image_pending_id() -> Id {
    Id::unique("cp_image_pending")
}

/// Whether the Image tab of `target` shows its placeholder: chosen, with no file yet.
fn image_pending(ctx: &egui::Context, target: &PickerTarget) -> bool {
    ctx.data(|d| d.get_temp::<String>(image_pending_id())).is_some_and(|k| k == format!("{target:?}"))
}

/// Show the Image tab's placeholder for `target`, or (`None`) for nothing.
fn set_image_pending(ctx: &egui::Context, target: Option<&PickerTarget>) {
    ctx.data_mut(|d| {
        d.remove::<String>(image_pending_id());
        if let Some(t) = target {
            d.insert_temp(image_pending_id(), format!("{t:?}"));
        }
    });
}

/// Whether `target` is a paint of the regions selected in vector edit mode (#1875): the picker
/// shows the regions' own fills, which the image commands don't reach, so
/// their image edits are written as paints like any other.
fn region_backed(app: &FigApp, target: &PickerTarget) -> bool {
    match target {
        PickerTarget::Paint { fills: true, ids, .. } => figcraft_engine::vectoredit::selected_regions_fills(&app.session, ids).is_some(),
        _ => false,
    }
}

/// `image.replace`'s parameters (without the file) for the paint `target` edits: layers' fills
/// and strokes, a text range's fill, a colour style's paint or a Selection colors row's slots.
/// `None` for a target the command doesn't reach (a region's own paint, a page background...).
fn image_params(app: &FigApp, target: &PickerTarget) -> Option<serde_json::Value> {
    Some(match target {
        PickerTarget::Paint { .. } if region_backed(app, target) => return None,
        PickerTarget::Paint { fills, index, ids } => json!({"ids": ids, "target": if *fills { "fill" } else { "stroke" }, "index": index}),
        // The picker edits the range's first fill.
        PickerTarget::TextRange { id, start, end } => {
            let slot = figcraft_engine::selection_colors::PaintTarget { id: *id, fills: true, index: 0, range: Some((*start, *end)) };
            json!({"slots": [slot]})
        }
        PickerTarget::Style { id, index } => json!({"style": id, "index": index}),
        PickerTarget::SelectionColor { targets, .. } => json!({"slots": targets}),
        _ => return None,
    })
}

/// Where a file dragged over the window would become the open picker's image, and the parameters
/// that does it: the picker, while it shows an image paint or the Image tab's placeholder. A
/// platform doesn't say where a dragged file is until it can: an unknown position is the picker's.
pub(crate) fn image_drop_target(app: &FigApp, ctx: &egui::Context) -> Option<(Rect, serde_json::Value)> {
    let target = app.ui.picker.as_ref()?;
    // A paint `image.replace` doesn't reach (a region's own) takes no drop; the file goes to the
    // canvas as it would without the picker.
    let params = image_params(app, target)?;
    if !image_pending(ctx, target) && !matches!(current_paint(app, target)?.kind, PaintKind::Image(_)) {
        return None;
    }
    let rect = ctx.memory(|m| m.area_rect(window_id()))?;
    ctx.input(|i| i.pointer.hover_pos()).is_none_or(|p| rect.contains(p)).then_some((rect, params))
}

/// The bytes of a picked `file`: its `path`, or its base64 `data` where there are no paths.
fn picked_bytes(file: &serde_json::Value) -> Option<Vec<u8>> {
    use base64::Engine as _;
    match file["path"].as_str() {
        Some(path) => figcraft_engine::file_access::read_capped(path, figcraft_doc::ImageData::MAX_BYTES).ok(),
        None => base64::engine::general_purpose::STANDARD.decode(file["data"].as_str()?).ok(),
    }
}

/// Ask for an image file for `target`: an image paint keeps its fill mode, crop, position and
/// adjustments.
fn upload_image(app: &mut FigApp, target: &PickerTarget) {
    let target = target.clone();
    // Camera raw files fill as the image they develop to; a video fills as a video.
    let files: Vec<&str> =
        IMAGE_FILES.iter().chain(figcraft_format::raw::openable_extensions()).chain(&figcraft_format::video::EXTENSIONS).copied().collect();
    app.pick_file(tr("Choose image"), &files, true, move |app, file| take_picked_file(app, &target, &file));
}

/// Make the picked `file` (its `path`, or its `data` where there are no paths) `target`'s image.
pub(crate) fn take_picked_file(app: &mut FigApp, target: &PickerTarget, file: &serde_json::Value) {
    if let Some(mut params) = image_params(app, target) {
        for key in ["path", "data"] {
            if let Some(v) = file.get(key) {
                params[key] = v.clone();
            }
        }
        app.run("image.replace", params);
        return;
    }
    let Some(bytes) = picked_bytes(file) else { return };
    if let Some(hash) = add_picked_image(app, bytes) {
        fill_with_image(app, target, hash);
    }
}

/// Register a picked file's `bytes` as the image commands do (a video, a camera raw file, any
/// image that decodes); `None`, with a toast saying why, for one that can't be used.
fn add_picked_image(app: &mut FigApp, bytes: Vec<u8>) -> Option<String> {
    let added = app.session.doc_mut().ok().map(|d| figcraft_engine::cmd::create::add_readable_image(d, bytes))?;
    match added {
        Ok((hash, _, _)) => Some(hash),
        Err(why) => {
            app.toast(why);
            None
        }
    }
}

/// Make `target`'s paint an image fill of `hash`, as a region's own fill takes a picked file.
fn fill_with_image(app: &mut FigApp, target: &PickerTarget, hash: String) {
    if let Some(mut paint) = current_paint(app, target) {
        paint.kind = Paint::image(hash, ImageScaleMode::Fill).kind;
        write(app, target, &paint, false);
    }
}

/// The image `hash` as a texture at most `side` pixels across, kept while it stays the one shown.
fn image_texture(app: &FigApp, ctx: &egui::Context, hash: &str, side: f64) -> Option<egui::TextureHandle> {
    let id = Id::unique("cp_image_texture");
    if let Some((_, tex)) = ctx.data(|d| d.get_temp::<(String, egui::TextureHandle)>(id)).filter(|(h, _)| h == hash) {
        return Some(tex);
    }
    let doc = app.session.doc().ok()?;
    let pix = figcraft_render::images::shown(hash, doc.images.get(hash), &ImageFilters::default(), doc.color_profile, side)?;
    let tex = ctx.load_texture("cp-image", crate::render_worker::screen_image(&pix, doc.color_profile), egui::TextureOptions::LINEAR);
    ctx.data_mut(|d| d.insert_temp(id, (hash.to_string(), tex.clone())));
    Some(tex)
}

/// The asset preview: the paint's image, or checkers until there is one, and the upload button. A
/// file dropped on it takes the image's place (`image_drop_target`).
fn image_well(app: &mut FigApp, ui: &mut Ui, target: &PickerTarget, paint: &Paint, t: &Tokens) {
    let w = ui.available_width();
    let (r, _) = ui.allocate_exact_size(vec2(w, 120.0), Sense::hover());
    let frame = r.shrink2(vec2(16.0, 0.0));
    widgets::checker_rounded(ui.painter(), frame, 8.0, 4.0);
    let ppp = f64::from(ui.ctx().pixels_per_point());
    if let PaintKind::Image(img) = &paint.kind
        && let Some(tex) = image_texture(app, ui.ctx(), &img.image, f64::from(frame.width()) * ppp)
    {
        let [tw, th] = tex.size().map(|v| v.max(1) as f32);
        let k = (frame.width() / tw).min(frame.height() / th);
        let shown = Rect::from_center_size(frame.center(), vec2(tw * k, th * k));
        let mut mesh = Mesh::with_texture(tex.id());
        mesh.add_rect_with_uv(shown, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        ui.painter().add(widgets::rounded::clip_mesh_to_rounded_rect(&mesh, frame, 4.0));
    }
    ui.painter().rect_stroke(frame, CornerRadius::same(4), Stroke::new(1.0, t.border), StrokeKind::Inside);
    widgets::start_row(ui, 16.0, |ui| {
        if widgets::button(ui, tr("Upload from computer"), false, true).clicked() {
            upload_image(app, target);
        }
    });
}

/// The row of paint kinds (solid, gradient, image, pattern) with `paint`'s kind selected, and the
/// paint's blend mode and optional contrast toggle buttons at the end of the row.
fn paint_type_row(ui: &mut Ui, app: &mut FigApp, target: &PickerTarget, paint: &mut Paint, has_contrast: bool) {
    let t = Tokens::get(ui.ctx());
    let kinds = [(Icon::Fill, tr("Solid")), (Icon::GradientLinear, tr("Gradient")), (Icon::Image, tr("Image")), (Icon::ViewGrid, tr("Pattern"))];
    let active = match &paint.kind {
        _ if image_pending(ui.ctx(), target) => 2,
        PaintKind::Solid { .. } => 0,
        PaintKind::Gradient(_) => 1,
        PaintKind::Image(_) => 2,
        PaintKind::Pattern(_) => 3,
    };
    // Mirrored, the tabs read from the right: Solid at the right end, Blend mode at the left.
    widgets::start_row(ui, 12.0, |ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let mut clicked = None;
        for (i, &(icon, tip)) in kinds.iter().enumerate() {
            let on = i == active;
            let (rect, resp) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::click());
            let resp = resp.on_hover_text(tip);
            crate::a11y::toggle(&resp, tip, on);
            if on || resp.hovered() {
                ui.painter().rect_filled(rect, CornerRadius::same(6), t.hover);
            }
            let glyph = Rect::from_center_size(rect.center(), vec2(14.0, 14.0));
            icons::paint(ui.painter(), glyph, icon, if on || resp.hovered() { t.icon } else { t.icon_secondary });
            if resp.clicked() {
                clicked = Some(i);
            }
        }
        if let Some(i) = clicked {
            commit_pending_solid_edits(app, ui.ctx(), target, paint);
            commit_pending_stop_edits(app, ui.ctx(), target, paint);
            let base = paint.preview_color();
            let choosing = i == 2;
            let keeping_gradient = i == 1 && matches!(paint.kind, PaintKind::Gradient(_));
            let old_gradient_stops = match &paint.kind {
                PaintKind::Gradient(g) => Some(g.stops.len()),
                _ => None,
            };
            set_image_pending(ui.ctx(), choosing.then_some(target).filter(|_| !matches!(paint.kind, PaintKind::Image(_))));
            paint.kind = match i {
                0 => PaintKind::Solid { color: base.with_alpha(1.0) },
                1 => match &paint.kind {
                    PaintKind::Gradient(_) => paint.kind.clone(),
                    _ => PaintKind::Gradient(Gradient::default_for(GradientKind::Linear, base)),
                },
                // Nothing changes until there is a file: the tab shows the placeholder.
                2 => paint.kind.clone(),
                _ => match pattern_sources(app, target).first() {
                    Some((id, _)) => Paint::pattern(id.0).kind,
                    None => {
                        app.toast(tr("Add a layer or component to tile first").to_string());
                        paint.kind.clone()
                    }
                },
            };
            if let Some(n) = old_gradient_stops
                && !matches!(paint.kind, PaintKind::Gradient(_))
            {
                clear_stop_drafts(ui.ctx(), 0..n);
            }
            if !choosing && !keeping_gradient {
                write(app, target, paint, false);
            }
        }
        let rtl = widgets::rtl(ui);
        let end = if rtl { egui::Layout::left_to_right(egui::Align::Center) } else { egui::Layout::right_to_left(egui::Align::Center) };
        ui.with_layout(end, |ui| {
            ui.add_space(8.0);
            ui.spacing_mut().item_spacing.x = 4.0;
            if has_contrast {
                let open = app.session.prefs.contrast_open;
                let label = tr("Contrast");
                let toggle = icons::button(ui, Icon::Contrast, 24.0, open, label);
                crate::a11y::disclosure(&toggle, label, open);
                if toggle.clicked() {
                    app.session.prefs.contrast_open = !open;
                    app.save_prefs();
                }
            }
            let blend_open_id = Id::unique("cp_blend_open");
            let blend_was_open = ui.data(|d| d.get_temp::<bool>(blend_open_id).unwrap_or(false));
            let blend_label = format!("{}: {}", tr("Blend mode"), tr(paint.blend.label()));
            let resp = icons::button(ui, Icon::Blend, 24.0, blend_was_open || paint.blend != BlendMode::Normal, &blend_label);
            let blend_now_open = crate::a11y::menu_open(&resp);
            ui.data_mut(|d| d.insert_temp(blend_open_id, blend_now_open));
            if blend_now_open != blend_was_open {
                ui.ctx().request_repaint();
            }
            crate::a11y::menu_button(&resp, &blend_label, blend_now_open);
            crate::right::menu_popup(&resp).width(200.0).show(|ui| {
                let ctx = ui.ctx().clone();
                if let Some(b) = crate::right::blend_menu(ui, false, Some(paint.blend), |b| preview_blend(app, &ctx, target, paint, b)) {
                    paint.blend = b;
                    write(app, target, paint, false);
                }
            });
        });
    });
}

/// A full-width 1-point horizontal hairline separating sections inside the popover.
fn divider(ui: &mut Ui, t: &Tokens) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(r, CornerRadius::ZERO, t.border);
}

/// The image paint's scale mode dropdown at the start and Rotate 90° button pinned to the end.
fn image_scale_row(app: &mut FigApp, ui: &mut Ui, target: &PickerTarget, paint: &mut Paint, img: &mut ImagePaint) {
    widgets::start_row(ui, 16.0, |ui| {
        let resp = widgets::start_dropdown(ui, tr(&format!("{:?}", img.scale_mode)), 100.0, None);
        crate::right::menu_popup(&resp).show(|ui| {
            for (l, m) in [
                (tr("Fill"), ImageScaleMode::Fill),
                (tr("Fit"), ImageScaleMode::Fit),
                (tr("Crop"), ImageScaleMode::Crop),
                (tr("Tile"), ImageScaleMode::Tile),
            ] {
                if crate::right::menu_item(ui, l, "") {
                    img.scale_mode = m;
                    paint.kind = PaintKind::Image(img.clone());
                    write(app, target, paint, false);
                    ui.close();
                }
            }
        });
        let rtl = widgets::rtl(ui);
        let end = if rtl { egui::Layout::left_to_right(egui::Align::Center) } else { egui::Layout::right_to_left(egui::Align::Center) };
        ui.with_layout(end, |ui| {
            ui.add_space(16.0);
            if icons::button(ui, Icon::Rotate90, 24.0, false, tr("Rotate 90°")).clicked() {
                img.rotation = (img.rotation + 1) % 4;
                if img.scale_mode == ImageScaleMode::Crop {
                    img.crop = None;
                }
                paint.kind = PaintKind::Image(img.clone());
                write(app, target, paint, false);
            }
        });
    });
}

/// A bipolar center-zero adjustment slider over `-1.0..=1.0`: a 4 pt rounded track, square-ended
/// accent fill from the center zero to the thumb, a 1.5×6 center zero tick painted above the fill,
/// and a 12×12 white thumb on top. Updates `v` on press or drag and returns the widget response.
fn bipolar_slider_key(ui: &Ui, v: &mut f32) {
    let mut arrows = 0;
    let delta = ui.input_mut(|i| {
        let mods = i.modifiers;
        let step = if mods.shift { 0.1 } else { 0.01 };
        let left = i.count_and_consume_key(mods, egui::Key::ArrowLeft) + i.count_and_consume_key(mods, egui::Key::ArrowDown);
        let right = i.count_and_consume_key(mods, egui::Key::ArrowRight) + i.count_and_consume_key(mods, egui::Key::ArrowUp);
        arrows = left + right;
        if arrows > 0 {
            let dir = right as f32 - left as f32;
            Some((*v + dir * step).clamp(-1.0, 1.0))
        } else if i.consume_key(mods, egui::Key::Home) {
            Some(-1.0)
        } else if i.consume_key(mods, egui::Key::End) {
            Some(1.0)
        } else {
            None
        }
    });
    if arrows > 0 {
        ui.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
    }
    if let Some(next) = delta {
        *v = (next * 100.0).round() / 100.0;
    }
}

fn bipolar_slider(ui: &mut Ui, id: Id, v: &mut f32, width: f32, name: &str, t: &Tokens) -> egui::Response {
    let (rect, _) = ui.allocate_exact_size(vec2(width, widgets::FIELD_H), Sense::hover());
    let resp = ui.interact(rect, id, Sense::drag() | Sense::focusable_noninteractive());
    if let Some(next) = crate::a11y::slider_actions(&resp, name, f64::from(*v), -1.0, 1.0, 0.01) {
        *v = ((next as f32) * 100.0).round() / 100.0;
    }
    let track = Rect::from_center_size(rect.center(), vec2((width - 12.0).max(8.0), 4.0));
    let pointer =
        if resp.drag_stopped() { ui.input(|i| i.pointer.latest_pos()).or_else(|| resp.interact_pointer_pos()) } else { resp.interact_pointer_pos() };
    if (resp.is_pointer_button_down_on() || resp.dragged() || resp.drag_started() || resp.drag_stopped() || resp.clicked())
        && let Some(pos) = pointer
    {
        let f = ((pos.x - track.min.x) / track.width().max(1.0)).clamp(0.0, 1.0);
        *v = (f * 2.0 - 1.0).clamp(-1.0, 1.0);
    }
    if resp.has_focus() {
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(resp.id, egui::EventFilter { horizontal_arrows: true, vertical_arrows: true, ..Default::default() });
        });
        bipolar_slider_key(ui, v);
    }
    let p = ui.painter();
    p.rect_filled(track, CornerRadius::same(2), t.border);
    let mid_x = track.center().x;
    let thumb_x = track.min.x + ((*v + 1.0) * 0.5).clamp(0.0, 1.0) * track.width();
    if (thumb_x - mid_x).abs() > 0.25 {
        let fill = Rect::from_min_max(pos2(mid_x.min(thumb_x), track.min.y), pos2(mid_x.max(thumb_x), track.max.y));
        // Unrounded active fill so the center zero tick completely covers the center edge.
        p.rect_filled(fill, CornerRadius::ZERO, t.accent);
    }
    let tick = Rect::from_center_size(pos2(mid_x, track.center().y), vec2(1.5, 6.0));
    p.rect_filled(tick, CornerRadius::same(1), if t.dark { Color32::WHITE } else { t.text });
    let knob = pos2(thumb_x, track.center().y);
    p.circle_filled(knob, 6.0, Color32::WHITE);
    let ring = if resp.hovered() || resp.dragged() { crate::theme::accent_over(t, t.panel) } else { t.border_strong };
    p.circle_stroke(knob, 6.0, Stroke::new(1.0, ring));
    if resp.has_focus() {
        p.rect_stroke(rect, CornerRadius::same(5), Stroke::new(2.0, t.focus), StrokeKind::Inside);
    }
    resp
}

/// A video's play, scrub and time controls, then the image paint's colour profile, presets and
/// filter sliders.
fn image_controls(app: &mut FigApp, ui: &mut Ui, target: &PickerTarget, paint: &mut Paint, mut img: ImagePaint, t: &Tokens) {
    super::video_fill::controls(app, ui, target, &img, t);
    // The image's own colour profile (decoding converts it into the file's).
    let source = app.session.doc().ok().and_then(|d| figcraft_render::images::profile_name(&img.image, d.images.get(&img.image)));
    let source = match source.as_deref() {
        None => tr("Unknown — treated as sRGB"),
        Some("") => tr("Embedded profile"),
        Some(name) => name,
    };
    widgets::start_row(ui, 16.0, |ui| {
        let text = trf("Color profile: {name}", &[("name", &source)]);
        ui.add(crate::controls::Caption::new(egui::RichText::new(text).font(regular(11.0)).color(t.text_secondary)).truncate());
    });
    image_presets(app, ui, target, paint, img.filters);
    let adjustments = [tr("Exposure"), tr("Contrast"), tr("Saturation"), tr("Temperature"), tr("Tint"), tr("Highlights"), tr("Shadows")];
    let column = adjustment_label_width(ui, &adjustments);
    let apply_adjustment = apply_image_adjustment;
    for (label, val) in [
        (tr_noop("Exposure"), img.filters.exposure),
        (tr_noop("Contrast"), img.filters.panel_contrast()),
        (tr_noop("Saturation"), img.filters.saturation),
        (tr_noop("Temperature"), img.filters.temperature),
        (tr_noop("Tint"), img.filters.tint),
        (tr_noop("Highlights"), img.filters.highlights),
        (tr_noop("Shadows"), img.filters.shadows),
    ] {
        widgets::start_row(ui, 16.0, |ui| {
            // Labels share a column so the sliders line up.
            let (lr, _) = ui.allocate_exact_size(vec2(column, widgets::FIELD_H), Sense::hover());
            let rtl = widgets::rtl(ui);
            let at = if rtl { lr.right_center() } else { lr.left_center() };
            ui.painter().text(at, widgets::start_align(rtl), tr(label), regular(11.0), t.text);
            let mut v = val;
            let track_w = (ui.available_width() - 16.0 - 40.0 - ui.spacing().item_spacing.x).max(48.0);
            let r = bipolar_slider(ui, Id::unique(("cp_img_slider", label)), &mut v, track_w, tr(label), t);
            let primary = egui::PointerButton::Primary;
            // Keep the slider's drag capture from the press, even when the first move and release share a frame.
            // A release and another press in one frame can also leave the same drag active.
            let click = ui.input(|i| i.pointer.button_clicked(primary))
                && (r.clicked() || r.drag_stopped() || (!r.drag_started() && ui.ctx().dragged_id() == Some(r.id)));
            // egui counts clicks across buttons. Only a primary click on this slider can
            // continue its pending interaction, including when the first click hit the thumb.
            let owned = |app: &FigApp| {
                app.session
                    .ds()
                    .ok()
                    .and_then(|d| d.interaction.as_ref()?.control_click.as_ref())
                    .filter(|edit| edit.id == r.id.value())
                    .map(|edit| edit.released)
            };
            let pending = owned(app) == Some(true);
            // A recent click elsewhere can make egui count this slider's second click as a triple.
            let reset = pending && click && ui.input(|i| i.pointer.button_double_clicked(primary) || i.pointer.button_triple_clicked(primary));
            if reset {
                // The first track click may have detached a paint style. Reset from the original paint.
                let _ = app.session.cancel_interaction();
                let Some(original) = current_paint(app, target) else { return };
                *paint = original;
                let PaintKind::Image(original) = &paint.kind else { return };
                img = original.clone();
                v = 0.0;
            } else if pending && r.is_pointer_button_down_on() && ui.input(|i| i.pointer.could_any_button_be_click()) {
                // Wait until this second press becomes a click or an independent drag.
                v = val;
            }
            let live = r.is_pointer_button_down_on() || r.dragged() || r.drag_stopped() || click;
            if !reset && (click || (live && v != val)) {
                if app.session.ds().is_ok_and(|d| d.interaction.as_ref().is_some_and(|it| it.label == "Edit text")) {
                    let _ = figcraft_engine::textedit::checkpoint(&mut app.session);
                }
                if !app.session.begin_control_click("Color", r.id.value()).unwrap_or(false) {
                    return;
                }
            }
            if reset || v != val {
                let before = img.filters;
                apply_adjustment(&mut img.filters, label, v);
                if img.filters != before {
                    paint.kind = PaintKind::Image(img.clone());
                    write(app, target, paint, live);
                }
            }
            if click && !reset {
                if let Ok(d) = app.session.ds_mut()
                    && let Some(edit) = d.interaction.as_mut().and_then(|it| it.control_click.as_mut())
                {
                    edit.released = true;
                    app.canvas.click_pending_since = Some(ui.input(|i| i.time));
                    ui.ctx().request_repaint();
                }
            } else if reset || (r.drag_stopped() && owned(app).is_some()) {
                finish(app);
                let _ = figcraft_engine::textedit::resume(&mut app.session);
            }
            r.on_hover_text(tr("Double-click to reset this adjustment"));
            // Numeric value field (-10.0..+10.0 with 1 decimal place, mapped to internal -1.0..=1.0).
            let shown = (f64::from(v) * 100.0).round() / 10.0;
            let shown = if shown == 0.0 { 0.0 } else { shown };
            let num_edit = match widgets::number_field_right_fixed(
                ui,
                Id::unique(("cp_img_num", label)),
                widgets::Lead::Named(tr(label)),
                Some(shown),
                "",
                40.0,
                0.1,
                1,
            ) {
                Some(widgets::FieldEdit::Set(x)) => Some((x, true)),
                Some(widgets::FieldEdit::Scrub(x, end)) => Some((x, end)),
                None => None,
            };
            if let Some((x, done)) = num_edit {
                let quantized = (x * 10.0).round() / 10.0;
                let next = (quantized / 10.0).clamp(-1.0, 1.0) as f32;
                let before = img.filters;
                apply_adjustment(&mut img.filters, label, next);
                if img.filters != before {
                    paint.kind = PaintKind::Image(img.clone());
                    write(app, target, paint, !done);
                }
                if done {
                    finish(app);
                }
            }
        });
    }
}

/// The secondary colour-picker popover's area id when editing a gradient stop's colour.
pub fn stop_window_id() -> Id {
    Id::unique("color_picker_stop")
}

/// The gradient type dropdown with Flip/Rotate 90° actions, interactive gradient ramp bar, and the
/// editable stops list. Clicking a stop's swatch opens the secondary colour-picker popover.
fn gradient_controls(app: &mut FigApp, ui: &mut Ui, target: &PickerTarget, paint: &mut Paint, mut g: Gradient, t: &Tokens, sel_stop_id: Id) {
    let gradient_kinds = [
        (GradientKind::Linear, tr("Linear")),
        (GradientKind::Radial, tr("Radial")),
        (GradientKind::Angular, tr("Angular")),
        (GradientKind::Diamond, tr("Diamond")),
    ];
    let kind_label = gradient_kinds.iter().copied().find(|(k, _)| *k == g.kind).map_or(tr("Linear"), |(_, l)| l);
    let rtl = widgets::rtl(ui);
    let end = if rtl { egui::Layout::left_to_right(egui::Align::Center) } else { egui::Layout::right_to_left(egui::Align::Center) };
    widgets::start_row(ui, 16.0, |ui| {
        let resp = widgets::start_dropdown(ui, kind_label, 100.0, None);
        crate::a11y::combo(&resp, tr("Gradient type"), kind_label, crate::a11y::menu_open(&resp));
        crate::right::menu_popup(&resp).show(|ui| {
            for (kind, label) in gradient_kinds {
                if crate::right::menu_check(ui, kind == g.kind, label, "") {
                    if kind != g.kind {
                        let base = paint.preview_color();
                        g = Gradient { kind, ..Gradient::default_for(kind, base).with_stops(g.stops.clone()) };
                        paint.kind = PaintKind::Gradient(g.clone());
                        write(app, target, paint, false);
                    }
                    ui.close();
                }
            }
        });
        ui.with_layout(end, |ui| {
            ui.add_space(16.0);
            ui.spacing_mut().item_spacing.x = 4.0;
            if icons::button(ui, Icon::Rotate90, 24.0, false, tr("Rotate 90°")).clicked() {
                g.rotate_90();
                paint.kind = PaintKind::Gradient(g.clone());
                write(app, target, paint, false);
            }
            if icons::button(ui, Icon::Swap, 24.0, false, tr("Flip gradient")).clicked() {
                settle_open_stop(app, ui.ctx(), target, paint, &mut g);
                for s in &mut g.stops {
                    s.position = 1.0 - s.position;
                }
                paint.kind = PaintKind::Gradient(g.clone());
                write(app, target, paint, false);
            }
        });
    });
    let mut sel: usize = ui.data(|d| d.get_temp(sel_stop_id)).unwrap_or(0).min(g.stops.len().saturating_sub(1));
    let (bar, _) = ui.allocate_exact_size(vec2(240.0, 28.0), Sense::hover());
    let bar = bar.shrink2(vec2(16.0, 6.0));
    widgets::checker_rounded(ui.painter(), bar, 4.0, 4.0);
    let ctx = ui.ctx().clone();
    let ramp = widgets::rounded::gradient_strip_mesh(bar, 4.0, 24, |u| doc_c32(&ctx, g.sample(u)));
    ui.painter().add(ramp);
    ui.painter().rect_stroke(bar, CornerRadius::same(4), Stroke::new(1.0, t.border), StrokeKind::Inside);
    let mut changed = false;
    let mut done = false;
    // The bar first, so the stops on it take their own clicks.
    let bresp = ui.interact(bar, Id::unique("cp_bar"), Sense::click());
    for (i, s) in g.stops.clone().iter().enumerate() {
        let x = bar.min.x + s.position * bar.width();
        let r = Rect::from_center_size(pos2(x, bar.center().y), vec2(12.0, 18.0));
        let resp = ui.interact(r, Id::unique(("cp_stopk", i)), Sense::click_and_drag());
        ui.painter().rect_filled(r, CornerRadius::same(3), doc_c32(ui.ctx(), s.color.with_alpha(1.0)));
        ui.painter().rect_stroke(
            r,
            CornerRadius::same(3),
            Stroke::new(if i == sel { 2.0 } else { 1.0 }, if i == sel { crate::theme::accent_over(t, t.panel) } else { Color32::WHITE }),
            StrokeKind::Outside,
        );
        if resp.clicked() || resp.drag_started() {
            settle_open_stop(app, ui.ctx(), target, paint, &mut g);
            sel = i;
        }
        if resp.dragged()
            && let Some(p) = resp.interact_pointer_pos()
            && let Some(st) = g.stops.get_mut(i)
        {
            st.position = ((p.x - bar.min.x) / bar.width()).clamp(0.0, 1.0);
            changed = true;
        }
        if resp.drag_stopped() {
            done = true;
        }
    }
    // Click on the bar adds a stop.
    if bresp.clicked()
        && let Some(p) = bresp.interact_pointer_pos()
    {
        settle_open_stop(app, ui.ctx(), target, paint, &mut g);
        let pos = ((p.x - bar.min.x) / bar.width()).clamp(0.0, 1.0);
        g.stops.push(ColorStop { position: pos, color: g.sample(pos) });
        sel = g.stops.len() - 1;
        changed = true;
        done = true;
    }
    // Stops header row with "+" button to add a stop.
    widgets::start_row(ui, 16.0, |ui| {
        ui.label(egui::RichText::new(tr("Stops")).font(semibold(11.0)).color(t.text));
        ui.with_layout(end, |ui| {
            ui.add_space(16.0);
            if icons::button(ui, Icon::Plus, 24.0, false, tr("Add stop")).clicked() {
                if let Some(edited) = settle_open_stop(app, ui.ctx(), target, paint, &mut g) {
                    sel = edited;
                }
                let mut order: Vec<usize> = (0..g.stops.len()).collect();
                order.sort_by(|&a, &b| g.stops[a].position.total_cmp(&g.stops[b].position).then(a.cmp(&b)));
                let rank = order.iter().position(|&idx| idx == sel).unwrap_or(0);
                let pos = if rank + 1 < order.len() {
                    (g.stops[order[rank]].position + g.stops[order[rank + 1]].position) * 0.5
                } else if rank > 0 {
                    (g.stops[order[rank - 1]].position + g.stops[order[rank]].position) * 0.5
                } else {
                    0.5
                };
                // Append rather than shifting existing indices so bound stop variables stay attached.
                g.stops.push(ColorStop { position: pos, color: g.sample(pos) });
                sel = g.stops.len() - 1;
                changed = true;
                done = true;
            }
        });
    });
    // Per-stop rows: position %, clickable swatch, hex field, opacity %, and remove button.
    let can_remove = g.stops.len() > 2;
    let mut remove_idx: Option<usize> = None;
    let stop_count = g.stops.len();
    for i in 0..stop_count {
        let stop = g.stops[i];
        let stop_n = i + 1;
        widgets::start_row(ui, 16.0, |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            // Position % (46pt).
            let pos_name = trf("Position, stop {n}", &[("n", &stop_n)]);
            let pos_edit = match widgets::number_field(
                ui,
                Id::unique(("cp_stop_pos", i)),
                widgets::Lead::Named(&pos_name),
                Some((f64::from(stop.position) * 100.0).round()),
                "%",
                46.0,
                1.0,
            ) {
                Some(widgets::FieldEdit::Set(v)) => Some((v, true)),
                Some(widgets::FieldEdit::Scrub(v, end)) => Some((v, end)),
                None => None,
            };
            if let Some((v, end)) = pos_edit {
                let next_pos = (v / 100.0).clamp(0.0, 1.0) as f32;
                if (next_pos - stop.position).abs() > 1e-6 {
                    if let Some(st) = g.stops.get_mut(i) {
                        st.position = next_pos;
                    }
                    changed = true;
                    sel = i;
                }
                done |= end;
            }
            // Swatch button (20pt) — opens/toggles the secondary colour-picker popover for this stop.
            let (sw_box, _) = ui.allocate_exact_size(vec2(20.0, widgets::FIELD_H), Sense::hover());
            let sw_id = Id::unique(("cp_stop_swatch", i));
            let sw_resp = ui.interact(sw_box, sw_id, Sense::click()).tip(tr("Edit stop color"));
            crate::a11y::named_button(&sw_resp, &trf("Stop {n} color", &[("n", &stop_n)]));
            let active_stop = i == sel && app.ui.stop_picker_popover.is_some();
            if active_stop || sw_resp.hovered() {
                ui.painter().rect_filled(sw_box, CornerRadius::same(4), if active_stop { t.selected_row } else { t.hover });
            }
            let sw = Rect::from_center_size(sw_box.center(), vec2(14.0, 14.0));
            widgets::paint_swatch(ui.painter(), sw, &Paint::solid(stop.color));
            if active_stop {
                ui.painter().rect_stroke(sw, CornerRadius::same(2), Stroke::new(1.5, crate::theme::accent_over(t, t.panel)), StrokeKind::Outside);
            }
            if active_stop {
                app.ui.stop_picker_anchor = Some(sw_resp.rect);
            }
            if sw_resp.clicked() {
                settle_open_stop(app, ui.ctx(), target, paint, &mut g);
                if active_stop {
                    finish(app);
                    app.ui.stop_picker_popover = None;
                    app.ui.stop_picker_anchor = None;
                } else {
                    sel = i;
                    app.ui.stop_picker_anchor = Some(sw_resp.rect);
                    if app.ui.stop_picker_popover.is_none() {
                        app.ui.stop_picker_popover = Some(Popover::with_id(stop_window_id(), tr("Stop color")).pad(0.0));
                    }
                }
            }
            // Hex field (60pt).
            let hex_name = trf("Hex, stop {n}", &[("n", &stop_n)]);
            if let Some(h) = widgets::text_field(ui, Id::unique(("cp_stop_hex", i)), &stop.color.to_hex(), 60.0, &hex_name)
                && let Some(parsed) = Color::from_hex_or_name(&h)
            {
                let next = parsed.with_alpha(if parsed.a < 1.0 { parsed.a } else { stop.color.a });
                if next.to_rgba8() != stop.color.to_rgba8() {
                    if let Some(st) = g.stops.get_mut(i) {
                        st.color = next;
                    }
                    changed = true;
                    done = true;
                    sel = i;
                }
            }
            // Opacity % field (42pt).
            let alpha_name = trf("Opacity, stop {n}", &[("n", &stop_n)]);
            let alpha_edit = match widgets::number_field(
                ui,
                Id::unique(("cp_stop_a", i)),
                widgets::Lead::Named(&alpha_name),
                Some((f64::from(stop.color.a) * 100.0).round()),
                "%",
                42.0,
                1.0,
            ) {
                Some(widgets::FieldEdit::Set(v)) => Some((v, true)),
                Some(widgets::FieldEdit::Scrub(v, end)) => Some((v, end)),
                None => None,
            };
            if let Some((v, end)) = alpha_edit {
                let next_a = (v / 100.0).clamp(0.0, 1.0) as f32;
                if (next_a - stop.color.a).abs() > 1e-6 {
                    if let Some(st) = g.stops.get_mut(i) {
                        st.color = st.color.with_alpha(next_a);
                    }
                    changed = true;
                    sel = i;
                }
                done |= end;
            }
            // Remove stop button (24pt).
            ui.add_enabled_ui(can_remove, |ui| {
                let rm = icons::button(ui, Icon::Minus, 24.0, false, tr("Remove stop"));
                crate::a11y::named_button(&rm, &trf("Remove stop {n}", &[("n", &stop_n)]));
                if rm.clicked() && can_remove {
                    remove_idx = Some(i);
                }
            });
        });
    }
    if let Some(idx) = remove_idx
        && g.stops.len() > 2
    {
        clear_stop_drafts(ui.ctx(), idx..idx + 1);
        settle_open_stop(app, ui.ctx(), target, paint, &mut g);
        clear_stop_drafts(ui.ctx(), idx..g.stops.len());
        g.stops.remove(idx);
        if sel >= g.stops.len() {
            sel = g.stops.len().saturating_sub(1);
        } else if idx < sel {
            sel = sel.saturating_sub(1);
        }
        changed = true;
        done = true;
    }
    ui.data_mut(|d| d.insert_temp(sel_stop_id, sel));
    if changed {
        paint.kind = PaintKind::Gradient(g);
        write(app, target, paint, !done);
    }
    if done {
        finish(app);
    }
}

/// The colour picker window's area id. A fixed id (not `Window::new`'s, which egui keys by
/// `Id::unique(Some(title))`) so the style picker can tell a click inside the picker from one outside.
pub fn window_id() -> Id {
    Id::unique("color_picker")
}

/// Draw the colour picker for the current target: close it when there is no target or the
/// target's selection no longer matches, otherwise apply eyedropper, paint-kind, colour and
/// gradient-stop edits live, positioned beside a plugin field when applicable.
/// An image-adjustment picker follows a single newly selected image layer instead of closing.
pub fn show(app: &mut FigApp, ctx: &egui::Context) {
    // A video preview lasts while the picker draws its controls.
    super::video_fill::begin(app);
    show_picker(app, ctx);
    super::video_fill::end_unseen(app, ctx);
}

/// Keep a newly focused widget inside a scrollable popover body scrolled into view.
fn scroll_focused_into_view(ui: &mut Ui) {
    let focused = ui.memory(|m| m.focused());
    let last = ui.scope_id().with("last_focus");
    let previous = ui.data_mut(|d| std::mem::replace(d.get_temp_mut_or_default::<Option<Id>>(last), focused));
    if let Some(id) = focused.filter(|_| focused != previous) {
        // Only widgets drawn since the body began on this layer belong to the scroll area.
        let rect = ui.ctx().viewport(|v| {
            let widgets = &v.this_pass.widgets;
            let (layer, order) = widgets.order(id)?;
            let (_, start) = widgets.order(ui.unique_id())?;
            widgets.get(id).filter(|_| layer == ui.layer_id() && order > start).map(|w| w.rect)
        });
        if let Some(rect) = rect.filter(|r| !ui.clip_rect().contains_rect(*r)) {
            ui.scroll_to_rect_animation(rect, None, egui::style::ScrollAnimation::none());
        }
    }
}

/// The shared colour editor body: SV square, eyedropper + hue & alpha sliders, model fields,
/// optional gamut warning, optional contrast section, hairline divider, and swatch palette.
#[allow(clippy::too_many_arguments)]
fn color_editor_body(
    app: &mut FigApp,
    ui: &mut Ui,
    target: &PickerTarget,
    paint: &mut Paint,
    color: Color,
    contrast_target: Option<(NodeId, Option<usize>)>,
    sel_stop_id: Id,
    t: &Tokens,
) {
    let mut hsb = ui
        .data(|d| d.get_temp::<(f32, f32, f32, [u8; 4])>(Id::unique("cp_hsb")))
        .filter(|(_, _, _, rgba)| *rgba == color.to_rgba8())
        .map(|(h, s, b, _)| Hsb { h, s, b })
        .unwrap_or_else(|| Hsb::from_color(color));
    let (fix_clicked, fix_hovered) = if app.session.prefs.contrast_open
        && let Some((id, at)) = contrast_target
    {
        contrast_row(app, ui, id, at, color, t)
    } else {
        // Give the top-left SV knob (7.5 pt outer radius) room below the scroll clip edge.
        ui.add_space(12.0);
        (false, false)
    };
    // The colour area, inset from the picker's sides as its other rows are.
    let (area, _) = ui.allocate_exact_size(vec2(240.0, AREA), Sense::hover());
    let sq = Rect::from_center_size(area.center(), vec2(AREA, AREA));
    // With the contrast section open, dots mark low-contrast colours, lines part passing from
    // failing, and hovering a failing badge animates a preview ring to the nearest passing colour.
    let probe = match (&paint.kind, app.session.prefs.contrast_open) {
        (PaintKind::Solid { .. }, true) => contrast_probe(app, target),
        _ => None,
    };
    let needed = probe.as_ref().map(|p| contrast_needed(app, &p.contrast(color))).unwrap_or(0.0);
    let lines = probe.as_ref().map(|p| p.level_lines(hsb.h, color.a, needed, 48)).unwrap_or_default();
    let fix_preview = if fix_hovered {
        probe.as_ref().and_then(|p| p.nearest_passing(hsb, color.a, needed)).map(|c| {
            let target_hsb = Hsb::from_color(c);
            (target_hsb.s, target_hsb.b, c)
        })
    } else {
        None
    };
    let overlay = SvContrastOverlay { lines: &lines, probe: probe.as_ref(), alpha: color.a, needed, fix_preview, reduce_motion: app.reduce_motion() };
    let (c1, d1) = sv_square(ui, sq, &mut hsb, &overlay);
    // The eyedropper at the start of the hue and alpha rows (their right end when
    // mirrored); the sliders themselves keep running from left to right, as values do.
    let rtl = widgets::rtl(ui);
    let (row, _) = ui.allocate_exact_size(vec2(240.0, 28.0), Sense::hover());
    let hr = widgets::flip_rect(rtl, row, Rect::from_min_max(pos2(row.min.x + 48.0, row.min.y + 8.0), pos2(row.max.x - 16.0, row.max.y - 8.0)));
    let dropper = widgets::flip_rect(rtl, row, Rect::from_min_size(pos2(row.min.x + 12.0, row.center().y - 12.0), vec2(24.0, 24.0)));
    if icons::button(&mut ui.new_child(egui::UiBuilder::new().max_rect(dropper)), Icon::Eyedropper, 24.0, false, tr("Pick color (I)")).clicked() {
        app.run("edit.pickColor", json!({"apply": false}));
        return;
    }
    let (c2, d2) = hue_slider(ui, hr, &mut hsb);
    let (row, _) = ui.allocate_exact_size(vec2(240.0, 20.0), Sense::hover());
    let ar = widgets::flip_rect(rtl, row, Rect::from_min_max(pos2(row.min.x + 48.0, row.min.y + 2.0), pos2(row.max.x - 16.0, row.max.y - 6.0)));
    let mut new_alpha = None;
    if let Some((a, d)) = alpha_slider(ui, ar, color) {
        new_alpha = Some((a, d));
    }
    let mut nc = hsb.to_color().with_alpha(color.a);
    let mut done = d1 || d2;
    let mut changed = c1 || c2;
    if let Some((a, d)) = new_alpha {
        if (a - nc.a).abs() > 1e-6 {
            nc = nc.with_alpha(a);
            changed = true;
        }
        done |= d;
    }
    // Colour model fields (Hex, RGB, HSL, HSB, LCH, OKLCH or CSS) + alpha.
    let scope = match &paint.kind {
        PaintKind::Gradient(_) => Some(ui.data(|d| d.get_temp::<usize>(sel_stop_id)).unwrap_or(0)),
        _ => None,
    };
    if let Some((c, d)) = model_fields(ui, nc, scope) {
        if c.to_rgba8() != nc.to_rgba8() {
            nc = c;
            hsb = Hsb::from_color(nc);
            changed = true;
        }
        done |= d;
    }
    ui.data_mut(|d| d.insert_temp(Id::unique("cp_hsb"), (hsb.h, hsb.s, hsb.b, nc.to_rgba8())));
    // A Display P3 colour sRGB can't show: the canvas (sRGB) shows the nearest one.
    if app.session.doc().is_ok_and(|d| d.color_profile.conversion_to(figcraft_color::ColorProfile::Srgb).clips(nc)) {
        gamut_warning(ui, t);
    }
    if changed {
        match &mut paint.kind {
            PaintKind::Solid { color } => {
                *color = nc.with_alpha(1.0);
                paint.opacity = nc.a;
            }
            PaintKind::Gradient(g) => {
                let sel: usize = ui.data(|d| d.get_temp(sel_stop_id)).unwrap_or(0);
                if let Some(s) = g.stops.get_mut(sel) {
                    s.color = nc;
                }
            }
            PaintKind::Image(_) | PaintKind::Pattern(_) => {}
        }
        write(app, target, paint, !done);
    }
    if done {
        finish(app);
    }
    if fix_clicked {
        // The failing result was clicked: the nearest colour of this hue that passes.
        let fix = contrast_probe(app, target).and_then(|p| p.nearest_passing(hsb, nc.a, contrast_needed(app, &p.contrast(nc))));
        match (fix, &mut paint.kind) {
            (Some(c), PaintKind::Solid { color }) => {
                // Opaque colour, the alpha it was searched at as the paint's opacity, as
                // an edit in the picker writes it.
                *color = c;
                paint.opacity = nc.a;
                let fixed = Hsb::from_color(c);
                ui.data_mut(|d| d.insert_temp(Id::unique("cp_hsb"), (hsb.h, fixed.s, fixed.b, c.with_alpha(nc.a).to_rgba8())));
                write(app, target, paint, false);
                finish(app);
            }
            _ => app.toast(tr("No color of this hue and opacity reaches the contrast needed").to_string()),
        }
    }
    // The colours used on this page, the recent ones or an enabled library's, as the dropdown
    // over them chooses.
    let sources = palettes(app, ui);
    if !sources.is_empty() {
        divider(ui, t);
    }
    if let Some(source) = swatch_source(ui, &sources) {
        egui::ScrollArea::vertical().id_salt(source.key).min_scrolled_height(100.0).max_height(100.0).show(ui, |ui| {
            // Inset on both sides: `add_space` would only indent the first row of a wrap.
            inset(ui, |ui| {
                for &color in source.colors.iter() {
                    let response = widgets::swatch(ui, &Paint::solid(color), 14.0).on_hover_text(color.to_hex());
                    // Focus or Enter reveals a clipped swatch at once; the keyboard applies it only once seen.
                    let visible = ui.clip_rect().contains_rect(response.rect);
                    if !visible && (response.gained_focus() || response.clicked()) {
                        ui.scroll_to_rect_animation(response.rect, None, egui::style::ScrollAnimation::none());
                    }
                    if response.clicked_by(egui::PointerButton::Primary) || (response.clicked() && visible) {
                        set_color(app, target, paint, color, sel_stop_id, ui);
                    }
                }
            });
        });
    }
}

fn show_picker(app: &mut FigApp, ctx: &egui::Context) {
    if app.ui.picker.is_none() {
        clear_all_picker_drafts(ctx);
        // A colour sampled for a picker that has closed has no paint to go to.
        app.session.tool.picked = None;
        if app.session.tool.pick_only {
            app.run("tool.move", json!({}));
        }
        app.ui.picker_context = None;
        return;
    }
    let before = app.ui.picker.clone();
    if !sync_picker_target(app) {
        if app.ui.picker.is_none() {
            clear_all_picker_drafts(ctx);
            app.session.tool.picked = None;
            if app.session.tool.pick_only {
                app.run("tool.move", json!({}));
            }
        }
        return;
    }
    let Some(target) = app.ui.picker.clone() else { return };
    // The press that selected another image this frame moved the image popup onto it.
    let retargeted = before.as_ref() != Some(&target);
    // A layer's picker belongs to the selection it was opened for: once that changes, close it
    // rather than keep editing layers that are no longer selected. Image-adjustment paints are
    // retargeted first (`sync_picker_target`), and the same layers in another order stay open.
    let stale = match &target {
        PickerTarget::Paint { ids, .. } | PickerTarget::Effect { ids, .. } | PickerTarget::Grid { ids, .. } => {
            !same_layers(ids, &app.session.selection())
        }
        PickerTarget::TextRange { id, .. } => !app.session.selection().contains(id),
        // An overlay background's picker belongs to its file and the interaction editor it was
        // opened from: another tab, or that editor closed or out of view (the interface hidden),
        // dismisses it. A colour drag held open in the file it came from is committed there.
        // An edit of its layer made elsewhere: `current_paint` finds none.
        PickerTarget::OverlayBackground { slot, document, .. } => {
            let Some(ds) = app.session.ds().ok().filter(|d| d.uid == *document) else {
                finish_document(app, *document);
                clear_picker_ui(app);
                return;
            };
            ds.view.ui_hidden
                || app.ui.proto_editor_rect.is_none()
                || !ds.selection.contains(&slot.node)
                || crate::proto_panel::editor(ctx) != Some((slot.node, slot.k))
        }
        PickerTarget::Ink { tool } => *tool != app.session.tool.tool,
        _ => false,
    };
    let current = if stale {
        None
    } else if let PickerTarget::TextRange { id, start, .. } = &target {
        // An unfilled range needs a starting colour in the picker only.
        app.session
            .ds()
            .ok()
            .and_then(|ds| range_fills(ds.text_preview.as_deref().unwrap_or(&ds.doc), *id, *start))
            .map(|fills| fills.into_iter().next().unwrap_or_else(|| Paint::solid(Color::BLACK)))
    } else {
        current_paint(app, &target)
    };
    let Some(mut paint) = current else {
        clear_all_picker_drafts(ctx);
        if matches!(target, PickerTarget::SelectionColor { .. }) {
            finish(app);
        } else {
            finish_with(app, false);
        }
        clear_picker_ui(app);
        return;
    };
    sync_picker_draft_owner(app, ctx, &target, &paint);
    let t = Tokens::get(ctx);
    let screen = ctx.content_rect();
    // A plugin's colour field: beside its window, which sits where the picker otherwise would.
    let beside = match &target {
        PickerTarget::PluginField { plugin, .. } => crate::plugins_ui::field_window(app, ctx, plugin).map(|r| pos2(r.min.x - 248.0, r.min.y)),
        _ => None,
    };
    let top = app.ui.picker_button.map_or(140.0, |r| r.min.y);
    // An overlay background is edited in the interaction editor, which sits beside the Design
    // panel: the picker goes beside that editor rather than over it.
    let editor = match &target {
        PickerTarget::OverlayBackground { .. } => app.ui.proto_editor_rect,
        _ => None,
    };
    let open = match (beside, editor) {
        (Some(p), _) => Open::At(p),
        (None, Some(r)) if app.ui.mirrored => Open::AnchorMirrored(pos2(r.max.x + 8.0, top)),
        (None, Some(r)) => Open::Anchor(pos2(r.min.x - 8.0, top)),
        (None, None) => beside_design_panel(app, screen, top),
    };
    // The colour picker's own header — title 16 in, the X 8 in from the right — is the shared
    // popover's chrome now; the picker keeps its body. Its area id is [`window_id`], the one the
    // style picker looks up to tell a press in here from one outside.
    let mut pop = app.ui.picker_popover.take().unwrap_or_else(|| Popover::with_id(window_id(), tr("Custom")).pad(0.0));
    // Beside the title, Libraries opens the style browser in the picker's place for the paints a
    // style can go on.
    pop.tab = libraries_tab(app, &target).then(|| tr("Libraries").to_string());
    // Sampling a colour from the canvas — the eyedropper this picker's own button started, or the
    // colour it just sampled — is the press, not a press outside: neither may close the picker.
    let picking = app.session.tool.pick_only || app.session.tool.picked.is_some();
    // Nor may a press on the open gradient's handles or stops on the canvas: they are this picker's
    // controls, and the canvas took the press before the picker drew (#1852).
    // Nor may one on the crop of an image paint held in Crop mode (#2307), nor the press that
    // selected another image and moved the image popup onto it (#618).
    let own = picking || retargeted || crate::handles::gradient_dragging(ctx) || crate::handles::crop_dragging(app, ctx);
    pop = pop.close_on_outside(!own);
    // Only the opening control, any open variable picker, and the secondary gradient-stop colour
    // popover are held out: any other sidebar or canvas press dismisses the picker.
    let mut held: Vec<Rect> = app.ui.picker_button.into_iter().collect();
    held.extend(crate::variable_ui::picker_rect(ctx));
    if let Some(stop_rect) = app.ui.stop_picker_popover.as_ref().map(|p| p.rect).filter(|r| r.is_positive()) {
        held.push(stop_rect);
    }
    // A dropdown, variable picker, or secondary stop popover open as the picker draws takes this Escape first.
    let escape = egui::Popup::is_any_open(ctx) || crate::variable_ui::picker_open(ctx) || app.ui.stop_picker_popover.is_some();
    let closed = pop.show(ctx, open, Hold { rects: &held, escape }, |ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        ui.add_space(8.0);
        // The eyedropper's colour goes to this picker's paint (a stroke, an effect, a gradient stop...).
        if let Some(c) = app.session.tool.picked.take() {
            set_color(app, &target, &mut paint, c, stop_id(), ui);
        }
        // Paint type.
        if !matches!(
            target,
            PickerTarget::Effect { .. }
                | PickerTarget::Grid { .. }
                | PickerTarget::PageBackground
                | PickerTarget::Variable { .. }
                | PickerTarget::PluginField { .. }
                | PickerTarget::Ink { .. }
                | PickerTarget::OverlayBackground { .. }
        ) {
            let has_contrast =
                matches!(paint.kind, PaintKind::Solid { .. }) && !image_pending(ui.ctx(), &target) && contrast_layer(app, &target).is_some();
            paint_type_row(ui, app, &target, &mut paint, has_contrast);
            divider(ui, &t);
        }
        let is_image = matches!(paint.kind, PaintKind::Image(_));
        if is_image {
            set_image_pending(ui.ctx(), None);
        }
        // Until a file is chosen the Image tab shows its placeholder, not the paint it will replace.
        let placeholder = image_pending(ui.ctx(), &target);
        if !matches!(paint.kind, PaintKind::Gradient(_)) || placeholder {
            if app.ui.stop_picker_popover.is_some() {
                finish(app);
            }
            app.ui.stop_picker_popover = None;
            app.ui.stop_picker_anchor = None;
        }
        let (edit_color, contrast_target) = match &paint.kind {
            PaintKind::Solid { color } if !placeholder => (Some(color.with_alpha(color.a * paint.opacity)), contrast_layer(app, &target)),
            _ => (None, None),
        };
        let mut body = |ui: &mut Ui| {
            let sel_stop_id = stop_id();
            if let (PaintKind::Gradient(g), false) = (paint.kind.clone(), placeholder) {
                gradient_controls(app, ui, &target, &mut paint, g, &t, sel_stop_id);
            }
            if let PaintKind::Image(mut img) = paint.kind.clone() {
                image_scale_row(app, ui, &target, &mut paint, &mut img);
                image_well(app, ui, &target, &paint, &t);
                image_controls(app, ui, &target, &mut paint, img, &t);
            } else if placeholder {
                image_well(app, ui, &target, &paint, &t);
            }
            if let (PaintKind::Pattern(pt), false) = (paint.kind.clone(), placeholder) {
                pattern_controls(app, ui, &target, &mut paint, pt);
            }
            if let Some(color) = edit_color {
                color_editor_body(app, ui, &target, &mut paint, color, contrast_target, sel_stop_id, &t);
            }
        };
        const BOTTOM_PAD: f32 = 12.0;
        egui::ScrollArea::vertical().id_salt("cp_color_body").max_height((ui.available_height() - BOTTOM_PAD).max(0.0)).show(ui, |ui| {
            body(ui);
            scroll_focused_into_view(ui);
        });
        ui.add_space(BOTTOM_PAD);
    });
    // Draw the secondary stop-colour popover before closing the main picker so a typed hex draft
    // inside it still sees focus loss and commits when clicking outside both popovers.
    let main_rect = pop.rect;
    if app.ui.picker.is_some()
        && let Some(mut stop_pop) = app.ui.stop_picker_popover.take()
    {
        let sel_stop_id = stop_id();
        let stop_info = match &paint.kind {
            PaintKind::Gradient(g) if !image_pending(ctx, &target) => {
                let sel: usize = ctx.data(|d| d.get_temp(sel_stop_id)).unwrap_or(0).min(g.stops.len().saturating_sub(1));
                g.stops.get(sel).map(|s| (sel, s.color))
            }
            _ => None,
        };
        if let Some((sel, stop_color)) = stop_info {
            let anchor_y = app.ui.stop_picker_anchor.map_or(main_rect.min.y, |r| r.min.y);
            let stop_open = if app.ui.mirrored {
                Open::AnchorMirrored(pos2(main_rect.max.x + 8.0, anchor_y))
            } else {
                Open::Anchor(pos2(main_rect.min.x - 8.0, anchor_y))
            };
            stop_pop = stop_pop.close_on_outside(!own);
            let mut stop_held: Vec<Rect> = vec![main_rect];
            stop_held.extend(crate::variable_ui::picker_rect(ctx));
            let stop_escape = egui::Popup::is_any_open(ctx) || crate::variable_ui::picker_open(ctx);
            let stop_closed = stop_pop.show(ctx, stop_open, Hold { rects: &stop_held, escape: stop_escape }, |ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                ui.add_space(8.0);
                const BOTTOM_PAD: f32 = 12.0;
                egui::ScrollArea::vertical().id_salt("cp_stop_color_body").max_height((ui.available_height() - BOTTOM_PAD).max(0.0)).show(ui, |ui| {
                    // Variable binding control for the selected gradient stop.
                    if let PickerTarget::Paint { fills, index, ids } = &target {
                        let field = format!("{}/{index}/stops/{sel}/color", if *fills { "fills" } else { "strokes" });
                        widgets::start_row(ui, 16.0, |ui| {
                            let field_ui = |ui: &mut Ui, add: &mut dyn FnMut(&mut Ui)| {
                                if widgets::rtl(ui) {
                                    ui.allocate_ui_with_layout(
                                        vec2(208.0, widgets::FIELD_H),
                                        egui::Layout::left_to_right(egui::Align::Center),
                                        |ui| add(ui),
                                    );
                                } else {
                                    add(ui);
                                }
                            };
                            field_ui(ui, &mut |ui| {
                                crate::variable_ui::bindable(app, ui, ids, &field, figcraft_doc::VariableType::Color, 208.0, |_, ui| {
                                    let (r, _) = ui.allocate_exact_size(vec2(208.0, widgets::FIELD_H), Sense::hover());
                                    ui.painter().rect_filled(r, CornerRadius::same(5), t.field);
                                    let sw = Rect::from_center_size(pos2(r.min.x + 13.0, r.center().y), vec2(14.0, 14.0));
                                    widgets::paint_swatch(ui.painter(), sw, &Paint::solid(stop_color));
                                    let text = trf("Stop {n} color", &[("n", &(sel + 1))]);
                                    ui.painter().text(pos2(sw.max.x + 8.0, r.center().y), egui::Align2::LEFT_CENTER, text, regular(11.0), t.text);
                                })
                            });
                        });
                    }
                    color_editor_body(app, ui, &target, &mut paint, stop_color, None, sel_stop_id, &t);
                    scroll_focused_into_view(ui);
                });
                ui.add_space(BOTTOM_PAD);
            });
            if stop_closed || closed {
                commit_pending_stop_edits(app, ctx, &target, &mut paint);
                finish(app);
                app.ui.stop_picker_anchor = None;
            } else if app.ui.picker.is_some() {
                app.ui.stop_picker_popover = Some(stop_pop);
            }
        } else {
            commit_pending_stop_edits(app, ctx, &target, &mut paint);
            finish(app);
            app.ui.stop_picker_anchor = None;
        }
    }
    if closed {
        commit_pending_solid_edits(app, ctx, &target, &mut paint);
        commit_pending_stop_edits(app, ctx, &target, &mut paint);
        commit_pending_image_edits(app, ctx, &target, &mut paint);
        clear_all_picker_drafts(ctx);
        set_image_pending(ctx, None);
        close(app);
    } else if pop.tab_clicked && crate::style_picker::open_for_paint(app, &target, pop.rect.min.y) {
        commit_pending_solid_edits(app, ctx, &target, &mut paint);
        commit_pending_stop_edits(app, ctx, &target, &mut paint);
        commit_pending_image_edits(app, ctx, &target, &mut paint);
        clear_all_picker_drafts(ctx);
        set_image_pending(ctx, None);
        if app.ui.stop_picker_popover.is_some() {
            finish(app);
        }
        app.ui.stop_picker_popover = None;
        app.ui.stop_picker_anchor = None;
    } else if app.ui.picker.is_some() {
        // Kept only while the picker is open: a body that closed it (the eyedropper) doesn't leave
        // a stale place for the next picker to inherit.
        app.ui.picker_popover = Some(pop);
    }
}

/// Where a detached panel opened from the Design panel opens: beside that panel on its canvas side
/// (its right in a mirrored window), 8 points off it, its top at `top` (the opener's).
pub(crate) fn beside_design_panel(app: &FigApp, screen: Rect, top: f32) -> Open {
    let panel = app.ui.right_panel_rect.map_or_else(
        || {
            if app.ui.mirrored {
                egui::Rangef::new(screen.min.x, screen.min.x + app.ui.right_width)
            } else {
                egui::Rangef::new(screen.max.x - app.ui.right_width, screen.max.x)
            }
        },
        |r| r.x_range(),
    );
    if app.ui.mirrored { Open::AnchorMirrored(pos2(panel.max + 8.0, top)) } else { Open::Anchor(pos2(panel.min - 8.0, top)) }
}

/// Escape with the picker open closes it (the selection stays); false when it was not open, so the
/// key goes on to the binding that deselects.
pub fn close_if_open(app: &mut FigApp) -> bool {
    if app.ui.stop_picker_popover.is_some() {
        finish(app);
        app.ui.stop_picker_popover = None;
        app.ui.stop_picker_anchor = None;
        return true;
    }
    if app.ui.picker.is_none() {
        return false;
    }
    close(app);
    true
}

fn apply_image_adjustment(filters: &mut ImageFilters, label: &str, v: f32) {
    match label {
        "Exposure" => filters.exposure = v,
        "Contrast" => filters.contrast = filters.model.from_panel_contrast(v),
        "Saturation" => filters.saturation = v,
        "Temperature" => filters.temperature = v,
        "Tint" => filters.tint = v,
        "Highlights" => filters.highlights = v,
        _ => filters.shadows = v,
    }
}

#[derive(Clone, PartialEq)]
struct PickerDraftOwner {
    document: Option<u64>,
    target: PickerTarget,
    stop_count: usize,
}

fn draft_owner_id() -> Id {
    Id::unique("cp_draft_owner")
}

/// Discard all pending gradient-stop and image-adjustment field drafts and reset draft ownership.
fn clear_all_picker_drafts(ctx: &egui::Context) {
    let prev = ctx.data(|d| d.get_temp::<PickerDraftOwner>(draft_owner_id()));
    ctx.data_mut(|d| d.remove::<PickerDraftOwner>(draft_owner_id()));
    let stops = prev.map_or(0, |o| o.stop_count);
    if stops > 0 {
        clear_stop_drafts(ctx, 0..stops);
    }
    clear_solid_drafts(ctx);
    clear_image_drafts(ctx);
}

/// Discard pending unscoped solid-color drafts.
fn clear_solid_drafts(ctx: &egui::Context) {
    const CH_IDS: [&str; 15] =
        ["r", "g", "b", "hsl_h", "hsl_s", "hsl_l", "hsb_h", "hsb_s", "hsb_b", "lch_l", "lch_c", "lch_h", "oklch_l", "oklch_c", "oklch_h"];
    widgets::forget_field_draft(ctx, Id::unique("cp_hex"));
    widgets::forget_field_draft(ctx, Id::unique("cp_css"));
    widgets::forget_field_draft(ctx, Id::unique("cp_a"));
    ctx.data_mut(|d| {
        d.remove::<(&'static str, [f64; 3], [u8; 4])>(Id::unique("cp_polar"));
    });
    for ch_id in CH_IDS {
        widgets::forget_field_draft(ctx, Id::unique(("cp_f", ch_id)));
    }
}

/// Clear any pending image-adjustment numeric drafts.
fn clear_image_drafts(ctx: &egui::Context) {
    for label in ["Exposure", "Contrast", "Saturation", "Temperature", "Tint", "Highlights", "Shadows"] {
        widgets::forget_field_draft(ctx, Id::unique(("cp_img_num", label)));
    }
}

/// Track which document and `PickerTarget` own active picker field drafts, discarding drafts
/// whenever the picker moves to another document, layer, or paint target.
fn sync_picker_draft_owner(app: &FigApp, ctx: &egui::Context, target: &PickerTarget, paint: &Paint) {
    let doc = app.session.ds().ok().map(|d| d.uid);
    let stop_count = match &paint.kind {
        PaintKind::Gradient(g) => g.stops.len(),
        _ => 0,
    };
    let prev = ctx.data(|d| d.get_temp::<PickerDraftOwner>(draft_owner_id()));
    let same_owner = prev.as_ref().is_some_and(|o| o.document == doc && o.target == *target);
    if !same_owner {
        clear_all_picker_drafts(ctx);
    }
    let next_stops = if same_owner { prev.map_or(stop_count, |o| o.stop_count.max(stop_count)) } else { stop_count };
    ctx.data_mut(|d| d.insert_temp(draft_owner_id(), PickerDraftOwner { document: doc, target: target.clone(), stop_count: next_stops }));
}

/// Flush pending gradient-stop field edits for the currently open gradient picker before an
/// external control (such as a canvas stop click) changes the active stop or mutates the gradient.
pub(crate) fn flush_pending_stop_edits(app: &mut FigApp, ctx: &egui::Context) {
    let Some(target) = app.ui.picker.clone() else { return };
    let Some(mut paint) = current_paint(app, &target) else { return };
    if matches!(paint.kind, PaintKind::Gradient(_)) {
        commit_pending_stop_edits(app, ctx, &target, &mut paint);
    }
}

/// Flush pending gradient-stop and image-adjustment field edits for the currently open picker
/// before a swatch control closes or switches the picker.
pub(crate) fn flush_pending_edits(app: &mut FigApp, ctx: &egui::Context) {
    let Some(target) = app.ui.picker.clone() else { return };
    let Some(mut paint) = current_paint(app, &target) else { return };
    commit_pending_solid_edits(app, ctx, &target, &mut paint);
    commit_pending_stop_edits(app, ctx, &target, &mut paint);
    commit_pending_image_edits(app, ctx, &target, &mut paint);
}

/// Discard pending text, numeric, and polar drafts for gradient stop indices in `range`
/// so removing a stop never leaks its draft onto a successor shifted down into its slot.
fn clear_stop_drafts(ctx: &egui::Context, range: std::ops::Range<usize>) {
    const CH_IDS: [&str; 15] =
        ["r", "g", "b", "hsl_h", "hsl_s", "hsl_l", "hsb_h", "hsb_s", "hsb_b", "lch_l", "lch_c", "lch_h", "oklch_l", "oklch_c", "oklch_h"];
    for i in range {
        widgets::forget_field_draft(ctx, Id::unique(("cp_stop_hex", i)));
        widgets::forget_field_draft(ctx, Id::unique(("cp_hex", "stop", i)));
        widgets::forget_field_draft(ctx, Id::unique(("cp_css", "stop", i)));
        widgets::forget_field_draft(ctx, Id::unique(("cp_stop_pos", i)));
        widgets::forget_field_draft(ctx, Id::unique(("cp_stop_a", i)));
        widgets::forget_field_draft(ctx, Id::unique(("cp_a", "stop", i)));
        ctx.data_mut(|d| {
            d.remove::<(&'static str, [f64; 3], [u8; 4])>(Id::unique(("cp_polar", "stop", i)));
        });
        for ch_id in CH_IDS {
            widgets::forget_field_draft(ctx, Id::unique(("cp_f", "stop", i, ch_id)));
        }
    }
}

/// Flush any unsubmitted numeric draft in image-adjustment fields before dismissing the picker
/// or switching to Libraries.
fn commit_pending_image_edits(app: &mut FigApp, ctx: &egui::Context, target: &PickerTarget, paint: &mut Paint) {
    let PaintKind::Image(img) = &mut paint.kind else {
        return;
    };
    let before = img.filters;
    for (label, val) in [
        ("Exposure", img.filters.exposure),
        ("Contrast", img.filters.panel_contrast()),
        ("Saturation", img.filters.saturation),
        ("Temperature", img.filters.temperature),
        ("Tint", img.filters.tint),
        ("Highlights", img.filters.highlights),
        ("Shadows", img.filters.shadows),
    ] {
        let shown = (f64::from(val) * 100.0).round() / 10.0;
        let shown = if shown == 0.0 { 0.0 } else { shown };
        if let Some(x) = widgets::take_number_draft(ctx, Id::unique(("cp_img_num", label)), shown, "") {
            let quantized = (x * 10.0).round() / 10.0;
            let next = (quantized / 10.0).clamp(-1.0, 1.0) as f32;
            apply_image_adjustment(&mut img.filters, label, next);
        }
    }
    if img.filters != before {
        write(app, target, paint, false);
    }
}

/// Commit any pending draft in the gradient stop rows or secondary stop popover and refresh `g`
/// so subsequent gradient edits do not overwrite it.
fn settle_open_stop(app: &mut FigApp, ctx: &egui::Context, target: &PickerTarget, paint: &mut Paint, g: &mut Gradient) -> Option<usize> {
    paint.kind = PaintKind::Gradient(g.clone());
    let edited = commit_pending_stop_edits(app, ctx, target, paint);
    if let PaintKind::Gradient(updated) = &paint.kind {
        *g = updated.clone();
    }
    edited
}

/// Flush any unsubmitted text or numeric draft in a gradient stop's fields before dismissing the
/// picker, dismissing the secondary stop popover, or switching active stops. Returns the stop row
/// index if a main-row draft committed an edit.
fn commit_pending_stop_edits(app: &mut FigApp, ctx: &egui::Context, target: &PickerTarget, paint: &mut Paint) -> Option<usize> {
    let PaintKind::Gradient(g) = &mut paint.kind else {
        return None;
    };
    let doc = app.session.ds().ok().map(|d| d.uid);
    let owner_matches = ctx.data(|d| d.get_temp::<PickerDraftOwner>(draft_owner_id())).is_none_or(|o| o.document == doc && o.target == *target);
    if !owner_matches {
        clear_all_picker_drafts(ctx);
        return None;
    }
    let sel_stop_id = stop_id();
    let sel: usize = ctx.data(|d| d.get_temp(sel_stop_id)).unwrap_or(0).min(g.stops.len().saturating_sub(1));
    let mut changed = false;
    let mut edited_row = None;

    for i in 0..g.stops.len() {
        let Some(stop) = g.stops.get_mut(i) else { continue };
        if let Some(h) = widgets::take_text_draft(ctx, Id::unique(("cp_stop_hex", i)), &stop.color.to_hex())
            && let Some(parsed) = Color::from_hex_or_name(&h)
        {
            let next = parsed.with_alpha(if parsed.a < 1.0 { parsed.a } else { stop.color.a });
            if next.to_rgba8() != stop.color.to_rgba8() {
                stop.color = next;
                changed = true;
                edited_row = Some(i);
            }
        }
        let cur_pos = (f64::from(stop.position) * 100.0).round();
        if let Some(v) = widgets::take_number_draft(ctx, Id::unique(("cp_stop_pos", i)), cur_pos, "%") {
            let next_pos = (v / 100.0).clamp(0.0, 1.0) as f32;
            if (next_pos - stop.position).abs() > 1e-6 {
                stop.position = next_pos;
                changed = true;
                edited_row = Some(i);
            }
        }
        let cur_a = (f64::from(stop.color.a) * 100.0).round();
        if let Some(v) = widgets::take_number_draft(ctx, Id::unique(("cp_stop_a", i)), cur_a, "%") {
            let next_a = (v / 100.0).clamp(0.0, 1.0) as f32;
            if (next_a - stop.color.a).abs() > 1e-6 {
                stop.color = stop.color.with_alpha(next_a);
                changed = true;
                edited_row = Some(i);
            }
        }
    }

    if let Some(stop) = g.stops.get_mut(sel)
        && let Some(next) = take_model_color_draft(ctx, stop.color, Some(sel))
    {
        stop.color = next;
        changed = true;
    }

    if changed {
        write(app, target, paint, false);
    }
    edited_row
}

/// Flush any unsubmitted text or numeric draft in a solid paint's model fields before closing or
/// switching the picker via a swatch control.
fn commit_pending_solid_edits(app: &mut FigApp, ctx: &egui::Context, target: &PickerTarget, paint: &mut Paint) {
    let PaintKind::Solid { color } = &paint.kind else {
        return;
    };
    let doc = app.session.ds().ok().map(|d| d.uid);
    let owner_matches = ctx.data(|d| d.get_temp::<PickerDraftOwner>(draft_owner_id())).is_none_or(|o| o.document == doc && o.target == *target);
    if !owner_matches {
        clear_all_picker_drafts(ctx);
        return;
    }
    let displayed = color.with_alpha(color.a * paint.opacity);
    if let Some(next) = take_model_color_draft(ctx, displayed, None) {
        if let PaintKind::Solid { color } = &mut paint.kind {
            *color = next.with_alpha(1.0);
            paint.opacity = next.a;
        }
        write(app, target, paint, false);
    }
}

/// Consume pending drafts for the active colour model (`cp_hex`, `cp_css`, `cp_f`, `cp_a`) using
/// the same conversions as `model_fields`, scoped either to a gradient stop or an unscoped solid paint.
fn take_model_color_draft(ctx: &egui::Context, mut color: Color, scope: Option<usize>) -> Option<Color> {
    let field_id = |base: &'static str| match scope {
        Some(i) => Id::unique((base, "stop", i)),
        None => Id::unique(base),
    };
    let ch_field_id = |ch_id: &str| match scope {
        Some(i) => Id::unique(("cp_f", "stop", i, ch_id)),
        None => Id::unique(("cp_f", ch_id)),
    };
    let model: usize = ctx.data(|d| d.get_temp(Id::unique("cp_model"))).unwrap_or(0).min(MODELS.len() - 1);
    let model_name = MODELS.get(model).copied().unwrap_or("Hex");
    let mut changed = false;

    match model_name {
        "RGB" => {
            let [r, gr, b, _] = color.to_rgba8();
            let mut rgb = [f64::from(r), f64::from(gr), f64::from(b)];
            let mut rgb_changed = false;
            for (k, ch_id) in ["r", "g", "b"].into_iter().enumerate() {
                if let Some(x) = widgets::take_number_draft(ctx, ch_field_id(ch_id), rgb[k], "") {
                    rgb[k] = x.clamp(0.0, 255.0);
                    rgb_changed = true;
                }
            }
            if rgb_changed {
                let next = Color::new(rgb[0] as f32 / 255.0, rgb[1] as f32 / 255.0, rgb[2] as f32 / 255.0, color.a);
                if next.to_rgba8() != color.to_rgba8() {
                    color = next;
                    changed = true;
                }
            }
        }
        "HSL" | "HSB" | "LCH" | "OKLCH" => {
            if let Some(spec) = Polar::of(model_name) {
                let kept_id = field_id("cp_polar");
                let rgba = color.to_rgba8();
                let mut v3 = ctx
                    .data(|d| d.get_temp::<(&'static str, [f64; 3], [u8; 4])>(kept_id))
                    .filter(|(m, _, k)| *m == model_name && *k == rgba)
                    .map_or_else(|| spec.values(color), |(_, v, _)| v);
                let mut polar_changed = false;
                for (k, f) in spec.fields().iter().enumerate() {
                    let p = 10f64.powi(f.decimals);
                    let cur = (v3[k] * p).round() / p;
                    if let Some(x) = widgets::take_number_draft(ctx, ch_field_id(f.id), cur, "") {
                        v3[k] = if f.wraps { x.rem_euclid(360.0) } else { x.clamp(0.0, f.max) };
                        polar_changed = true;
                    }
                }
                if polar_changed {
                    let next = spec.color(v3).with_alpha(color.a);
                    ctx.data_mut(|d| d.insert_temp(kept_id, (model_name, v3, next.to_rgba8())));
                    if next.to_rgba8() != color.to_rgba8() {
                        color = next;
                        changed = true;
                    }
                }
            }
        }
        "CSS" => {
            if let Some(css) = widgets::take_text_draft(ctx, field_id("cp_css"), &color.to_css())
                && let Some(next) = Color::parse_css(&css)
                && next.to_rgba8() != color.to_rgba8()
            {
                color = next;
                changed = true;
            }
        }
        _ => {
            if let Some(h) = widgets::take_text_draft(ctx, field_id("cp_hex"), &color.to_hex())
                && let Some(parsed) = Color::from_hex_or_name(&h)
            {
                let next = parsed.with_alpha(if parsed.a < 1.0 { parsed.a } else { color.a });
                if next.to_rgba8() != color.to_rgba8() {
                    color = next;
                    changed = true;
                }
            }
        }
    }
    if model_name != "CSS" {
        let cur_a = (f64::from(color.a) * 100.0).round();
        if let Some(v) = widgets::take_number_draft(ctx, field_id("cp_a"), cur_a, "%") {
            let next_a = (v / 100.0).clamp(0.0, 1.0) as f32;
            if (next_a - color.a).abs() > 1e-6 {
                color = color.with_alpha(next_a);
                changed = true;
            }
        }
    }

    changed.then_some(color)
}

/// The colour picker closes (its X, a press outside it, Escape, or another popover took over):
/// pending edits commit and the picker with its popover go.
pub fn close(app: &mut FigApp) {
    finish(app);
    clear_picker_ui(app);
}

/// A set of colours the dropdown over the picker's swatches can show: `key` tells the sources
/// apart (a library by its id), `name` is what the dropdown lists.
struct Palette {
    key: Id,
    name: String,
    colors: Arc<[Color]>,
}

/// The swatch sources in the dropdown's order: this page's colours, the recent ones, then each
/// enabled library's published solid paints, a name shared by two sources followed by the library's
/// id. A source without colours is left out.
fn palettes(app: &FigApp, ui: &Ui) -> Vec<Palette> {
    let page = tr("On this page");
    let recent = tr("Recent colors");
    let mut sources = vec![
        Palette { key: Id::unique("cp_page"), name: page.into(), colors: page_colors(app, ui).into() },
        Palette { key: Id::unique("cp_recent"), name: recent.into(), colors: app.session.recent_colors.iter().take(14).copied().collect() },
    ];
    if let Ok(doc) = app.session.doc() {
        let libs = crate::variable_ui::libraries(app, doc);
        let mut names = std::collections::HashMap::new();
        for name in [page, recent].into_iter().chain(libs.iter().map(|l| l.manifest.name.as_str())) {
            *names.entry(name).or_insert(0) += 1;
        }
        sources.extend(libs.iter().map(|lib| {
            let manifest = &lib.manifest;
            let name = if names[manifest.name.as_str()] > 1 { format!("{} ({})", manifest.name, manifest.id) } else { manifest.name.clone() };
            Palette { key: Id::unique(("cp_library", &manifest.id)), name, colors: library_colors(ui, lib, doc.color_profile) }
        }));
    }
    sources.retain(|source| !source.colors.is_empty());
    sources
}

/// Published single-solid paints in the receiving document's profile, including alpha.
/// Each profile reuses its palette until the library cache supplies a different snapshot.
fn library_colors(ui: &Ui, lib: &Arc<figcraft_doc::PublishedLibrary>, profile: ColorProfile) -> Arc<[Color]> {
    type Cached = (std::sync::Weak<figcraft_doc::PublishedLibrary>, Arc<[Color]>);
    let id = Id::unique(("cp_library_colors", &lib.manifest.id, profile));
    let snapshot = Arc::downgrade(lib);
    if let Some((prev, colors)) = ui.data(|d| d.get_temp::<Cached>(id))
        && prev.ptr_eq(&snapshot)
    {
        return colors;
    }
    let published: std::collections::HashSet<_> = lib.manifest.styles.iter().filter(|s| s.published).map(|s| &s.id).collect();
    let conversion = lib.doc.color_profile.conversion_to(profile);
    let colors: Arc<[Color]> = lib
        .doc
        .styles
        .iter()
        .filter(|s| published.contains(&s.id))
        .filter_map(|s| {
            if let figcraft_doc::StyleKind::Paint { paints } = &s.kind
                && let [paint] = paints.as_slice()
            {
                paint.solid_color().map(|c| conversion.apply(c))
            } else {
                None
            }
        })
        .collect();
    ui.data_mut(|d| d.insert_temp(id, (snapshot, colors.clone())));
    colors
}

/// The dropdown over the picker's swatches: which of `sources` they show, kept by key while the app
/// runs. The one chosen gives way to the first source when it has no colours or is gone; None,
/// drawing nothing, when there are no sources.
fn swatch_source<'a>(ui: &mut Ui, sources: &'a [Palette]) -> Option<&'a Palette> {
    let id = Id::unique("cp_swatch_source");
    let saved = ui.data(|d| d.get_temp::<Id>(id));
    let mut chosen = sources.iter().find(|s| Some(s.key) == saved).or_else(|| sources.first())?;
    widgets::start_row(ui, 16.0, |ui| {
        let resp = widgets::start_dropdown(ui, &chosen.name, 112.0, None).on_hover_text(tr("Colors to pick from"));
        crate::right::menu_popup(&resp).show(|ui| {
            for source in sources {
                if crate::right::menu_check(ui, source.key == chosen.key, &source.name, "") {
                    chosen = source;
                    ui.data_mut(|d| d.insert_temp(id, source.key));
                    ui.close();
                }
            }
        });
    });
    Some(chosen)
}

/// Swatches wrapped in rows inset 16 points from both sides of the picker, from its start edge
/// (the right when mirrored).
fn inset(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    egui::Frame::NONE.inner_margin(egui::Margin::symmetric(16, 0)).show(ui, |ui| {
        if widgets::rtl(ui) {
            let size = vec2(ui.available_size_before_wrap().x, ui.spacing().interact_size.y);
            ui.allocate_ui_with_layout(size, egui::Layout::right_to_left(egui::Align::Center).with_main_wrap(true), add);
        } else {
            ui.horizontal_wrapped(add);
        }
    });
}

/// The colour picker's note under the fields for a colour outside sRGB.
fn gamut_warning(ui: &mut Ui, t: &Tokens) {
    use crate::a11y::Tip;
    widgets::start_row(ui, 16.0, |ui| {
        let (r, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
        icons::paint(ui.painter(), r, Icon::GamutWarning, t.icon_secondary);
        widgets::label(ui, "Outside sRGB", t.text_secondary);
    })
    .response
    .tip("sRGB screens and files can't show this Display P3 color: the canvas shows the nearest sRGB color, P3 exports keep it");
}

/// The layer (and character, for a text range) whose fill the picker edits, when it is one layer's
/// own fill: what the contrast row compares with the colour behind it.
fn contrast_layer(app: &FigApp, target: &PickerTarget) -> Option<(NodeId, Option<usize>)> {
    match target {
        PickerTarget::Paint { fills: true, ids, .. } if !region_backed(app, target) => match ids.as_slice() {
            [id] => Some((*id, None)),
            _ => None,
        },
        PickerTarget::TextRange { id, start, .. } => Some((*id, Some(*start))),
        _ => None,
    }
}

/// What the contrast lines try colours with: the edited fill of [`contrast_layer`]'s layer (all of
/// a text range's fills, which the picker replaces with its one).
fn contrast_probe(app: &FigApp, target: &PickerTarget) -> Option<figcraft_engine::contrast::FillProbe> {
    let (id, at) = contrast_layer(app, target)?;
    let index = match target {
        PickerTarget::Paint { index, .. } => Some(*index),
        _ => None,
    };
    figcraft_engine::contrast::probe(app.session.doc().ok()?, id, at, index)
}

/// Whether the picker's header has Libraries: for the paints a style can go on, a layer's fills or
/// strokes (not a region's of a vector being edited) and a Selection colors row's.
fn libraries_tab(app: &FigApp, target: &PickerTarget) -> bool {
    match target {
        PickerTarget::Paint { .. } => !region_backed(app, target),
        PickerTarget::SelectionColor { .. } => true,
        _ => false,
    }
}

/// A ratio as the contrast row shows it: one decimal, rounded down ("4.4" for 4.48), no ".0".
fn ratio_text(ratio: f32) -> String {
    figcraft_engine::contrast::floor_to(ratio, 1).to_string()
}

/// The ratio the contrast row asks of `c`: at the level chosen, for the category picked by hand
/// or, without one, the layer's own.
fn contrast_needed(app: &FigApp, c: &figcraft_engine::contrast::Contrast) -> f32 {
    app.session.prefs.contrast_category.unwrap_or(c.category()).needed(app.session.prefs.contrast_aaa)
}

/// A contrast category as the contrast section names it.
fn category_name(c: Category) -> &'static str {
    match c {
        Category::LargeText => tr("Large text"),
        Category::NormalText => tr("Normal text"),
        Category::Graphics => tr("Graphics"),
    }
}

/// Paint a dual-colour preview disc split along the diagonal: foreground on the lower-left,
/// backdrop on the upper-right, with a 1-point border ring.
fn paint_contrast_pair(painter: &egui::Painter, rect: Rect, fg: Color32, bg: Color32, border: Color32) {
    use std::f32::consts::{FRAC_PI_4, PI};
    let c = rect.center();
    let r = rect.width().min(rect.height()) * 0.5;
    painter.circle_filled(c, r, bg);
    let steps = 20;
    let pts: Vec<egui::Pos2> = (0..=steps)
        .map(|i| {
            let a = FRAC_PI_4 + PI * i as f32 / steps as f32;
            pos2(c.x + r * a.cos(), c.y + r * a.sin())
        })
        .collect();
    painter.add(egui::Shape::convex_polygon(pts, fg, Stroke::NONE));
    painter.circle_stroke(c, r, Stroke::new(1.0, border));
}

/// The compact contrast bar above the colour area: dual-colour preview and ratio on the start,
/// pass/fail badge and settings dropdown (Category + Level) on the end. Clicking a failing badge
/// requests the nearest passing colour.
fn contrast_row(app: &mut FigApp, ui: &mut Ui, id: NodeId, at: Option<usize>, _fg: Color, t: &Tokens) -> (bool, bool) {
    let contrast = app.session.doc().ok().and_then(|d| figcraft_engine::contrast::of_layer(d, id, at));
    let aaa = app.session.prefs.contrast_aaa;
    let level = if aaa { "AAA" } else { "AA" };
    let mut fails = false;
    let (ratio_num, name, why, mark) = match contrast {
        Some(c) => {
            let ratio = ratio_text(c.ratio);
            let needed = contrast_needed(app, &c);
            let pass = c.ratio >= needed;
            fails = !pass;
            let args: [(&str, &dyn std::fmt::Display); 2] = [("ratio", &ratio), ("level", &level)];
            let name = if pass { trf("Contrast {ratio}:1, passes {level}", &args) } else { trf("Contrast {ratio}:1, fails {level}", &args) };
            let needed = ratio_text(needed);
            let why =
                trf("{level} needs {needed}:1 against {backdrop}", &[("level", &level), ("needed", &needed), ("backdrop", &c.backdrop.to_css_hex())]);
            let mark = if pass { (Icon::Check, t.icon) } else { (Icon::Close, t.danger) };
            (Some((ratio, c.color, c.backdrop)), name, why, Some(mark))
        }
        None => {
            let name = tr("Contrast: no solid color behind").to_string();
            let why = tr("The contrast can't be told when a gradient, image or blend mode is in this fill or behind the layer").to_string();
            (None, name, why, None)
        }
    };
    let rtl = widgets::rtl(ui);
    let mut fix_clicked = false;
    let mut fix_hovered = false;
    let mut category: Option<Option<Category>> = None;
    let mut chosen_aaa: Option<bool> = None;
    let picked = app.session.prefs.contrast_category;
    let auto_label = match contrast.map(|c| c.category()) {
        Some(c) => trf("Auto ({category})", &[("category", &category_name(c))]),
        None => tr("Auto").to_string(),
    };
    let active_cat = picked.or_else(|| contrast.map(|c| c.category())).unwrap_or(Category::NormalText);
    let aa_needed = ratio_text(active_cat.needed(false));
    let aaa_needed = ratio_text(active_cat.needed(true));
    let aa_label = trf("AA · Essential ({needed} : 1)", &[("needed", &aa_needed)]);
    let aaa_label = trf("AAA · Highest ({needed} : 1)", &[("needed", &aaa_needed)]);
    let settings_open_id = Id::unique("cp_contrast_settings_open");
    let settings_was_open = ui.data(|d| d.get_temp::<bool>(settings_open_id)).unwrap_or(false);
    widgets::start_row(ui, 16.0, |ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        if let Some((ratio, fg_used, backdrop)) = &ratio_num {
            let (disc, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
            paint_contrast_pair(ui.painter(), disc, doc_c32(ui.ctx(), *fg_used), doc_c32(ui.ctx(), *backdrop), t.border);
            let num_g = ui.painter().layout_no_wrap(ratio.clone(), regular(12.0), t.text);
            let suf_g = ui.painter().layout_no_wrap(" : 1".to_string(), regular(12.0), t.text_secondary);
            let total_w = num_g.size().x + suf_g.size().x;
            let (r, _) = ui.allocate_exact_size(vec2(total_w, widgets::FIELD_H), Sense::hover());
            ui.painter().galley(pos2(r.min.x, r.center().y - num_g.size().y * 0.5), num_g, t.text);
            ui.painter().galley(pos2(r.max.x - suf_g.size().x, r.center().y - suf_g.size().y * 0.5), suf_g, t.text_secondary);
        } else {
            let text = ui.painter().layout_no_wrap(tr("No solid color behind").to_string(), regular(11.0), t.text_secondary);
            let (r, _) = ui.allocate_exact_size(vec2(text.size().x.min(160.0), widgets::FIELD_H), Sense::hover());
            let status = ui.interact(r, Id::unique("cp_contrast_ratio"), Sense::hover());
            crate::a11y::status(&status, &name, &why);
            status.tip(format!("{name}\n{why}"));
            ui.painter().with_clip_rect(r).galley(pos2(r.min.x, r.center().y - text.size().y * 0.5), text, t.text_secondary);
        }
        let end = if rtl { egui::Layout::left_to_right(egui::Align::Center) } else { egui::Layout::right_to_left(egui::Align::Center) };
        ui.with_layout(end, |ui| {
            ui.add_space(16.0);
            ui.spacing_mut().item_spacing.x = 6.0;
            let settings = icons::button(ui, Icon::Adjust, 24.0, settings_was_open, tr("Contrast settings"));
            let now_open = crate::a11y::menu_open(&settings);
            ui.data_mut(|d| d.insert_temp(settings_open_id, now_open));
            crate::a11y::menu_button(&settings, tr("Contrast settings"), now_open);
            crate::right::menu_popup(&settings).width(196.0).show(|ui| {
                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    ui.label(egui::RichText::new(tr("Category")).font(regular(11.0)).color(t.text_secondary));
                });
                for (c, l) in std::iter::once((None, auto_label.as_str())).chain(Category::ALL.map(|c| (Some(c), category_name(c)))) {
                    if crate::right::menu_check(ui, picked == c, l, "") {
                        category = Some(c);
                        ui.close();
                    }
                }
                ui.rule();
                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    ui.label(egui::RichText::new(tr("Level")).font(regular(11.0)).color(t.text_secondary));
                });
                if crate::right::menu_check(ui, !aaa, &aa_label, "") {
                    chosen_aaa = Some(false);
                    ui.close();
                }
                if crate::right::menu_check(ui, aaa, &aaa_label, "") {
                    chosen_aaa = Some(true);
                    ui.close();
                }
            });
            if let Some((icon, tint)) = mark {
                let level_g = ui.painter().layout_no_wrap(level.to_string(), regular(11.5), t.text);
                let badge_w = 14.0 + 3.0 + level_g.size().x + 4.0;
                let (badge_r, _) = ui.allocate_exact_size(vec2(badge_w, widgets::FIELD_H), Sense::hover());
                let status = ui.interact(badge_r, Id::unique("cp_contrast_ratio"), if fails { Sense::click() } else { Sense::hover() });
                fix_clicked = status.clicked();
                fix_hovered = fails && status.hovered();
                if fails {
                    let fix = tr("Click to use the nearest color that passes");
                    crate::a11y::named_button(&status, &name);
                    crate::a11y::describe(&status, &format!("{why}. {fix}"));
                    if status.hovered() {
                        ui.painter().rect_filled(badge_r, CornerRadius::same(4), t.hover);
                    }
                    status.on_hover_text(format!("{name}\n{why}\n{fix}"));
                } else {
                    crate::a11y::status(&status, &name, &why);
                    status.tip(format!("{name}\n{why}"));
                }
                let icon_r =
                    widgets::flip_rect(rtl, badge_r, Rect::from_min_size(pos2(badge_r.min.x + 2.0, badge_r.center().y - 7.0), vec2(14.0, 14.0)));
                let text_r = widgets::flip_rect(
                    rtl,
                    badge_r,
                    Rect::from_min_size(pos2(badge_r.min.x + 19.0, badge_r.center().y - level_g.size().y * 0.5), level_g.size()),
                );
                icons::paint(ui.painter(), icon_r, icon, tint);
                ui.painter().galley(text_r.min, level_g, t.text);
            }
        });
    });
    if let Some(c) = category {
        app.session.prefs.contrast_category = c;
        app.save_prefs();
    }
    if let Some(aaa) = chosen_aaa {
        app.session.prefs.contrast_aaa = aaa;
        app.save_prefs();
    }
    (fix_clicked, fix_hovered)
}

/// Layers a pattern can tile: the file's components and the current page's top-level layers, but
/// the painted layers, what they contain and what contains them (at most 64).
fn pattern_sources(app: &FigApp, target: &PickerTarget) -> Vec<(NodeId, String)> {
    let Ok(doc) = app.session.doc() else { return Vec::new() };
    let painted = match target {
        PickerTarget::Paint { ids, .. } => ids.clone(),
        PickerTarget::SelectionColor { targets, .. } => targets.iter().map(|t| t.id).collect(),
        PickerTarget::TextRange { id, .. } => vec![*id],
        _ => Vec::new(),
    };
    let top = app.session.page().ok().and_then(|p| doc.node(p)).map(|p| p.children.clone()).unwrap_or_default();
    let comps = doc.nodes().filter(|n| matches!(n.kind, NodeKind::Component { .. })).map(|n| n.id);
    let mut out: Vec<(NodeId, String)> = Vec::new();
    for id in comps.chain(top) {
        let related = painted.iter().any(|t| doc.is_ancestor(*t, id) || doc.is_ancestor(id, *t));
        if !related
            && !out.iter().any(|(o, _)| *o == id)
            && let Some(n) = doc.node(id)
        {
            out.push((id, n.name.clone()));
        }
        if out.len() >= 64 {
            break;
        }
    }
    out
}

/// The pattern tab: source, tile type, alignment, scale and spacing.
fn pattern_controls(app: &mut FigApp, ui: &mut Ui, target: &PickerTarget, paint: &mut Paint, mut pt: PatternPaint) {
    use widgets::{FieldEdit, Lead};
    // Some(live): changed, as part of a drag when live.
    let mut changed: Option<bool> = None;
    let name = app.session.doc().ok().and_then(|d| d.node(NodeId(pt.source)).map(|n| n.name.clone())).unwrap_or_else(|| tr("Missing layer").into());
    let sources = pattern_sources(app, target);
    widgets::start_row(ui, 16.0, |ui| {
        let resp = widgets::start_dropdown(ui, &name, 208.0, None);
        crate::a11y::combo(&resp, tr("Pattern source"), &name, crate::a11y::menu_open(&resp));
        crate::right::menu_popup(&resp).show(|ui| {
            for (id, label) in &sources {
                if crate::right::menu_check(ui, id.0 == pt.source, label, "") {
                    pt.source = id.0;
                    changed = Some(false);
                    ui.close();
                }
            }
        });
    });
    widgets::start_row(ui, 16.0, |ui| {
        let tiles =
            [(tr("Grid"), PatternTile::Grid), (tr("Horizontal hex"), PatternTile::HorizontalHex), (tr("Vertical hex"), PatternTile::VerticalHex)];
        let label = tiles.iter().find(|t| t.1 == pt.tile).map_or(tr("Grid"), |t| t.0);
        let resp = widgets::start_dropdown(ui, label, 120.0, Some(Icon::ViewGrid));
        crate::a11y::combo(&resp, tr("Tile type"), label, crate::a11y::menu_open(&resp));
        crate::right::menu_popup(&resp).show(|ui| {
            for (l, v) in tiles {
                if crate::right::menu_check(ui, v == pt.tile, l, "") {
                    pt.tile = v;
                    changed = Some(false);
                    ui.close();
                }
            }
        });
        let aligns = [(tr("Start"), PatternAlign::Start), (tr("Center"), PatternAlign::Center), (tr("End"), PatternAlign::End)];
        let label = aligns.iter().find(|a| a.1 == pt.align).map_or(tr("Start"), |a| a.0);
        let resp = widgets::start_dropdown(ui, label, 80.0, None);
        crate::a11y::combo(&resp, tr("Pattern alignment"), label, crate::a11y::menu_open(&resp));
        crate::right::menu_popup(&resp).show(|ui| {
            for (l, v) in aligns {
                if crate::right::menu_check(ui, v == pt.align, l, "") {
                    pt.align = v;
                    changed = Some(false);
                    ui.close();
                }
            }
        });
    });
    widgets::start_row(ui, 16.0, |ui| {
        let field = |ui: &mut Ui, key: &str, lead: Lead, value: f64, suffix: &str| match widgets::number_field(
            ui,
            Id::unique(key),
            lead,
            Some(value),
            suffix,
            64.0,
            1.0,
        ) {
            Some(FieldEdit::Set(v)) => Some((v, false)),
            Some(FieldEdit::Scrub(v, end)) => Some((v, !end)),
            None => None,
        };
        if let Some((v, live)) = field(ui, "cp_pattern_scale", Lead::Icon(Icon::Scale, tr("Pattern scale")), pt.scale * 100.0, "%") {
            let (lo, hi) = PatternPaint::SCALE_RANGE;
            pt.scale = (v / 100.0).clamp(lo, hi);
            changed = Some(live);
        }
        if let Some((v, live)) = field(ui, "cp_pattern_gap_x", Lead::Icon(Icon::PaddingH, tr("Horizontal spacing")), pt.spacing.0, "") {
            pt.spacing.0 = v.clamp(0.0, PatternPaint::MAX_SPACING);
            changed = Some(live);
        }
        if let Some((v, live)) = field(ui, "cp_pattern_gap_y", Lead::Icon(Icon::PaddingV, tr("Vertical spacing")), pt.spacing.1, "") {
            pt.spacing.1 = v.clamp(0.0, PatternPaint::MAX_SPACING);
            changed = Some(live);
        }
    });
    if let Some(live) = changed {
        paint.kind = PaintKind::Pattern(pt);
        write(app, target, paint, live);
        if !live {
            finish(app);
        }
    }
}

/// The column the image adjustments' `labels` share: 72 points, wider when a translation needs it
/// (the labels are painted, not elided, so a long one would run under its slider; the row's gap
/// keeps them apart).
pub(crate) fn adjustment_label_width(ui: &Ui, labels: &[&str]) -> f32 {
    labels.iter().map(|l| ui.painter().layout_no_wrap((*l).to_string(), regular(11.0), Color32::WHITE).size().x.ceil()).fold(72.0, f32::max)
}

/// Whether small buttons labelled `labels` fit one picker row `avail` wide, within its 8-point end
/// margin (a long translation of the gradient stop's buttons wraps them onto a second row).
#[cfg(test)]
pub(crate) fn buttons_fit(ui: &Ui, avail: f32, labels: &[&str]) -> bool {
    let pad = 2.0 * ui.spacing().button_padding.x;
    let gaps = ui.spacing().item_spacing.x * labels.len().saturating_sub(1) as f32;
    let total: f32 = labels.iter().map(|l| ui.painter().layout_no_wrap((*l).to_string(), regular(11.0), Color32::WHITE).size().x + pad).sum();
    total + gaps <= avail - widgets::PAD_RIGHT
}

/// The adjustment presets dropdown's width in a row `avail` wide that ends with the Reset button
/// labelled `reset`: 152 points, narrower when a long translation of Reset would otherwise come
/// closer than 8 points to the picker's edge (the dropdown elides its label instead).
pub(crate) fn presets_width(ui: &Ui, avail: f32, reset: &str) -> f32 {
    let reset_w = ui.painter().layout_no_wrap(reset.to_string(), regular(11.0), Color32::WHITE).size().x + 24.0;
    152.0_f32.min(avail - widgets::PAD_RIGHT - ui.spacing().item_spacing.x - reset_w).max(80.0)
}

/// What the image preset row was asked to do.
enum PresetAction {
    Apply(String),
    Delete(String),
}

/// A saved preset in the presets menu: click applies it, the trailing button deletes it.
fn saved_preset_row(ui: &mut Ui, name: &str) -> Option<PresetAction> {
    let t = Tokens::get(ui.ctx());
    let w = ui.available_width().max(180.0);
    let (r, resp) = ui.allocate_exact_size(vec2(w, 26.0), Sense::click());
    // Mirrored, the name starts at the right and the Delete button is at the row's left end.
    let rtl = widgets::rtl(ui);
    let del = Rect::from_center_size(pos2(widgets::flip_x(rtl, r, r.max.x - 14.0), r.center().y), vec2(20.0, 20.0));
    let del_resp = ui.interact(del, ui.scope_id().with(("cp_preset_del", name)), Sense::click()).tip(tr("Delete preset"));
    let hot = resp.hovered() || del_resp.hovered();
    if hot {
        ui.painter().rect_filled(r, CornerRadius::same(5), t.menu_hover);
    }
    let col = if hot { Color32::WHITE } else { t.text };
    let at = pos2(widgets::flip_x(rtl, r, r.min.x + 8.0), r.center().y);
    crate::bidi::paint_name_from(ui.painter(), at, rtl, name, regular(11.5), col, r.width() - 44.0);
    if hot {
        icons::paint(ui.painter(), del.shrink(4.0), Icon::Close, col);
    }
    if del_resp.clicked() {
        Some(PresetAction::Delete(name.to_string()))
    } else if resp.clicked() {
        Some(PresetAction::Apply(name.to_string()))
    } else {
        None
    }
}

/// The image paint's adjustment presets: a menu of the built-in presets and the file's saved ones
/// (named after the one in effect), "Save as preset…" and Reset.
fn image_presets(app: &mut FigApp, ui: &mut Ui, target: &PickerTarget, paint: &mut Paint, filters: ImageFilters) {
    let saved: Vec<(String, ImageFilters)> =
        app.session.doc().map(|d| d.image_presets.iter().map(|p| (p.name.clone(), p.filters)).collect()).unwrap_or_default();
    let built_in = ImageFilters::PRESETS.iter().filter(|(id, ..)| *id != "reset");
    let current = built_in
        .clone()
        .map(|(_, label, f)| (tr(label).to_string(), *f))
        .chain(saved.iter().cloned())
        .find(|(_, f)| f.in_model(filters.model) == filters)
        .map(|(name, _)| name)
        .unwrap_or_else(|| if filters.is_identity() { tr("No preset").into() } else { tr("Custom").into() });
    let name_id = Id::unique("cp_preset_name");
    let mut naming: Option<String> = ui.data(|d| d.get_temp(name_id));
    let mut action = None;
    widgets::start_row(ui, 16.0, |ui| {
        let width = presets_width(ui, ui.available_width(), tr("Reset"));
        let resp = widgets::start_dropdown(ui, &current, width, None).on_hover_text(tr("Adjustment presets"));
        crate::right::menu_popup(&resp).show(|ui| {
            for (id, label, _) in built_in {
                if crate::right::menu_item(ui, tr(label), "") {
                    action = Some(PresetAction::Apply(id.to_string()));
                    ui.close();
                }
            }
            ui.rule();
            for (name, _) in &saved {
                if let Some(a) = saved_preset_row(ui, name) {
                    action = Some(a);
                    ui.close();
                }
            }
            if !saved.is_empty() {
                ui.rule();
            }
            if crate::right::menu_item(ui, tr("Save as preset…"), "") {
                naming = Some(format!("Preset {}", saved.len() + 1));
                ui.close();
            }
        });
        if widgets::button(ui, tr("Reset"), false, !filters.is_identity()).on_hover_text(tr("Reset adjustments")).clicked() {
            action = Some(PresetAction::Apply("reset".into()));
        }
    });
    if let Some(name) = naming.as_mut() {
        let mut save = false;
        widgets::start_row(ui, 16.0, |ui| {
            let r = ui.add(egui::TextEdit::singleline(name).font(regular(11.0)).desired_width(136.0));
            crate::widgets::select_all_on_focus(ui, &r, name);
            if !r.has_focus() && !crate::a11y::field_focused(ui.ctx()) {
                r.request_focus();
            }
            save = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            save |= widgets::button(ui, tr("Save"), true, !name.trim().is_empty()).clicked();
        });
        if save && !name.trim().is_empty() {
            app.run("image.savePreset", json!({"name": name.trim(), "filters": filters}));
            naming = None;
        }
    }
    ui.data_mut(|d| match &naming {
        Some(n) => {
            d.insert_temp(name_id, n.clone());
        }
        None => d.remove::<String>(name_id),
    });
    match action {
        Some(PresetAction::Delete(name)) => {
            app.run("image.deletePreset", json!({"name": name}));
        }
        Some(PresetAction::Apply(name)) => match target {
            // Layer paints go through the command; other targets (a text range, a style, a
            // region's own paint) get the preset's values written like any edit.
            PickerTarget::Paint { fills, index, ids } if !region_backed(app, target) => {
                app.run("image.adjust", json!({"ids": ids, "target": if *fills { "fill" } else { "stroke" }, "index": index, "preset": name}));
            }
            _ => {
                let preset = app.session.doc().ok().and_then(|d| figcraft_engine::cmd::image::find_preset(d, &name));
                if let (Some(f), PaintKind::Image(img)) = (preset, &mut paint.kind) {
                    img.filters = f.in_model(img.filters.model);
                    write(app, target, paint, false);
                }
            }
        },
        None => {}
    }
}

trait WithStops {
    fn with_stops(self, stops: Vec<ColorStop>) -> Self;
}

impl WithStops for Gradient {
    fn with_stops(mut self, stops: Vec<ColorStop>) -> Self {
        if stops.len() >= 2 {
            self.stops = stops;
        }
        self
    }
}

#[cfg(test)]
mod selection_color_tests {
    use super::*;
    use crate::NoServices;
    use figcraft_engine::{Session, selection_colors::collect};

    fn setup() -> (FigApp, NodeId, NodeId) {
        let mut s = Session::new();
        let a = NodeId(s.execute("shape.rectangle", &json!({"width":40,"height":40,"props":{"fill":"#ff0000"}})).unwrap()["id"].as_u64().unwrap());
        let b = NodeId(s.execute("shape.rectangle", &json!({"width":40,"height":40,"props":{"fill":"#0000ff"}})).unwrap()["id"].as_u64().unwrap());
        s.execute("select.set", &json!({"ids":[a,b]})).unwrap();
        let mut app = FigApp::new(s, Box::new(NoServices));
        let targets = collect(app.session.doc().unwrap(), &[a, b])[0].targets.clone();
        crate::selection_colors::toggle(&mut app, targets, None);
        (app, a, b)
    }

    #[test]
    fn picker_live_changes_keep_frozen_targets_and_commit_once() {
        let (mut app, a, b) = setup();
        let target = app.ui.picker.clone().unwrap();
        let before = app.session.undo_depth();
        for color in ["#0000ff", "#00ff00"] {
            write(&mut app, &target, &Paint::solid(Color::from_hex(color).unwrap()), true);
        }
        assert!(app.session.recent_colors.is_empty(), "previews must not be recorded");
        finish(&mut app);
        assert_eq!(app.session.recent_colors, vec![Color::from_hex("#00ff00").unwrap()]);
        assert_eq!(app.session.undo_depth().0, before.0 + 1);
        assert_eq!(current_paint(&app, &target).unwrap().solid_color().unwrap().to_hex(), "00FF00");
        assert_eq!(app.session.doc().unwrap().node(b).unwrap().fills[0].solid_color().unwrap().to_hex(), "0000FF");
        app.session.undo().unwrap();
        assert_eq!(app.session.doc().unwrap().node(a).unwrap().fills[0].solid_color().unwrap().to_hex(), "FF0000");
    }

    #[test]
    fn writing_a_variable_keeps_its_alpha() {
        // The picker holds a colour variable's alpha as the paint opacity; writing it back applies it once.
        let (mut app, _, _) = setup();
        app.session.execute("variable.createCollection", &json!({"name":"T"})).unwrap();
        let v = app.session.execute("variable.create", &json!({"collection":"T","name":"tint","type":"color","value":"#0D6EFD80"})).unwrap();
        let var = app.session.doc().unwrap().variables.get(v["id"].as_str().unwrap()).unwrap().clone();
        let target = PickerTarget::Variable { id: var.id.clone(), mode: var.values.keys().next().unwrap().clone() };
        for _ in 0..2 {
            let paint = current_paint(&app, &target).unwrap();
            write(&mut app, &target, &paint, false);
        }
        let c = current_paint(&app, &target).unwrap().solid_color().unwrap();
        assert_eq!(c.to_css_hex().to_uppercase(), "#0D6EFD80");
    }

    #[test]
    fn picker_does_not_follow_selection_or_document_switches() {
        let (mut app, _, _) = setup();
        let target = app.ui.picker.clone().unwrap();
        app.session.execute("select.none", &json!({})).unwrap();
        assert!(current_paint(&app, &target).is_none());
        let (mut app, _, _) = setup();
        let target = app.ui.picker.clone().unwrap();
        app.session.execute("file.new", &json!({})).unwrap();
        assert!(current_paint(&app, &target).is_none());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layers_drag_tests::Ui;
    use figcraft_engine::Session;

    #[test]
    fn dragging_records_only_the_final_colour_in_recent_colors() {
        let mut u = Ui::new(Session::new());
        let target = PickerTarget::PageBackground;
        u.app.ui.picker = Some(target.clone());
        for hex in ["#110000", "#220000", "#330000"] {
            let c = Color::from_hex(hex).unwrap();
            write(&mut u.app, &target, &Paint::solid(c), true);
        }
        assert!(u.app.session.recent_colors.is_empty(), "previews must not be recorded: {:?}", u.app.session.recent_colors);
        finish(&mut u.app);
        let last = Color::from_hex("#330000").unwrap();
        assert_eq!(u.app.session.recent_colors, vec![last]);
    }

    #[test]
    fn a_drag_released_with_a_final_write_records_one_colour() {
        let mut u = Ui::new(Session::new());
        let target = PickerTarget::PageBackground;
        u.app.ui.picker = Some(target.clone());
        // Not a whole 8-bit value: the page stores it rounded, so recording both would add two near-identical swatches.
        let c = Color::new(0.3, 0.0, 0.0, 1.0);
        write(&mut u.app, &target, &Paint::solid(Color::new(0.1, 0.0, 0.0, 1.0)), true);
        write(&mut u.app, &target, &Paint::solid(c), false);
        finish(&mut u.app);
        assert_eq!(u.app.session.recent_colors.len(), 1, "{:?}", u.app.session.recent_colors);
    }

    #[test]
    fn a_click_outside_a_drag_still_records_the_colour() {
        let mut u = Ui::new(Session::new());
        let target = PickerTarget::PageBackground;
        u.app.ui.picker = Some(target.clone());
        let c = Color::from_hex("#445566").unwrap();
        write(&mut u.app, &target, &Paint::solid(c), false);
        assert_eq!(u.app.session.recent_colors, vec![c]);
    }

    /// A library publishing a paint style per entry of `paints` (all but the last),
    /// the last one kept unpublished.
    fn library(key: &str, paints: Vec<Vec<Paint>>) -> Arc<figcraft_doc::PublishedLibrary> {
        let mut doc = figcraft_doc::Document::new("Ink");
        let mut manifest = figcraft_doc::LibraryManifest { id: key.into(), name: "Ink".into(), ..Default::default() };
        let last = paints.len().saturating_sub(1);
        for (i, paints) in paints.into_iter().enumerate() {
            let id = format!("{key}-{i}");
            doc.styles.push(figcraft_doc::Style {
                stroke_settings: Default::default(),
                id: id.clone(),
                name: id.clone(),
                description: String::new(),
                kind: figcraft_doc::StyleKind::Paint { paints },
                bound: Default::default(),
            });
            manifest.styles.push(figcraft_doc::LibraryStyle { id, kind: "paint".into(), published: i != last, ..Default::default() });
        }
        Arc::new(figcraft_doc::PublishedLibrary { manifest, doc: Arc::new(doc) })
    }

    #[test]
    fn library_sources_offer_published_solid_paints_with_their_alpha() {
        let red = Color::from_hex("#ff0000").unwrap();
        let blue = Color::from_hex("#0d6efd80").unwrap();
        let hidden = Color::from_hex("#00ff00").unwrap();
        let grad = Paint::gradient(Gradient::default_for(GradientKind::Linear, red));
        let libs = [
            library("A", vec![vec![Paint::solid(red)], vec![Paint::solid(hidden)]]),
            library("B", vec![vec![Paint::solid(blue)], vec![grad], vec![Paint::solid(red), Paint::solid(blue)], vec![Paint::solid(hidden)]]),
        ];
        let mut out = egui::Context::default().run_ui(Default::default(), |ui| {
            for (lib, expected) in libs.iter().zip([red, blue]) {
                let colors = library_colors(ui, lib, ColorProfile::Srgb);
                assert_eq!(&*colors, &[expected]);
                let wide = library_colors(ui, lib, ColorProfile::DisplayP3);
                assert_eq!(wide[0].a, expected.a);
                assert_eq!(ColorProfile::DisplayP3.conversion_to(ColorProfile::Srgb).apply(wide[0]).to_rgba8(), expected.to_rgba8());
                assert!(Arc::ptr_eq(&colors, &library_colors(ui, lib, ColorProfile::Srgb)));
            }
        });
        out.textures_delta.clear();
    }

    #[test]
    fn sampling_the_last_swatch_of_a_second_library_keeps_the_gradient_stop_editable() {
        use crate::live_tests::{flat, text_center};

        let mut s = Session::new();
        s.execute("shape.rectangle", &json!({"width":10,"height":10,"props":{"fill":"#ad3434"}})).unwrap();
        let id = NodeId(s.execute("shape.rectangle", &json!({"width":40,"height":40})).unwrap()["id"].as_u64().unwrap());
        let first = Color::from_hex("#123456").unwrap();
        let filler = Color::from_hex("#246812").unwrap();
        let tint = Color::from_hex("#0d6efd80").unwrap();
        let updated = Color::from_hex("#ed740459").unwrap();
        let second = |last| {
            let mut paints = vec![vec![Paint::solid(filler)]; 511];
            paints.extend([vec![Paint::solid(first)], vec![Paint::solid(last)], vec![]]);
            library("B", paints)
        };
        for lib in [library("A", vec![vec![Paint::solid(first)], vec![]]), second(tint)] {
            let path = format!("figcraft://test/{}", lib.manifest.id);
            s.doc_mut().unwrap().libraries_mut().enabled.push(figcraft_doc::LibraryLink {
                id: lib.manifest.id.clone(),
                name: lib.manifest.name.clone(),
                version: 0,
                relative: String::new(),
                path: path.clone(),
            });
            s.libraries.insert(&path, Ok(lib));
        }
        let mut u = Ui::new(s);
        u.screen = vec2(800.0, 500.0);
        let target = PickerTarget::Paint { fills: true, index: 0, ids: vec![id] };
        let gradient = Gradient::default_for(GradientKind::Linear, Color::from_hex("#ff0000").unwrap());
        write(&mut u.app, &target, &Paint::gradient(gradient.clone()), false);
        u.app.ui.picker = Some(target);
        for _ in 0..4 {
            u.frame(vec![]);
        }
        let click = |u: &mut Ui, at| {
            u.button(at, true);
            u.button(at, false);
            u.frame(vec![]);
        };
        let choose = |u: &mut Ui, from, to| {
            let at = text_center(&flat(&u.frame_output(vec![]).shapes), from);
            click(u, at);
            let at = text_center(&flat(&u.frame_output(vec![]).shapes), to);
            click(u, at);
        };
        // Locate the visible opaque half of a swatch in the grid.
        let swatch = |u: &mut Ui, color: Color| {
            let fill = doc_c32(&u.ctx, color.with_alpha(1.0));
            u.frame_output(vec![]).shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Rect(r) if r.fill == fill && r.rect.size() == vec2(7.0, 14.0) && s.clip_rect.contains(r.rect.center()) => {
                    Some(r.rect.center())
                }
                _ => None,
            })
        };
        let scroll = |u: &mut Ui, at, delta| {
            u.frame(vec![
                egui::Event::PointerMoved(at),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    source: egui::MouseWheelSource::Unknown,
                    delta: vec2(0.0, delta),
                    phase: egui::TouchPhase::Move,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
            for _ in 0..30 {
                u.frame(vec![]);
            }
        };
        // Click stop 1's swatch in the Stops list to open the secondary stop-color popover.
        let stop_swatch = u.ctx.read_response(Id::unique(("cp_stop_swatch", 1usize))).unwrap().rect.center();
        click(&mut u, stop_swatch);
        for _ in 0..3 {
            u.frame(vec![]);
        }
        let stop_pop_center = u.app.ui.stop_picker_popover.as_ref().expect("secondary stop color popover opened").rect.center();
        scroll(&mut u, stop_pop_center, -1000.0);
        choose(&mut u, "On this page", "    Ink (A)");
        assert!(swatch(&mut u, first).is_some());
        choose(&mut u, "Ink (A)", "    Ink (B)");
        let dropdown = text_center(&flat(&u.frame_output(vec![]).shapes), "Ink (B)");
        scroll(&mut u, dropdown, -1000.0);
        assert!(swatch(&mut u, tint).is_none());
        let at = swatch(&mut u, filler).unwrap();
        scroll(&mut u, at, -10000.0);
        let at = swatch(&mut u, tint).expect("the last swatch is visible after scrolling");
        click(&mut u, at);
        let check = |u: &Ui, expected: Color| {
            let node = u.app.session.doc().unwrap().node(id).unwrap();
            let PaintKind::Gradient(g) = &node.fills[0].kind else { panic!("still a gradient") };
            assert_eq!(g.stops[1].color.to_rgba8(), expected.to_rgba8());
            assert_eq!(g.stops[0].color.to_rgba8(), gradient.stops[0].color.to_rgba8());
            assert!(node.styles.fill.is_none());
        };
        check(&u, tint);
        u.app.session.libraries.insert("figcraft://test/B", Ok(second(updated)));
        assert!(swatch(&mut u, updated).is_some(), "the refreshed palette shows the new style value");
        check(&u, tint);
        // Focus the penultimate swatch, then scroll away before tabbing to its neighbour.
        let at = swatch(&mut u, first).unwrap();
        u.button(at, true);
        u.button(at, false);
        let previous = u.ctx.interaction_snapshot(|i| i.clicked).unwrap();
        u.ctx.memory_mut(|m| m.request_focus(previous));
        u.frame(vec![]);
        scroll(&mut u, at, 300.0);
        assert!(swatch(&mut u, updated).is_none());
        // Enter pressed with the Tab that focuses the clipped swatch must not apply it unseen.
        let press = |key, pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
        u.frame(vec![press(egui::Key::Tab, true), press(egui::Key::Enter, true)]);
        u.frame(vec![press(egui::Key::Tab, false), press(egui::Key::Enter, false)]);
        check(&u, first);
        let at = swatch(&mut u, updated).expect("Tab reveals the focused swatch at once");
        u.frame(vec![]);
        let focused = u.ctx.read_response(u.ctx.memory(|m| m.focused()).unwrap()).unwrap();
        assert!(focused.rect.contains(at) && focused.interact_rect.contains_rect(focused.rect));
        check(&u, first);
        crate::component_swap_search_tests::key(&mut u, egui::Key::Enter);
        check(&u, updated);
    }

    #[test]
    fn gradient_tab_switches_types_from_its_dropdown_and_keeps_stops() {
        use crate::live_tests::{flat, text_center};
        use egui::accesskit::Role;

        let mut s = Session::new();
        let id =
            NodeId(s.execute("shape.rectangle", &json!({"width": 40, "height": 40, "props": {"fill": "#ff0000"}})).unwrap()["id"].as_u64().unwrap());
        s.execute("select.set", &json!({"ids": [id]})).unwrap();
        let mut u = Ui::new(s);
        let target = PickerTarget::Paint { fills: true, index: 0, ids: vec![id] };
        u.app.ui.picker = Some(target.clone());
        for _ in 0..4 {
            u.frame(vec![]);
        }
        let click = |u: &mut Ui, at| {
            u.button(at, true);
            u.button(at, false);
            for _ in 0..3 {
                u.frame(vec![]);
            }
        };
        // Only one Gradient tab (no separate Linear/Radial/Angular/Diamond tabs).
        assert!(crate::panel_width_tests::control(&mut u, Role::Button, "Linear").is_none());
        let gradient_tab = crate::panel_width_tests::control(&mut u, Role::Button, "Gradient").expect("the Gradient tab");
        click(&mut u, gradient_tab);
        // Custom stops that switching gradient type must preserve.
        let custom_stops = vec![
            ColorStop { position: 0.0, color: Color::from_hex("#112233").unwrap() },
            ColorStop { position: 0.5, color: Color::from_hex("#445566").unwrap() },
            ColorStop { position: 1.0, color: Color::from_hex("#778899").unwrap() },
        ];
        write(
            &mut u.app,
            &target,
            &Paint::gradient(Gradient::default_for(GradientKind::Linear, Color::BLACK).with_stops(custom_stops.clone())),
            false,
        );
        u.frame(vec![]);
        for (next_label, expected_kind) in [
            ("Radial", GradientKind::Radial),
            ("Angular", GradientKind::Angular),
            ("Diamond", GradientKind::Diamond),
            ("Linear", GradientKind::Linear),
        ] {
            let dropdown = crate::panel_width_tests::control(&mut u, Role::ComboBox, "Gradient type").expect("Gradient type dropdown");
            click(&mut u, dropdown);
            let item = text_center(&flat(&u.frame_output(vec![]).shapes), &format!("    {next_label}"));
            click(&mut u, item);
            let PaintKind::Gradient(g) = &u.app.session.doc().unwrap().node(id).unwrap().fills[0].kind else {
                panic!("expected gradient");
            };
            assert_eq!(g.kind, expected_kind);
            assert_eq!(g.stops.len(), custom_stops.len(), "stops preserved when switching to {next_label}");
            for (got, want) in g.stops.iter().zip(&custom_stops) {
                assert_eq!(got.color.to_rgba8(), want.color.to_rgba8());
            }
        }
    }

    #[test]
    fn blend_mode_button_sits_on_the_tab_row_and_applies_a_blend_mode() {
        use crate::live_tests::{flat, has_text, text_center};
        use egui::accesskit::{Role, Toggled};

        let mut s = Session::new();
        let id =
            NodeId(s.execute("shape.rectangle", &json!({"width": 40, "height": 40, "props": {"fill": "#ff0000"}})).unwrap()["id"].as_u64().unwrap());
        s.execute("select.set", &json!({"ids": [id]})).unwrap();
        let mut u = Ui::new(s);
        u.app.ui.picker = Some(PickerTarget::Paint { fills: true, index: 0, ids: vec![id] });
        for _ in 0..4 {
            u.frame(vec![]);
        }
        let solid = crate::panel_width_tests::control(&mut u, Role::Button, "Solid").expect("Solid tab");
        let pattern = crate::panel_width_tests::control(&mut u, Role::Button, "Pattern").expect("Pattern tab");
        let picker_rect = u.app.ui.picker_popover.as_ref().expect("picker popover").rect;
        u.ctx.enable_accesskit();
        u.frame(vec![]);
        let find_blend = |u: &mut Ui, label: &str| {
            let out = u.frame_output(vec![]);
            let nodes = out.platform_output.accesskit_update.expect("an AccessKit update").nodes;
            nodes.iter().find_map(|(_, n)| {
                if n.role() == Role::Button && n.label() == Some(label) {
                    let b = n.bounds()?;
                    let center = pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32);
                    picker_rect.contains(center).then_some(center)
                } else {
                    None
                }
            })
        };
        let blend = find_blend(&mut u, "Blend mode: Normal").expect("Blend mode: Normal button inside picker");
        assert!((blend.y - solid.y).abs() <= 2.0, "Blend mode sits on the same row as the tabs: blend={blend:?}, solid={solid:?}");
        assert!(blend.x > pattern.x, "Blend mode sits to the right of the paint tabs: blend={blend:?}, pattern={pattern:?}");
        u.button(blend, true);
        u.button(blend, false);
        for _ in 0..3 {
            u.frame(vec![]);
        }
        let multiply = text_center(&flat(&u.frame_output(vec![]).shapes), "    Multiply");
        u.button(multiply, true);
        u.button(multiply, false);
        for _ in 0..3 {
            u.frame(vec![]);
        }
        assert_eq!(u.app.session.doc().unwrap().node(id).unwrap().fills[0].blend, BlendMode::Multiply);
        let blend = find_blend(&mut u, "Blend mode: Multiply").expect("Blend mode button label should include active mode");
        u.button(blend, true);
        u.button(blend, false);
        for _ in 0..3 {
            u.frame(vec![]);
        }
        let out = u.frame_output(vec![]);
        assert!(has_text(&flat(&out.shapes), "✓ Multiply"), "reopening the blend menu should check Multiply");
        let nodes = out.platform_output.accesskit_update.expect("an AccessKit update").nodes;
        assert!(
            nodes.iter().any(|(_, n)| n.label() == Some("Multiply") && n.toggled() == Some(Toggled::True)),
            "Multiply menu item should be marked checked in AccessKit"
        );
    }

    #[test]
    fn color_palette_is_hidden_on_image_and_pattern_tabs() {
        use crate::live_tests::{flat, has_text};
        use egui::accesskit::Role;

        let mut s = Session::new();
        let tile = NodeId(
            s.execute("shape.rectangle", &json!({"x": 100, "width": 20, "height": 20, "props": {"fill": "#00ff00"}})).unwrap()["id"]
                .as_u64()
                .unwrap(),
        );
        let id =
            NodeId(s.execute("shape.rectangle", &json!({"width": 40, "height": 40, "props": {"fill": "#ff0000"}})).unwrap()["id"].as_u64().unwrap());
        s.execute("select.set", &json!({"ids": [id]})).unwrap();
        s.recent_colors.push(Color::from_hex("#0000ff").unwrap());
        let mut u = Ui::new(s);
        let target = PickerTarget::Paint { fills: true, index: 0, ids: vec![id] };
        u.app.ui.picker = Some(target.clone());
        for _ in 0..4 {
            u.frame(vec![]);
        }
        let click = |u: &mut Ui, at| {
            u.button(at, true);
            u.button(at, false);
            for _ in 0..3 {
                u.frame(vec![]);
            }
        };
        let shows_palette = |u: &mut Ui| {
            let shapes = flat(&u.frame_output(vec![]).shapes);
            has_text(&shapes, "On this page") || has_text(&shapes, "Recent colors")
        };
        // Solid: palette is shown.
        assert!(shows_palette(&mut u), "palette shows on Solid");
        // Gradient: compact stops list without inline palette; palette lives in the stop-color popover.
        let grad = crate::panel_width_tests::control(&mut u, Role::Button, "Gradient").expect("Gradient tab");
        click(&mut u, grad);
        assert!(!shows_palette(&mut u), "palette is hidden inline on Gradient");
        // Clicking a stop swatch opens the secondary stop-color popover with the palette.
        let stop_swatch = u.ctx.read_response(Id::unique(("cp_stop_swatch", 0usize))).unwrap().rect.center();
        click(&mut u, stop_swatch);
        assert!(shows_palette(&mut u), "palette shows inside the secondary stop-color popover");
        // Image placeholder: palette is hidden and secondary popover closes.
        let img_tab = crate::panel_width_tests::control(&mut u, Role::Button, "Image").expect("Image tab");
        click(&mut u, img_tab);
        assert!(!shows_palette(&mut u), "palette is hidden on Image placeholder");
        assert!(u.app.ui.stop_picker_popover.is_none(), "secondary stop popover closes on tab switch");
        // Pattern: palette is hidden.
        write(&mut u.app, &target, &Paint::pattern(tile.0), false);
        set_image_pending(&u.ctx, None);
        for _ in 0..3 {
            u.frame(vec![]);
        }
        assert!(!shows_palette(&mut u), "palette is hidden on Pattern");
        // Loaded image: palette is hidden.
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(4, 4, image::Rgba([255, 0, 0, 255])).write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        let hash = add_picked_image(&mut u.app, bytes.into_inner()).expect("add image");
        fill_with_image(&mut u.app, &target, hash);
        for _ in 0..3 {
            u.frame(vec![]);
        }
        assert!(!shows_palette(&mut u), "palette is hidden on loaded Image");
    }

    #[test]
    fn gradient_stops_toolbar_and_secondary_popover_edit_stops() {
        use egui::accesskit::Role;

        let mut s = Session::new();
        let id =
            NodeId(s.execute("shape.rectangle", &json!({"width": 40, "height": 40, "props": {"fill": "#ff0000"}})).unwrap()["id"].as_u64().unwrap());
        s.execute("select.set", &json!({"ids": [id]})).unwrap();
        let mut u = Ui::new(s);
        let target = PickerTarget::Paint { fills: true, index: 0, ids: vec![id] };
        let grad = Gradient::default_for(GradientKind::Linear, Color::from_hex("#ff0000").unwrap());
        write(&mut u.app, &target, &Paint::gradient(grad.clone()), false);
        u.app.ui.picker = Some(target);
        for _ in 0..4 {
            u.frame(vec![]);
        }
        let click = |u: &mut Ui, at| {
            u.button(at, true);
            u.button(at, false);
            for _ in 0..3 {
                u.frame(vec![]);
            }
        };
        // Add stop via "+" button.
        let add = crate::panel_width_tests::control(&mut u, Role::Button, "Add stop").expect("Add stop button");
        click(&mut u, add);
        let PaintKind::Gradient(g) = &u.app.session.doc().unwrap().node(id).unwrap().fills[0].kind else {
            panic!("expected gradient");
        };
        assert_eq!(g.stops.len(), 3);
        // Flip gradient swaps stop positions.
        let before_pos: Vec<f32> = g.stops.iter().map(|st| st.position).collect();
        let flip = crate::panel_width_tests::control(&mut u, Role::Button, "Flip gradient").expect("Flip gradient button");
        click(&mut u, flip);
        let PaintKind::Gradient(g) = &u.app.session.doc().unwrap().node(id).unwrap().fills[0].kind else {
            panic!("expected gradient");
        };
        for (after, before) in g.stops.iter().map(|st| st.position).zip(before_pos) {
            assert!((after - (1.0 - before)).abs() < 1e-4);
        }
        // Rotate 90° rotates the gradient handles.
        let before_handles = (g.from, g.to);
        let rot = crate::panel_width_tests::control(&mut u, Role::Button, "Rotate 90°").expect("Rotate 90° button");
        click(&mut u, rot);
        let PaintKind::Gradient(g) = &u.app.session.doc().unwrap().node(id).unwrap().fills[0].kind else {
            panic!("expected gradient");
        };
        assert_ne!((g.from, g.to), before_handles);
        // Clicking a stop swatch opens the secondary popover; a frame-level Escape closes only it.
        let sw = u.ctx.read_response(Id::unique(("cp_stop_swatch", 0usize))).unwrap().rect.center();
        click(&mut u, sw);
        assert!(u.app.ui.stop_picker_popover.is_some());
        u.frame(vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        u.frame(vec![]);
        assert!(u.app.ui.stop_picker_popover.is_none(), "Escape closes the secondary stop popover");
        assert!(u.app.ui.picker.is_some(), "main fill popover remains open after closing secondary stop popover");
    }

    #[test]
    fn add_stop_uses_position_midpoint_and_preserves_bindings() {
        use egui::accesskit::Role;
        use figcraft_color::ColorStop;

        let mut s = Session::new();
        let id =
            NodeId(s.execute("shape.rectangle", &json!({"width": 40, "height": 40, "props": {"fill": "#ff0000"}})).unwrap()["id"].as_u64().unwrap());
        s.execute("select.set", &json!({"ids": [id]})).unwrap();
        s.execute("variable.createCollection", &json!({"name": "Tokens"})).unwrap();
        let var = s.execute("variable.create", &json!({"collection": "Tokens", "name": "Blue", "type": "color", "value": "#0000ff"})).unwrap();
        let mut u = Ui::new(s);
        let target = PickerTarget::Paint { fills: true, index: 0, ids: vec![id] };
        let mut grad = Gradient::default_for(GradientKind::Linear, Color::from_hex("#ff0000").unwrap());
        grad.stops = vec![
            ColorStop { position: 0.0, color: Color::from_hex("#ff0000").unwrap() },
            ColorStop { position: 0.9, color: Color::from_hex("#0000ff").unwrap() },
            ColorStop { position: 0.3, color: Color::from_hex("#00ff00").unwrap() },
        ];
        write(&mut u.app, &target, &Paint::gradient(grad), false);
        u.app.session.execute("variable.bind", &json!({"ids": [id], "field": "fills/0/stops/1/color", "variable": var["id"]})).unwrap();
        let before_binding = u.app.session.doc().unwrap().node(id).unwrap().bound.get("fills/0/stops/1/color").cloned();
        assert!(before_binding.is_some(), "expected stop 1 color variable binding before adding stop");

        u.app.ui.picker = Some(target);
        for _ in 0..4 {
            u.frame(vec![]);
        }
        let click = |u: &mut Ui, at| {
            u.button(at, true);
            u.button(at, false);
            for _ in 0..3 {
                u.frame(vec![]);
            }
        };
        let add = crate::panel_width_tests::control(&mut u, Role::Button, "Add stop").expect("Add stop button");
        click(&mut u, add);
        let doc = u.app.session.doc().unwrap();
        let node = doc.node(id).unwrap();
        let PaintKind::Gradient(g) = &node.fills[0].kind else {
            panic!("expected gradient");
        };
        assert_eq!(g.stops.len(), 4, "new stop should be appended");
        assert!(
            (g.stops[3].position - 0.15).abs() < 1e-4,
            "midpoint between pos 0.0 and next-by-position 0.3 should be 0.15, got {}",
            g.stops[3].position
        );
        assert_eq!(
            node.bound.get("fills/0/stops/1/color").cloned(),
            before_binding,
            "appending a stop must preserve existing stop variable bindings"
        );
    }

    #[test]
    fn unchanged_stop_edits_preserve_linked_paint_style() {
        let mut s = Session::new();
        let id =
            NodeId(s.execute("shape.rectangle", &json!({"width": 40, "height": 40, "props": {"fill": "#ff0000"}})).unwrap()["id"].as_u64().unwrap());
        s.execute("select.set", &json!({"ids": [id]})).unwrap();
        let mut u = Ui::new(s);
        let target = PickerTarget::Paint { fills: true, index: 0, ids: vec![id] };
        let grad = Gradient::default_for(GradientKind::Linear, Color::from_hex("#ff0000").unwrap());
        write(&mut u.app, &target, &Paint::gradient(grad), false);
        let style = u.app.session.execute("style.create", &json!({"type": "paint", "name": "Grad", "from": id})).unwrap();
        let style_id = style["id"].as_str().unwrap().to_string();
        assert_eq!(u.app.session.doc().unwrap().node(id).unwrap().styles.fill.as_deref(), Some(style_id.as_str()));

        u.app.ui.picker = Some(target);
        for _ in 0..4 {
            u.frame(vec![]);
        }
        let click = |u: &mut Ui, at| {
            u.button(at, true);
            u.button(at, false);
            for _ in 0..3 {
                u.frame(vec![]);
            }
        };
        let enter = |u: &mut Ui| {
            u.frame(vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }]);
            u.frame(vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }]);
            for _ in 0..3 {
                u.frame(vec![]);
            }
        };

        let depth = u.app.session.undo_depth();
        // Enter on unchanged Hex, Position, and Opacity fields must keep the linked paint style.
        for field_id in [
            Id::unique(("cp_stop_hex", 0usize)).with("click"),
            Id::unique(("cp_stop_pos", 0usize)).with("field"),
            Id::unique(("cp_stop_a", 0usize)).with("field"),
        ] {
            let at = u.ctx.read_response(field_id).expect("stop field").rect.center();
            click(&mut u, at);
            enter(&mut u);
            assert_eq!(
                u.app.session.doc().unwrap().node(id).unwrap().styles.fill.as_deref(),
                Some(style_id.as_str()),
                "unchanged Enter must preserve linked paint style"
            );
            assert_eq!(u.app.session.undo_depth(), depth, "unchanged Enter must not record an undo entry");
        }
        // Focus loss on an unchanged Hex field must also preserve the linked paint style.
        let hex_at = u.ctx.read_response(Id::unique(("cp_stop_hex", 0usize)).with("click")).unwrap().rect.center();
        let pos_at = u.ctx.read_response(Id::unique(("cp_stop_pos", 0usize)).with("field")).unwrap().rect.center();
        click(&mut u, hex_at);
        click(&mut u, pos_at);
        assert_eq!(
            u.app.session.doc().unwrap().node(id).unwrap().styles.fill.as_deref(),
            Some(style_id.as_str()),
            "focus loss on unchanged stop Hex must preserve linked paint style"
        );
        assert_eq!(u.app.session.undo_depth(), depth);

        // Open the secondary stop popover and verify unchanged Hex and CSS editors (on both Enter
        // and focus loss) also preserve the linked paint style.
        let sw = u.ctx.read_response(Id::unique(("cp_stop_swatch", 0usize))).unwrap().rect.center();
        click(&mut u, sw);
        assert!(u.app.ui.stop_picker_popover.is_some());
        let sec_hex = u.ctx.read_response(Id::unique(("cp_hex", "stop", 0usize)).with("click")).expect("secondary Hex").rect.center();
        let sec_alpha = u.ctx.read_response(Id::unique(("cp_a", "stop", 0usize)).with("field")).expect("secondary Alpha").rect.center();
        click(&mut u, sec_hex);
        enter(&mut u);
        assert_eq!(u.app.session.doc().unwrap().node(id).unwrap().styles.fill.as_deref(), Some(style_id.as_str()));
        assert_eq!(u.app.session.undo_depth(), depth);
        click(&mut u, sec_hex);
        click(&mut u, sec_alpha);
        assert_eq!(u.app.session.doc().unwrap().node(id).unwrap().styles.fill.as_deref(), Some(style_id.as_str()));
        assert_eq!(u.app.session.undo_depth(), depth);
        let model_dd = crate::live_tests::text_center(&crate::live_tests::flat(&u.frame_output(vec![]).shapes), "Hex");
        click(&mut u, model_dd);
        let css_opt = crate::live_tests::text_center(&crate::live_tests::flat(&u.frame_output(vec![]).shapes), "CSS");
        click(&mut u, css_opt);
        let sec_css = u.ctx.read_response(Id::unique(("cp_css", "stop", 0usize)).with("click")).expect("secondary CSS").rect.center();
        click(&mut u, sec_css);
        enter(&mut u);
        assert_eq!(u.app.session.doc().unwrap().node(id).unwrap().styles.fill.as_deref(), Some(style_id.as_str()));
        assert_eq!(u.app.session.undo_depth(), depth);
        click(&mut u, sec_css);
        click(&mut u, pos_at);
        assert_eq!(u.app.session.doc().unwrap().node(id).unwrap().styles.fill.as_deref(), Some(style_id.as_str()));
        assert_eq!(u.app.session.undo_depth(), depth);
        // Close the secondary popover before testing an actual Hex edit on the stop row.
        click(&mut u, sw);
        assert!(u.app.ui.stop_picker_popover.is_none());

        // An actual Hex edit updates the stop color and detaches the paint style as usual.
        click(&mut u, hex_at);
        u.frame(vec![egui::Event::Text("00FF00".to_string())]);
        enter(&mut u);
        let node = u.app.session.doc().unwrap().node(id).unwrap();
        let PaintKind::Gradient(g) = &node.fills[0].kind else {
            panic!("expected gradient");
        };
        assert_eq!(g.stops[0].color.to_rgba8(), [0x00, 0xff, 0x00, 0xff]);
    }

    #[test]
    fn gradient_stop_rows_a11y_edits_bindings_and_three_level_escape() {
        use egui::accesskit::Role;

        let mut s = Session::new();
        let id =
            NodeId(s.execute("shape.rectangle", &json!({"width": 40, "height": 40, "props": {"fill": "#ff0000"}})).unwrap()["id"].as_u64().unwrap());
        s.execute("select.set", &json!({"ids": [id]})).unwrap();
        s.execute("variable.createCollection", &json!({"name": "Tokens"})).unwrap();
        let blue = s.execute("variable.create", &json!({"collection": "Tokens", "name": "Blue", "type": "color", "value": "#0000ff"})).unwrap();
        let green = s.execute("variable.create", &json!({"collection": "Tokens", "name": "Green", "type": "color", "value": "#00ff00"})).unwrap();
        let blue_id = blue["id"].as_str().unwrap().to_string();
        let green_id = green["id"].as_str().unwrap().to_string();

        let mut u = Ui::new(s);
        let target = PickerTarget::Paint { fills: true, index: 0, ids: vec![id] };
        let grad = Gradient::default_for(GradientKind::Linear, Color::from_hex("#ff0000").unwrap());
        write(&mut u.app, &target, &Paint::gradient(grad), false);
        u.app.ui.picker = Some(target);
        for _ in 0..4 {
            u.frame(vec![]);
        }

        let click = |u: &mut Ui, at| {
            u.button(at, true);
            u.button(at, false);
            for _ in 0..3 {
                u.frame(vec![]);
            }
        };
        let press_key = |u: &mut Ui, key: egui::Key| {
            u.frame(vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }]);
            u.frame(vec![egui::Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers: egui::Modifiers::NONE }]);
            for _ in 0..2 {
                u.frame(vec![]);
            }
        };

        // Distinct numbered accessible names across stop 1 and stop 2 controls.
        for stop_n in [1usize, 2] {
            assert!(
                crate::panel_width_tests::control(&mut u, Role::SpinButton, &format!("Position, stop {stop_n}")).is_some(),
                "expected Position, stop {stop_n}"
            );
            assert!(
                crate::panel_width_tests::control(&mut u, Role::Button, &format!("Stop {stop_n} color")).is_some(),
                "expected Stop {stop_n} color button"
            );
            assert!(
                crate::panel_width_tests::control(&mut u, Role::TextInput, &format!("Hex, stop {stop_n}")).is_some(),
                "expected Hex, stop {stop_n}"
            );
            assert!(
                crate::panel_width_tests::control(&mut u, Role::SpinButton, &format!("Opacity, stop {stop_n}")).is_some(),
                "expected Opacity, stop {stop_n}"
            );
            assert!(
                crate::panel_width_tests::control(&mut u, Role::Button, &format!("Remove stop {stop_n}")).is_some(),
                "expected Remove stop {stop_n} button"
            );
        }

        // Edit stop 1's Position, Hex, and Opacity row fields directly.
        let pos_at = u.ctx.read_response(Id::unique(("cp_stop_pos", 0usize)).with("field")).unwrap().rect.center();
        click(&mut u, pos_at);
        u.frame(vec![egui::Event::Text("25".to_string())]);
        press_key(&mut u, egui::Key::Enter);

        let hex_at = u.ctx.read_response(Id::unique(("cp_stop_hex", 0usize)).with("click")).unwrap().rect.center();
        click(&mut u, hex_at);
        u.frame(vec![egui::Event::Text("112233".to_string())]);
        press_key(&mut u, egui::Key::Enter);

        let alpha_at = u.ctx.read_response(Id::unique(("cp_stop_a", 0usize)).with("field")).unwrap().rect.center();
        click(&mut u, alpha_at);
        u.frame(vec![egui::Event::Text("50".to_string())]);
        press_key(&mut u, egui::Key::Enter);

        let PaintKind::Gradient(g) = &u.app.session.doc().unwrap().node(id).unwrap().fills[0].kind else {
            panic!("expected gradient");
        };
        assert!((g.stops[0].position - 0.25).abs() < 1e-4, "expected stop 1 position 0.25, got {}", g.stops[0].position);
        assert_eq!(g.stops[0].color.to_rgba8()[..3], [0x11, 0x22, 0x33], "expected stop 1 RGB #112233");
        assert!((g.stops[0].color.a - 0.5).abs() < 0.02, "expected stop 1 alpha ~0.5, got {}", g.stops[0].color.a);

        // Open the secondary stop popover and bind stop 1's color to Blue via its variable picker.
        let sw = crate::panel_width_tests::control(&mut u, Role::Button, "Stop 1 color").expect("Stop 1 color");
        click(&mut u, sw);
        assert!(u.app.ui.stop_picker_popover.is_some());

        let row_pos = crate::live_tests::text_center(&crate::live_tests::flat(&u.frame_output(vec![]).shapes), "Stop 1 color");
        u.frame(vec![egui::Event::PointerMoved(row_pos)]);
        u.frame(vec![egui::Event::PointerMoved(row_pos)]);
        let bind_btn = u
            .ctx
            .read_response(Id::unique(("bind_button", "fills/0/stops/0/color", &[id][..])))
            .expect("Apply variable button in stop popover")
            .rect
            .center();
        click(&mut u, bind_btn);
        assert!(crate::variable_ui::picker_open(&u.ctx), "variable picker should open from stop popover");

        let blue_pos = crate::live_tests::text_center(&crate::live_tests::flat(&u.frame_output(vec![]).shapes), "Blue");
        click(&mut u, blue_pos);
        assert!(!crate::variable_ui::picker_open(&u.ctx), "picking a variable closes the variable picker");
        assert_eq!(
            u.app.session.doc().unwrap().node(id).unwrap().bound.get("fills/0/stops/0/color").map(String::as_str),
            Some(blue_id.as_str()),
            "stop 1 color should bind to Blue"
        );

        // Change the binding from Blue to Green via the bound chip in the stop popover.
        let chip_pos = crate::live_tests::text_center(&crate::live_tests::flat(&u.frame_output(vec![]).shapes), "Blue");
        click(&mut u, chip_pos);
        assert!(crate::variable_ui::picker_open(&u.ctx), "clicking bound chip reopens the variable picker");
        let green_pos = crate::live_tests::text_center(&crate::live_tests::flat(&u.frame_output(vec![]).shapes), "Green");
        click(&mut u, green_pos);
        assert_eq!(
            u.app.session.doc().unwrap().node(id).unwrap().bound.get("fills/0/stops/0/color").map(String::as_str),
            Some(green_id.as_str()),
            "stop 1 color binding should update to Green"
        );

        // Three-level Escape dismissal: variable picker -> secondary stop popover -> main fill picker.
        let green_chip = crate::live_tests::text_center(&crate::live_tests::flat(&u.frame_output(vec![]).shapes), "Green");
        click(&mut u, green_chip);
        assert!(crate::variable_ui::picker_open(&u.ctx));
        assert!(u.app.ui.stop_picker_popover.is_some());
        assert!(u.app.ui.picker.is_some());

        press_key(&mut u, egui::Key::Escape);
        assert!(!crate::variable_ui::picker_open(&u.ctx), "1st Escape closes only the variable picker");
        assert!(u.app.ui.stop_picker_popover.is_some(), "secondary stop popover stays open after 1st Escape");
        assert!(u.app.ui.picker.is_some(), "main fill picker stays open after 1st Escape");

        press_key(&mut u, egui::Key::Escape);
        assert!(u.app.ui.stop_picker_popover.is_none(), "2nd Escape closes the secondary stop popover");
        assert!(u.app.ui.picker.is_some(), "main fill picker stays open after 2nd Escape");

        press_key(&mut u, egui::Key::Escape);
        assert!(u.app.ui.picker.is_none(), "3rd Escape closes the main fill picker");
        assert_eq!(u.app.session.selection(), &[id], "closing the picker keeps the layer selected");
    }

    #[test]
    fn gradient_stop_rows_detach_remove_and_stroke_bindings() {
        use egui::accesskit::Role;

        let mut s = Session::new();
        let id =
            NodeId(s.execute("shape.rectangle", &json!({"width": 40, "height": 40, "props": {"fill": "#ff0000"}})).unwrap()["id"].as_u64().unwrap());
        s.execute("select.set", &json!({"ids": [id]})).unwrap();
        s.execute("variable.createCollection", &json!({"name": "Tokens"})).unwrap();
        let blue = s.execute("variable.create", &json!({"collection": "Tokens", "name": "Blue", "type": "color", "value": "#0000ff"})).unwrap();
        let blue_id = blue["id"].as_str().unwrap().to_string();

        let mut u = Ui::new(s);
        let fill_target = PickerTarget::Paint { fills: true, index: 0, ids: vec![id] };
        let grad = Gradient::default_for(GradientKind::Linear, Color::from_hex("#ff0000").unwrap());
        write(&mut u.app, &fill_target, &Paint::gradient(grad), false);
        u.app.session.execute("variable.bind", &json!({"ids": [id], "field": "fills/0/stops/0/color", "variable": blue_id})).unwrap();
        u.app.ui.picker = Some(fill_target);
        for _ in 0..4 {
            u.frame(vec![]);
        }

        let click = |u: &mut Ui, at| {
            u.button(at, true);
            u.button(at, false);
            for _ in 0..3 {
                u.frame(vec![]);
            }
        };
        let press_key = |u: &mut Ui, key: egui::Key| {
            u.frame(vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }]);
            u.frame(vec![egui::Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers: egui::Modifiers::NONE }]);
            for _ in 0..2 {
                u.frame(vec![]);
            }
        };

        // Detach a bound fill stop variable from the secondary stop popover.
        let sw = crate::panel_width_tests::control(&mut u, Role::Button, "Stop 1 color").expect("Stop 1 color");
        click(&mut u, sw);
        let blue_chip = crate::live_tests::text_center(&crate::live_tests::flat(&u.frame_output(vec![]).shapes), "Blue");
        u.frame(vec![egui::Event::PointerMoved(blue_chip)]);
        u.frame(vec![egui::Event::PointerMoved(blue_chip)]);
        let detach_fill = u
            .ctx
            .read_response(Id::unique(("bound_chip", "fills/0/stops/0/color", &[id][..])).with("detach"))
            .expect("Detach fill stop variable button")
            .rect
            .center();
        click(&mut u, detach_fill);
        assert!(
            !u.app.session.doc().unwrap().node(id).unwrap().bound.contains_key("fills/0/stops/0/color"),
            "detaching fill stop 1 binding should remove it"
        );
        press_key(&mut u, egui::Key::Escape);
        assert!(u.app.ui.stop_picker_popover.is_none());

        // Remove stop buttons: cover both `idx < sel` and `sel >= g.stops.len()` selection clamping.
        let add = crate::panel_width_tests::control(&mut u, Role::Button, "Add stop").expect("Add stop");
        click(&mut u, add);
        assert_eq!(u.ctx.data(|d| d.get_temp::<usize>(stop_id())), Some(2));
        let rm1 = crate::panel_width_tests::control(&mut u, Role::Button, "Remove stop 1").expect("Remove stop 1");
        click(&mut u, rm1);
        let PaintKind::Gradient(g) = &u.app.session.doc().unwrap().node(id).unwrap().fills[0].kind else {
            panic!("expected gradient");
        };
        assert_eq!(g.stops.len(), 2, "removing stop 1 should leave 2 stops");
        assert_eq!(u.ctx.data(|d| d.get_temp::<usize>(stop_id())), Some(1), "removing idx < sel shifts selection down");

        let add = crate::panel_width_tests::control(&mut u, Role::Button, "Add stop").expect("Add stop");
        click(&mut u, add);
        assert_eq!(u.ctx.data(|d| d.get_temp::<usize>(stop_id())), Some(2));
        let rm3 = crate::panel_width_tests::control(&mut u, Role::Button, "Remove stop 3").expect("Remove stop 3");
        click(&mut u, rm3);
        let PaintKind::Gradient(g) = &u.app.session.doc().unwrap().node(id).unwrap().fills[0].kind else {
            panic!("expected gradient");
        };
        assert_eq!(g.stops.len(), 2, "removing stop 3 should leave 2 stops");
        assert_eq!(u.ctx.data(|d| d.get_temp::<usize>(stop_id())), Some(1), "removing selected last stop clamps selection");

        // Exercise the stroke gradient stop binding and detach path.
        u.app.session.execute("stroke.add", &json!({"ids": [id]})).unwrap();
        let stroke_target = PickerTarget::Paint { fills: false, index: 0, ids: vec![id] };
        let stroke_grad = Gradient::default_for(GradientKind::Linear, Color::from_hex("#ff0000").unwrap());
        write(&mut u.app, &stroke_target, &Paint::gradient(stroke_grad), false);
        u.app.ui.picker = Some(stroke_target);
        for _ in 0..4 {
            u.frame(vec![]);
        }
        let sw = crate::panel_width_tests::control(&mut u, Role::Button, "Stop 1 color").expect("Stroke Stop 1 color");
        click(&mut u, sw);
        assert!(u.app.ui.stop_picker_popover.is_some());
        let row_pos = crate::live_tests::text_center(&crate::live_tests::flat(&u.frame_output(vec![]).shapes), "Stop 1 color");
        u.frame(vec![egui::Event::PointerMoved(row_pos)]);
        u.frame(vec![egui::Event::PointerMoved(row_pos)]);
        let bind_stroke = u
            .ctx
            .read_response(Id::unique(("bind_button", "strokes/0/stops/0/color", &[id][..])))
            .expect("Apply variable button for stroke stop")
            .rect
            .center();
        click(&mut u, bind_stroke);
        let blue_pos = crate::live_tests::text_center(&crate::live_tests::flat(&u.frame_output(vec![]).shapes), "Blue");
        click(&mut u, blue_pos);
        assert_eq!(
            u.app.session.doc().unwrap().node(id).unwrap().bound.get("strokes/0/stops/0/color").map(String::as_str),
            Some(blue_id.as_str()),
            "stroke stop 1 color should bind to Blue"
        );
        let blue_chip = crate::live_tests::text_center(&crate::live_tests::flat(&u.frame_output(vec![]).shapes), "Blue");
        u.frame(vec![egui::Event::PointerMoved(blue_chip)]);
        u.frame(vec![egui::Event::PointerMoved(blue_chip)]);
        let detach_stroke = u
            .ctx
            .read_response(Id::unique(("bound_chip", "strokes/0/stops/0/color", &[id][..])).with("detach"))
            .expect("Detach stroke stop variable button")
            .rect
            .center();
        click(&mut u, detach_stroke);
        assert!(
            !u.app.session.doc().unwrap().node(id).unwrap().bound.contains_key("strokes/0/stops/0/color"),
            "detaching stroke stop 1 binding should remove it"
        );
    }

    #[test]
    fn blend_mode_hover_preview_keeps_saved_mode_checked() {
        use crate::live_tests::{flat, has_text, text_center};
        use egui::accesskit::{Role, Toggled};

        let mut s = Session::new();
        let id =
            NodeId(s.execute("shape.rectangle", &json!({"width": 40, "height": 40, "props": {"fill": "#ff0000"}})).unwrap()["id"].as_u64().unwrap());
        s.execute("select.set", &json!({"ids": [id]})).unwrap();
        let mut u = Ui::new(s);
        let target = PickerTarget::Paint { fills: true, index: 0, ids: vec![id] };
        let mut paint = Paint::solid(Color::from_hex("#ff0000").unwrap());
        paint.blend = BlendMode::Multiply;
        write(&mut u.app, &target, &paint, false);
        u.app.ui.picker = Some(target);
        for _ in 0..4 {
            u.frame(vec![]);
        }
        let picker_rect = u.app.ui.picker_popover.as_ref().expect("picker popover").rect;
        u.ctx.enable_accesskit();
        u.frame(vec![]);
        let out = u.frame_output(vec![]);
        let blend = out
            .platform_output
            .accesskit_update
            .expect("an AccessKit update")
            .nodes
            .iter()
            .find_map(|(_, n)| {
                if n.role() == Role::Button && n.label() == Some("Blend mode: Multiply") {
                    let b = n.bounds()?;
                    let center = pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32);
                    picker_rect.contains(center).then_some(center)
                } else {
                    None
                }
            })
            .expect("Blend mode: Multiply button inside picker");
        u.button(blend, true);
        u.button(blend, false);
        for _ in 0..3 {
            u.frame(vec![]);
        }
        let screen = text_center(&flat(&u.frame_output(vec![]).shapes), "    Screen");
        u.frame(vec![egui::Event::PointerMoved(screen)]);
        u.frame(vec![egui::Event::PointerMoved(screen)]);
        let out = u.frame_output(vec![egui::Event::PointerMoved(screen)]);
        assert!(u.app.session.ds().unwrap().text_preview.is_some(), "hovering Screen should activate live preview");
        assert_eq!(u.app.session.doc().unwrap().node(id).unwrap().fills[0].blend, BlendMode::Screen, "live doc should preview Screen");
        let shapes = flat(&out.shapes);
        assert!(has_text(&shapes, "✓ Multiply"), "saved Multiply should remain checked during Screen hover preview");
        assert!(!has_text(&shapes, "✓ Screen"), "hovered Screen preview should not appear checked");
        let nodes = out.platform_output.accesskit_update.expect("an AccessKit update").nodes;
        assert!(
            nodes.iter().any(|(_, n)| n.label() == Some("Multiply") && n.toggled() == Some(Toggled::True)),
            "saved Multiply menu item should stay checked in AccessKit"
        );
        assert!(
            !nodes.iter().any(|(_, n)| n.label() == Some("Screen") && n.toggled() == Some(Toggled::True)),
            "hovered Screen menu item should not be marked checked in AccessKit"
        );
        assert!(
            nodes.iter().any(|(_, n)| {
                n.role() == Role::Button
                    && n.label() == Some("Blend mode: Multiply")
                    && n.bounds().is_some_and(|b| picker_rect.contains(pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32)))
            }),
            "blend button label should continue reflecting saved Multiply during hover preview"
        );
    }

    #[test]
    fn blend_mode_hover_preview_keeps_saved_mode_checked_for_vector_region() {
        use crate::live_tests::{flat, has_text, text_center};
        use egui::accesskit::{Role, Toggled};

        let mut s = Session::new();
        let id =
            NodeId(s.execute("shape.rectangle", &json!({"width": 40, "height": 40, "props": {"fill": "#ff0000"}})).unwrap()["id"].as_u64().unwrap());
        s.execute("select.set", &json!({"ids": [id]})).unwrap();
        s.execute("vector.edit.begin", &json!({"ids": [id]})).unwrap();
        s.execute("vector.edit.select", &json!({"regions": [0]})).unwrap();
        let mut u = Ui::new(s);
        let target = PickerTarget::Paint { fills: true, index: 0, ids: vec![id] };
        let mut paint = Paint::solid(Color::from_hex("#ff0000").unwrap());
        paint.blend = BlendMode::Multiply;
        write(&mut u.app, &target, &paint, false);
        u.app.ui.picker = Some(target);
        for _ in 0..4 {
            u.frame(vec![]);
        }
        let picker_rect = u.app.ui.picker_popover.as_ref().expect("picker popover").rect;
        u.ctx.enable_accesskit();
        u.frame(vec![]);
        let out = u.frame_output(vec![]);
        let blend = out
            .platform_output
            .accesskit_update
            .expect("an AccessKit update")
            .nodes
            .iter()
            .find_map(|(_, n)| {
                if n.role() == Role::Button && n.label() == Some("Blend mode: Multiply") {
                    let b = n.bounds()?;
                    let center = pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32);
                    picker_rect.contains(center).then_some(center)
                } else {
                    None
                }
            })
            .expect("Blend mode: Multiply button inside picker");
        u.button(blend, true);
        u.button(blend, false);
        for _ in 0..3 {
            u.frame(vec![]);
        }
        let screen = text_center(&flat(&u.frame_output(vec![]).shapes), "    Screen");
        u.frame(vec![egui::Event::PointerMoved(screen)]);
        u.frame(vec![egui::Event::PointerMoved(screen)]);
        let out = u.frame_output(vec![egui::Event::PointerMoved(screen)]);
        assert!(u.app.session.ds().unwrap().text_preview.is_some(), "hovering Screen should activate live preview");
        let preview_fills = figcraft_engine::vectoredit::selected_regions_fills(&u.app.session, &[id]).flatten().expect("region fills");
        assert_eq!(preview_fills[0].blend, BlendMode::Screen, "live region fill should preview Screen");
        let shapes = flat(&out.shapes);
        assert!(has_text(&shapes, "✓ Multiply"), "saved Multiply should remain checked during vector-region hover preview");
        assert!(!has_text(&shapes, "✓ Screen"), "hovered Screen preview should not appear checked for vector region");
        let nodes = out.platform_output.accesskit_update.expect("an AccessKit update").nodes;
        assert!(
            nodes.iter().any(|(_, n)| n.label() == Some("Multiply") && n.toggled() == Some(Toggled::True)),
            "saved Multiply menu item should stay checked in AccessKit for vector region"
        );
        assert!(
            !nodes.iter().any(|(_, n)| n.label() == Some("Screen") && n.toggled() == Some(Toggled::True)),
            "hovered Screen menu item should not be marked checked in AccessKit for vector region"
        );
        assert!(
            nodes.iter().any(|(_, n)| {
                n.role() == Role::Button
                    && n.label() == Some("Blend mode: Multiply")
                    && n.bounds().is_some_and(|b| picker_rect.contains(pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32)))
            }),
            "blend button label should continue reflecting saved Multiply during vector-region hover preview"
        );
    }

    #[test]
    fn gradient_stop_non_zero_row_edits_removal_binding_and_stroke_swap() {
        use egui::accesskit::Role;

        let mut s = Session::new();
        let id =
            NodeId(s.execute("shape.rectangle", &json!({"width": 40, "height": 40, "props": {"fill": "#ff0000"}})).unwrap()["id"].as_u64().unwrap());
        s.execute("select.set", &json!({"ids": [id]})).unwrap();
        s.execute("variable.createCollection", &json!({"name": "Tokens"})).unwrap();
        let blue = s.execute("variable.create", &json!({"collection": "Tokens", "name": "Blue", "type": "color", "value": "#0000ff"})).unwrap();
        let green = s.execute("variable.create", &json!({"collection": "Tokens", "name": "Green", "type": "color", "value": "#00ff00"})).unwrap();
        let blue_id = blue["id"].as_str().unwrap().to_string();
        let green_id = green["id"].as_str().unwrap().to_string();

        let mut u = Ui::new(s);
        let fill_target = PickerTarget::Paint { fills: true, index: 0, ids: vec![id] };
        let grad = Gradient::default_for(GradientKind::Linear, Color::from_hex("#ff0000").unwrap());
        let stop0_before = grad.stops[0];
        write(&mut u.app, &fill_target, &Paint::gradient(grad), false);
        u.app.ui.picker = Some(fill_target);
        for _ in 0..4 {
            u.frame(vec![]);
        }

        let click = |u: &mut Ui, at| {
            u.button(at, true);
            u.button(at, false);
            for _ in 0..3 {
                u.frame(vec![]);
            }
        };
        let press_key = |u: &mut Ui, key: egui::Key| {
            u.frame(vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }]);
            u.frame(vec![egui::Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers: egui::Modifiers::NONE }]);
            for _ in 0..2 {
                u.frame(vec![]);
            }
        };

        // Edit stop 2 (index 1) Position, Hex, and Opacity directly while leaving stop 1 intact.
        let pos_at = u.ctx.read_response(Id::unique(("cp_stop_pos", 1usize)).with("field")).unwrap().rect.center();
        click(&mut u, pos_at);
        u.frame(vec![egui::Event::Text("75".to_string())]);
        press_key(&mut u, egui::Key::Enter);

        let hex_at = u.ctx.read_response(Id::unique(("cp_stop_hex", 1usize)).with("click")).unwrap().rect.center();
        click(&mut u, hex_at);
        u.frame(vec![egui::Event::Text("445566".to_string())]);
        press_key(&mut u, egui::Key::Enter);

        let alpha_at = u.ctx.read_response(Id::unique(("cp_stop_a", 1usize)).with("field")).unwrap().rect.center();
        click(&mut u, alpha_at);
        u.frame(vec![egui::Event::Text("40".to_string())]);
        press_key(&mut u, egui::Key::Enter);

        let PaintKind::Gradient(g) = &u.app.session.doc().unwrap().node(id).unwrap().fills[0].kind else {
            panic!("expected gradient");
        };
        assert_eq!(g.stops[0].position, stop0_before.position, "stop 1 position should remain intact");
        assert_eq!(g.stops[0].color, stop0_before.color, "stop 1 color should remain intact");
        assert!((g.stops[1].position - 0.75).abs() < 1e-4, "expected stop 2 position 0.75, got {}", g.stops[1].position);
        assert_eq!(g.stops[1].color.to_rgba8()[..3], [0x44, 0x55, 0x66], "expected stop 2 RGB #445566");
        assert!((g.stops[1].color.a - 0.4).abs() < 0.02, "expected stop 2 alpha ~0.4, got {}", g.stops[1].color.a);

        // Surviving fill stop binding shifts down when an earlier stop is removed, and selecting
        // middle stop 2 (index 1) in a 3-stop gradient exercises the `idx < sel` decrement branch.
        let add = crate::panel_width_tests::control(&mut u, Role::Button, "Add stop").expect("Add stop");
        click(&mut u, add);
        u.app.session.execute("variable.bind", &json!({"ids": [id], "field": "fills/0/stops/1/color", "variable": blue_id})).unwrap();
        for _ in 0..3 {
            u.frame(vec![]);
        }
        let stop2_knob = u.ctx.read_response(Id::unique(("cp_stopk", 1usize))).expect("stop 2 ramp knob").rect.center();
        click(&mut u, stop2_knob);
        assert_eq!(u.ctx.data(|d| d.get_temp::<usize>(stop_id())), Some(1), "stop 2 (index 1) should be selected before removing stop 1");
        let rm1 = crate::panel_width_tests::control(&mut u, Role::Button, "Remove stop 1").expect("Remove stop 1");
        click(&mut u, rm1);
        assert_eq!(
            u.ctx.data(|d| d.get_temp::<usize>(stop_id())),
            Some(0),
            "removing stop 1 while middle stop 2 is selected should decrement selection from 1 to 0"
        );
        let node = u.app.session.doc().unwrap().node(id).unwrap();
        assert_eq!(node.bound.get("fills/0/stops/0/color").map(String::as_str), Some(blue_id.as_str()), "binding should shift to stop 0");
        assert!(!node.bound.contains_key("fills/0/stops/1/color"), "old stop 1 binding slot should be cleared");

        let add = crate::panel_width_tests::control(&mut u, Role::Button, "Add stop").expect("Add stop");
        click(&mut u, add);
        let rm3 = crate::panel_width_tests::control(&mut u, Role::Button, "Remove stop 3").expect("Remove stop 3");
        click(&mut u, rm3);
        let node = u.app.session.doc().unwrap().node(id).unwrap();
        assert_eq!(
            node.bound.get("fills/0/stops/0/color").map(String::as_str),
            Some(blue_id.as_str()),
            "binding on stop 0 should survive removing stop 3"
        );

        // Stroke gradient stop: bind to Blue, swap to Green via the bound chip, then detach.
        u.app.session.execute("stroke.add", &json!({"ids": [id]})).unwrap();
        let stroke_target = PickerTarget::Paint { fills: false, index: 0, ids: vec![id] };
        let stroke_grad = Gradient::default_for(GradientKind::Linear, Color::from_hex("#ff0000").unwrap());
        write(&mut u.app, &stroke_target, &Paint::gradient(stroke_grad), false);
        u.app.ui.picker = Some(stroke_target);
        for _ in 0..4 {
            u.frame(vec![]);
        }
        let sw = crate::panel_width_tests::control(&mut u, Role::Button, "Stop 1 color").expect("Stroke Stop 1 color");
        click(&mut u, sw);
        let row_pos = crate::live_tests::text_center(&crate::live_tests::flat(&u.frame_output(vec![]).shapes), "Stop 1 color");
        u.frame(vec![egui::Event::PointerMoved(row_pos)]);
        u.frame(vec![egui::Event::PointerMoved(row_pos)]);
        let bind_stroke = u
            .ctx
            .read_response(Id::unique(("bind_button", "strokes/0/stops/0/color", &[id][..])))
            .expect("Apply variable button for stroke stop")
            .rect
            .center();
        click(&mut u, bind_stroke);
        let blue_pos = crate::live_tests::text_center(&crate::live_tests::flat(&u.frame_output(vec![]).shapes), "Blue");
        click(&mut u, blue_pos);
        assert_eq!(
            u.app.session.doc().unwrap().node(id).unwrap().bound.get("strokes/0/stops/0/color").map(String::as_str),
            Some(blue_id.as_str()),
            "stroke stop 1 should bind to Blue"
        );
        let blue_chip = crate::live_tests::text_center(&crate::live_tests::flat(&u.frame_output(vec![]).shapes), "Blue");
        click(&mut u, blue_chip);
        let green_pos = crate::live_tests::text_center(&crate::live_tests::flat(&u.frame_output(vec![]).shapes), "Green");
        click(&mut u, green_pos);
        assert_eq!(
            u.app.session.doc().unwrap().node(id).unwrap().bound.get("strokes/0/stops/0/color").map(String::as_str),
            Some(green_id.as_str()),
            "stroke stop 1 should swap from Blue to Green"
        );
        let green_chip = crate::live_tests::text_center(&crate::live_tests::flat(&u.frame_output(vec![]).shapes), "Green");
        u.frame(vec![egui::Event::PointerMoved(green_chip)]);
        u.frame(vec![egui::Event::PointerMoved(green_chip)]);
        let detach_stroke = u
            .ctx
            .read_response(Id::unique(("bound_chip", "strokes/0/stops/0/color", &[id][..])).with("detach"))
            .expect("Detach stroke stop variable button")
            .rect
            .center();
        click(&mut u, detach_stroke);
        assert!(
            !u.app.session.doc().unwrap().node(id).unwrap().bound.contains_key("strokes/0/stops/0/color"),
            "detaching swapped stroke stop 1 binding should remove it"
        );
    }

    #[test]
    fn sv_square_hue_and_alpha_sliders_clip_to_rounded_corners() {
        let ctx = egui::Context::default();
        let sv_rect = Rect::from_min_size(pos2(20.0, 20.0), vec2(AREA, AREA));
        let hue_rect = Rect::from_min_size(pos2(20.0, 240.0), vec2(176.0, 12.0));
        let alpha_rect = Rect::from_min_size(pos2(20.0, 260.0), vec2(176.0, 12.0));
        let mut hsb = Hsb { h: 120.0, s: 0.5, b: 0.7 };
        let color = Color::new(0.2, 0.8, 0.3, 0.6);
        let overlay = SvContrastOverlay { lines: &[], probe: None, alpha: 1.0, needed: 4.5, fix_preview: None, reduce_motion: true };

        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                sv_square(ui, sv_rect, &mut hsb, &overlay);
                hue_slider(ui, hue_rect, &mut hsb);
                alpha_slider(ui, alpha_rect, color);
            });
        });
        out.textures_delta.clear();
        let shapes = crate::live_tests::flat(&out.shapes);
        let meshes: Vec<_> = shapes
            .iter()
            .filter_map(|s| match s {
                egui::Shape::Mesh(m) => Some(m),
                _ => None,
            })
            .collect();
        // Expect 2 meshes for SV square, 1 for hue slider, 1 for alpha slider.
        assert!(meshes.len() >= 4, "expected SV + hue + alpha meshes, got {}", meshes.len());
        let check_mesh = |bounds: Rect, radius: f32, label: &str| {
            let matching: Vec<_> = meshes.iter().filter(|m| bounds.expand(0.5).contains_rect(m.calc_bounds())).collect();
            assert!(!matching.is_empty(), "missing mesh for {label}");
            let corners = [bounds.left_top(), bounds.right_top(), bounds.right_bottom(), bounds.left_bottom()];
            for m in matching {
                for v in &m.vertices {
                    assert!(widgets::rounded::point_in_rounded_rect(v.pos, bounds, radius), "{label} vertex {:?} escaped rounded rect", v.pos);
                    for c in corners {
                        assert!(v.pos.distance(c) > 1.0, "{label} kept sharp corner {c:?}");
                    }
                }
            }
        };
        check_mesh(sv_rect, SV_RADIUS, "sv_square");
        check_mesh(hue_rect, hue_rect.height() * 0.5, "hue_slider");
        check_mesh(alpha_rect, alpha_rect.height() * 0.5, "alpha_slider");
    }

    #[test]
    fn sv_square_clips_full_contrast_stroke_widths_inside_rounded_corners() {
        let ctx = egui::Context::default();
        let sv_rect = Rect::from_min_size(pos2(20.0, 20.0), vec2(AREA, AREA));
        let mut hsb = Hsb { h: 120.0, s: 0.5, b: 0.7 };
        // Near-edge light-colour contour over #757575 at hue 120° (~1.04–2.26pt from top/left)
        // plus a diagonal contour entering the rounded corner.
        let near_edge = vec![(0.0, 1.0 - 2.26 / AREA), (4.33 / AREA, 1.0 - 1.04 / AREA)];
        let corner = vec![(0.0, 1.0), (0.04, 0.96), (0.15, 0.85)];
        for lines in [[near_edge], [corner]] {
            let overlay = SvContrastOverlay { lines: &lines, probe: None, alpha: 1.0, needed: 4.5, fix_preview: None, reduce_motion: true };
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    sv_square(ui, sv_rect, &mut hsb, &overlay);
                });
            });
            out.textures_delta.clear();
            let shapes = crate::live_tests::flat(&out.shapes);
            let mut dark_checked = 0;
            let mut white_checked = 0;
            for shape in &shapes {
                if let egui::Shape::Mesh(mesh) = shape {
                    let is_dark = !mesh.vertices.is_empty() && mesh.vertices.iter().all(|v| v.color == Color32::from_black_alpha(80));
                    let is_white = !mesh.vertices.is_empty() && mesh.vertices.iter().all(|v| v.color == Color32::WHITE);
                    if is_dark || is_white {
                        for v in &mesh.vertices {
                            assert!(
                                widgets::rounded::point_in_rounded_rect(v.pos, sv_rect, SV_RADIUS),
                                "contrast stroke vertex {:?} escaped rounded SV rect",
                                v.pos
                            );
                            if is_dark {
                                dark_checked += 1;
                            } else {
                                white_checked += 1;
                            }
                        }
                    }
                }
            }
            assert!(dark_checked > 0, "expected visible dark contrast stroke mesh");
            assert!(white_checked > 0, "expected visible white contrast stroke mesh");
        }
    }

    #[test]
    fn bipolar_slider_handles_accesskit_set_and_chained_increment_decrement() {
        use egui::accesskit::{Action, ActionData, ActionRequest};

        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let id = Id::unique("test_bipolar_a11y");
        let mut v = 0.5_f32;
        let run = |events: Vec<egui::Event>, val: &mut f32| {
            let raw = egui::RawInput { events, ..Default::default() };
            let mut out = ctx.run_ui(raw, |ui| {
                let t = Tokens::get(ui.ctx());
                egui::CentralPanel::default().show(ui, |ui| {
                    bipolar_slider(ui, id, val, 140.0, "Exposure", &t);
                });
            });
            out.textures_delta.clear();
            out.platform_output.accesskit_update
        };

        let update = run(vec![], &mut v).expect("expected AccessKit update");
        let node_id =
            update.nodes.iter().find_map(|(nid, n)| (n.label() == Some("Exposure")).then_some(*nid)).expect("expected Exposure slider node");

        // SetValue applies the requested numeric value.
        run(
            vec![egui::Event::AccessKitActionRequest(ActionRequest {
                action: Action::SetValue,
                target_tree: egui::accesskit::TreeId::ROOT,
                target_node: node_id,
                data: Some(ActionData::NumericValue(0.25)),
            })],
            &mut v,
        );
        assert!((v - 0.25).abs() < 1e-4, "expected SetValue 0.25, got {v}");

        // Increment steps by 0.01.
        run(
            vec![egui::Event::AccessKitActionRequest(ActionRequest {
                action: Action::Increment,
                target_tree: egui::accesskit::TreeId::ROOT,
                target_node: node_id,
                data: None,
            })],
            &mut v,
        );
        assert!((v - 0.26).abs() < 1e-4, "expected Increment 0.26, got {v}");

        // Reset to 0.5, then queue Increment + Decrement in one frame; they cancel back to 0.5.
        v = 0.5;
        run(
            vec![
                egui::Event::AccessKitActionRequest(ActionRequest {
                    action: Action::Increment,
                    target_tree: egui::accesskit::TreeId::ROOT,
                    target_node: node_id,
                    data: None,
                }),
                egui::Event::AccessKitActionRequest(ActionRequest {
                    action: Action::Decrement,
                    target_tree: egui::accesskit::TreeId::ROOT,
                    target_node: node_id,
                    data: None,
                }),
            ],
            &mut v,
        );
        assert!((v - 0.5).abs() < 1e-4, "expected Increment+Decrement to cancel back to 0.5, got {v}");
    }

    fn click_at(u: &mut Ui, at: egui::Pos2) {
        u.button(at, true);
        u.button(at, false);
    }

    #[test]
    fn clicking_stop_1_swatch_while_stop_2_hex_focused_keeps_stop_1_selected() {
        let mut s = Session::new();
        let r = s.execute("shape.rectangle", &json!({"x": 100, "y": 100, "width": 80, "height": 80})).unwrap();
        let id = crate::present_tests::id(&r);
        s.execute("select.set", &json!({"ids": [id]})).unwrap();
        let grad = Gradient {
            kind: GradientKind::Linear,
            stops: vec![
                ColorStop { position: 0.0, color: Color::from_hex("#ff0000").unwrap() },
                ColorStop { position: 1.0, color: Color::from_hex("#0000ff").unwrap() },
            ],
            ..Gradient::default_for(GradientKind::Linear, Color::from_hex("#ff0000").unwrap())
        };
        let mut u = Ui::new(s);
        let target = PickerTarget::Paint { fills: true, index: 0, ids: vec![id] };
        write(&mut u.app, &target, &Paint::gradient(grad), false);
        u.app.ui.picker = Some(target);
        for _ in 0..3 {
            u.frame(vec![]);
        }

        // Focus stop 2's Hex field without changing its text.
        let hex2 = u.ctx.read_response(Id::unique(("cp_stop_hex", 1usize)).with("click")).expect("stop 2 Hex field").rect.center();
        click_at(&mut u, hex2);
        u.frame(vec![]);

        // Click stop 1's swatch — stop 2's unchanged Hex focus loss must not steal selection back.
        let sw1 = u.ctx.read_response(Id::unique(("cp_stop_swatch", 0usize))).expect("stop 1 swatch").rect.center();
        click_at(&mut u, sw1);
        u.frame(vec![]);

        assert_eq!(u.ctx.data(|d| d.get_temp::<usize>(stop_id())), Some(0), "stop 1 must remain selected");
        assert!(u.app.ui.stop_picker_popover.is_some(), "secondary popover should open for stop 1");
    }

    #[test]
    fn stale_stop_draft_does_not_leak_across_layer_switch_or_canvas_stop_select() {
        let mut s = Session::new();
        let r1 = s.execute("shape.rectangle", &json!({"x": 100, "y": 100, "width": 80, "height": 80})).unwrap();
        let id1 = crate::present_tests::id(&r1);
        let r2 = s.execute("shape.rectangle", &json!({"x": 220, "y": 100, "width": 80, "height": 80})).unwrap();
        let id2 = crate::present_tests::id(&r2);
        let grad_a = Gradient {
            kind: GradientKind::Linear,
            stops: vec![
                ColorStop { position: 0.0, color: Color::from_hex("#ff0000").unwrap() },
                ColorStop { position: 1.0, color: Color::from_hex("#0000ff").unwrap() },
            ],
            ..Gradient::default_for(GradientKind::Linear, Color::from_hex("#ff0000").unwrap())
        };
        let grad_b = Gradient {
            kind: GradientKind::Linear,
            stops: vec![
                ColorStop { position: 0.0, color: Color::from_hex("#112233").unwrap() },
                ColorStop { position: 1.0, color: Color::from_hex("#445566").unwrap() },
            ],
            ..Gradient::default_for(GradientKind::Linear, Color::from_hex("#112233").unwrap())
        };
        let mut u = Ui::new(s);
        let t1 = PickerTarget::Paint { fills: true, index: 0, ids: vec![id1] };
        let t2 = PickerTarget::Paint { fills: true, index: 0, ids: vec![id2] };
        write(&mut u.app, &t1, &Paint::gradient(grad_a), false);
        write(&mut u.app, &t2, &Paint::gradient(grad_b), false);

        // Open layer 1 gradient and type a pending Hex draft on stop 0.
        u.app.session.execute("select.set", &json!({"ids": [id1]})).unwrap();
        u.app.ui.picker = Some(t1.clone());
        for _ in 0..3 {
            u.frame(vec![]);
        }
        let hex0 = u.ctx.read_response(Id::unique(("cp_stop_hex", 0usize)).with("click")).expect("stop 0 Hex").rect.center();
        click_at(&mut u, hex0);
        u.frame(vec![egui::Event::Text("00FF00".into())]);

        // Switching selection clears the picker and must discard layer 1's draft.
        u.app.session.execute("select.set", &json!({"ids": [id2]})).unwrap();
        u.frame(vec![]);
        assert!(u.app.ui.picker.is_none());

        // Open layer 2's gradient and dismiss outside — layer 1's "00FF00" draft must NOT apply to layer 2.
        u.app.ui.picker = Some(t2);
        for _ in 0..3 {
            u.frame(vec![]);
        }
        click_at(&mut u, pos2(400.0, 400.0));
        u.frame(vec![]);
        let PaintKind::Gradient(g2) = &u.app.session.doc().unwrap().node(id2).unwrap().fills[0].kind else {
            panic!("expected gradient on layer 2");
        };
        assert_eq!(g2.stops[0].color.to_rgba8(), [0x11, 0x22, 0x33, 0xff], "stale draft leaked onto layer 2");

        // Now test canvas stop switch: edit stop 0 Hex on layer 1, flush before changing stop_id() to 1.
        u.app.session.execute("select.set", &json!({"ids": [id1]})).unwrap();
        u.app.ui.picker = Some(t1);
        for _ in 0..3 {
            u.frame(vec![]);
        }
        let hex0 = u.ctx.read_response(Id::unique(("cp_stop_hex", 0usize)).with("click")).expect("stop 0 Hex").rect.center();
        click_at(&mut u, hex0);
        u.frame(vec![egui::Event::Text("00FF00".into())]);
        flush_pending_stop_edits(&mut u.app, &u.ctx);
        u.ctx.data_mut(|d| d.insert_temp(stop_id(), 1usize));
        u.frame(vec![]);
        let PaintKind::Gradient(g1) = &u.app.session.doc().unwrap().node(id1).unwrap().fills[0].kind else {
            panic!("expected gradient on layer 1");
        };
        assert_eq!(g1.stops[0].color.to_rgba8(), [0x00, 0xff, 0x00, 0xff], "stop 0 edit should commit to stop 0");
        assert_eq!(g1.stops[1].color.to_rgba8(), [0x00, 0x00, 0xff, 0xff], "stop 1 must remain unchanged");
    }

    #[test]
    fn outside_dismissal_flushes_numeric_channel_image_adjustment_and_shared_parser() {
        use base64::Engine as _;

        // 1. Secondary stop RGB channel with relative "+10" flushed on outside press.
        let mut s = Session::new();
        let r = s.execute("shape.rectangle", &json!({"x": 100, "y": 100, "width": 80, "height": 80})).unwrap();
        let id = crate::present_tests::id(&r);
        s.execute("select.set", &json!({"ids": [id]})).unwrap();
        let grad = Gradient {
            kind: GradientKind::Linear,
            stops: vec![
                ColorStop { position: 0.0, color: Color::from_hex("#641414").unwrap() }, // R=100
                ColorStop { position: 1.0, color: Color::from_hex("#0000ff").unwrap() },
            ],
            ..Gradient::default_for(GradientKind::Linear, Color::from_hex("#641414").unwrap())
        };
        let mut u = Ui::new(s);
        let target = PickerTarget::Paint { fills: true, index: 0, ids: vec![id] };
        write(&mut u.app, &target, &Paint::gradient(grad), false);
        u.app.ui.picker = Some(target.clone());
        // Switch model to RGB (index 1).
        u.ctx.data_mut(|d| d.insert_temp(Id::unique("cp_model"), 1usize));
        for _ in 0..3 {
            u.frame(vec![]);
        }
        let sw0 = u.ctx.read_response(Id::unique(("cp_stop_swatch", 0usize))).expect("stop 0 swatch").rect.center();
        click_at(&mut u, sw0);
        for _ in 0..3 {
            u.frame(vec![]);
        }
        let r_field = u.ctx.read_response(Id::unique(("cp_f", "stop", 0usize, "r")).with("field")).expect("RGB R field").rect.center();
        click_at(&mut u, r_field);
        u.frame(vec![]);
        u.frame(vec![egui::Event::Text("+10".into())]);
        // Dismiss picker by clicking outside on the Design panel without deselecting the layer.
        let outside = pos2(u.screen.x - 20.0, u.screen.y - 20.0);
        click_at(&mut u, outside);
        u.frame(vec![]);
        assert!(u.app.ui.picker.is_none(), "outside press should dismiss the picker");
        let PaintKind::Gradient(g) = &u.app.session.doc().unwrap().node(id).unwrap().fills[0].kind else {
            panic!("expected gradient");
        };
        assert_eq!(g.stops[0].color.to_rgba8()[0], 110, "relative +10 RGB R edit should flush on outside dismissal");

        // 2. Unchanged stop position draft on a linked paint style preserves the style link on dismissal.
        let style_id = u.app.session.execute("style.create", &json!({"type": "paint", "name": "GradStyle", "from": id})).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();
        assert_eq!(u.app.session.doc().unwrap().node(id).unwrap().styles.fill.as_deref(), Some(style_id.as_str()));
        u.app.ui.picker = Some(target);
        for _ in 0..3 {
            u.frame(vec![]);
        }
        let pos0 = u.ctx.read_response(Id::unique(("cp_stop_pos", 0usize)).with("field")).expect("stop 0 pos").rect.center();
        click_at(&mut u, pos0);
        u.frame(vec![]);
        click_at(&mut u, outside);
        u.frame(vec![]);
        assert!(u.app.ui.picker.is_none(), "outside press should dismiss the picker");
        assert_eq!(
            u.app.session.doc().unwrap().node(id).unwrap().styles.fill.as_deref(),
            Some(style_id.as_str()),
            "unchanged numeric draft must not detach linked paint style on dismissal"
        );

        // 3. Image adjustment Exposure with decimal comma "2,5" flushed on outside press.
        let mut s_img = Session::new();
        let r_img = s_img.execute("shape.rectangle", &json!({"x": 100, "y": 100, "width": 80, "height": 80})).unwrap();
        let id_img = crate::present_tests::id(&r_img);
        s_img.execute("select.set", &json!({"ids": [id_img]})).unwrap();
        let img_buf = image::RgbaImage::from_pixel(4, 4, image::Rgba([200, 100, 50, 255]));
        let mut png_bytes = std::io::Cursor::new(Vec::new());
        img_buf.write_to(&mut png_bytes, image::ImageFormat::Png).unwrap();
        let data = base64::engine::general_purpose::STANDARD.encode(png_bytes.into_inner());
        s_img.execute("image.place", &json!({"data": data, "target": id_img, "mode": "fit"})).unwrap();
        let mut u_img = Ui::new(s_img);
        u_img.app.ui.picker = Some(PickerTarget::Paint { fills: true, index: 1, ids: vec![id_img] });
        for _ in 0..3 {
            u_img.frame(vec![]);
        }
        let exp_field = u_img.ctx.read_response(Id::unique(("cp_img_num", "Exposure")).with("field")).expect("Exposure field").rect.center();
        click_at(&mut u_img, exp_field);
        u_img.frame(vec![]);
        u_img.frame(vec![egui::Event::Text("2,5".into())]);
        let outside_img = pos2(u_img.screen.x - 20.0, u_img.screen.y - 20.0);
        click_at(&mut u_img, outside_img);
        u_img.frame(vec![]);
        assert!(u_img.app.ui.picker.is_none(), "outside press should dismiss the image picker");
        let PaintKind::Image(img) = &u_img.app.session.doc().unwrap().node(id_img).unwrap().fills[1].kind else {
            panic!("expected image fill");
        };
        assert!((img.filters.exposure - 0.25).abs() < 1e-4, "expected Exposure 0.25 from '2,5', got {}", img.filters.exposure);
    }

    #[test]
    fn scrub_release_at_last_live_value_finishes_interaction() {
        let mut s = Session::new();
        let r = s.execute("shape.rectangle", &json!({"x": 100, "y": 100, "width": 80, "height": 80})).unwrap();
        let id = crate::present_tests::id(&r);
        s.execute("select.set", &json!({"ids": [id]})).unwrap();
        let grad = Gradient {
            kind: GradientKind::Linear,
            stops: vec![
                ColorStop { position: 0.2, color: Color::from_hex("#ff0000").unwrap() },
                ColorStop { position: 1.0, color: Color::from_hex("#0000ff").unwrap() },
            ],
            ..Gradient::default_for(GradientKind::Linear, Color::from_hex("#ff0000").unwrap())
        };
        let mut u = Ui::new(s);
        let target = PickerTarget::Paint { fills: true, index: 0, ids: vec![id] };
        write(&mut u.app, &target, &Paint::gradient(grad), false);
        u.app.ui.picker = Some(target);
        for _ in 0..3 {
            u.frame(vec![]);
        }
        let pos_rect = u.ctx.read_response(Id::unique(("cp_stop_pos", 0usize)).with("field")).expect("stop 0 pos").rect;
        let start = pos_rect.center();
        let moved = pos2(start.x + 20.0, start.y);
        // Hold Alt, press, drag horizontally to scrub live, then release at the exact same position.
        u.frame_with(vec![egui::Event::PointerMoved(start)], egui::Modifiers::ALT);
        u.frame_with(
            vec![egui::Event::PointerButton { pos: start, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::ALT }],
            egui::Modifiers::ALT,
        );
        u.frame_with(vec![egui::Event::PointerMoved(moved)], egui::Modifiers::ALT);
        assert!(u.app.session.ds().unwrap().interaction.is_some(), "scrub drag should open an interaction");
        u.frame_with(
            vec![egui::Event::PointerButton { pos: moved, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::ALT }],
            egui::Modifiers::ALT,
        );
        u.frame(vec![]);
        assert!(u.app.session.ds().unwrap().interaction.is_none(), "releasing scrub at the last live value must finish the undo interaction");
    }

    #[test]
    fn image_picker_accesskit_slider_edits_update_filters_and_undo_history() {
        use base64::Engine as _;
        use egui::accesskit::{Action, ActionData, ActionRequest};

        let mut s = Session::new();
        let r = s.execute("shape.rectangle", &json!({"x": 100, "y": 100, "width": 80, "height": 80})).unwrap();
        let id = crate::present_tests::id(&r);
        s.execute("select.set", &json!({"ids": [id]})).unwrap();
        let img_buf = image::RgbaImage::from_pixel(4, 4, image::Rgba([200, 100, 50, 255]));
        let mut png_bytes = std::io::Cursor::new(Vec::new());
        img_buf.write_to(&mut png_bytes, image::ImageFormat::Png).unwrap();
        let data = base64::engine::general_purpose::STANDARD.encode(png_bytes.into_inner());
        s.execute("image.place", &json!({"data": data, "target": id, "mode": "fit"})).unwrap();

        let mut u = Ui::new(s);
        u.ctx.enable_accesskit();
        u.app.ui.picker = Some(PickerTarget::Paint { fills: true, index: 1, ids: vec![id] });
        let mut node_id = None;
        for _ in 0..3 {
            let out = u.frame_output(vec![]);
            if let Some(update) = out.platform_output.accesskit_update
                && let Some(nid) = update
                    .nodes
                    .iter()
                    .find_map(|(nid, n)| (n.role() == egui::accesskit::Role::Slider && n.label() == Some("Exposure")).then_some(*nid))
            {
                node_id = Some(nid);
            }
        }
        let node_id = node_id.expect("expected Exposure slider AccessKit node in image picker");

        let exposure = |u: &Ui| -> f32 {
            let PaintKind::Image(img) = &u.app.session.doc().unwrap().node(id).unwrap().fills[1].kind else {
                panic!("expected image fill");
            };
            img.filters.exposure
        };

        let send = |u: &mut Ui, reqs: Vec<ActionRequest>| {
            let events = reqs.into_iter().map(egui::Event::AccessKitActionRequest).collect();
            u.frame(events);
        };
        let req = |action: Action, data: Option<ActionData>| ActionRequest {
            action,
            target_tree: egui::accesskit::TreeId::ROOT,
            target_node: node_id,
            data,
        };

        assert!((exposure(&u) - 0.0).abs() < 1e-4);

        // SetValue(0.25)
        send(&mut u, vec![req(Action::SetValue, Some(ActionData::NumericValue(0.25)))]);
        assert!((exposure(&u) - 0.25).abs() < 1e-4, "SetValue 0.25 failed: {}", exposure(&u));

        // Increment (+0.01 -> 0.26)
        send(&mut u, vec![req(Action::Increment, None)]);
        assert!((exposure(&u) - 0.26).abs() < 1e-4, "Increment failed: {}", exposure(&u));

        // Decrement (-0.01 -> 0.25)
        send(&mut u, vec![req(Action::Decrement, None)]);
        assert!((exposure(&u) - 0.25).abs() < 1e-4, "Decrement failed: {}", exposure(&u));

        // Queued Increment + Decrement in one frame cancel out (stays 0.25)
        send(&mut u, vec![req(Action::Increment, None), req(Action::Decrement, None)]);
        assert!((exposure(&u) - 0.25).abs() < 1e-4, "Increment+Decrement should cancel: {}", exposure(&u));

        // Clamp to -1.0 and 1.0
        send(&mut u, vec![req(Action::SetValue, Some(ActionData::NumericValue(-2.5)))]);
        assert!((exposure(&u) - (-1.0)).abs() < 1e-4, "lower clamp failed: {}", exposure(&u));
        send(&mut u, vec![req(Action::SetValue, Some(ActionData::NumericValue(2.5)))]);
        assert!((exposure(&u) - 1.0).abs() < 1e-4, "upper clamp failed: {}", exposure(&u));

        // NaN is rejected (stays 1.0)
        send(&mut u, vec![req(Action::SetValue, Some(ActionData::NumericValue(f64::NAN)))]);
        assert!((exposure(&u) - 1.0).abs() < 1e-4, "NaN should be ignored: {}", exposure(&u));

        // Undo steps back cleanly through the discrete AccessKit edits.
        u.app.session.undo().unwrap();
        assert!((exposure(&u) - (-1.0)).abs() < 1e-4, "undo 1 should restore -1.0, got {}", exposure(&u));
        u.app.session.undo().unwrap();
        assert!((exposure(&u) - 0.25).abs() < 1e-4, "undo 2 should restore 0.25, got {}", exposure(&u));
        u.app.session.undo().unwrap();
        assert!((exposure(&u) - 0.26).abs() < 1e-4, "undo 3 should restore 0.26, got {}", exposure(&u));
        u.app.session.undo().unwrap();
        assert!((exposure(&u) - 0.25).abs() < 1e-4, "undo 4 should restore 0.25, got {}", exposure(&u));
        u.app.session.undo().unwrap();
        assert!((exposure(&u) - 0.0).abs() < 1e-4, "undo 5 should restore 0.0, got {}", exposure(&u));
    }

    #[test]
    fn main_stop_hex_draft_commits_before_add_stop_without_enter() {
        let mut s = Session::new();
        let r = s.execute("shape.rectangle", &json!({"x": 100, "y": 100, "width": 80, "height": 80})).unwrap();
        let id = crate::present_tests::id(&r);
        s.execute("select.set", &json!({"ids": [id]})).unwrap();
        let grad = Gradient {
            kind: GradientKind::Linear,
            stops: vec![
                ColorStop { position: 0.0, color: Color::from_hex("#ff0000").unwrap() },
                ColorStop { position: 1.0, color: Color::from_hex("#0000ff").unwrap() },
            ],
            ..Gradient::default_for(GradientKind::Linear, Color::from_hex("#ff0000").unwrap())
        };
        let mut u = Ui::new(s);
        let target = PickerTarget::Paint { fills: true, index: 0, ids: vec![id] };
        write(&mut u.app, &target, &Paint::gradient(grad), false);
        u.app.ui.picker = Some(target);
        for _ in 0..3 {
            u.frame(vec![]);
        }
        assert!(u.app.ui.stop_picker_popover.is_none(), "secondary stop popover should remain closed");

        // Type a new Hex into stop 0's main row without pressing Enter, then click Add stop.
        let hex0 = u.ctx.read_response(Id::unique(("cp_stop_hex", 0usize)).with("click")).expect("stop 0 hex field").rect.center();
        click_at(&mut u, hex0);
        u.frame(vec![]);
        u.frame(vec![egui::Event::Text("00ff00".into())]);
        let add = crate::panel_width_tests::control(&mut u, egui::accesskit::Role::Button, "Add stop").expect("Add stop button");
        click_at(&mut u, add);
        u.frame(vec![]);

        let PaintKind::Gradient(g) = &u.app.session.doc().unwrap().node(id).unwrap().fills[0].kind else {
            panic!("expected gradient");
        };
        assert_eq!(g.stops.len(), 3, "Add stop should insert a third stop");
        assert_eq!(g.stops[0].color.to_rgba8(), [0x00, 0xff, 0x00, 0xff], "stop 0 hex draft should commit before Add stop");
        let expected_mid = Gradient {
            kind: GradientKind::Linear,
            stops: vec![
                ColorStop { position: 0.0, color: Color::from_hex("#00ff00").unwrap() },
                ColorStop { position: 1.0, color: Color::from_hex("#0000ff").unwrap() },
            ],
            ..Gradient::default_for(GradientKind::Linear, Color::from_hex("#00ff00").unwrap())
        }
        .sample(0.5);
        assert_eq!(
            g.stops[2].color.to_rgba8(),
            expected_mid.to_rgba8(),
            "new midpoint stop should sample from the committed green stop, not the stale red stop"
        );
        let sel: Option<usize> = u.ctx.data(|d| d.get_temp(stop_id()));
        assert_eq!(sel, Some(2), "newly added stop should remain selected after Add stop");
    }

    #[test]
    fn clicking_opening_sidebar_swatch_preserves_pending_stop_hex_edit() {
        let mut s = Session::new();
        let r = s.execute("shape.rectangle", &json!({"x": 100, "y": 100, "width": 80, "height": 80})).unwrap();
        let id = crate::present_tests::id(&r);
        s.execute("select.set", &json!({"ids": [id]})).unwrap();
        let grad = Gradient {
            kind: GradientKind::Linear,
            stops: vec![
                ColorStop { position: 0.0, color: Color::from_hex("#ff0000").unwrap() },
                ColorStop { position: 1.0, color: Color::from_hex("#0000ff").unwrap() },
            ],
            ..Gradient::default_for(GradientKind::Linear, Color::from_hex("#ff0000").unwrap())
        };
        let mut u = Ui::new(s);
        let target = PickerTarget::Paint { fills: true, index: 0, ids: vec![id] };
        write(&mut u.app, &target, &Paint::gradient(grad), false);
        u.app.ui.picker = Some(target);
        for _ in 0..3 {
            u.frame(vec![]);
        }
        assert!(u.app.ui.stop_picker_popover.is_none(), "secondary stop popover should remain closed");
        let opening_swatch = u.app.ui.picker_button.expect("opening sidebar fill swatch rect").center();

        let hex0 = u.ctx.read_response(Id::unique(("cp_stop_hex", 0usize)).with("click")).expect("stop 0 hex field").rect.center();
        click_at(&mut u, hex0);
        u.frame(vec![]);
        u.frame(vec![egui::Event::Text("00ff00".into())]);

        // Click the same sidebar swatch that opened the picker to close it.
        click_at(&mut u, opening_swatch);
        u.frame(vec![]);

        assert!(u.app.ui.picker.is_none(), "clicking the opening swatch should close the picker");
        let PaintKind::Gradient(g) = &u.app.session.doc().unwrap().node(id).unwrap().fills[0].kind else {
            panic!("expected gradient");
        };
        assert_eq!(
            g.stops[0].color.to_rgba8(),
            [0x00, 0xff, 0x00, 0xff],
            "pending stop hex edit should be preserved when closing via opening swatch"
        );
    }

    #[test]
    fn clicking_opening_sidebar_swatch_preserves_pending_image_exposure_edit() {
        use base64::Engine as _;

        let mut s = Session::new();
        let r = s.execute("shape.rectangle", &json!({"x": 100, "y": 100, "width": 80, "height": 80})).unwrap();
        let id = crate::present_tests::id(&r);
        s.execute("select.set", &json!({"ids": [id]})).unwrap();
        let img_buf = image::RgbaImage::from_pixel(4, 4, image::Rgba([200, 100, 50, 255]));
        let mut png_bytes = std::io::Cursor::new(Vec::new());
        img_buf.write_to(&mut png_bytes, image::ImageFormat::Png).unwrap();
        let data = base64::engine::general_purpose::STANDARD.encode(png_bytes.into_inner());
        s.execute("image.place", &json!({"data": data, "target": id, "mode": "fit"})).unwrap();

        let mut u = Ui::new(s);
        u.app.ui.picker = Some(PickerTarget::Paint { fills: true, index: 1, ids: vec![id] });
        for _ in 0..3 {
            u.frame(vec![]);
        }
        let opening_swatch = u.app.ui.picker_button.expect("opening sidebar image swatch rect").center();

        let exp_field = u.ctx.read_response(Id::unique(("cp_img_num", "Exposure")).with("field")).expect("Exposure field").rect.center();
        click_at(&mut u, exp_field);
        u.frame(vec![]);
        u.frame(vec![egui::Event::Text("2.5".into())]);

        // Click the same sidebar swatch that opened the picker to close it.
        click_at(&mut u, opening_swatch);
        u.frame(vec![]);

        assert!(u.app.ui.picker.is_none(), "clicking the opening swatch should close the picker");
        let PaintKind::Image(img) = &u.app.session.doc().unwrap().node(id).unwrap().fills[1].kind else {
            panic!("expected image fill");
        };
        assert!(
            (img.filters.exposure - 0.25).abs() < 1e-4,
            "pending image Exposure edit should be preserved when closing via opening swatch, got {}",
            img.filters.exposure
        );
    }

    #[test]
    fn removing_earlier_stop_commits_pending_popover_hex_draft_of_surviving_stop() {
        let mut s = Session::new();
        let r = s.execute("shape.rectangle", &json!({"x": 100, "y": 100, "width": 80, "height": 80})).unwrap();
        let id = crate::present_tests::id(&r);
        s.execute("select.set", &json!({"ids": [id]})).unwrap();
        let grad = Gradient {
            kind: GradientKind::Linear,
            stops: vec![
                ColorStop { position: 0.0, color: Color::from_hex("#ff0000").unwrap() },
                ColorStop { position: 0.5, color: Color::from_hex("#888888").unwrap() },
                ColorStop { position: 1.0, color: Color::from_hex("#0000ff").unwrap() },
            ],
            ..Gradient::default_for(GradientKind::Linear, Color::from_hex("#ff0000").unwrap())
        };
        let mut u = Ui::new(s);
        let target = PickerTarget::Paint { fills: true, index: 0, ids: vec![id] };
        write(&mut u.app, &target, &Paint::gradient(grad), false);
        u.app.ui.picker = Some(target);
        for _ in 0..3 {
            u.frame(vec![]);
        }

        // Open stop 3's (index 2) color popover and type a new Hex without pressing Enter.
        let sw2 = u.ctx.read_response(Id::unique(("cp_stop_swatch", 2usize))).expect("stop 3 swatch").rect.center();
        click_at(&mut u, sw2);
        for _ in 0..3 {
            u.frame(vec![]);
        }
        let hex2 = u.ctx.read_response(Id::unique(("cp_hex", "stop", 2usize)).with("click")).expect("stop 3 popover hex").rect.center();
        click_at(&mut u, hex2);
        u.frame(vec![]);
        u.frame(vec![egui::Event::Text("00ff00".into())]);

        // Remove stop 1 in the main picker while stop 3's popover still holds the pending draft.
        let rm1 = crate::panel_width_tests::control(&mut u, egui::accesskit::Role::Button, "Remove stop 1").expect("Remove stop 1 button");
        click_at(&mut u, rm1);
        u.frame(vec![]);

        let PaintKind::Gradient(g) = &u.app.session.doc().unwrap().node(id).unwrap().fills[0].kind else {
            panic!("expected gradient");
        };
        assert_eq!(g.stops.len(), 2, "removing stop 1 should leave 2 stops");
        assert_eq!(
            g.stops[1].color.to_rgba8(),
            [0x00, 0xff, 0x00, 0xff],
            "surviving last stop should retain its pending popover Hex edit after removing stop 1"
        );
    }

    #[test]
    fn clicking_opening_sidebar_swatch_preserves_pending_solid_hex_edit() {
        let mut s = Session::new();
        let r = s.execute("shape.rectangle", &json!({"x": 100, "y": 100, "width": 80, "height": 80})).unwrap();
        let id = crate::present_tests::id(&r);
        s.execute("select.set", &json!({"ids": [id]})).unwrap();
        let mut u = Ui::new(s);
        let target = PickerTarget::Paint { fills: true, index: 0, ids: vec![id] };
        let mut solid = Paint::solid(Color::from_hex("#ff0000").unwrap());
        solid.opacity = 0.5;
        write(&mut u.app, &target, &solid, false);
        u.app.ui.picker = Some(target);
        for _ in 0..3 {
            u.frame(vec![]);
        }
        let opening_swatch = u.app.ui.picker_button.expect("opening sidebar solid swatch rect").center();

        let hex = u.ctx.read_response(Id::unique("cp_hex").with("click")).expect("solid Hex field").rect.center();
        click_at(&mut u, hex);
        u.frame(vec![]);
        u.frame(vec![egui::Event::Text("00ff00".into())]);

        // Click the same sidebar swatch that opened the picker to close it.
        click_at(&mut u, opening_swatch);
        u.frame(vec![]);

        assert!(u.app.ui.picker.is_none(), "clicking the opening swatch should close the picker");
        let fill = &u.app.session.doc().unwrap().node(id).unwrap().fills[0];
        let PaintKind::Solid { color } = &fill.kind else {
            panic!("expected solid fill");
        };
        assert_eq!(color.to_rgba8(), [0x00, 0xff, 0x00, 0xff], "pending solid hex edit should be preserved");
        assert!((fill.opacity - 0.5).abs() < 1e-4, "solid paint opacity should be preserved, got {}", fill.opacity);
    }

    #[test]
    fn switching_solid_to_gradient_commits_pending_hex_draft() {
        let mut s = Session::new();
        let r = s.execute("shape.rectangle", &json!({"x": 100, "y": 100, "width": 80, "height": 80})).unwrap();
        let id = crate::present_tests::id(&r);
        s.execute("select.set", &json!({"ids": [id]})).unwrap();
        let mut u = Ui::new(s);
        let target = PickerTarget::Paint { fills: true, index: 0, ids: vec![id] };
        write(&mut u.app, &target, &Paint::solid(Color::from_hex("#ff0000").unwrap()), false);
        u.app.ui.picker = Some(target);
        for _ in 0..3 {
            u.frame(vec![]);
        }

        let hex = u.ctx.read_response(Id::unique("cp_hex").with("click")).expect("solid Hex field").rect.center();
        click_at(&mut u, hex);
        u.frame(vec![]);
        u.frame(vec![egui::Event::Text("00ff00".into())]);

        let grad_tab = crate::panel_width_tests::control(&mut u, egui::accesskit::Role::Button, "Gradient").expect("Gradient tab");
        click_at(&mut u, grad_tab);
        u.frame(vec![]);

        let PaintKind::Gradient(g) = &u.app.session.doc().unwrap().node(id).unwrap().fills[0].kind else {
            panic!("expected gradient fill after clicking Gradient tab");
        };
        assert_eq!(
            g.stops[0].color.to_rgba8(),
            [0x00, 0xff, 0x00, 0xff],
            "switching Solid to Gradient should commit pending Hex draft before sampling base color"
        );
    }

    #[test]
    fn flipping_gradient_commits_pending_stop_position_draft() {
        let mut s = Session::new();
        let r = s.execute("shape.rectangle", &json!({"x": 100, "y": 100, "width": 80, "height": 80})).unwrap();
        let id = crate::present_tests::id(&r);
        s.execute("select.set", &json!({"ids": [id]})).unwrap();
        let grad = Gradient {
            kind: GradientKind::Linear,
            stops: vec![
                ColorStop { position: 0.0, color: Color::from_hex("#ff0000").unwrap() },
                ColorStop { position: 1.0, color: Color::from_hex("#0000ff").unwrap() },
            ],
            ..Gradient::default_for(GradientKind::Linear, Color::from_hex("#ff0000").unwrap())
        };
        let mut u = Ui::new(s);
        let target = PickerTarget::Paint { fills: true, index: 0, ids: vec![id] };
        write(&mut u.app, &target, &Paint::gradient(grad), false);
        u.app.ui.picker = Some(target);
        for _ in 0..3 {
            u.frame(vec![]);
        }

        let pos0 = u.ctx.read_response(Id::unique(("cp_stop_pos", 0usize)).with("field")).expect("stop 0 position field").rect.center();
        click_at(&mut u, pos0);
        u.frame(vec![]);
        u.frame(vec![egui::Event::Text("25".into())]);

        let flip = crate::panel_width_tests::control(&mut u, egui::accesskit::Role::Button, "Flip gradient").expect("Flip gradient button");
        click_at(&mut u, flip);
        u.frame(vec![]);

        let PaintKind::Gradient(g) = &u.app.session.doc().unwrap().node(id).unwrap().fills[0].kind else {
            panic!("expected gradient fill");
        };
        assert!(
            (g.stops[0].position - 0.75).abs() < 1e-4,
            "flipping gradient should commit pending stop position 25% and flip it to 75%, got {}",
            g.stops[0].position
        );
    }

    #[test]
    fn outside_dismissal_preserves_pending_solid_hex_draft() {
        let mut s = Session::new();
        let r = s.execute("shape.rectangle", &json!({"x": 100, "y": 100, "width": 80, "height": 80})).unwrap();
        let id = crate::present_tests::id(&r);
        s.execute("select.set", &json!({"ids": [id]})).unwrap();
        let mut u = Ui::new(s);
        let target = PickerTarget::Paint { fills: true, index: 0, ids: vec![id] };
        let mut paint = Paint::solid(Color::from_hex("#ff0000").unwrap());
        paint.opacity = 0.75;
        write(&mut u.app, &target, &paint, false);
        u.app.ui.picker = Some(target);
        for _ in 0..3 {
            u.frame(vec![]);
        }

        let hex = u.ctx.read_response(Id::unique("cp_hex").with("click")).expect("solid Hex field").rect.center();
        click_at(&mut u, hex);
        u.frame(vec![]);
        u.frame(vec![egui::Event::Text("00ff00".into())]);

        // Press blank sidebar space outside the picker popover to dismiss without pressing Enter.
        let outside = pos2(u.screen.x - 20.0, u.screen.y - 20.0);
        click_at(&mut u, outside);
        u.frame(vec![]);

        assert!(u.app.ui.picker.is_none(), "clicking outside should close the picker");
        let fill = &u.app.session.doc().unwrap().node(id).unwrap().fills[0];
        let PaintKind::Solid { color } = &fill.kind else {
            panic!("expected solid fill");
        };
        assert_eq!(color.to_rgba8(), [0x00, 0xff, 0x00, 0xff], "outside dismissal should preserve pending solid Hex draft");
        assert!((fill.opacity - 0.75).abs() < 1e-4, "solid opacity should be preserved, got {}", fill.opacity);
    }

    #[test]
    fn switching_gradient_to_solid_commits_pending_stop_hex_draft() {
        let mut s = Session::new();
        let r = s.execute("shape.rectangle", &json!({"x": 100, "y": 100, "width": 80, "height": 80})).unwrap();
        let id = crate::present_tests::id(&r);
        s.execute("select.set", &json!({"ids": [id]})).unwrap();
        let grad = Gradient {
            kind: GradientKind::Linear,
            stops: vec![
                ColorStop { position: 0.0, color: Color::from_hex("#ff0000").unwrap() },
                ColorStop { position: 1.0, color: Color::from_hex("#0000ff").unwrap() },
            ],
            ..Gradient::default_for(GradientKind::Linear, Color::from_hex("#ff0000").unwrap())
        };
        let mut u = Ui::new(s);
        let target = PickerTarget::Paint { fills: true, index: 0, ids: vec![id] };
        write(&mut u.app, &target, &Paint::gradient(grad), false);
        u.app.ui.picker = Some(target);
        for _ in 0..3 {
            u.frame(vec![]);
        }

        let hex0 = u.ctx.read_response(Id::unique(("cp_stop_hex", 0usize)).with("click")).expect("stop 0 Hex field").rect.center();
        click_at(&mut u, hex0);
        u.frame(vec![]);
        u.frame(vec![egui::Event::Text("00ff00".into())]);

        let solid_tab = crate::panel_width_tests::control(&mut u, egui::accesskit::Role::Button, "Solid").expect("Solid tab");
        click_at(&mut u, solid_tab);
        u.frame(vec![]);

        let PaintKind::Solid { color } = &u.app.session.doc().unwrap().node(id).unwrap().fills[0].kind else {
            panic!("expected solid fill after clicking Solid tab");
        };
        assert_eq!(
            color.to_rgba8(),
            [0x00, 0xff, 0x00, 0xff],
            "switching Gradient to Solid should commit pending stop 0 Hex draft before converting"
        );
    }

    #[test]
    fn add_stop_uses_edited_stop_for_midpoint_selection() {
        let mut s = Session::new();
        let r = s.execute("shape.rectangle", &json!({"x": 100, "y": 100, "width": 80, "height": 80})).unwrap();
        let id = crate::present_tests::id(&r);
        s.execute("select.set", &json!({"ids": [id]})).unwrap();
        let grad = Gradient {
            kind: GradientKind::Linear,
            stops: vec![
                ColorStop { position: 0.0, color: Color::from_hex("#ff0000").unwrap() },
                ColorStop { position: 0.5, color: Color::from_hex("#00ff00").unwrap() },
                ColorStop { position: 1.0, color: Color::from_hex("#0000ff").unwrap() },
            ],
            ..Gradient::default_for(GradientKind::Linear, Color::from_hex("#ff0000").unwrap())
        };
        let mut u = Ui::new(s);
        let target = PickerTarget::Paint { fills: true, index: 0, ids: vec![id] };
        write(&mut u.app, &target, &Paint::gradient(grad), false);
        u.app.ui.picker = Some(target);
        for _ in 0..3 {
            u.frame(vec![]);
        }

        // Stop 0 is selected initially. Edit stop 1's Hex and immediately click Add stop.
        let hex1 = u.ctx.read_response(Id::unique(("cp_stop_hex", 1usize)).with("click")).expect("stop 1 Hex field").rect.center();
        click_at(&mut u, hex1);
        u.frame(vec![]);
        u.frame(vec![egui::Event::Text("ffff00".into())]);

        let add_btn = crate::panel_width_tests::control(&mut u, egui::accesskit::Role::Button, "Add stop").expect("Add stop button");
        click_at(&mut u, add_btn);
        u.frame(vec![]);

        let PaintKind::Gradient(g) = &u.app.session.doc().unwrap().node(id).unwrap().fills[0].kind else {
            panic!("expected gradient fill");
        };
        assert_eq!(g.stops.len(), 4, "Add stop should append a fourth stop");
        assert_eq!(g.stops[1].color.to_rgba8(), [0xff, 0xff, 0x00, 0xff], "edited middle stop Hex should be committed");
        assert!(
            (g.stops[3].position - 0.75).abs() < 1e-4,
            "Add stop should choose midpoint between edited middle stop (50%) and 100% (75%), got {}",
            g.stops[3].position
        );
    }
}

#[cfg(test)]
#[path = "colorpicker_image_tests.rs"]
mod image_tests;

#[cfg(test)]
#[path = "colorpicker_retarget_tests.rs"]
mod retarget_tests;

#[cfg(test)]
#[path = "colorpicker_grid_tests.rs"]
mod grid_tests;
