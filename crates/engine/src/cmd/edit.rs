//! Edit menu: undo/redo, clipboard, duplicate/delete, selection commands, find, properties.

use std::collections::{BTreeMap, BTreeSet};

use figcraft_doc::{Document, Effect, ExportSetting, ImageData, LayoutGrid, Node, NodeId, NodeKind};
use figcraft_geom::{Affine, Point};
use serde_json::{Map, Value, json};

use super::{CommandSpec, ok};
use crate::params::{
    blend, boolean, color, fraction_of, get, id, id_of, num, num_or, opt_id, opt_index, paint_of, parse, req_id, req_index, req_num, req_string,
    req_targets, string, targets,
};
use crate::{BatchStep, EngineError, Result, Session, bad, spec};

mod clipboard;
mod css;
pub use css::{has_design_css_prefix, looks_like_design_css};
pub mod design_images;
pub mod generate_vector;
mod paste_shows;
mod props;
pub mod rename_content;
pub mod source_renditions;
pub(crate) use props::font_warnings;
pub(crate) use props::{edit_region_fills, fill_regions};
mod select;
mod vector_clipboard;
pub use vector_clipboard::clipboard_svg;
#[cfg(test)]
mod nudge_rotated_parent_tests;
#[cfg(test)]
mod paste_frames_tests;
#[cfg(test)]
mod select_matching_tests;
#[cfg(test)]
mod vector_clipboard_tests;

pub use clipboard::{
    CLIP_CLOSE, CLIP_OPEN, DesignClipboardMetadata, copy_to_clipboard, design_clipboard_buffer, design_clipboard_file, design_clipboard_metadata,
    paste_into,
};
pub(crate) use clipboard::{apply_copied_props, copied};
use clipboard::{copy, copy_props, copy_props_of, cut, paste, paste_design_layers, paste_over, paste_props, paste_replace};
use props::{
    batch_rename, effect_add, effect_copy, effect_paste, effect_result, find_replace, paint_copy, paint_list, paint_paste, paint_set, pattern_fill,
    reparent, set, stroke_brush, width_profile,
};
use select::{
    hide_others, layers_at, nudge, nudge_size, opacity_keys, select_all, select_area, select_children, select_inverse, select_matching,
    select_matching_variants, select_parent, select_same, select_sibling, toggle, unlock_all,
};
pub use select::{matching_layers, opacity_from_digits};

/// The layer types `node.find` takes, as `NodeKind::type_name` spells them.
const LAYER_TYPES: [&str; 16] = [
    "PAGE",
    "FRAME",
    "GROUP",
    "SECTION",
    "RECTANGLE",
    "ELLIPSE",
    "POLYGON",
    "STAR",
    "LINE",
    "VECTOR",
    "TEXT",
    "BOOLEAN_OPERATION",
    "COMPONENT",
    "COMPONENT_SET",
    "INSTANCE",
    "SLICE",
];

/// Lowercase for `node.find`'s substring filters. Greek final sigma becomes σ on both sides, so a
/// query lowercased on its own (`Σ` to `σ`) still matches a name ending in it (`ΟΣ` to `ος`).
fn fold(s: &str) -> String {
    s.to_lowercase().replace('ς', "σ")
}

fn node_find(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "node.find";
    let filter = |key| -> Result<Option<String>> {
        get(p, key).map(|v| v.as_str().map(fold).ok_or_else(|| bad(cmd, format!("`{key}` must be a string")))).transpose()
    };
    let name = filter("name")?;
    let text = filter("text")?;
    let component = filter("component")?;
    let kind = filter("type")?;
    let orphaned = get(p, "orphaned").map(|v| v.as_bool().ok_or_else(|| bad(cmd, "`orphaned` must be a boolean"))).transpose()?;
    if let Some(kind) = &kind
        && !LAYER_TYPES.iter().any(|t| t.eq_ignore_ascii_case(kind))
    {
        return Err(bad(cmd, format!("unknown type; use one of {}", LAYER_TYPES.join(", "))));
    }
    let limit = match get(p, "limit") {
        None => 100,
        Some(v) => v.as_u64().filter(|n| *n <= 10000).ok_or_else(|| bad(cmd, "`limit` must be an integer from 0 to 10000"))? as usize,
    };
    let asked_root = opt_id(cmd, p, "root")?;
    let root = asked_root.map_or_else(|| s.page(), Ok)?;
    let doc = s.doc()?;
    // Keep one child iterator per ancestor, not a materialised subtree or all pending siblings.
    let mut stack = vec![doc.get(root)?.children.iter()];
    let mut ids = Vec::new();
    let mut total = 0usize;
    while let Some(children) = stack.last_mut() {
        let Some(&id) = children.next() else {
            stack.pop();
            continue;
        };
        let n = doc.get(id)?;
        stack.push(n.children.iter());
        if name.as_ref().is_some_and(|q| !fold(&n.name).contains(q))
            || kind.as_ref().is_some_and(|q| !n.kind.type_name().eq_ignore_ascii_case(q))
            || text.as_ref().is_some_and(|q| !matches!(&n.kind, NodeKind::Text(t) if fold(&t.characters).contains(q)))
            || component.as_ref().is_some_and(
                |q| !matches!(&n.kind, NodeKind::Instance { component, .. } if doc.node(*component).is_some_and(|c| fold(&c.name).contains(q))),
            )
            || orphaned.is_some_and(|want| !matches!(&n.kind, NodeKind::Instance { component, .. } if doc.contains(*component) != want))
        {
            continue;
        }
        total += 1;
        if ids.len() < limit {
            ids.push(id);
        }
    }
    let mut out = json!({"ids": ids, "total": total});
    // Without a root only the page shown was searched: say which, and how many pages were not, so
    // a layer on another page isn't taken for missing (#3930).
    if asked_root.is_none() {
        out["page"] = json!({"id": root, "name": doc.get(root)?.name, "otherPages": doc.pages.len().saturating_sub(1)});
    }
    Ok(out)
}

const HISTORY_PARAMS: &str = "{scope? (\"page\" default: the newest step that changed layers on the page shown (a page deleted while it showed counts there), or only the file (a style, a variable, a setting), taken back on its own when steps on other pages came after it; the page stays shown | \"file\": the file's next step, on whichever page, going there)} → {undone | redone, elsewhere? {id, name, after} (when the page shown has nothing to take back: the page the file's next step is on; after: true when the page's own step waits for a later step on that page: one that changed the same layers, or any later step when it changed styles, variables or settings)}";

/// `edit.undo` / `edit.redo` (`redo`): by default only steps of the page shown (#3421).
fn travel(s: &mut Session, p: &Value, redo: bool) -> Result<Value> {
    let cmd = if redo { "edit.redo" } else { "edit.undo" };
    let page_only = match string(p, "scope").as_deref() {
        None | Some("page") => true,
        Some("file") => false,
        Some(other) => return Err(bad(cmd, format!("unknown scope `{other}` (page|file)"))),
    };
    let done = if redo { s.redo_scoped(page_only)? } else { s.undo_scoped(page_only)? };
    let mut out = if redo { json!({"redone": done}) } else { json!({"undone": done}) };
    if !done
        && page_only
        && let Some((page, after)) = s.page_history_refusal(redo)
    {
        let name = s.doc()?.node(page).map(|n| n.name.clone()).unwrap_or_default();
        out["elsewhere"] = json!({"id": page, "name": name, "after": after});
    }
    Ok(out)
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        spec!("edit.undo", "Undo", HISTORY_PARAMS, false, |s, p| travel(s, p, false)),
        spec!("edit.redo", "Redo", HISTORY_PARAMS, false, |s, p| travel(s, p, true)),
        spec!(
            "edit.delete",
            "Delete",
            "{ids?, closeGaps?} → {deleted, hidden, orphaned? (surviving instances that lost their main)} (closeGaps: the evenly spaced selection the ids belong to; the rest close up and stay selected)",
            true,
            delete
        ),
        spec!(
            "edit.duplicate",
            "Duplicate",
            "{ids?, dx?, dy? (page offset; default: the offset of the last duplicate when ids are its copies, still selected; else top-level frames to the right with a 100 gap, everything else in place), marked? (layers of ids, an evenly spaced row or column: only they are copied, each copy right after its original (below it in a column) and the later layers moved along by its size plus the gap; not with dx/dy), map? (true: also return `map`, each original layer's id, descendants included, → its copy's id), mains? (\"copies\" default | \"instances\": main components and component sets inside the copied layers become instances of the originals, a set's of its default variant, and copied instances of them stay linked to the originals)}  a main component's copy is an instance of it (a variant stays a new variant in its set)",
            true,
            duplicate
        ),
        spec!(
            "edit.duplicateAsInstances",
            "Duplicate as instances",
            "{ids?, dx?, dy?, marked?, map?}  edit.duplicate with mains: \"instances\"",
            true,
            |s, p| duplicate_as("edit.duplicateAsInstances", s, p, true)
        ),
        spec!(
            "edit.copy",
            "Copy",
            "{ids?}  in vector edit mode with points or segments selected (and no ids): just those, the segments touching a selected point, as a temporary vector on the clipboard (one per edited layer) with the edited layer's look, kept at its place on the page; points that touch no segment have nothing to copy, so Copy with only those is refused (Disabled). Returns {copied, segments}",
            false,
            copy
        ),
        spec!(
            "edit.cut",
            "Cut",
            "{ids?}  in vector edit mode with points or segments selected (and no ids): copies them as Copy does, then removes them as Delete does; the path splits in the same layer and edit mode stays on. Returns {cut (layers), segments}. With only lone points (nothing to copy) it is refused (Disabled) and changes nothing, as Copy is; Delete removes lone points",
            true,
            cut
        ),
        spec!(
            "edit.paste",
            "Paste",
            "{parent?, x?, y? (page coordinates of the pasted top-left; give both or neither, one alone is refused), targets? (frame ids: a copy goes into each, placed as a paste into that one frame places it; defaults to the selection when it is two or more such frames and no parent, x or y is given; one copied layer goes into every frame, several are spread over the frames in the copied order, repeating when there are more frames, with the rest in the last frame when there are fewer; one undo step; refused with parent, x or y, or a layer that is not a frame a paste goes into), mains? (\"copies\" default | \"instances\": as edit.duplicate, for layers copied in this file whose mains still exist)}  with one layer selected that takes no layers in, the copy goes just above it in its parent, or on the page where that parent, a frame or a mask around it would hide all of it. In vector edit mode (and no parent): the copied vectors' segments and the outlines of shapes, booleans and lines join the edited vector's network (at x/y when given, else in place), their points selected, as one undo step; layers with no outline (text, images, instances, frames, groups) are skipped and named in `skipped` (present only when some were), and when none has an outline the paste is refused (Disabled), as it is past 500,000 segments in one vector. Returns {ids: [] (always empty: no layer is created), edited (the vector's id), vertices (points added), skipped?}, unlike a paste outside edit mode, which returns the new layers' `ids`; a copied main component pastes as an instance of it within its file (cut ones, and pastes into other files, keep the component)",
            true,
            paste
        ),
        spec!(
            "edit.pasteDesignLayers",
            "Paste design layers",
            "{html (the clipboard's HTML) | data (base64 of the clipboard's design data, at most 256 MB), fileKey? (the Figma file the copy came from, with `data`; `html` carries it in its metadata; without one only a shared library key matches across pastes), imageData? (original imageRef to base64 raster bytes, up to 128 images, 32 MiB each and 96 MiB total), imageRenditions? (source-rendered still PNGs as [{imageRef, filters, data}], keyed by the original SHA-1 and seven archive filter values (source tint and archive contrast units), same limits as imageData), parent?, x?, y?}  layers copied from another design app (a .fig canvas in the clipboard's HTML), read like a .fig file (best effort, with `warnings`), pasted as edit.paste pastes; supplied main components stay editable on the Components page and link to earlier instances by source identity; `missingImages`: the names of pasted layers whose image the clipboard didn't carry (they show the missing-image placeholder)",
            true,
            paste_design_layers
        ),
        spec!(
            "edit.pasteCss",
            "Paste CSS layers",
            "{css, x?, y? (together, page coordinates), center? (center the pasted bounds at x/y)} → {ids, warnings}",
            true,
            css::paste
        ),
        spec!("image.applySourceRenditions", "Apply source image appearances", "{imageRenditions} → {applied}", true, source_renditions::apply),
        spec!(
            "image.matchSourceRenditions",
            "Import source image appearances",
            "{path | data (base64 SVG), includeData? (return matched imageRenditions)} → {matched, applied, unmatched, warnings}",
            true,
            source_renditions::run
        ),
        spec!("edit.pasteOver", "Paste over selection", "{}", true, paste_over),
        spec!(
            "edit.pasteReplace",
            "Paste to replace",
            "{ids?, svg? (SVG markup, as from another app: it replaces the layers instead of the copied layers, which stay copied)}",
            true,
            paste_replace
        ),
        spec!("edit.copyProperties", "Copy properties", "{id?}", false, copy_props),
        spec!("edit.pasteProperties", "Paste properties", "{ids?}", true, paste_props),
        spec!(
            "edit.findReplace",
            "Find and replace",
            "{find, replace? (text layers), layerNames? (bool), scope? (page (default) | all: every page), type? (text | frame | group | section | component | instance | image | shape | vector: only layers of that type), picked? ([result ids]: replace in these results only), select? (default true: the matches on the current page)} → {matches, results: [{id, name, page, pageName, field: text|name, text (the match with context), at (char index of the match in text)}]}",
            true,
            find_replace
        ),
        spec!(
            "edit.setDefaultProperties",
            "Set default properties",
            "{id?}  the layer's fills, strokes, effects, opacity and corners (a text layer's: also its font) become what new rectangles, ellipses, polygons and stars (or, from a text layer, new text) drawn with the tools take → {for: shapes|text, properties}",
            false,
            |s, p| {
                let id = targets(s, p).first().copied().ok_or_else(|| bad("edit.setDefaultProperties", "select a layer"))?;
                let doc = s.doc()?;
                let text = matches!(doc.get(id)?.kind, NodeKind::Text(_));
                let v = copy_props_of(doc, id);
                let kind = if text {
                    s.default_props.text = Some(v.clone());
                    "text"
                } else {
                    s.default_props.shape = Some(v.clone());
                    "shapes"
                };
                Ok(json!({"for": kind, "properties": v}))
            }
        ),
        spec!("select.set", "Select", "{ids: [..]}  (replace the selection)", false, |s, p| {
            let ids = match get(p, "ids") {
                Some(Value::Array(a)) => a.iter().filter_map(id_of).collect(),
                _ => id(p, "id").into_iter().collect(),
            };
            select_and_page(s, ids)?;
            Ok(json!({"selection": s.selection()}))
        }),
        spec!("select.add", "Add to selection", "{ids}", false, |s, p| {
            let mut sel = s.selection();
            for i in targets_param(p) {
                if !sel.contains(&i) {
                    sel.push(i);
                }
            }
            s.set_selection(sel);
            Ok(json!({"selection": s.selection()}))
        }),
        spec!("select.remove", "Remove from selection", "{ids}", false, |s, p| {
            let rm = targets_param(p);
            let sel: Vec<NodeId> = s.selection().into_iter().filter(|i| !rm.contains(i)).collect();
            s.set_selection(sel);
            Ok(json!({"selection": s.selection()}))
        }),
        spec!(
            "select.layersAt",
            "Layers at a point",
            "{x, y (page coordinates)} → {layers: [{id, name, type, depth, locked}]} (every layer under the point, locked ones too, front-most first; locked is true when the layer or an ancestor is locked; what the context menu's Select layer lists)",
            false,
            layers_at
        ),
        spec!("select.all", "Select all", "{}", false, select_all),
        spec!("select.none", "Select none", "{}", false, |s, _| {
            s.set_selection(vec![]);
            if let Ok(ds) = s.ds_mut() {
                ds.text_edit = None;
                ds.vector_edit = None;
            }
            ok()
        }),
        spec!("select.inverse", "Select inverse", "{}", false, select_inverse),
        spec!(
            "select.area",
            "Select area",
            "{x, y, width, height (page units; a marquee from x, y), add? (toggle like a Shift marquee), deep? (the layers wholly inside, nested ones too, like Cmd/Ctrl)} → {selection}; with no box: draw one from the keyboard in the app (arrows move it, Cmd/Ctrl+arrows or Shift+arrows size it, Enter selects, Escape cancels)",
            false,
            select_area
        ),
        spec!("select.children", "Select children", "{}", false, select_children),
        spec!("select.parent", "Select parent", "{}", false, select_parent),
        spec!("select.next", "Select next sibling", "{}", false, |s, _| select_sibling(s, 1)),
        spec!("select.previous", "Select previous sibling", "{}", false, |s, _| select_sibling(s, -1)),
        spec!("select.matching", "Select matching layers", "{}", false, select_matching),
        spec!(
            "select.matchingVariants",
            "Select matching layers in all variants",
            "{} → {selection}  the selected layers inside variants and their matches in the set's other variants (as select.matching); refused unless the first selected layer is inside a variant",
            false,
            select_matching_variants
        ),
        spec!("select.sameFill", "Select same fill", "{}", false, |s, _| select_same(s, |a, b| a.fills == b.fills && !a.fills.is_empty())),
        spec!("select.sameStroke", "Select same stroke", "{}", false, |s, _| select_same(s, |a, b| a.strokes == b.strokes
            && a.stroke == b.stroke
            && !a.strokes.is_empty())),
        spec!("select.sameEffect", "Select same effect", "{}", false, |s, _| select_same(s, |a, b| a.effects == b.effects && !a.effects.is_empty())),
        spec!("select.sameText", "Select same text properties", "{}", false, |s, _| {
            select_same(s, |a, b| matches!((&a.kind, &b.kind), (NodeKind::Text(x), NodeKind::Text(y)) if x.style == y.style))
        }),
        spec!("select.sameFont", "Select same font", "{}", false, |s, _| {
            select_same(
                s,
                |a, b| matches!((&a.kind, &b.kind), (NodeKind::Text(x), NodeKind::Text(y)) if x.style.font_family == y.style.font_family && x.style.font_style == y.style.font_style),
            )
        }),
        spec!("select.sameInstance", "Select same instance", "{}", false, |s, _| {
            select_same(
                s,
                |a, b| matches!((&a.kind, &b.kind), (NodeKind::Instance { component: x, .. }, NodeKind::Instance { component: y, .. }) if x == y),
            )
        }),
        spec!("select.sameProperties", "Select same properties", "{}", false, |s, _| {
            select_same(s, |a, b| {
                a.kind.type_name() == b.kind.type_name()
                    && a.fills == b.fills
                    && a.strokes == b.strokes
                    && a.effects == b.effects
                    && a.corners == b.corners
            })
        }),
        spec!("select.byName", "Select layers by name", "{query, page? (default current; \"all\" for every page)}", false, |s, p| {
            let q = req_string("select.byName", p, "query")?;
            let page = if string(p, "page").as_deref() == Some("all") { None } else { Some(s.page()?) };
            let ids = s.doc()?.find_by_name(&q, page);
            select_and_page(s, ids.clone())?;
            Ok(json!({"selection": ids}))
        }),
        spec!(
            "transform.nudge",
            "Nudge",
            "{dx, dy, big? (use the big nudge amount)} (auto layout children move one place instead: along the flow, between wrapped rows, to the next grid cell, or into the neighbouring nested auto layout frame)",
            true,
            nudge
        ),
        spec!(
            "transform.nudgeSize",
            "Resize by nudge",
            "{dw, dh, big?} (grow or shrink the selection by the nudge amount, top-left fixed)",
            true,
            nudge_size
        ),
        spec!("object.rename", "Rename", "{ids?, name?} (without a name: rename the layer inline in the layers panel)", true, |s, p| {
            let ids = req_targets("object.rename", s, p)?;
            if p.get("name").is_none() {
                s.request_ui("layers.rename", json!({"ids": ids}));
                return ok();
            }
            let name = req_string("object.rename", p, "name")?;
            rename_content::rename(s.doc_mut()?, &ids, &name)?;
            ok()
        }),
        spec!(
            "object.batchRename",
            "Batch rename",
            "{ids?, find? (match; empty: none), regex? (find is a regular expression), replace? (for each match), name? (pattern for the whole name), start? (where $n starts and $N stops; default 1)} codes in replace and name: $& current name (or the match), $` and $' text before and after the match, $1…$9 groups, $n up, $N down, $nnn padded; layers are numbered in stacking order, bottom first",
            true,
            batch_rename
        ),
        spec!(
            "object.renameFromContent",
            "Rename layers",
            "{ids?, list? (only describe the layers), names? ({id: name} or [{id, name}]: apply them, as one undo step, to the layers of ids (or the selection) the rule lets change; others are skipped)} the AI model connected in the Agent tab names the layers and all their descendants from their content; only default names (Frame 12, Rectangle 3) change: names given by hand (object.rename, object.batchRename, node.set), text named after its words and instances stay; refused when no model is connected or it is connected through a command-line agent (which runs with tools of its own setup), and for more than 5000 layers or 1000 to rename",
            false,
            rename_content::rename_from_content
        ),
        generate_vector::spec(),
        spec!("object.toggleVisible", "Show/Hide selection", "{ids?, visible?}", true, |s, p| toggle(s, p, "visible")),
        spec!("object.toggleLock", "Lock/Unlock selection", "{ids?, locked?}", true, |s, p| toggle(s, p, "locked")),
        spec!(
            "object.unlockAll",
            "Unlock all layers",
            "{} → {unlocked: [ids]} (every locked layer on the current page, nested ones too; refused (Disabled) when none is locked)",
            true,
            unlock_all
        ),
        spec!("object.hideOthers", "Hide other layers", "{}", true, hide_others),
        spec!(
            "object.opacityKeys",
            "Opacity from number keys",
            "{digits (\"1\"…\"9\": 10%…90%, \"0\": 100%; two digits: that percentage, \"45\" is 45%), ids?}",
            true,
            opacity_keys
        ),
        spec!("object.removeFill", "Remove fill", "{ids?}", true, |s, p| {
            for i in req_targets("object.removeFill", s, p)? {
                s.doc_mut()?.get_mut(i)?.fills.clear();
            }
            ok()
        }),
        spec!("object.removeStroke", "Remove stroke", "{ids?}", true, |s, p| {
            for i in req_targets("object.removeStroke", s, p)? {
                s.doc_mut()?.get_mut(i)?.strokes.clear();
            }
            ok()
        }),
        spec!("object.swapFillStroke", "Swap fill and stroke", "{ids?}", true, |s, p| {
            for i in req_targets("object.swapFillStroke", s, p)? {
                let n = s.doc_mut()?.get_mut(i)?;
                std::mem::swap(&mut n.fills, &mut n.strokes);
            }
            ok()
        }),
        spec!("layers.collapseAll", "Collapse layers", "{}", false, |s, _| {
            s.request_ui("layers.collapseAll", json!({}));
            ok()
        }),
        spec!("node.set", "Set properties", super::props::KEYS, true, set),
        spec!(
            "node.get",
            "Get layer",
            "{id, depth? (levels of children; default 1, at most 64; 0: the layer alone, with childCount), fields?: [node keys], outline?: bool (not with fields)}",
            false,
            |s, p| {
                let i = req_id("node.get", p, "id")?;
                // The control channel's `node.get` caps its depth the same way.
                let depth = opt_index("node.get", p, "depth")?.unwrap_or(1).min(64);
                let options = crate::inspect::InspectOptions::parse(p).map_err(|e| bad("node.get", e))?;
                Ok(crate::inspect::node_json_with_options(s.doc()?, i, depth, &options))
            }
        ),
        spec!(
            "node.find",
            "Find layers",
            "{root? (strict descendants; default current page), name?, type? (canonical layer type), text?, component? (main component name), orphaned?: bool (instances without a main if true, with a main if false), limit? (0-10000; default 100)}: every filter must match; name, text and component are case-insensitive substrings, type is exact (any case); returns {ids, total, page? {id, name, otherPages} (without root: the page searched, and how many others were not; pass a page id as root to search it)} and does not select",
            false,
            node_find
        ),
        spec!(
            "node.reparent",
            "Move layer into",
            "{ids?, parent, index? (final position among parent's children, bottom first; default top)}; layers moved into a component set become variants, returned as `variants` when wrapped",
            true,
            |s, p| reparent(s, p, "node.reparent", false)
        ),
        spec!(
            "layers.reparent",
            "Move layer into",
            "{ids (in the destination's stored child order), parent, index? (final position among parent's children, bottom first; default top)}",
            true,
            |s, p| reparent(s, p, "layers.reparent", true)
        ),
        spec!("node.reorder", "Reorder layer", "{id, index}", true, |s, p| {
            let i = req_id("node.reorder", p, "id")?;
            let idx = req_index("node.reorder", p, "index")?;
            s.doc_mut()?.reorder(i, idx)?;
            ok()
        }),
        spec!(
            "fill.add",
            "Add fill",
            "{ids?, paint? | color? (default #D9D9D9 or white for frames), replace? (true: it replaces every fill), regions? (a vector's regions by index: their own fills, as the regions selected in edit mode)}",
            true,
            |s, p| paint_list(s, p, true, true)
        ),
        spec!("stroke.add", "Add stroke", "{ids?, paint? | color? (default black), replace? (true: it replaces every stroke)}", true, |s, p| {
            paint_list(s, p, false, true)
        }),
        spec!("fill.remove", "Remove fill", "{ids?, index, regions?}", true, |s, p| paint_list(s, p, true, false)),
        spec!("stroke.remove", "Remove stroke", "{ids?, index}", true, |s, p| paint_list(s, p, false, false)),
        spec!(
            "fill.set",
            "Set fill",
            "{ids?, index?, paint | color, opacity?, visible?, showInExport? (off: exports leave the fill out), blend?, regions? (a vector's regions by index: their own fills, as the regions selected in edit mode)}",
            true,
            |s, p| paint_set(s, p, true)
        ),
        spec!("stroke.set", "Set stroke", "{ids?, index?, paint | color, opacity?, visible?, blend?}", true, |s, p| paint_set(s, p, false)),
        spec!("fill.copy", "Copy fill", "{id?, index? (default the top fill)}", false, |s, p| paint_copy(s, p, true)),
        spec!("fill.paste", "Paste fill", "{ids?, index? (replace the fill there; without: add one), regions?}", true, |s, p| paint_paste(
            s, p, true
        )),
        spec!(
            "stroke.copy",
            "Copy stroke",
            "{id?, index? (default the top stroke)}  its paint and the stroke's weight, alignment, sides, caps, joins and dashes",
            false,
            |s, p| paint_copy(s, p, false)
        ),
        spec!(
            "stroke.paste",
            "Paste stroke",
            "{ids?, index? (replace the stroke there; without: add one)}  the copied stroke's settings come with its paint",
            true,
            |s, p| paint_paste(s, p, false)
        ),
        spec!(
            "fill.pattern",
            "Pattern fill",
            "{source (layer id), ids?, index? (default the top fill), tile? (grid|horizontalHex|verticalHex), scale? (1 = the source's size), spacing? [x, y], align? (start|center|end), opacity?, visible?, blend?}  the source layer tiled; it updates as the source changes",
            true,
            pattern_fill
        ),
        spec!(
            "stroke.widthProfile",
            "Width profile",
            "{ids?, preset? (uniform|wedge|taper|eye|rounded|pinch) | points? [[t (0-1 along each subpath), scale (× stroke weight)], ...]} — none = uniform",
            true,
            width_profile
        ),
        spec!(
            "stroke.brush",
            "Brush",
            "{ids?, preset (taper|ink|ribbon|bristle: stretched along the path; dots|stars|confetti|leaves: scattered along it | null: plain), spacing? (× weight), sizeJitter? (0-1), rotationJitter? (0-1), scatter? (0-4 × weight), seed?, reversed? (true: drawn from the path's end to its start)}  layers without a stroke get a black one",
            true,
            stroke_brush
        ),
        spec!(
            "effect.add",
            "Add effect",
            "{ids?, type? (dropShadow|innerShadow|layerBlur|backgroundBlur|noise|texture|glass|shader), effect? {..}}",
            true,
            effect_add
        ),
        spec!("effect.remove", "Remove effect", "{ids?, index}", true, |s, p| {
            let i = req_index("effect.remove", p, "index")?;
            for id in req_targets("effect.remove", s, p)? {
                // Its bindings go with it; later effects' move down one.
                super::lists::remove_item(s.doc_mut()?.get_mut(id)?, super::lists::BoundList::Effects, i);
            }
            ok()
        }),
        spec!("effect.set", "Set effect", "{ids?, index, effect {..}}", true, |s, p| {
            let i = req_index("effect.set", p, "index")?;
            let e = super::props::effect_from("effect.set", p, "effect")?.ok_or_else(|| bad("effect.set", "`effect` required"))?;
            for id in req_targets("effect.set", s, p)? {
                let n = s.doc_mut()?.get_mut(id)?;
                if let Some(slot) = n.effects.get_mut(i) {
                    *slot = e.clone();
                }
            }
            effect_result(&e)
        }),
        spec!("effect.copy", "Copy effect", "{id?, index? (default the top effect)}", false, effect_copy),
        spec!("effect.paste", "Paste effect", "{ids?, index? (replace the effect there; without: add one)}", true, effect_paste),
        spec!("grid.add", "Add layout grid", "{ids?, grid? {kind: grid|columns|rows, ..}}", true, |s, p| {
            let g: LayoutGrid = parse("grid.add", p, "grid")?.unwrap_or_default();
            for id in req_targets("grid.add", s, p)? {
                s.doc_mut()?.get_mut(id)?.grids.push(g.clone());
            }
            ok()
        }),
        spec!(
            "grid.setTotal",
            "Set layout grid span",
            "{ids?, index, total}  set the total width of centered columns or height of centered rows including interior gutters, keeping the fixed count and gutter",
            true,
            set_grid_total
        ),
        spec!("grid.remove", "Remove layout grid", "{ids?, index}", true, |s, p| {
            let i = req_index("grid.remove", p, "index")?;
            for id in req_targets("grid.remove", s, p)? {
                super::lists::remove_item(s.doc_mut()?.get_mut(id)?, super::lists::BoundList::Grids, i);
            }
            ok()
        }),
        spec!(
            "export.add",
            "Add export setting",
            "{ids?, setting? {size: 2x|512w|512h|{by: scale|width|height, value}, suffix?, format?: png|jpg|svg|pdf|webp|xml (Android Vector Drawable), bleed? (PDF: points, or with a unit: \"3mm\", \"0.125in\", \"9pt\"), cropMarks?, bleedMarks?, cmyk?, outputIntent? (PDF print options; outputIntent: CMYK colour with the profile of its conversion as the output intent), pdfQuality? (PDF: low|medium|high, default medium: how much images are compressed), vdCompat? (XML: bestEffort|exact|ignore),colorProfile? (PNG, JPG and WebP: sameAsFile|srgb|displayP3), quality? (JPG: 1-100, default 90)}} (without a setting: 1x, then one scale step up with an \"@2x\"-style suffix)",
            true,
            |s, p| {
                let cmd = "export.add";
                let setting = get(p, "setting").filter(|v| !v.is_null());
                // Check the setting once before touching any layer.
                let given = setting.map(|v| super::file::export_setting(cmd, ExportSetting::default(), v)).transpose()?;
                for id in req_targets(cmd, s, p)? {
                    let n = s.doc_mut()?.get_mut(id)?;
                    let e = given.clone().unwrap_or_else(|| ExportSetting::next_after(n.exports.last()));
                    n.exports.push(e);
                }
                ok()
            }
        ),
        spec!(
            "export.update",
            "Edit export setting",
            "{ids?, index, size? (2x|512w|512h|{by, value}), suffix?, format? (png|jpg|svg|pdf|webp|xml: Android Vector Drawable), bleed? (PDF: points, or with a unit: \"3mm\", \"0.125in\", \"9pt\"), cropMarks?, bleedMarks?, cmyk?, outputIntent? (PDF print options; outputIntent: CMYK colour with the profile of its conversion as the output intent), pdfQuality? (PDF: low|medium|high, default medium: how much images are compressed), vdCompat? (XML: bestEffort|exact|ignore),colorProfile? (PNG, JPG and WebP: sameAsFile (the document's profile when it exports)|srgb|displayP3; kept when the format changes), quality? (JPG: 1-100), contentsOnly?, includeBoundingBox?, svgOutlineText?, svgIdAttribute?, svgSimplifyStroke?}",
            true,
            |s, p| {
                let cmd = "export.update";
                let i = req_index(cmd, p, "index")?;
                super::file::export_setting(cmd, ExportSetting::default(), p)?;
                for id in req_targets(cmd, s, p)? {
                    let n = s.doc_mut()?.get_mut(id)?;
                    if let Some(e) = n.exports.get_mut(i) {
                        *e = super::file::export_setting(cmd, e.clone(), p)?;
                    }
                }
                ok()
            }
        ),
        spec!("export.remove", "Remove export setting", "{ids?, index}", true, |s, p| {
            let i = req_index("export.remove", p, "index")?;
            for id in req_targets("export.remove", s, p)? {
                let n = s.doc_mut()?.get_mut(id)?;
                if i < n.exports.len() {
                    n.exports.remove(i);
                }
            }
            ok()
        }),
        spec!("command.batch", "Run several commands", "{label?, onError?, commands: [{command, params, as?}]} (one undo step)", false, |s, p| {
            // `continue` rolls back only the failed steps and returns one outcome per step.
            let continue_on_error = match get(p, "onError") {
                None => false,
                Some(Value::String(mode)) if mode == "abort" => false,
                Some(Value::String(mode)) if mode == "continue" => true,
                Some(_) => return Err(bad("command.batch", "`onError` must be \"abort\" or \"continue\"")),
            };
            let label = string(p, "label").unwrap_or_else(|| "Batch".into());
            let cmds: Vec<BatchStep> = match get(p, "commands") {
                Some(Value::Array(a)) => {
                    let mut out = Vec::new();
                    for (i, c) in a.iter().enumerate() {
                        let cmd =
                            c.get("command").and_then(Value::as_str).ok_or_else(|| bad("command.batch", format!("step {i} has no `command`")))?;
                        crate::batch::refuse_unknown_step_keys(i, c)?;
                        let params = c.get("params").cloned().unwrap_or(json!({}));
                        out.push(BatchStep { name: crate::batch::step_name(i, c)?, ..BatchStep::new(cmd, params) });
                    }
                    out
                }
                _ => return Err(bad("command.batch", "`commands` must be an array")),
            };
            Ok(Value::Array(if continue_on_error { s.batch_continue(&label, &cmds)? } else { s.batch(&label, &cmds)? }))
        }),
        spec!("edit.repeat", "Repeat last command", "{}", true, |s, _| {
            let Some((id, p)) = s.last_command.clone().filter(|(id, _)| id != "edit.repeat") else {
                return Err(EngineError::Disabled("edit.repeat".into(), "nothing to repeat".into()));
            };
            let spec = crate::find_command(&id).ok_or_else(|| EngineError::UnknownCommand(id.clone()))?;
            match in_line_repeat(s, &id, &p)? {
                Some(next) => (spec.run)(s, &next),
                None => (spec.run)(s, &p),
            }
        }),
    ]
}

/// Count and interior gaps as drawn by `figcraft_layout::grid_lines`. Auto count depends
/// on the frame and cannot be inverted to a unique band size.
fn centered_bands(g: &LayoutGrid) -> Option<(f64, f64)> {
    if g.align != figcraft_doc::GridAlign::Center || g.kind == figcraft_doc::GridKind::Grid || g.count == 0 {
        return None;
    }
    let count = f64::from(g.count.min(500));
    Some((count, (count - 1.0) * g.gutter.max(0.0)))
}

/// Total span shown beside the per-column width or per-row height.
pub fn grid_total(g: &LayoutGrid) -> Option<f64> {
    let (count, gaps) = centered_bands(g)?;
    let size = if g.size.is_finite() && g.size > 0.0 { g.size } else { 60.0 };
    let total = count * size + gaps;
    total.is_finite().then_some(total)
}

fn set_grid_total(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "grid.setTotal";
    let i = req_index(cmd, p, "index")?;
    let total = req_num(cmd, p, "total")?;
    let field = format!("layoutGrids/{i}/size");
    for id in req_targets(cmd, s, p)? {
        let n = s.doc_mut()?.get_mut(id)?;
        if n.bound.contains_key(&field) {
            return Err(bad(cmd, "the grid size is bound to a variable"));
        }
        let g = n.grids.get_mut(i).ok_or_else(|| bad(cmd, "no grid at this index"))?;
        let (count, gaps) = centered_bands(g).ok_or_else(|| bad(cmd, "choose centered columns or rows with a fixed count"))?;
        let size = (total - gaps) / count;
        if !size.is_finite() || size < 1.0 {
            return Err(bad(cmd, "total must leave at least one pixel per column or row after gutters"));
        }
        g.size = size;
    }
    ok()
}

/// Repeating an in-line duplicate (`marked`) inserts the next copies after the last ones, in the
/// row they joined, rather than marking the stale originals again. It needs those copies still
/// selected and their row whole; otherwise it is refused and nothing changes.
fn in_line_repeat(s: &Session, id: &str, p: &Value) -> Result<Option<Value>> {
    let in_line =
        matches!(id, "edit.duplicate" | "edit.duplicateAsInstances") && get(p, "marked").and_then(Value::as_array).is_some_and(|a| !a.is_empty());
    if !in_line {
        return Ok(None);
    }
    let ds = s.ds()?;
    let last = ds
        .last_duplicate
        .as_ref()
        .filter(|d| !d.row.is_empty() && d.is_selection(&ds.selection) && d.row.iter().all(|i| ds.doc.contains(*i)))
        .ok_or_else(|| EngineError::Disabled("edit.repeat".into(), "select the copies the last in-line duplicate made to repeat it".into()))?;
    let mut next = p.clone();
    next["ids"] = json!(last.row);
    next["marked"] = json!(last.copies);
    Ok(Some(next))
}

fn targets_param(p: &Value) -> Vec<NodeId> {
    match get(p, "ids") {
        Some(Value::Array(a)) => a.iter().filter_map(id_of).collect(),
        _ => id(p, "id").into_iter().collect(),
    }
}

/// Select `ids`, switching to their page if they're elsewhere.
pub fn select_and_page(s: &mut Session, ids: Vec<NodeId>) -> Result<()> {
    let doc = s.doc()?;
    for i in &ids {
        if !doc.contains(*i) {
            return Err(EngineError::NoNode(*i));
        }
    }
    if let Some(first) = ids.first()
        && let Some(pg) = doc.page_of(*first)
        && pg != s.page()?
    {
        // Library copies live outside the pages.
        if !doc.pages.contains(&pg) {
            return Err(EngineError::Disabled("select".into(), format!("{first} isn't on a page (it is a library component)")));
        }
        let ds = s.ds_mut()?;
        ds.page = pg;
        // Leaving the page ends focus view (`dev.focus` keeps its entry view across its own steps).
        ds.end_stale_focus();
    }
    s.set_selection(ids);
    Ok(())
}

/// Top-level selection: drop ids whose ancestor is also selected.
pub fn roots(doc: &Document, ids: &[NodeId]) -> Vec<NodeId> {
    let set: BTreeSet<NodeId> = ids.iter().copied().collect();
    ids.iter().copied().filter(|i| !doc.ancestors(*i).iter().any(|a| set.contains(a))).collect()
}

/// Ids sorted in document (z) order.
pub fn z_sorted(doc: &Document, ids: &[NodeId]) -> Vec<NodeId> {
    if ids.len() < 2 {
        return ids.to_vec();
    }
    let Some(page) = doc.page_of(ids[0]) else { return ids.to_vec() };
    // Siblings already have a stacking order. Copying them need not walk their
    // subtrees or index unrelated layers elsewhere on the page.
    if let Some(parent) = doc.node(ids[0]).and_then(|n| n.parent).and_then(|p| doc.node(p))
        && ids.iter().all(|id| doc.node(*id).is_some_and(|n| n.parent == Some(parent.id)))
    {
        let mut pending = std::collections::HashMap::with_capacity(ids.len());
        for id in ids {
            *pending.entry(*id).or_insert(0) += 1;
        }
        let mut ordered = Vec::with_capacity(ids.len());
        for id in &parent.children {
            if let Some(count) = pending.remove(id) {
                ordered.extend(std::iter::repeat_n(*id, count));
                if pending.is_empty() {
                    return ordered;
                }
            }
        }
    }
    let order: BTreeMap<NodeId, usize> = doc.subtree(page).into_iter().enumerate().map(|(i, id)| (id, i)).collect();
    let mut v = ids.to_vec();
    v.sort_by_key(|i| order.get(i).copied().unwrap_or(usize::MAX));
    v
}

fn delete(s: &mut Session, p: &Value) -> Result<Value> {
    let ids = req_targets("edit.delete", s, p)?;
    // Layers of an evenly spaced selection that stay, and where they go once the gaps close.
    let closing = match get(p, "closeGaps") {
        None | Some(Value::Null) => None,
        Some(Value::Array(a)) => {
            let all = a
                .iter()
                .map(|v| id_of(v).ok_or_else(|| bad("edit.delete", "`closeGaps`: every entry must be a node id")))
                .collect::<Result<Vec<_>>>()?;
            let layout = crate::selection_reorder::ReorderLayout::new(s.doc()?, &all)
                .ok_or_else(|| bad("edit.delete", "`closeGaps` takes a row, column or grid with even gaps"))?;
            let moves = layout.closed_positions(&ids).ok_or_else(|| bad("edit.delete", "the deleted layers must belong to `closeGaps`"))?;
            Some(moves)
        }
        Some(_) => return Err(bad("edit.delete", "`closeGaps` must be an array of node ids")),
    };
    if let Some(moves) = closing {
        let ids: Vec<_> = ids.into_iter().collect::<BTreeSet<_>>().into_iter().collect();
        let doc = s.doc_mut()?;
        for i in &ids {
            doc.remove(*i)?;
        }
        for (id, at) in &moves {
            let now = doc.world_bounds(*id).ok_or_else(|| bad("edit.delete", "layer is no longer available"))?;
            super::arrange::move_world(doc, *id, at.x - now.x0, at.y - now.y0)?;
        }
        s.set_selection(moves.into_iter().map(|(id, _)| id).collect());
        return Ok(json!({"deleted": ids, "hidden": []}));
    }
    let doc = s.doc_mut()?;
    let ids = roots(doc, &ids);
    // A layer inside an instance can't be removed: Delete hides it instead, an override ("Figma
    // will only toggle the layer's visibility instead of removing it", Guide to auto layout).
    let (hidden, ids): (Vec<_>, Vec<_>) = ids.into_iter().partition(|i| crate::assets::components::inside_instance(doc, *i));
    for i in &hidden {
        doc.get_mut(*i)?.visible = false;
    }
    if ids.is_empty() {
        return Ok(json!({"deleted": [], "hidden": hidden}));
    }
    let mut parents = Vec::new();
    for i in &ids {
        if doc.node(*i).is_some_and(Node::is_page) {
            continue;
        }
        if let Some(pn) = doc.node(*i).and_then(|n| n.parent) {
            parents.push(pn);
        }
        doc.remove(*i)?;
    }
    // Select the parent frame like Figma? Figma clears the selection.
    s.set_selection(vec![]);
    Ok(json!({"deleted": ids, "hidden": hidden}))
}

/// Add only instances that still exist after the delete and instance synchronisation.
pub(crate) fn report_orphaned_instances(result: &mut Value, before: &Document, after: &Document) {
    let removed: BTreeSet<_> = after
        .changed_ids(before, usize::MAX)
        .unwrap_or_default()
        .into_iter()
        .filter(|&id| !after.contains(id) && matches!(before.node(id).map(|n| &n.kind), Some(NodeKind::Component { .. })))
        .collect();
    if removed.is_empty() {
        return;
    }
    let orphaned: Vec<_> =
        after.nodes().filter(|n| matches!(&n.kind, NodeKind::Instance { component, .. } if removed.contains(component))).map(|n| n.id).collect();
    if !orphaned.is_empty()
        && let Some(result) = result.as_object_mut()
    {
        result.insert("orphaned".into(), json!(orphaned));
    }
}

/// Layers duplicated last (Duplicate or Alt-drag) and their copies, in the same order. While the
/// copies are the selection, Duplicate places the next copies as far from them as they are from
/// their sources, measured then (their move and turn, not their size): so moving or turning the
/// copies first sets the step.
#[derive(Clone, Debug)]
pub struct Duplicated {
    pub sources: Vec<NodeId>,
    pub copies: Vec<NodeId>,
    /// After an in-line duplicate (`marked`), its row with the copies in it; empty otherwise. Repeat
    /// inserts the next copies after these, and there is no step: one would land on the next layer.
    pub row: Vec<NodeId>,
}

impl Duplicated {
    pub fn is_selection(&self, sel: &[NodeId]) -> bool {
        let set = |v: &[NodeId]| v.iter().copied().collect::<BTreeSet<_>>();
        !self.copies.is_empty() && set(&self.copies) == set(sel)
    }

    /// The step from the sources to the copies, if both are still there and the copies move freely
    /// (an auto layout places its own): the mean move of the copies' own centres in the page frame
    /// (less what a size change shifts them by), and the turn every copy has over its source (zero
    /// unless they all agree, or when a flip differs). A turn is not counted as a move, whether each
    /// copy turned about its own centre or the copies turned together about their shared centre.
    fn step(&self, doc: &Document) -> Option<Step> {
        if !self.row.is_empty() {
            return None;
        }
        let free = self
            .copies
            .iter()
            .all(|c| doc.node(*c).is_some_and(|n| n.child_layout.absolute || n.parent.and_then(|p| doc.node(p)).is_none_or(|p| p.layout.is_none())));
        if !free || self.sources.iter().chain(&self.copies).any(|i| !doc.contains(*i)) {
            return None;
        }
        // A flip reads as a half turn and was not measured: never repeat a turn across one.
        let flips_differ = self
            .sources
            .iter()
            .zip(&self.copies)
            .any(|(s, c)| figcraft_geom::is_flipped(doc.world_transform(*s)) != figcraft_geom::is_flipped(doc.world_transform(*c)));
        let turns: Vec<f64> = self
            .sources
            .iter()
            .zip(&self.copies)
            .map(|(s, c)| {
                let d = figcraft_geom::rotation_degrees(doc.world_transform(*c)) - figcraft_geom::rotation_degrees(doc.world_transform(*s));
                let d = d.rem_euclid(360.0);
                if d > 180.0 { d - 360.0 } else { d }
            })
            .collect();
        let angle = match turns.first() {
            Some(first) if !flips_differ && turns.iter().all(|t| (t - first).abs() < 1e-6) => *first,
            _ => 0.0,
        };
        // Per pair, where the copy's own centre is, less what its size change moved that centre by
        // (a growing edge shifts it, in the source's frame), and where the source's centre is.
        let mut pairs = Vec::new();
        for (s, c) in self.sources.iter().zip(&self.copies) {
            let (sn, cn) = (doc.node(*s)?, doc.node(*c)?);
            let (sw, cw) = (doc.world_transform(*s), doc.world_transform(*c));
            let (ps, pc) = (sw * Point::new(sn.width / 2.0, sn.height / 2.0), cw * Point::new(cn.width / 2.0, cn.height / 2.0));
            let grow = Point::new((cn.width - sn.width) / 2.0, (cn.height - sn.height) / 2.0);
            let shift_in = |x: Affine| x * grow - x * Point::ORIGIN;
            // The order of a turn and a resize isn't recorded. A resize then a turn shifts the centre
            // along the source's axes; a turn then a resize, along the copy's. Take the copy's only
            // when it alone makes this pair's own move zero: a pure resize plus turn, either order,
            // with no move must give no move. Otherwise keep the source's.
            let (by_source, by_copy) = (pc - shift_in(sw), pc - shift_in(cw));
            let still = |q: Point| (q.x - ps.x).hypot(q.y - ps.y) < 1e-6;
            let corrected = if still(by_copy) && !still(by_source) { by_copy } else { by_source };
            pairs.push((ps, corrected));
        }
        // The mean of the residuals, and whether they all agree (the copies fit that reading).
        let fit = |res: &[(f64, f64)]| {
            let n = res.len() as f64;
            let mean = (res.iter().map(|m| m.0).sum::<f64>() / n, res.iter().map(|m| m.1).sum::<f64>() / n);
            let agree = res.iter().all(|m| (m.0 - mean.0).hypot(m.1 - mean.1) < 1e-6);
            (mean, agree)
        };
        // Reading A, each copy turned about its own centre: the residual is the move of its centre.
        let each: Vec<(f64, f64)> = pairs.iter().map(|(ps, pc)| (pc.x - ps.x, pc.y - ps.y)).collect();
        let (mut mv, each_fits) = fit(&each);
        // Reading B, the copies turned together about the sources' centre (as a Rotate on several
        // layers does): the residual is what is left once each source's centre is turned that way.
        // The centre is `turn_centre`, never read from the copies: a turn about another point shifts
        // every residual by the same vector, so where the copies are can't say which point they
        // turned about. Such a turn reads as this one plus a move.
        if angle != 0.0
            && pairs.len() > 1
            && !each_fits
            && let Some(c) = turn_centre(doc, &self.sources)
        {
            let together: Vec<(f64, f64)> = pairs
                .iter()
                .map(|(ps, pc)| {
                    let q = figcraft_geom::translation(figcraft_geom::rotate_about(Affine::translate(ps.to_vec2()), c, angle));
                    (pc.x - q.x, pc.y - q.y)
                })
                .collect();
            let (m, together_fits) = fit(&together);
            if together_fits {
                mv = m;
            }
        }
        let (dx, dy) = mv;
        let step = Step { dx, dy, angle };
        (step.dx.is_finite() && step.dy.is_finite() && step.angle.is_finite() && (dx != 0.0 || dy != 0.0 || angle != 0.0)).then_some(step)
    }
}

/// What Duplicate repeats: the move of the copies' centre in the page frame, turned by `angle` (the
/// last copies' turn carries the move with it), then a turn about the centre of the new copies.
/// Size is not part of it.
#[derive(Clone, Copy, Debug)]
struct Step {
    dx: f64,
    dy: f64,
    angle: f64,
}

/// Where several layers turn, for the step and for its repeat: the centre of their handle box
/// (`selection_box`), the point the Rotate handle and the rotate keys turn a selection about.
/// One layer: its own centre. Several: their bounds centre, or the centre of the box turned
/// with them when they share a rotation. `transform.rotate` without a pivot turns about the
/// bounds centre instead, so its turn of layers that share a rotation repeats as a turn plus
/// a move.
fn turn_centre(doc: &Document, ids: &[NodeId]) -> Option<Point> {
    let q = crate::tools::selection_box(doc, ids)?;
    Some(Point::new(q.iter().map(|c| c.x).sum::<f64>() / 4.0, q.iter().map(|c| c.y).sum::<f64>() / 4.0))
}

/// `mains: "instances"` (#2186): main components copied among the layers become instances of the
/// originals; `"copies"` (the default) keeps them new mains.
pub(super) fn mains_as_instances(cmd: &str, p: &Value) -> Result<bool> {
    match string(p, "mains").as_deref() {
        None | Some("copies") => Ok(false),
        Some("instances") => Ok(true),
        Some(o) => Err(bad(cmd, format!("`mains` is \"copies\" or \"instances\", not {o:?}"))),
    }
}

pub(super) fn duplicate(s: &mut Session, p: &Value) -> Result<Value> {
    let as_instances = mains_as_instances("edit.duplicate", p)?;
    duplicate_as("edit.duplicate", s, p, as_instances)
}

/// Duplicate for `cmd`; with `as_instances`, copied mains become instances of the originals.
fn duplicate_as(cmd: &str, s: &mut Session, p: &Value, as_instances: bool) -> Result<Value> {
    let ids = req_targets(cmd, s, p)?;
    let rename = s.prefs.rename_duplicates;
    let explicit = num(p, "dx").is_some() || num(p, "dy").is_some();
    let ds = s.ds()?;
    let mut marked: Vec<NodeId> = match get(p, "marked") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(a)) => {
            a.iter().map(|v| id_of(v).ok_or_else(|| bad(cmd, "`marked`: every entry must be a node id"))).collect::<Result<_>>()?
        }
        Some(_) => return Err(bad(cmd, "`marked` must be an array of node ids")),
    };
    // One copy per layer, however often it is named.
    marked.sort_unstable();
    marked.dedup();
    // Marked members of an evenly spaced row (or column) duplicate in line: each copy right after
    // its original, the layers after it moved along to keep the gap.
    let smart = if marked.is_empty() {
        None
    } else if explicit {
        return Err(bad(cmd, "marked copies take their place in the row; leave out dx and dy"));
    } else {
        let layout = crate::selection_reorder::ReorderLayout::new(&ds.doc, &ids)
            .ok_or_else(|| bad(cmd, "marked layers duplicate in a row or column with even gaps"))?;
        if !layout.fits_in_line(&ds.doc, &marked) {
            return Err(bad(cmd, "marked layers must be in the selection's row or column"));
        }
        Some(layout)
    };
    let roots_now = z_sorted(&ds.doc, &roots(&ds.doc, if smart.is_some() { &marked } else { &ids }));
    let repeat = ds.last_duplicate.as_ref().filter(|d| !explicit && smart.is_none() && d.is_selection(&roots_now)).and_then(|d| d.step(&ds.doc));
    // The step is rigid, so its move turns with it: a move and a turn repeat round a ring (#2862).
    let repeat_move = repeat.map(|st| figcraft_geom::rotate_about(Affine::IDENTITY, Point::ORIGIN, st.angle) * Point::new(st.dx, st.dy));
    let doc = s.doc_mut()?;
    let row = ids;
    let ids = roots_now;
    let mut out = Vec::new();
    for i in ids.iter().copied() {
        let n = doc.get(i)?;
        let parent = n.parent.ok_or_else(|| bad(cmd, "pages are duplicated with page.duplicate"))?;
        let top_frame = doc.node(parent).is_some_and(Node::is_page) && n.kind.is_frame_like();
        let idx = doc.index_in_parent(i).map(|x| x + 1);
        let w = n.width;
        let nid = crate::components::copy_in_file(doc, i, parent, idx)?;
        let (dx, dy) = match (num(p, "dx"), num(p, "dy")) {
            (Some(dx), dy) => (dx, dy.unwrap_or(0.0)),
            (None, Some(dy)) => (0.0, dy),
            // Top-level frames duplicate to the right with a gap, everything else in place.
            _ if top_frame => (w + 100.0, 0.0),
            _ => (0.0, 0.0),
        };
        match repeat_move {
            Some(m) => super::arrange::move_world(doc, nid, m.x, m.y)?,
            // Placed in line below, once the copy's final size is known.
            None if smart.is_some() => {}
            None => {
                let nn = doc.get_mut(nid)?;
                nn.transform = Affine::translate((dx, dy)) * nn.transform;
            }
        }
        // An instance keeps the name instances get by default.
        if rename && !matches!(doc.get(nid)?.kind, NodeKind::Instance { .. }) {
            let nn = doc.get_mut(nid)?;
            nn.name = bump_name(&nn.name);
        }
        out.push(nid);
    }
    // A repeated turn is about the new copies' centre: one layer's own, several layers' shared one.
    if let Some(st) = repeat.filter(|st| st.angle != 0.0)
        && let Some(c) = turn_centre(doc, &out)
    {
        for nid in out.iter().copied() {
            super::arrange::rotate_world(doc, nid, c, st.angle)?;
        }
    }
    // Board connectors copied with what they join join the copies.
    let mut map = crate::board::copy_map(doc, &ids, &out);
    if as_instances {
        for (copy, instance) in crate::components::mains_to_instances(doc, &map)? {
            out.iter_mut().filter(|c| **c == copy).for_each(|c| *c = instance);
            map.values_mut().filter(|c| **c == copy).for_each(|c| *c = instance);
        }
        map.retain(|_, c| doc.contains(*c));
    }
    // Each copy takes its own size in the row: an instance of a set's default variant may be
    // smaller than the set it was copied from.
    let mut in_line = Vec::new();
    if let Some(layout) = &smart {
        let at = ids.iter().zip(&out).map(|(o, c)| doc.world_bounds(*c).map(|b| (*o, b))).collect::<Option<Vec<_>>>();
        let (moves, placed) = at.as_deref().and_then(|at| layout.duplicate_offsets(at)).ok_or_else(|| bad(cmd, "a copy has no place in the row"))?;
        for (id, by) in &moves {
            super::arrange::move_world(doc, *id, by.x, by.y)?;
        }
        for (o, c) in ids.iter().zip(&out) {
            if let Some((_, by)) = placed.iter().find(|(p, _)| p == o) {
                super::arrange::move_world(doc, *c, by.x, by.y)?;
            }
        }
        in_line = row.into_iter().chain(out.iter().copied()).collect();
    }
    crate::library::count_inserted(doc, &out);
    crate::board::rejoin(doc, &crate::board::copied_items(doc, &map), &map, false);
    s.set_selection(out.clone());
    s.ds_mut()?.last_duplicate = Some(Duplicated { sources: ids, copies: out.clone(), row: in_line });
    if boolean(p, "map") == Some(true) {
        // JSON object keys are strings: each original layer's id → its copy's.
        let map: Map<String, Value> = map.into_iter().map(|(o, c)| (o.to_string(), json!(c))).collect();
        return Ok(json!({"ids": out, "map": map}));
    }
    Ok(json!({"ids": out}))
}

fn bump_name(n: &str) -> String {
    if let Some((base, num)) = n.rsplit_once(' ')
        && let Ok(k) = num.parse::<u64>()
        && let Some(next) = k.checked_add(1)
    {
        return format!("{base} {next}");
    }
    format!("{n} 2")
}
