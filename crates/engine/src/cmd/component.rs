//! Component commands: components, variants, component properties and instances.

use std::collections::{BTreeMap, BTreeSet};

use figcraft_doc::{Document, Node, NodeId, NodeKind, PropDef, VariableType, VariableValue};
use serde_json::{Value, json};

use super::edit::{roots, z_sorted};
use super::{CommandSpec, ok};
use crate::components::{
    OVERRIDE_GROUPS, PROP_BINDING, SLOT, copy_group, create_instance, create_instance_at, default_props, default_variant, exposed_copies,
    find_variant_bound, find_variant_keeping, inside_instance, instances_of, is_slot, keep_text_overrides, malformed_variants, owning_component,
    owning_instance, prop_default_value, rebase_instance, root_instance, set_boolean_default, set_value_default, slot_edited, slot_name, slots_of,
    takes_value, unlink_layers, variant_conflicts, variant_name, variant_options, variant_props, variant_set,
};
use crate::params::{boolean, get, id, id_of, num, req_id, req_num, req_string, req_targets, string, targets};
use crate::{EngineError, Result, Session, bad, spec};

mod instance;
#[cfg(test)]
mod library_main_tests;
mod props;
mod variants;

use instance::{
    clear_slot, detach, make_slot, push_changes, remove_slot, reset_instance, reset_override, reset_slot, restore_main, slot_insert, swap,
};
pub(crate) use instance::{swap_at, swap_instance};
pub use props::check_prop_binding;
use props::{add_prop, bind_prop, delete_prop, edit_prop, set_props};
pub(crate) use props::{apply_prop_bindings, describe_props};
use variants::{add_variant, combine, create_set};
pub(crate) use variants::{adopt_into_sets, adopt_into_sets_sized, fit_set};
pub use variants::{can_add_variant, can_combine_variants, can_create_set};
/// `component.hideWhenPublishing`: the leading `.` of the names of this file's components and
/// sets (those `ids` are or are in), put on or taken off.
fn hide_when_publishing(s: &mut Session, p: &Value) -> Result<Value> {
    use crate::library::{asset_root, hidden_name, with_hidden_name};
    let cmd = "component.hideWhenPublishing";
    let doc = s.doc()?;
    let mut ids: Vec<NodeId> = Vec::new();
    for i in req_targets(cmd, s, p)? {
        let root = asset_root(doc, i).ok_or_else(|| bad(cmd, format!("{i} isn't a component, a component set or a layer in one")))?;
        if doc.is_remote(root) {
            return Err(EngineError::Disabled(cmd.into(), crate::library::READ_ONLY.into()));
        }
        if !ids.contains(&root) {
            ids.push(root);
        }
    }
    let hidden = |doc: &Document, i: &NodeId| doc.node(*i).is_some_and(|n| hidden_name(&n.name));
    let on = boolean(p, "on").unwrap_or_else(|| !ids.iter().all(|i| hidden(doc, i)));
    let doc = s.doc_mut()?;
    for i in &ids {
        let n = doc.get_mut(*i)?;
        n.name = with_hidden_name(&n.name, on);
    }
    Ok(json!({"ids": ids, "hidden": on}))
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        spec!(
            "component.create",
            "Create component",
            "{ids?}  (one frame/group becomes a component; several layers are wrapped in one; one component or component set is refused (Disabled))",
            true,
            create
        ),
        spec!("component.createMultiple", "Create multiple components", "{ids?}", true, |s, p| {
            let ids = req_targets("component.createMultiple", s, p)?;
            let mut out = Vec::new();
            for i in ids {
                let r = create(s, &json!({"ids": [i]}))?;
                out.push(r["id"].clone());
            }
            s.set_selection(out.iter().filter_map(id_of).collect());
            Ok(json!({"ids": out}))
        }),
        spec!(
            "component.createSet",
            "Create component set",
            "{ids? (layers, not components, sets or instances)}  (each becomes a component, wrapped in place in a component set: variants \"Property 1=<name>\" left to right, 20 px around)",
            true,
            create_set
        ),
        spec!(
            "component.combineVariants",
            "Combine as variants",
            "{ids? (main components; none already a variant, a library copy or inside an instance)}  (wraps them in a new component set; two or more names that all hold `/` and no `=` give a set named after their shared first segment, each later segment a variant value: \"Chip/Small/Quiet\" becomes \"Property 1=Small, Property 2=Quiet\"; the set name may hold `,`, but when a value holds `,` or the names have different numbers of segments, they fall back like other names without `=`: \"Property 1=Default\", \"Property 1=VariantN\"; generated property names skip names the components' properties already use)",
            true,
            combine
        ),
        spec!(
            "component.addVariant",
            "Add variant",
            "{id? (component set, variant, or a main component not in a set yet: it becomes a set of itself and the new variant), property?, value?, beside?}  (duplicates the variant; `property`=`value` names the new one; `beside`: true puts the copy next to the variant, named after its first value with \" copy\")",
            true,
            add_variant
        ),
        spec!("instance.create", "Create instance", "{component (component or set: its default variant), x?, y?, parent?}", true, |s, p| {
            let cmd = "instance.create";
            let c = req_id(cmd, p, "component")?;
            let page = s.page()?;
            let parent = crate::params::opt_id(cmd, p, "parent")?.unwrap_or(page);
            let doc = s.doc_mut()?;
            let c = main_of(doc, c).ok_or_else(|| bad(cmd, "`component` must be a component or component set"))?;
            let (x, y) = match (num(p, "x"), num(p, "y")) {
                (Some(x), Some(y)) if x.is_finite() && y.is_finite() => (x, y),
                _ => doc.world_bounds(c).map(|b| (b.x1 + 40.0, b.y0)).unwrap_or((0.0, 0.0)),
            };
            let i = create_instance(doc, c, parent, x, y)?;
            crate::library::count_inserted(doc, &[i]);
            s.set_selection(vec![i]);
            Ok(json!({"id": i}))
        }),
        spec!(
            "instance.place",
            "Place instance",
            "{component, x, y (page point: the instance is centred there, inside the frame under it; auto layout frames insert by position)}",
            true,
            place
        ),
        spec!(
            "component.exposeInstance",
            "Expose nested instance",
            "{id? (an instance inside a main component), exposed? (default true)} — its properties then show on the main's instances",
            true,
            |s, p| {
                let cmd = "component.exposeInstance";
                let id = targets(s, p).first().copied().ok_or_else(|| bad(cmd, "select a nested instance"))?;
                let exposed = boolean(p, "exposed").unwrap_or(true);
                let doc = s.doc_mut()?;
                let ok_target = doc.node(id).is_some_and(|n| matches!(n.kind, NodeKind::Instance { .. }))
                    && owning_component(doc, id).is_some_and(|c| c != id)
                    && !inside_instance(doc, id);
                if !ok_target {
                    return Err(bad(cmd, "only instances nested inside a main component can be exposed"));
                }
                doc.get_mut(id)?.exposed = exposed;
                Ok(json!({"id": id, "exposed": exposed}))
            }
        ),
        spec!(
            "instance.exposed",
            "Exposed nested instances",
            "{id? (instance)} → the nested instance copies whose properties it exposes",
            false,
            |s, p| {
                let id = targets(s, p).first().copied().ok_or_else(|| bad("instance.exposed", "select an instance"))?;
                let doc = s.doc()?;
                let out: Vec<serde_json::Value> =
                    exposed_copies(doc, id).into_iter().filter_map(|c| doc.node(c).map(|n| json!({"id": c, "name": n.name}))).collect();
                Ok(json!({"instances": out}))
            }
        ),
        spec!(
            "component.makeSlot",
            "Make slot",
            "{id? (a frame inside a main component), name? (the slot property's name; the frame's by default), preferred? [component or set ids]}  (its instances take any content there)",
            true,
            make_slot
        ),
        spec!(
            "component.removeSlot",
            "Remove slot",
            "{id? (a slot frame of a main component)}  (instances lose their own content in it)",
            true,
            remove_slot
        ),
        spec!(
            "instance.slotInsert",
            "Insert into slot",
            "{id? (a slot inside an instance, or the instance with `slot`), slot? (slot property name), component, index? (child index; on top when omitted), replace? (clear the slot first)}",
            true,
            slot_insert
        ),
        spec!(
            "instance.resetSlot",
            "Reset slot",
            "{id? (a slot inside an instance, or the instance with `slot`), slot?}  (back to the main's default content)",
            true,
            reset_slot
        ),
        spec!(
            "instance.clearSlot",
            "Clear slot",
            "{id? (a slot inside an instance, or the instance with `slot`), slot?}  (leaves it empty on purpose; instance.resetSlot brings back the main's default content) → {id, changed}",
            true,
            clear_slot
        ),
        spec!(
            "component.hideWhenPublishing",
            "Hide when publishing",
            "{ids? (components, sets or layers in them; default the selection), on? (default: toggle, hiding unless all are hidden)}  keeps them out of the library this file publishes, the way a name starting with `.` or `_` does: hiding puts a `.` before the name, showing takes the leading `.` and `_` away → {ids, hidden}",
            true,
            hide_when_publishing
        ),
        spec!(
            "component.multiEditVariants",
            "Edit matching layers in all variants",
            "{on? (default: toggle)}  while on, an edit to a layer inside a variant also goes to the layers with the same name path in every other variant of its set (only the fields it changed, where the matching layer has them; variants without one are left alone), in the same undo step; what changes the tree (adding, removing, reordering, detaching, swapping, changing a layer's type) stays in its variant. A mode of this file's window, not saved → {on}",
            false,
            |s, p| super::view::toggle(s, p, "component.multiEditVariants")
        ),
        spec!("component.detach", "Detach instance", "{ids?}", true, detach),
        spec!("component.resetInstance", "Reset all changes", "{ids?}", true, reset_instance),
        spec!(
            "component.resetOverride",
            "Reset override",
            "{id?, group? (fills|strokes|segmentStrokes|effects|opacity|visible|name|corners|characters|textStyle|padding|gap|alignment|grids|exports|interactions|size|position|modes|component|props|slot; all when omitted)}",
            true,
            reset_override
        ),
        spec!(
            "component.goToMain",
            "Go to main component",
            "{id?}  selects the instance's main component. Returns {id} and, for a library file on disk, `index` (the tab). For a team library, joins its file with the library's link (its access applies) and returns the collab.join session summary: the file opens in a new tab with the main selected and Return to instance offered, or says the main is no longer in it (collab.peers reports a failed join)",
            false,
            |s, p| {
                let cmd = "component.goToMain";
                let i = targets(s, p).first().copied().ok_or_else(|| bad(cmd, "select an instance"))?;
                let doc = s.doc()?;
                let inst = owning_instance(doc, i).ok_or_else(|| bad(cmd, "not an instance"))?;
                let Some(NodeKind::Instance { component, .. }) = doc.node(inst).map(|n| n.kind.clone()) else {
                    return Err(bad(cmd, "not an instance"));
                };
                if !doc.contains(component) {
                    return Err(EngineError::Disabled(cmd.into(), "the main component was deleted (use component.restoreMain)".into()));
                }
                if let Some((library, key)) = crate::library::library_source(doc, component) {
                    let name = crate::library::library_name(doc, library).to_string();
                    let library = library.to_string();
                    return go_to_library_main(s, inst, &library, &name, key);
                }
                if doc.is_remote(component) {
                    return Err(EngineError::Disabled(
                        cmd.into(),
                        "the main component is a library copy with no link to its library (it came with an imported file): enable that library to reach it"
                            .into(),
                    ));
                }
                let from = s.ds()?.uid;
                super::edit::select_and_page(s, vec![component])?;
                let ds = s.ds_mut()?;
                if let Some(b) = ds.doc.world_bounds(component) {
                    ds.view.fit(b, 2.0);
                }
                s.set_return_point(from, inst);
                Ok(json!({"id": component}))
            }
        ),
        spec!(
            "component.returnToInstance",
            "Return to instance",
            "{}  goes back to the instance the last Go to main component came from: its tab and page, the instance selected and zoomed to. Offered while the main it went to is still the only selection, on that page of that tab; refused once anything else is selected or shown → {id, index}",
            false,
            return_to_instance
        ),
        spec!("component.pushChanges", "Push changes to main component", "{id?}", true, push_changes),
        spec!(
            "component.restoreMain",
            "Restore main component",
            "{id?}  (an instance whose main was deleted becomes the main again, in its place)",
            true,
            restore_main
        ),
        spec!("instance.swap", "Swap instance", "{ids? (instances or empty missing-component frames from .fig import), component}", true, swap),
        spec!(
            "instance.swapAt",
            "Swap instance at point",
            "{component (component or set: its default variant), x, y (page point), nested? (the innermost instance there)}  swaps the instance there (preferring one showing the same component set unless nested; Alt-drop from the Assets panel, nested with Alt+Ctrl / Option+Command); only text layers keep their overrides (by matching names)",
            true,
            swap_at
        ),
        spec!(
            "instance.setProperties",
            "Set instance properties",
            "{ids?, properties {name: value}} (variant properties switch variants)",
            true,
            set_props
        ),
        spec!(
            "component.addProperty",
            "Add component property",
            "{id? (component, set, or a layer inside a component: it gets bound), name, type: boolean|text|instanceSwap|variant|slot, default? (boolean: the bound layer's visibility in the main; without it, the layer's current visibility), layer? (node bound to it; a frame for slots, which without one are defined unassigned for `component.bindProperty` to give a frame later), preferred? (instance swap and slot properties: component or set ids offered first)}",
            true,
            add_prop
        ),
        spec!(
            "component.editProperty",
            "Edit component property",
            "{id? (component or set), name, newName?, default? (variant properties: that variant takes the top-left place; boolean: the main's bound layers show or hide to match), value? + newValue? (rename a variant value), index? (move to this place: a variant property among the variant ones, the variants' names follow; another among the boolean, text, instance swap and slot ones, on every variant), shared? (true: the boolean, text, instance swap or slot property `name`, when a variant property has that name too), preferred? (instance swap and slot properties: component or set ids offered first), minItems? + maxItems? (slot properties: the fewest and most layers an instance's slot takes; 0 or null = no limit), preferredOnly? (slot properties: only instances of the preferred components go in), showEmpty? (slot properties: instances outline the slot while it is empty), fillItems? (slot properties: layers put in fill it across its auto layout direction)}",
            true,
            edit_prop
        ),
        spec!("component.deleteProperty", "Delete component property", "{id? (component or set), name}", true, delete_prop),
        spec!(
            "component.bindProperty",
            "Bind layer to property",
            "{layer?, property (null/\"\" unbinds), field?: visible|characters|mainComponent|slot}",
            true,
            bind_prop
        ),
        spec!("component.properties", "Component properties", "{id? (component, set or instance)}", false, |s, p| {
            let i = targets(s, p).first().copied().ok_or_else(|| bad("component.properties", "select a component or instance"))?;
            Ok(describe_props(s.doc()?, i))
        }),
        spec!(
            "component.list",
            "List components",
            "{} → [{id, name, type, page, instances, folder (the Assets panel's folders: page, frames, slash names), label, library?}]",
            false,
            |s, _| {
                let doc = s.doc()?;
                Ok(Value::Array(
                doc.nodes()
                    .filter(|n| matches!(n.kind, NodeKind::Component { .. } | NodeKind::ComponentSet { .. }))
                    .map(|n| {
                        let (folder, label) = crate::library::asset_folder(doc, n.id);
                        let mut v = json!({"id": n.id, "name": n.name, "type": n.kind.type_name(), "page": doc.page_of(n.id), "instances": instances_of(doc, n.id).len(), "folder": folder, "label": label});
                        if let Some(lib) = crate::library::library_of(doc, n.id) {
                            v["library"] = json!(lib);
                            v["page"] = Value::Null;
                        }
                        v
                    })
                    .collect(),
            ))
            }
        ),
        spec!(
            "component.map",
            "List component dependencies",
            "{} → {components: [{id, name, type, library?, uses: [ids of the components and sets its layers place instances of, nested instances swapped there included], usedBy: [ids], missing: [\"description\" | \"docsUrl\": the documentation it lacks; none for library copies]}]}  (components not in a set and component sets, by name; a variant counts as its set, so a variant nesting another of its set makes the set use itself; designSystem.open shows it)",
            false,
            |s, _| {
                let doc = s.doc()?;
                let rows: Vec<Value> = crate::components::dependency_map(doc)
                    .into_iter()
                    .filter_map(|e| {
                        let n = doc.node(e.id)?;
                        let mut v = json!({"id": e.id, "name": n.name, "type": n.kind.type_name(), "uses": e.uses, "usedBy": e.used_by, "missing": e.missing});
                        if doc.is_remote(e.id) {
                            v["library"] = json!(true);
                        }
                        Some(v)
                    })
                    .collect();
                Ok(json!({"components": rows}))
            }
        ),
    ]
}

/// Where "Return to instance" goes: the instance Go to main component came from (in the tab with
/// uid `tab`), and the main it went to (selected on `page` of the tab with uid `main_tab`).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ReturnPoint {
    tab: u64,
    instance: NodeId,
    main_tab: u64,
    page: NodeId,
    main: NodeId,
}

impl Session {
    /// After Go to main component from `instance` in the tab with uid `from`: the main now
    /// selected in the active tab is the way back's starting point.
    pub(crate) fn set_return_point(&mut self, from: u64, instance: NodeId) {
        self.return_point = self.ds().ok().and_then(|ds| match ds.selection.as_slice() {
            [main] => Some(ReturnPoint { tab: from, instance, main_tab: ds.uid, page: ds.page, main: *main }),
            _ => None,
        });
    }

    /// Whether "Return to instance" is on offer: the main Go to main component went to is still
    /// the only selection, on its page of its tab, and the instance is still in its own tab.
    /// Once the user selects something else or goes elsewhere the way back is gone for good.
    /// With another tab in front it is only not on offer there: that is a window showing one of
    /// its own files while it draws ([`Session::active`] is swapped per window), not navigation,
    /// which the command that switched tabs already ended it for.
    pub fn can_return_to_instance(&mut self) -> bool {
        let Some(r) = &self.return_point else { return false };
        if self.ds().ok().map(|d| d.uid) != Some(r.main_tab) {
            return false;
        }
        let stands = self.return_point_holds(r);
        if !stands {
            self.return_point = None;
        }
        stands
    }

    /// The tab (its uid) whose main "Return to instance" is offered on, while there is a way back.
    pub fn return_to_instance_tab(&self) -> Option<u64> {
        self.return_point.as_ref().map(|r| r.main_tab)
    }

    /// The tab (its uid) "Return to instance" goes back to, while there is a way back.
    pub(crate) fn return_to_instance_target(&self) -> Option<u64> {
        self.return_point.as_ref().map(|r| r.tab)
    }

    /// After a command that ran with the tab with uid `tab_before` in front: the way back ends
    /// when the main's tab no longer has the main alone selected on its page, the instance is
    /// gone, or the command itself brought another tab to the front. A command routed to a
    /// file in the background ([`Session::bring_forward`]) changes none of these.
    pub(crate) fn drop_stale_return_point(&mut self, tab_before: Option<u64>) {
        let shown = self.ds().ok().map(|d| d.uid);
        let Some(r) = &self.return_point else { return };
        let went_elsewhere = shown != tab_before && shown != Some(r.main_tab);
        if went_elsewhere || !self.return_point_holds(r) {
            self.return_point = None;
        }
    }

    /// The active tab's selection just changed ([`Session::set_selection`], as a canvas click
    /// does without a command): when that tab is the main's and the main is no longer its only
    /// selection, the way back is gone for good, whether or not the button is drawn now. A failed
    /// group brings it back with the selection it undoes.
    pub(crate) fn drop_return_point_on_reselect(&mut self) {
        let Some(r) = &self.return_point else { return };
        if self.ds().is_ok_and(|ds| ds.uid == r.main_tab && ds.selection != [r.main]) {
            self.return_point = None;
        }
    }

    /// The main's tab (in front or not) still has the main alone selected on the page Go to main
    /// component went to, and the instance is still in its own tab.
    fn return_point_holds(&self, r: &ReturnPoint) -> bool {
        self.docs.iter().any(|d| d.uid == r.main_tab && d.page == r.page && d.selection == [r.main])
            && self.docs.iter().any(|d| d.uid == r.tab && d.doc.contains(r.instance))
    }

    /// The user left the editor (for Home, or to present): the way back is gone for good, even
    /// though the main is still the selection when they come back.
    pub fn forget_return_to_instance(&mut self) {
        self.return_point = None;
    }
}

/// `component.returnToInstance`: back to the tab and page of the instance Go to main component
/// came from, the instance selected and zoomed to.
fn return_to_instance(s: &mut Session, _: &Value) -> Result<Value> {
    let cmd = "component.returnToInstance";
    let r = s.can_return_to_instance().then(|| s.return_point.take()).flatten().ok_or_else(|| {
        EngineError::Disabled(
            cmd.into(),
            "there is no instance to return to: it is offered after Go to main component, while the main is selected".into(),
        )
    })?;
    let index =
        s.docs.iter().position(|d| d.uid == r.tab).ok_or_else(|| EngineError::Disabled(cmd.into(), "the instance's tab was closed".into()))?;
    // The canvas shown now is the one the instance's tab opens on, so the fit is for its size.
    let viewport = s.ds().map(|d| (d.view.vw, d.view.vh))?;
    s.active = index;
    super::edit::select_and_page(s, vec![r.instance])?;
    let ds = s.ds_mut()?;
    (ds.view.vw, ds.view.vh) = viewport;
    if let Some(b) = ds.doc.world_bounds(r.instance) {
        ds.view.fit(b, 2.0);
    }
    Ok(json!({"id": r.instance, "index": index}))
}

fn go_to_library_main(s: &mut Session, instance: NodeId, library: &str, name: &str, key: NodeId) -> Result<Value> {
    let cmd = "component.goToMain";
    let refuse = |why: String| EngineError::Disabled(cmd.into(), why);
    let path = s
        .doc()?
        .libraries
        .link(library)
        .map(|l| l.path.clone())
        .ok_or_else(|| refuse(format!("the library \"{name}\" was removed from this file")))?;
    if crate::library_server::is_server_link(&path) {
        // Target the published main, not the imported copy in the consuming document.
        let from = s.ds()?.uid;
        return crate::live::join_library_main(s, &path, key, from, instance, name);
    }
    if crate::library_builtin::is_builtin_link(&path) {
        return Err(refuse(format!(
            "the main component is in the built-in library \"{name}\", which can't be edited: detach the instance to change it"
        )));
    }
    if !craft_docpath::is_local(&path) {
        return Err(refuse(format!("{path}: a library is opened only from this computer")));
    }
    if !crate::file_access::exists(&path) {
        return Err(refuse(format!("the library file of \"{name}\" isn't at {path} any more")));
    }
    let (from, viewport) = s.ds().map(|d| (d.uid, (d.view.vw, d.view.vh)))?;
    let opened = super::file::open(s, &json!({"path": path}))?;
    let ds = s.ds_mut()?;
    (ds.view.vw, ds.view.vh) = viewport;
    let doc = &ds.doc;
    let same_library = doc.published.as_ref().is_some_and(|p| p.manifest.id == library);
    let main = doc.node(key).is_some_and(|n| matches!(n.kind, NodeKind::Component { .. } | NodeKind::ComponentSet { .. }));
    if !same_library || !main || doc.is_remote(key) {
        s.message = Some(format!("{name}: the main component isn't in this file any more"));
        return Ok(json!({"id": null, "index": opened["index"]}));
    }
    super::edit::select_and_page(s, vec![key])?;
    let ds = s.ds_mut()?;
    if let Some(b) = ds.doc.world_bounds(key) {
        ds.view.fit(b, 2.0);
    }
    s.set_return_point(from, instance);
    Ok(json!({"id": key, "index": opened["index"]}))
}

/// Place an instance of `component` centred on page point (`x`, `y`), in the frame or auto layout
/// slot under it (`instance.place`).
pub(crate) fn place(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "instance.place";
    let c = req_id(cmd, p, "component")?;
    let pt = figcraft_geom::Point::new(req_num(cmd, p, "x")?, req_num(cmd, p, "y")?);
    let page = s.page()?;
    let doc = s.doc_mut()?;
    let c = main_of(doc, c).ok_or_else(|| bad(cmd, "`component` must be a component or component set"))?;
    let mut slot = crate::drop::slot(doc, page, pt);
    // Never inside its own main component, or one it contains (directly or through others).
    if crate::components::would_contain_itself(doc, c, slot.parent) {
        slot = crate::drop::DropSlot { parent: page, index: None, line: None };
    }
    let (w, h) = doc.node(c).map(|n| (n.width, n.height)).unwrap_or((0.0, 0.0));
    let local = doc.world_transform(slot.parent).inverse() * figcraft_geom::Point::new(pt.x - w / 2.0, pt.y - h / 2.0);
    let i = crate::components::create_instance_at(doc, c, slot.parent, local.x, local.y, slot.index)?;
    crate::library::count_inserted(doc, &[i]);
    s.set_selection(vec![i]);
    Ok(json!({"id": i, "parent": slot.parent}))
}

/// A component to instantiate: the component itself, or a set's default (top-left) variant.
pub(crate) fn main_of(doc: &Document, id: NodeId) -> Option<NodeId> {
    match doc.node(id)?.kind {
        NodeKind::Component { .. } => Some(id),
        NodeKind::ComponentSet { .. } => default_variant(doc, id),
        _ => None,
    }
}

/// Why `component.create` can't make a component of `ids`, if it can't: layers inside an instance,
/// or one layer that already is a component or component set (it would only be wrapped in a second
/// main, #892).
fn create_refusal(doc: &Document, ids: &[NodeId]) -> Option<&'static str> {
    let distinct: Vec<NodeId> = ids.iter().copied().collect::<BTreeSet<_>>().into_iter().collect();
    if distinct.iter().any(|i| inside_instance(doc, *i)) {
        Some("layers inside an instance can't become components")
    } else if let [only] = roots(doc, &distinct).as_slice()
        && doc.node(*only).is_some_and(|n| matches!(n.kind, NodeKind::Component { .. } | NodeKind::ComponentSet { .. }))
    {
        Some("the layer already is a component")
    } else if let [only] = roots(doc, &distinct).as_slice()
        && doc.node(*only).is_some_and(|n| n.repeat_shown().is_some())
    {
        // The group itself would become the component, and components draw no repeat.
        Some("the group has a repeat: apply it or take it off first")
    } else {
        None
    }
}

/// Whether "Create component" is on offer for `ids`: layers that [`create_refusal`] lets through.
pub fn can_create(doc: &Document, ids: &[NodeId]) -> bool {
    !ids.is_empty() && ids.iter().all(|i| doc.contains(*i)) && create_refusal(doc, ids).is_none()
}

/// Whether "Create multiple components" is on offer for `ids`: it makes one component of each
/// layer, so every layer on its own must be one "Create component" takes.
pub fn can_create_multiple(doc: &Document, ids: &[NodeId]) -> bool {
    !ids.is_empty() && ids.iter().all(|i| can_create(doc, &[*i]))
}

fn create(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "component.create";
    let ids = req_targets(cmd, s, p)?;
    let doc = s.doc_mut()?;
    if let Some(why) = create_refusal(doc, &ids) {
        return Err(EngineError::Disabled(cmd.into(), why.into()));
    }
    let ids = z_sorted(doc, &roots(doc, &ids));
    let target = if ids.len() == 1 && ids.first().and_then(|i| doc.node(*i)).is_some_and(|n| matches!(n.kind, NodeKind::Frame | NodeKind::Group)) {
        ids.first().copied().ok_or_else(|| bad(cmd, "nothing selected"))?
    } else {
        // Wrap the layers in a frame first (like Figma); a single layer lends it its name.
        let single_name = if let [only] = ids.as_slice() { doc.node(*only).map(|n| n.name.clone()).filter(|n| !n.is_empty()) } else { None };
        let r = super::structure::specs()
            .into_iter()
            .find(|x| x.id == "object.frameSelection")
            .map(|x| (x.run)(s, &json!({"ids": ids})))
            .ok_or_else(|| EngineError::Other("frame selection unavailable".into()))??;
        let fid = id_of(&r["id"]).ok_or_else(|| EngineError::Other("wrap failed".into()))?;
        let doc = s.doc_mut()?;
        let n = doc.get_mut(fid)?;
        n.fills.clear();
        if let Some(name) = single_name {
            n.name = name;
        }
        fid
    };
    let doc = s.doc_mut()?;
    let n = doc.get_mut(target)?;
    let was_group = matches!(n.kind, NodeKind::Group);
    n.kind = NodeKind::Component { description: String::new(), props: Default::default(), prop_order: Vec::new() };
    // A new component is not the main it was made from.
    n.drop_figma_identity();
    if was_group {
        n.fills.clear();
        n.clip = false;
        n.blend = figcraft_color::BlendMode::PassThrough;
    }
    s.set_selection(vec![target]);
    Ok(json!({"id": target}))
}

/// The name a new component set takes from its first variant: the path before the last '/'
/// ("Button/State=Hover" → "Button"), or a plain name as is ("Button"). A bare "prop=value" name
/// ("State=Default, Size=Small") names no set.
fn set_name_from(variant: &str) -> Option<String> {
    let base = variant.rsplit_once('/').map_or(variant, |(path, _)| path).trim();
    (!base.is_empty() && !base.contains('=')).then(|| base.to_string())
}
