//! The style browser: the popover a Fill, Stroke, Effects, Layout grid or Typography section's
//! Styles button opens, laid out like the variable picker. Search; this file's styles, then each
//! enabled library's published ones, grouped by the folders of their `/`-separated names (folders
//! collapse); a list or, for colour and text styles, a grid. Text styles show in their own font,
//! and while the pointer is over one the canvas shows it on the selected text (or the selected
//! chars of the text being edited). Click applies a style (a library's is copied in, linked); a
//! local style's edit button (or a right-click) edits its name, description and values; `+`
//! creates a style from the selection (for text, the selected chars). The library button opens
//! an applied paint style in its source file. Detach unlinks the style. Colour slots also list
//! colour variables to bind (this file's, then each enabled library's).
//! Opened from a Selection colors row ([`open_for_colors`]) it acts on that row's paints instead.

use crate::controls::EditorUi as _;
use egui::{Align2, Color32, CornerRadius, Id, Rect, Response, Sense, Stroke, Ui, pos2, vec2};
use figcraft_color::{Paint, PaintKind};
use figcraft_doc::{
    Document, GridKind, ListStyle, Node, NodeId, ParagraphStyle, PublishedLibrary, Style, StyleKind, TextStyle, VariableType, WrapStyle, trim_num,
};
use figcraft_engine::library;
use figcraft_engine::selection_colors::{self, PaintTarget};
use serde_json::{Value, json};

use crate::FigApp;
use crate::a11y::Tip;
use crate::colorpicker::PickerTarget;
use crate::i18n::{tr, trf, trn};
use crate::icons::{self, Icon};
use crate::popover::{Hold, Open, Popover, Surface};
use crate::theme::{Tokens, regular, semibold};
use crate::widgets;

/// The slot's margin inside the shared popover, and the content width left of it.
const PAD: f32 = 8.0;
const W: f32 = 224.0;
/// Height of a list row.
const ROW_H: f32 = 26.0;
/// Height of a text style's list row (its name in its own font).
const TEXT_ROW_H: f32 = 32.0;
/// What the style editor keeps below its properties: the space, the buttons row and the
/// popover's bottom margin.
const EDITOR_FOOTER_H: f32 = 56.0;
/// Side of a swatch in the grid view.
const SWATCH: f32 = 24.0;
/// A text style's tile in the grid view.
const TILE: egui::Vec2 = egui::vec2(54.0, 44.0);
/// Size a text style's name previews at in the list (the grid's "Ag" goes to 24).
const LIST_PREVIEW_SIZE: f64 = 16.0;

/// A style slot on a layer: what a style picker lists and what a style chip shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StyleSlot {
    Fill,
    Stroke,
    Effect,
    Grid,
    Text,
}

impl StyleSlot {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "fill" => Some(StyleSlot::Fill),
            "stroke" => Some(StyleSlot::Stroke),
            "effect" => Some(StyleSlot::Effect),
            "grid" => Some(StyleSlot::Grid),
            "text" => Some(StyleSlot::Text),
            _ => None,
        }
    }

    /// The slot's name in `style.apply {target}`, `style.detach {which}` and `variable.bind {field}`.
    pub fn key(self) -> &'static str {
        match self {
            StyleSlot::Fill => "fill",
            StyleSlot::Stroke => "stroke",
            StyleSlot::Effect => "effect",
            StyleSlot::Grid => "grid",
            StyleSlot::Text => "text",
        }
    }

    fn linked(self, n: &Node) -> Option<String> {
        match self {
            StyleSlot::Fill => n.styles.fill.clone(),
            StyleSlot::Stroke => n.styles.stroke.clone(),
            StyleSlot::Effect => n.styles.effect.clone(),
            StyleSlot::Grid => n.styles.grid.clone(),
            StyleSlot::Text => n.styles.text.clone(),
        }
    }

    fn paints(self) -> bool {
        matches!(self, StyleSlot::Fill | StyleSlot::Stroke)
    }

    /// Whether the slot's styles also show as a grid (swatches, "Ag" tiles).
    fn has_grid(self) -> bool {
        self.paints() || self == StyleSlot::Text
    }

    fn title(self) -> &'static str {
        match self {
            StyleSlot::Fill | StyleSlot::Stroke => tr("Color styles"),
            StyleSlot::Effect => tr("Effect styles"),
            StyleSlot::Grid => tr("Grid styles"),
            StyleSlot::Text => tr("Text styles"),
        }
    }

    /// `style.create {type}` for this slot (taken from the layer's fills, strokes, effects, grids
    /// or text).
    fn create_type(self) -> &'static str {
        match self {
            StyleSlot::Fill => "paint",
            StyleSlot::Stroke => "stroke",
            StyleSlot::Effect => "effect",
            StyleSlot::Grid => "grid",
            StyleSlot::Text => "text",
        }
    }

    /// The base of a new style's name ("Color 3").
    fn default_name(self) -> &'static str {
        match self {
            StyleSlot::Fill | StyleSlot::Stroke => "Color",
            StyleSlot::Effect => "Effect",
            StyleSlot::Grid => "Grid",
            StyleSlot::Text => "Text",
        }
    }

    fn holds(self, k: &StyleKind) -> bool {
        matches!(
            (k, self),
            (StyleKind::Paint { .. }, StyleSlot::Fill | StyleSlot::Stroke)
                | (StyleKind::Effect { .. }, StyleSlot::Effect)
                | (StyleKind::Grid { .. }, StyleSlot::Grid)
                | (StyleKind::Text { .. }, StyleSlot::Text)
        )
    }

    fn icon(self) -> Icon {
        match self {
            StyleSlot::Grid => Icon::Grid,
            StyleSlot::Text => Icon::Text,
            _ => Icon::Effects,
        }
    }
}

/// The style being edited, with its name and description as typed.
#[derive(Clone, Debug)]
struct Editing {
    id: String,
    name: String,
    description: String,
    /// Focus the name (and select it) on the next frame: a style that was just created.
    focus: bool,
}

/// The open picker.
#[derive(Clone, Debug)]
pub struct Picker {
    slot: StyleSlot,
    ids: Vec<NodeId>,
    /// Screen y of the button that opened it.
    y: f32,
    query: String,
    edit: Option<Editing>,
    /// Whose styles the list shows (the source menu over the list).
    source: Source,
    /// The Selection colors row it was opened for: a pick applies to these paints
    /// (`selection.*` commands) instead of `slot` of `ids`.
    colors: Option<Vec<PaintTarget>>,
    /// Just opened: the next list scrolls the style or variable in use into view.
    reveal: bool,
    /// The paint of a Fill or Stroke slot a colour variable binds to: the colour picker's paint
    /// when Libraries opened it, else the first (a style still goes on the whole slot).
    paint: usize,
    /// The file it was opened in (document uid): its ids and the style edited are that file's.
    pub(super) doc: u64,
}

/// The source menu's choice: every source, this file's styles, or one enabled library's (by
/// manifest id).
#[derive(Clone, Debug, Default, PartialEq)]
enum Source {
    #[default]
    All,
    ThisFile,
    Library(String),
}

impl Source {
    /// Whether the styles of `lib` (`None`: this file) are listed.
    fn shows(&self, lib: Option<&PublishedLibrary>) -> bool {
        match (self, lib) {
            (Source::All, _) => true,
            (Source::ThisFile, None) => true,
            (Source::Library(id), Some(l)) => l.manifest.id == *id,
            _ => false,
        }
    }
}

impl Picker {
    pub fn slot(&self) -> StyleSlot {
        self.slot
    }

    /// The Selection colors row's paints it was opened for, if any.
    #[cfg(test)]
    pub(crate) fn colors(&self) -> Option<&[PaintTarget]> {
        self.colors.as_deref()
    }
}

/// A new picker for `slot` of `ids` in the file in front, its top at `y`, listing every source.
fn picker(app: &FigApp, slot: StyleSlot, ids: Vec<NodeId>, y: f32) -> Picker {
    Picker { slot, ids, y, query: String::new(), edit: None, source: Source::All, colors: None, reveal: true, paint: 0, doc: front(app) }
}

/// The uid of the file in front (0: none).
fn front(app: &FigApp) -> u64 {
    app.session.ds().map_or(0, |d| d.uid)
}

/// This file's style with id `id`, never one only named so (as [`Document::style`] also finds).
pub(super) fn by_id<'a>(doc: &'a Document, id: &str) -> Option<&'a Style> {
    doc.styles.iter().find(|s| s.id == id)
}

/// Open the picker for `slot` of `ids`, level with the pointer.
pub fn open(app: &mut FigApp, ui: &Ui, ids: &[NodeId], slot: StyleSlot) {
    let y = ui.input(|i| i.pointer.interact_pos()).map_or(140.0, |p| p.y - 12.0);
    // Opening the style picker closes the colour picker (it would linger beside it).
    crate::colorpicker::close(app);
    app.ui.style_picker_popover = None;
    app.ui.style_picker = Some(picker(app, slot, ids.to_vec(), y));
}

/// [`open`] from the row of paint `paint` of a Fill or Stroke `slot`: a colour variable picked
/// binds to that paint (a style still goes on the whole slot).
pub fn open_for_row(app: &mut FigApp, ui: &Ui, ids: &[NodeId], slot: StyleSlot, paint: usize) {
    open(app, ui, ids, slot);
    if let Some(p) = &mut app.ui.style_picker {
        p.paint = paint;
    }
}

/// Open the picker for a Selection colors row, level with the pointer: the style or colour
/// variable picked applies to the row's paints `targets`, and Detach and `+` act on them.
pub fn open_for_colors(app: &mut FigApp, ui: &Ui, targets: &[PaintTarget]) {
    let ids = app.session.selection();
    open(app, ui, &ids, StyleSlot::Fill);
    if let Some(p) = &mut app.ui.style_picker {
        p.colors = Some(targets.to_vec());
    }
}

/// Open the picker in the colour picker's place (its top at `y`) for the paints the colour picker
/// edits: a layer's fills or strokes, or a Selection colors row. The colour picker closes. False,
/// opening nothing, for a paint no style can be applied to (a page background, an effect...).
pub fn open_for_paint(app: &mut FigApp, target: &PickerTarget, y: f32) -> bool {
    let (slot, ids, colors, paint) = match target {
        PickerTarget::Paint { fills, ids, index } => (if *fills { StyleSlot::Fill } else { StyleSlot::Stroke }, ids.clone(), None, *index),
        PickerTarget::SelectionColor { targets, .. } => (StyleSlot::Fill, app.session.selection(), Some(targets.clone()), 0),
        _ => return false,
    };
    crate::colorpicker::close(app);
    app.ui.style_picker_popover = None;
    app.ui.style_picker = Some(Picker { colors, paint, ..picker(app, slot, ids, y) });
    true
}

/// Open the picker for `slot` of the selection (the control channel), optionally editing `style`.
pub fn open_for_selection(app: &mut FigApp, slot: StyleSlot, style: Option<&str>) {
    let edit = style.and_then(|s| app.session.doc().ok()?.style(s).map(editing));
    open_editing(app, slot, edit, 140.0);
}

/// [`open_for_selection`] editing `edit` (`None`: the list).
fn open_editing(app: &mut FigApp, slot: StyleSlot, edit: Option<Editing>, y: f32) {
    crate::colorpicker::close(app);
    app.ui.style_picker_popover = None;
    app.ui.style_picker = Some(Picker { edit, ..picker(app, slot, app.session.selection(), y) });
}

/// A request for the window that owns the library tab, consumed on its next frame.
#[derive(Clone)]
struct SourceRequest {
    uid: u64,
    slot: StyleSlot,
    library: String,
    style: String,
}

fn source_request_id(window: u64) -> Id {
    Id::unique(("style_picker_source_request", window))
}

/// Leave Home or a presentation, as a tab click does, when this window has a source request for
/// the file in front: [`show`] opens its editor later in the frame. Call before either draws.
pub fn leave_for_requested(app: &mut FigApp, ctx: &egui::Context) {
    let key = source_request_id(app.windows.current);
    if ctx.data(|d| d.get_temp::<Option<SourceRequest>>(key)).flatten().is_some_and(|r| r.uid == front(app)) {
        crate::tabs::pause_present(app);
        app.ui.home = false;
    }
}

/// Open the requested source editor when its window next draws.
fn open_requested(app: &mut FigApp, ctx: &egui::Context) {
    let key = source_request_id(app.windows.current);
    let Some(SourceRequest { uid, slot, library, style }) = ctx.data_mut(|d| d.remove_temp::<Option<SourceRequest>>(key)).flatten() else { return };
    if front(app) != uid || !app.shows(uid) {
        return;
    }
    if let Some(previous) = app.ui.style_picker.take()
        && let Some(e) = previous.edit
    {
        commit_edit_in(app, previous.doc, &e);
    }
    // The existing tab may have unpublished edits, including a rename or deletion.
    let edit = app.session.doc().ok().and_then(|doc| {
        if doc.published.as_ref()?.manifest.id != library || library::is_remote_style(doc, &style) {
            return None;
        }
        by_id(doc, &style).filter(|s| slot.holds(&s.kind)).map(editing)
    });
    if edit.is_some() {
        open_editing(app, slot, edit, 140.0);
    } else {
        app.toast(tr("The style is no longer in this library"));
    }
}

fn editing(s: &Style) -> Editing {
    Editing { id: s.id.clone(), name: s.name.clone(), description: s.description.clone(), focus: false }
}

/// The style a Selection colors row's paints `targets` link to, as [`link_of`] answers for a
/// slot: the row as the selection colors of `ids` list it now (a row that changed links to none).
fn colors_link(doc: &Document, ids: &[NodeId], targets: &[PaintTarget]) -> Option<Option<String>> {
    Some(selection_colors::collect(doc, ids).into_iter().find(|c| c.targets == targets).and_then(|c| c.style))
}

/// The colour variable the picker's paints use now (its id in this document): a Selection colors
/// row's `colors`, else paint `paint` of `slot` of `ids` when they all use the same one.
fn bound_variable(doc: &Document, ids: &[NodeId], slot: StyleSlot, paint: usize, colors: Option<&[PaintTarget]>) -> Option<String> {
    if let Some(targets) = colors {
        return selection_colors::collect(doc, ids).into_iter().find(|c| c.targets == targets).and_then(|c| c.variable);
    }
    if !slot.paints() {
        return None;
    }
    let fills = slot == StyleSlot::Fill;
    let mut it = ids
        .iter()
        .map(|id| doc.node(*id).and_then(|n| figcraft_engine::cmd::lists::paint_binding_key(n, fills, paint).and_then(|k| n.bound.get(k).cloned())));
    let first = it.next().flatten()?;
    it.all(|v| v.as_ref() == Some(&first)).then_some(first)
}

/// The style `slot` of `ids` links to: `Some(Some(id))` one style, `Some(None)` none, None when
/// they differ. Text goes by chars: the selected chars of the text being edited, else every char.
fn link_of(app: &FigApp, doc: &Document, ids: &[NodeId], slot: StyleSlot) -> Option<Option<String>> {
    if slot != StyleSlot::Text {
        return crate::right::common(doc, ids, |n| slot.linked(n));
    }
    let range = figcraft_engine::textedit::selected_range(&app.session);
    let styles = crate::typography::target_styles(doc, ids, range);
    let mut links = styles.iter().map(|s| s.style_id.clone());
    let Some(first) = links.next() else { return Some(None) };
    links.all(|l| l == first).then_some(first)
}

/// The style the open picker's paints or chars link to, as [`link_of`] answers.
fn picker_link(app: &FigApp, doc: &Document, p: &Picker) -> Option<Option<String>> {
    match &p.colors {
        Some(targets) => colors_link(doc, &p.ids, targets),
        None => link_of(app, doc, &p.ids, p.slot),
    }
}

/// The folder (as [`FigApp`]'s `style_folds` names it) the style in use is listed in, so opening
/// the picker can unfold it to reveal the style; None for a style at the top level.
fn applied_fold(app: &FigApp, doc: &Document, p: &Picker) -> Option<String> {
    let key = Key::of_local(doc, &picker_link(app, doc, p).flatten()?);
    let name = match &key.library {
        None => doc.style(&key.style)?.name.clone(),
        Some(id) => crate::variable_ui::libraries(app, doc).iter().find(|l| l.manifest.id == *id)?.doc.style(&key.style)?.name.clone(),
    };
    let f = folder(&name);
    if f.is_empty() {
        return None;
    }
    Some(match &key.library {
        Some(id) => format!("{id}/{f}"),
        None => f.to_string(),
    })
}

/// The text style the targeted chars of `ids` link to (see [`link_of`]).
pub fn text_link(app: &FigApp, doc: &Document, ids: &[NodeId]) -> Option<Option<String>> {
    link_of(app, doc, ids, StyleSlot::Text)
}

/// The applied style's name (click opens the picker) with a detach button; for text, "Mixed"
/// when the chars link to different styles (or some to none), and a count of what the chars set
/// on top of their style with a button resetting them to it.
pub fn chip(app: &mut FigApp, ui: &mut Ui, doc: &Document, ids: &[NodeId], slot: StyleSlot) {
    let t = Tokens::get(ui.ctx());
    let (name, mixed, linked) = match link_of(app, doc, ids, slot) {
        Some(Some(id)) => (doc.style(&id).map_or_else(|| tr("Missing style").to_string(), |st| st.name.clone()), false, Some(id)),
        None if slot == StyleSlot::Text => (tr("Mixed").to_string(), true, None),
        _ => return,
    };
    // The targeted chars' local changes on top of their text style.
    let changes = match &linked {
        Some(_) if slot == StyleSlot::Text => {
            // Each layer's chars against the style as that layer's modes show it.
            let range = figcraft_engine::textedit::selected_range(&app.session);
            let mut all = std::collections::BTreeSet::new();
            for id in ids {
                let own = crate::typography::target_styles(doc, std::slice::from_ref(id), range);
                all.extend(figcraft_engine::style_vars::text_style_changes(doc, *id, &own));
            }
            all.len()
        }
        _ => 0,
    };
    let mut open_it = false;
    crate::right::row(ui, 32.0, |ui| {
        let buttons = if changes > 0 { 56.0 } else { 32.0 };
        let w = (ui.available_width() - buttons).max(40.0);
        let (r, resp) = ui.allocate_exact_size(vec2(w, widgets::FIELD_H), Sense::click());
        if resp.hovered() {
            ui.painter().rect_filled(r, CornerRadius::same(5), t.hover);
        }
        let icon = if slot == StyleSlot::Text { Icon::Text } else { Icon::Styles };
        icons::paint(ui.painter(), Rect::from_center_size(pos2(r.min.x + 12.0, r.center().y), vec2(14.0, 14.0)), icon, t.icon_secondary);
        let col = if mixed { t.text_secondary } else { t.text };
        let mark_w = if changes > 0 { 24.0 } else { 0.0 };
        let shown = crate::bidi::paint_name(ui.painter(), pos2(r.min.x + 26.0, r.center().y), &name, regular(11.0), col, r.width() - 32.0 - mark_w);
        if changes > 0 {
            ui.painter().text(pos2(shown.max.x + 6.0, r.center().y), Align2::LEFT_CENTER, format!("+{changes}"), regular(11.0), t.text_secondary);
        }
        let tip = if mixed {
            tr("The selection uses several text styles: click to apply one").to_string()
        } else if changes > 0 {
            trn("Change style ({n} local changes)", changes, &[])
        } else {
            tr("Change style").to_string()
        };
        open_it = resp.on_hover_text(tip).clicked();
        if changes > 0
            && let Some(id) = &linked
            && icons::button(ui, Icon::Reset, 24.0, false, tr("Reset to style")).clicked()
        {
            // Applying the style again drops what the chars set on top of it (the selected chars
            // while text is edited).
            app.run("style.apply", json!({"ids": ids, "style": id}));
        }
        let detach = if mixed { tr("Detach styles") } else { tr("Detach style") };
        if icons::button(ui, Icon::Detach, 24.0, false, detach).clicked() {
            app.run("style.detach", json!({"ids": ids, "which": slot.key()}));
        }
    });
    if open_it {
        open(app, ui, ids, slot);
    }
}

/// A listed style: by its library's id (None: this file's) and its id there.
#[derive(Clone, Debug, PartialEq)]
struct Key {
    library: Option<String>,
    style: String,
}

impl Key {
    /// What `local` (a style in this document) is: a library style's copy, or this file's own.
    fn of_local(doc: &Document, local: &str) -> Key {
        match doc.libraries.style_import(local) {
            Some(r) => Key { library: Some(r.library.clone()), style: r.key.clone() },
            None => Key { library: None, style: local.to_string() },
        }
    }

    /// The command (and its params) applying this style to `ids`.
    fn apply(&self, ids: &[NodeId], slot: StyleSlot) -> (&'static str, Value) {
        let mut q = match &self.library {
            Some(lib) => json!({"library": lib, "style": self.style, "ids": ids}),
            None => json!({"ids": ids, "style": self.style}),
        };
        if slot.paints() {
            q["target"] = json!(slot.key());
        }
        (if self.library.is_some() { "library.applyStyle" } else { "style.apply" }, q)
    }

    /// The command (and its params) applying this colour style to a Selection colors row's paints.
    fn apply_to_colors(&self, targets: &[PaintTarget]) -> (&'static str, Value) {
        let mut q = json!({"targets": targets, "style": self.style});
        if let Some(lib) = &self.library {
            q["library"] = json!(lib);
        }
        ("selection.applyColorStyle", q)
    }
}

/// The command (and its params) picking a style ([`Act::Apply`]) or colour variable ([`Act::Bind`])
/// runs on `ids`' `slot` (a variable on its paint `paint`), or on a Selection colors row's paints
/// `colors`; None for other acts.
fn pick_command(act: &Act, ids: &[NodeId], slot: StyleSlot, paint: usize, colors: Option<&[PaintTarget]>) -> Option<(&'static str, Value)> {
    Some(match (act, colors) {
        (Act::Apply(key), Some(targets)) => key.apply_to_colors(targets),
        (Act::Apply(key), None) => key.apply(ids, slot),
        (Act::Bind(pick), Some(targets)) => {
            let mut q = json!({"targets": targets, "variable": pick.id});
            if let Some(lib) = &pick.library {
                q["library"] = json!(lib);
            }
            ("selection.bindColorVariable", q)
        }
        (Act::Bind(pick), None) => crate::variable_ui::bind_command(ids, &paint_field(slot, paint), pick),
        _ => return None,
    })
}

/// The binding field of paint `paint` of a Fill or Stroke `slot` (`fills/2/color`); the slot's own
/// key (its first paint's colour) for the first paint and other slots.
fn paint_field(slot: StyleSlot, paint: usize) -> String {
    use figcraft_engine::cmd::lists::BoundList;
    match slot {
        StyleSlot::Fill if paint > 0 => BoundList::Fills.key(paint, "color"),
        StyleSlot::Stroke if paint > 0 => BoundList::Strokes.key(paint, "color"),
        _ => slot.key().to_string(),
    }
}

/// What the user asked the picker to do this frame.
enum Act {
    Apply(Key),
    Bind(crate::variable_ui::Pick),
    Create,
    /// Make a colour variable of a Selection colors row's paint and bind it there.
    CreateVariable,
    Detach,
    OpenSource {
        library: String,
        style: String,
        path: String,
    },
    Edit(String),
    Back,
    EditPaint(String, usize),
    /// Unbind the variable on a field of a style.
    Unbind(String, String),
    /// A text style's new definition (from the editor's fields).
    SetText(String, TextStyle),
    UpdateFromSelection(String),
    StrokeFields(String, Vec<&'static str>),
    Delete(String),
    ToggleFolder(String),
    ToggleView,
}

/// What a listing reports besides acts: the style or variable under the pointer (as the pick it
/// would be), and the preview budget.
struct Frame {
    act: Option<Act>,
    hover: Option<Act>,
    /// Text previews still allowed to render this frame.
    budget: usize,
}

/// An icon button on the dark popover.
fn menu_icon(ui: &mut Ui, rect: Rect, icon: Icon, tip: &str, on: bool) -> Response {
    let t = Tokens::get(ui.ctx());
    let resp = ui.interact(rect, ui.scope_id().with(("style_picker_btn", tip)), Sense::click()).tip(tip);
    if on || resp.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::same(5), t.menu_hover);
    }
    let glyph = if (rect.width() - 24.0).abs() < 0.5 && (rect.height() - 24.0).abs() < 0.5 {
        crate::widgets::icon_glyph_rect(rect)
    } else {
        rect.shrink(5.0)
    };
    icons::paint(ui.painter(), glyph, icon, t.menu_text);
    resp
}

/// A text button on the dark popover.
fn menu_button(ui: &mut Ui, label: &str) -> Response {
    let t = Tokens::get(ui.ctx());
    let galley = ui.painter().layout_no_wrap(label.to_string(), regular(11.0), t.menu_text);
    let (rect, resp) = ui.allocate_exact_size(vec2(galley.size().x + 20.0, widgets::FIELD_H), Sense::click());
    ui.painter().rect_filled(rect, CornerRadius::same(5), if resp.hovered() { t.menu_hover } else { Color32::TRANSPARENT });
    ui.painter().rect_stroke(rect, CornerRadius::same(5), Stroke::new(1.0, t.menu_dim), egui::StrokeKind::Inside);
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, label, regular(11.0), t.menu_text);
    resp
}

/// A dim caption on the popover, at its start edge.
fn caption(ui: &mut Ui, text: &str) {
    let t = Tokens::get(ui.ctx());
    widgets::at_start(ui, |ui| ui.caption(egui::RichText::new(text).font(regular(10.0)).color(t.menu_dim)));
}

/// The folder part of a style name ("Brand/Blue/500" → "Brand/Blue"), empty at the top level.
fn folder(name: &str) -> &str {
    name.rsplit_once('/').map_or("", |(f, _)| f.trim())
}

/// The last part of a style name ("Brand/Blue/500" → "500").
fn leaf(name: &str) -> &str {
    name.rsplit_once('/').map_or(name, |(_, l)| l.trim())
}

/// `base N` with the smallest N no style of the document is named.
pub(crate) fn next_name(doc: &Document, base: &str) -> String {
    (1..).map(|n| format!("{base} {n}")).find(|n| doc.styles.iter().all(|s| &s.name != n)).unwrap_or_else(|| base.to_string())
}

/// Styles by folder, folders in order of first appearance, top-level styles first.
fn by_folder<'a>(styles: impl Iterator<Item = &'a Style>) -> Vec<(&'a str, Vec<&'a Style>)> {
    let mut groups: Vec<(&str, Vec<&Style>)> = Vec::new();
    for s in styles {
        let f = folder(&s.name);
        match groups.iter_mut().find(|(g, _)| *g == f) {
            Some((_, list)) => list.push(s),
            None => groups.push((f, vec![s])),
        }
    }
    groups.sort_by_key(|(f, _)| !f.is_empty());
    groups
}

/// A text style's definition, if `s` is one.
fn text_def(s: &Style) -> Option<&TextStyle> {
    match &s.kind {
        StyleKind::Text { style, .. } => Some(style),
        _ => None,
    }
}

/// "32/Auto": a text style's size and line height.
fn text_meta(def: &TextStyle) -> String {
    format!("{}/{}", trim_num(def.font_size), def.line_height.label())
}

/// How a text style's "Ag" sample is drawn: the style at most `max` big, on the font's natural line
/// height, since the style's own (e.g. 100 px for a 120 px title) would push the glyphs out of the tile.
fn sample_style(def: &TextStyle, max: f64) -> TextStyle {
    TextStyle { font_size: def.font_size.clamp(6.0, max), line_height: figcraft_doc::LineHeight::Auto, ..def.clone() }
}

/// How a text style's name is drawn in the list: only its font family, in the regular face at one
/// size, so every name reads whatever the style's face, size, line height, spacing, case or decoration.
fn list_title_style(def: &TextStyle) -> TextStyle {
    TextStyle { font_family: def.font_family.clone(), font_size: LIST_PREVIEW_SIZE, ..TextStyle::default() }
}

/// `text` drawn in `shown`, painted from `start` (its left, or its right end when `rtl`); falls
/// back to plain UI text until the preview renders (or when the font is missing).
fn text_sample(ui: &Ui, shown: &TextStyle, text: &str, start: egui::Pos2, rtl: bool, max_w: f32, max_h: f32, budget: &mut usize) {
    let t = Tokens::get(ui.ctx());
    match crate::font_preview::texture(ui.ctx(), shown, text, budget) {
        Some(tex) => {
            let left = if rtl {
                let w = (tex.size_vec2().x / ui.ctx().pixels_per_point().max(0.5)).min(max_w.max(0.0));
                pos2(start.x - w, start.y)
            } else {
                start
            };
            crate::font_preview::paint(ui.painter(), &tex, left, max_w, max_h, t.menu_text);
        }
        None => {
            crate::bidi::paint_name_from(ui.painter(), start, rtl, text, regular(11.0), t.menu_text, max_w);
        }
    }
}

/// Draw a style's preview (its first paint, or the slot's icon) centred in `r`.
fn preview(ui: &Ui, r: Rect, s: &Style, slot: StyleSlot) {
    let t = Tokens::get(ui.ctx());
    match &s.kind {
        StyleKind::Paint { paints } => {
            let p = paints.last().cloned().unwrap_or_else(|| Paint::solid(figcraft_color::Color::TRANSPARENT));
            widgets::paint_swatch(ui.painter(), r, &p);
        }
        _ => icons::paint(ui.painter(), r, slot.icon(), t.menu_text),
    }
}

/// Click, right-click and hover on a listed style become acts.
fn react(resp: &Response, key: Key, editable: bool, out: &mut Frame) {
    if resp.hovered() {
        out.hover = Some(Act::Apply(key.clone()));
    }
    if resp.secondary_clicked() && editable {
        out.act = Some(Act::Edit(key.style));
    } else if resp.clicked() {
        out.act = Some(Act::Apply(key));
    }
}

/// One style in the list: preview (a text style: its name in its own font and its size), name,
/// a check when applied and an edit button on hover.
fn style_row(ui: &mut Ui, s: &Style, key: Key, slot: StyleSlot, applied: bool, editable: bool, out: &mut Frame) {
    let t = Tokens::get(ui.ctx());
    let h = if slot == StyleSlot::Text { TEXT_ROW_H } else { ROW_H };
    let (r, resp) = ui.allocate_exact_size(vec2(W, h), Sense::click());
    // Laid out from the left as in English, then mirrored across the row when the window is: the
    // preview and name from the right, the edit button and check on the left.
    let rtl = widgets::rtl(ui);
    let x = |x: f32| widgets::flip_x(rtl, r, x);
    let edit_r = Rect::from_center_size(pos2(x(r.max.x - 14.0), r.center().y), vec2(22.0, 22.0));
    // The edit button's near edge, before mirroring.
    let edit_in = r.max.x - 14.0 - 11.0;
    let hovered = resp.hovered() || ui.rect_contains_pointer(edit_r);
    if hovered {
        ui.painter().rect_filled(r, CornerRadius::same(5), t.menu_hover);
    }
    match text_def(s) {
        Some(def) => {
            let meta = text_meta(def);
            let meta_w = ui.painter().layout_no_wrap(meta.clone(), regular(10.0), t.menu_dim).size().x;
            let end_align = if rtl { Align2::LEFT_CENTER } else { Align2::RIGHT_CENTER };
            ui.painter().text(pos2(x(edit_in - 4.0), r.center().y), end_align, meta, regular(10.0), if hovered { t.menu_text } else { t.menu_dim });
            let max_w = edit_in - 12.0 - meta_w - (r.min.x + 8.0);
            text_sample(ui, &list_title_style(def), leaf(&s.name), pos2(x(r.min.x + 8.0), r.center().y), rtl, max_w, h - 4.0, &mut out.budget);
        }
        None => {
            preview(ui, Rect::from_center_size(pos2(x(r.min.x + 12.0), r.center().y), vec2(14.0, 14.0)), s, slot);
            let at = pos2(x(r.min.x + 26.0), r.center().y);
            crate::bidi::paint_name_from(ui.painter(), at, rtl, leaf(&s.name), regular(11.0), t.menu_text, W - 64.0);
        }
    }
    // A style with variables bound inside it is marked (its users follow their own modes).
    if !s.bound.is_empty() {
        icons::paint(ui.painter(), Rect::from_center_size(pos2(x(edit_in - 10.0), r.center().y), vec2(11.0, 11.0)), Icon::Variable, t.menu_dim);
    }
    if hovered && editable {
        if menu_icon(ui, edit_r, Icon::Adjust, tr("Edit style"), false).clicked() {
            out.act = Some(Act::Edit(s.id.clone()));
            return;
        }
    } else if applied {
        icons::paint(ui.painter(), edit_r.shrink(5.0), Icon::Check, t.menu_text);
    }
    if applied {
        crate::variable_ui::reveal_if_asked(ui, r);
    }
    let tip = match (s.description.is_empty(), text_def(s)) {
        (true, None) if !s.bound.is_empty() => Some(format!("{}\n{}", s.name, tr("Uses variables: each layer shows them in its own mode"))),
        (true, None) => None,
        (true, Some(def)) => Some(format!("{}\n{} {} · {}", s.name, def.font_family, def.font_style, text_meta(def))),
        (false, _) => Some(s.description.clone()),
    };
    let resp = match tip {
        Some(tip) => resp.on_hover_text(tip),
        None => resp,
    };
    crate::a11y::radio(&resp, &s.name, applied);
    react(&resp, key, editable, out);
}

/// Colour styles as swatches and text styles as "Ag" tiles in their own font (names on hover); the
/// applied one ringed and checked.
fn style_grid(ui: &mut Ui, list: &[(&Style, Key)], applied: Option<&Key>, editable: impl Fn(&Key) -> bool, out: &mut Frame) {
    let t = Tokens::get(ui.ctx());
    let text = list.first().is_some_and(|(s, _)| text_def(s).is_some());
    let cell = if text { TILE } else { vec2(SWATCH, SWATCH) };
    let per_row = ((W - 8.0 + 6.0) / (cell.x + 6.0)).floor().max(1.0) as usize;
    for chunk in list.chunks(per_row) {
        // From the start edge: the right when mirrored.
        widgets::start_row(ui, 4.0, |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            for (s, key) in chunk {
                let (r, resp) = ui.allocate_exact_size(cell, Sense::click());
                match text_def(s) {
                    Some(def) => {
                        let fill = if resp.hovered() { t.menu_hover } else { Color32::from_white_alpha(14) };
                        ui.painter().rect_filled(r, CornerRadius::same(5), fill);
                        let sample_w = ui.painter().layout_no_wrap("Ag".into(), regular(18.0), t.menu_text).size().x;
                        text_sample(
                            ui,
                            &sample_style(def, 24.0),
                            "Ag",
                            pos2(r.center().x - sample_w / 2.0, r.center().y),
                            false,
                            r.width() - 6.0,
                            r.height() - 4.0,
                            &mut out.budget,
                        );
                    }
                    None => preview(ui, r, s, StyleSlot::Fill),
                }
                if applied == Some(key) {
                    ui.painter().rect_stroke(
                        r.expand(2.0),
                        CornerRadius::same(5),
                        // The grid sits on the picker's menu surface, not the panel.
                        Stroke::new(2.0, crate::theme::accent_over(&t, t.menu)),
                        egui::StrokeKind::Inside,
                    );
                    // A check badge in the corner, as the list checks the applied style: readable
                    // over any swatch, and not only a colour.
                    let badge = pos2(r.max.x - 5.0, r.max.y - 5.0);
                    ui.painter().circle(badge, 6.0, t.accent, Stroke::new(1.0, t.accent_edge));
                    icons::paint(ui.painter(), Rect::from_center_size(badge, vec2(8.0, 8.0)), Icon::Check, t.accent_on);
                    crate::variable_ui::reveal_if_asked(ui, r);
                } else if resp.hovered() && !text {
                    ui.painter().rect_stroke(r.expand(2.0), CornerRadius::same(4), Stroke::new(1.0, t.menu_text), egui::StrokeKind::Inside);
                }
                let tip = match text_def(s) {
                    Some(def) => format!("{}\n{} {} · {}", s.name, def.font_family, def.font_style, text_meta(def)),
                    None => s.name.clone(),
                };
                let resp = resp.on_hover_text(tip);
                crate::a11y::radio(&resp, &s.name, applied == Some(key));
                react(&resp, key.clone(), editable(key), out);
            }
        });
        ui.add_space(2.0);
    }
}

/// The styles a source offers (this file's, or a library's published ones) that the slot holds
/// and the search matches.
fn offered<'a>(doc: &'a Document, lib: Option<&'a PublishedLibrary>, slot: StyleSlot, q: &str) -> Vec<&'a Style> {
    let matches = |s: &&Style| slot.holds(&s.kind) && (q.is_empty() || s.name.to_lowercase().contains(q));
    match lib {
        Some(l) => l.doc.styles.iter().filter(|s| l.manifest.style(&s.id).is_some_and(|x| x.published)).filter(matches).collect(),
        None => library::local_styles(doc).filter(matches).collect(),
    }
}

/// The source menu over the style list (shown when the file has libraries): All libraries, This
/// file, then each library by name, the chosen one ticked.
fn source_menu(ui: &mut Ui, libs: &[std::sync::Arc<PublishedLibrary>], source: &mut Source) {
    let label = match source {
        Source::All => tr("All libraries").to_string(),
        Source::ThisFile => tr("This file").to_string(),
        Source::Library(id) => libs.iter().find(|l| l.manifest.id == *id).map(|l| l.manifest.name.clone()).unwrap_or_default(),
    };
    let resp = widgets::start_dropdown(ui, &label, W, None);
    crate::right::menu_popup(&resp).width(W).show(|ui| {
        let mut choices = vec![(Source::All, tr("All libraries").to_string()), (Source::ThisFile, tr("This file").to_string())];
        choices.extend(libs.iter().map(|l| (Source::Library(l.manifest.id.clone()), l.manifest.name.clone())));
        for (choice, name) in choices {
            let mark = if *source == choice { "✓ " } else { "   " };
            if crate::right::menu_item(ui, &format!("{mark}{name}"), "") {
                *source = choice;
                ui.close();
            }
        }
    });
}

/// The style list: header, search, this file's and the libraries' styles by folder, and (colour
/// slots) colour variables.
fn listing(app: &FigApp, ui: &mut Ui, doc: &Document, p: &mut Picker, out: &mut Frame) {
    let t = Tokens::get(ui.ctx());
    let slot = p.slot;
    let link = picker_link(app, doc, p);
    let applied = link.clone().flatten().map(|id| Key::of_local(doc, &id));
    let current = bound_variable(doc, &p.ids, slot, p.paint, p.colors.as_deref());
    let grid = slot.has_grid() && app.ui.style_grid;
    // The title is the popover's; this row keeps the view toggle, detach and create.
    let (hr, _) = ui.allocate_exact_size(vec2(W, 24.0), Sense::hover());
    // Its buttons from the row's end: the right, or the left when mirrored.
    let rtl = widgets::rtl(ui);
    let mut end = hr.max.x;
    let mut slot_rect = || {
        let r = widgets::flip_rect(rtl, hr, Rect::from_min_size(pos2(end - 24.0, hr.min.y), vec2(24.0, 24.0)));
        end -= 26.0;
        r
    };
    let create_tip = if slot == StyleSlot::Text { tr("Create style from the selected text") } else { tr("Create style") };
    let can_create = p.colors.as_ref().is_none_or(|targets| selection_colors::create_refusal(doc, targets).is_none());
    if can_create && menu_icon(ui, slot_rect(), Icon::Plus, create_tip, false).clicked() {
        out.act = Some(Act::Create);
    }
    if link != Some(None) && menu_icon(ui, slot_rect(), Icon::Detach, tr("Detach style"), false).clicked() {
        out.act = Some(Act::Detach);
    }
    if slot.paints()
        && let Some(Key { library: Some(id), style }) = &applied
        && let Some(source) = doc.libraries.link(id)
        && !figcraft_engine::library_builtin::is_builtin_link(&source.path)
        && !figcraft_engine::library_server::is_server_link(&source.path)
        && menu_icon(ui, slot_rect(), Icon::Library, tr("Open style in library"), false).clicked()
    {
        out.act = Some(Act::OpenSource { library: id.clone(), style: style.clone(), path: source.path.clone() });
    }
    if slot.has_grid() {
        let (icon, tip) = if grid { (Icon::ViewList, tr("Show as list")) } else { (Icon::ViewGrid, tr("Show as grid")) };
        if menu_icon(ui, slot_rect(), icon, tip, false).clicked() {
            out.act = Some(Act::ToggleView);
        }
    }
    let search_label = if slot.paints() { tr("Search color styles and variables") } else { tr("Search") };
    let search = egui::TextEdit::singleline(&mut p.query).hint_text(tr("Search")).font(regular(11.0)).desired_width(W);
    let r = if slot.paints() {
        let rect = widgets::flip_rect(rtl, hr, Rect::from_min_max(hr.min, pos2(end - 4.0, hr.max.y)));
        ui.place(rect, search.desired_width(rect.width()))
    } else {
        ui.add_space(4.0);
        ui.add(search)
    };
    crate::a11y::text(&r, search_label, &p.query);
    crate::widgets::select_all_on_focus(ui, &r, &p.query);
    if !r.has_focus() && !crate::a11y::field_focused(ui.ctx()) {
        r.request_focus();
    }
    ui.add_space(4.0);
    let q = p.query.trim().to_lowercase();
    let libs = crate::variable_ui::libraries(app, doc);
    if !libs.is_empty() {
        source_menu(ui, &libs, &mut p.source);
        ui.add_space(4.0);
    }
    crate::variable_ui::unconnected_rows(ui, &crate::variable_ui::unconnected_libraries(app, doc), W);
    if let Source::Library(id) = &p.source
        && !libs.iter().any(|l| l.manifest.id == *id)
    {
        p.source = Source::All;
    }
    let mut sources: Vec<(Option<&PublishedLibrary>, Vec<&Style>)> = Vec::new();
    if p.source.shows(None) {
        sources.push((None, offered(doc, None, slot, &q)));
    }
    for l in libs.iter().filter(|l| p.source.shows(Some(l))) {
        let list = offered(doc, Some(l), slot, &q);
        if !list.is_empty() {
            sources.push((Some(l.as_ref()), list));
        }
    }
    // A Selection colors row takes a colour variable only where every paint is solid.
    let solid =
        p.colors.as_ref().is_none_or(|targets| targets.iter().all(|t| t.paint(doc).is_some_and(|pt| matches!(pt.kind, PaintKind::Solid { .. }))));
    let colors = if slot.paints() && solid {
        // Variables scoped to every selected layer's fill (or stroke), as the Design panel's pickers offer.
        let scopes: Vec<_> = match &p.colors {
            Some(targets) => selection_colors::scopes(doc, targets),
            None => p.ids.iter().filter_map(|id| figcraft_engine::cmd::variables::field_scope(doc, *id, slot.key())).collect(),
        };
        crate::variable_ui::groups(doc, &libs, |_, v| {
            v.kind == VariableType::Color && (q.is_empty() || v.name.to_lowercase().contains(&q)) && scopes.iter().all(|s| v.in_scope(s))
        })
    } else {
        Vec::new()
    };
    let reveal = p.reveal;
    // A popup's first pass only measures it: the shown pass asks again.
    p.reveal = reveal && ui.is_sizing_pass();
    // The variable in use is revealed over the style in use (its chip opened the picker), so the
    // request waits for its row, after the styles.
    let reveal_var =
        reveal && colors.iter().any(|(lib, _, vars)| vars.iter().any(|v| crate::variable_ui::is_current(doc, current.as_deref(), *lib, v)));
    if reveal_var {
        // The measuring pass's request is still pending: the style rows mustn't take it.
        crate::variable_ui::cancel_reveal(ui.ctx());
    } else if reveal {
        crate::variable_ui::ask_reveal(ui.ctx());
    }
    let mut area = egui::ScrollArea::vertical().id_salt("style_picker_scroll").max_height(320.0);
    if reveal {
        // A list that opens from its top, not where it was left: the row in use is centred from
        // there, and with none in use the list shows its first styles.
        area = area.vertical_scroll_offset(0.0);
    }
    area.show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        if colors.is_empty() && sources.iter().all(|(_, l)| l.is_empty()) {
            let any = library::local_styles(doc).any(|s| slot.holds(&s.kind));
            let hint = match (any, slot) {
                (true, _) => tr("No matching styles"),
                // A Selection colors row that can't take a new style has no `+` to point at.
                (false, _) if !can_create => tr("No styles yet."),
                (false, StyleSlot::Text) => tr("No text styles yet. Click + to create one from the selected text."),
                (false, _) => tr("No styles yet. Click + to create one from the selection."),
            };
            caption(ui, hint);
        }
        for (lib, list) in &sources {
            if let Some(l) = lib {
                ui.add_space(6.0);
                caption(ui, &l.manifest.name);
            } else if list.is_empty() {
                continue;
            } else if !colors.is_empty() || sources.len() > 1 {
                caption(ui, tr("This file"));
            }
            let lib_id = lib.map(|l| l.manifest.id.clone());
            for (f, styles) in by_folder(list.iter().copied()) {
                let fold = match &lib_id {
                    Some(id) => format!("{id}/{f}"),
                    None => f.to_string(),
                };
                if !f.is_empty() {
                    // Searching shows every match, folders open.
                    let closed = q.is_empty() && app.ui.style_folds.contains(&fold);
                    let (r, resp) = ui.allocate_exact_size(vec2(W, ROW_H), Sense::click());
                    if resp.hovered() {
                        ui.painter().rect_filled(r, CornerRadius::same(5), t.menu_hover);
                    }
                    let chevron = Rect::from_center_size(pos2(widgets::flip_x(rtl, r, r.min.x + 10.0), r.center().y), vec2(10.0, 10.0));
                    icons::paint(ui.painter(), chevron, widgets::disclosure_icon(!closed, rtl), t.menu_dim);
                    let label = f.split('/').map(str::trim).collect::<Vec<_>>().join(" / ");
                    let at = pos2(widgets::flip_x(rtl, r, r.min.x + 22.0), r.center().y);
                    crate::bidi::paint_name_from(ui.painter(), at, rtl, &label, regular(11.0), t.menu_dim, W - 26.0);
                    if resp.clicked() && q.is_empty() {
                        out.act = Some(Act::ToggleFolder(fold.clone()));
                    }
                    if closed {
                        continue;
                    }
                }
                let keyed: Vec<(&Style, Key)> = styles.into_iter().map(|s| (s, Key { library: lib_id.clone(), style: s.id.clone() })).collect();
                // Library styles are read-only here.
                let editable = |k: &Key| k.library.is_none();
                if grid {
                    ui.add_space(4.0);
                    style_grid(ui, &keyed, applied.as_ref(), editable, out);
                } else {
                    for (s, key) in keyed {
                        let on = applied.as_ref() == Some(&key);
                        let can_edit = editable(&key);
                        style_row(ui, s, key, slot, on, can_edit, out);
                    }
                }
            }
        }
        // A Selection colors row of one solid paint can make a colour variable of it, even before
        // the file has any.
        let can_create_var = p.colors.as_ref().is_some_and(|targets| selection_colors::create_variable_refusal(doc, targets).is_none());
        if can_create_var {
            ui.add_space(6.0);
            let (r, _) = ui.allocate_exact_size(vec2(W, 24.0), Sense::hover());
            let text = widgets::flip_rect(rtl, r, Rect::from_min_max(r.min, pos2(r.max.x - 26.0, r.max.y)));
            let flow = if rtl { egui::Layout::right_to_left(egui::Align::Center) } else { egui::Layout::left_to_right(egui::Align::Center) };
            ui.scope_builder(egui::UiBuilder::new().max_rect(text).layout(flow), |ui| {
                caption(ui, tr("Color variables"));
            });
            let plus = widgets::flip_rect(rtl, r, Rect::from_min_size(pos2(r.max.x - 24.0, r.min.y), vec2(24.0, 24.0)));
            if menu_icon(ui, plus, Icon::Plus, tr("Create variable"), false).clicked() {
                out.act = Some(Act::CreateVariable);
            }
        } else if !colors.is_empty() {
            ui.add_space(6.0);
            caption(ui, tr("Color variables"));
        }
        if reveal_var {
            crate::variable_ui::ask_reveal(ui.ctx());
        }
        for (lib, c, vars) in &colors {
            crate::variable_ui::group_caption(ui, *lib, c);
            let all = lib.map_or(&doc.variables, |l| &l.doc.variables);
            for v in vars {
                let resp = crate::variable_ui::variable_row(ui, all, v, W, crate::variable_ui::is_current(doc, current.as_deref(), *lib, v));
                let pick = || Act::Bind(crate::variable_ui::Pick { library: lib.map(|l| l.manifest.id.clone()), id: v.id.clone() });
                if resp.hovered() {
                    out.hover = Some(pick());
                }
                if resp.clicked() {
                    out.act = Some(pick());
                }
            }
        }
    });
    crate::variable_ui::end_reveal(ui);
}

/// One property row in the editor (a paint, an effect, a grid); paints open the colour picker.
fn property_row(ui: &mut Ui, label: &str, paint: Option<&Paint>, slot: StyleSlot) -> bool {
    let t = Tokens::get(ui.ctx());
    let (r, resp) = ui.allocate_exact_size(vec2(W, ROW_H), if paint.is_some() { Sense::click() } else { Sense::hover() });
    if paint.is_some() && resp.hovered() {
        ui.painter().rect_filled(r, CornerRadius::same(5), t.menu_hover);
    }
    let pr = Rect::from_center_size(pos2(r.min.x + 12.0, r.center().y), vec2(14.0, 14.0));
    match paint {
        Some(p) => widgets::paint_swatch(ui.painter(), pr, p),
        None => icons::paint(ui.painter(), pr, slot.icon(), t.menu_text),
    }
    ui.painter().text(pos2(r.min.x + 26.0, r.center().y), Align2::LEFT_CENTER, label, regular(11.0), t.menu_text);
    paint.is_some() && resp.clicked()
}

/// The variable on `field` of the style a [`property_row`] named `label` just drew: its name at the
/// row's end (a click unbinds it), or the button that opens the variable picker for it, shown while
/// the pointer is over the row or the button has the keyboard. Both tell screen readers the row's
/// `label`. True when the pointer is on it (the row's own click isn't meant then). Opened from the
/// keyboard, the picker takes it, and it comes back to the field's control when the picker closes
/// (as after a detach from the keyboard); a control that gains the keyboard scrolls its row into
/// view.
fn binding_cell(ui: &mut Ui, doc: &Document, style: &Style, label: &str, field: &str, kind: figcraft_doc::VariableType, out: &mut Frame) -> bool {
    let t = Tokens::get(ui.ctx());
    let row = ui.min_rect();
    let row = Rect::from_min_max(pos2(row.min.x, row.max.y - ROW_H), row.max);
    let Some(name) = style.bound.get(field).map(|v| doc.variables.get_by_id(v).map_or(v.as_str(), |x| x.name.as_str())) else {
        let b = Rect::from_center_size(pos2(row.max.x - 13.0, row.center().y), vec2(20.0, 20.0));
        let resp = ui.interact(b, Id::unique(("style_binding_apply", &style.id, field)), Sense::click()).tip(tr("Apply variable"));
        crate::a11y::describe(&resp, label);
        binding_focus(ui, &resp, row, &style.id, field);
        if ui.rect_contains_pointer(row) || resp.has_focus() {
            if resp.hovered() {
                ui.painter().rect_filled(b, CornerRadius::same(5), t.menu_hover);
            }
            icons::paint(ui.painter(), b.shrink(5.0), Icon::Variable, t.menu_text);
        }
        if resp.clicked() {
            // From the keyboard: the picker's search field takes it only when no other control has
            // it, and gives it back here.
            if resp.has_focus() {
                resp.surrender_focus();
                return_focus_to(ui, &style.id, field);
            }
            crate::variable_ui::open_style(ui, &style.id, field, kind, row.left_bottom());
        }
        return ui.rect_contains_pointer(b);
    };
    let id = Id::unique(("style_binding", &style.id, field));
    let shown = widgets::elide_font(ui, leaf(name), 90.0, regular(10.0));
    let w = ui.painter().layout_no_wrap(shown.clone(), regular(10.0), t.menu_dim).size().x + 22.0;
    let chip = Rect::from_min_max(pos2(row.max.x - w - 4.0, row.min.y + 4.0), pos2(row.max.x - 4.0, row.max.y - 4.0));
    let detach = trf("Bound to {name}. Click to detach the variable.", &[("name", &name)]);
    let resp = ui.interact(chip, id, Sense::click());
    crate::a11y::named_button(&resp, name);
    crate::a11y::describe(&resp, label);
    crate::a11y::describe(&resp, &detach);
    let resp = resp.on_hover_text(detach);
    binding_focus(ui, &resp, row, &style.id, field);
    ui.painter().rect_filled(chip, CornerRadius::same(4), if resp.hovered() || resp.has_focus() { t.menu_hover } else { t.menu });
    ui.painter().rect_stroke(chip, CornerRadius::same(4), Stroke::new(1.0, t.menu_dim.gamma_multiply(0.4)), egui::StrokeKind::Inside);
    icons::paint(ui.painter(), Rect::from_center_size(pos2(chip.min.x + 9.0, chip.center().y), vec2(11.0, 11.0)), Icon::Variable, t.menu_dim);
    ui.painter().text(pos2(chip.min.x + 18.0, chip.center().y), Align2::LEFT_CENTER, shown, regular(10.0), t.menu_text);
    if resp.clicked() {
        if resp.has_focus() {
            return_focus_to(ui, &style.id, field);
        }
        out.act = Some(Act::Unbind(style.id.clone(), field.to_string()));
    }
    resp.hovered()
}

/// Where the keyboard goes once the variable picker a [`binding_cell`] opened closes, or its chip
/// detached: the style's id and the field.
fn binding_return_id() -> Id {
    Id::unique("style_binding_return")
}

/// Send the keyboard back to the control of `field` of style `style` once the variable picker is
/// closed.
fn return_focus_to(ui: &Ui, style: &str, field: &str) {
    ui.data_mut(|d| d.insert_temp(binding_return_id(), (style.to_string(), field.to_string())));
}

/// Where the editor keeps whether the variable picker was open when it last drew: it draws first, so an Escape
/// that has just closed it was the picker's, however it was opened.
fn variables_open_id() -> Id {
    Id::unique("style_editor_variables_open")
}

/// Whether the keyboard waits to come back to a [`binding_cell`] from the variable picker, which
/// is closed.
fn returning_from_variables(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<(String, String)>(binding_return_id())).is_some() && !crate::variable_ui::picker_open(ctx)
}

/// The keyboard on `resp`, the control of `field` of style `style` in `row`: given back once the
/// variable picker is closed, and its row scrolled into view when it gains it.
fn binding_focus(ui: &Ui, resp: &Response, row: Rect, style: &str, field: &str) {
    let back = ui.data(|d| d.get_temp::<(String, String)>(binding_return_id()));
    if back.is_some_and(|(s, f)| s == style && f == field) && returning_from_variables(ui.ctx()) {
        ui.data_mut(|d| d.remove::<(String, String)>(binding_return_id()));
        resp.request_focus();
    }
    if resp.gained_focus() {
        ui.scroll_to_rect(row, None);
    }
}

/// The field of effect `fx` (item `i` of an effect style) a variable binds from its row, and its
/// type: a shadow's colour, a blur's radius.
fn effect_binding(fx: &figcraft_doc::Effect, i: usize) -> Option<(String, figcraft_doc::VariableType)> {
    use figcraft_doc::{EffectKind as K, VariableType as V};
    match fx.kind {
        K::DropShadow(_) | K::InnerShadow(_) => Some((format!("effects/{i}/color"), V::Color)),
        K::LayerBlur(_) | K::BackgroundBlur(_) => Some((format!("effects/{i}/radius"), V::Number)),
        _ => None,
    }
}

/// The number fields of effect `fx` (item `i`) that take a variable on rows of their own under the
/// effect's row: a shadow's offsets, blur and spread, each with its value as shown.
fn effect_number_fields(fx: &figcraft_doc::Effect, i: usize) -> Vec<(&'static str, String, String)> {
    use figcraft_doc::EffectKind as K;
    let num = widgets::fmt_num_local;
    match &fx.kind {
        K::DropShadow(s) | K::InnerShadow(s) => vec![
            ("X", format!("effects/{i}/offsetX"), num(s.offset.0)),
            ("Y", format!("effects/{i}/offsetY"), num(s.offset.1)),
            (tr("Blur"), format!("effects/{i}/radius"), num(s.radius)),
            (tr("Spread"), format!("effects/{i}/spread"), num(s.spread)),
        ],
        _ => Vec::new(),
    }
}

/// The number fields of layout grid `g` (item `i`) besides its size that take a variable on rows of
/// their own under the grid's row: a column or row grid's count, gutter and offset (a centered one
/// has no offset), each with its value as the Design panel shows it (Auto for fixed-size columns or
/// rows that fit as many as there is room for). A square grid has none. A field the grid doesn't
/// use shows only while bound, so its chip can detach it.
fn grid_number_fields(style: &Style, g: &figcraft_doc::LayoutGrid, i: usize) -> Vec<(&'static str, String, String)> {
    let lines = g.kind != GridKind::Grid;
    let num = widgets::fmt_num_local;
    // A stretched grid has at least one band.
    let count = if crate::right::effects::auto_count(g) { tr("Auto").to_string() } else { num(f64::from(g.count.max(1))) };
    let all = [
        (tr("Count"), format!("layoutGrids/{i}/count"), count, lines),
        (tr("Gutter"), format!("layoutGrids/{i}/gutter"), num(g.gutter), lines),
        (tr("Offset"), format!("layoutGrids/{i}/offset"), num(g.offset), lines && g.align != figcraft_doc::GridAlign::Center),
    ];
    all.into_iter()
        .filter(|(_, field, _, used)| *used || style.bound.contains_key(field))
        .map(|(label, field, value, _)| (label, field, value))
        .collect()
}

/// A field row under a property row of the editor: the field's name and its value, indented.
fn field_row(ui: &mut Ui, label: &str, value: &str) {
    let t = Tokens::get(ui.ctx());
    let (r, _) = ui.allocate_exact_size(vec2(W, ROW_H), Sense::hover());
    ui.painter().text(pos2(r.min.x + 26.0, r.center().y), Align2::LEFT_CENTER, label, regular(11.0), t.menu_dim);
    ui.painter().text(pos2(r.min.x + 76.0, r.center().y), Align2::LEFT_CENTER, value, regular(11.0), t.menu_text);
}

/// A layout grid's summary ("Columns 12", "Grid 8").
fn grid_label(g: &figcraft_doc::LayoutGrid) -> String {
    match g.kind {
        GridKind::Grid => trf("Grid {size}", &[("size", &g.size)]),
        GridKind::Columns => trf("Columns {count}", &[("count", &g.count)]),
        GridKind::Rows => trf("Rows {count}", &[("count", &g.count)]),
    }
}

/// The chip in `rect` of the variable `name` bound to `field` of text style `style`. A click on it
/// opens the variable picker to change it, and its detach button unbinds it.
struct TextBinding<'a> {
    style: &'a str,
    field: &'a str,
    kind: VariableType,
    rect: Rect,
    name: &'a str,
    lead: widgets::Lead<'a>,
}

fn text_binding(ui: &mut Ui, binding: TextBinding<'_>, out: &mut Frame) {
    let TextBinding { style, field, kind, rect, name, lead } = binding;
    match widgets::bound_field(ui, Id::unique(("ts_bound", style, field)), lead, rect, name) {
        // The weight slot takes a face name or a number, so its chip opens the picker that offers both.
        Some(widgets::BindEvent::Open(at)) if matches!(field, "fontWeight" | "fontStyle") => crate::variable_ui::open_style_weight(ui, style, at),
        Some(widgets::BindEvent::Open(at)) => crate::variable_ui::open_style(ui, style, field, kind, at),
        Some(widgets::BindEvent::Detach) => out.act = Some(Act::Unbind(style.to_string(), field.to_string())),
        None => {}
    }
}

/// The text style's variable name for `field`, or None when the field is not bound.
fn bound_name(doc: &Document, style: &Style, field: &str) -> Option<String> {
    style.bound.get(field).map(|v| doc.variables.get_by_id(v).map_or_else(|| v.clone(), |x| x.name.clone()))
}

/// Redefines the text style `def` through `f`; the edit is queued only when it changes the style.
fn set_text(def: &TextStyle, id: &str, out: &mut Frame, f: impl FnOnce(&mut TextStyle)) {
    let mut d = def.clone();
    f(&mut d);
    if d != *def {
        out.act = Some(Act::SetText(id.to_string(), d));
    }
}

/// The sample of the text style, with its font, style and metrics beside it.
fn text_sample_header(ui: &mut Ui, def: &TextStyle, out: &mut Frame) {
    let t = Tokens::get(ui.ctx());
    let (r, _) = ui.allocate_exact_size(vec2(W, 40.0), Sense::hover());
    ui.painter().rect_filled(r, CornerRadius::same(5), Color32::from_white_alpha(14));
    text_sample(ui, &sample_style(def, 28.0), "Ag", pos2(r.min.x + 10.0, r.center().y), false, 60.0, r.height() - 4.0, &mut out.budget);
    let summary = format!("{} {}\n{}", def.font_family, def.font_style, text_meta(def));
    let g = ui.painter().layout(summary, regular(10.5), t.menu_dim, W - 80.0);
    ui.painter().galley(pos2(r.min.x + 72.0, r.center().y - g.size().y / 2.0), g, t.menu_dim);
    ui.add_space(6.0);
}

/// The font field: a variable chip when bound, else a dropdown whose menu is returned.
fn font_family_field(ui: &mut Ui, doc: &Document, style: &Style, def: &TextStyle, out: &mut Frame) -> Option<Response> {
    let id = style.id.as_str();
    match bound_name(doc, style, "fontFamily") {
        Some(name) => {
            let (r, _) = ui.allocate_exact_size(vec2(W, widgets::FIELD_H), Sense::hover());
            text_binding(
                ui,
                TextBinding {
                    style: id,
                    field: "fontFamily",
                    kind: VariableType::String,
                    rect: r,
                    name: &name,
                    lead: widgets::Lead::Named(tr("Font")),
                },
                out,
            );
            None
        }
        None => Some(widgets::dropdown(ui, &def.font_family, W, None).on_hover_text(tr("Font"))),
    }
}

/// The font style field (a dropdown, whose menu is returned, or a variable chip) and the size field, in one row.
fn font_style_size_row(ui: &mut Ui, doc: &Document, style: &Style, def: &TextStyle, half: f32, out: &mut Frame) -> Option<Response> {
    let id = style.id.as_str();
    let mut style_resp = None;
    ui.horizontal(|ui| {
        let weight_field = if style.bound.contains_key("fontWeight") { "fontWeight" } else { "fontStyle" };
        match bound_name(doc, style, weight_field) {
            Some(name) => {
                let (r, _) = ui.allocate_exact_size(vec2(half, widgets::FIELD_H), Sense::hover());
                text_binding(
                    ui,
                    TextBinding {
                        style: id,
                        field: weight_field,
                        kind: if weight_field == "fontWeight" { VariableType::Number } else { VariableType::String },
                        rect: r,
                        name: &name,
                        lead: widgets::Lead::Named(tr("Font style")),
                    },
                    out,
                );
            }
            None => style_resp = Some(widgets::dropdown(ui, &def.font_style, half, None).on_hover_text(tr("Font style"))),
        }
        font_size_field(ui, doc, style, def, half, out);
    });
    style_resp
}

/// The font size field, which also takes a variable.
fn font_size_field(ui: &mut Ui, doc: &Document, style: &Style, def: &TextStyle, half: f32, out: &mut Frame) {
    let id = style.id.as_str();
    let size = bound_name(doc, style, "fontSize");
    let (edit, ev) = widgets::number_field_bindable(
        ui,
        Id::unique(("ts_size", id)),
        widgets::Lead::Text(tr("Size")),
        Some(def.font_size),
        "",
        half,
        1.0,
        Some(size.as_deref()),
        widgets::Empty::Text(tr("Mixed")),
    );
    if let Some(widgets::FieldEdit::Set(v) | widgets::FieldEdit::Scrub(v, true)) = edit.and_then(|e| e.settled()) {
        set_text(def, id, out, |d| d.font_size = v.clamp(1.0, 5000.0));
    }
    match ev {
        Some(widgets::BindEvent::Open(at)) => crate::variable_ui::open_style(ui, id, "fontSize", VariableType::Number, at),
        Some(widgets::BindEvent::Detach) => out.act = Some(Act::Unbind(id.to_string(), "fontSize".to_string())),
        None => {}
    }
}

/// The line height field: a variable chip when bound, else a text field with a variable button beside it.
fn line_height_field(ui: &mut Ui, doc: &Document, style: &Style, def: &TextStyle, half: f32, area: Rect, out: &mut Frame) {
    let id = style.id.as_str();
    match bound_name(doc, style, "lineHeight") {
        Some(name) => {
            let (r, _) = ui.allocate_exact_size(area.size(), Sense::hover());
            text_binding(
                ui,
                TextBinding {
                    style: id,
                    field: "lineHeight",
                    kind: VariableType::Number,
                    rect: r,
                    name: &name,
                    lead: widgets::Lead::Named(tr("Line height")),
                },
                out,
            );
        }
        None => {
            if let Some(v) = widgets::text_field(ui, Id::unique(("ts_lh", id)), &def.line_height.label(), half, tr("Line height"))
                && let Some(lh) = crate::typography::parse_line_height(&v, Some(def.line_height)).and_then(|v| crate::typography::line_height_of(&v))
            {
                set_text(def, id, out, |d| d.line_height = lh);
            }
            if crate::variable_ui::variable_button(ui, area, Id::unique(("ts_bind", id, "lineHeight"))) {
                crate::variable_ui::open_style(ui, id, "lineHeight", VariableType::Number, area.left_bottom());
            }
        }
    }
}

/// The letter spacing field: a variable chip when bound, else a text field with a variable button beside it.
fn letter_spacing_field(ui: &mut Ui, doc: &Document, style: &Style, def: &TextStyle, half: f32, area: Rect, out: &mut Frame) {
    let id = style.id.as_str();
    match bound_name(doc, style, "letterSpacing") {
        Some(name) => {
            let (r, _) = ui.allocate_exact_size(area.size(), Sense::hover());
            text_binding(
                ui,
                TextBinding {
                    style: id,
                    field: "letterSpacing",
                    kind: VariableType::Number,
                    rect: r,
                    name: &name,
                    lead: widgets::Lead::Named(tr("Letter spacing")),
                },
                out,
            );
        }
        None => {
            if let Some(v) = widgets::text_field(ui, Id::unique(("ts_ls", id)), &def.letter_spacing.label(), half, tr("Letter spacing"))
                && let Some(ls) =
                    crate::typography::parse_letter_spacing(&v, Some(def.letter_spacing)).and_then(|v| crate::typography::letter_spacing_of(&v))
            {
                set_text(def, id, out, |d| d.letter_spacing = ls);
            }
            if crate::variable_ui::variable_button(ui, area, Id::unique(("ts_bind", id, "letterSpacing"))) {
                crate::variable_ui::open_style(ui, id, "letterSpacing", VariableType::Number, area.left_bottom());
            }
        }
    }
}

/// The fields of a text style, in rows: font, then style and size, then line height and letter
/// spacing. Returns the font and style dropdowns, whose menus are opened after the fields.
fn text_property_fields(ui: &mut Ui, doc: &Document, style: &Style, def: &TextStyle, out: &mut Frame) -> (Option<Response>, Option<Response>) {
    let half = (W - 8.0) / 2.0;
    ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
    let family_resp = font_family_field(ui, doc, style, def, out);
    let style_resp = font_style_size_row(ui, doc, style, def, half, out);
    ui.horizontal(|ui| {
        let area = Rect::from_min_size(ui.cursor().min, vec2(half, widgets::FIELD_H));
        line_height_field(ui, doc, style, def, half, area, out);
        let area = Rect::from_min_size(ui.cursor().min, vec2(half, widgets::FIELD_H));
        letter_spacing_field(ui, doc, style, def, half, area, out);
    });
    (family_resp, style_resp)
}

/// The font menu: Apply variable, then the installed fonts. Picking a font keeps its style when the
/// family has one, else falls back to Regular or the first style.
fn font_family_menu(ui: &Ui, doc: &Document, id: &str, def: &TextStyle, family_resp: &Response, out: &mut Frame) {
    let apply_variable = |ui: &mut Ui| {
        let picked = crate::right::menu_item(ui, tr("Apply variable"), "");
        if picked {
            crate::variable_ui::open_style(ui, id, "fontFamily", VariableType::String, family_resp.rect.left_bottom());
            ui.close();
        } else {
            ui.rule();
        }
        picked
    };
    if let Some(f) = crate::typography::font_picker(ui, family_resp, Some(&def.font_family), 260.0, Some(doc), apply_variable).and_then(|p| p.picked)
    {
        set_text(def, id, out, |d| {
            d.font_family = f.clone();
            let styles = figcraft_text::family_styles(&f);
            if !styles.is_empty() && !styles.contains(&d.font_style) {
                d.set_font_style(styles.iter().find(|s| s.eq_ignore_ascii_case("Regular")).or(styles.first()).cloned().unwrap_or_default());
            }
        });
    }
}

/// The font style menu: Apply variable, then the styles of the current font, the current one checked.
fn font_style_menu(id: &str, def: &TextStyle, style_resp: &Response, out: &mut Frame) {
    crate::right::menu_popup(style_resp).width(200.0).show(|ui| {
        if crate::right::menu_item(ui, tr("Apply variable"), "") {
            crate::variable_ui::open_style_weight(ui, id, style_resp.rect.left_bottom());
            ui.close();
            return;
        }
        ui.rule();
        egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
            for s in figcraft_text::family_styles(&def.font_family) {
                let mark = if def.font_style == s { "✓ " } else { "   " };
                if crate::right::menu_item(ui, &format!("{mark}{s}"), "") {
                    set_text(def, id, out, |d| d.set_font_style(s.clone()));
                    ui.close();
                }
            }
        });
    });
}

/// A text style's typography in the editor: a sample, then font, style, size, line height and
/// letter spacing; a change redefines the style (every linked char follows). Each field takes a
/// variable: the font and style menus start with Apply variable, the other fields show a variable
/// button on hover, and a bound field shows its variable instead of its value.
fn text_properties(ui: &mut Ui, doc: &Document, style: &Style, def: &TextStyle, out: &mut Frame) {
    let id = style.id.as_str();
    text_sample_header(ui, def, out);
    // The dropdowns' menus open outside the dark scope (they're regular popups).
    let (family_resp, style_resp) = crate::theme::on_dark(ui, |ui| text_property_fields(ui, doc, style, def, out));
    if let Some(family_resp) = family_resp {
        font_family_menu(ui, doc, id, def, &family_resp, out);
    }
    if let Some(sr) = style_resp {
        font_style_menu(id, def, &sr, out);
    }
    if let StyleKind::Text { paragraph, .. } = &style.kind {
        paragraph_rows(ui, paragraph);
    }
}

/// What a text style sets at the paragraph level (#1829), when it sets anything: the spacing,
/// indent, list style and OpenType features (as `+tnum -liga`). A layer's Type settings edit
/// them; Update from selection takes them into the style.
fn paragraph_rows(ui: &mut Ui, ps: &ParagraphStyle) {
    let mut rows: Vec<String> = Vec::new();
    if ps.paragraph_spacing != 0.0 {
        let label = tr("Paragraph spacing");
        rows.push(format!("{label}: {}", trim_num(ps.paragraph_spacing)));
    }
    if ps.paragraph_indent != 0.0 {
        let label = tr("Paragraph indent");
        rows.push(format!("{label}: {}", trim_num(ps.paragraph_indent)));
    }
    match ps.list {
        ListStyle::None => {}
        ListStyle::Bulleted => rows.push(tr("Bulleted list").into()),
        ListStyle::Numbered => rows.push(tr("Numbered list").into()),
    }
    match ps.wrap_style {
        WrapStyle::Auto => {}
        WrapStyle::Balance => rows.push(format!("{}: {}", tr("Wrap style"), tr("Balance"))),
        WrapStyle::Pretty => rows.push(format!("{}: {}", tr("Wrap style"), tr("Pretty"))),
    }
    if !ps.features.is_empty() {
        rows.push(ps.features.iter().map(|(tag, on)| format!("{}{tag}", if *on { '+' } else { '-' })).collect::<Vec<_>>().join(" "));
    }
    if rows.is_empty() {
        return;
    }
    ui.add_space(4.0);
    for row in rows {
        caption(ui, &row);
    }
}

fn stroke_fields(ui: &mut Ui, style: &Style, out: &mut Frame) {
    caption(ui, tr("Share stroke settings from selection"));
    let shared = &style.stroke_settings;
    let fields = [
        ("weight", tr("Stroke weight"), shared.weight.is_some()),
        ("align", tr("Alignment"), shared.align.is_some()),
        ("dashes", tr("Dashes"), shared.dashes.is_some()),
    ];
    for (field, label, on) in fields {
        if crate::widgets::checkbox(ui, on, label) {
            let keys = fields.iter().filter_map(|&(key, _, checked)| (checked != (key == field)).then_some(key)).collect();
            out.act = Some(Act::StrokeFields(style.id.clone(), keys));
        }
    }
}

/// Editing one style: name, description, its values (paints open the colour picker; text styles
/// have their typography), update from the selection, delete.
fn editor(ui: &mut Ui, doc: &Document, p: &mut Picker, out: &mut Frame) {
    let slot = p.slot;
    let has_selection = !p.ids.is_empty();
    let Some(e) = p.edit.as_mut() else { return };
    let Some(style) = by_id(doc, &e.id).cloned() else {
        out.act = Some(Act::Back);
        return;
    };
    let (hr, _) = ui.allocate_exact_size(vec2(W, 24.0), Sense::hover());
    if menu_icon(ui, Rect::from_min_size(hr.min, vec2(24.0, 24.0)), Icon::ChevronLeft, tr("Back to styles"), false).clicked() {
        out.act = Some(Act::Back);
    }
    ui.add_space(6.0);
    caption(ui, tr("Name"));
    let r = ui.add(egui::TextEdit::singleline(&mut e.name).font(regular(11.0)).desired_width(W));
    if e.focus {
        r.request_focus();
        let mut state = egui::TextEdit::load_state(ui.ctx(), r.id).unwrap_or_default();
        let all = egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(e.name.chars().count()));
        state.cursor.set_char_range(Some(all));
        egui::TextEdit::store_state(ui.ctx(), r.id, state);
        e.focus = false;
    }
    crate::widgets::select_all_on_focus(ui, &r, &e.name);
    ui.add_space(6.0);
    caption(ui, tr("Description"));
    ui.add(egui::TextEdit::multiline(&mut e.description).font(regular(11.0)).desired_width(W).desired_rows(2));
    ui.add_space(8.0);
    caption(ui, tr("Properties"));
    // The properties scroll when they don't fit between here and the window's bottom, keeping room
    // for the buttons below them (a style with several shadows has many rows).
    let room = ui.ctx().content_rect().max.y - ui.cursor().min.y - EDITOR_FOOTER_H;
    egui::ScrollArea::vertical().id_salt("style_editor_scroll").max_height(room.max(ROW_H * 3.0)).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        if slot == StyleSlot::Stroke && has_selection {
            stroke_fields(ui, &style, out);
        }
        match &style.kind {
            StyleKind::Paint { paints } if paints.is_empty() => caption(ui, tr("No paints")),
            StyleKind::Paint { paints } => {
                // Top of the list paints on top: show in reverse like the Fill section.
                for (i, paint) in paints.iter().enumerate().rev() {
                    let label = format!("{}  {:.0}%", tr(&paint.label()), paint.opacity * 100.0);
                    let clicked = property_row(ui, &label, Some(paint), slot);
                    // A solid paint's colour takes a variable.
                    let on_binding = matches!(paint.kind, PaintKind::Solid { .. })
                        && binding_cell(ui, doc, &style, &label, &format!("fills/{i}/color"), figcraft_doc::VariableType::Color, out);
                    if clicked && !on_binding {
                        out.act = Some(Act::EditPaint(style.id.clone(), i));
                    }
                }
            }
            StyleKind::Effect { effects } => {
                for (i, fx) in effects.iter().enumerate().rev() {
                    let name = tr(fx.label());
                    property_row(ui, name, None, slot);
                    if let Some((field, kind)) = effect_binding(fx, i) {
                        binding_cell(ui, doc, &style, name, &field, kind, out);
                    }
                    for (label, field, value) in effect_number_fields(fx, i) {
                        field_row(ui, label, &value);
                        binding_cell(ui, doc, &style, &format!("{name}, {label}"), &field, figcraft_doc::VariableType::Number, out);
                    }
                }
            }
            StyleKind::Grid { grids } => {
                for (i, g) in grids.iter().enumerate() {
                    let name = grid_label(g);
                    property_row(ui, &name, None, slot);
                    let size = format!("layoutGrids/{i}/size");
                    binding_cell(ui, doc, &style, &name, &size, figcraft_doc::VariableType::Number, out);
                    let fields = grid_number_fields(&style, g, i);
                    // A field the grid doesn't use leaves with its chip: the keyboard goes to the size.
                    let back = ui.data(|d| d.get_temp::<(String, String)>(binding_return_id()));
                    let prefix = format!("layoutGrids/{i}/");
                    if back.is_some_and(|(s, f)| s == style.id && f.starts_with(&prefix) && f != size && !fields.iter().any(|(_, x, _)| *x == f)) {
                        return_focus_to(ui, &style.id, &size);
                    }
                    for (label, field, value) in fields {
                        field_row(ui, label, &value);
                        binding_cell(ui, doc, &style, &format!("{name}, {label}"), &field, figcraft_doc::VariableType::Number, out);
                    }
                }
            }
            StyleKind::Text { style: def, .. } => text_properties(ui, doc, &style, def, out),
            StyleKind::Animation { animation: a } => {
                let label = trf(
                    "{kind} · {duration} ms · delay {delay} ms · {easing}",
                    &[("kind", &tr(a.kind.name())), ("duration", &a.duration_ms), ("delay", &a.delay_ms), ("easing", &tr(a.easing.name()))],
                );
                property_row(ui, &label, None, slot);
            }
        }
    });
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if has_selection && menu_button(ui, tr("Update from selection")).on_hover_text(tr("Take the values from the first selected layer")).clicked()
        {
            out.act = Some(Act::UpdateFromSelection(style.id.clone()));
        }
        if menu_button(ui, tr("Delete")).on_hover_text(tr("Delete the style (layers keep their values)")).clicked() {
            out.act = Some(Act::Delete(style.id.clone()));
        }
    });
}

/// Write the typed name and description of the style being edited, when they changed, to the
/// file in front.
fn commit_edit(app: &mut FigApp, e: &Editing) {
    let Some(s) = app.session.doc().ok().and_then(|d| by_id(d, &e.id)) else { return };
    let name = e.name.trim();
    let mut q = json!({"style": e.id});
    if !name.is_empty() && name != s.name {
        q["name"] = json!(name);
    }
    if e.description != s.description {
        q["description"] = json!(e.description);
    }
    if q.as_object().is_some_and(|o| o.len() > 1) {
        app.run("style.update", q);
    }
}

/// [`commit_edit`] to open file `uid`, in front or not (nothing when it closed).
fn commit_edit_in(app: &mut FigApp, uid: u64, e: &Editing) {
    let Ok(forward) = app.session.bring_forward(&json!(uid)) else { return };
    commit_edit(app, e);
    app.session.put_back(forward);
}

/// The picker popover (call once per frame).
pub fn show(app: &mut FigApp, ctx: &egui::Context) {
    open_requested(app, ctx);
    let Some(mut p) = app.ui.style_picker.take() else { return };
    // A new selection or file in front closes the picker (it acts on the layers it was opened
    // for); the style being edited keeps its typed name in its own file.
    if app.session.selection() != p.ids || front(app) != p.doc {
        if let Some(e) = &p.edit {
            commit_edit_in(app, p.doc, e);
        }
        app.ui.style_picker_popover = None;
        return;
    }
    let Ok(doc) = app.session.ds().map(|d| d.text_preview.clone().unwrap_or_else(|| d.doc.clone())) else { return };
    let screen = ctx.content_rect();
    // Beside the Design panel, on its canvas side; further out while the colour picker (which
    // sits there) is open.
    let gap = if app.ui.picker.is_some() { 32.0 + 260.0 } else { 32.0 };
    // Mirrored, the panel as drawn: a small window draws it narrower than asked, and a narrow one
    // across the window, so the asked width would put the picker over it.
    let panel = if app.ui.mirrored {
        app.ui.right_panel_rect.map_or_else(|| egui::Rangef::new(screen.min.x, screen.min.x + app.ui.right_width), |r| r.x_range())
    } else {
        egui::Rangef::new(screen.max.x - app.ui.right_width, screen.max.x)
    };
    let x = crate::popover::beside_panel(panel, W, gap, app.ui.mirrored);
    let y = p.y.clamp(screen.min.y + 48.0, (screen.max.y - 460.0).max(screen.min.y + 48.0));
    // Opening unfolds the folder of the style in use, so the list can scroll to it.
    if p.reveal
        && p.edit.is_none()
        && let Some(f) = applied_fold(app, &doc, &p)
    {
        app.ui.style_folds.remove(&f);
    }
    let mut out = Frame { act: None, hover: None, budget: 4 };
    // The title and the X are the shared popover's now; the list keeps its tools row.
    let title = if p.edit.is_some() { tr("Edit style") } else { p.slot.title() };
    let mut pop = app.ui.style_picker_popover.take().unwrap_or_else(|| Popover::new("style_picker_area", title).pad(PAD).surface(Surface::Menu));
    pop.title = title.to_string();
    // Clicks in the colour picker editing this picker's style, in the variable picker binding one
    // of its fields, or in a menu the editor opened, keep it open.
    let picker_rect =
        app.ui.picker.as_ref().filter(|t| matches!(t, PickerTarget::Style { .. })).and(ctx.memory(|m| m.area_rect(crate::colorpicker::window_id())));
    let stop_rect = app.ui.stop_picker_popover.as_ref().map(|p| p.rect).filter(|r| r.is_positive());
    let variables = crate::variable_ui::picker_rect(ctx);
    let holds: Vec<Rect> = picker_rect.into_iter().chain(stop_rect).chain(variables).collect();
    let was_open = ctx.data(|d| d.get_temp::<bool>(variables_open_id())).unwrap_or(false);
    let escape = variables.is_some() || picker_rect.is_some() || stop_rect.is_some() || was_open;
    let closed = pop.show(ctx, Open::At(pos2(x, y)), Hold { rects: &holds, escape }, |ui| {
        if p.edit.is_some() {
            editor(ui, &doc, &mut p, &mut out);
        } else {
            listing(app, ui, &doc, &mut p, &mut out);
        }
    });
    let open = crate::variable_ui::picker_open(ctx);
    ctx.data_mut(|d| d.insert_temp(variables_open_id(), open));
    let mut close = closed;
    let ids = p.ids.clone();
    let slot = p.slot;
    let paint = p.paint;
    let colors = p.colors.clone();
    // The canvas shows the style or colour variable under the pointer on what the picker acts on.
    if !close
        && out.act.is_none()
        && let Some((cmd, params)) = out.hover.as_ref().and_then(|h| pick_command(h, &ids, slot, paint, colors.as_deref()))
    {
        app.preview_text(ctx, cmd, params);
    }
    match out.act {
        Some(pick @ (Act::Apply(_) | Act::Bind(_))) => {
            if let Some((cmd, params)) = pick_command(&pick, &ids, slot, paint, colors.as_deref()) {
                app.run(cmd, params);
            }
            close = true;
        }
        Some(Act::Detach) => {
            match &colors {
                Some(targets) => app.run("selection.detachColor", json!({"targets": targets})),
                None => app.run("style.detach", json!({"ids": ids, "which": slot.key()})),
            };
        }
        Some(Act::Create) => {
            let name = next_name(&doc, slot.default_name());
            let made = match &colors {
                Some(targets) => app.run("selection.createColorStyle", json!({"targets": targets, "name": name})),
                None => app.run("style.create", json!({"type": slot.create_type(), "name": name, "from": ids.first()})),
            };
            if let Some(id) = made.as_ref().and_then(|v| v["id"].as_str()) {
                p.query.clear();
                p.edit = Some(Editing { id: id.to_string(), name, description: String::new(), focus: true });
            }
        }
        Some(Act::CreateVariable) => {
            // The new variable ("Color n" in the file's first collection) is bound to the row and
            // listed as the one in use; it is renamed or moved in the Variables window.
            if let Some(targets) = &colors
                && app.run("selection.createColorVariable", json!({"targets": targets})).is_some()
            {
                p.query.clear();
                p.reveal = true;
            }
        }
        Some(Act::OpenSource { library, style, path }) => {
            let tabs_before = app.session.docs.len();
            // A document-supplied path must pass the library loader's local-file checks.
            if !app.session.libraries.load(&path).is_ok_and(|lib| lib.manifest.id == library) {
                app.toast(tr("The source library is unavailable"));
            } else if app.run("file.open", json!({"path": path})).is_some() {
                let uid = front(app);
                // A newly opened tab joins the drawing window at the end of its frame.
                let owner = if app.session.active >= tabs_before { app.windows.current } else { app.windows.of(uid) };
                ctx.data_mut(|d| d.insert_temp(source_request_id(owner), Some(SourceRequest { uid, slot, library, style })));
                ctx.request_repaint_of(crate::windows::viewport(owner));
                app.ui.style_picker_popover = None;
                return;
            }
        }
        Some(Act::Edit(id)) => p.edit = by_id(&doc, &id).map(editing),
        Some(Act::Back) => {
            if let Some(e) = p.edit.take() {
                commit_edit(app, &e);
            }
        }
        Some(Act::EditPaint(id, index)) => {
            if let Some(e) = &p.edit {
                commit_edit(app, e);
            }
            app.open_picker(PickerTarget::Style { id, index }, None);
        }
        Some(Act::Unbind(id, field)) => {
            app.run("style.bind", json!({"style": id, "field": field}));
        }
        Some(Act::SetText(id, def)) => {
            let picked = match by_id(&doc, &id).map(|s| &s.kind) {
                Some(StyleKind::Text { style, .. }) => style.font_family != def.font_family,
                _ => false,
            };
            app.run("style.update", json!({"style": id, "value": def}));
            if picked {
                crate::missing_fonts::fetch(app, &def.font_family);
            }
        }
        Some(Act::UpdateFromSelection(id)) => {
            let mut params = json!({"style": id, "from": ids.first()});
            if slot == StyleSlot::Stroke {
                params["target"] = json!("stroke");
            }
            app.run("style.update", params);
        }
        Some(Act::StrokeFields(id, keys)) => {
            app.run("style.update", json!({"style": id, "strokeFields": keys, "strokeFrom": ids.first()}));
        }
        Some(Act::Delete(id)) => {
            app.run("style.delete", json!({"style": id}));
            p.edit = None;
        }
        Some(Act::ToggleFolder(f)) => {
            if !app.ui.style_folds.remove(&f) {
                app.ui.style_folds.insert(f);
            }
        }
        Some(Act::ToggleView) => app.ui.style_grid = !app.ui.style_grid,
        None => {}
    }
    if close {
        if let Some(e) = &p.edit {
            commit_edit(app, e);
        }
        if matches!(app.ui.picker, Some(PickerTarget::Style { .. })) {
            crate::colorpicker::close(app);
        }
        ctx.data_mut(|d| {
            d.remove::<(String, String)>(binding_return_id());
            d.remove::<bool>(variables_open_id());
        });
        app.ui.style_picker_popover = None;
    } else {
        app.ui.style_picker = Some(p);
        app.ui.style_picker_popover = Some(pop);
    }
}

/// Open the style editor on this file's style `id` (from the Local styles list).
fn edit_local(app: &mut FigApp, ui: &Ui, slot: StyleSlot, id: &str) {
    let y = ui.input(|i| i.pointer.interact_pos()).map_or(140.0, |p| p.y - 12.0);
    let edit = app.session.doc().ok().and_then(|d| d.style(id).map(editing));
    open_editing(app, slot, edit, y);
}

/// `style.move` for the shown style `from` dropped at shown position `to` (`shown` in display
/// order): before the style that ends up under it, into the folder of its new neighbour above
/// (below at the top).
fn drop_move(local: &[&Style], shown: &[&Style], from: usize, to: usize) -> Option<Value> {
    let moved = shown.get(from)?;
    let rest: Vec<&Style> = shown.iter().enumerate().filter(|(i, _)| *i != from).map(|(_, s)| *s).collect();
    let below = rest.get(to);
    let above = to.checked_sub(1).and_then(|i| rest.get(i));
    let near = above.into_iter().chain(below).find(|s| s.kind.type_name() == moved.kind.type_name())?;
    let mut q = json!({"styles": [moved.id], "folder": folder(&near.name)});
    // Type and folder grouping can put the next displayed row earlier in document order.
    // At the end of a folder, insert immediately after our neighbour in the document.
    let before = if below.is_some_and(|s| s.kind.type_name() == near.kind.type_name() && folder(&s.name) == folder(&near.name)) {
        below
    } else {
        local.iter().skip_while(|s| s.id != near.id).skip(1).find(|s| s.id != moved.id)
    };
    if let Some(b) = before {
        q["before"] = json!(b.id);
    }
    Some(q)
}

/// `style.move` for a new folder `name` around the `picked` styles of `shown` (display order):
/// inside the folder of the first of them, where that one is listed.
fn new_folder(shown: &[&Style], picked: &[String], first: &Style, name: &str) -> Result<Value, &'static str> {
    use figcraft_engine::cmd::variables::{NAME_MAX, tidy_name};
    let name = tidy_name(name);
    if name.is_empty() {
        return Err(tr("Enter a folder name"));
    }
    let path = tidy_name(&format!("{}/{name}", folder(&first.name)));
    // style.move would cut a longer path, and the cut could split a folder name.
    if path.chars().count() > NAME_MAX {
        return Err(tr("Folder name is too long. Choose a shorter name."));
    }
    // Compare folders as the list shows them: "Primary / Red" sits in "Primary".
    let prefix = format!("{path}/");
    if shown.iter().any(|s| format!("{}/", tidy_name(folder(&s.name))).starts_with(&prefix)) {
        return Err(tr("Folder already exists. Choose a different name."));
    }
    let members: Vec<_> = shown.iter().filter(|s| picked.contains(&s.id)).map(|s| &s.id).collect();
    let mut q = json!({"styles": members, "folder": path});
    if let Some(b) = shown.iter().skip_while(|s| s.id != first.id).find(|s| !picked.contains(&s.id)) {
        q["before"] = json!(b.id);
    }
    Ok(q)
}

/// The new folder's name field in the Local styles list (state under `id`): the `style.move` that
/// `submit` builds from the entered name. A refused name stays in the open field, with a toast.
fn new_folder_field(app: &mut FigApp, ui: &mut Ui, id: Id, indent: f32, submit: impl FnOnce(&str) -> Result<Value, &'static str>) -> Option<Value> {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
    let text_r = Rect::from_min_max(pos2(r.min.x + widgets::PAD + indent, r.min.y + 2.0), pos2(r.max.x - widgets::PAD, r.max.y - 2.0));
    let start = ui.data_mut(|d| d.remove_temp::<String>(id.with("start")));
    let (out, mut open) = widgets::rename_field(ui, id.with("name"), start.as_deref().unwrap_or(""), text_r, regular(11.0), start.is_some());
    let mut q = None;
    if let Some(name) = out {
        match submit(&name) {
            Ok(v) => q = Some(v),
            Err(message) => {
                app.toast(message);
                ui.data_mut(|d| d.insert_temp(id.with("start"), name));
                open = true;
            }
        }
    }
    if !open {
        ui.data_mut(|d| d.remove::<(String, Vec<String>)>(id));
    }
    q
}

/// The id of the folder caption being renamed in the Local styles list (temp data).
fn folder_rename_id() -> Id {
    Id::unique("local_style_folder_rename")
}

#[derive(Clone, Default)]
struct StyleSelection {
    ids: Vec<String>,
    anchor: Option<String>,
}

impl StyleSelection {
    fn pick(&mut self, shown: &[&Style], index: usize, range: bool) {
        let anchor = self.anchor.as_ref().and_then(|id| shown.iter().position(|s| s.id == *id));
        // Folders belong to one style type. A pick in another section starts a new selection.
        if anchor.is_none() {
            self.ids.clear();
        }
        if let Some(start) = anchor.filter(|_| range) {
            self.ids = shown[start.min(index)..=start.max(index)].iter().map(|s| s.id.clone()).collect();
        } else {
            let id = &shown[index].id;
            self.anchor = Some(id.clone());
            if self.ids.contains(id) {
                self.ids.retain(|other| other != id);
            } else {
                self.ids.push(id.clone());
            }
        }
    }
}

/// The Design panel's Local styles (shown with nothing selected): this file's styles by type
/// and folder, followed by recently pasted styles in paste order. A click edits a style,
/// Ctrl/⌘-click or Space toggles it and Shift-click picks a range. Right-click or Shift+F10 offers
/// edit, copy (to paste into another file), duplicate, delete and a new folder around the picked
/// styles (named in place). Dragging a row moves it into the folder it lands in. Right-click on a
/// folder renames it and the styles of that type in it.
pub fn local_styles(app: &mut FigApp, ui: &mut Ui, doc: &Document) {
    let t = Tokens::get(ui.ctx());
    let renaming: Option<String> = ui.data(|d| d.get_temp(folder_rename_id()));
    let Ok(uid) = app.session.ds().map(|ds| ds.uid) else { return };
    let selection_id = Id::unique(("local_style_selection", uid));
    let new_folder_id = selection_id.with("new_folder");
    let mut picked: StyleSelection = ui.data(|d| d.get_temp(selection_id)).unwrap_or_default();
    let grouping: Option<(String, Vec<String>)> = ui.data(|d| d.get_temp(new_folder_id));
    let mut run: Option<(&'static str, Value)> = None;
    let mut edit: Option<(StyleSlot, String)> = None;
    let mut copy: Option<&Style> = None;
    let local: Vec<_> = library::local_styles(doc).filter(|s| !matches!(s.kind, StyleKind::Animation { .. })).collect();
    let pasted = app.session.ds().ok().and_then(|ds| app.ui.pasted_styles.get(&ds.uid));
    // Only the trailing run of pastes stays below the grouped list. Moving a row or creating
    // another style lets the preceding rows return to their usual type and folder.
    let split = local.iter().rposition(|s| !pasted.is_some_and(|ids| ids.contains(&s.id))).map_or(0, |i| i + 1);
    let (ordinary, tail) = local.split_at(split);
    let mut shown = Vec::with_capacity(local.len());
    for slot in [StyleSlot::Text, StyleSlot::Fill, StyleSlot::Effect, StyleSlot::Grid] {
        for (_, group) in by_folder(ordinary.iter().copied().filter(|s| slot.holds(&s.kind))) {
            shown.extend(group);
        }
    }
    shown.extend_from_slice(tail);
    let mut drag = crate::list_drag::ListDrag::in_order(ui, "local_styles");
    let mut index = 0;
    let mut target_row = None;
    for section in shown.chunk_by(|a, b| a.kind.type_name() == b.kind.type_name()) {
        let slot = match section[0].kind {
            StyleKind::Paint { .. } => StyleSlot::Fill,
            StyleKind::Text { .. } => StyleSlot::Text,
            StyleKind::Effect { .. } => StyleSlot::Effect,
            StyleKind::Grid { .. } => StyleSlot::Grid,
            StyleKind::Animation { .. } => continue,
        };
        crate::right::row(ui, 24.0, |ui| widgets::label(ui, slot.title(), t.text_secondary));
        // Selection and new folders stay within one style type, wherever its rows are listed.
        let kind = section[0].kind.type_name();
        let same_type: Vec<&Style> = shown.iter().copied().filter(|s| s.kind.type_name() == kind).collect();
        let section_start = index;
        // The new folder's name field goes right above the first of the styles it gathers.
        let grouped = grouping.as_ref().filter(|(key, _)| key == slot.key()).map(|(_, ids)| ids);
        let anchor = grouped.and_then(|ids| same_type.iter().find(|s| ids.contains(&s.id))).map(|s| s.id.as_str());
        for list in section.chunk_by(|a, b| folder(&a.name) == folder(&b.name)) {
            let first = list[0];
            let f = folder(&first.name);
            let indent = if f.is_empty() { 0.0 } else { 12.0 };
            if !f.is_empty() {
                let w = ui.available_width();
                let (r, resp) = ui.allocate_exact_size(vec2(w, 24.0), Sense::click());
                let text_r = Rect::from_min_max(pos2(r.min.x + widgets::PAD, r.min.y + 2.0), pos2(r.max.x - widgets::PAD, r.max.y - 2.0));
                if renaming.as_deref() == Some(&first.id) {
                    // Focused as it is first drawn: a focus asked for before its field is drawn
                    // isn't in the screen reader tree (UI Automation aborts the app, #224).
                    let start = ui.data_mut(|d| d.remove_temp::<bool>(folder_rename_id().with("start"))).unwrap_or(false);
                    let (out, open) = widgets::rename_field(ui, folder_rename_id().with(&first.id), f, text_r, regular(11.0), start);
                    if let Some(name) = out {
                        // Each type lists its own folders, so the rename leaves other types' styles alone.
                        run = Some(("style.renameFolder", json!({"folder": f, "name": name, "type": kind})));
                    }
                    if !open {
                        ui.data_mut(|d| d.remove::<String>(folder_rename_id()));
                    }
                } else {
                    let resp = resp.tip(f);
                    crate::bidi::paint_name(ui.painter(), text_r.left_center(), f, semibold(11.0), t.text, text_r.width());
                    crate::right::context_popup(&resp).show(|ui| {
                        if crate::right::menu_item(ui, tr("Rename folder"), "") {
                            ui.data_mut(|d| d.insert_temp(folder_rename_id(), first.id.clone()));
                            ui.data_mut(|d| d.insert_temp(folder_rename_id().with("start"), true));
                            ui.close();
                        }
                    });
                }
            }
            for &s in list {
                if anchor == Some(s.id.as_str())
                    && let Some(ids) = grouped
                    && let Some(q) = new_folder_field(app, ui, new_folder_id, indent, |name| new_folder(&same_type, ids, s, name))
                {
                    run = Some(("style.move", q));
                    picked = StyleSelection::default();
                }
                let w = ui.available_width();
                let (_, r) = ui.allocate_space(vec2(w, 28.0));
                let resp = ui.interact(r, selection_id.with(&s.id), Sense::click());
                let is_picked = picked.ids.contains(&s.id);
                if is_picked {
                    ui.painter().rect_filled(r, CornerRadius::ZERO, t.selected_row);
                } else if resp.hovered() {
                    ui.painter().rect_filled(r, CornerRadius::ZERO, t.hover);
                }
                let x = r.min.x + widgets::PAD + indent;
                let icon_r = Rect::from_center_size(pos2(x + 8.0, r.center().y), vec2(16.0, 16.0));
                match &s.kind {
                    StyleKind::Paint { paints } => {
                        let p = paints.last().cloned().unwrap_or_else(|| Paint::solid(figcraft_color::Color::TRANSPARENT));
                        widgets::paint_swatch(ui.painter(), icon_r, &p);
                    }
                    _ => icons::paint(ui.painter(), icon_r, slot.icon(), t.icon_secondary),
                }
                let mut right = r.max.x - widgets::PAD;
                if is_picked {
                    let mark = ui.painter().text(pos2(right, r.center().y), Align2::RIGHT_CENTER, "✓", regular(12.0), t.text);
                    right -= mark.width() + 8.0;
                }
                if let Some(def) = text_def(s) {
                    let meta = ui.painter().text(pos2(right, r.center().y), Align2::RIGHT_CENTER, text_meta(def), regular(10.0), t.text_secondary);
                    right -= meta.width() + 8.0;
                }
                crate::bidi::paint_name(ui.painter(), pos2(x + 24.0, r.center().y), leaf(&s.name), regular(11.0), t.text, right - (x + 24.0));
                let tip = if s.description.is_empty() { s.name.clone() } else { format!("{}\n{}", s.name, s.description) };
                let resp = resp.tip(tip);
                crate::a11y::list_item(&resp, leaf(&s.name), is_picked);
                let space = resp.has_focus() && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Space));
                if space || resp.clicked() {
                    let mods = ui.input(|i| i.modifiers);
                    if space || mods.command || mods.shift {
                        picked.pick(section, index - section_start, mods.shift);
                    } else {
                        picked = StyleSelection { ids: Vec::new(), anchor: Some(s.id.clone()) };
                        edit = Some((slot, s.id.clone()));
                    }
                }
                if resp.has_focus()
                    && ui.input_mut(|i| {
                        if i.modifiers.alt || i.modifiers.shift {
                            return false;
                        }
                        let key = i.consume_key(egui::Modifiers::COMMAND, egui::Key::C);
                        let before = i.events.len();
                        i.events.retain(|e| !matches!(e, egui::Event::Copy));
                        key || i.events.len() != before
                    })
                {
                    copy = Some(s);
                }
                let closed = crate::right::row_menu(&resp, r, |ui| {
                    if crate::right::menu_item(ui, tr("Edit style"), "") {
                        edit = Some((slot, s.id.clone()));
                        ui.close();
                    }
                    if crate::right::menu_item(ui, tr("Copy style"), "") {
                        copy = Some(s);
                        ui.close();
                    }
                    if crate::right::menu_item(ui, tr("New folder"), "") {
                        // Around the picked styles when this is one of them, else around this one.
                        if !is_picked {
                            picked = StyleSelection { ids: vec![s.id.clone()], anchor: Some(s.id.clone()) };
                        }
                        ui.data_mut(|d| {
                            d.insert_temp(new_folder_id, (slot.key().to_string(), picked.ids.clone()));
                            d.insert_temp(new_folder_id.with("start"), String::new());
                        });
                        ui.close();
                    }
                    if crate::right::menu_item(ui, tr("Duplicate"), "") {
                        run = Some(("style.duplicate", json!({"style": s.id})));
                        ui.close();
                    }
                    if crate::right::menu_item(ui, tr("Delete"), "") {
                        run = Some(("style.delete", json!({"style": s.id})));
                        ui.close();
                    }
                });
                if closed {
                    resp.request_focus();
                }
                if ui.rect_contains_pointer(r.expand2(vec2(0.0, r.height() / 2.0))) {
                    target_row = Some(index);
                }
                drag.row(ui, index, r, r, || leaf(&s.name).to_string());
                index += 1;
            }
        }
    }
    let target_kind = target_row.map(|i| shown[i].kind.type_name());
    let dropped = drag.finish_if(ui, |from| shown.get(from).is_some_and(|s| Some(s.kind.type_name()) == target_kind));
    if let Some((from, to)) = dropped
        && let Some(q) = drop_move(&local, &shown, from, to)
        && app.run("style.move", q).is_some()
        && target_row.is_some_and(|index| index < ordinary.len())
        && let Ok(ds) = app.session.ds()
        && let Some(ids) = app.ui.pasted_styles.get_mut(&ds.uid)
    {
        ids.remove(&shown[from].id);
    }
    ui.data_mut(|d| d.insert_temp(selection_id, picked));
    if let Some((cmd, q)) = run {
        app.run(cmd, q);
    }
    if let Some((slot, id)) = edit {
        edit_local(app, ui, slot, &id);
    }
    if let Some(s) = copy {
        copy_style(app, s, doc);
    }
}

mod clipboard;
use clipboard::copy_style;
pub(crate) use clipboard::{STYLE_CLIP, paste_style};

#[cfg(test)]
mod tests;
