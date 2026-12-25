//! The incumbent's main-menu tree with stable FigCraft command ids. A command registered under a
//! catalog id lights up its menu item, and `cargo xtask parity` measures coverage against it.
//!
//! Entries: (menu path, label, command id). `/` separates submenus; a label of `-` is a
//! separator. Shortcuts live in [`crate::keymap`].

pub struct MenuItem {
    pub menu: &'static str,
    pub label: &'static str,
    pub id: &'static str,
}

macro_rules! m {
    ($menu:expr, $label:expr, $id:expr) => {
        MenuItem { menu: $menu, label: $label, id: $id }
    };
}

pub const SEP: &str = "-";

/// Extra search terms the Actions palette reads, by command id: a name a feature had before it was
/// renamed, so people who know the old name still find the command. Never shown.
pub static SEARCH_ALIASES: &[(&str, &str)] = &[("view.devMode", "Dev Mode"), ("designSystem.open", "Component dependencies")];

pub static MENU: &[MenuItem] = &[
    // File
    m!("File", "New design file", "file.new"),
    m!("File", "New board", "file.newBoard"),
    // FigCraft's own: boards and starter templates (not counted by `parity`, like the other items
    // of its own listed in `OWN`).
    m!("File", "New from template…", "file.newFromTemplate"),
    m!("File", "New window", "window.new"),
    m!("File", "Open…", "file.open"),
    m!("File", "Import from file…", "file.import"),
    m!("File", "Place image…", "file.placeImage"),
    m!("File", SEP, ""),
    m!("File", "Save", "file.save"),
    m!("File", "Save as…", "file.saveAs"),
    m!("File", "Save to version history…", "file.saveVersion"),
    m!("File", "Show version history", "file.versionHistory"),
    // FigCraft's own: branches of the file.
    m!("File", "Create branch…", "branch.create"),
    m!("File", SEP, ""),
    // FigCraft's own (live sessions): not in the reference menu, so not counted by `parity`.
    m!("File", "Join live session…", "collab.join"),
    m!("File", "Publish to server…", "collab.publish"),
    m!("File", SEP, ""),
    m!("File", "Export…", "file.export"),
    m!("File", "Export frames to PDF…", "file.exportFramesPdf"),
    // FigCraft's own (in `OWN`): the prototype as one HTML file to open offline.
    m!("File", "Export prototype as HTML…", "file.exportPrototypeHtml"),
    // In `OWN`: the page's Motion timeline as a video (the UI asks where to save it).
    m!("File", "Export animation as MP4…", "motion.export"),
    // In `OWN`: the page's Motion timeline as a GIF (`motion.export {format: "gif"}`; the UI asks
    // where to save it, and for a lower frame rate when the timeline is faster than a GIF plays).
    m!("File", "Export animation as GIF…", "motion.exportGif"),
    // In `OWN`: where the reference menu has it isn't recorded here.
    m!("File", "Export document as Markdown…", "file.exportMarkdown"),
    m!("File", "Export selection as SVG…", "file.exportSvg"),
    m!("File", SEP, ""),
    m!("File", "Duplicate", "file.duplicate"),
    m!("File", "Rename", "file.rename"),
    // FigCraft's own (in `OWN`): the file's link for an agent, as a file tab's menu copies it.
    m!("File", "Copy file ID", "file.copyId"),
    m!("File", "Color profile…", "file.colorProfile"),
    m!("File", "Revert to saved", "file.revert"),
    m!("File", "Close tab", "file.close"),
    // FigCraft's own (in `OWN`): the last closed tabs, one at a time.
    m!("File", "Reopen closed tab", "file.reopenClosed"),
    m!("File", "Open recent", "file.openRecent"),
    // Edit
    m!("Edit", "Undo", "edit.undo"),
    m!("Edit", "Redo", "edit.redo"),
    m!("Edit", SEP, ""),
    m!("Edit/Copy as", "Copy as text", "edit.copyAsText"),
    m!("Edit/Copy as", "Copy as CSS", "edit.copyAsCss"),
    m!("Edit/Copy as", "Copy as SVG", "edit.copyAsSvg"),
    m!("Edit/Copy as", "Copy as PNG", "edit.copyAsPng"),
    m!("Edit/Copy as", "Copy link to selection", "edit.copyLink"),
    m!("Edit", "Cut", "edit.cut"),
    m!("Edit", "Copy", "edit.copy"),
    m!("Edit", "Paste", "edit.paste"),
    m!("Edit", "Paste over selection", "edit.pasteOver"),
    m!("Edit", "Paste to replace", "edit.pasteReplace"),
    m!("Edit", "Duplicate", "edit.duplicate"),
    // FigCraft's own (in `OWN`): a copy whose mains are instances of the originals.
    m!("Edit", "Duplicate as instances", "edit.duplicateAsInstances"),
    m!("Edit", "Delete", "edit.delete"),
    m!("Edit", SEP, ""),
    m!("Edit", "Find and replace…", "edit.findReplace"),
    m!("Edit", "Copy properties", "edit.copyProperties"),
    m!("Edit", "Paste properties", "edit.pasteProperties"),
    m!("Edit", "Pick color", "edit.pickColor"),
    m!("Edit", "Set default properties", "edit.setDefaultProperties"),
    m!("Edit", SEP, ""),
    m!("Edit", "Select all", "select.all"),
    m!("Edit", "Select matching layers", "select.matching"),
    m!("Edit", "Select none", "select.none"),
    m!("Edit", "Select inverse", "select.inverse"),
    m!("Edit/Select all with same", "Fill", "select.sameFill"),
    m!("Edit/Select all with same", "Stroke", "select.sameStroke"),
    m!("Edit/Select all with same", "Effect", "select.sameEffect"),
    m!("Edit/Select all with same", "Text properties", "select.sameText"),
    m!("Edit/Select all with same", "Font", "select.sameFont"),
    m!("Edit/Select all with same", "Instance", "select.sameInstance"),
    m!("Edit/Select all with same", "Properties", "select.sameProperties"),
    // View
    m!("View", "Pixel grid", "view.pixelGrid"),
    m!("View", "Layout grids", "view.layoutGrids"),
    m!("View", "Rulers", "view.rulers"),
    // FigCraft's own (in `OWN`): mode, zoom, layer counts and snapping at a glance.
    m!("View", "Status bar", "view.statusBar"),
    m!("View", "Slices", "view.slices"),
    m!("View", "Comments", "view.comments"),
    m!("View", "Multiplayer cursors", "view.multiplayerCursors"),
    m!("View", SEP, ""),
    m!("View/Outlines", "Show outlines", "view.outlines"),
    m!("View/Outlines", "Show outlines for selection", "view.outlinesSelection"),
    m!("View/Outlines", SEP, ""),
    m!("View/Outlines", "Include hidden layers", "view.outlinesHiddenLayers"),
    m!("View/Outlines", "Include object bounds", "view.outlinesObjectBounds"),
    m!("View", "Pixel preview", "view.pixelPreview"),
    m!("View", "Mask outlines", "view.maskOutlines"),
    m!("View", "Frame outlines", "view.frameOutlines"),
    // FigCraft's own: the canvas shows sRGB, so Display P3 files can mark what it can't show.
    m!("View", "Soft-proof sRGB", "view.proofSrgb"),
    m!("View", SEP, ""),
    m!("View/Panels", "Show/Hide UI", "view.toggleUi"),
    // Not counted by `parity` (in `OWN`).
    m!("View/Panels", "Auto-hide navigation bar", "view.autoHideNavBar"),
    // FigCraft's own: the window fills the screen (F11), for setups that hide the taskbar then.
    m!("View", "Full screen", "view.fullscreen"),
    m!("View/Panels", "Reset panel widths", "view.panelWidths"),
    m!("View/Panels", "Layers", "view.layers"),
    m!("View/Panels", "Assets", "view.assets"),
    m!("View/Panels", "Design", "view.design"),
    m!("View/Panels", "Prototype", "view.prototype"),
    m!("View", SEP, ""),
    m!("View", "Zoom in", "view.zoomIn"),
    m!("View", "Zoom out", "view.zoomOut"),
    m!("View", "Zoom to 100%", "view.zoom100"),
    m!("View", "Zoom to 50%", "view.zoom50"),
    m!("View", "Zoom to 200%", "view.zoom200"),
    m!("View", "Zoom to fit", "view.zoomFit"),
    m!("View", "Zoom to selection", "view.zoomSelection"),
    m!("View", "Zoom to previous frame", "view.prevFrame"),
    m!("View", "Zoom to next frame", "view.nextFrame"),
    m!("View", SEP, ""),
    m!("View", "Previous page", "view.prevPage"),
    m!("View", "Next page", "view.nextPage"),
    m!("View/Theme", "Light", "view.themeLight"),
    m!("View/Theme", "Dark", "view.themeDark"),
    m!("View/Theme", "Follow system", "view.themeSystem"),
    // Object
    m!("Object", "Frame selection", "object.frameSelection"),
    m!("Object", "Group selection", "object.group"),
    m!("Object", "Ungroup selection", "object.ungroup"),
    m!("Object", "Remove frame", "object.removeFrame"),
    m!("Object", "Resize to fit", "object.resizeToFit"),
    m!("Object", SEP, ""),
    m!("Object", "Add auto layout", "layout.add"),
    m!("Object", "Remove auto layout", "layout.remove"),
    m!("Object", "Suggest auto layout", "layout.suggest"),
    m!("Object", SEP, ""),
    m!("Object", "Create component", "component.create"),
    m!("Object", "Create multiple components", "component.createMultiple"),
    m!("Object", "Combine as variants", "component.combineVariants"),
    m!("Object", "Reset all changes", "component.resetInstance"),
    m!("Object", "Detach instance", "component.detach"),
    m!("Object", "Go to main component", "component.goToMain"),
    m!("Object", "Push changes to main component", "component.pushChanges"),
    m!("Object", "Restore main component", "component.restoreMain"),
    m!("Object", SEP, ""),
    m!("Object", "Use as mask", "object.mask"),
    m!("Object", "Release mask", "object.releaseMask"),
    m!("Object", "Set as thumbnail", "object.setThumbnail"),
    // FigCraft's own (in `OWN`): the way into crop mode that the Design panel also offers.
    m!("Object", "Crop image", "image.crop"),
    m!("Object", "Vectorize", "image.vectorize"),
    m!("Object", "Edit in PhotoCraft", "image.editInPhotoCraft"),
    m!("Object", SEP, ""),
    m!("Object", "Bring to front", "arrange.front"),
    m!("Object", "Bring forward", "arrange.forward"),
    m!("Object", "Send backward", "arrange.backward"),
    m!("Object", "Send to back", "arrange.back"),
    m!("Object", SEP, ""),
    m!("Object", "Flip horizontal", "object.flipH"),
    m!("Object", "Flip vertical", "object.flipV"),
    m!("Object", "Rotate 180°", "object.rotate180"),
    m!("Object", "Rotate 90° left", "object.rotateLeft"),
    m!("Object", "Rotate 90° right", "object.rotateRight"),
    m!("Object", SEP, ""),
    m!("Object", "Flatten", "vector.flatten"),
    m!("Object", "Outline stroke", "vector.outlineStroke"),
    m!("Object", "Split vector", "vector.split"),
    m!("Object/Boolean groups", "Union", "bool.union"),
    m!("Object/Boolean groups", "Subtract", "bool.subtract"),
    m!("Object/Boolean groups", "Intersect", "bool.intersect"),
    m!("Object/Boolean groups", "Exclude", "bool.exclude"),
    // FigCraft's own (in `OWN`): the top layer cuts each layer beneath it in a group of its own.
    m!("Object/Boolean groups", "Subtract top layer from each", "bool.subtractEach"),
    m!("Object/Boolean groups", "Intersect each with top layer", "bool.intersectEach"),
    m!("Object/Boolean groups", "Flatten", "bool.flatten"),
    m!("Object", "Rasterize selection", "object.rasterize"),
    m!("Object", SEP, ""),
    m!("Object", "Show/Hide selection", "object.toggleVisible"),
    m!("Object", "Lock/Unlock selection", "object.toggleLock"),
    m!("Object", "Unlock all layers", "object.unlockAll"),
    m!("Object", "Hide other layers", "object.hideOthers"),
    m!("Object", "Collapse layers", "layers.collapseAll"),
    m!("Object", SEP, ""),
    m!("Object", "Remove fill", "object.removeFill"),
    m!("Object", "Remove stroke", "object.removeStroke"),
    m!("Object", "Swap fill and stroke", "object.swapFillStroke"),
    m!("Object", SEP, ""),
    m!("Object", "Rename", "object.rename"),
    m!("Object", "Batch rename…", "object.batchRename"),
    m!("Object", "Move to page", "object.moveToPage"),
    m!("Object/Select layer", "Select children", "select.children"),
    m!("Object/Select layer", "Select parent", "select.parent"),
    m!("Object/Select layer", "Select next sibling", "select.next"),
    m!("Object/Select layer", "Select previous sibling", "select.previous"),
    // Text
    m!("Text", "Bold", "text.bold"),
    m!("Text", "Italic", "text.italic"),
    m!("Text", "Underline", "text.underline"),
    m!("Text", "Strikethrough", "text.strikethrough"),
    m!("Text", "Create link", "text.link"),
    m!("Text", SEP, ""),
    m!("Text", "Bulleted list", "text.bulletList"),
    m!("Text", "Numbered list", "text.numberList"),
    m!("Text", SEP, ""),
    m!("Text/Alignment", "Text align left", "text.alignLeft"),
    m!("Text/Alignment", "Text align center", "text.alignCenter"),
    m!("Text/Alignment", "Text align right", "text.alignRight"),
    m!("Text/Alignment", "Text align justified", "text.alignJustify"),
    m!("Text/Adjust", "Increase font size", "text.sizeUp"),
    m!("Text/Adjust", "Decrease font size", "text.sizeDown"),
    m!("Text/Adjust", "Increase font weight", "text.weightUp"),
    m!("Text/Adjust", "Decrease font weight", "text.weightDown"),
    m!("Text/Adjust", "Increase line height", "text.lineHeightUp"),
    m!("Text/Adjust", "Decrease line height", "text.lineHeightDown"),
    m!("Text/Adjust", "Increase letter spacing", "text.trackingUp"),
    m!("Text/Adjust", "Decrease letter spacing", "text.trackingDown"),
    m!("Text/Case", "Original case", "text.caseOriginal"),
    m!("Text/Case", "Uppercase", "text.caseUpper"),
    m!("Text/Case", "Lowercase", "text.caseLower"),
    m!("Text/Case", "Title case", "text.caseTitle"),
    // "Go to Text > Text direction. Select Left to right or Right to left." (Add right-to-left
    // text); Auto, the way back to detection, is FigCraft's own (in `OWN`).
    m!("Text/Text direction", "Auto", "text.directionAuto"),
    m!("Text/Text direction", "Left to right", "text.directionLtr"),
    m!("Text/Text direction", "Right to left", "text.directionRtl"),
    m!("Text", SEP, ""),
    // FigCraft's own (in `OWN`): math typed into text layers becomes its result.
    m!("Text", "Replace math with result", "text.calculate"),
    m!("Text", "Missing fonts…", "text.missingFonts"),
    // Arrange
    m!("Arrange", "Align left", "align.left"),
    m!("Arrange", "Align horizontal centers", "align.hcenter"),
    m!("Arrange", "Align right", "align.right"),
    m!("Arrange", "Align top", "align.top"),
    m!("Arrange", "Align vertical centers", "align.vcenter"),
    m!("Arrange", "Align bottom", "align.bottom"),
    m!("Arrange", SEP, ""),
    m!("Arrange", "Distribute horizontal spacing", "distribute.horizontal"),
    m!("Arrange", "Distribute vertical spacing", "distribute.vertical"),
    m!("Arrange", "Tidy up", "arrange.tidy"),
    m!("Arrange", SEP, ""),
    m!("Arrange", "Pack horizontal", "arrange.packH"),
    m!("Arrange", "Pack vertical", "arrange.packV"),
    m!("Arrange", SEP, ""),
    m!("Arrange", "Round to pixels", "arrange.roundToPixels"),
    // Vector
    m!("Vector", "Join selection", "vector.join"),
    m!("Vector", "Smooth join selection", "vector.smoothJoin"),
    m!("Vector", "Delete and heal selection", "vector.deleteHeal"),
    m!("Vector", "Simplify vector", "vector.simplify"),
    m!("Vector", "Reverse path direction", "vector.reverse"),
    m!("Vector", "Offset path", "vector.offset"),
    // Plugins
    m!("Plugins", "Run last plugin", "plugins.runLast"),
    m!("Plugins", "Manage plugins…", "plugins.manage"),
    m!("Plugins/Development", "Import plugin from manifest…", "plugin.import"),
    // Preferences
    m!("Preferences", "Snap to geometry", "view.snapGeometry"),
    m!("Preferences", "Snap to objects", "view.snapObjects"),
    m!("Preferences", "Snap to pixel grid", "view.snapPixel"),
    m!("Preferences", "Keep tool selected after use", "pref.keepTool"),
    m!("Preferences", "Highlight layers on hover", "pref.highlightHover"),
    m!("Preferences", "Rename duplicated layers", "pref.renameDuplicates"),
    m!("Preferences", "Show dimensions on objects", "pref.showDimensions"),
    m!("Preferences", "Use number keys for opacity", "pref.numberKeysOpacity"),
    // FigCraft's own (in `OWN`): only the outline follows a drag, for heavy files.
    m!("Preferences", "Redraw layers while dragging", "pref.liveDrag"),
    m!("Preferences", "Nudge amount…", "pref.nudge"),
    m!("Preferences", "Preferences…", "app.preferences"),
    // Libraries
    m!("Libraries", "Open libraries", "libraries.open"),
    m!("Libraries", "Publish library…", "libraries.publish"),
    m!("Libraries", "Hide when publishing", "component.hideWhenPublishing"),
    // Help
    m!("Help", "Getting started", "help.gettingStarted"),
    m!("Help", "Keyboard shortcuts", "help.shortcuts"),
    m!("Help", "Help page", "help.page"),
    m!("Help", "About FigCraft", "help.about"),
    // Toolbar
    m!("Tools", "Move", "tool.move"),
    m!("Tools", "Scale", "tool.scale"),
    m!("Tools", "Hand", "tool.hand"),
    m!("Tools", "Frame", "tool.frame"),
    m!("Tools", "Section", "tool.section"),
    m!("Tools", "Slice", "tool.slice"),
    m!("Tools", "Rectangle", "tool.rectangle"),
    m!("Tools", "Line", "tool.line"),
    m!("Tools", "Arrow", "tool.arrow"),
    m!("Tools", "Ellipse", "tool.ellipse"),
    m!("Tools", "Polygon", "tool.polygon"),
    m!("Tools", "Star", "tool.star"),
    m!("Tools", "Pen", "tool.pen"),
    m!("Tools", "Pencil", "tool.pencil"),
    m!("Tools", "Text", "tool.text"),
    // In `OWN`: where the reference menu has it isn't recorded here.
    m!("Tools", "Document", "tool.document"),
    m!("Tools", "Comment", "tool.comment"),
    m!("Tools", "Annotation", "tool.annotation"),
    m!("Tools", "Shape builder", "tool.shapeBuilder"),
    m!("Tools", "Actions", "app.actions"),
];

/// Items that are real commands (not separators).
pub fn items() -> impl Iterator<Item = &'static MenuItem> {
    MENU.iter().filter(|m| m.label != SEP)
}

/// Items the parity count leaves out (as it does the `collab.` ones): FigCraft's own, and the
/// navigation bar's auto-hide and the document tool and export, whose places in the reference menu
/// aren't recorded here.
const OWN: [&str; 21] = [
    "edit.duplicateAsInstances",
    "bool.subtractEach",
    "bool.intersectEach",
    "file.reopenClosed",
    "file.copyId",
    "file.exportPrototypeHtml",
    "file.newFromTemplate",
    "file.newBoard",
    "help.gettingStarted",
    "text.missingFonts",
    "text.calculate",
    "image.crop",
    "image.editInPhotoCraft",
    "text.directionAuto",
    "view.autoHideNavBar",
    "view.statusBar",
    "pref.liveDrag",
    "tool.document",
    "file.exportMarkdown",
    "motion.export",
    "motion.exportGif",
];

/// Coverage: (implemented, total, missing ids). `extra` lists ids implemented by the UI layer.
pub fn parity(extra: &[&str]) -> (usize, usize, Vec<&'static str>) {
    let mut done = 0;
    let mut missing = Vec::new();
    let mut total = 0;
    for m in items().filter(|m| !m.id.starts_with("collab.") && !OWN.contains(&m.id)) {
        total += 1;
        if crate::find_command(m.id).is_some() || extra.contains(&m.id) {
            done += 1;
        } else {
            missing.push(m.id);
        }
    }
    (done, total, missing)
}

/// The default shortcut for a command id on this platform (notation of [`crate::keymap`]).
pub fn shortcut(id: &str) -> Option<&'static str> {
    crate::keymap::primary(id, crate::keymap::Platform::current())
}

/// RFC-0052 hand marks for counted catalog ids that aren't in the engine registry:
/// `(id, headless, reach, why)`.
///
/// `headless` is `no` or `partial`; `reach` is `window` (needs a desktop window, dialog or pointer),
/// `os` (needs an OS service the engine doesn't wrap) or `engine-gap` (could be an engine command,
/// isn't one yet). `yes` is never written here: an id is `yes` only when [`crate::find_command`] has
/// it, the registry `figcraft-cli` and the MCP server load. The UI-layer ids that `cargo xtask parity`
/// passes as `extra` light up a menu item but are not `yes`. An unmarked id is `unknown`.
pub const HEADLESS: &[(&str, &str, &str, &str)] = &[
    ("edit.copyAsSvg", "partial", "os", "`file.exportSvg` writes the same SVG to a file; the clipboard is the OS's"),
    ("edit.copyAsPng", "partial", "os", "`file.export` writes the PNG to a file; the clipboard is the OS's"),
    ("edit.copyAsCss", "partial", "os", "`inspect.code` with `language: css` returns the same CSS; the clipboard is the OS's"),
    ("edit.copyAsText", "no", "os", "puts the selected layers' text on the OS clipboard"),
    ("edit.copyLink", "no", "os", "puts a `figcraft://` link on the OS clipboard"),
];

/// One counted catalog item's RFC-0052 value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeadlessRow {
    pub id: &'static str,
    pub label: &'static str,
    pub value: &'static str,
    pub reach: Option<&'static str>,
    pub why: &'static str,
}

/// The `headless:` value of `id`: `yes` when `in_engine`, else its mark, else `unknown`.
pub fn headless_of(
    id: &str,
    in_engine: bool,
    marks: &[(&'static str, &'static str, &'static str, &'static str)],
) -> (&'static str, Option<&'static str>, &'static str) {
    if in_engine {
        return ("yes", None, "");
    }
    marks.iter().find(|m| m.0 == id).map_or(("unknown", None, ""), |m| (m.1, Some(m.2), m.3))
}

/// Every item [`parity`] counts, with its `headless:` value from the engine registry and [`HEADLESS`].
pub fn headless_rows() -> Vec<HeadlessRow> {
    items()
        .filter(|m| !m.id.starts_with("collab.") && !OWN.contains(&m.id))
        .map(|m| {
            let (value, reach, why) = headless_of(m.id, crate::find_command(m.id).is_some(), HEADLESS);
            HeadlessRow { id: m.id, label: m.label, value, reach, why }
        })
        .collect()
}

/// Problems with `marks` against `ids` (`(id, in engine registry)`): bad values, repeats, ids not
/// counted by [`parity`], and marks on registry ids (they would hide a `yes`).
pub fn headless_errors(marks: &[(&str, &str, &str, &str)], ids: &[(&str, bool)]) -> Vec<String> {
    let mut errs = Vec::new();
    for (i, (id, value, reach, _)) in marks.iter().enumerate() {
        if !matches!(*value, "no" | "partial") {
            errs.push(format!("headless mark `{id}`: `{value}` is not `no` or `partial` (`yes` comes from the registry)"));
        }
        if !matches!(*reach, "window" | "os" | "engine-gap") {
            errs.push(format!("headless mark `{id}`: reach `{reach}` is not window, os or engine-gap"));
        }
        if marks[..i].iter().any(|m| m.0 == *id) {
            errs.push(format!("headless mark `{id}` is written twice"));
        }
        match ids.iter().find(|x| x.0 == *id) {
            None => errs.push(format!("headless mark `{id}` is not a counted catalog id")),
            Some((_, true)) => errs.push(format!("headless mark `{id}` is stale: the engine registry has it, so it is `yes`")),
            Some(_) => {}
        }
    }
    errs
}

/// The RFC-0052 summary of `rows`: (yes, no by window/os/engine-gap, partial, unknown).
pub fn headless_counts(rows: &[HeadlessRow]) -> (usize, [usize; 3], usize, usize) {
    let count = |v: &str| rows.iter().filter(|r| r.value == v).count();
    let no = |r: &str| rows.iter().filter(|x| x.value == "no" && x.reach == Some(r)).count();
    (count("yes"), [no("window"), no("os"), no("engine-gap")], count("partial"), count("unknown"))
}

#[cfg(test)]
mod headless_tests {
    use super::*;

    #[test]
    fn checked_in_marks_are_current() {
        let ids: Vec<(&str, bool)> = headless_rows().iter().map(|r| (r.id, r.value == "yes")).collect();
        let errs = headless_errors(HEADLESS, &ids);
        assert!(errs.is_empty(), "{errs:?}");
    }

    #[test]
    fn yes_is_the_engine_registry_not_the_ui_layer() {
        let rows = headless_rows();
        let (done, total, _) = parity(&[]);
        assert_eq!(rows.len(), total, "one row per counted item");
        let (yes, no, partial, unknown) = headless_counts(&rows);
        assert_eq!(yes, done, "yes is what the engine registry implements, without the UI-layer extras");
        assert_eq!(yes + no.iter().sum::<usize>() + partial + unknown, total);
        assert!(rows.iter().filter(|r| r.value == "yes").all(|r| crate::find_command(r.id).is_some()));
    }

    #[test]
    fn bad_marks_are_refused_and_live_ids_stay_yes() {
        let ids = [("a.b", true), ("c.d", false)];
        let marks = [("c.d", "yes", "os", ""), ("c.d", "no", "desk", ""), ("a.b", "no", "os", ""), ("z.z", "no", "os", "")];
        let errs = headless_errors(&marks, &ids);
        for want in ["is not `no` or `partial`", "reach `desk`", "written twice", "`a.b` is stale", "`z.z` is not a counted"] {
            assert!(errs.iter().any(|e| e.contains(want)), "{want}: {errs:?}");
        }
        let ok = [("c.d", "no", "window", "a dialog")];
        assert_eq!(headless_of("a.b", true, &ok).0, "yes");
        assert_eq!(headless_of("c.d", false, &ok), ("no", Some("window"), "a dialog"));
        assert_eq!(headless_of("q.q", false, &ok).0, "unknown");
    }
}
