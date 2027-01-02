//! Component, component-property and instance sections of the Design panel.
//!
//! - An instance: its main component (swap to a local component or one from an enabled library
//!   by searching its name, even before its first use), variant dropdowns, property values,
//!   the selected layer's overrides, and Reset / Detach / Go to main / Push changes.
//! - A component or component set: its properties (add, rename, default, delete), Add variant
//!   (a lone main component becomes a set) and, for a set, a row per variant property whose Edit
//!   property window sets its default and renames and adds its values; a slot's window sets its
//!   preferred components and its settings (item limits, preferred only, empty outline, filling).
//! - Several main components: Combine as variants.
//! - A layer inside a component: bind its visibility / text / instance to a property, or make a
//!   frame a slot.
//! - A slot inside an instance (and an instance's slot properties): fill it with components
//!   (preferred ones first, then local ones and those of enabled libraries), select it, reset it
//!   to the main's default content.

use crate::controls::EditorUi as _;
use egui::{Id, Sense, Ui, vec2};
use figcraft_doc::{Document, Node, NodeId, NodeKind, PropDef, SlotSettings, VariableType};
use figcraft_engine::cmd::component::{can_add_variant, can_combine_variants};
use figcraft_engine::components::{
    PROP_BINDING, default_variant, inside_instance, instance_prop_list, malformed_variants, owning_component, owning_instance, prop_list, slot_def,
    slot_edited, slots_of, variant_conflicts, variant_name, variant_options, variant_props, variant_set, variants_with,
};
use figcraft_engine::library;
use serde_json::{Value, json};

use crate::FigApp;
use crate::i18n::{tr, tr_noop, trf, trn};
use crate::icons::{self, Icon};
use crate::list_drag::ListDrag;
use crate::right::{menu_item, menu_popup, row, row_rect};
use crate::theme::{COMPONENT, Tokens, semibold};
use crate::widgets::{self, FieldEdit};

/// Entry point (called from the Design panel header for every selection).
pub fn instance_section(app: &mut FigApp, ui: &mut Ui, doc: &Document, sel: &[NodeId]) {
    let [id] = sel else {
        combine_ui(app, ui, doc, sel);
        instances_ui(app, ui, doc, sel);
        return;
    };
    let Some(n) = doc.node(*id) else { return };
    match &n.kind {
        NodeKind::Frame if figcraft_engine::library_relink::can_replace_missing(doc, n.id) => {
            widgets::separator(ui);
            let comps = local_components(app, ui, doc);
            row(ui, 32.0, |ui| {
                let w = ui.available_width();
                let label = tr("Choose replacement component");
                let resp = widgets::dropdown(ui, label, w, Some(Icon::Instance));
                crate::a11y::combo(&resp, label, tr("Missing component"), crate::a11y::menu_open(&resp));
                let groups = || swap_groups(app, doc, &comps);
                if let Some(target) = component_menu(ui, &resp, w.max(200.0), groups, |_| false) {
                    let (command, params) = swap_command(n.id, target);
                    app.run(command, params);
                }
            });
        }
        NodeKind::Instance { .. } => instance_ui(app, ui, doc, n),
        NodeKind::ComponentSet { description } => {
            properties_ui(app, ui, doc, n.id);
            description_ui(app, ui, n.id, description, n.docs_url());
        }
        NodeKind::Component { description, .. } => {
            match variant_set(doc, n.id) {
                Some(set) => current_variant_ui(app, ui, doc, n, set),
                None => properties_ui(app, ui, doc, n.id),
            }
            description_ui(app, ui, n.id, description, n.docs_url());
        }
        _ => {}
    }
    if owning_instance(doc, n.id).is_some()
        && let Some((name, preferred, settings)) = slot_def(doc, n.id)
    {
        slot_section(app, ui, doc, n.id, name, preferred, settings.preferred_only);
    }
    if !matches!(n.kind, NodeKind::Instance { .. }) && n.source.is_some() && owning_instance(doc, n.id).is_some() {
        overrides_ui(app, ui, n);
    }
    if !matches!(n.kind, NodeKind::Component { .. } | NodeKind::ComponentSet { .. })
        && !inside_instance(doc, n.id)
        && owning_component(doc, n.id).is_some()
    {
        bind_ui(app, ui, doc, n);
    }
}

/// Two or more main components selected: a button combines them into a component set.
fn combine_ui(app: &mut FigApp, ui: &mut Ui, doc: &Document, sel: &[NodeId]) {
    if !can_combine_variants(doc, sel) {
        return;
    }
    row(ui, 32.0, |ui| {
        let label = crate::i18n::command("component.combineVariants", "Combine as variants");
        if widgets::dropdown(ui, &label, 160.0, Some(Icon::ComponentSet)).clicked() {
            app.run("component.combineVariants", json!({"ids": sel}));
        }
    });
}

/// A component's description: a multi-line field, saved when it loses focus; and its documentation
/// link, which the engine refuses unless it is a web link.
fn description_ui(app: &mut FigApp, ui: &mut Ui, id: NodeId, description: &str, docs_url: &str) {
    widgets::section_separator(ui);
    widgets::sublabels(ui, tr("Description"), None);
    if let Some(new) = widgets::multiline_field(ui, Id::unique(("comp_desc", id)), description, tr("Describe how and when to use this component"), 3)
    {
        app.run("node.set", json!({"id": id, "props": {"description": new.chars().take(10_000).collect::<String>()}}));
    }
    ui.add_space(4.0);
    widgets::sublabels(ui, tr("Documentation link"), None);
    row(ui, 32.0, |ui| {
        let w = (ui.available_width() - widgets::PAD_RIGHT).max(60.0);
        if let Some(new) = widgets::text_field_named(ui, Id::unique(("comp_docs_url", id)), docs_url, w, tr("Documentation link")) {
            app.run("node.set", json!({"id": id, "props": {"docsUrl": new}}));
        }
    });
    docs_link(app, ui, docs_url);
}

/// Opens a component's documentation link in the browser, through the platform's opener. It
/// comes from the file (or a library), so it opens only when it passes the same check that
/// setting one does.
pub(crate) fn open_docs(app: &mut FigApp, url: &str) {
    if let Ok(url) = figcraft_engine::doc_urls::check_docs_url(url) {
        app.services.open_url(&url);
    }
}

/// A component's documentation link as a row that opens it; nothing when it has none.
pub(crate) fn docs_link(app: &mut FigApp, ui: &mut Ui, url: &str) {
    if url.is_empty() {
        return;
    }
    let t = Tokens::get(ui.ctx());
    row(ui, 24.0, |ui| {
        let (ir, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
        icons::paint(ui.painter(), ir, Icon::Link, t.icon_secondary);
        let label = tr("View documentation");
        let resp = ui.caption_with_sense(egui::RichText::new(label).font(crate::theme::regular(11.0)).color(t.accent_text), Sense::click());
        crate::a11y::link(&resp, label);
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if resp.on_hover_text(url).clicked() {
            open_docs(app, url);
        }
    });
}

/// Read-only documentation for the instance panel and Inspect.
pub(crate) fn localized_component_docs(doc: &Document, id: NodeId) -> (String, String) {
    use figcraft_engine::components::{NoteSource, component_docs_with_labels};
    component_docs_with_labels(doc, id, |source, name, note| {
        let args: &[(&str, &dyn std::fmt::Display)] = &[("name", &name), ("note", &note)];
        match source {
            NoteSource::Set => trf("Set {name}: {note}", args),
            NoteSource::Variant => trf("Variant {name}: {note}", args),
        }
    })
}

/// A component's description and documentation link (from
/// [`figcraft_engine::components::component_docs`]), read-only.
pub(crate) fn docs_ui(app: &mut FigApp, ui: &mut Ui, description: &str, url: &str) {
    if !description.is_empty() {
        let t = Tokens::get(ui.ctx());
        ui.horizontal(|ui| {
            ui.add_space(crate::widgets::PAD);
            ui.add(crate::controls::Caption::new(egui::RichText::new(description).font(crate::theme::regular(11.0)).color(t.text_secondary)).wrap());
        });
    }
    docs_link(app, ui, url);
    ui.add_space(4.0);
}

/// Local components (and component sets, not their variants), for swap menus: (id, label), page
/// by page. Listed once per document revision (a file with thousands of layers isn't walked every
/// frame).
pub(crate) fn local_components(app: &FigApp, ui: &Ui, doc: &Document) -> std::sync::Arc<Vec<(NodeId, String)>> {
    type Cached = ((u64, u64), std::sync::Arc<Vec<(NodeId, String)>>);
    let key = app.session.ds().map(|d| (d.uid, d.revision)).unwrap_or_default();
    let id = Id::unique("component_panel_local_components");
    if let Some((k, list)) = ui.data(|d| d.get_temp::<Cached>(id))
        && k == key
    {
        return list;
    }
    let list = std::sync::Arc::new(list_components(doc));
    ui.data_mut(|d| d.insert_temp::<Cached>(id, (key, list.clone())));
    list
}

fn list_components(doc: &Document) -> Vec<(NodeId, String)> {
    let mut out: Vec<(NodeId, String)> = Vec::new();
    for page in &doc.pages {
        for d in doc.subtree(*page) {
            let Some(n) = doc.node(d) else { continue };
            let is = match n.kind {
                NodeKind::Component { .. } => variant_set(doc, d).is_none(),
                NodeKind::ComponentSet { .. } => true,
                _ => false,
            };
            if is && !inside_instance(doc, d) {
                out.push((d, n.name.clone()));
            }
        }
    }
    out
}

/// A section header band aligned with [`widgets::section_header`] while preserving the
/// accessibility heading role; returns its rect so callers can place custom trailing buttons.
fn section_header_band(ui: &mut Ui, title: &str) -> egui::Rect {
    let t = Tokens::get(ui.ctx());
    let rtl = widgets::rtl(ui);
    let w = ui.available_width();
    let (rect, header) = ui.allocate_exact_size(vec2(w, widgets::SECTION_HEADER_H), Sense::hover());
    crate::a11y::heading(&header, title);
    ui.painter().text(
        egui::pos2(widgets::flip_x(rtl, rect, rect.min.x + widgets::PAD), rect.center().y - 0.5),
        if rtl { egui::Align2::RIGHT_CENTER } else { egui::Align2::LEFT_CENTER },
        title,
        semibold(11.0),
        t.text,
    );
    widgets::mark_section_header(ui, rect.max.y);
    rect
}

/// Place a `24×24` icon button inside a [`section_header_band`] at right-aligned `slot`
/// (`0` = rightmost, `1` = next to the left, …).
fn header_icon_button(ui: &mut Ui, rect: egui::Rect, slot: usize, salt: &str, icon: Icon, tip: impl AsRef<str>) -> egui::Response {
    use crate::a11y::Tip as _;
    let t = Tokens::get(ui.ctx());
    let rtl = widgets::rtl(ui);
    let x = rect.max.x - widgets::PAD_RIGHT - 24.0 - slot as f32 * 28.0;
    let r = widgets::flip_rect(rtl, rect, egui::Rect::from_min_size(egui::pos2(x, rect.center().y - 12.0), vec2(24.0, 24.0)));
    let resp = ui.interact(r, ui.scope_id().with(("hdr_btn", salt, slot)), Sense::click()).tip(tip);
    if resp.hovered() {
        ui.painter().rect_filled(r, egui::CornerRadius::same(5), t.hover);
    }
    icons::paint(ui.painter(), widgets::icon_glyph_rect(r), icon, t.icon);
    resp
}

/// A section header row with a title and a "+" button; returns the button response.
fn header_with_plus(ui: &mut Ui, title: &str, tip: &str) -> egui::Response {
    let rect = section_header_band(ui, title);
    header_icon_button(ui, rect, 0, title, Icon::Plus, tip)
}

fn type_icon(d: &PropDef) -> Icon {
    match d {
        PropDef::Boolean { .. } => Icon::Eye,
        PropDef::Text { .. } => Icon::Text,
        PropDef::InstanceSwap { .. } => Icon::Instance,
        PropDef::Variant { .. } => Icon::ComponentSet,
        PropDef::Slot { .. } => Icon::Slot,
    }
}

/// A selected slot inside an instance: its fill menu.
fn slot_section(app: &mut FigApp, ui: &mut Ui, doc: &Document, slot: NodeId, name: &str, preferred: &[NodeId], only_preferred: bool) {
    let comps = local_components(app, ui, doc);
    widgets::section_separator(ui);
    section_header_band(ui, tr("Slot"));
    row(ui, 32.0, |ui| {
        prop_label(ui, name, Icon::Slot);
        let w = ui.available_width().max(60.0);
        slot_fill(app, ui, doc, slot, preferred, &comps, only_preferred, w);
    });
}

/// The fill menu of slot `slot` inside an instance: its preferred components first, then (unless
/// it takes `only_preferred` ones) every local component of `comps` and the published components
/// of enabled libraries, under a search field as in the swap menus; then, in place while those
/// scroll, select the slot, clear it and reset it to the main's default content.
fn slot_fill(
    app: &mut FigApp,
    ui: &mut Ui,
    doc: &Document,
    slot: NodeId,
    preferred: &[NodeId],
    comps: &[(NodeId, String)],
    only_preferred: bool,
    w: f32,
) {
    let edited = slot_edited(doc, slot);
    let count = doc.node(slot).map_or(0, |n| n.children.len());
    let label = match (edited, count) {
        (_, 0) => tr("Empty").to_string(),
        (false, _) => tr("Default content").to_string(),
        (true, k) => trn("{n} layers", k, &[]),
    };
    let resp = widgets::dropdown(ui, &label, w, Some(Icon::Slot)).on_hover_text(tr("Add content to this slot"));
    let groups = || {
        let local = |c: NodeId, n| (SwapTarget::Local(c), n);
        let preferred = preferred.iter().filter_map(|c| doc.node(*c).map(|n| local(*c, n.name.as_str()))).collect();
        let mut groups: CompGroups<SwapTarget> = vec![(Some(tr("Preferred")), preferred)];
        if !only_preferred {
            // Never a component the slot is part of.
            let all = comps.iter().filter(|(c, _)| !doc.is_ancestor(*c, slot)).map(|(c, n)| local(*c, n.as_str())).collect();
            groups.push((Some(tr("All components")), all));
            groups.extend(library_groups(app, doc));
        }
        groups
    };
    let mut cmd = None;
    let footer = |ui: &mut Ui| {
        if menu_item(ui, tr("Select slot"), "") {
            cmd = Some(("select.set", json!({"ids": [slot.0]})));
            ui.close();
        }
        if count > 0 && menu_item(ui, tr("Clear slot"), "") {
            cmd = Some(("instance.clearSlot", json!({"id": slot.0})));
            ui.close();
        }
        if edited && menu_item(ui, tr("Reset slot"), "") {
            cmd = Some(("instance.resetSlot", json!({"id": slot.0})));
            ui.close();
        }
    };
    match component_menu_with(ui, &resp, w.max(200.0), groups, |_| false, false, Some(footer)) {
        Some(SwapTarget::Local(c)) => {
            app.run("instance.slotInsert", json!({"id": slot, "component": c.0}));
        }
        Some(SwapTarget::Library(lib, key)) => {
            let params = with_library_component(tr("Add content to this slot"), lib, key, "instance.slotInsert", json!({"id": slot}));
            app.run("command.batch", params);
        }
        None => {}
    }
    if let Some((name, params)) = cmd {
        app.run(name, params);
    }
}

/// The indent of a variant property's values line (under its name).
const INDENT: f32 = 22.0;
/// The + and − buttons.
const BUTTON: f32 = 22.0;
/// A variant property's name field at most (its buttons take the rest of the row).
const NAME_W: f32 = 150.0;
/// The Edit property window, and the most its list of values takes before it scrolls.
const EDIT_W: f32 = 240.0;
const VALUES_H: f32 = 320.0;
/// A shared property's default (a text field, a dropdown; a checkbox takes less).
const SHARED_W: f32 = 64.0;

/// A property row's name field: `max` wide, less when the panel is narrow so that the type icon,
/// `default_w` of default and the − button after it stay in view.
fn name_width(ui: &Ui, default_w: f32, max: f32) -> f32 {
    (ui.available_width() - default_w - BUTTON - 2.0 * widgets::GUTTER).clamp(48.0, max)
}

/// One variant of a set selected: a Current variant section, a dropdown of each variant property
/// set to this variant's value; choosing another renames this variant only, so nothing moves
/// (#2349), then the set's other properties at their defaults (#3020). The set's properties are
/// edited on the set, which the section's button selects (#2346).
fn current_variant_ui(app: &mut FigApp, ui: &mut Ui, doc: &Document, variant: &Node, set: NodeId) {
    let t = Tokens::get(ui.ctx());
    widgets::section_separator(ui);
    if widgets::section_header(ui, tr("Current variant"), &[(Icon::ComponentSet, tr("Select component set"))], false) == Some(0) {
        app.run("select.set", json!({"ids": [set]}));
    }
    let pairs = variant_props(&variant.name);
    let options = variant_options(doc, set);
    let order: Vec<String> = options.iter().map(|(k, _)| k.clone()).collect();
    // A variant just added beside another types its first value in a field (Enter or a click
    // elsewhere renames it, Escape keeps the name it was given).
    let editing = app.ui.variant_value_edit.filter(|(id, _)| *id == variant.id).map(|(_, focused)| focused);
    for (i, (k, vals)) in options.iter().enumerate() {
        let cur = pairs.get(k).cloned().unwrap_or_default();
        row(ui, 32.0, |ui| {
            prop_label(ui, k, Icon::ComponentSet);
            let w = ui.available_width().max(60.0);
            if i == 0
                && let Some(focused) = editing
            {
                let (rect, _) = ui.allocate_exact_size(vec2(w, widgets::FIELD_H), Sense::hover());
                let id = Id::unique(("variant_value_edit", variant.id));
                let (done, open) = widgets::rename_field(ui, id, &cur, rect, crate::theme::regular(11.0), !focused);
                app.ui.variant_value_edit = open.then_some((variant.id, true));
                if let Some(value) = done.as_deref().map(str::trim).filter(|v| !v.contains([',', '=']) && *v != cur) {
                    let mut pairs = pairs.clone();
                    pairs.insert(k.clone(), value.to_string());
                    app.run("node.set", json!({"ids": [variant.id], "props": {"name": variant_name(&pairs, &order)}}));
                }
                return;
            }
            let resp = widgets::dropdown(ui, &cur, w, None).on_hover_text(tr("This variant's value"));
            menu_popup(&resp).show(|ui| {
                for v in vals {
                    if menu_item(ui, v, "") {
                        let mut pairs = pairs.clone();
                        pairs.insert(k.clone(), v.clone());
                        app.run("node.set", json!({"ids": [variant.id], "props": {"name": variant_name(&pairs, &order)}}));
                        ui.close();
                    }
                }
            });
        });
    }
    variant_warnings(app, ui, doc, set, Some(variant.id));
    // The set's other properties apply to this variant too, at their defaults: listed so they
    // don't look missing (#3020), edited on the set like the variant properties. A slot has no
    // default to show.
    for (k, d) in prop_list(doc, variant.id) {
        let value = match &d {
            PropDef::Variant { .. } | PropDef::Slot { .. } => continue,
            PropDef::Boolean { default } => (if *default { tr("True") } else { tr("False") }).to_string(),
            PropDef::Text { default } => default.clone(),
            PropDef::InstanceSwap { default, .. } => doc.node(*default).map(|n| n.name.clone()).unwrap_or_else(|| tr("Missing").into()),
        };
        row(ui, 32.0, |ui| {
            prop_label(ui, &k, type_icon(&d));
            let w = (ui.available_width() - widgets::PAD_RIGHT).max(0.0);
            let shown = widgets::elide(ui, &value, w);
            let resp = ui.caption(egui::RichText::new(&shown).font(crate::theme::regular(11.0)).color(t.text));
            // The name is painted: read the two together.
            crate::a11y::label(&resp, &format!("{k}: {value}"));
            if shown != value {
                resp.on_hover_text(&value);
            }
        });
    }
}

/// The set's variant diagnostics that concern `variant` (any variant when `None`): variants sharing
/// a combination of property values, and names that aren't `Property=Value` pairs. Each warning
/// has a button that selects the variants it is about.
fn variant_warnings(app: &mut FigApp, ui: &mut Ui, doc: &Document, set: NodeId, variant: Option<NodeId>) {
    let concerns = |ids: &[NodeId]| !ids.is_empty() && variant.is_none_or(|v| ids.contains(&v));
    let conflicts: Vec<NodeId> = variant_conflicts(doc, set).into_iter().flatten().collect();
    if concerns(&conflicts) {
        variant_warning(
            app,
            ui,
            tr("Some variants have the same property values: give each one a unique combination"),
            tr("Select conflicting variants"),
            conflicts,
        );
    }
    let malformed = malformed_variants(doc, set);
    if concerns(&malformed) {
        let note = tr("Some variant names aren't Property=Value pairs, so their values can't be chosen: rename them");
        variant_warning(app, ui, note, tr("Select invalid variants"), malformed);
    }
}

fn variant_warning(app: &mut FigApp, ui: &mut Ui, note: &str, button: &str, ids: Vec<NodeId>) {
    let t = Tokens::get(ui.ctx());
    widgets::note(ui, note, t.warning);
    row(ui, 32.0, |ui| {
        if widgets::button(ui, button, false, true).clicked() {
            app.run("select.set", json!({"ids": ids}));
        }
    });
}

/// Where `owner`'s shared (non-variant) properties are read: they live on every variant of a set,
/// so its first one; a lone component's are its own.
fn first_component(doc: &Document, owner: NodeId) -> Option<NodeId> {
    match doc.node(owner).map(|n| &n.kind) {
        Some(NodeKind::ComponentSet { .. }) => doc
            .node(owner)
            .and_then(|s| s.children.iter().copied().find(|c| matches!(doc.node(*c).map(|n| &n.kind), Some(NodeKind::Component { .. })))),
        _ => Some(owner),
    }
}

/// A property row's edit button: it opens the property's Edit property window, or closes it.
fn edit_button(app: &mut FigApp, ui: &mut Ui, owner: NodeId, name: &str) {
    let editing = app.ui.prop_edit.as_ref().is_some_and(|e| e.owner == owner && e.name == name);
    let edit = icons::button(ui, Icon::Adjust, BUTTON, editing, tr("Edit property"));
    if edit.clicked() {
        let doc = app.session.ds().map_or(0, |d| d.uid);
        app.ui.prop_edit = (!editing).then(|| PropEdit::new(doc, owner, name, edit.rect));
    } else if editing && let Some(e) = app.ui.prop_edit.as_mut() {
        // The window closes on a press outside it, except on the button that toggles it.
        e.button = edit.rect;
    }
}

/// Properties of a component or component set.
fn properties_ui(app: &mut FigApp, ui: &mut Ui, doc: &Document, owner: NodeId) {
    let t = Tokens::get(ui.ctx());
    let is_set = matches!(doc.node(owner).map(|n| &n.kind), Some(NodeKind::ComponentSet { .. }));
    let first = first_component(doc, owner);
    let defs = first.map(|c| prop_list(doc, c)).unwrap_or_default();
    let variants = if is_set { variant_options(doc, owner) } else { Vec::new() };
    let comps = local_components(app, ui, doc);
    widgets::section_separator(ui);
    let existing: Vec<String> = defs.iter().map(|(k, _)| k.clone()).chain(variants.iter().map(|(k, _)| k.clone())).collect();
    let fresh = (1..).map(|k| format!("Property {k}")).find(|n| !existing.contains(n)).unwrap_or_else(|| "Property".into());
    let plus = header_with_plus(ui, tr("Properties"), tr("Create component property"));
    menu_popup(&plus).width(180.0).show(|ui| {
        let swap_default = comps.iter().map(|(c, _)| *c).find(|c| *c != owner && first != Some(*c));
        let items: [(&str, &str, Value); 5] = [
            (tr("Boolean"), "boolean", json!(true)),
            (if is_set { tr("Variant") } else { tr("Variant (creates a component set)") }, "variant", json!("Default")),
            (tr("Text"), "text", json!("Text")),
            (tr("Instance swap"), "instanceSwap", swap_default.map(|c| json!(c.0)).unwrap_or(Value::Null)),
            // Unassigned: a frame's Slot row picks it later.
            (tr("Slot"), "slot", Value::Null),
        ];
        for (label, ty, default) in items {
            if ty == "instanceSwap" && default.is_null() {
                ui.caption(egui::RichText::new(tr("Instance swap (no other component)")).color(t.text_tertiary));
                continue;
            }
            if menu_item(ui, label, "") {
                app.run("component.addProperty", json!({"id": owner, "name": fresh, "type": ty, "default": default}));
                ui.close();
            }
        }
    });
    if defs.is_empty() && variants.is_empty() {
        widgets::note(ui, tr("Add properties to make instances configurable"), t.text_tertiary);
    }
    if is_set {
        variant_warnings(app, ui, doc, owner, None);
    }
    // Variant properties, one row each: the name (renamed in place), the values, a button that
    // opens Edit property (the default and the values) and delete. Dragged by their left margin to
    // reorder them among themselves.
    let mut drag = ListDrag::in_order(ui, ("variant_props", owner));
    for (i, (k, vals)) in variants.iter().enumerate() {
        let header = row_rect(ui, 32.0, |ui| {
            let (ir, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
            icons::paint(ui.painter(), ir, Icon::ComponentSet, COMPONENT);
            // The name gives way first, so the buttons stay in view.
            let name_w = name_width(ui, BUTTON, NAME_W);
            if let Some(nn) = widgets::text_field(ui, Id::unique(("vprop_name", owner, k.as_str())), k, name_w, tr("Name")) {
                rename_property(app, owner, k, &nn);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if icons::button(ui, Icon::Minus, BUTTON, false, tr("Delete property")).clicked() {
                    app.run("component.deleteProperty", json!({"id": owner, "name": k}));
                }
                edit_button(app, ui, owner, k);
            });
        });
        // Its values on a line under the name, as text: they are edited in the window. The one under
        // the pointer is marked, and the canvas outlines the variants that have it.
        row(ui, 18.0, |ui| {
            ui.add_space(INDENT);
            let values = vals.join(", ");
            let w = (ui.available_width() - widgets::PAD_RIGHT).max(0.0);
            let (r, resp) = ui.allocate_exact_size(vec2(w, 16.0), Sense::hover());
            let shown = widgets::elide(ui, &values, w);
            let width = |s: &str| ui.painter().layout_no_wrap(s.to_string(), crate::theme::regular(11.0), egui::Color32::WHITE).size().x;
            if let Some((i, span)) = resp.hover_pos().and_then(|p| hovered_value(vals, &shown, p.x - r.min.x, width)) {
                let mark = egui::Rect::from_x_y_ranges(r.min.x + span.min - 2.0..=r.min.x + span.max + 2.0, r.y_range());
                ui.painter().rect_filled(mark, egui::CornerRadius::same(3), t.hover);
                app.ui.variant_preview = variants_with(doc, owner, k, &vals[i]);
            }
            ui.painter().text(r.left_center(), egui::Align2::LEFT_CENTER, &shown, crate::theme::regular(11.0), t.text_secondary);
            if shown != values {
                resp.on_hover_text(&values);
            }
        });
        drag.row(ui, i, header, header.with_max_y(ui.cursor().min.y.max(header.max.y)), || k.clone());
    }
    if let Some((from, to)) = drag.finish(ui)
        && let Some((k, _)) = variants.get(from)
    {
        app.run("component.editProperty", json!({"id": owner, "name": k, "index": to}));
    }
    // Shared properties, dragged by their left margin as the variant ones are, among themselves;
    // Alt+Up / Alt+Down on a focused name move it one place. `shared` keeps a variant property of
    // the same name from moving instead.
    let shared: Vec<&(String, PropDef)> = defs.iter().filter(|(_, d)| !matches!(d, PropDef::Variant { .. })).collect();
    let mut drag = ListDrag::in_order(ui, ("shared_props", owner));
    let mut moved = None;
    for (i, (k, d)) in shared.iter().copied().enumerate() {
        let header = row_rect(ui, 32.0, |ui| {
            let (ir, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
            icons::paint(ui.painter(), ir, type_icon(d), COMPONENT);
            let name_w = name_width(ui, SHARED_W + BUTTON + widgets::GUTTER, 96.0);
            let name_id = Id::unique(("prop_name", owner, k.as_str()));
            if let Some(nn) = widgets::text_field(ui, name_id, k, name_w, tr("Name")) {
                rename_property(app, owner, k, &nn);
            }
            if ui.memory(|m| m.has_focus(name_id.with("click")))
                && let Some(down) = crate::variables_panel::take_step(ui)
                && let Some(to) = if down { Some(i + 1).filter(|t| *t < shared.len()) } else { i.checked_sub(1) }
            {
                moved = Some((i, to));
            }
            match d {
                PropDef::Boolean { default } => {
                    // As wide as the other defaults: a checkbox takes all the room, which the − needs.
                    let label = if *default { tr("True") } else { tr("False") };
                    if ui.allocate_ui(vec2(SHARED_W, widgets::FIELD_H), |ui| widgets::checkbox(ui, *default, label)).inner {
                        app.run("component.editProperty", json!({"id": owner, "name": k, "default": !default}));
                    }
                }
                PropDef::Text { default } => {
                    if let Some(v) = widgets::text_field(ui, Id::unique(("prop_def", owner, k.as_str())), default, SHARED_W, tr("Default")) {
                        app.run("component.editProperty", json!({"id": owner, "name": k, "default": v}));
                    }
                }
                PropDef::InstanceSwap { default, .. } => {
                    let label = doc.node(*default).map(|n| n.name.clone()).unwrap_or_else(|| tr("Missing").into());
                    let resp = widgets::dropdown(ui, &label, SHARED_W, None);
                    crate::a11y::combo(&resp, k, &label, crate::a11y::menu_open(&resp));
                    // A file with many components (an icon library) scrolls instead of running off the screen.
                    let all = || vec![(None, all_components(&comps))];
                    if let Some(c) = component_menu(ui, &resp, 200.0, all, |c| c == *default).filter(|c| c != default) {
                        app.run("component.editProperty", json!({"id": owner, "name": k, "default": c.0}));
                    }
                }
                PropDef::Variant { .. } | PropDef::Slot { .. } => {}
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if icons::button(ui, Icon::Minus, BUTTON, false, tr("Delete property")).clicked() {
                    app.run("component.deleteProperty", json!({"id": owner, "name": k}));
                }
                edit_button(app, ui, owner, k);
            });
        });
        drag.row(ui, i, header, header, || k.clone());
    }
    if let Some((from, to)) = drag.finish(ui).or(moved)
        && let Some((k, _)) = shared.get(from)
    {
        app.run("component.editProperty", json!({"id": owner, "name": k, "index": to, "shared": true}));
    }
    // A lone main component too: Add variant makes it a set of itself and the new variant.
    if can_add_variant(doc, owner) {
        row(ui, 32.0, |ui| {
            if widgets::dropdown(ui, tr("Add variant"), 120.0, Some(Icon::Plus)).clicked() {
                app.run("component.addVariant", json!({"id": owner}));
            }
        });
    }
}

/// Which of `vals`, drawn as `shown` (their ", "-joined list, maybe elided), lies under `x` from
/// the line's start, and the span of its visible text, `width` measuring text: none over a
/// separator, the ellipsis or past the end, nor for a value cut off before any of its text shows.
pub(crate) fn hovered_value(vals: &[String], shown: &str, x: f32, width: impl Fn(&str) -> f32) -> Option<(usize, egui::Rangef)> {
    // The elided list is a prefix of the whole one (cut at a character, then trimmed) plus "…".
    let visible = if shown == vals.join(", ") { shown } else { shown.strip_suffix('…').unwrap_or(shown) };
    let mut from = 0;
    for (i, v) in vals.iter().enumerate() {
        if from >= visible.len() {
            break;
        }
        let to = (from + v.len()).min(visible.len());
        let span = egui::Rangef::new(width(&visible[..from]), width(&visible[..to]));
        if span.contains(x) {
            return Some((i, span));
        }
        from += v.len() + ", ".len();
    }
    None
}

/// The Edit property window of one property (#2345), opened from its row beside the Design panel:
/// its name, and a variant property's default and values, or another property's default and (an
/// instance swap's or a slot's) preferred components.
pub struct PropEdit {
    /// The document it edits: another tab in front closes it.
    doc: u64,
    pub owner: NodeId,
    pub name: String,
    /// The row's button that opened it: the window opens level with it, and a press on it toggles
    /// the window instead of closing it.
    button: egui::Rect,
    pop: crate::popover::Popover,
}

impl PropEdit {
    fn new(doc: u64, owner: NodeId, name: &str, button: egui::Rect) -> Self {
        let pop = crate::popover::Popover::new(("prop_edit", owner), tr("Edit property")).width(EDIT_W);
        PropEdit { doc, owner, name: name.to_string(), button, pop }
    }
}

/// Renames property `name` of `owner`; the Edit property window follows a renamed property.
fn rename_property(app: &mut FigApp, owner: NodeId, name: &str, new_name: &str) -> bool {
    let done = app.run("component.editProperty", json!({"id": owner, "name": name, "newName": new_name})).is_some();
    if done && let Some(e) = app.ui.prop_edit.as_mut().filter(|e| e.owner == owner && e.name == name) {
        e.name = new_name.trim().to_string();
    }
    done
}

/// The property an Edit property window shows.
enum Edited {
    /// A variant property: its values and its default (the top-left variant's).
    Variant { values: Vec<String>, default: String },
    /// A boolean, text, instance swap or slot property.
    Shared(PropDef),
}

/// What the Edit property window asked for this frame.
enum PropAct {
    Rename(String),
    Default(Value),
    Preferred(Vec<u64>),
    /// Slot settings to change (`component.editProperty` parameters).
    Slot(Value),
    RenameValue(String, String),
    AddValue,
}

/// A slot's settings in the Edit property window: its item limits and switches. Returns the
/// `component.editProperty` parameters of a change.
fn slot_settings_ui(ui: &mut Ui, owner: NodeId, name: &str, preferred: &[NodeId], s: &SlotSettings, w: f32) -> Option<Value> {
    let t = Tokens::get(ui.ctx());
    let mut out = None;
    ui.add_space(4.0);
    // Each limit keeps its label beside it, and the field is named after it for screen readers.
    for (key, label, value) in [("minItems", tr("Minimum layers"), s.min_items), ("maxItems", tr("Maximum layers"), s.max_items)] {
        ui.allocate_ui_with_layout(vec2(w, widgets::FIELD_H), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            widgets::label(ui, label, t.text_secondary);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let id = Id::unique(("prop_edit_slot_limit", owner, name, key));
                let empty = widgets::Empty::Text(tr("None"));
                let edit = widgets::number_field_bindable(ui, id, widgets::Lead::Named(label), value.map(f64::from), "", 80.0, 1.0, None, empty).0;
                if let Some(FieldEdit::Set(v) | FieldEdit::Scrub(v, true)) = edit.and_then(widgets::Edit::settled) {
                    out = Some(json!({key: v.round().clamp(0.0, 10_000.0) as u64}));
                }
            });
        });
    }
    ui.add_space(4.0);
    let only = widgets::checkbox(ui, s.preferred_only, tr("Only preferred components"));
    let only = only.then(|| json!({"preferredOnly": !s.preferred_only}));
    if preferred.is_empty() && s.preferred_only {
        // With none picked the slot takes nothing: say so.
        widgets::label(ui, tr("Nothing can go in until one is picked"), t.text_secondary);
    }
    let empty = widgets::checkbox(ui, s.show_empty, tr("Outline empty slots in instances")).then(|| json!({"showEmpty": !s.show_empty}));
    let fill = widgets::checkbox(ui, s.fill_items, tr("Layers put in fill the slot")).then(|| json!({"fillItems": !s.fill_items}));
    out.or(only).or(empty).or(fill)
}

/// The Edit property window (call once per frame). It closes when its component is no longer the
/// selection, another file is in front or the property is gone.
pub fn prop_edit_window(app: &mut FigApp, ctx: &egui::Context) {
    let Some(mut e) = app.ui.prop_edit.take() else { return };
    let Ok((uid, doc)) = app.session.ds().map(|d| (d.uid, d.doc.clone())) else { return };
    if uid != e.doc || app.session.selection() != [e.owner] {
        return;
    }
    let edited = match variant_options(&doc, e.owner).into_iter().find(|(k, _)| *k == e.name) {
        Some((_, values)) => {
            let default = default_variant(&doc, e.owner).and_then(|d| doc.node(d)).and_then(|n| variant_props(&n.name).get(&e.name).cloned());
            let default = default.or_else(|| values.first().cloned()).unwrap_or_default();
            Edited::Variant { values, default }
        }
        None => {
            let def = first_component(&doc, e.owner).and_then(|c| prop_list(&doc, c).into_iter().find(|(k, _)| *k == e.name));
            let Some((_, def)) = def else { return };
            Edited::Shared(def)
        }
    };
    let t = Tokens::get(ctx);
    let screen = ctx.content_rect();
    // Beside the Design panel, level with the row's button.
    let panel = if app.ui.mirrored {
        app.ui.right_panel_rect.map_or_else(|| egui::Rangef::new(screen.min.x, screen.min.x + app.ui.right_width), |r| r.x_range())
    } else {
        egui::Rangef::new(screen.max.x - app.ui.right_width, screen.max.x)
    };
    let x = crate::popover::beside_panel(panel, EDIT_W, 8.0, app.ui.mirrored);
    let (owner, name) = (e.owner, e.name.clone());
    let first = first_component(&doc, owner);
    let mut act = None;
    let held = [e.button];
    let hold = crate::popover::Hold { rects: &held, escape: crate::a11y::field_focused(ctx) };
    let closed = e.pop.show(ctx, crate::popover::Open::At(egui::pos2(x, e.button.min.y - 8.0)), hold, |ui| {
        let w = ui.available_width();
        widgets::label(ui, tr("Name"), t.text_secondary);
        if let Some(nn) = widgets::text_field(ui, Id::unique(("prop_edit_name", owner, name.as_str())), &name, w, tr("Name")) {
            act = Some(PropAct::Rename(nn));
        }
        ui.add_space(4.0);
        match &edited {
            Edited::Variant { values, default } => {
                widgets::label(ui, tr("Default value (the top-left variant)"), t.text_secondary);
                let resp = widgets::dropdown(ui, default, w, None);
                crate::a11y::combo(&resp, tr("Default value (the top-left variant)"), default, crate::a11y::menu_open(&resp));
                menu_popup(&resp).width(w).show(|ui| {
                    for v in values {
                        if menu_item(ui, v, "") {
                            act = Some(PropAct::Default(json!(v)));
                            ui.close();
                        }
                    }
                });
                ui.add_space(4.0);
                widgets::label(ui, tr("Values"), t.text_secondary);
                // Many values scroll, so the button under them stays on the screen.
                egui::ScrollArea::vertical().max_height(VALUES_H).auto_shrink([false, true]).show(ui, |ui| {
                    for v in values {
                        let id = Id::unique(("prop_edit_value", owner, name.as_str(), v.as_str()));
                        if let Some(nv) = widgets::text_field(ui, id, v, w, tr("Value"))
                            && nv != *v
                        {
                            act = Some(PropAct::RenameValue(v.clone(), nv));
                        }
                    }
                });
                ui.add_space(4.0);
                if widgets::button(ui, tr("Add variant with a new value"), false, true).clicked() {
                    act = Some(PropAct::AddValue);
                }
            }
            Edited::Shared(def) => {
                let comps = local_components(app, ui, &doc);
                match def {
                    PropDef::Boolean { default } => {
                        widgets::label(ui, tr("Default"), t.text_secondary);
                        let label = if *default { tr("True") } else { tr("False") };
                        if widgets::checkbox(ui, *default, label) {
                            act = Some(PropAct::Default(json!(!default)));
                        }
                    }
                    PropDef::Text { default } => {
                        widgets::label(ui, tr("Default"), t.text_secondary);
                        if let Some(v) = widgets::text_field(ui, Id::unique(("prop_edit_default", owner, name.as_str())), default, w, tr("Default")) {
                            act = Some(PropAct::Default(json!(v)));
                        }
                    }
                    PropDef::InstanceSwap { default, .. } => {
                        widgets::label(ui, tr("Default"), t.text_secondary);
                        let label = doc.node(*default).map(|n| n.name.clone()).unwrap_or_else(|| tr("Missing").into());
                        let resp = widgets::dropdown(ui, &label, w, None);
                        crate::a11y::combo(&resp, &name, &label, crate::a11y::menu_open(&resp));
                        // A file with many components (an icon library) scrolls instead of running off the screen.
                        let all = || vec![(None, all_components(&comps))];
                        if let Some(c) = component_menu(ui, &resp, w, all, |c| c == *default).filter(|c| c != default) {
                            act = Some(PropAct::Default(json!(c.0)));
                        }
                    }
                    PropDef::Variant { .. } | PropDef::Slot { .. } => {}
                }
                if let PropDef::Slot { preferred, .. } | PropDef::InstanceSwap { preferred, .. } = def {
                    ui.add_space(4.0);
                    widgets::label(ui, tr("Preferred components"), t.text_secondary);
                    let tip = if matches!(def, PropDef::Slot { settings, .. } if settings.preferred_only) {
                        tr("Only these components can go into the slot")
                    } else if matches!(def, PropDef::Slot { .. }) {
                        tr("Offered first when filling the slot (any content is allowed)")
                    } else {
                        tr("Offered first when swapping the instance (any component is allowed)")
                    };
                    let label = match preferred.len() {
                        0 => tr("No preferred components").to_string(),
                        k => trn("{n} preferred components", k, &[]),
                    };
                    let resp = widgets::dropdown(ui, &label, w, None).on_hover_text(tip);
                    // Searchable like the swap menus; it stays open so that several can be ticked.
                    let all =
                        || vec![(None, comps.iter().filter(|(c, _)| *c != owner && first != Some(*c)).map(|(c, n)| (*c, n.as_str())).collect())];
                    if let Some(c) = component_menu_with(ui, &resp, w.max(200.0), all, |c| preferred.contains(&c), true, None::<fn(&mut Ui)>) {
                        let on = preferred.contains(&c);
                        act = Some(PropAct::Preferred(preferred.iter().filter(|p| **p != c).map(|p| p.0).chain((!on).then_some(c.0)).collect()));
                    }
                }
                if let PropDef::Slot { preferred, settings } = def
                    && let Some(v) = slot_settings_ui(ui, owner, &name, preferred, settings, w)
                {
                    act = Some(PropAct::Slot(v));
                }
            }
        }
    });
    if !closed {
        app.ui.prop_edit = Some(e);
    }
    match act {
        Some(PropAct::Rename(nn)) => {
            rename_property(app, owner, &name, &nn);
        }
        Some(PropAct::Default(v)) => {
            app.run("component.editProperty", json!({"id": owner, "name": name, "default": v}));
        }
        Some(PropAct::Preferred(ids)) => {
            app.run("component.editProperty", json!({"id": owner, "name": name, "preferred": ids}));
        }
        Some(PropAct::Slot(mut params)) => {
            params["id"] = json!(owner);
            params["name"] = json!(name);
            app.run("component.editProperty", params);
        }
        Some(PropAct::RenameValue(v, nv)) => {
            app.run("component.editProperty", json!({"id": owner, "name": name, "value": v, "newValue": nv}));
        }
        Some(PropAct::AddValue) => {
            let Edited::Variant { values, .. } = &edited else { return };
            let nv = (values.len() + 1..).map(|n| format!("Value {n}")).find(|n| !values.contains(n)).unwrap_or_default();
            // The new variant is selected; the window edits the set, so the set stays selected.
            if app.run("component.addVariant", json!({"id": owner, "property": name, "value": nv})).is_some() {
                app.run("select.set", json!({"ids": [owner]}));
            }
        }
        None => {}
    }
}

/// Bind a layer inside a component to a component property.
fn bind_ui(app: &mut FigApp, ui: &mut Ui, doc: &Document, n: &Node) {
    let Some(comp) = owning_component(doc, n.id) else { return };
    let defs = prop_list(doc, comp);
    widgets::section_separator(ui);
    section_header_band(ui, tr("Component property"));
    for field in bind_fields(n) {
        bind_row(app, ui, n, &defs, field);
    }
    slot_name_row(app, ui, doc, n);
}

/// A field of a layer a component property can control: (field, label, property type). The
/// English label also names a new property (document content); it shows translated.
type BindField = (&'static str, &'static str, &'static str);

/// The fields of layer `n` that component properties can control.
fn bind_fields(n: &Node) -> Vec<BindField> {
    let mut fields: Vec<BindField> = vec![("visible", tr_noop("Visibility"), "boolean")];
    if n.kind.text().is_some() {
        fields.push(("characters", tr_noop("Text"), "text"));
    }
    if matches!(n.kind, NodeKind::Instance { .. }) {
        fields.push(("mainComponent", tr_noop("Instance"), "instanceSwap"));
    }
    if matches!(n.kind, NodeKind::Frame) {
        fields.push(("slot", tr_noop("Slot"), "slot"));
    }
    fields
}

/// `base`, or `base 2`, `base 3`…: the first name no property in `defs` has.
fn fresh_name(base: &str, defs: &[(String, PropDef)]) -> String {
    (1..).map(|k| if k == 1 { base.to_string() } else { format!("{base} {k}") }).find(|x| !defs.iter().any(|(k, _)| k == x)).unwrap_or_default()
}

/// The row of one field of layer `n`: its icon, its label and a menu that binds it to a property
/// of type `ty` (or makes one).
fn bind_row(app: &mut FigApp, ui: &mut Ui, n: &Node, defs: &[(String, PropDef)], field: BindField) {
    let t = Tokens::get(ui.ctx());
    let (key, label, _) = field;
    let bound = n.prop_refs.get(key).cloned();
    row(ui, 32.0, |ui| {
        let (ir, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
        let icon = match key {
            "visible" => Icon::Eye,
            "characters" => Icon::Text,
            "slot" => Icon::Slot,
            _ => Icon::Instance,
        };
        icons::paint(ui.painter(), ir, icon, if bound.is_some() { COMPONENT } else { t.icon_secondary });
        widgets::label(ui, tr(label), t.text_secondary);
        let shown = bound.clone().unwrap_or_else(|| tr("Not bound").into());
        let resp = widgets::dropdown(ui, &shown, 120.0, None).on_hover_text(tr("Apply a component property"));
        crate::a11y::combo(&resp, tr(label), &shown, crate::a11y::menu_open(&resp));
        menu_popup(&resp).width(180.0).show(|ui| bind_menu(app, ui, n, defs, field, bound.is_some()));
    });
}

/// The menu of a field's row ([`bind_row`]): the properties of its type, then making one (a slot
/// is named first, in [`slot_name_row`]), renaming a slot (in the same field) and unbinding
/// (removing the slot).
fn bind_menu(app: &mut FigApp, ui: &mut Ui, n: &Node, defs: &[(String, PropDef)], (key, label, ty): BindField, bound: bool) {
    let fits = |d: &PropDef| {
        matches!(
            (ty, d),
            ("boolean", PropDef::Boolean { .. })
                | ("text", PropDef::Text { .. })
                | ("instanceSwap", PropDef::InstanceSwap { .. })
                | ("slot", PropDef::Slot { .. })
        )
    };
    for (k, _) in defs.iter().filter(|(_, d)| fits(d)) {
        if menu_item(ui, k, "") {
            app.run("component.bindProperty", json!({"layer": n.id, "property": k, "field": key}));
            ui.close();
        }
    }
    let slot = ty == "slot";
    if slot && !bound && menu_item(ui, tr("Make slot"), "") {
        let base = if n.name.trim().is_empty() { label } else { n.name.as_str() };
        ui.data_mut(|d| d.insert_temp(slot_naming_id(n.id), SlotNaming { name: fresh_name(base, defs), focus: true, renaming: None }));
        ui.close();
    }
    if slot
        && bound
        && let Some(old) = n.prop_refs.get(key)
        && menu_item(ui, tr("Rename slot"), "")
    {
        ui.data_mut(|d| d.insert_temp(slot_naming_id(n.id), SlotNaming { name: old.clone(), focus: true, renaming: Some(old.clone()) }));
        ui.close();
    }
    if !slot && menu_item(ui, tr("Create property…"), "") {
        app.run("component.addProperty", json!({"id": n.id, "name": fresh_name(label, defs), "type": ty}));
        ui.close();
    }
    if slot && bound && menu_item(ui, tr("Remove slot"), "") {
        app.run("component.removeSlot", json!({"id": n.id}));
        ui.close();
    }
    if !slot && bound && menu_item(ui, tr("Detach property"), "") {
        app.run("component.bindProperty", json!({"layer": n.id, "property": null, "field": key}));
        ui.close();
    }
}

/// The slot name being typed for a frame, by Make slot or Rename slot.
#[derive(Clone)]
struct SlotNaming {
    name: String,
    /// The field takes the keyboard next frame.
    focus: bool,
    /// The slot's name before, when renaming it; `None` when making it.
    renaming: Option<String>,
}

/// Where Make slot and Rename slot keep the name being typed for frame `id`.
fn slot_naming_id(id: NodeId) -> Id {
    Id::unique(("make_slot_name", id))
}

/// The naming step of Make slot or Rename slot, once picked for frame `n`: a name field that takes
/// the keyboard with the suggested (or current) name selected, and a Make slot (or Rename) button.
/// Enter or the button makes the slot with that name, or renames its property through
/// [`rename_property`], which keeps its place in the list; Escape cancels.
fn slot_name_row(app: &mut FigApp, ui: &mut Ui, doc: &Document, n: &Node) {
    let id = slot_naming_id(n.id);
    let Some(SlotNaming { mut name, mut focus, renaming }) = ui.data(|d| d.get_temp::<SlotNaming>(id)) else { return };
    // Closes once the frame is no longer what it was picked for: made a slot, or its slot removed
    // or renamed elsewhere (undo, the Properties list).
    let mut open = n.prop_refs.get("slot") == renaming.as_ref();
    row(ui, 32.0, |ui| {
        ui.add_space(22.0);
        let w = (ui.available_width() - 96.0).max(60.0);
        let field = id.with("field");
        // Asked for until it has it: the click that picked Make slot takes the focus away again.
        if focus && !crate::a11y::field_focused(ui.ctx()) {
            ui.memory_mut(|m| m.request_focus(field));
            widgets::select_all_next(ui, field, &name);
        }
        let r = widgets::text_input(ui, field, &mut name, w, tr("Slot name"));
        crate::a11y::text(&r, tr("Slot name"), &name);
        focus &= !r.has_focus();
        let ok = !name.trim().is_empty();
        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let label = if renaming.is_some() { tr("Rename") } else { tr("Make slot") };
        let make = widgets::button(ui, label, true, ok).clicked() || (enter && ok);
        // A refused name (one taken) keeps the field open to fix it.
        let done = match &renaming {
            _ if !make => false,
            None => app.run("component.makeSlot", json!({"id": n.id, "name": name.trim()})).is_some(),
            Some(old) if old == name.trim() => true,
            Some(old) => {
                let comp = owning_component(doc, n.id).unwrap_or(n.id);
                rename_property(app, variant_set(doc, comp).unwrap_or(comp), old, name.trim())
            }
        };
        if done {
            open = false;
        }
        if (r.has_focus() || r.lost_focus()) && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            open = false;
        }
    });
    ui.data_mut(|d| {
        if open {
            d.insert_temp(id, SlotNaming { name, focus, renaming });
        } else {
            d.remove::<SlotNaming>(id);
        }
    });
}

/// Overridden property groups of a layer inside an instance, each with a reset button.
fn overrides_ui(app: &mut FigApp, ui: &mut Ui, n: &Node) {
    let t = Tokens::get(ui.ctx());
    let groups: Vec<String> = n.overrides.iter().filter(|g| figcraft_engine::components::OVERRIDE_GROUPS.contains(&g.as_str())).cloned().collect();
    if groups.is_empty() {
        return;
    }
    widgets::section_separator(ui);
    let hdr = section_header_band(ui, tr("Overrides"));
    if header_icon_button(ui, hdr, 0, "overrides_reset", Icon::Reset, tr("Reset all overrides on this layer")).clicked() {
        app.run("component.resetOverride", json!({"id": n.id}));
    }
    for g in groups {
        row(ui, 26.0, |ui| {
            widgets::label(ui, &group_label(&g), t.text_secondary);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if icons::button(ui, Icon::Close, 20.0, false, tr("Reset this override")).clicked() {
                    app.run("component.resetOverride", json!({"id": n.id, "group": g}));
                }
            });
        });
    }
}

fn group_label(g: &str) -> String {
    match g {
        "fills" => tr("Fill"),
        "strokes" => tr("Stroke"),
        "segmentStrokes" => tr("Edge strokes"),
        "effects" => tr("Effects"),
        "opacity" => tr("Opacity & blend"),
        "visible" => tr("Visibility"),
        "locked" => tr("Locked"),
        "name" => tr("Layer name"),
        "corners" => tr("Corner radius"),
        "characters" => tr("Text content"),
        "textStyle" => tr("Text style"),
        "padding" => tr("Padding"),
        "gap" => tr("Gap"),
        "alignment" => tr("Alignment"),
        "grids" => tr("Layout grids"),
        "exports" => tr("Export settings"),
        "interactions" => tr("Interactions"),
        "modes" => tr("Variable modes"),
        "size" => tr("Size"),
        "resizing" => tr("Resizing"),
        "position" => tr("Position"),
        "component" => tr("Swapped instance"),
        "props" => tr("Instance properties"),
        "slot" => tr("Slot content"),
        other => other,
    }
    .to_string()
}

/// The instance section: main component + swap, variants, properties, actions.
fn instance_ui(app: &mut FigApp, ui: &mut Ui, doc: &Document, n: &Node) {
    let t = Tokens::get(ui.ctx());
    let NodeKind::Instance { component, .. } = &n.kind else { return };
    let id = n.id;
    let missing = !doc.contains(*component);
    let set = variant_set(doc, *component);
    let comp_name = set.or(Some(*component)).and_then(|c| doc.node(c)).map(|c| c.name.clone()).unwrap_or_else(|| tr("Main component deleted").into());
    let comps = local_components(app, ui, doc);
    let nested = inside_instance(doc, id);
    widgets::section_separator(ui);
    let title = if nested { tr("Nested instance") } else { tr("Instance") };
    let hdr = section_header_band(ui, title);
    let more = header_icon_button(ui, hdr, 0, "inst_more", Icon::Dots, tr("More instance actions"));
    menu_popup(&more).width(220.0).show(|ui| {
        if !missing && menu_item(ui, tr("Go to main component"), crate::shortcuts::shortcut("component.goToMain").unwrap_or("")) {
            app.run("component.goToMain", json!({"id": id}));
            ui.close();
        }
        if !missing && menu_item(ui, tr("Push changes to main component"), "") {
            app.run("component.pushChanges", json!({"id": id}));
            ui.close();
        }
        if missing && !nested && menu_item(ui, tr("Restore main component"), "") {
            app.run("component.restoreMain", json!({"id": id}));
            ui.close();
        }
        if menu_item(ui, tr("Reset all changes"), "") {
            app.run("component.resetInstance", json!({"ids": [id]}));
            ui.close();
        }
        if !nested && menu_item(ui, tr("Detach instance"), "Alt+Cmd+B") {
            app.run("component.detach", json!({"ids": [id]}));
            ui.close();
        }
    });
    let reset_slot = if nested {
        1
    } else {
        if header_icon_button(ui, hdr, 1, "inst_detach", Icon::Detach, crate::shortcuts::tip(tr("Detach instance"), "component.detach")).clicked() {
            app.run("component.detach", json!({"ids": [id]}));
        }
        2
    };
    if header_icon_button(ui, hdr, reset_slot, "inst_reset", Icon::Reset, tr("Reset all changes")).clicked() {
        app.run("component.resetInstance", json!({"ids": [id]}));
    }
    // Main component with a swap menu, and "go to main".
    row(ui, 32.0, |ui| {
        let w = (ui.available_width() - 32.0).max(80.0);
        let resp = widgets::dropdown(ui, &comp_name, w, Some(Icon::Instance)).on_hover_text(tr("Swap instance"));
        let main = set.unwrap_or(*component);
        let source = figcraft_engine::library::library_source(doc, main);
        let groups = || swap_groups(app, doc, &comps);
        let current = |target| match target {
            SwapTarget::Local(c) => c == main,
            SwapTarget::Library(lib, key) => source == Some((lib, key)),
        };
        if let Some(target) = component_menu(ui, &resp, w.max(200.0), groups, current).filter(|c| !current(*c)) {
            let (command, params) = swap_command(id, target);
            app.run(command, params);
        }
        if missing {
            if icons::button(ui, Icon::Component, 24.0, false, tr("Restore main component")).clicked() {
                app.run("component.restoreMain", json!({"id": id}));
            }
        } else if icons::button(ui, Icon::Component, 24.0, false, crate::shortcuts::tip(tr("Go to main component"), "component.goToMain")).clicked() {
            app.run("component.goToMain", json!({"id": id}));
        }
    });
    // The main component's description and documentation link: a variant's set's and own
    // descriptions together, each labelled; its set's link when it has none.
    let (description, url) = localized_component_docs(doc, id);
    if !(description.is_empty() && url.is_empty()) {
        docs_ui(app, ui, &description, &url);
    }
    // A nested instance inside a main component can expose its properties on the main's instances.
    if nested_in_main(doc, id) {
        row(ui, 32.0, |ui| {
            if widgets::checkbox(ui, n.exposed, tr("Expose properties to instances")) {
                app.run("component.exposeInstance", json!({"id": id, "exposed": !n.exposed}));
            }
        });
    }
    instance_props(app, ui, doc, &[n.id], &comps);
    // Exposed nested instances: their properties, under their names.
    if !nested {
        for c in figcraft_engine::components::exposed_copies(doc, id) {
            let Some(cn) = doc.node(c) else { continue };
            row(ui, 28.0, |ui| {
                let (r, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
                icons::paint(ui.painter(), r, Icon::Instance, crate::theme::COMPONENT);
                ui.caption(egui::RichText::new(&cn.name).font(semibold(11.0)).color(t.text));
            });
            instance_props(app, ui, doc, &[cn.id], &comps);
        }
    }
}

/// An instance placed inside a main component (not inside another instance).
fn nested_in_main(doc: &Document, id: NodeId) -> bool {
    !inside_instance(doc, id) && figcraft_engine::components::owning_component(doc, id).is_some_and(|c| c != id)
}

/// The Instance section for a selection of two or more instances: the properties they share. A
/// selection with any other layer shows nothing.
fn instances_ui(app: &mut FigApp, ui: &mut Ui, doc: &Document, sel: &[NodeId]) {
    if sel.len() < 2 || !sel.iter().all(|id| matches!(doc.node(*id).map(|n| &n.kind), Some(NodeKind::Instance { .. }))) {
        return;
    }
    let comps = local_components(app, ui, doc);
    widgets::section_separator(ui);
    section_header_band(ui, tr("Instance"));
    instance_props(app, ui, doc, sel, &comps);
}

/// A variant property the selected instances share: the values every one of their sets has, and
/// the current value, None when it differs between them (Mixed).
struct SharedVariantProp {
    name: String,
    values: Vec<String>,
    current: Option<String>,
}

/// A boolean, text, instance-swap or slot property the selected instances share, by name and type:
/// its definition (the first instance's) and the value, None when it differs between them (Mixed).
struct SharedProp {
    name: String,
    def: PropDef,
    value: Option<Value>,
}

/// The variant and other properties of instance `id` with its own values (a property it doesn't
/// set has its default). None when `id` isn't an instance.
fn own_props(doc: &Document, id: NodeId) -> Option<(Vec<SharedVariantProp>, Vec<SharedProp>)> {
    let Some(NodeKind::Instance { component, props }) = doc.node(id).map(|n| &n.kind) else { return None };
    let current = doc.node(*component).map(|c| variant_props(&c.name)).unwrap_or_default();
    let variants = variant_set(doc, *component)
        .map(|set| variant_options(doc, set))
        .unwrap_or_default()
        .into_iter()
        .map(|(name, values)| SharedVariantProp { current: Some(current.get(&name).cloned().unwrap_or_default()), name, values })
        .collect();
    let others = instance_prop_list(doc, *component)
        .into_iter()
        .map(|(name, def)| {
            let value = props.get(&name).cloned().unwrap_or_else(|| figcraft_engine::components::prop_default_value(&def));
            SharedProp { name, def, value: Some(value) }
        })
        .collect();
    Some((variants, others))
}

/// The properties every instance in `ids` has, in the first one's order, with the values they share;
/// nothing when any of `ids` isn't an instance.
fn shared_props(doc: &Document, ids: &[NodeId]) -> (Vec<SharedVariantProp>, Vec<SharedProp>) {
    let Some((first, rest)) = ids.split_first() else { return Default::default() };
    let Some((mut variants, mut others)) = own_props(doc, *first) else { return Default::default() };
    for id in rest {
        let Some((own_variants, own_others)) = own_props(doc, *id) else { return Default::default() };
        variants.retain_mut(|shared| {
            let Some(own) = own_variants.iter().find(|o| o.name == shared.name) else { return false };
            shared.values.retain(|v| own.values.contains(v));
            if shared.current != own.current {
                shared.current = None;
            }
            true
        });
        others.retain_mut(|shared| {
            let Some(own) =
                own_others.iter().find(|o| o.name == shared.name && std::mem::discriminant(&o.def) == std::mem::discriminant(&shared.def))
            else {
                return false;
            };
            if shared.value != own.value {
                shared.value = None;
            }
            true
        });
    }
    (variants, others)
}

/// Variant and component property controls for instances `ids`: the properties they share, set on
/// all of them at once. Slots show only for a single instance.
fn instance_props(app: &mut FigApp, ui: &mut Ui, doc: &Document, ids: &[NodeId], comps: &[(NodeId, String)]) {
    let (variants, others) = shared_props(doc, ids);
    let slots = match ids {
        [id] => slots_of(doc, *id),
        _ => Vec::new(),
    };
    // Variant properties.
    for SharedVariantProp { name: k, values: vals, current } in variants {
        row(ui, 32.0, |ui| {
            prop_label(ui, &k, Icon::ComponentSet);
            let w = ui.available_width().max(60.0);
            // A string variable naming one of the values can choose it.
            crate::variable_ui::bindable(app, ui, ids, &format!("{PROP_BINDING}{k}"), VariableType::String, w, |app, ui| {
                let resp = widgets::dropdown(ui, current.as_deref().unwrap_or(tr("Mixed")), w, None);
                menu_popup(&resp).show(|ui| {
                    for v in &vals {
                        if menu_item(ui, v, "") {
                            app.run("instance.setProperties", json!({"ids": ids, "properties": {k.clone(): v}}));
                            ui.close();
                        }
                    }
                });
            });
        });
    }
    // Boolean, text and instance-swap properties.
    for SharedProp { name: k, def: d, value } in others {
        if matches!(d, PropDef::Slot { .. }) && !slots.iter().any(|(_, name)| *name == k) {
            continue;
        }
        row(ui, 32.0, |ui| {
            prop_label(ui, &k, type_icon(&d));
            let w = ui.available_width().max(60.0);
            // Boolean and text values can come from a boolean or string variable.
            let bind_field = format!("{PROP_BINDING}{k}");
            match d {
                PropDef::Boolean { .. } => {
                    crate::variable_ui::bindable(app, ui, ids, &bind_field, VariableType::Boolean, w, |app, ui| {
                        let state = value.as_ref().map(|v| v.as_bool().unwrap_or(false));
                        if widgets::checkbox_tri(ui, state, "") {
                            app.run("instance.setProperties", json!({"ids": ids, "properties": {k.clone(): !state.unwrap_or(false)}}));
                        }
                    });
                }
                PropDef::Text { .. } => {
                    crate::variable_ui::bindable(app, ui, ids, &bind_field, VariableType::String, w, |app, ui| {
                        let cur = value.as_ref().and_then(Value::as_str).unwrap_or_default().to_string();
                        let placeholder = if value.is_some() { "" } else { tr("Mixed") };
                        if let Some(ns) = widgets::text_field(ui, Id::unique(("iprop", ids, k.as_str())), &cur, w, placeholder)
                            && ns != cur
                        {
                            app.run("instance.setProperties", json!({"ids": ids, "properties": {k.clone(): ns}}));
                        }
                    });
                }
                PropDef::InstanceSwap { preferred, .. } => {
                    let cur = value.as_ref().and_then(figcraft_engine::params::id_of);
                    if let Some(c) = swap_dropdown(ui, doc, cur, value.is_none(), &preferred, comps, w, &k).1 {
                        app.run("instance.setProperties", json!({"ids": ids, "properties": {k.clone(): c.0}}));
                    }
                }
                PropDef::Variant { .. } => {}
                PropDef::Slot { preferred, settings } => {
                    if let Some((slot, _)) = slots.iter().find(|(_, name)| *name == k) {
                        slot_fill(app, ui, doc, *slot, &preferred, comps, settings.preferred_only, w);
                    }
                }
            }
        });
    }
}

/// The dropdown of an instance-swap property showing component `cur`: its menu lists the
/// property's preferred components first (when it has any), then every component in the file. The
/// dropdown, and the component picked (picking the current one picks nothing). Without `cur` it reads
/// "Mixed" when `mixed` (the selected instances swap in different components), else "None". `name`
/// labels it for assistive technology.
pub(crate) fn swap_dropdown(
    ui: &mut Ui,
    doc: &Document,
    cur: Option<NodeId>,
    mixed: bool,
    preferred: &[NodeId],
    comps: &[(NodeId, String)],
    w: f32,
    name: &str,
) -> (egui::Response, Option<NodeId>) {
    let label = match cur.and_then(|c| doc.node(c)) {
        Some(c) => c.name.clone(),
        None if mixed => tr("Mixed").into(),
        None => tr("None").into(),
    };
    let resp = widgets::dropdown(ui, &label, w, Some(Icon::Instance));
    if !name.is_empty() {
        crate::a11y::combo(&resp, name, &label, crate::a11y::menu_open(&resp));
    }
    let groups = || {
        let preferred: Vec<(NodeId, &str)> = preferred.iter().filter_map(|c| doc.node(*c).map(|n| (*c, n.name.as_str()))).collect();
        if preferred.is_empty() {
            vec![(None, all_components(comps))]
        } else {
            vec![(Some(tr("Preferred")), preferred), (Some(tr("All components")), all_components(comps))]
        }
    };
    // Picking the current component picks nothing.
    let picked = component_menu(ui, &resp, 200.0, groups, |c| cur == Some(c)).filter(|c| cur != Some(*c));
    (resp, picked)
}

/// A component menu's groups: a heading (or none) and its components (id, name).
pub(crate) type CompGroups<'a, T> = Vec<(Option<&'a str>, Vec<(T, &'a str)>)>;

/// A component a swap or slot menu offers: a local one, or one of an enabled library (its id
/// and the component's id there).
#[derive(Clone, Copy)]
enum SwapTarget<'a> {
    Local(NodeId),
    Library(&'a str, NodeId),
}

/// Importing a library main and choosing it are one undo step.
fn swap_command(id: NodeId, target: SwapTarget<'_>) -> (&'static str, Value) {
    match target {
        SwapTarget::Local(c) => ("instance.swap", json!({"ids": [id], "component": c.0})),
        SwapTarget::Library(lib, key) => {
            ("command.batch", with_library_component(tr("Swap instance"), lib, key, "instance.swap", json!({"ids": [id]})))
        }
    }
}

/// Local components by page, then [`library_groups`].
fn swap_groups<'a>(app: &'a FigApp, doc: &'a Document, comps: &'a [(NodeId, String)]) -> CompGroups<'a, SwapTarget<'a>> {
    let mut groups: CompGroups<SwapTarget> = Vec::new();
    let mut page = None;
    for (c, name) in comps {
        let pg = doc.page_of(*c);
        if groups.is_empty() || pg != page {
            page = pg;
            groups.push((pg.and_then(|p| doc.node(p)).map(|p| p.name.as_str()), Vec::new()));
        }
        if let Some((_, cs)) = groups.last_mut() {
            cs.push((SwapTarget::Local(*c), name.as_str()));
        }
    }
    groups.extend(library_groups(app, doc));
    groups
}

/// The published components of each enabled library, under its name. Snapshot ids are only
/// meaningful within their library, even when they coincide with a local id.
fn library_groups<'a>(app: &'a FigApp, doc: &'a Document) -> impl Iterator<Item = (Option<&'a str>, Vec<(SwapTarget<'a>, &'a str)>)> {
    library::read_libraries(&app.session.libraries, doc).map(|(link, lib)| {
        let rows = lib.manifest.components.iter().filter(|a| a.published).map(|a| (SwapTarget::Library(&link.id, a.id), a.name.as_str())).collect();
        (Some(lib.manifest.name.as_str()), rows)
    })
}

/// The `command.batch` params that import library `lib`'s component `key` and run `command` with
/// `params` on it (its `component` set to the imported copy), as one undo step `label`.
fn with_library_component(label: &str, lib: &str, key: NodeId, command: &str, mut params: Value) -> Value {
    params["component"] = json!({"$step": 0, "field": "component"});
    json!({"label": label, "commands": [
        {"command": "library.import", "params": {"library": lib, "component": key}},
        {"command": command, "params": params}
    ]})
}

/// `comps` as one group's components.
fn all_components(comps: &[(NodeId, String)]) -> Vec<(NodeId, &str)> {
    comps.iter().map(|(c, n)| (*c, n.as_str())).collect()
}

/// The tallest a component menu is, its search field included; its list scrolls past that.
const COMP_MENU_HEIGHT: f32 = 360.0;

/// What a component menu's search found this frame.
struct CompSearch<'a, T> {
    /// The groups with the components whose names match (groups left empty dropped).
    groups: CompGroups<'a, T>,
    /// The match Up and Down are on (counted across the groups), and whether they moved it now.
    hi: Option<usize>,
    moved: bool,
    /// The component Enter picked.
    entered: Option<T>,
    /// The search field, which takes the keyboard back after a click on a row of a menu that stays open.
    query: Id,
}

/// The menu `field` opens, at least `width` wide, listing `groups` (made only while it is open)
/// under a search field that takes the keyboard when the menu opens and filters the components by
/// name as you type. Up and Down step through the matches and Enter picks the one they are on (or
/// the first); Escape clears the search, then closes the menu. `checked` components are ticked.
/// The component picked.
fn component_menu<'a, T: Copy>(
    ui: &Ui,
    field: &egui::Response,
    width: f32,
    groups: impl FnOnce() -> CompGroups<'a, T>,
    checked: impl Fn(T) -> bool,
) -> Option<T> {
    component_menu_with(ui, field, width, groups, checked, false, None::<fn(&mut Ui)>)
}

/// [`component_menu`], with `footer` (rows such as commands) under the list, in place while the
/// list scrolls. With `keep_open` picking a component (by click or Enter) leaves the menu open, so
/// that several can be ticked in a row.
pub(crate) fn component_menu_with<'a, T: Copy>(
    ui: &Ui,
    field: &egui::Response,
    width: f32,
    groups: impl FnOnce() -> CompGroups<'a, T>,
    checked: impl Fn(T) -> bool,
    keep_open: bool,
    footer: Option<impl FnOnce(&mut Ui)>,
) -> Option<T> {
    let opened = field.clicked();
    let menu = crate::combo_menu::Menu::new(ui, field)
        .height(COMP_MENU_HEIGHT)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .style(crate::right::menu_style);
    let header = |ui: &mut Ui| comp_search(ui, field.id, width, opened, keep_open, groups());
    let list = |ui: &mut Ui, found: CompSearch<T>| match found.entered {
        // A menu that stays open keeps its rows (and so where its list is scrolled to) on that frame.
        Some(c) if keep_open => comp_rows(ui, &found, &checked, keep_open).or(Some(c)),
        Some(c) => Some(c),
        None => comp_rows(ui, &found, &checked, keep_open),
    };
    match footer {
        Some(footer) => menu.show_ui_with_header_and_footer(header, list, footer).and_then(|(picked, ())| picked),
        None => menu.show_ui_with_header(header, list).flatten(),
    }
}

/// A component menu's search field over `groups`, and what it matches (Enter closes the menu
/// unless `keep_open`).
fn comp_search<'a, T: Copy>(ui: &mut Ui, field: Id, width: f32, opened: bool, keep_open: bool, groups: CompGroups<'a, T>) -> CompSearch<'a, T> {
    ui.set_min_width(width);
    let state = field.with("comp_search");
    let (mut q, mut hi): (String, Option<usize>) = if opened { Default::default() } else { ui.data(|d| d.get_temp(state)).unwrap_or_default() };
    let before = q.clone();
    let query = field.with("comp_query");
    // Only while the search has the keyboard (or nothing has): a row such as Select slot that has
    // it keeps its own Enter.
    let searching = opened || ui.memory(|m| m.focused().is_none_or(|f| f == query));
    // Taken before the search field sees them (it would move its cursor, or give up the keyboard).
    let (step, enter) = ui.input_mut(|i| {
        if !searching {
            return (0, false);
        }
        if !q.is_empty() && i.consume_key(egui::Modifiers::NONE, egui::Key::Escape) {
            q.clear();
        }
        let down = i.count_and_consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown) as i64;
        (down - i.count_and_consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp) as i64, i.consume_key(egui::Modifiers::NONE, egui::Key::Enter))
    });
    let r = ui.add(
        egui::TextEdit::singleline(&mut q)
            .id(query)
            // Escape clears the search (above) and keeps the keyboard here; with nothing to clear it closes the menu.
            .event_filter(egui::EventFilter { horizontal_arrows: true, vertical_arrows: true, tab: false, escape: true })
            .hint_text(tr("Search"))
            .desired_width(ui.available_width())
            .font(crate::theme::regular(11.5)),
    );
    widgets::select_all_on_focus(ui, &r, &q);
    if opened {
        r.request_focus();
    }
    let ql = q.trim().to_lowercase();
    let groups: CompGroups<'a, T> = groups
        .into_iter()
        .map(|(h, cs)| (h, cs.into_iter().filter(|(_, n)| n.to_lowercase().contains(&ql)).collect::<Vec<_>>()))
        .filter(|(_, cs)| !cs.is_empty())
        .collect();
    let n = groups.iter().map(|(_, cs)| cs.len()).sum::<usize>();
    // A new search (or one cleared) starts again from the top.
    if q != before || n == 0 {
        hi = None;
    }
    let moved = step != 0 && n > 0;
    if moved {
        let at = hi.map_or(if step > 0 { -1 } else { n as i64 }, |h| h as i64) + step;
        hi = usize::try_from(at.clamp(0, n as i64 - 1)).ok();
    }
    let entered = enter.then(|| groups.iter().flat_map(|(_, cs)| cs).nth(hi.unwrap_or(0)).map(|(c, _)| *c)).flatten();
    if entered.is_some() && !keep_open {
        ui.close();
    }
    ui.data_mut(|d| d.insert_temp(state, (q, hi)));
    CompSearch { groups, hi, moved, entered, query }
}

/// A component menu's rows for what its search `found` (the one Up and Down are on lit); the
/// component clicked (which closes the menu unless `keep_open`).
fn comp_rows<T: Copy>(ui: &mut Ui, found: &CompSearch<T>, checked: &impl Fn(T) -> bool, keep_open: bool) -> Option<T> {
    let t = Tokens::get(ui.ctx());
    if found.groups.is_empty() {
        widgets::label(ui, tr("No matching components"), t.text_tertiary);
        return None;
    }
    let mut picked = None;
    let mut k = 0;
    for (heading, comps) in &found.groups {
        if let Some(h) = heading {
            ui.caption(egui::RichText::new(*h).font(semibold(11.0)).color(t.text_secondary));
        }
        for (c, name) in comps {
            let lit = found.hi == Some(k);
            k += 1;
            let label = if checked(*c) { format!("✓ {name}") } else { (*name).to_string() };
            let resp = crate::right::menu_row_lit(ui, &label, lit);
            if lit && found.moved {
                resp.scroll_to_me(None);
            }
            if resp.clicked() {
                picked = Some(*c);
                if keep_open {
                    // The click took the keyboard from the search: give it back, to type the next one.
                    ui.memory_mut(|m| m.request_focus(found.query));
                } else {
                    ui.close();
                }
            }
        }
    }
    picked
}

fn prop_label(ui: &mut Ui, name: &str, icon: Icon) {
    let t = Tokens::get(ui.ctx());
    let (r, resp) = ui.allocate_exact_size(vec2(84.0, 20.0), Sense::hover());
    icons::paint(ui.painter(), egui::Rect::from_min_size(egui::pos2(r.min.x, r.center().y - 6.0), vec2(12.0, 12.0)), icon, t.icon_secondary);
    let shown = widgets::elide(ui, name, r.width() - 18.0);
    let g = ui.painter().layout_no_wrap(shown.clone(), crate::theme::regular(11.0), t.text_secondary);
    ui.painter().galley(egui::pos2(r.min.x + 18.0, r.center().y - g.size().y / 2.0), g, t.text_secondary);
    if shown != name {
        resp.on_hover_text(name);
    }
}

#[test]
fn swap_to_unused_library_component() {
    use crate::component_swap_default_tests::{centre, click, id, tree};
    use crate::component_swap_search_tests::{key, shown, typed};
    use crate::layers_drag_tests::Ui;
    use figcraft_engine::Session;

    fn card(s: &mut Session, name: &str) -> NodeId {
        let frame = id(s.execute("frame.create", &json!({"name": name, "x": 0, "y": 0, "width": 120, "height": 40})).unwrap());
        s.execute("text.create", &json!({"parent": frame, "x": 4, "y": 4, "text": name, "props": {"name": "Label"}})).unwrap();
        id(s.execute("component.create", &json!({"ids": [frame]})).unwrap())
    }

    let path = std::env::temp_dir().join(format!("figcraft-swap-{}-{:?}.figcraft", std::process::id(), std::thread::current().id()));
    let file = path.with_extension("consumer.figcraft");
    let mut kit = Session::new();
    let remote = card(&mut kit, "Library card");
    let library = kit.execute("library.publish", &json!({})).unwrap();
    kit.execute("file.saveAs", &json!({"path": path})).unwrap();

    let mut s = Session::new();
    let local = card(&mut s, "Local card");
    s.execute("library.add", &json!({"path": path})).unwrap();
    let inst = id(s.execute("instance.create", &json!({"component": local, "x": 300, "y": 150})).unwrap());
    let node = s.doc().unwrap().node(inst).unwrap();
    let position = node.transform;
    let label = node.children[0];
    s.execute("node.set", &json!({"id": label, "props": {"characters": "Edited"}})).unwrap();
    s.execute("select.set", &json!({"ids": [inst]})).unwrap();
    let mut u = Ui::new(s);
    u.ctx.enable_accesskit();
    let combo = tree(&mut u).into_iter().find(|n| n.role() == egui::accesskit::Role::ComboBox && n.value() == Some("Local card")).unwrap();
    click(&mut u, centre(&combo));
    typed(&mut u, "library ca");
    assert!(shown(&mut u, &[], "Library card"));
    key(&mut u, egui::Key::Enter);

    let check = |s: &Session| {
        let doc = s.doc().unwrap();
        let node = doc.node(inst).unwrap();
        assert_eq!(node.transform, position);
        assert_eq!(doc.node(node.children[0]).unwrap().kind.text().unwrap().characters, "Edited");
        let NodeKind::Instance { component, .. } = node.kind else { panic!() };
        component
    };
    let s = &mut u.app.session;
    let main = check(s);
    assert_eq!(figcraft_engine::library::library_source(s.doc().unwrap(), main), Some((library["id"].as_str().unwrap(), remote)));
    s.execute("file.saveAs", &json!({"path": file})).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(check(s), local);
    assert!(!s.doc().unwrap().contains(main));
    let mut reopened = Session::new();
    reopened.execute("file.open", &json!({"path": file})).unwrap();
    assert_eq!(figcraft_engine::library::library_source(reopened.doc().unwrap(), check(&reopened)), Some((library["id"].as_str().unwrap(), remote)));
    let _ = std::fs::remove_file(file);
    let _ = std::fs::remove_file(path);
}
