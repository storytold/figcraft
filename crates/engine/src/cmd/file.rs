//! File menu: documents, save/open, import/export, versions.

use std::sync::Arc;

use base64::Engine as _;
use figcraft_doc::{
    BOARD_PAGE, Document, ExportColorProfile, ExportFormat, ExportSetting, ExportSize, FileKind, LineHeight, Node, NodeId, NodeKind, PdfImageQuality,
    PrintSettings, StyleKind, TextStyle, VdCompat,
};
use figcraft_format::Version;
use serde_json::{Value, json};

use super::{CommandSpec, ok};
use crate::params::{bool_of, boolean, get, id, num, num_or, req_index, req_string, string, targets};
use crate::{DocState, EngineError, Result, Session, bad, spec};

mod app_layout;
mod export;
mod export_html;
pub(crate) mod import_ids;
mod load;
mod open;
mod save;
mod version;

pub use app_layout::{android_conflicts, android_files};
pub(crate) use export::FORBIDDEN_FILE_NAME_CHARS;
#[cfg(test)]
use export::add_member;
pub(super) use export::export_setting;
#[cfg(not(target_arch = "wasm32"))]
pub(super) use export::quality_param;
pub use export::{
    ExportJob, backdrop_layers, clipboard_selection_name, copy_png, copy_svg, design_bytes, drawn_layers, export_area, export_bytes,
    export_bytes_with, export_ids, export_jobs, export_scale, exportable_layers, fig_bytes, frames_pdf, jam_bytes, jobs_for, penpot_bytes,
    safe_file_name,
};
use export::{export, export_frames_pdf, export_layers, pdf_bytes};
use export_html::export_prototype_html;
use load::font_report;
pub use load::{MAX_DOCUMENT_FILE, load, load_bytes, load_path};
#[cfg(test)]
pub(crate) use load::{installed_family, load_fig, sketch_line};
pub(crate) use load::{load_fig_pasted, read_capped, recovered, recovered_from, variables_param, write};
pub use open::MAX_RECENT;
pub use open::RefreshFailure;
#[cfg(test)]
use open::append_pages;
pub(crate) use open::open;
use open::{import, open_recent, refresh, remember_closed, reopen_closed, revert};
pub(crate) use save::save_ends_preview;
#[cfg(not(target_arch = "wasm32"))]
pub use save::{CompletedNativeSave, PreparedNativeSave};
pub use save::{FileSnapshot, can_be_cover, file_bytes, file_bytes_at, is_chosen_cover, thumbnail};
use save::{cancel_saves, color_profile, mark_saved, save, save_as};
pub use version::MAX_AUTOSAVES;
pub(crate) use version::{add_version, keep_in_history, merge_evictions, read_version, unique_id};
use version::{autosave, compare_versions, delete_version, restore_version, save_version, version_index, version_json, version_list};

/// A new file of `kind` in a tab of its own.
fn new_file(s: &mut Session, p: &Value, kind: FileKind) -> Result<Value> {
    let name = string(p, "name").unwrap_or_else(|| if kind == FileKind::Board { "Untitled board" } else { "Untitled" }.into());
    let mut doc = Document::new(name);
    doc.kind = kind;
    // A property of the page from here on: a later change of theme leaves it alone. Boards are
    // light whatever the theme.
    let background = if kind == FileKind::Board { BOARD_PAGE } else { s.new_page_background() };
    for page in doc.pages.clone() {
        if let Some(NodeKind::Page { background: b, .. }) = doc.node_mut(page).map(|n| &mut n.kind) {
            *b = background;
        }
    }
    s.docs.push(DocState::new(doc, None));
    s.active = s.docs.len() - 1;
    Ok(json!({"index": s.active, "kind": kind.id()}))
}

/// File commands shared by the UI, CLI and automation, including conflict-safe saves and refresh.
pub fn specs() -> Vec<CommandSpec> {
    vec![
        spec!("file.new", "New design file", "{name?}", false, |s, p| new_file(s, p, FileKind::Design)),
        spec!(
            "file.newBoard",
            "New board",
            "{name?}  a board: sticky notes, shapes with text, connectors, marker and stamps on a light page",
            false,
            |s, p| new_file(s, p, FileKind::Board)
        ),
        spec!(
            "file.open",
            "Open",
            "{path | data (base64) + name (tells the format; opens as a new unsaved document), variables? (REST: the local variables JSON as an object, JSON text or a path; default `<name>.variables.json` or `variables.json` next to the file), higherFigLimits? (.fig: allow more memory for this open), reload? (a file already open: read it again into its tab, which must have no unsaved changes), whole? (with data: open nothing, and fail, when some of the file's content (images, versions, branches, its published library) couldn't be read)} (.figcraft, .json: FigCraft or REST API file JSON, .fig (best effort), .penpot, .sketch (Sketch 48 or newer, best effort), .xd (Adobe XD, best effort), .svg, .png, .jpg …); REST, .fig, .penpot, .sketch and .xd imports return `warnings`; a file opened anew returns `summary` {name, pages, layers, images} (one that was already open returns its `index`, with `stale: true` when the file changed on disk since the tab read or saved it, or `reloaded: true` after `reload`)",
            false,
            open
        ),
        spec!(
            "file.openRecent",
            "Open recent",
            "{path? | index? (into the list), higherFigLimits? (.fig: allow more memory for this open), clear? (forget them all), remove? (a path: forget that one)}  opens a recent file; a file that no longer exists is dropped from the list. Returns the list, newest first: {files: [{path, name, exists}]} (opening returns what `file.open` does)",
            false,
            open_recent
        ),
        spec!(
            "file.fontReport",
            "Inspect document fonts",
            "{}  list fonts used by text layers, which families are available, and sample layers; under fallbackChars, per installed family and style, the characters it lacks that draw in another font → [{family, style, drawsIn (null when they draw as missing glyphs), kind: gaps|script|emoji, chars, count, layers, layerCount}], and fallbackCharsComplete false when a limit cut that scan short; does not substitute or change the original family names",
            false,
            |s, _| Ok(font_report(s.doc()?))
        ),
        spec!(
            "file.save",
            "Save",
            "{path?, overwrite? (replace what another app wrote to the file since it was opened or saved: without it that save is refused)} (programmatic saves need a path the first time); a .fig path writes an experimental export copy of the shown document with `warnings`, keeping the native path, unsaved changes and version preview",
            false,
            save
        ),
        spec!(
            "file.saveAs",
            "Save as",
            "{path | data: true (no path: returns the file as base64 `data` with its `name`, for a download)} (no extension adds .figcraft); a .fig path writes an experimental export copy of the shown document with `warnings`, keeping the native path, unsaved changes and version preview",
            false,
            save_as
        ),
        spec!(
            "file.markSaved",
            "Mark saved",
            "{}  clears the unsaved changes of the active tab's file and its branch tabs: run it once the file from `file.saveAs {data: true}` was delivered (a refused download keeps them)",
            false,
            mark_saved
        ),
        spec!(
            "file.export",
            "Export",
            "{ids? (default selection, else the page), format? (png|jpg|svg|pdf|webp|xml (an Android Vector Drawable, with `warnings` for what it changed or left out), or fig: the whole file as .fig, experimental, with `warnings` for what was left out; other apps may not open every file; or jam: a board as a FigJam .jam, experimental, its stickies and shapes with text as FigJam's own, other board objects as plain layers, with `warnings` for what was left out or written plainly (a design file is refused); or penpot: the whole file as a Penpot 2.x archive, with warnings for unsupported content; or csv: on a board, the selected table's cells, or a row per selected sticky (Text, Color, Author, Stamps under a header row), quoted per RFC 4180, with `rows`), scale? (default 1) | size? (2x|512w|512h or {by: scale|width|height, value}: a scale, or a width or height in pixels), path? (else returns base64 `data`), bleed? (PDF: points, or with a unit: \"3mm\", \"0.125in\", \"9pt\"), cropMarks?, bleedMarks?, cmyk?, outputIntent? (PDF print options; outputIntent: CMYK colour with the profile of its conversion as the output intent), contentsOnly? (default true; false also draws the layers that show in their area), includeBoundingBox? (true: only the layers' own boxes, cutting off shadows and outside strokes), svgOutlineText? (default true), svgSimplifyStroke? (default true), svgIdAttribute? (SVG ids, XML android:name), pdfQuality? (PDF: low|medium (default)|high: how much images are compressed; page size stays the same, and text and vectors too, except those a layer effect draws into one image with a picture, compressed with it), vdCompat? (XML: bestEffort (default: approximate with a warning)|exact (leave out what can't be exact, with a warning)|ignore (no warnings)), colorProfile? (PNG, JPG and WebP: sameAsFile (default: the document's profile)|srgb|displayP3; colors convert, out-of-gamut ones clip; SVG, XML and RGB PDF output are always sRGB; PDF with cmyk is DeviceCMYK, with outputIntent tagged by its CMYK profile), quality? (JPG: 1-100, default 90)}",
            false,
            export
        ),
        spec!(
            "file.exportLayers",
            "Export layers",
            "{ids? (default the selection, else every layer on the page with export settings), assets? (true: the Inspect tab's assets in and under them instead: layers with export settings, icons as SVG, images as PNG), dir? (folder to write into; else each file comes back as base64 `data`), zip? (no dir: the files come back together as one base64 zip `data` instead), bleed? (PDF: points, or with a unit: \"3mm\", \"0.125in\", \"9pt\"), cropMarks?, bleedMarks?, cmyk?, outputIntent? (PDF print options; outputIntent: CMYK colour with the profile of its conversion as the output intent): for every PDF instead of each setting's own, vdCompat? (bestEffort|exact|ignore: for every XML instead of each setting's own), colorProfile? (sameAsFile|srgb|displayP3: for every PNG, JPG and WebP instead of each setting's own), layout? (flat (default): each layer's own export settings | flutter: PNGs at 1x, 2x and 3x as `name.png`, `2.0x/name.png`, `3.0x/name.png` | ios: an image set per layer, `name.imageset/` with `name.png`, `name@2x.png`, `name@3x.png` and its `Contents.json` | android: `drawable-mdpi|hdpi|xhdpi|xxhdpi|xxxhdpi/name.png` at 1x, 1.5x, 2x, 3x and 4x, or one Vector Drawable `drawable/name.xml` for a layer drawn only by vector shapes (with at least one path), with `warnings`; names in lower snake case starting with a letter, repeats get `_2`; settings not needed, not with `assets`), vectorDrawables? (layout android: default true; false writes PNGs for vector layers too), strict? (true: write nothing and fail, listing why, when an XML file would leave out or change something; refused for an XML file whose vdCompat is ignore), replace? (layout android with dir: true, or a list of the file paths approved, removes, after writing, the other form of each resource written, drawable/name.xml or its density PNGs, which is otherwise refused so Android can't keep using a stale one; listed in `removed`; with a list, finding a file it doesn't name refuses the export; the app asks, then passes the files it listed), replaceStamps? (map of approved relative paths to file generation stamps; when supplied the files must still match before writing)}  every layer once per export setting, named `<layer><suffix>.<format>` (\"@2x\" when a scaled export has no suffix; repeats get \" 2\"; slashes in a layer name make folders). Returns {files: [{name, id, bytes, path | data, warnings (XML only)}], skipped (layers without settings), removed? (replace), data? (zip)}",
            false,
            export_layers
        ),
        spec!(
            "file.exportSvg",
            "Export selection as SVG",
            "{ids?, path?, scale? | size?, contentsOnly?, includeBoundingBox?, svgOutlineText?, svgIdAttribute?, svgSimplifyStroke? (file.export's SVG options)}",
            false,
            |s, p| {
                let mut q = p.clone();
                if let Some(o) = q.as_object_mut() {
                    o.insert("format".into(), json!("svg"));
                }
                export(s, &q)
            }
        ),
        spec!(
            "file.exportFramesPdf",
            "Export frames to PDF",
            "{path?, page? (page id, default the current page), bleed? (PDF: points, or with a unit: \"3mm\", \"0.125in\", \"9pt\"), cropMarks?, bleedMarks?, cmyk?, outputIntent? (PDF print options; outputIntent: CMYK colour with the profile of its conversion as the output intent)}  every top-level frame in reading order, one PDF page each; returns base64 `data` without a path",
            false,
            export_frames_pdf
        ),
        spec!(
            "file.exportPrototypeHtml",
            "Export prototype as HTML",
            "{path?, page? (page id, default the current page)}  one self-contained HTML file that plays the page's prototype in any browser, offline: every visible top-level frame as an image (starting at the first flow, else the first frame), click (mouse down / up), mouse enter and mouse leave interactions that navigate, go back or open a web link, while hovering that shows a frame until the pointer leaves (mouse and pen, not touch), and After delay ones that navigate, go back or open a web link once their screen has shown for the delay (screens change instantly); those of these triggers that set a variable, set a variable mode or have a conditional run all their actions in the page: number, string and boolean variables start at their values in the frame's modes, a conditional runs the first block whose condition holds (the operators of `proto.evaluate`), and the first of its links that acts is followed (mouse down on the press, mouse up on the release, the click only when mouse up did nothing, and from the keyboard all three in that order; while hovering shows the screen its first navigate goes to, and the variables it changed go back when the pointer leaves, but stay when a screen change ends it); key/gamepad interactions navigate, go back or open a web link while their screen is shown: a key or combination the page hears, or a button of a standard-mapped controller read through the browser's Gamepad API while the page has the focus (some browsers block a new tab opened from a controller button), not those with a hold time; a navigate link plays its transition (dissolve, move in/out, push, slide in/out with their direction, duration and easing; smart animate as a dissolve; while hovering shows at once) and going back plays it reversed; returns {frames, warnings (what was left out: other triggers, keys browsers don't report, key holds, delays on mouse triggers, overlays, scrolling, colour variables, layers bound to variables keeping their exported look, smart animate played as dissolve)} and base64 `data` without a path",
            false,
            export_prototype_html
        ),
        spec!(
            "file.exportMarkdown",
            "Export document as Markdown",
            "{id? (a document, or a layer in one; default the selected one), path?}  its Markdown source exactly as written, as a .md file; returns {path, bytes}, or base64 `data` without a path",
            false,
            export::export_markdown
        ),
        spec!(
            "file.import",
            "Import",
            "{path | data (base64) + name, higherFigLimits? (.fig: allow more memory for this import), x?, y?, center? (SVG: centre it on x, y), variables? (REST: the local variables JSON as an object, JSON text or a path), target? (an image: becomes this layer's fill instead of a layer of its own), width? (an image: placed this wide, its height keeping the image's proportions), drag? ([x, y], an image: where a drag from x, y ended; the image takes the box the drag spans at its proportions), files? ([{path | data + name}] in place of one file: placed side by side from x, y in one undo step; returns {ids})}  CSV becomes a board table (warnings when truncated to 50 rows or 20 columns), SVG becomes an editable frame (a group for nonempty artwork with pref.importAssetsAsGroups on; shapes, text, gradients, masks, effects; with `warnings` for what it left out), images become image layers, .figcraft, .penpot, REST API file JSON, .fig, .sketch and .xd pages are appended with their variables and flows (REST, .fig, .penpot, .sketch and .xd: with `warnings`; those return `summary` {name, pages, layers, images} of the file read)",
            true,
            import
        ),
        spec!(
            "file.placeImage",
            "Place image",
            "{path | data, x?, y?, width?, height?, parent?, name?, target?, mode? (as image.place)}",
            true,
            super::create::place_image
        ),
        spec!("file.close", "Close tab", "{index?, force? (discard unsaved changes)}", false, close),
        spec!(
            "file.reopenClosed",
            "Reopen closed tab",
            "{}  open the file of the tab closed last in this session again, on the page and at the view it was left at; again: the one closed before it, and so on. Files open again since are passed over; one that no longer exists is dropped with an error, and one that can't be read now stays on the list to try again. Returns what `file.open` does",
            false,
            reopen_closed
        ),
        spec!(
            "file.refresh",
            "Refresh saved files",
            "{automatic? (false: retry immediately; true: failed replacements wait 30 seconds)}  reload externally changed native files with no local edits, previews, branch tabs or live session; keeps tab identity and view; returns {refreshed: [document uid], errors: [message], conflicts: [message] (files another app saved while their tab has unsaved edits, left unloaded)}",
            false,
            refresh
        ),
        spec!(
            "file.moveTab",
            "Move tab",
            "{from, to (indices among open documents), group? (a tab group's id: the tab joins it; null: it leaves its group; default: it joins the group of the tabs either side, or stays in its own beside one of its tabs)}  a group's tabs stay side by side → {index (where the tab is now)}",
            false,
            |s, p| {
                let from = req_index("file.moveTab", p, "from")?;
                let to = req_index("file.moveTab", p, "to")?;
                if from >= s.docs.len() || to >= s.docs.len() {
                    return Err(bad("file.moveTab", "no such document"));
                }
                let uid = s.docs[from].uid;
                let group = s.move_tab_group(p.get("group"))?;
                if from != to {
                    let active_uid = s.docs.get(s.active).map(|d| d.uid);
                    let doc = s.docs.remove(from);
                    s.docs.insert(to, doc);
                    s.active = active_uid.and_then(|uid| s.docs.iter().position(|d| d.uid == uid)).unwrap_or(0);
                }
                // `null` is meant: it takes the tab out of its group. A tab that stays where it is
                // keeps its group unless one is named.
                if from != to || group.is_some() {
                    s.moved_tab(uid, group);
                }
                Ok(json!({"index": s.docs.iter().position(|d| d.uid == uid).unwrap_or(to)}))
            }
        ),
        spec!(
            "file.recover",
            "Recover file",
            "{path | data (base64: the copy's bytes, as the browser keeps them), file? (the file the copy is of: saving writes there; a tab that shows it with nothing unsaved takes the copy in its place), stamp? (with `file`: the file as the copy's document last read or wrote it, as kept beside the copy; a save refuses to replace what was written to the file since. Default: the file as it is now)}  open a recovery copy (written while the app runs, read back after a crash) as a document with unsaved changes; without `file`, no path: saving asks where → {index}",
            false,
            recover
        ),
        spec!("file.rename", "Rename file", "{name}", true, |s, p| {
            let name = req_string("file.rename", p, "name")?;
            if s.front_is_hosted() {
                return Err(EngineError::Disabled("file.rename".into(), crate::HOSTED_NAME.into()));
            }
            s.doc_mut()?.name = name;
            ok()
        }),
        spec!(
            "file.colorProfile",
            "Color profile",
            "{profile?: srgb|displayP3, convert? (default true: convert colour values so colours keep their appearance — a colour calculation's mix keeps its ends exact and its colours in between move slightly; false: keep the values and reinterpret them)}  without `profile`, returns the current one (and the app opens the dialog). Returns {profile, changed}",
            true,
            color_profile
        ),
        spec!("file.duplicate", "Duplicate file", "{}", false, |s, _| {
            let ds = s.ds()?;
            let mut d = (*ds.doc).clone();
            d.name = format!("{} (Copy)", d.name);
            s.docs.push(DocState::new(d, None));
            s.active = s.docs.len() - 1;
            Ok(json!({"index": s.active}))
        }),
        spec!("file.revert", "Revert to saved", "{}  leave the live session first, if any", false, |s, _| {
            revert(s)?;
            ok()
        }),
        spec!(
            "file.saveVersion",
            "Save to version history",
            "{name?, description?}  snapshot the document into the file's version history (on a branch tab: the branch's own history; kept when the file is saved); returns the version",
            false,
            save_version
        ),
        spec!("file.versionHistory", "Show version history", "{}  opens the panel; returns the versions like `version.list`", false, |s, _| {
            let ds = s.ds()?;
            let list = version_list(ds, 0..ds.versions.len());
            s.request_ui("panel.versionHistory", json!({}));
            Ok(list)
        }),
        spec!(
            "version.list",
            "List versions",
            "{layer?}  the version history, optionally filtered to a layer, oldest first: [{id, index, name, description, time (Unix seconds), auto?, previewing?}]",
            false,
            |s, p| {
                let ds = s.ds()?;
                if get(p, "layer").is_some() {
                    let layer = crate::params::req_id("version.list", p, "layer")?;
                    ds.doc.get(layer)?;
                    Ok(version_list(ds, crate::devcompare::focused_versions(&ds.versions, layer)))
                } else {
                    Ok(version_list(ds, 0..ds.versions.len()))
                }
            }
        ),
        spec!(
            "version.restore",
            "Restore version",
            "{id | index}  replace the design with the version (one undo step; the file name and the comments stay; the design as it was is kept in the history first, unless a version of it was just saved or restored)",
            true,
            restore_version
        ),
        spec!("version.rename", "Rename version", "{id | index, name, description?}  a titled autosave becomes a named version", false, |s, p| {
            const CMD: &str = "version.rename";
            let name = req_string(CMD, p, "name")?;
            if name.trim().is_empty() {
                return Err(bad(CMD, "`name` can't be empty"));
            }
            let ds = s.ds_mut()?;
            let i = version_index(CMD, ds, p)?;
            let description = string(p, "description");
            let v = ds.versions_mut().get_mut(i).ok_or_else(|| bad(CMD, "no such version"))?;
            v.name = figcraft_format::clip(name.trim(), figcraft_format::MAX_VERSION_NAME);
            // A titled autosave is a named version (never dropped to make room).
            v.auto = false;
            if let Some(d) = description {
                v.description = figcraft_format::clip(d.trim(), figcraft_format::MAX_VERSION_DESCRIPTION);
            }
            Ok(version_json(i, v))
        }),
        spec!(
            "version.delete",
            "Delete version",
            "{id | index} | {auto: true, olderThan? (days)}  delete one version (→ {ok: true}), or every autosave (→ {deleted}; only those saved at least `olderThan` days ago, when given; named versions stay)",
            false,
            delete_version
        ),
        spec!(
            "version.preview",
            "View version",
            "{id | index}  show the version on the canvas in place of the document (read-only; `version.restore` keeps it, `version.exitPreview` goes back)",
            false,
            |s, p| {
                let ds = s.ds_mut()?;
                let i = version_index("version.preview", ds, p)?;
                let v = ds.versions.get(i).ok_or_else(|| bad("version.preview", "no such version"))?;
                let (id, name, time, out) = (v.id.clone(), v.name.clone(), v.time, version_json(i, v));
                let doc = read_version(v)?;
                ds.start_preview(&id, &name, time, doc);
                Ok(out)
            }
        ),
        spec!(
            "version.compare",
            "Compare versions",
            "{from (a version id or index from version.list, or \"current\"), to? (the same; default \"current\": the file as it is now, also while a version is shown), show? (open the compare view in the app)} → {name, from: {id, index, name, description, time, auto?} | null (the current file), to: the same, changed, added, removed, modified, truncated, changes: [{id, name, type, change: added|removed|changed, depth (0: a page), layers, properties?: [{section, property, before, after, text}]}]}  every layer that changed from one version to the other, page by page (read-only: nothing is edited)",
            false,
            compare_versions
        ),
        spec!(
            "version.autosave",
            "Autosave version",
            "{}  save an automatic checkpoint when the document has unsaved changes since the last version (with `pref.autoSave` on: changes made since it was opened); the app does this every 30 minutes; keeps the newest 20 autosaves; deferred while a vector edit click that added a point may still be a double-click's first → {saved, version?, deferred?}",
            false,
            autosave
        ),
        spec!("version.exitPreview", "Back to current version", "{}  end a version preview", false, |s, _| {
            Ok(json!({"ended": s.ds_mut()?.end_preview()}))
        }),
        spec!(
            "version.duplicate",
            "Duplicate version",
            "{id | index}  open the version as a new document without its comments; returns its tab `index`",
            false,
            |s, p| {
                let ds = s.ds()?;
                let v = ds.versions.get(version_index("version.duplicate", ds, p)?).ok_or_else(|| bad("version.duplicate", "no such version"))?;
                let mut doc = (*read_version(v)?).clone();
                // The copy carries the design, not the source file's review threads.
                doc.comments.clear();
                doc.name = format!("{} ({})", ds.doc.name, v.name);
                doc.take_dirty();
                s.docs.push(DocState::new(doc, None));
                s.active = s.docs.len() - 1;
                Ok(json!({"index": s.active}))
            }
        ),
        spec!("doc.switch", "Switch document", "{index}", false, |s, p| {
            let i = req_index("doc.switch", p, "index")?;
            if i >= s.docs.len() {
                return Err(bad("doc.switch", "no such document"));
            }
            s.active = i;
            ok()
        }),
        spec!("doc.nextTab", "Next tab", "{}", false, |s, _| cycle_doc(s, 1)),
        spec!("doc.previousTab", "Previous tab", "{}", false, |s, _| cycle_doc(s, -1)),
        spec!(
            "doc.list",
            "List documents",
            "{}  → [{index, id, name, path?, dirty, active}]: `id` names the file in a control or MCP call's `document`; `path` only for the user's own scripts, not AI agents or plugins",
            false,
            |s, _| {
                // Where the files are on disk is the user's: an agent gets their names (#1117).
                let paths = s.agent.is_none();
                Ok(Value::Array(
                    s.docs
                        .iter()
                        .enumerate()
                        .map(|(i, d)| {
                            let mut e = json!({"index": i, "id": d.uid, "name": d.doc.name, "dirty": d.is_dirty(), "active": i == s.active});
                            if paths {
                                e["path"] = json!(d.path);
                            }
                            e
                        })
                        .collect(),
                ))
            }
        ),
        spec!("doc.home", "Home", "{}", false, |s, _| {
            s.request_ui("home", json!({}));
            ok()
        }),
    ]
}

/// [`export_bytes_with`] and what the export changed or left out (Android Vector Drawable only;
/// empty for the other formats). Fills hidden from exports are left out.
pub fn export_file(doc: &Document, ids: &[NodeId], setting: &ExportSetting, scale: f64) -> Result<(Vec<u8>, Vec<String>)> {
    encode_file(&doc.for_export(), ids, setting, scale)
}

/// [`export_file`] with every fill drawn as the canvas draws it, fills hidden from exports
/// included: for what shows the design rather than exporting it (an offline prototype's screens).
fn encode_file(doc: &Document, ids: &[NodeId], setting: &ExportSetting, scale: f64) -> Result<(Vec<u8>, Vec<String>)> {
    let nothing = || EngineError::Disabled("file.export".into(), "nothing to export".into());
    if ids.is_empty() {
        return Err(nothing());
    }
    let drawn = drawn_layers(doc, ids, setting);
    if setting.format.is_vector() {
        figcraft_render::check_export_depth(doc, &drawn).map_err(|e| EngineError::Other(e.to_string()))?;
    }
    let area = export_area(doc, ids, setting).ok_or_else(nothing)?;
    // The layers' own area unless an option or a slice says otherwise.
    let own_area = setting.contents_only
        && !setting.include_bounding_box
        && !ids.iter().any(|i| doc.node(*i).is_some_and(|n| matches!(n.kind, NodeKind::Slice)));
    match setting.format {
        // SVG and RGB PDF colors are sRGB: a Display P3 file exports converted (out-of-gamut colours clip).
        // PDF with `cmyk` converts from those sRGB colors to DeviceCMYK.
        ExportFormat::Svg => {
            let opts = figcraft_svg::SvgOptions {
                include_ids: setting.svg_id_attribute,
                clipboard_name: None,
                outline_text: setting.svg_outline_text,
                simplify_stroke: setting.svg_simplify_stroke,
                bounds: Some(area),
            };
            let svg = figcraft_svg::try_export_svg(&doc.in_srgb(), &drawn, &opts).map_err(|e| match e {
                figcraft_svg::SvgError::Empty => nothing(),
                other => EngineError::Other(other.to_string()),
            })?;
            Ok((svg.into_bytes(), Vec::new()))
        }
        // Android colours are sRGB too.
        ExportFormat::VectorDrawable => {
            let compat = match setting.vd_compat {
                VdCompat::BestEffort => figcraft_vectordrawable::Compat::BestEffort,
                VdCompat::Exact => figcraft_vectordrawable::Compat::Exact,
                VdCompat::Ignore => figcraft_vectordrawable::Compat::Ignore,
            };
            let opts = figcraft_vectordrawable::VdOptions { bounds: Some(area), include_names: setting.svg_id_attribute, compat };
            let out = figcraft_vectordrawable::try_export(&doc.in_srgb(), &drawn, &opts).map_err(|e| match e {
                figcraft_vectordrawable::VdError::Empty => nothing(),
                other => EngineError::Other(other.to_string()),
            })?;
            Ok((out.xml.into_bytes(), out.warnings))
        }
        ExportFormat::Pdf => {
            let doc = &*doc.in_srgb();
            // Frames export one page each; anything else shares one page.
            let all_frames = own_area && ids.iter().all(|i| doc.node(*i).is_some_and(|n| n.kind.is_frame_like()));
            let groups: Vec<Vec<NodeId>> = if all_frames { ids.iter().map(|i| vec![*i]).collect() } else { vec![drawn] };
            Ok((pdf_bytes(doc, &groups, &setting.print, setting.pdf_quality, (!own_area).then_some(area))?, Vec::new()))
        }
        _ => {
            // Layers exported on their own still read the page beneath them for a background blur
            // or glass (#2213); a "contents only" off export already draws the whole page.
            let page = if setting.contents_only { backdrop_layers(doc, ids) } else { Vec::new() };
            let mut pix = figcraft_render::render_area_over(doc, &drawn, &page, area, scale).ok_or_else(|| {
                let (w, h) = figcraft_render::area_pixels(area, scale);
                let max = figcraft_render::MAX_AREA_SIDE;
                EngineError::Other(if w > f64::from(max) || h > f64::from(max) {
                    format!(
                        "{} export is limited to {max} px per side; this one is {w} x {h} px. Use a smaller scale, or export as PDF or SVG",
                        setting.format.label()
                    )
                } else {
                    "render failed".into()
                })
            })?;
            // The render is in the document's profile; the setting's profile converts the pixels
            // (out-of-gamut colors clip) and tags the file.
            let profile = setting.color_profile.resolve(doc.color_profile);
            let conversion = doc.color_profile.conversion_to(profile);
            // JPG has no alpha: the render is flattened over white in the document's profile
            // before the conversion, so translucent pixels match what the document shows.
            if setting.format == ExportFormat::Jpg && !conversion.is_identity() {
                figcraft_render::flatten_over_white(&mut pix);
            }
            conversion.apply_pixels(pix.data_mut());
            let bytes = figcraft_render::encode_export_with(&pix, setting.format, profile, setting.quality());
            Ok((bytes.map_err(EngineError::Other)?, Vec::new()))
        }
    }
}

/// The `colorProfile` `p` passes: sameAsFile, srgb or displayP3 (anything else is an error).
fn color_profile_param(cmd: &str, p: &Value) -> Result<Option<ExportColorProfile>> {
    match get(p, "colorProfile") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_str().and_then(ExportColorProfile::from_key).map(Some).ok_or_else(|| bad(cmd, "colorProfile: sameAsFile|srgb|displayP3")),
    }
}

/// The `vdCompat` `p` passes: bestEffort, exact or ignore (anything else is an error).
fn vd_compat_param(cmd: &str, p: &Value) -> Result<Option<VdCompat>> {
    match get(p, "vdCompat") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_str().and_then(VdCompat::from_key).map(Some).ok_or_else(|| bad(cmd, "vdCompat: bestEffort|exact|ignore")),
    }
}

/// The `pdfQuality` `p` passes: low, medium or high (anything else is an error).
fn pdf_quality_param(cmd: &str, p: &Value) -> Result<Option<PdfImageQuality>> {
    match get(p, "pdfQuality") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_str().and_then(PdfImageQuality::from_key).map(Some).ok_or_else(|| bad(cmd, "pdfQuality: low|medium|high")),
    }
}

/// `file.recover`: a recovery copy as a document with unsaved changes, of the file `file` when
/// given, so saving writes back there and a restored tab of that file is this one (#3470).
fn recover(s: &mut Session, p: &Value) -> Result<Value> {
    let (mut ds, left_out) = match string(p, "data") {
        Some(d) => {
            recovered_from(&base64::engine::general_purpose::STANDARD.decode(d.trim()).map_err(|e| bad("file.recover", format!("`data`: {e}")))?)?
        }
        None => recovered(&req_string("file.recover", p, "path")?)?,
    };
    if let Some(file) = string(p, "file") {
        let stamp = match string(p, "stamp") {
            Some(t) => Some(crate::file_access::Stamp::parse(&t).ok_or_else(|| bad("file.recover", "`stamp` isn't a file stamp kept with a copy"))?),
            None => None,
        };
        let open = s.docs.iter().position(|d| d.path.as_deref().is_some_and(|p| crate::file_access::same_file(p, &file)));
        // Two tabs never write one file: a tab with unsaved changes of its own keeps it.
        if open.is_none_or(|i| !s.docs[i].is_dirty()) {
            ds.path = Some(file.clone());
            ds.note_on_disk();
            // The file the copy's changes were made on: a save then refuses to replace what
            // another app wrote to it since, as it would have in the run that made the copy.
            if stamp.is_some() {
                ds.on_disk = stamp;
            }
            // Images past what is read from one file aren't in the document: saving over the
            // file would delete them there, so it is refused, as for the file opened itself.
            ds = ds.with_images_left_in_file(&file, left_out);
        }
        // A tab showing the file as saved (opened from the command line, say) takes the copy.
        if let Some(i) = open.filter(|_| ds.path.is_some()) {
            ds.uid = s.docs[i].uid;
            s.docs[i] = ds;
            s.active = i;
            return Ok(json!({"index": i}));
        }
    }
    s.docs.push(ds);
    s.active = s.docs.len() - 1;
    Ok(json!({"index": s.active}))
}

fn close(s: &mut Session, p: &Value) -> Result<Value> {
    let i = if get(p, "index").is_none() { s.active } else { req_index("file.close", p, "index")? };
    let Some(ds) = s.docs.get(i) else { return Err(bad("file.close", "no such document")) };
    if ds.hosted {
        return Err(EngineError::Disabled("file.close".into(), crate::HOSTED_CLOSE.into()));
    }
    // A branch tab's edits are in its main file already (which then has unsaved changes).
    if ds.branch_of.is_none() && ds.is_dirty() && !boolean(p, "force").unwrap_or(false) {
        s.request_ui("dialog.unsaved", json!({"index": i}));
        return Err(EngineError::Disabled("file.close".into(), "the document has unsaved changes (pass force: true to discard)".into()));
    }
    let uid = ds.uid;
    // A branch tab's file is its main file's, which stays open.
    let reopenable = ds.path.clone().filter(|_| ds.branch_of.is_none());
    cancel_saves(s, uid);
    let active_uid = s.docs.get(s.active).map(|d| d.uid);
    s.remember_view(i);
    s.remove_tabs(|d| d.uid == uid);
    s.restore_closed(uid);
    if let Some(path) = reopenable {
        remember_closed(s, path);
    }
    // Removing a tab before the active one shifts its index; keep the same document selected.
    s.active = active_uid.and_then(|a| s.docs.iter().position(|d| d.uid == a)).unwrap_or(i.min(s.docs.len().saturating_sub(1)));
    crate::branches::close_tabs(s, uid, None);
    ok()
}

#[cfg(test)]
mod tab_order_tests;

#[cfg(test)]
mod reopen_closed_tests;

/// Ctrl+Tab / Ctrl+Shift+Tab: the next or previous open document, wrapping around.
fn cycle_doc(s: &mut Session, dir: i64) -> Result<Value> {
    let n = s.docs.len() as i64;
    if n == 0 {
        return Err(crate::EngineError::NoDocument);
    }
    s.active = (s.active as i64 + dir).rem_euclid(n) as usize;
    Ok(json!({"index": s.active}))
}

#[cfg(test)]
mod rest_import_tests;

#[cfg(test)]
mod background_save_tests;

#[cfg(test)]
mod staging_write_tests;

#[cfg(test)]
mod thumbnail_tests;

#[cfg(test)]
mod whole_open_tests;

#[cfg(test)]
mod zip_cap_tests;
