//! Dev Mode extras in the Inspect tab: annotations (notes with pinned properties and a category)
//! drawn as callouts in their category's colour on the canvas and edited in the panel, the
//! categories and the filter of the callouts, the handoff status of the selected frames (with the
//! focus view and Compare changes), the list of frames and sections that are ready for dev, the
//! focus view's bar, Connect to code (a component's link to its code component), dev resources
//! (links for developers), measurements kept on the canvas and the plugins that only read the
//! document.

use std::sync::{Arc, mpsc};

use egui::{Align2, Color32, CornerRadius, Id, Key, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};
use figcraft_doc::{Annotation, AnnotationCategory, CodeLink, DevStatus, Document, Measurement, NodeId};
use figcraft_engine::annotations::{self, PINNABLE, Pinnable};
use figcraft_engine::code_connect;
use figcraft_engine::codegen::{CodeLang, code_for};
use figcraft_engine::dev_measurements::{self, Placed};
use figcraft_engine::devinspect::{self, DevItem, Prop};
use figcraft_engine::plugins::Access;
use figcraft_engine::snap::Guide;
use figcraft_engine::{components, dev_resources, responsive};
use serde_json::json;

use crate::FigApp;
use crate::a11y::Tip;
use crate::i18n::{tr, tr_noop, trf, trn};
use crate::icons::{self, Icon};
use crate::right::{menu_check, menu_item, menu_item_with, menu_popup, prop_row, row};
use crate::theme::{ACCENT, Tokens, doc_c32, regular, semibold};
use crate::widgets::{self, DropLead, PAD};

/// Width of an annotation callout on the canvas.
const CALLOUT_W: f32 = 220.0;
/// Gap between a layer and its callouts.
const CALLOUT_GAP: f32 = 24.0;

/// The status filters of the ready-for-dev list.
const FILTERS: [(Option<DevStatus>, bool, &str); 4] = [
    (Some(DevStatus::ReadyForDev), false, tr_noop("Ready for dev")),
    (Some(DevStatus::ReadyForDev), true, tr_noop("Changed")),
    (Some(DevStatus::Completed), false, tr_noop("Completed")),
    (None, false, tr_noop("Any status")),
];

/// Which annotations the canvas shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum CategoryFilter {
    #[default]
    All,
    Uncategorized,
    /// One category, by id.
    Only(String),
}

impl CategoryFilter {
    /// From `all`, `none` or a category id or name.
    pub fn parse(doc: &Document, s: &str) -> Option<Self> {
        match s.trim() {
            k if k.eq_ignore_ascii_case("all") => Some(Self::All),
            k if k.eq_ignore_ascii_case("none") => Some(Self::Uncategorized),
            k => annotations::find_category(annotations::categories(doc), k).map(|c| Self::Only(c.id.clone())),
        }
    }

    pub fn id(&self) -> &str {
        match self {
            Self::All => "all",
            Self::Uncategorized => "none",
            Self::Only(id) => id,
        }
    }

    fn shows(&self, doc: &Document, a: &Annotation) -> bool {
        let cat = annotations::category_of(doc, a);
        match self {
            Self::All => true,
            Self::Uncategorized => cat.is_none(),
            Self::Only(id) => cat.is_some_and(|c| c.id == *id),
        }
    }

    fn label(&self, doc: &Document) -> String {
        match self {
            Self::All => tr("All categories").into(),
            Self::Uncategorized => tr("No category").into(),
            Self::Only(id) => {
                annotations::categories(doc).iter().find(|c| c.id == *id).map(|c| c.name.clone()).unwrap_or_else(|| tr("All categories").into())
            }
        }
    }
}

/// Dev Mode UI state: the filters of the ready list and of the annotations, the compare view, and
/// what the canvas, the lists and the code show, recomputed only when the document (its
/// revision), the page or the choice change.
#[derive(Default)]
pub struct DevUi {
    /// The layer whose new-note field takes the keyboard focus once its section draws (the
    /// Annotation tool asked for that layer's note).
    pub focus_new_note: Option<NodeId>,
    pub filter: usize,
    pub categories: CategoryFilter,
    pub compare: Option<crate::dev_compare::CompareView>,
    annotated: Vec<NodeId>,
    annotated_key: Option<(u64, u64, NodeId)>,
    /// The measurements kept on the current page, with their lines.
    measured: Vec<Placed>,
    measured_key: Option<(u64, u64, NodeId)>,
    ready: Vec<DevItem>,
    ready_key: Option<(u64, u64, usize)>,
    /// Every ready-for-dev frame (the focus view's previous / next).
    focus_list: Vec<NodeId>,
    focus_key: Option<(u64, u64)>,
    code: Option<((u64, u64, NodeId, CodeLang), String)>,
    pub code_plugin: Option<String>,
    plugin_snippet: Option<(SnippetKey, Snippet)>,
    generating: Option<(SnippetKey, mpsc::Receiver<Snippet>)>,
    playground: Playground,
    /// The callout or measurement picked on the canvas, with the selection it was picked with
    /// (Delete removes it only while that selection stands).
    pub picked: Option<(Picked, Vec<NodeId>)>,
    /// A callout or measurement being pressed or dragged.
    press: Option<Press>,
    /// The callouts drawn last frame (screen rects, the topmost last), for the pointer.
    callouts: Vec<(Rect, Picked)>,
    /// The measurement labels drawn last frame (screen rects, wherever they were placed), with
    /// their line, for the pointer. The overlay draws them from a shared borrow of the app.
    labels: std::cell::RefCell<Vec<(Rect, LineOf)>>,
    /// Each measurement drawn last frame once, at its first label drawn (in drawing order), with
    /// that label's text: the keyboard's stops ([`focus_stops`]).
    measure_stops: std::cell::RefCell<Vec<(Rect, LineOf, String)>>,
    /// The overlay focus stop the open menu was opened from with the keyboard, and whether the
    /// menu's first item has had the keyboard yet: the menu takes it, and gives it back on closing.
    menu_keys: Option<(Id, bool)>,
    /// The overlay focus stops drawn last frame, in Tab order: where Tab from the canvas goes
    /// ([`tab_into`]).
    stop_order: Vec<Id>,
    /// The overlay focus stop that had the keyboard last frame: when it is no longer drawn (hidden,
    /// filtered out, removed) and nothing else took the keyboard, the canvas gets it back.
    focused_stop: Option<Id>,
    /// The labelled measurement lines drawn last frame (screen ends), with their line: a press on
    /// one before the next paint is checked as one on a label is.
    lines: std::cell::RefCell<Vec<(Pos2, Pos2, LineOf)>>,
    /// A measurement's lines where a drag would leave them, drawn instead of its own.
    preview: Vec<Guide>,
    /// The measurement whose label is being edited on the canvas.
    label_edit: Option<LabelEdit>,
    /// The menu a right-click on a callout or measurement opened: where, for what (and which of a
    /// measurement's lines), and the frame it opened in.
    menu: Option<(Pos2, Picked, usize, u64)>,
    /// A right press the overlay took: its release is the overlay's too, wherever the pointer went.
    right_held: bool,
    /// The document what the canvas holds belongs to: another one lets it all go.
    held_in: Option<u64>,
    /// The file as what the canvas holds was last checked against it (or last edited from here).
    doc_seen: std::sync::Weak<Document>,
    /// The document (its uid) and the file the callouts and labels kept for the pointer were
    /// drawn from.
    painted: Option<(u64, Arc<Document>)>,
    /// The selection a pick that an edit elsewhere removed was made with: while it stands, the next
    /// Delete, Backspace or Escape is still the canvas's, so it never reaches the layer instead.
    gone: Option<Vec<NodeId>>,
}

/// One line of a measurement kept on the canvas as drawn: its measurement, which of its lines,
/// and the way that line moves across itself (screen).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LineOf {
    pub what: Picked,
    pub line: usize,
    pub across: Vec2,
}

/// An annotation callout (its layer and index) or a measurement (the layer it starts from and its
/// index) on the canvas, with a print of what it is that moving it (or relabelling a measurement)
/// leaves alone, to find it again when an edit elsewhere moves it in its list. A note's print
/// counts the same notes before it on its layer, so two alike stay apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Picked {
    Annotation(NodeId, usize, u64),
    Measurement(NodeId, usize, u64),
}

impl Picked {
    /// Annotation `index` of layer `id`, whose notes are `list`.
    pub fn annotation(id: NodeId, index: usize, list: &[Annotation]) -> Option<Self> {
        let a = Self::note(list.get(index)?);
        let what = Self::note;
        // Which of the notes alike it is, and how many there are: removing or adding one of them
        // changes every one's print, so a pick on any lets go rather than land on a twin.
        let nth = list[..index].iter().filter(|b| what(b) == a).count();
        let alike = nth + list[index..].iter().filter(|b| what(b) == a).count();
        Some(Self::Annotation(id, index, print((a, nth, alike))))
    }

    /// What tells a note from another: what it says, not where its callout was dragged to.
    fn note(a: &Annotation) -> (&String, &Vec<String>, &Option<String>) {
        (&a.label, &a.properties, &a.category)
    }

    /// Whether note `index` of `list` has a twin on its layer, which an edit could put in its place
    /// without its print telling.
    fn twinned(list: &[Annotation], index: usize) -> bool {
        list.get(index).is_some_and(|a| list.iter().filter(|b| Self::note(b) == Self::note(a)).nth(1).is_some())
    }

    /// Measurement `index` from layer `from`, which is `m`.
    pub fn measurement(from: NodeId, index: usize, m: &Measurement) -> Self {
        Self::Measurement(from, index, print((m.to, m.side, m.to_side)))
    }

    fn print(self) -> u64 {
        match self {
            Self::Annotation(.., p) | Self::Measurement(.., p) => p,
        }
    }

    /// Where it is in `doc` now: at its index while that still holds it, else where an edit to its
    /// list (the Inspect tab, an agent, a collaborator, an undo) moved it; `None` once it is gone,
    /// or when a note just like it went and which one is left can't be told.
    pub fn find(self, doc: &Document) -> Option<Self> {
        let (Self::Annotation(id, index, _) | Self::Measurement(id, index, _)) = self;
        let n = doc.node(id)?;
        let at = |k: usize| {
            match self {
                Self::Annotation(..) => Self::annotation(id, k, &n.annotations),
                Self::Measurement(..) => n.measurements.get(k).map(|m| Self::measurement(id, k, m)),
            }
            .filter(|p| p.print() == self.print())
        };
        let len = if matches!(self, Self::Annotation(..)) { n.annotations.len() } else { n.measurements.len() };
        at(index).or_else(|| (0..len).find_map(at))
    }
}

fn print(v: impl std::hash::Hash) -> u64 {
    use std::hash::BuildHasher;
    std::hash::BuildHasherDefault::<std::hash::DefaultHasher>::default().hash_one(v)
}

/// A measurement's label being edited on the canvas ([`label_editor`]).
#[derive(Clone, Debug)]
struct LabelEdit {
    what: Picked,
    /// The line whose label the field is over.
    line: usize,
    /// The text typed so far.
    text: String,
    /// The label as it was when the field opened: one changed elsewhere since is not written over.
    start: String,
    /// Whether the field had the keyboard yet.
    focused: bool,
}

/// A press on a callout or a measurement: a drag past the slop moves it.
#[derive(Clone, Copy, Debug)]
struct Press {
    what: Picked,
    from: Pos2,
    at: Pos2,
    /// The callout's top-left corner when pressed (a measurement: unused).
    origin: Pos2,
    /// Which of a measurement's lines was pressed, and the way it moves across itself (a callout:
    /// unused).
    line: usize,
    across: Vec2,
    moved: bool,
    /// Pressed with the Measurement tool where it would also measure a layer: a click picks the
    /// measurement, a drag is the tool's new measurement instead ([`hand_over`]).
    to_tool: bool,
    /// The modifiers held when it went down.
    mods: egui::Modifiers,
    /// Where it went down on the page, and the zoom then: a press handed to the tool starts there,
    /// on what it would have hit then, however the view moved or zoomed since.
    start: figcraft_geom::Point,
    zoom: f64,
}

/// Keep what the canvas holds (the picked callout or measurement, a press, its menu, the label
/// being edited) on the same item when an edit elsewhere moved it in its list, and let it go once
/// it is gone, hidden (View ▸ Annotations or Measurements, or the category filter) or another
/// document shows, so nothing acts on an item that isn't there to see.
fn follow(app: &mut FigApp) {
    refresh_measurements(app);
    let shows = (shows_annotations(app), shows_measurements(app));
    let Ok(ds) = app.session.ds() else { return };
    let (doc, dev) = (&ds.doc, &mut app.ui.dev);
    if dev.held_in.replace(ds.uid).is_some_and(|uid| uid != ds.uid) {
        (dev.picked, dev.press, dev.menu, dev.label_edit, dev.gone) = (None, None, None, None, None);
    }
    // Editing a vector's points or a text: its keys (Delete among them) are the editor's, so the
    // pick made before (the layer selected with it) goes.
    if ds.vector_edit.is_some() || ds.text_edit.is_some() {
        (dev.picked, dev.gone) = (None, None);
    }
    // An edit to the file since the last look: a note with a twin may now be the other one.
    let edited = !std::ptr::eq(dev.doc_seen.as_ptr(), Arc::as_ptr(&ds.doc));
    dev.doc_seen = Arc::downgrade(&ds.doc);
    let (filter, measured) = (&dev.categories, &dev.measured);
    let find = |w: Picked| w.find(doc).filter(|w| shows_now(ds, filter, measured, shows, edited, *w));
    let picked = dev.picked.take().map(|(w, sel)| (find(w), sel));
    let press = dev.press.take().and_then(|p| Some(Press { what: find(p.what)?, ..p }));
    let menu = dev.menu.take().and_then(|(at, w, line, frame)| Some((at, find(w)?, line, frame)));
    let label_edit = dev.label_edit.take().and_then(|e| Some(LabelEdit { what: find(e.what)?, ..e }));
    match picked {
        Some((Some(w), sel)) => dev.picked = Some((w, sel)),
        Some((None, sel)) => dev.gone = Some(sel),
        None => {}
    }
    (dev.press, dev.menu, dev.label_edit) = (press, menu, label_edit);
    if dev.press.is_none() {
        dev.preview.clear();
    }
}

/// Whether `w` shows on the canvas now: its overlay on (`shows`: annotations, measurements), its
/// layers drawn on the current page (in the focus view, inside its frame), a note in the category
/// filter and, after an `edited` file, without a twin that could have taken its place.
fn shows_now(ds: &figcraft_engine::DocState, filter: &CategoryFilter, measured: &[Placed], shows: (bool, bool), edited: bool, w: Picked) -> bool {
    let doc = &ds.doc;
    match w {
        Picked::Annotation(id, k, _) => {
            shows.0
                && doc.page_of(id) == Some(ds.page)
                && ds.focused().is_none_or(|f| doc.is_ancestor(f, id))
                && drawn(doc, id)
                && doc
                    .node(id)
                    .is_some_and(|n| n.annotations.get(k).is_some_and(|a| filter.shows(doc, a)) && !(edited && Picked::twinned(&n.annotations, k)))
        }
        Picked::Measurement(..) => shows.1 && measured.iter().any(|m| placed_pick(m) == w && measurement_shown(ds, m)),
    }
}

/// How far a press moves before it drags (screen px).
const DRAG_SLOP: f32 = 3.0;

/// The component playground of the Inspect tab: the layer it is for, the property values tried
/// there, and what they gave (for the document, layer, values and language it was made from).
#[derive(Default)]
struct Playground {
    target: Option<NodeId>,
    values: serde_json::Map<String, serde_json::Value>,
    shown: Option<(PlayKey, Played)>,
}

type PlayKey = (u64, u64, NodeId, String, CodeLang);

struct Played {
    preview: Option<egui::TextureHandle>,
    properties: Vec<serde_json::Value>,
    code: String,
}

/// Whether annotation callouts show: View ▸ Annotations is on and nothing is presented.
fn shows_annotations(app: &FigApp) -> bool {
    app.ui.present.is_none() && app.session.ds().is_ok_and(|d| d.view.annotations)
}

/// Whether the measurements kept on the canvas show: View ▸ Measurements is on and nothing is
/// presented.
fn shows_measurements(app: &FigApp) -> bool {
    app.ui.present.is_none() && app.session.ds().is_ok_and(|d| d.view.measurements)
}

// ------------------------------------------------------------------ canvas

/// The annotations on the current page as callouts: beside their layers, or where they were
/// dragged to with a line back to their layer; and the picked measurement, highlighted.
pub fn draw(app: &mut FigApp, painter: &egui::Painter) {
    follow(app);
    app.ui.dev.callouts.clear();
    if let Ok(ds) = app.session.ds() {
        app.ui.dev.painted = Some((ds.uid, ds.doc.clone()));
    }
    highlight_picked_measurement(app, painter);
    if !shows_annotations(app) {
        return;
    }
    let Ok(ds) = app.session.ds() else { return };
    let key = (ds.uid, ds.revision, ds.page);
    if app.ui.dev.annotated_key != Some(key) {
        app.ui.dev.annotated = annotations::on_page(&ds.doc, ds.page);
        app.ui.dev.annotated_key = Some(key);
    }
    // A filter on a category the file no longer has shows everything again.
    if let CategoryFilter::Only(id) = &app.ui.dev.categories
        && !annotations::categories(&ds.doc).iter().any(|c| c.id == *id)
    {
        app.ui.dev.categories = CategoryFilter::All;
    }
    let t = Tokens::get(painter.ctx());
    let clip = painter.clip_rect();
    let focus = ds.focused();
    let filter = &app.ui.dev.categories;
    let dragged = app.ui.dev.press.filter(|p| p.moved);
    let picked = app.ui.dev.picked.as_ref().map(|p| p.0);
    // Callouts already laid out: a later one beside its layer that would overlap moves down below.
    let mut placed: Vec<Rect> = Vec::new();
    let mut hits = Vec::new();
    for id in &app.ui.dev.annotated {
        // The focus view shows only its frame's.
        if focus.is_some_and(|f| !ds.doc.is_ancestor(f, *id)) {
            continue;
        }
        let Some(n) = ds.doc.node(*id).filter(|_| drawn(&ds.doc, *id)) else { continue };
        let Some(b) = ds.doc.world_bounds(*id) else { continue };
        let r = Rect::from_two_pos(app.to_screen(b.x0, b.y0), app.to_screen(b.x1, b.y1));
        let x = r.max.x + CALLOUT_GAP;
        let beside_shown = !(x > clip.max.x || x + CALLOUT_W < clip.min.x || r.min.y > clip.max.y);
        let away =
            |k: usize, a: &Annotation| a.position.is_some() || dragged.is_some_and(|d| Some(d.what) == Picked::annotation(*id, k, &n.annotations));
        if !beside_shown && !n.annotations.iter().enumerate().any(|(k, a)| away(k, a)) {
            continue;
        }
        let selected = ds.selection.contains(id);
        let mut y = r.min.y;
        let mut first = true;
        for (k, a) in n.annotations.iter().enumerate().filter(|(_, a)| filter.shows(&ds.doc, a)) {
            let Some(what) = Picked::annotation(*id, k, &n.annotations) else { continue };
            let at = a.position.map(|[dx, dy]| app.to_screen(b.x1 + dx, b.y0 + dy));
            if at.is_none() && (!beside_shown || y > clip.max.y) {
                continue;
            }
            let pinned = annotations::pinned(&ds.doc, *id, a);
            let category = annotations::category_of(&ds.doc, a);
            let color = category.map_or(ACCENT, |c| doc_c32(painter.ctx(), c.color));
            let card = Callout::new(painter, &t, a, category, &pinned);
            let size = vec2(CALLOUT_W, card.height);
            let rect = match at {
                Some(p) => Rect::from_min_size(p, size),
                None => {
                    let rect = stack_below(&placed, Rect::from_min_size(pos2(x, y), size), clip.max.y);
                    y = rect.max.y + 6.0;
                    // Pushed below the view: neither it nor this layer's next ones show.
                    if rect.min.y > clip.max.y {
                        continue;
                    }
                    rect
                }
            };
            // Only one that could push a later one into view (they only move down) is kept for that.
            if rect.min.y <= clip.max.y {
                placed.push(rect);
            }
            // Dragged: where the drop would leave it (within the reach a note's place has).
            let rect = match dragged.filter(|d| d.what == what) {
                Some(d) => {
                    let [dx, dy] = callout_position(app, b, d.origin, d.at - d.from);
                    Rect::from_min_size(app.to_screen(b.x1 + dx, b.y0 + dy), rect.size())
                }
                None => rect,
            };
            if away(k, a) {
                // Away from its layer: a line from the layer's nearest point to the callout.
                let on_layer = r.clamp(rect.center());
                painter.line_segment([on_layer, rect.clamp(on_layer)], Stroke::new(1.0, color));
                painter.circle_filled(on_layer, 3.5, color);
            } else if std::mem::take(&mut first) {
                let anchor = pos2(r.max.x, r.min.y);
                painter.line_segment([anchor, pos2(rect.min.x, rect.min.y + 14.0)], Stroke::new(1.0, color));
                painter.circle_filled(anchor, 3.5, color);
            }
            if rect.intersects(clip) {
                card.paint(painter, &t, rect, color, &pinned, selected || picked == Some(what));
                if picked == Some(what) {
                    painter.rect_stroke(rect, CornerRadius::same(6), Stroke::new(2.0, ACCENT), StrokeKind::Outside);
                }
                hits.push((rect, what));
            }
        }
    }
    app.ui.dev.callouts = hits;
}

/// Callout `rect` moved down below every callout `placed` that it would overlap, until it is past
/// `floor` (the bottom of the view: it won't show, wherever below it lands). Far off screen, where
/// a step can round away in `f32`, it stops where it can't move further.
pub(crate) fn stack_below(placed: &[Rect], mut rect: Rect, floor: f32) -> Rect {
    while rect.min.y <= floor
        && let Some(below) = placed.iter().filter(|p| p.intersects(rect.expand(3.0))).map(|p| p.max.y).reduce(f32::max)
    {
        let next = rect.translate(vec2(0.0, below + 6.0 - rect.min.y));
        if next.min.y <= rect.min.y {
            break;
        }
        rect = next;
    }
    rect
}

/// Bring the current page's measurements up to date (when the document, its revision or the page
/// changed).
pub fn refresh_measurements(app: &mut FigApp) {
    let Ok(ds) = app.session.ds() else { return };
    let key = (ds.uid, ds.revision, ds.page);
    if app.ui.dev.measured_key != Some(key) {
        app.ui.dev.measured = dev_measurements::on_page(&ds.doc, ds.page);
        app.ui.dev.measured_key = Some(key);
    }
}

/// Whether measurement `m` shows: both its layers shown, and in the focus view inside its frame.
fn measurement_shown(ds: &figcraft_engine::DocState, m: &Placed) -> bool {
    let shown = |id: NodeId| drawn(&ds.doc, id);
    // In the focus view both its layers are inside the frame (a side measurement has one).
    let inside = |f: NodeId| ds.doc.is_ancestor(f, m.from) && m.measurement.to.is_none_or(|to| ds.doc.is_ancestor(f, to));
    shown(m.from) && m.measurement.to.is_none_or(shown) && ds.focused().is_none_or(inside)
}

/// Whether layer `id` is drawn: it and every layer around it shown (a hidden frame hides all in it).
fn drawn(doc: &Document, id: NodeId) -> bool {
    let shown = |id: NodeId| doc.node(id).is_some_and(|n| n.visible);
    shown(id) && doc.ancestors(id).into_iter().all(shown)
}

/// The lines of the measurements kept on the canvas, drawn with the hover measurements (while
/// View ▸ Measurements is on; one being dragged where it would be left), each with its measurement
/// and which of its lines it is.
pub fn saved_lines(app: &FigApp) -> impl Iterator<Item = (LineOf, &Guide)> {
    let ds = app.session.ds().ok().filter(|_| shows_measurements(app));
    let dev = &app.ui.dev;
    // The preview's lines are the pressed measurement's.
    let pressed = dev.press.and_then(|p| dev.measured.iter().find(|m| placed_pick(m) == p.what)).filter(|_| ds.is_some());
    let dragged = dev.press.filter(|p| p.moved).map(|p| p.what);
    fn line_of<'a>(m: &Placed, (line, g): (usize, &'a Guide)) -> (LineOf, &'a Guide) {
        (LineOf { what: placed_pick(m), line, across: across(&m.measurement, g) }, g)
    }
    dev.measured
        .iter()
        .filter(move |m| ds.is_some_and(|ds| measurement_shown(ds, m)) && dragged != Some(placed_pick(m)))
        .flat_map(|m| m.lines.iter().enumerate().map(move |l| line_of(m, l)))
        .chain(dev.preview.iter().enumerate().filter_map(move |l| Some(line_of(pressed?, l))))
}

/// The measurement `m` is.
fn placed_pick(m: &Placed) -> Picked {
    Picked::measurement(m.from, m.index, &m.measurement)
}

/// Keep the measurement labels (screen rects, with the text they show) and labelled lines (screen
/// ends) the overlay drew this frame, each with its line, for the pointer and the keyboard.
pub fn labels_drawn(app: &FigApp, labels: Vec<(Rect, LineOf, String)>, lines: Vec<(Pos2, Pos2, LineOf)>) {
    let mut seen = std::collections::HashSet::new();
    let mut stops = Vec::new();
    let mut hits = Vec::with_capacity(labels.len());
    for (r, l, text) in labels {
        hits.push((r, l));
        if seen.insert(l.what) {
            stops.push((r, l, text));
        }
    }
    *app.ui.dev.labels.borrow_mut() = hits;
    *app.ui.dev.measure_stops.borrow_mut() = stops;
    *app.ui.dev.lines.borrow_mut() = lines;
}

/// The way line `g` of measurement `m` moves across itself, on screen.
fn across(m: &Measurement, g: &Guide) -> Vec2 {
    let n = dev_measurements::across_in(m, g);
    vec2(n.x as f32, n.y as f32)
}

/// The picked measurement's distance lines, marked over their red.
fn highlight_picked_measurement(app: &FigApp, painter: &egui::Painter) {
    let Some((what @ Picked::Measurement(..), _)) = app.ui.dev.picked else { return };
    let Some(ds) = app.session.ds().ok().filter(|_| shows_measurements(app)) else { return };
    let lines: &[Guide] = if app.ui.dev.press.is_some_and(|p| p.moved && p.what == what) {
        &app.ui.dev.preview
    } else {
        match app.ui.dev.measured.iter().find(|m| placed_pick(m) == what && measurement_shown(ds, m)) {
            Some(m) => &m.lines,
            None => return,
        }
    };
    for g in lines.iter().filter(|g| g.label.is_some()) {
        let (a, b) = (app.to_screen(g.x0, g.y0), app.to_screen(g.x1, g.y1));
        painter.line_segment([a, b], Stroke::new(5.0, ACCENT.gamma_multiply(0.45)));
        for p in [a, b] {
            painter.rect_filled(Rect::from_center_size(p, vec2(6.0, 6.0)), CornerRadius::ZERO, ACCENT);
        }
    }
}

/// Whether `p` is within `tol` of the segment from `a` to `b`.
fn near_segment(p: Pos2, a: Pos2, b: Pos2, tol: f32) -> bool {
    let ab = b - a;
    let t = if ab.length_sq() > 0.0 { ((p - a).dot(ab) / ab.length_sq()).clamp(0.0, 1.0) } else { 0.0 };
    p.distance(a + ab * t) <= tol
}

/// The callout (the topmost) or measurement under `pos`, where they were drawn last (what the user
/// sees, whatever the view did since): on its label or near one of its labelled lines. With where
/// the callout's corner is, and the measurement line under the pointer (a callout: line 0, not
/// moving across).
fn hit(app: &FigApp, pos: Pos2) -> Option<(LineOf, Pos2)> {
    if let Some((r, what)) = app.ui.dev.callouts.iter().rev().find(|(r, _)| r.contains(pos)) {
        return Some((LineOf { what: *what, line: 0, across: Vec2::ZERO }, r.min));
    }
    let ds = app.session.ds().ok().filter(|_| shows_measurements(app))?;
    let label = app.ui.dev.labels.borrow().iter().rev().find(|(r, _)| r.contains(pos)).map(|(_, l)| *l);
    let l = label.or_else(|| app.ui.dev.lines.borrow().iter().rev().find(|(a, b, _)| near_segment(pos, *a, *b, 5.0)).map(|(.., l)| *l))?;
    Some((LineOf { what: l.what.find(&ds.doc)?, ..l }, pos))
}

/// Where `button` last went down this frame, if it did: a press lands there, wherever the pointer
/// went in the same frame (the last one, as the canvas has a primary press).
fn pressed_at(ctx: &egui::Context, button: egui::PointerButton) -> Option<Pos2> {
    ctx.input(|i| {
        i.events.iter().rev().find_map(|e| match e {
            egui::Event::PointerButton { pos, button: b, pressed: true, .. } if *b == button => Some(*pos),
            _ => None,
        })
    })
}

/// Whether the callout or label a press at `pos` would land on (the topmost, as [`hit`] finds it)
/// is stale: drawn before an edit to its layer's notes or measurements, or no longer showing (its
/// layer or a frame around it hidden, another page, its View toggle, the category filter) and not
/// drawn again since; or drawn for another document (another tab, whose ids may be the same).
fn stale_under(app: &FigApp, pos: Pos2) -> bool {
    let dev = &app.ui.dev;
    let (Some((uid, then)), Ok(ds)) = (&dev.painted, app.session.ds()) else { return false };
    // The same file: its lists are as drawn, but the page, a toggle or a filter may have changed.
    let same = Arc::ptr_eq(then, &ds.doc);
    let shows = (shows_annotations(app), shows_measurements(app));
    let stale = |w: Picked| {
        let changed = !same
            && match w {
                Picked::Annotation(id, ..) => then.node(id).map(|n| &n.annotations) != ds.doc.node(id).map(|n| &n.annotations),
                Picked::Measurement(id, ..) => then.node(id).map(|n| &n.measurements) != ds.doc.node(id).map(|n| &n.measurements),
            };
        *uid != ds.uid || changed || !shows_now(ds, &dev.categories, &dev.measured, shows, false, w)
    };
    // A label or line still drawn after View ▸ Measurements went off is stale too (`shows_now`
    // says so).
    painted_under(app, pos).is_some_and(stale)
}

/// The callout or measurement drawn last under `pos`, in `hit`'s order (a callout, else a label,
/// else a line), whether or not it still shows or is still in the file.
fn painted_under(app: &FigApp, pos: Pos2) -> Option<Picked> {
    let dev = &app.ui.dev;
    if let Some((_, w)) = dev.callouts.iter().rev().find(|(r, _)| r.contains(pos)) {
        return Some(*w);
    }
    if let Some((_, l)) = dev.labels.borrow().iter().rev().find(|(r, _)| r.contains(pos)) {
        return Some(l.what);
    }
    dev.lines.borrow().iter().rev().find(|(a, b, _)| near_segment(pos, *a, *b, 5.0)).map(|(.., l)| l.what)
}

/// Where a primary button went up this frame, if it did.
pub(crate) fn released_at(ctx: &egui::Context) -> Option<Pos2> {
    ctx.input(|i| {
        i.events.iter().rev().find_map(|e| match e {
            egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: false, .. } => Some(*pos),
            _ => None,
        })
    })
}

/// Where the pointer last was inside `rect` this frame before the primary button went up (with no
/// release this frame, anywhere in it), if it was there at all.
fn last_inside_before_release(ctx: &egui::Context, rect: Rect) -> Option<Pos2> {
    ctx.input(|i| {
        let up = |e: &egui::Event| matches!(e, egui::Event::PointerButton { button: egui::PointerButton::Primary, pressed: false, .. });
        let end = i.events.iter().position(up).unwrap_or(i.events.len());
        i.events[..end].iter().rev().find_map(|e| match e {
            egui::Event::PointerMoved(p) | egui::Event::PointerButton { pos: p, .. } if rect.contains(*p) => Some(*p),
            _ => None,
        })
    })
}

/// Measurement `what` with its lines dragged `by` (screen) along `across`, the way the line that
/// was grabbed moves across itself: its offset moved by whole page units (a drag along the line
/// leaves it as it was) and its lines there.
fn moved_measurement(app: &FigApp, what: Picked, by: Vec2, across: Vec2) -> Option<(f64, Vec<Guide>)> {
    let ds = app.session.ds().ok()?;
    let m = app.ui.dev.measured.iter().find(|m| placed_pick(m) == what)?;
    let d = (f64::from(by.dot(across)) / ds.view.zoom.max(1e-6)).round();
    let offset = (m.measurement.offset + d).clamp(-dev_measurements::MAX_OFFSET, dev_measurements::MAX_OFFSET);
    let moved = Measurement { offset, ..m.measurement.clone() };
    Some((offset, dev_measurements::lines(&ds.doc, m.from, &moved)))
}

/// Pick a callout (its layer selected too) or a measurement.
fn pick(app: &mut FigApp, what: Picked) {
    if let Picked::Annotation(id, ..) = what
        && !app.session.selection().contains(&id)
    {
        app.run("select.set", json!({"ids": [id]}));
    }
    app.ui.dev.picked = Some((what, app.session.selection()));
    app.ui.dev.gone = None;
}

/// The pointer over the callouts and measurements on the canvas: a press picks one, a drag moves
/// it (a callout anywhere, a measurement's lines across themselves), a double-click on a
/// measurement edits its label and a right-click opens its menu. True when the pointer was theirs.
pub fn input(app: &mut FigApp, ctx: &egui::Context, pos: Pos2) -> bool {
    input_with(app, ctx, pos, &Buttons::read(ctx))
}

/// What the mouse buttons did in one input pass, as the overlay reads it.
#[derive(Clone, Copy, Default)]
struct Buttons {
    /// The primary button went down (where: `press_at`), is down at the end, went up (where:
    /// `release_at`), and the press made a double-click.
    pressed: bool,
    down: bool,
    press_at: Option<Pos2>,
    release_at: Option<Pos2>,
    double: bool,
    /// The secondary button went down (where: `right_at`), is down at the end, went up.
    secondary: bool,
    right_at: Option<Pos2>,
    right_down: bool,
    right_released: bool,
}

impl Buttons {
    fn read(ctx: &egui::Context) -> Self {
        use egui::PointerButton::{Primary, Secondary};
        let mut b = ctx.input(|i| Self {
            pressed: i.pointer.primary_pressed(),
            down: i.pointer.primary_down(),
            double: i.pointer.button_double_clicked(Primary),
            secondary: i.pointer.secondary_pressed(),
            right_down: i.pointer.button_down(Secondary),
            right_released: i.pointer.button_released(Secondary),
            ..Self::default()
        });
        (b.press_at, b.right_at, b.release_at) = (pressed_at(ctx, Primary), pressed_at(ctx, Secondary), released_at(ctx));
        b
    }
}

/// [`input`] for the buttons `b` did.
fn input_with(app: &mut FigApp, ctx: &egui::Context, pos: Pos2, b: &Buttons) -> bool {
    follow(app);
    let (pressed, down, secondary) = (b.pressed, b.down, b.secondary);
    if let Some(p) = app.ui.dev.press.take() {
        follow_press(app, ctx, p, pos, b);
        return true;
    }
    // A fresh right press makes its own claim: one left over from a release off the canvas (where
    // this isn't asked) goes.
    if secondary {
        app.ui.dev.right_held = false;
    }
    // Only the Move tool takes a press or the hover: every other tool (a shape, the pen, a new
    // measurement, the hand) keeps its press, even over a callout or a kept measurement, and lets
    // go of the picked one all the same. A right-click on one still opens its menu with any tool.
    // The release of a right press taken here is kept from the canvas (whose own menu opens then),
    // even when the pointer slipped off what was pressed.
    let (right_released, right_down) = (b.right_released, b.right_down);
    if app.ui.dev.right_held && (right_released || !right_down) {
        app.ui.dev.right_held = false;
        if right_released {
            return true;
        }
    }
    // A right release whose press wasn't taken here is the canvas's (its menu opens then), even
    // over a callout or a kept measurement.
    if right_released && !pressed && !secondary {
        return false;
    }
    // With the Measurement tool, a click on a kept measurement's line or label picks it as with the
    // Move tool, so Delete then removes it and not the layers selected. Where it would also
    // measure a layer, a drag past the slop is the tool's new measurement instead, and hovering
    // there stays the tool's; elsewhere a drag moves the kept one.
    // A press is tested with the modifiers held when it went down, as the tool would have it.
    let tool = app.session.tool.tool;
    let now = ctx.input(|i| i.modifiers);
    let mods = if pressed { app.canvas.press_modifiers().unwrap_or(now) } else { now };
    // A press on a measurement drawn before it went (hidden, removed or edited since) is held as
    // stale below, as with the Move tool, rather than measure what is under it.
    let (kept, to_tool) = if tool == figcraft_engine::ToolId::Measure {
        let at = if pressed { b.press_at.unwrap_or(pos) } else { pos };
        let (zoom, deep) = (app.session.ds().map_or(1.0, |d| d.view.zoom), mods.command);
        let kept = hit(app, at).is_some_and(|(l, _)| matches!(l.what, Picked::Measurement(..)))
            || (pressed && matches!(painted_under(app, at), Some(Picked::Measurement(..))) && stale_under(app, at));
        (kept, kept && app.session.measure_layer_at(app.to_page(at), zoom, deep).is_some())
    } else {
        (false, false)
    };
    let measure_kept = kept && (pressed || !to_tool);
    if tool != figcraft_engine::ToolId::Move && !measure_kept && (pressed || !secondary) {
        if pressed {
            (app.ui.dev.picked, app.ui.dev.gone) = (None, None);
        }
        return false;
    }
    // A press on a callout or label drawn from the file before an edit that just landed waits for
    // them to be drawn again, rather than pick what may now be another one in its place. It lets
    // go of what was picked, and the next Delete, Backspace or Escape is still the canvas's while
    // the selection stands, so it reaches neither a layer nor another overlay. A press is tested
    // where its button went down, as the canvas tests it, even if the pointer moved on since.
    // A primary press is what picks or drags (with a secondary one in the same frame too).
    let pos = match (pressed, secondary) {
        (true, _) => b.press_at.unwrap_or(pos),
        (false, true) => b.right_at.unwrap_or(pos),
        _ => pos,
    };
    if (pressed || secondary) && stale_under(app, pos) {
        (app.ui.dev.picked, app.ui.dev.gone) = (None, Some(app.session.selection()));
        app.ui.dev.right_held = secondary && !pressed;
        return true;
    }
    let Some((LineOf { what, line, across }, origin)) = hit(app, pos) else {
        // A press anywhere else lets the picked one go.
        if pressed || secondary {
            (app.ui.dev.picked, app.ui.dev.gone) = (None, None);
        }
        return false;
    };
    ctx.set_cursor_icon(egui::CursorIcon::Grab);
    if pressed || secondary {
        pick(app, what);
    }
    if pressed {
        let p = Press {
            what,
            from: pos,
            at: pos,
            origin,
            line,
            across,
            moved: false,
            to_tool,
            mods,
            start: app.to_page(pos),
            zoom: app.session.ds().map_or(1.0, |d| d.view.zoom),
        };
        if down {
            app.ui.dev.press = Some(p);
        } else {
            // Pressed and let go in this one frame: settled where it was let go, not left to the
            // next frame's pointer.
            follow_press(app, ctx, p, pos, b);
        }
    } else if secondary {
        app.ui.dev.menu = Some((pos, what, line, ctx.cumulative_frame_nr()));
        app.ui.dev.menu_keys = None;
        app.ui.dev.right_held = true;
    }
    true
}

/// Press `p` on a callout or measurement this frame, the pointer at `pos` and the buttons as `b`
/// has them: dragged on, or let go (dropped where it was moved to, or a double-click on a label).
fn follow_press(app: &mut FigApp, ctx: &egui::Context, mut p: Press, pos: Pos2, b: &Buttons) {
    let down = b.down;
    // Where the pointer is, or where this frame let go: the drop lands there (let go off the
    // canvas: where it last was on it, earlier this frame or before).
    let pos = match (down, b.release_at) {
        (true, _) | (false, None) => pos,
        (false, Some(r)) if app.canvas.rect.contains(r) => r,
        (false, Some(_)) => last_inside_before_release(ctx, app.canvas.rect).unwrap_or(p.at),
    };
    p.moved |= (pos - p.from).length() > DRAG_SLOP;
    p.at = pos;
    let now = ctx.input(|i| i.modifiers);
    if hand_over(app, p, now, (!down).then(|| app.canvas.release().unwrap_or((pos, now)))) {
        return;
    }
    if down {
        if p.moved {
            ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
            if let Picked::Measurement(..) = p.what {
                app.ui.dev.preview = moved_measurement(app, p.what, pos - p.from, p.across).map(|m| m.1).unwrap_or_default();
            }
        }
        app.ui.dev.press = Some(p);
    } else {
        app.ui.dev.preview.clear();
        if p.moved {
            drop_moved(app, p);
        } else if let Picked::Measurement(..) = p.what
            && b.double
        {
            app.ui.dev.label_edit = label_edit_of(app, p.what, p.line);
        }
    }
}

/// A click at `at` whose press and release come in this one input pass (egui itself hands a
/// release to the next pass, so only a test can send them together): what [`input`] does then.
#[cfg(test)]
pub fn click_in_one_pass(app: &mut FigApp, ctx: &egui::Context, at: Pos2) -> bool {
    let b = Buttons { pressed: true, press_at: Some(at), release_at: Some(at), ..Buttons::default() };
    input_with(app, ctx, at, &b)
}

/// The keyboard's way to the callouts and kept measurements drawn this frame: each is a stop in
/// the window's Tab order (after the canvas) and a node for assistive technology, named by what
/// it shows and selected while picked. Taking the keyboard picks it; then Delete or Backspace
/// removes it, Enter edits a measurement's label, Shift+F10 or the Menu key opens its menu and
/// Escape lets it go, each giving the keyboard back to the canvas where it ends there.
pub fn focus_stops(app: &mut FigApp, ui: &mut Ui) {
    // What was picked is checked against the file first: one an edit made uncertain is let go.
    follow(app);
    let Ok(ds) = app.session.ds() else { return };
    let (uid, page) = (ds.uid, ds.page);
    let dev = &app.ui.dev;
    let mut stops: Vec<(Rect, Picked, usize, String)> = Vec::new();
    for (r, what) in &dev.callouts {
        let Picked::Annotation(id, k, _) = *what else { continue };
        let label = ds.doc.node(id).and_then(|n| n.annotations.get(k)).map(|a| a.label.clone()).unwrap_or_default();
        stops.push((*r, *what, 0, trf("{label}, annotation", &[("label", &label)])));
    }
    // Each measurement once, at its first label drawn, named by that label's text.
    for (r, l, text) in dev.measure_stops.borrow().iter() {
        stops.push((*r, l.what, l.line, trf("{label}, measurement", &[("label", text)])));
    }
    let picked = dev.picked.as_ref().map(|p| p.0);
    let view_only = app.ui.view_only.is_some();
    let canvas = crate::a11y::canvas_id(ui.ctx());
    let to_canvas = |ui: &Ui| {
        if let Some(c) = canvas {
            ui.memory_mut(|m| m.request_focus(c));
        }
    };
    let (mut order, mut focused) = (Vec::with_capacity(stops.len()), None);
    for (rect, what, line, name) in stops {
        let stop = stop_id(uid, page, what);
        order.push(stop);
        let resp = ui.interact(rect, stop, Sense::focusable_noninteractive());
        crate::a11y::list_item(&resp, &name, picked == Some(what));
        // A view-only canvas (an embed) is only looked around in: its overlays are read, never
        // picked, edited, removed or given a menu.
        if view_only {
            continue;
        }
        // Newly focused: as egui reports it, or given the keyboard earlier this frame (Tab from
        // the canvas), which egui doesn't count as gained.
        if resp.gained_focus() || (resp.has_focus() && app.ui.dev.focused_stop != Some(stop)) {
            pick(app, what);
            // A menu left open on another overlay (from the pointer or the keyboard) goes: the keys
            // are this one's now.
            if app.ui.dev.menu.is_some_and(|m| m.1 != what) {
                (app.ui.dev.menu, app.ui.dev.menu_keys) = (None, None);
            }
        }
        if !resp.has_focus() {
            continue;
        }
        focused = Some(stop);
        // Escape is the stop's (it lets the overlay go), not egui's way of dropping the keyboard.
        ui.memory_mut(|m| m.set_focus_lock_filter(stop, stop_keys()));
        // The keys act only on the pick this stop holds, as checked above. Let go of (an edit
        // made it uncertain, or another was picked), the stop gives the keyboard back to the
        // canvas, so a key never lands on whatever came into its place.
        let holds = app.ui.dev.picked.as_ref().is_some_and(|(w, sel)| *w == what && *sel == app.session.selection());
        if !holds {
            to_canvas(ui);
            continue;
        }
        // An open overlay menu has the keyboard: nothing behind it acts while it shows (it closes
        // when the keyboard leaves it, see [`menu`]).
        if app.ui.dev.menu.is_some() {
            continue;
        }
        let (delete, enter, menu, escape) = ui.input_mut(|i| {
            let none = egui::Modifiers::NONE;
            (
                i.consume_key(none, Key::Delete) || i.consume_key(none, Key::Backspace),
                i.consume_key(none, Key::Enter),
                i.consume_key(egui::Modifiers::SHIFT, Key::F10) || i.consume_key(none, Key::Menu),
                i.consume_key(none, Key::Escape),
            )
        });
        if menu {
            app.ui.dev.menu = Some((rect.center(), what, line, ui.ctx().cumulative_frame_nr()));
            app.ui.dev.menu_keys = Some((stop, false));
        } else if enter && matches!(what, Picked::Measurement(..)) {
            app.ui.dev.label_edit = label_edit_of(app, what, line);
        } else if delete || escape {
            if delete {
                remove(app, what);
            } else {
                cancel_press(app);
            }
            app.ui.dev.picked = None;
            to_canvas(ui);
            focused = None;
        }
    }
    // The stop that had the keyboard is no longer drawn (its overlay hidden, filtered out or
    // removed): unless something else took the keyboard, the canvas has it back.
    if let Some(gone) = app.ui.dev.focused_stop.filter(|s| !order.contains(s))
        && ui.memory(|m| m.focused().is_none_or(|f| f == gone))
    {
        to_canvas(ui);
    }
    (app.ui.dev.stop_order, app.ui.dev.focused_stop) = (order, focused);
}

/// Tab (Shift+Tab: back) on the canvas while the Annotation or Measurement tool is chosen: the
/// keyboard goes to the first (last) callout or kept measurement drawn, which picks it. With
/// another tool, or none drawn, Tab is the canvas's own (the next layer). With a stop focused, Tab
/// steps on through the stops in their order, as egui moves the keyboard. True when the key was
/// the overlays'.
pub fn tab_into(app: &FigApp, ctx: &egui::Context, back: bool) -> bool {
    use figcraft_engine::ToolId;
    let order = &app.ui.dev.stop_order;
    if ctx.memory(|m| m.focused()).is_some_and(|f| order.contains(&f)) {
        return true;
    }
    if !matches!(app.session.tool.tool, ToolId::Annotation | ToolId::Measure) {
        return false;
    }
    let Some(to) = (if back { order.last() } else { order.first() }).copied() else { return false };
    // With Escape already the stop's: one pressed before the stop draws again still reaches it.
    ctx.memory_mut(|m| m.request_focus_with_filter(to, stop_keys()));
    true
}

/// The keys an overlay focus stop keeps from egui: Escape lets the overlay go, rather than drop
/// the keyboard.
fn stop_keys() -> egui::EventFilter {
    egui::EventFilter { escape: true, ..Default::default() }
}

/// The keyboard stop of callout or measurement `what`, drawn on page `page` of document `uid`
/// (another document or page never shares one).
fn stop_id(uid: u64, page: NodeId, what: Picked) -> Id {
    Id::unique(("dev_overlay_stop", uid, page, what))
}

/// Whether a callout or measurement is being pressed or dragged (it keeps the pointer).
pub fn pressing(app: &FigApp) -> bool {
    app.ui.dev.press.is_some()
}

/// How many callouts drawn last are under `pos`.
#[cfg(test)]
pub fn callouts_at(app: &FigApp, pos: Pos2) -> usize {
    app.ui.dev.callouts.iter().filter(|(r, _)| r.contains(pos)).count()
}

/// The middle of the first measurement label drawn last.
#[cfg(test)]
pub fn first_label(app: &FigApp) -> Option<Pos2> {
    app.ui.dev.labels.borrow().first().map(|(r, _)| r.center())
}

/// Which line's label the canvas label field is over, while one is open.
#[cfg(test)]
pub fn label_line(app: &FigApp) -> Option<usize> {
    app.ui.dev.label_edit.as_ref().map(|e| e.line)
}

/// The text in the canvas label field, while one is open.
#[cfg(test)]
pub fn label_text(app: &FigApp) -> Option<&str> {
    app.ui.dev.label_edit.as_ref().map(|e| e.text.as_str())
}

/// A callout or measurement let go off the canvas (over a panel, or outside the window) lands
/// where the pointer last was on the canvas (earlier in the frame it was let go in, or before).
pub fn end_released(app: &mut FigApp, ctx: &egui::Context) {
    // So does a right press taken here: its release off the canvas ends the claim.
    if !ctx.input(|i| i.pointer.button_down(egui::PointerButton::Secondary)) {
        app.ui.dev.right_held = false;
    }
    if app.ui.dev.press.is_none() || ctx.input(|i| i.pointer.primary_down()) {
        return;
    }
    follow(app);
    app.ui.dev.preview.clear();
    let Some(mut p) = app.ui.dev.press.take() else { return };
    if let Some(at) = last_inside_before_release(ctx, app.canvas.rect) {
        p.moved |= (at - p.from).length() > DRAG_SLOP;
        p.at = at;
    }
    let now = ctx.input(|i| i.modifiers);
    if hand_over(app, p, now, Some(app.canvas.release().unwrap_or((p.at, now)))) {
        return;
    }
    if p.moved {
        drop_moved(app, p);
    }
}

/// Press `p` on a kept measurement the Measurement tool could also start from, last on the canvas
/// at `p.at` with `m` held, let go (where and with the modifiers `release` has, off the canvas
/// too) or not: once dragged past the slop it is the tool's after all, pressed where and as it
/// went down, and the kept one is let go. With another tool chosen since, it is nobody's until
/// let go (no other tool gets a press that went down on a measurement). False while it is still a
/// press on the measurement (or not such a press).
fn hand_over(app: &mut FigApp, p: Press, m: egui::Modifiers, release: Option<(Pos2, egui::Modifiers)>) -> bool {
    let measuring = app.session.tool.tool == figcraft_engine::ToolId::Measure;
    if !p.to_tool || (measuring && !p.moved) {
        return false;
    }
    app.ui.dev.preview.clear();
    if measuring {
        (app.ui.dev.picked, app.ui.dev.gone) = (None, None);
        crate::canvas::input::hand_press_to_tool(app, (p.start, p.zoom, p.mods), p.at, &m, release);
    } else if release.is_none() {
        app.ui.dev.press = Some(p);
    }
    true
}

/// The place a callout of the layer with bounds `b`, its corner at screen `origin`, takes dragged
/// `by`: off the layer's top-right corner in page units, rounded to tenths and kept within the
/// reach `annotation.edit` takes, so the drag shows where the drop lands.
fn callout_position(app: &FigApp, b: figcraft_geom::Rect, origin: Pos2, by: Vec2) -> [f64; 2] {
    let at = app.to_page(origin + by);
    let place = |v: f64| ((v * 10.0).round() / 10.0).clamp(-annotations::MAX_POSITION, annotations::MAX_POSITION);
    [place(at.x - b.x1), place(at.y - b.y0)]
}

/// Leave a dragged callout or measurement where it was let go.
fn drop_moved(app: &mut FigApp, p: Press) {
    match p.what {
        Picked::Annotation(id, index, _) => {
            let Some(b) = app.session.doc().ok().and_then(|d| d.world_bounds(id)) else { return };
            let [x, y] = callout_position(app, b, p.origin, p.at - p.from);
            app.run("annotation.edit", json!({"id": id, "index": index, "position": {"x": x, "y": y}}));
            // Our own move: the note in its place is still the one it was.
            if let Ok(ds) = app.session.ds() {
                app.ui.dev.doc_seen = Arc::downgrade(&ds.doc);
            }
        }
        Picked::Measurement(from, index, _) => {
            if let Some((offset, _)) = moved_measurement(app, p.what, p.at - p.from, p.across) {
                app.run("devMode.editMeasurement", json!({"from": from, "index": index, "offset": offset}));
            }
        }
    }
}

/// Remove a picked callout's annotation or a measurement.
fn remove(app: &mut FigApp, what: Picked) {
    match what {
        Picked::Annotation(id, index, _) => app.run("annotation.remove", json!({"id": id, "index": index})),
        Picked::Measurement(from, index, _) => app.run("devMode.removeMeasurement", json!({"from": from, "index": index})),
    };
}

/// Call off the callout or measurement being pressed or dragged: its release then leaves it where
/// it was. True when one was.
fn cancel_press(app: &mut FigApp) -> bool {
    app.ui.dev.preview.clear();
    app.ui.dev.press.take().is_some()
}

/// Delete or Backspace removes what is picked on the canvas, Escape lets it go: only while it
/// shows and the selection it was picked with stands. One that an edit elsewhere removed still
/// takes the next of these keys while that selection stands, so it never reaches the layer.
/// Escape during a drag calls the drag off first. True when the key was taken.
pub fn key(app: &mut FigApp, key: Key) -> bool {
    if key == Key::Escape && cancel_press(app) {
        app.ui.dev.picked = None;
        return true;
    }
    let ours = matches!(key, Key::Delete | Key::Backspace | Key::Escape);
    // While a callout's or measurement's menu shows, these keys are the menu's: Escape closes it
    // (what it was opened on stays picked), Delete and Backspace do nothing behind it.
    if ours && app.ui.dev.menu.is_some() {
        if key == Key::Escape {
            (app.ui.dev.menu, app.ui.dev.menu_keys) = (None, None);
        }
        return true;
    }
    follow(app);
    if let Some(sel) = app.ui.dev.gone.take()
        && sel == app.session.selection()
    {
        if ours {
            return true;
        }
        app.ui.dev.gone = Some(sel);
    }
    // `follow` let it go if it no longer shows.
    let Some((what, sel)) = app.ui.dev.picked.take() else { return false };
    if sel != app.session.selection() {
        return false;
    }
    match key {
        Key::Delete | Key::Backspace => remove(app, what),
        Key::Escape => {}
        _ => {
            app.ui.dev.picked = Some((what, sel));
            return false;
        }
    }
    true
}

/// The canvas field that edits measurement `what`'s label over the label of its line `line`,
/// starting from the label it has.
fn label_edit_of(app: &FigApp, what: Picked, line: usize) -> Option<LabelEdit> {
    let Picked::Measurement(from, index, _) = what else { return None };
    let m = app.session.doc().ok()?.node(from)?.measurements.get(index)?;
    let start = m.label.clone().unwrap_or_default();
    Some(LabelEdit { what, line, text: start.clone(), start, focused: false })
}

/// Edit measurement `index` from `from`'s label on the canvas (the Inspect tab's pencil), over its
/// first label.
fn edit_label(app: &mut FigApp, from: NodeId, index: usize) {
    let what = app.session.doc().ok().and_then(|d| Some(Picked::measurement(from, index, d.node(from)?.measurements.get(index)?)));
    let first = app.ui.dev.measured.iter().find(|m| Some(placed_pick(m)) == what).and_then(|m| m.lines.iter().position(|g| g.label.is_some()));
    app.ui.dev.label_edit = what.and_then(|w| label_edit_of(app, w, first.unwrap_or(0)));
}

/// Pick the measurement the Measurement tool just kept (`{from, index}`).
pub fn pick_kept(app: &mut FigApp, data: &serde_json::Value) {
    let from = data.get("from").and_then(figcraft_engine::params::id_of);
    let index = data.get("index").and_then(serde_json::Value::as_u64).and_then(|i| usize::try_from(i).ok());
    let Some((from, index)) = from.zip(index) else { return };
    let what = app.session.doc().ok().and_then(|d| Some(Picked::measurement(from, index, d.node(from)?.measurements.get(index)?)));
    app.ui.dev.picked = what.map(|w| (w, app.session.selection()));
}

/// The menu a right-click on a callout or a measurement opened.
pub fn menu(app: &mut FigApp, ctx: &egui::Context) {
    let Some((at, what, line, opened)) = app.ui.dev.menu else { return };
    let doc = app.session.doc().ok();
    let mut action: Option<(&str, serde_json::Value)> = None;
    let mut relabel = false;
    let resp = egui::Area::new(Id::unique("dev_canvas_menu")).order(egui::Order::Foreground).fixed_pos(at).show(ctx, |ui| {
        egui::Frame::menu(ui.style()).show(ui, |ui| {
            ui.set_min_width(180.0);
            match what {
                Picked::Annotation(id, index, _) => {
                    let placed = doc.and_then(|d| d.node(id)?.annotations.get(index)).is_some_and(|a| a.position.is_some());
                    if placed && menu_item(ui, tr("Reset position"), "") {
                        action = Some(("annotation.edit", json!({"id": id, "index": index, "position": null})));
                    }
                    if menu_item(ui, tr("Remove annotation"), "") {
                        action = Some(("annotation.remove", json!({"id": id, "index": index})));
                    }
                }
                Picked::Measurement(from, index, _) => {
                    let m = doc.and_then(|d| d.node(from)?.measurements.get(index));
                    relabel = menu_item(ui, tr("Edit label"), "");
                    if m.is_some_and(|m| m.label.is_some()) && menu_item(ui, tr("Reset label"), "") {
                        action = Some(("devMode.editMeasurement", json!({"from": from, "index": index, "label": null})));
                    }
                    if m.is_some_and(|m| m.offset != 0.0) && menu_item(ui, tr("Reset position"), "") {
                        action = Some(("devMode.editMeasurement", json!({"from": from, "index": index, "offset": 0})));
                    }
                    if menu_item(ui, tr("Remove measurement"), "") {
                        action = Some(("devMode.removeMeasurement", json!({"from": from, "index": index})));
                    }
                }
            }
        });
    });
    let away = ctx.cumulative_frame_nr() != opened && ctx.input(|i| i.pointer.any_pressed()) && !resp.response.contains_pointer();
    // This Escape closes the menu: what is behind it leaves it alone.
    let escape = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape));
    // Given the keyboard, the menu closes once it leaves it (Tab or Shift+Tab past its items, a
    // click elsewhere), so no key lands behind a menu still showing.
    let left = matches!(app.ui.dev.menu_keys, Some((_, true)))
        && !ctx
            .memory(|m| m.focused())
            .and_then(|f| ctx.viewport(|v| v.prev_pass.widgets.get(f).copied()))
            .is_some_and(|w| w.layer_id == resp.response.layer_id);
    if left && action.is_none() && !relabel && !escape {
        app.ui.dev.menu = None;
        app.ui.dev.menu_keys = None;
    } else if action.is_some() || relabel || away || escape {
        app.ui.dev.menu = None;
        // Opened from the keyboard, the keyboard goes back: after Escape to the stop it was opened
        // from, after a pick to the canvas (the label field takes it for Edit label), after a
        // click elsewhere to where that click put it.
        if let Some((opener, _)) = app.ui.dev.menu_keys.take() {
            let to = if escape {
                Some(opener)
            } else if action.is_some() {
                crate::a11y::canvas_id(ctx)
            } else {
                None
            };
            if let Some(to) = to {
                ctx.memory_mut(|m| m.request_focus(to));
            }
        }
    } else if let Some((opener, false)) = app.ui.dev.menu_keys {
        // Opened from the keyboard: its first item takes it (once drawn).
        if let Some(first) = crate::a11y::first_in(ctx, resp.response.layer_id) {
            ctx.memory_mut(|m| m.request_focus(first));
            app.ui.dev.menu_keys = Some((opener, true));
        }
        ctx.request_repaint();
    }
    if relabel {
        app.ui.dev.label_edit = label_edit_of(app, what, line);
    }
    if let Some((cmd, params)) = action {
        app.ui.dev.picked = None;
        app.run(cmd, params);
    }
}

/// The field that edits a measurement's label on the canvas, over the label: Enter or a click
/// away keeps it (empty: the measured distance again), Escape leaves it as it was. Closed with its
/// text untouched it writes nothing; typed in while the label was changed elsewhere (a
/// collaborator, an agent), the newer label stays and a notice says the edit was not kept.
pub fn label_editor(app: &mut FigApp, ctx: &egui::Context) {
    let Some(LabelEdit { what: what @ Picked::Measurement(from, index, print), line, mut text, start, focused }) = app.ui.dev.label_edit.take()
    else {
        return;
    };
    let Some(m) = app.ui.dev.measured.iter().find(|m| placed_pick(m) == what) else { return };
    // The line whose label was clicked (its first labelled one, if that went).
    let line = if m.lines.get(line).is_some_and(|g| g.label.is_some()) { line } else { m.lines.iter().position(|g| g.label.is_some()).unwrap_or(0) };
    let Some(g) = m.lines.get(line) else { return };
    let Ok(doc) = app.session.doc() else { return };
    let measured = Measurement { label: None, ..m.measurement.clone() };
    let distance = dev_measurements::lines(doc, from, &measured).into_iter().nth(line).and_then(|g| g.label).unwrap_or_default();
    // Over that label where the overlay put it, else the middle of its line.
    let drawn = app.ui.dev.labels.borrow().iter().find(|(_, l)| l.what == what && l.line == line).map(|(r, _)| r.center());
    let at = drawn.unwrap_or_else(|| app.to_screen((g.x0 + g.x1) / 2.0, (g.y0 + g.y1) / 2.0));
    // Keyed by what it measures, so an edit elsewhere that moves it in its list keeps the field.
    let te = Id::unique(("measure_label_field", from, print));
    let resp = egui::Area::new(te.with("area"))
        .order(egui::Order::Foreground)
        .fixed_pos(at - vec2(76.0, 14.0))
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style())
                .inner_margin(4.0)
                .show(ui, |ui| ui.add(egui::TextEdit::singleline(&mut text).id(te).font(regular(11.0)).hint_text(distance).desired_width(140.0)))
                .inner
        })
        .inner;
    crate::a11y::text(&resp, tr("Measurement label"), &text);
    if !focused {
        resp.request_focus();
    } else if ctx.input(|i| i.key_pressed(Key::Escape)) {
        return;
    } else if resp.lost_focus() || !resp.has_focus() {
        let stored = m.measurement.label.as_deref().unwrap_or_default();
        // Untouched: nothing to write, whatever the label became meanwhile.
        if text != start {
            if stored != start {
                app.toast(tr("The measurement's label was changed elsewhere while you edited it: your edit was not kept."));
            } else if text.trim() != stored {
                app.run("devMode.editMeasurement", json!({"from": from, "index": index, "label": text}));
            }
        }
        return;
    }
    app.ui.dev.label_edit = Some(LabelEdit { what, line, text, start, focused: true });
}

/// One annotation as a card: its category, its note (up to six lines) and its pinned properties
/// with their values.
struct Callout {
    category: Option<std::sync::Arc<egui::Galley>>,
    note: Option<std::sync::Arc<egui::Galley>>,
    height: f32,
}

/// Height of a callout's category line.
const CATEGORY_H: f32 = 18.0;

impl Callout {
    fn new(painter: &egui::Painter, t: &Tokens, a: &Annotation, category: Option<&AnnotationCategory>, pinned: &[(&Pinnable, Option<Prop>)]) -> Self {
        let note = (!a.label.trim().is_empty()).then(|| {
            let mut job = egui::text::LayoutJob::simple(a.label.clone(), regular(11.0), t.text, CALLOUT_W - 22.0);
            job.wrap.max_rows = 6;
            painter.layout_job(job)
        });
        let category = category.map(|c| painter.layout_no_wrap(c.name.clone(), semibold(9.0), Color32::WHITE));
        let note_h = note.as_ref().map_or(0.0, |g| g.size().y);
        let gap = if note.is_some() && !pinned.is_empty() { 6.0 } else { 0.0 };
        let cat_h = if category.is_some() { CATEGORY_H } else { 0.0 };
        Callout { category, note, height: cat_h + note_h + gap + pinned.len() as f32 * 18.0 + 16.0 }
    }

    fn paint(self, painter: &egui::Painter, t: &Tokens, rect: Rect, color: Color32, pinned: &[(&Pinnable, Option<Prop>)], selected: bool) {
        painter.add(egui::epaint::Shadow { offset: [0, 2], blur: 8, spread: 0, color: t.shadow }.as_shape(rect, CornerRadius::same(6)));
        painter.rect_filled(rect, CornerRadius::same(6), t.panel);
        painter.rect_stroke(rect, CornerRadius::same(6), Stroke::new(1.0, if selected { ACCENT } else { t.border_strong }), StrokeKind::Inside);
        painter.rect_filled(Rect::from_min_size(rect.min + vec2(0.0, 6.0), vec2(3.0, rect.height() - 12.0)), CornerRadius::same(2), color);
        let x = rect.min.x + 12.0;
        let mut y = rect.min.y + 8.0;
        // The category as a pill in its colour.
        if let Some(g) = self.category {
            let w = g.size().x.min(CALLOUT_W - 30.0);
            let pill = Rect::from_min_size(pos2(x, y - 1.0), vec2(w + 10.0, 14.0));
            painter.rect_filled(pill, CornerRadius::same(4), color);
            painter.with_clip_rect(pill.shrink2(vec2(5.0, 0.0))).galley(pill.center() - g.size() / 2.0, g, Color32::WHITE);
            y += CATEGORY_H;
        }
        if let Some(g) = self.note {
            let top = y;
            y += g.size().y + if pinned.is_empty() { 0.0 } else { 6.0 };
            painter.galley(pos2(x, top), g, t.text);
        }
        for (p, v) in pinned {
            let mid = y + 9.0;
            painter.text(pos2(x, mid), Align2::LEFT_CENTER, tr(p.label), regular(10.0), t.text_secondary);
            let mut vx = x + 84.0;
            if let Some(c) = v.as_ref().and_then(|v| v.color.as_deref()).and_then(figcraft_color::Color::from_hex) {
                widgets::paint_swatch(painter, Rect::from_center_size(pos2(vx + 5.0, mid), vec2(10.0, 10.0)), &figcraft_color::Paint::solid(c));
                vx += 15.0;
            }
            // The style or variable reads better than its value.
            let value = v.as_ref().map(|v| v.token.clone().unwrap_or_else(|| v.value.clone())).unwrap_or_else(|| "—".into());
            let value_r = Rect::from_min_max(pos2(vx, y), pos2(rect.max.x - 8.0, y + 18.0));
            painter.with_clip_rect(value_r).text(pos2(vx, mid), Align2::LEFT_CENTER, value, regular(10.0), t.text);
            y += 18.0;
        }
    }
}

// ------------------------------------------------------------------ Inspect panel

type SnippetKey = (u64, u64, NodeId, u64, String);
type Snippet = Result<Arc<String>, Arc<String>>;

/// Keep at most one job in flight. When it finishes, discard obsolete work and
/// generate only for the currently inspected layer. A completed job wakes the UI.
pub fn plugin_code(app: &mut FigApp, ctx: &egui::Context, id: NodeId, plugin: &str) -> Option<Snippet> {
    let ds = app.session.ds().ok()?;
    let key = (ds.uid, ds.revision, id, app.session.plugins.installs, plugin.to_owned());
    let dev = &mut app.ui.dev;
    if let Some((cached, result)) = &dev.plugin_snippet
        && cached == &key
    {
        return Some(result.clone());
    }
    if let Some((running, receiver)) = &dev.generating {
        let result = match receiver.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => Err(Arc::new(tr("Code generator stopped").to_owned())),
        };
        let current = running == &key;
        dev.generating = None;
        if current {
            dev.plugin_snippet = Some((key, result.clone()));
            return Some(result);
        }
    }

    let start = || -> Result<_, String> {
        if cfg!(target_arch = "wasm32") {
            return Err(tr("Code generators run in the desktop app").to_owned());
        }
        let job = figcraft_engine::codegen::plugin_code_job(&app.session, id, plugin).map_err(|e| e.to_string())?;
        spawn_codegen(ctx, job)
    };
    match start() {
        Ok(rx) => {
            dev.generating = Some((key, rx));
            None
        }
        Err(message) => {
            let result = Err(Arc::new(message));
            dev.plugin_snippet = Some((key, result.clone()));
            Some(result)
        }
    }
}

fn spawn_codegen(
    ctx: &egui::Context,
    job: impl FnOnce() -> figcraft_engine::Result<(String, String)> + Send + 'static,
) -> Result<mpsc::Receiver<Snippet>, String> {
    let (tx, rx) = mpsc::channel();
    let repaint = ctx.clone();
    let viewport = ctx.viewport_id();
    let run = move || {
        let result = figcraft_engine::guard::run("inspect.code", job).map(|(code, _)| Arc::new(code)).map_err(|e| Arc::new(e.to_string()));
        let _ = tx.send(result);
        repaint.request_repaint_of(viewport);
    };
    std::thread::Builder::new().name("figcraft-codegen".into()).stack_size(figcraft_render::RENDER_STACK).spawn(run).map_err(|e| e.to_string())?;
    Ok(rx)
}

#[cfg(test)]
#[test]
fn codegen_wakes_the_inspect_viewport_after_its_pass() {
    let ctx = crate::framework::headless_context();
    let child = egui::ViewportId::from_hash_of("inspect window");
    ctx.set_embed_viewports(false);
    ctx.run_ui(Default::default(), |ui| {
        ui.ctx().show_viewport_deferred(child, Default::default(), |_, _| {});
    })
    .drop_without_applying_deltas();
    let mut input = egui::RawInput { viewport_id: child, ..Default::default() };
    input.viewports.entry(child).or_default();
    ctx.begin_pass(input);
    let (release, gate) = mpsc::channel();
    let done = spawn_codegen(&ctx, move || {
        gate.recv().unwrap();
        Ok(("code".into(), "txt".into()))
    })
    .unwrap();
    ctx.end_pass().drop_without_applying_deltas();

    assert_eq!(ctx.viewport_id(), egui::ViewportId::ROOT);
    let (wake, woken) = mpsc::channel();
    ctx.set_repaint_observer(move |info| {
        let _ = wake.send(info.viewport_id);
    });
    release.send(()).unwrap();
    assert_eq!(woken.recv_timeout(std::time::Duration::from_secs(5)).unwrap(), child);
    assert_eq!(done.try_recv().unwrap().unwrap().as_str(), "code");
}

/// Where the template being edited in Connect to code keeps its draft.
fn template_id(owner: NodeId, lang: CodeLang) -> Id {
    Id::unique(("code_connect_template", owner, lang.id()))
}

/// Layer `id`'s code in `lang`, generated again only when the document or the choice change (a
/// component set's code compares every variant). While a connected template is being edited, its
/// draft's snippet (the live preview).
pub fn code(app: &mut FigApp, ui: &Ui, id: NodeId, lang: CodeLang) -> String {
    let Ok(ds) = app.session.ds() else { return String::new() };
    // The draft lives on after the field loses focus to another layer: only a focused one counts.
    if let Some(owner) = code_connect::owner(&ds.doc, id)
        && ui.memory(|m| m.has_focus(template_id(owner, lang).with("te")))
        && let Some(template) = ui.data(|d| d.get_temp::<String>(template_id(owner, lang)))
        && let Some(link) = code_connect::link(&ds.doc, id, lang)
    {
        let draft = CodeLink { template, ..link.clone() };
        return code_connect::connected_code(&ds.doc, id, lang, &draft).unwrap_or_default();
    }
    let key = (ds.uid, ds.revision, id, lang);
    match &app.ui.dev.code {
        Some((k, c)) if *k == key => c.clone(),
        _ => {
            let c = code_for(&ds.doc, id, lang);
            app.ui.dev.code = Some((key, c.clone()));
            c
        }
    }
}

/// The component playground, for a selected instance, component or component set: a preview of the
/// component and a control for each variant, boolean, text and instance-swap property. The values
/// tried here change the preview and the code only (returned when any is set: the Code section
/// shows it), never the document.
pub fn playground_section(app: &mut FigApp, ui: &mut Ui, doc: &Document, id: NodeId, lang: CodeLang) -> Option<String> {
    figcraft_engine::playground::component_of(doc, id)?;
    let t = Tokens::get(ui.ctx());
    let Ok((uid, revision)) = app.session.ds().map(|d| (d.uid, d.revision)) else { return None };
    let comps = crate::component_panel::local_components(app, ui, doc);
    let play = &mut app.ui.dev.playground;
    if play.target != Some(id) {
        *play = Playground { target: Some(id), ..Playground::default() };
    }
    let key: PlayKey = (uid, revision, id, serde_json::Value::Object(play.values.clone()).to_string(), lang);
    if play.shown.as_ref().is_none_or(|(k, _)| *k != key) {
        // Values the component no longer takes (a property renamed or removed) are dropped.
        let built = figcraft_engine::playground::build(doc, id, &play.values).or_else(|_| {
            play.values.clear();
            figcraft_engine::playground::build(doc, id, &play.values)
        });
        let played = built.ok().map(|(copy, inst)| Played {
            preview: crate::assets_panel::thumbnail(ui.ctx(), &copy, inst, 416.0),
            properties: figcraft_engine::playground::properties(&copy, inst)["properties"].as_array().cloned().unwrap_or_default(),
            code: code_for(&copy, inst, lang),
        });
        let key = (uid, revision, id, serde_json::Value::Object(play.values.clone()).to_string(), lang);
        play.shown = played.map(|p| (key, p));
    }
    let Some((_, shown)) = &play.shown else { return None };
    let tried = !play.values.is_empty();
    widgets::separator(ui);
    let buttons = [(Icon::Rotate, tr("Reset"))];
    let reset = widgets::section_header(ui, tr("Playground"), if tried { &buttons } else { &[] }, false).is_some();
    // The preview, fitted into its box with some room around it.
    egui::Frame::NONE.fill(t.field).corner_radius(CornerRadius::same(6)).outer_margin(egui::Margin::symmetric(16, 0)).show(ui, |ui| {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 136.0), Sense::hover());
        if let Some(tex) = &shown.preview {
            let size = tex.size_vec2();
            let k = ((r.width() - 16.0) / size.x).min((r.height() - 16.0) / size.y).clamp(0.0, 1.0);
            let image = Rect::from_center_size(r.center(), size * k);
            ui.painter().image(tex.id(), image, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        }
    });
    ui.add_space(4.0);
    let mut set: Option<(String, serde_json::Value)> = None;
    for p in &shown.properties {
        let (Some(name), Some(kind)) = (p["name"].as_str(), p["type"].as_str()) else { continue };
        let value = &p["value"];
        match kind {
            "variant" => row(ui, 32.0, |ui| {
                widgets::label(ui, name, t.text_secondary);
                let resp = widgets::dropdown(ui, value.as_str().unwrap_or(""), ui.available_width().max(60.0), None);
                crate::a11y::combo(&resp, name, value.as_str().unwrap_or(""), crate::a11y::menu_open(&resp));
                menu_popup(&resp).show(|ui| {
                    for o in p["options"].as_array().into_iter().flatten().filter_map(|o| o.as_str()) {
                        if crate::right::menu_item(ui, o, "") {
                            set = Some((name.to_string(), json!(o)));
                            ui.close();
                        }
                    }
                });
            }),
            "boolean" => row(ui, 28.0, |ui| {
                let on = value.as_bool().unwrap_or(false);
                if widgets::checkbox(ui, on, name) {
                    set = Some((name.to_string(), json!(!on)));
                }
            }),
            "text" => row(ui, 32.0, |ui| {
                widgets::label(ui, name, t.text_secondary);
                let cur = value.as_str().unwrap_or("");
                let field = Id::unique(("playground_text", id, name));
                if let Some(new) = widgets::text_field_named(ui, field, cur, ui.available_width().max(60.0), name)
                    && new != cur
                {
                    set = Some((name.to_string(), json!(new.chars().take(10_000).collect::<String>())));
                }
            }),
            "instanceSwap" => row(ui, 32.0, |ui| {
                widgets::label(ui, name, t.text_secondary);
                let preferred: Vec<NodeId> = p["preferred"].as_array().into_iter().flatten().filter_map(figcraft_engine::params::id_of).collect();
                let w = ui.available_width().max(60.0);
                if let Some(c) =
                    crate::component_panel::swap_dropdown(ui, doc, figcraft_engine::params::id_of(value), false, &preferred, &comps, w, name).1
                {
                    set = Some((name.to_string(), json!(c.0)));
                }
            }),
            // Slots show as the component has them.
            _ => {}
        }
    }
    widgets::note(ui, tr("What you try here changes this preview and the code below, not the file"), t.text_secondary);
    let code = tried.then(|| shown.code.clone());
    let play = &mut app.ui.dev.playground;
    if reset {
        play.values.clear();
    }
    if let Some((k, v)) = set {
        play.values.insert(k, v);
    }
    code
}

/// Connect to code for the selected component, set or instance (its main), in the Code section's
/// language: a button to connect, then a Connected badge, the import path, name and template (the
/// code above shows the snippet, live while the template is edited).
pub fn connect_section(app: &mut FigApp, ui: &mut Ui, doc: &Document, id: NodeId, lang: CodeLang) {
    let Some(owner) = code_connect::owner(doc, id) else { return };
    let t = Tokens::get(ui.ctx());
    let link = code_connect::link(doc, id, lang).cloned();
    let connectable = code_connect::language(lang.id()).is_some();
    widgets::separator(ui);
    let buttons: &[(Icon, &str)] = match (&link, connectable) {
        (Some(_), _) => &[(Icon::Minus, tr("Disconnect from code"))],
        (None, true) => &[(Icon::Plus, tr("Connect to code"))],
        _ => &[],
    };
    let clicked = widgets::section_header(ui, tr("Connect to code"), buttons, link.is_none()).is_some();
    let params = json!({"id": owner, "language": lang.id()});
    let Some(link) = link else {
        if clicked {
            app.run("codeConnect.set", params);
        }
        let text = if connectable {
            tr("Link this component to its code component: instances then show your real snippet with their values.")
        } else {
            tr("Choose React, Leptos, Vue, SwiftUI, Compose, ArkUI or Flutter above to connect this component to its code.")
        };
        widgets::note(ui, text, t.text_secondary);
        return;
    };
    if clicked {
        app.run("codeConnect.remove", params);
        return;
    }
    // The badge, and what the snippet comes from.
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
    let g = ui.painter().layout_no_wrap(tr("Connected").to_string(), semibold(10.0), Color32::WHITE);
    let pill = Rect::from_min_size(pos2(r.min.x + PAD, r.center().y - g.size().y / 2.0 - 2.0), g.size() + vec2(10.0, 4.0));
    ui.painter().rect_filled(pill, CornerRadius::same(4), t.success);
    ui.painter().galley(pill.min + vec2(5.0, 2.0), g, Color32::WHITE);
    let from =
        if link.import_path.is_empty() { link.name.clone() } else { trf("{name} from {path}", &[("name", &link.name), ("path", &link.import_path)]) };
    crate::a11y::status(&resp, tr("Connected"), &trf("Connected to code: {from}", &[("from", &from)]));
    let from_x = pill.max.x + 8.0;
    let from = widgets::elide(ui, &from, r.max.x - PAD - from_x);
    ui.painter().text(pos2(from_x, r.center().y), Align2::LEFT_CENTER, from, regular(11.0), t.text_secondary);
    let mut edit: Option<(&str, String)> = None;
    // A raw template has no import line: its name takes the whole row.
    let raw = lang == CodeLang::Raw;
    widgets::sublabels(ui, if raw { tr("Name") } else { tr("Import path") }, (!raw).then(|| tr("Name")));
    let col = widgets::col_width(ui.available_width());
    row(ui, 32.0, |ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        if !raw
            && let Some(v) = widgets::text_field(ui, Id::unique(("code_connect_import", owner, lang.id())), &link.import_path, col, tr("Import path"))
        {
            edit = Some(("importPath", v));
        }
        let width = if raw { ui.available_width() - 2.0 * PAD } else { col };
        if let Some(v) = widgets::text_field(ui, Id::unique(("code_connect_name", owner, lang.id())), &link.name, width, tr("Component name")) {
            edit = Some(("name", v));
        }
    });
    widgets::sublabels(ui, tr("Source file"), None);
    row(ui, 32.0, |ui| {
        let width = ui.available_width() - 2.0 * PAD;
        if let Some(v) =
            widgets::text_field(ui, Id::unique(("code_connect_source", owner, lang.id())), &link.source, width, "src/components/button.tsx")
        {
            edit = Some(("source", v));
        }
    });
    widgets::sublabels(ui, tr("Template"), None);
    if let Some(v) = widgets::multiline_field(ui, template_id(owner, lang), &link.template, "<Button size={size}>{label}</Button>", 3) {
        edit = Some(("template", v));
    }
    widgets::note(ui, tr("{property} is its value; {property ? \"a\" : \"b\"} picks a string. Other {…} stays as written."), t.text_secondary);
    variant_values(app, ui, doc, owner, lang, &link);
    if let Some((key, value)) = edit {
        let mut params = params;
        params[key] = json!(value);
        if let Some(out) = app.run("codeConnect.set", params)
            && let Some(names) = out["unknown"].as_array().filter(|u| !u.is_empty())
        {
            let names: Vec<&str> = names.iter().filter_map(serde_json::Value::as_str).collect();
            app.toast(trf("Not properties, kept as written: {names}", &[("names", &names.join(", "))]));
        }
    }
    ui.add_space(4.0);
}

/// The variant values of a connected component and what code calls them: a value left empty
/// stays as the design names it.
fn variant_values(app: &mut FigApp, ui: &mut Ui, doc: &Document, owner: NodeId, lang: CodeLang, link: &CodeLink) {
    let properties = code_connect::variants(doc, owner);
    if properties.is_empty() {
        return;
    }
    let mut change: Option<(String, String, String)> = None;
    widgets::sublabels(ui, tr("Variant value"), Some(tr("In code")));
    let col = widgets::col_width(ui.available_width());
    for (property, options) in &properties {
        for option in options {
            let current = link.values.get(property).and_then(|m| m.get(option)).map_or("", String::as_str);
            row(ui, 32.0, |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.allocate_ui_with_layout(vec2(col, 24.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.set_min_width(col);
                    ui.add(egui::Label::new(format!("{property}: {option}")).truncate());
                });
                if let Some(v) = widgets::text_field(ui, Id::unique(("code_connect_value", owner, lang.id(), property, option)), current, col, option)
                {
                    change = Some((property.clone(), option.clone(), v));
                }
            });
        }
    }
    let Some((property, option, value)) = change else { return };
    let mut values = link.values.clone();
    let mapped = values.entry(property).or_default();
    if value.trim().is_empty() {
        mapped.remove(&option);
    } else {
        mapped.insert(option, value.trim().to_string());
    }
    values.retain(|_, m| !m.is_empty());
    app.run("codeConnect.set", json!({"id": owner, "language": lang.id(), "values": values}));
}

/// Screen sizes for a frame: which version of a design it is, and rules for other sizes. What's
/// here is the designer's word: agents read it instead of guessing.
pub fn responsive_section(app: &mut FigApp, ui: &mut Ui, doc: &Document, id: NodeId) {
    // Screens are frames and sections: a component isn't a version of one.
    let Some(n) = doc.node(id).filter(|n| responsive::can_mark(&n.kind)) else { return };
    let t = Tokens::get(ui.ctx());
    let current = responsive::viewport_of(n);
    widgets::separator(ui);
    widgets::section_header(ui, tr("Screen sizes"), &[], current.is_none());
    let labels = [(tr("Mobile"), "mobile"), (tr("Tablet"), "tablet"), (tr("Desktop"), "desktop")];
    row(ui, 32.0, |ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for (label, viewport) in labels {
            let on = current == Some(viewport);
            if widgets::button(ui, label, on, true).clicked() {
                app.run("responsive.set", json!({"id": id, "viewport": if on { json!(null) } else { json!(viewport) }}));
            }
        }
    });
    if current.is_some() {
        widgets::sublabels(ui, tr("Design it's a version of"), None);
        let group = responsive::group_of(n);
        row(ui, 32.0, |ui| {
            let width = ui.available_width() - 2.0 * PAD;
            if let Some(v) = widgets::text_field(ui, group_field(app, id), group, width, tr("Design it's a version of")) {
                // Emptied: back to the frame's name.
                let group = if v.trim().is_empty() { json!(null) } else { json!(v) };
                app.run("responsive.set", json!({"id": id, "viewport": current, "group": group}));
            }
        });
    }
    let (field, editor) = (rule_draft(app, id), rule_editor(app, id));
    let mut draft = ui.data(|d| d.get_temp::<String>(field)).unwrap_or_default();
    widgets::sublabels(ui, tr("Add a rule"), None);
    if let Some(v) = widgets::multiline_field(ui, editor, &draft, tr("Sidebar becomes a drawer below 768 px"), 3) {
        ui.data_mut(|d| d.insert_temp(field, v.clone()));
        draft = v;
    }
    // While the field has focus, what it holds is the rule. Without focus, text it kept when the
    // section went away mid-edit was never shown: it isn't sent (the field drops it).
    let draft = widgets::multiline_draft(ui, editor).unwrap_or(draft);
    row(ui, 32.0, |ui| {
        if widgets::button(ui, tr("Add rule"), false, !draft.trim().is_empty()).clicked() {
            add_rule(app, ui.ctx(), id, &draft);
        }
    });
    widgets::note(ui, tr("Rules appear under Annotations, in the Responsive category."), t.text_secondary);
}

/// The Screen sizes section's field for the design layer `id` is a version of.
pub(crate) fn group_field(app: &FigApp, id: NodeId) -> Id {
    // Layer ids repeat across open documents.
    Id::unique(("responsive_group", app.session.ds().ok().map(|d| d.uid), id))
}

/// The rule field's own editing state for layer `id`.
pub(crate) fn rule_editor(app: &FigApp, id: NodeId) -> Id {
    // Apart from the draft: the field drops its editing state when it loses focus.
    rule_draft(app, id).with("editor")
}

/// Where the Screen sizes section keeps the rule being typed for layer `id`.
pub(crate) fn rule_draft(app: &FigApp, id: NodeId) -> Id {
    // Layer ids repeat across open documents.
    Id::unique(("responsive_rule", app.session.ds().ok().map(|d| d.uid), id))
}

/// Add `text` as a rule on `id`. The draft stays when the rule is refused, so nothing typed is lost.
pub(crate) fn add_rule(app: &mut FigApp, ctx: &egui::Context, id: NodeId, text: &str) {
    let (field, editor) = (rule_draft(app, id), rule_editor(app, id));
    if app.run("responsive.rule", json!({"id": id, "text": text})).is_some() {
        // Both: a field that kept focus (an assistive Click doesn't move it) would bring the rule back.
        ctx.data_mut(|d| d.remove_temp::<String>(field));
        widgets::forget_field_draft(ctx, editor);
    }
}

/// Dev Mode plugins: the installed plugins that only read the document, run from the Inspect tab.
pub fn plugins_section(app: &mut FigApp, ui: &mut Ui) {
    let runnable: Vec<(String, String, String)> = app
        .session
        .prefs
        .plugins
        .iter()
        .filter(|p| p.manifest.permissions.access == Access::Read)
        .flat_map(|p| {
            let m = &p.manifest;
            m.commands.iter().map(move |c| {
                let label = if m.commands.len() > 1 { format!("{} · {}", m.name, c.label) } else { m.name.clone() };
                (m.id.clone(), c.id.clone(), label)
            })
        })
        .collect();
    if runnable.is_empty() {
        return;
    }
    let t = Tokens::get(ui.ctx());
    widgets::separator(ui);
    widgets::section_header(ui, tr("Plugins"), &[], false);
    let mut run = None;
    for (id, command, label) in &runnable {
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click());
        let resp = resp.tip(trf("Run {label}", &[("label", label)]));
        if resp.hovered() {
            ui.painter().rect_filled(r.shrink2(vec2(8.0, 0.0)), CornerRadius::same(5), t.hover);
        }
        icons::paint(ui.painter(), Rect::from_center_size(pos2(r.min.x + PAD + 6.0, r.center().y), vec2(12.0, 12.0)), Icon::Actions, t.icon);
        let name = widgets::elide(ui, label, r.width() - PAD * 2.0 - 20.0);
        ui.painter().text(pos2(r.min.x + PAD + 20.0, r.center().y), Align2::LEFT_CENTER, name, regular(11.0), t.text);
        if resp.clicked() {
            run = Some((id.clone(), command.clone()));
        }
    }
    if let Some((id, command)) = run {
        crate::plugins_ui::start(app, &id, &command);
    }
    ui.add_space(4.0);
}

/// The handoff status of the selected frames or sections (nothing for other layers).
pub fn status(app: &mut FigApp, ui: &mut Ui, doc: &Document, sel: &[NodeId]) {
    if sel.is_empty() || !sel.iter().all(|i| crate::section_panel::has_status(doc, *i)) {
        return;
    }
    widgets::separator(ui);
    widgets::sublabels(ui, tr("Status"), None);
    let w = ui.available_width() - PAD * 2.0;
    row(ui, 32.0, |ui| crate::section_panel::status_dropdown(app, ui, doc, sel, w));
    if let [id] = sel {
        let changed = doc.node(*id).is_some_and(|n| n.dev_status == DevStatus::ReadyForDev && n.dev_changed);
        let ds = app.session.ds().ok();
        let focused = ds.and_then(figcraft_engine::DocState::focused) == Some(*id);
        // Unchanged since it was marked (or not ready for dev): compared with the newest saved version.
        let newest = ds.and_then(|d| d.versions.last()).map(|v| v.id.clone()).filter(|_| !changed);
        row(ui, 32.0, |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if !focused && widgets::button(ui, tr("Focus view"), false, true).on_hover_text(tr("Show only this on the canvas")).clicked() {
                app.run("dev.focus", json!({"id": id}));
            }
            let tip = if changed { tr("What changed since it was marked ready for dev") } else { tr("What changed since a saved version") };
            if (changed || newest.is_some()) && widgets::button(ui, tr("Compare changes"), changed, true).on_hover_text(tip).clicked() {
                app.run("dev.compare", json!({"id": id, "version": newest, "show": true}));
            }
        });
    }
    ui.add_space(4.0);
}

/// The selected layer's annotations: each note editable in place with its pinned properties (click
/// to copy), a menu to pin more, and a field to add one.
pub fn annotations_section(app: &mut FigApp, ui: &mut Ui, doc: &Document, id: NodeId) {
    let t = Tokens::get(ui.ctx());
    let Some(n) = doc.node(id) else { return };
    let sections = devinspect::properties(doc, id);
    widgets::separator(ui);
    widgets::section_header(ui, tr("Annotations"), &[], n.annotations.is_empty());
    for (k, a) in n.annotations.iter().enumerate() {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
        ui.painter().text(
            pos2(r.min.x + PAD, r.center().y),
            Align2::LEFT_CENTER,
            trf("Note {n}", &[("n", &(k + 1))]),
            semibold(10.0),
            t.text_secondary,
        );
        let del = Rect::from_center_size(pos2(r.max.x - PAD - 4.0, r.center().y), vec2(22.0, 22.0));
        if widgets::icon_button_at(ui, Id::unique(("annot_del", id, k)), del, Icon::Minus, tr("Remove annotation")) {
            app.run("annotation.remove", json!({"id": id, "index": k}));
        }
        // A callout dragged away from its layer goes back beside it.
        if a.position.is_some()
            && widgets::icon_button_at(ui, Id::unique(("annot_reset", id, k)), del.translate(vec2(-26.0, 0.0)), Icon::Reset, tr("Reset position"))
        {
            app.run("annotation.edit", json!({"id": id, "index": k, "position": null}));
        }
        if let Some(cat) = category_menu(ui, doc, Id::unique(("annot_cat", id, k)), a) {
            app.run("annotation.edit", json!({"id": id, "index": k, "category": cat}));
        }
        if let Some(label) = widgets::multiline_field(ui, Id::unique(("annot_note", id, k)), &a.label, tr("Add a note for developers"), 2) {
            if label.trim().is_empty() && a.properties.is_empty() {
                app.run("annotation.remove", json!({"id": id, "index": k}));
            } else {
                app.run("annotation.edit", json!({"id": id, "index": k, "label": label}));
            }
        }
        ui.add_space(2.0);
        for (p, v) in annotations::pinned(doc, id, a) {
            prop_row(app, ui, &v.unwrap_or_else(|| Prop { label: p.label.to_string(), value: "—".into(), color: None, token: None }));
        }
        if let Some(p) = pin_menu(ui, Id::unique(("annot_pin", id, k)), &sections, &a.properties) {
            let mut props = a.properties.clone();
            match props.iter().position(|q| q == p.id) {
                Some(i) => {
                    props.remove(i);
                }
                None => props.push(p.id.to_string()),
            }
            if props.is_empty() && a.label.trim().is_empty() {
                app.run("annotation.remove", json!({"id": id, "index": k}));
            } else {
                app.run("annotation.edit", json!({"id": id, "index": k, "properties": props}));
            }
        }
        ui.add_space(6.0);
    }
    // The Annotation tool asked for this layer's note: put the caret in the new-note field, once.
    if app.ui.dev.focus_new_note == Some(id) {
        app.ui.dev.focus_new_note = None;
        ui.memory_mut(|m| m.request_focus(Id::unique(("annot_new", id)).with("te")));
    }
    // A new annotation starts as a note; properties are pinned to it afterwards.
    if n.annotations.len() < annotations::MAX_PER_LAYER
        && let Some(label) = widgets::multiline_field(ui, Id::unique(("annot_new", id)), "", tr("Add an annotation for developers"), 1)
        && !label.trim().is_empty()
    {
        app.run("annotation.add", json!({"id": id, "label": label}));
    }
    ui.add_space(4.0);
}

/// The selected layer's dev resources: links for developers, opened in the browser when clicked.
/// Its own can be renamed, changed and removed; a main component's (and its set's) show on its
/// instances, read-only, with where they come from.
pub fn dev_resources_section(app: &mut FigApp, ui: &mut Ui, doc: &Document, id: NodeId) {
    let t = Tokens::get(ui.ctx());
    let Some(n) = doc.node(id).filter(|n| !n.is_page()) else { return };
    let list = dev_resources::list(doc, id);
    let can_add = !components::inside_instance(doc, id) && n.dev_resources.len() < dev_resources::MAX_PER_LAYER;
    let (adding_id, editing_id) = (Id::unique(("devres_adding", id)), Id::unique(("devres_editing", id)));
    let mut adding = can_add && ui.data(|d| d.get_temp::<bool>(adding_id)).unwrap_or(false);
    let mut editing = ui.data(|d| d.get_temp::<usize>(editing_id)).filter(|i| *i < n.dev_resources.len());
    widgets::separator(ui);
    let buttons: &[(Icon, &str)] = if can_add { &[(Icon::Plus, tr("Add dev resource"))] } else { &[] };
    if widgets::section_header(ui, tr("Dev resources"), buttons, list.is_empty() && !adding).is_some() {
        adding = !adding;
    }
    for item in &list {
        let (name, url) = (&item.resource.name, &item.resource.url);
        if let Some(i) = item.index.filter(|i| editing == Some(*i)) {
            widgets::sublabels(ui, tr("Name"), Some(tr("Link")));
            let col = widgets::col_width(ui.available_width());
            let mut edit = None;
            row(ui, 32.0, |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if let Some(v) = widgets::text_field(ui, Id::unique(("devres_name", id, i)), name, col, tr("Name")) {
                    edit = Some(json!({"id": id, "index": i, "name": v}));
                }
                if let Some(v) = widgets::text_field(ui, Id::unique(("devres_url", id, i)), url, col, "https://…") {
                    edit = Some(json!({"id": id, "index": i, "url": v}));
                }
                if widgets::icon_button(ui, Icon::Check, tr("Done")) {
                    editing = None;
                }
            });
            if let Some(p) = edit {
                app.run("devResource.edit", p);
            }
            continue;
        }
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
        let buttons_w = if item.index.is_some() { 52.0 } else { 0.0 };
        let text_w = r.width() - PAD * 2.0 - 22.0 - buttons_w;
        let hovered = resp.hovered();
        if hovered {
            ui.painter().rect_filled(r.shrink2(vec2(PAD / 2.0, 1.0)), CornerRadius::same(4), t.hover);
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        icons::paint(ui.painter(), Rect::from_center_size(pos2(r.min.x + PAD + 7.0, r.center().y), vec2(14.0, 14.0)), Icon::Link, t.icon_secondary);
        let x = r.min.x + PAD + 22.0;
        ui.painter().text(pos2(x, r.center().y - 7.0), Align2::LEFT_CENTER, widgets::elide(ui, name, text_w), semibold(11.0), t.accent_text);
        let below = match item.from.and_then(|f| doc.node(f)) {
            Some(m) => trf("From {name}", &[("name", &m.name)]),
            None => url.clone(),
        };
        ui.painter().text(pos2(x, r.center().y + 7.0), Align2::LEFT_CENTER, widgets::elide(ui, &below, text_w), regular(10.0), t.text_secondary);
        crate::a11y::link(&resp, name);
        // Opened only on a click, never fetched, and a dev resource's URL comes from the
        // document, so only a web link opens.
        if resp.on_hover_text(url.as_str()).clicked() && figcraft_engine::doc_urls::openable(url) {
            ui.ctx().open_url(egui::OpenUrl::new_tab(url));
        }
        if let Some(i) = item.index {
            let del = Rect::from_center_size(pos2(r.max.x - PAD - 4.0, r.center().y), vec2(22.0, 22.0));
            let pen = del.translate(vec2(-26.0, 0.0));
            if widgets::icon_button_at(ui, Id::unique(("devres_edit", id, i)), pen, Icon::Pencil, tr("Edit dev resource")) {
                editing = Some(i);
            }
            if widgets::icon_button_at(ui, Id::unique(("devres_del", id, i)), del, Icon::Minus, tr("Remove dev resource")) {
                app.run("devResource.remove", json!({"id": id, "index": i}));
                editing = None;
            }
        }
    }
    if adding {
        let w = ui.available_width() - PAD * 2.0;
        let mut added = None;
        row(ui, 32.0, |ui| added = widgets::text_field(ui, Id::unique(("devres_new", id)), "", w, tr("Paste a link (https://…)")));
        if let Some(url) = added.filter(|u| !u.trim().is_empty())
            && app.run("devResource.add", json!({"id": id, "url": url})).is_some()
        {
            adding = false;
        }
    } else if list.is_empty() && can_add {
        widgets::note(ui, tr("Link docs, code or tickets for developers."), t.text_secondary);
    }
    ui.data_mut(|d| {
        d.insert_temp(adding_id, adding);
        match editing {
            Some(i) => {
                d.insert_temp(editing_id, i);
            }
            None => d.remove::<usize>(editing_id),
        }
    });
    ui.add_space(4.0);
}

/// The menu label of measuring along `side`.
fn side_label(side: figcraft_doc::Side) -> &'static str {
    use figcraft_doc::Side;
    match side {
        Side::Top => tr("Along the top"),
        Side::Right => tr("Along the right"),
        Side::Bottom => tr("Along the bottom"),
        Side::Left | Side::Auto => tr("Along the left"),
    }
}

/// Measurements kept on the canvas: those from or to the selected layer (with nothing selected,
/// every one on the page), each with its distances; a click selects the layer it starts from and
/// − removes it. With a layer selected, a menu places a new one: between two selected layers, to
/// the layer around it or along one of its sides.
pub fn measurements_section(app: &mut FigApp, ui: &mut Ui, doc: &Document, sel: &[NodeId]) {
    use figcraft_doc::Side;
    refresh_measurements(app);
    let t = Tokens::get(ui.ctx());
    let first = sel.first().copied().filter(|id| doc.node(*id).is_some_and(|n| !n.is_page()));
    let rows: Vec<&Placed> = app.ui.dev.measured.iter().filter(|m| first.is_none_or(|id| m.touches(id))).collect();
    if first.is_none() && rows.is_empty() {
        return;
    }
    let mut action: Option<(&str, serde_json::Value)> = None;
    let mut relabel = None;
    widgets::separator(ui);
    widgets::section_header(ui, tr("Measurements"), &[], rows.is_empty());
    let (shows, ds) = (shows_measurements(app), app.session.ds().ok());
    for m in &rows {
        // The label is edited over its line on the canvas: why it can't be now, if it can't.
        let no_edit = if !(shows && ds.is_some_and(|ds| measurement_shown(ds, m))) {
            Some(tr("Show it on the canvas (View ▸ Measurements, its layers shown) to edit its label"))
        } else if !m.lines.iter().any(|g| g.label.is_some()) {
            Some(tr("It has no line on the canvas to label: its layers have no distance between them"))
        } else {
            None
        };
        if let Some(a) = measurement_row(ui, &t, doc, m, no_edit, &mut relabel) {
            action = Some(a);
        }
    }
    if let Some(id) = first {
        let around = doc.node(id).and_then(|n| n.parent).and_then(|p| doc.node(p)).is_some_and(|p| !p.is_page());
        let w = ui.available_width() - PAD * 2.0;
        row(ui, 32.0, |ui| {
            let resp = widgets::dropdown(ui, tr("Add measurement"), w, Some(Icon::Measure))
                .on_hover_text(tr("Keep a measurement on the canvas for developers"));
            menu_popup(&resp).show(|ui| {
                if let [a, b, ..] = sel
                    && menu_item(ui, tr("Between the selected layers"), "")
                {
                    action = Some(("devMode.addMeasurement", json!({"from": a, "to": b})));
                }
                if around && menu_item(ui, tr("To the layer around it"), "") {
                    action = Some(("devMode.addMeasurement", json!({"from": id})));
                }
                for side in [Side::Top, Side::Right, Side::Bottom, Side::Left] {
                    if menu_item(ui, side_label(side), "") {
                        action = Some(("devMode.addMeasurement", json!({"from": id, "side": side})));
                    }
                }
            });
        });
    }
    if let Some((cmd, params)) = action {
        app.run(cmd, params);
    }
    // The label is typed on the canvas, over the measurement.
    if let Some((from, index)) = relabel {
        edit_label(app, from, index);
    }
    ui.add_space(4.0);
}

/// One measurement in the Inspect tab, on two lines: what it measures, and its distances (or its
/// own label) below. A click selects the layer it starts from, the pencil asks for its label
/// (`relabel`; off, saying why, with `no_edit`), reset gives back the measured distance on the
/// layers and − removes it: the command to run.
fn measurement_row(
    ui: &mut Ui,
    t: &Tokens,
    doc: &Document,
    m: &Placed,
    no_edit: Option<&str>,
    relabel: &mut Option<(NodeId, usize)>,
) -> Option<(&'static str, serde_json::Value)> {
    let name = |id: NodeId| doc.node(id).map_or(String::new(), |n| n.name.clone());
    let mut action = None;
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(r.shrink2(vec2(PAD / 2.0, 1.0)), CornerRadius::same(4), t.hover);
    }
    icons::paint(ui.painter(), Rect::from_center_size(pos2(r.min.x + PAD + 7.0, r.center().y), vec2(14.0, 14.0)), Icon::Measure, t.icon_secondary);
    let what = match (m.measurement.to, m.measurement.side) {
        (Some(to), _) => format!("{} → {}", name(m.from), name(to)),
        (None, side) => format!("{} · {}", name(m.from), side.map_or("", side_label)),
    };
    let value = m.labels().join(" · ");
    let del = Rect::from_center_size(pos2(r.max.x - PAD - 4.0, r.center().y), vec2(22.0, 22.0));
    let (pen, reset) = (del.translate(vec2(-26.0, 0.0)), del.translate(vec2(-52.0, 0.0)));
    let custom = m.measurement.label.is_some() || m.measurement.offset != 0.0;
    let x = r.min.x + PAD + 22.0;
    let text_w = if custom { reset.min.x } else { pen.min.x } - 6.0 - x;
    ui.painter().text(pos2(x, r.center().y - 7.0), Align2::LEFT_CENTER, widgets::elide(ui, &what, text_w), regular(11.0), t.text);
    ui.painter().text(pos2(x, r.center().y + 7.0), Align2::LEFT_CENTER, widgets::elide(ui, &value, text_w), regular(10.0), t.text_secondary);
    crate::a11y::button(&resp, &format!("{what}: {value}"));
    if resp.clicked() {
        action = Some(("select.set", json!({"ids": [m.from]})));
    }
    let pen_id = Id::unique(("measure_label", m.from, m.index));
    if ui.add_enabled_ui(no_edit.is_none(), |ui| widgets::icon_button_at(ui, pen_id, pen, Icon::Pencil, tr("Edit label"))).inner {
        *relabel = Some((m.from, m.index));
    }
    if let Some(why) = no_edit {
        ui.interact(pen, pen_id.with("why"), Sense::hover()).on_hover_text(why);
    }
    // Its own label and a spot off the layers go back to the measured distance on the layers.
    if custom && widgets::icon_button_at(ui, Id::unique(("measure_reset", m.from, m.index)), reset, Icon::Reset, tr("Reset label and position")) {
        action = Some(("devMode.editMeasurement", json!({"from": m.from, "index": m.index, "label": null, "offset": 0})));
    }
    if widgets::icon_button_at(ui, Id::unique(("measure_del", m.from, m.index)), del, Icon::Minus, tr("Remove measurement")) {
        action = Some(("devMode.removeMeasurement", json!({"from": m.from, "index": m.index})));
    }
    action
}

/// The category of annotation `a` as a dropdown: the one picked (`Value::Null` for none).
fn category_menu(ui: &mut Ui, doc: &Document, id: Id, a: &Annotation) -> Option<serde_json::Value> {
    let current = annotations::category_of(doc, a);
    let mut out = None;
    let w = ui.available_width() - PAD * 2.0;
    row(ui, 30.0, |ui| {
        let lead = current.map(|c| DropLead::Dot(doc_c32(ui.ctx(), c.color)));
        let label = current.map_or(tr("No category"), |c| c.name.as_str());
        let resp = ui.push_id(id, |ui| widgets::dropdown_lead(ui, label, w, lead)).inner;
        menu_popup(&resp).show(|ui| {
            if menu_check(ui, current.is_none(), tr("No category"), "") {
                out = Some(serde_json::Value::Null);
                ui.close();
            }
            for c in annotations::categories(doc) {
                if category_item(ui, c, current.is_some_and(|x| x.id == c.id)) {
                    out = Some(json!(c.id));
                    ui.close();
                }
            }
        });
    });
    out
}

/// A menu row for category `c` with its colour dot; true when clicked.
fn category_item(ui: &mut Ui, c: &AnnotationCategory, on: bool) -> bool {
    let col = doc_c32(ui.ctx(), c.color);
    let label = format!("{}{}", if on { "✓ " } else { "    " }, c.name);
    menu_item_with(ui, &label, "", 14.0, |p, r, _| {
        p.circle_filled(pos2(r.max.x - 7.0, r.center().y), 4.5, col);
    })
}

/// With nothing selected: which annotations the canvas shows, and the file's categories (rename,
/// recolour, delete, add).
pub fn categories_section(app: &mut FigApp, ui: &mut Ui) {
    let t = Tokens::get(ui.ctx());
    let Ok(doc) = app.session.doc().cloned() else { return };
    widgets::separator(ui);
    let add = widgets::section_header(ui, tr("Annotations"), &[(Icon::Plus, tr("Add a category"))], false).is_some();
    let w = ui.available_width() - PAD * 2.0;
    let filter = app.ui.dev.categories.clone();
    row(ui, 32.0, |ui| {
        let lead = match &filter {
            CategoryFilter::Only(id) => annotations::categories(&doc).iter().find(|c| c.id == *id).map(|c| DropLead::Dot(doc_c32(ui.ctx(), c.color))),
            _ => Some(DropLead::Icon(Icon::Comment)),
        };
        let resp = widgets::dropdown_lead(ui, &filter.label(&doc), w, lead).on_hover_text(tr("Annotations shown on the canvas"));
        menu_popup(&resp).show(|ui| {
            for (f, label) in [(CategoryFilter::All, tr("All categories")), (CategoryFilter::Uncategorized, tr("No category"))] {
                if menu_check(ui, filter == f, label, "") {
                    app.ui.dev.categories = f;
                    ui.close();
                }
            }
            for c in annotations::categories(&doc) {
                if category_item(ui, c, filter == CategoryFilter::Only(c.id.clone())) {
                    app.ui.dev.categories = CategoryFilter::Only(c.id.clone());
                    ui.close();
                }
            }
        });
    });
    widgets::sublabels(ui, tr("Categories"), None);
    let mut action: Option<(&str, serde_json::Value)> = None;
    for c in annotations::categories(&doc) {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
        // The colour: click for the palette.
        let sw = Rect::from_center_size(pos2(r.min.x + PAD + 8.0, r.center().y), vec2(16.0, 16.0));
        let sw_resp = ui.interact(sw, Id::unique(("cat_color", &c.id)), Sense::click()).tip(tr("Colour"));
        crate::a11y::color(&sw_resp, &c.name, &c.color.to_css_hex());
        ui.painter().rect_filled(sw, CornerRadius::same(4), doc_c32(ui.ctx(), c.color));
        if sw_resp.hovered() {
            ui.painter().rect_stroke(sw.expand(2.0), CornerRadius::same(5), Stroke::new(1.0, t.border_strong), StrokeKind::Inside);
        }
        egui::Popup::menu(&sw_resp).style(crate::right::menu_style).show(|ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                for col in AnnotationCategory::COLORS {
                    let (cr, resp) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::click());
                    ui.painter().rect_filled(cr, CornerRadius::same(4), doc_c32(ui.ctx(), col));
                    if col.to_hex() == c.color.to_hex() {
                        ui.painter().rect_stroke(cr.expand(2.0), CornerRadius::same(5), Stroke::new(1.5, ACCENT), StrokeKind::Inside);
                    }
                    if resp.clicked() {
                        action = Some(("annotation.editCategory", json!({"id": c.id, "color": col.to_css_hex()})));
                        ui.close();
                    }
                }
            });
        });
        let name_r = Rect::from_min_max(pos2(sw.max.x + 8.0, r.min.y + 3.0), pos2(r.max.x - PAD - 28.0, r.max.y - 3.0));
        if let Some(name) = widgets::text_field_inline(ui, Id::unique(("cat_name", &c.id)), &c.name, name_r, regular(11.0))
            && name.trim() != c.name
            && !name.trim().is_empty()
        {
            action = Some(("annotation.editCategory", json!({"id": c.id, "name": name.trim()})));
        }
        let del = Rect::from_center_size(pos2(r.max.x - PAD - 8.0, r.center().y), vec2(22.0, 22.0));
        if widgets::icon_button_at(ui, Id::unique(("cat_del", &c.id)), del, Icon::Minus, tr("Delete category (its annotations stay)")) {
            action = Some(("annotation.removeCategory", json!({"id": c.id})));
        }
    }
    if add {
        let list = annotations::categories(&doc);
        let name = (1..=list.len() + 1).map(|k| format!("Category {k}")).find(|n| annotations::find_category(list, n).is_none()).unwrap_or_default();
        action = Some(("annotation.addCategory", json!({"name": name})));
    }
    if let Some((cmd, params)) = action {
        app.run(cmd, params);
    }
    ui.add_space(4.0);
}

/// "Pin a property": a menu of the properties the layer has (those already `pinned` checked);
/// returns the one picked.
fn pin_menu(ui: &mut Ui, id: Id, sections: &[devinspect::Section], pinned: &[String]) -> Option<&'static Pinnable> {
    let mut out = None;
    let w = ui.available_width() - PAD * 2.0;
    row(ui, 30.0, |ui| {
        let resp = ui.push_id(id, |ui| widgets::dropdown(ui, tr("Pin a property"), w, Some(Icon::Plus))).inner;
        menu_popup(&resp).show(|ui| {
            for p in PINNABLE {
                let on = pinned.iter().any(|q| q == p.id);
                if (on || annotations::applies(sections, p)) && menu_check(ui, on, tr(p.label), "") {
                    out = Some(p);
                    ui.close();
                }
            }
        });
    });
    out
}

/// The frames and sections with a handoff status, filtered by status, across every page: click one
/// to go to it.
pub fn ready_list(app: &mut FigApp, ui: &mut Ui) {
    let t = Tokens::get(ui.ctx());
    let Ok(ds) = app.session.ds() else { return };
    let filter = app.ui.dev.filter.min(FILTERS.len() - 1);
    let key = (ds.uid, ds.revision, filter);
    if app.ui.dev.ready_key != Some(key) {
        let (status, changed_only) = FILTERS.get(filter).map_or((None, false), |f| (f.0, f.1));
        app.ui.dev.ready = devinspect::dev_items(&ds.doc, status, None);
        app.ui.dev.ready.retain(|i| i.changed || !changed_only);
        app.ui.dev.ready_key = Some(key);
    }
    let doc = ds.doc.clone();
    widgets::separator(ui);
    widgets::section_header(ui, tr("Ready for dev"), &[], app.ui.dev.ready.is_empty());
    let w = ui.available_width() - PAD * 2.0;
    row(ui, 32.0, |ui| {
        let resp = widgets::dropdown(ui, FILTERS.get(filter).map_or("", |f| tr(f.2)), w, Some(Icon::Code));
        menu_popup(&resp).show(|ui| {
            for (i, (_, _, label)) in FILTERS.iter().enumerate() {
                if menu_check(ui, i == filter, tr(label), "") {
                    app.ui.dev.filter = i;
                    ui.close();
                }
            }
        });
    });
    if app.ui.dev.ready.is_empty() {
        widgets::note(ui, tr("Nothing here yet. Set a frame's status to list it."), t.text_secondary);
        return;
    }
    let (mut go, mut focus) = (None, None);
    for item in &app.ui.dev.ready {
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click());
        let resp = resp.tip(trf("Go to {name}", &[("name", &item.name)]));
        if resp.hovered() {
            ui.painter().rect_filled(r.shrink2(vec2(8.0, 0.0)), CornerRadius::same(5), t.hover);
        }
        // The status colours the canvas badges use; a changed one also says so after its name.
        let n = doc.node(item.id);
        let dot = n.and_then(crate::canvas::status_label).map_or(t.text_tertiary, |(_, c)| c);
        ui.painter().circle_filled(pos2(r.min.x + PAD + 4.0, r.center().y), 4.0, dot);
        let page = doc.node(item.page).map(|p| p.name.clone()).unwrap_or_default();
        let page_w = ui.painter().layout_no_wrap(page.clone(), regular(10.0), t.text_secondary).size().x.min(90.0);
        let page_r = Rect::from_min_max(pos2(r.max.x - PAD - page_w, r.min.y), pos2(r.max.x - PAD, r.max.y));
        ui.painter().with_clip_rect(page_r).text(page_r.right_center(), Align2::RIGHT_CENTER, page, regular(10.0), t.text_secondary);
        let name_r = Rect::from_min_max(pos2(r.min.x + PAD + 14.0, r.min.y), pos2(page_r.min.x - 8.0, r.max.y));
        // Room for the "Changed" badge (about 60 points) after the name.
        let name = widgets::elide(ui, &item.name, name_r.width() - if item.changed { 64.0 } else { 0.0 });
        let name_end = ui.painter().text(name_r.left_center(), Align2::LEFT_CENTER, name, regular(11.0), t.text).max.x;
        if let Some(n) = n.filter(|_| item.changed) {
            crate::canvas::status_badge(&ui.painter().with_clip_rect(name_r), n, pos2(name_end + 6.0, r.center().y));
        }
        // Hovered: a button to open it in the focus view, over the page name.
        let focus_r = Rect::from_center_size(pos2(r.max.x - PAD - 10.0, r.center().y), vec2(22.0, 22.0));
        let over_focus = ui.rect_contains_pointer(focus_r);
        if resp.hovered() || over_focus {
            ui.painter().rect_filled(
                Rect::from_min_max(pos2(focus_r.min.x - 4.0, r.min.y + 2.0), pos2(r.max.x - 8.0, r.max.y - 2.0)),
                CornerRadius::same(5),
                t.hover,
            );
            if widgets::icon_button_at(ui, Id::unique(("ready_focus", item.id)), focus_r, Icon::Frame, tr("Open in focus view")) {
                focus = Some(item.id);
            }
        }
        if resp.clicked() && !over_focus {
            go = Some(item.id);
        }
    }
    if let Some(id) = focus {
        app.run("dev.focus", json!({"id": id}));
    } else if let Some(id) = go {
        app.run("select.set", json!({"ids": [id]}));
        app.run("view.zoomSelection", json!({}));
    }
    ui.add_space(4.0);
}

// ------------------------------------------------------------------ focus view

enum FocusAction {
    Previous,
    Next,
    Compare,
    Exit,
}

/// The focus view's bar at the top of the canvas: the frame's name and status, Compare changes,
/// previous / next ready-for-dev frame and exit.
pub fn focus_bar(app: &mut FigApp, ctx: &egui::Context, canvas: Rect) {
    let Ok(ds) = app.session.ds() else { return };
    // A version preview has the top of the canvas.
    let (Some(id), None) = (ds.focused(), ds.preview.as_ref()) else { return };
    let doc = ds.doc.clone();
    let key = (ds.uid, ds.revision);
    if app.ui.dev.focus_key != Some(key) {
        app.ui.dev.focus_list = devinspect::dev_items(&doc, Some(DevStatus::ReadyForDev), None).into_iter().map(|i| i.id).collect();
        app.ui.dev.focus_key = Some(key);
    }
    let Some(n) = doc.node(id) else { return };
    let list = &app.ui.dev.focus_list;
    let at = list.iter().position(|i| *i == id);
    // Somewhere to go: another ready frame, or into the list from outside it.
    let can_step = list.len() > usize::from(at.is_some());
    let t = Tokens::get(ctx);
    let action = widgets::canvas_banner(ctx, Id::unique("dev_focus_bar"), canvas, |ui| {
        let mut out = None;
        let icon = crate::layers::node_icon(&doc, id);
        icons::paint(ui.painter(), Rect::from_center_size(ui.cursor().min + vec2(7.0, 12.0), vec2(14.0, 14.0)), icon, t.icon_secondary);
        ui.add_space(20.0);
        let name = widgets::elide(ui, &n.name, 260.0);
        ui.label(egui::RichText::new(name).font(semibold(11.0)).color(t.text));
        if let Some(b) = crate::canvas::status_badge(ui.painter(), n, ui.cursor().min + vec2(0.0, 12.0)) {
            ui.add_space(b.width());
        }
        if n.dev_status == DevStatus::ReadyForDev && n.dev_changed && widgets::button(ui, tr("Compare changes"), true, true).clicked() {
            out = Some(FocusAction::Compare);
        }
        if can_step {
            ui.add_space(4.0);
            if widgets::icon_button(ui, Icon::ChevronLeft, tr("Previous ready for dev")) {
                out = Some(FocusAction::Previous);
            }
            let pos = at.map_or_else(|| trn("{n} ready", list.len(), &[]), |k| trf("{n} of {total}", &[("n", &(k + 1)), ("total", &list.len())]));
            ui.label(egui::RichText::new(pos).font(regular(11.0)).color(t.text_secondary));
            if widgets::icon_button(ui, Icon::ChevronRight, tr("Next ready for dev")) {
                out = Some(FocusAction::Next);
            }
        }
        if widgets::icon_button(ui, Icon::Close, tr("Exit focus view (Esc)")) {
            out = Some(FocusAction::Exit);
        }
        out
    });
    match action {
        Some(FocusAction::Previous) => {
            app.run("dev.focus", json!({"direction": "previous"}));
        }
        Some(FocusAction::Next) => {
            app.run("dev.focus", json!({"direction": "next"}));
        }
        Some(FocusAction::Compare) => {
            app.run("dev.compare", json!({"id": id, "show": true}));
        }
        Some(FocusAction::Exit) => {
            app.run("dev.unfocus", json!({}));
        }
        None => {}
    }
}
