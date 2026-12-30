//! Explicit source-bound native watchface setup. Suggestions never build or save resources.
use figcraft_doc::{Document, NodeId, NodeKind};
use figcraft_engine::{
    DocState,
    cmd::file::{
        watchface_kit::WatchfaceKitFace,
        watchface_resources::{PixelCell, SampleMode, SampleRole},
        watchface_variants::TimeSlot,
    },
    watchface_preview::NodeKey,
};
use std::sync::Arc;

#[path = "watchface_cells.rs"]
mod cells;
use cells::Suggestion;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct SuggestionScope {
    pub(super) modal: u64,
    pub(super) focus: u64,
}

const SIDE: u32 = 466;
const ROLES: [SampleRole; 5] = [SampleRole::HourHigh, SampleRole::HourLow, SampleRole::Colon, SampleRole::MinuteHigh, SampleRole::MinuteLow];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SetupError {
    Pair,
    Frame,
    Text,
    Transient,
    Stale,
    Unassigned,
    Cells,
}

#[derive(Clone, Copy)]
struct FaceIdentity {
    root: NodeKey,
    text: NodeKey,
}

fn settled(ds: &DocState) -> Result<(), SetupError> {
    if ds.preview.is_some() || ds.text_preview.is_some() || ds.unsettled() || ds.interaction.is_some() || ds.text_edit.is_some() {
        Err(SetupError::Transient)
    } else {
        Ok(())
    }
}

fn face(doc: &Document, page: NodeId, id: NodeId) -> Result<FaceIdentity, SetupError> {
    let p = doc.node(page).filter(|p| p.is_page() && p.visible && doc.pages.contains(&page)).ok_or(SetupError::Frame)?;
    let r = doc.node(id).ok_or(SetupError::Frame)?;
    let [a, b, c, d, x, y] = r.transform.as_coeffs();
    if !doc.kind.is_design()
        || !matches!(&r.kind, NodeKind::Frame)
        || r.parent != Some(page)
        || p.children.iter().filter(|&&child| child == id).count() != 1
        || !r.visible
        || r.name.trim().is_empty()
        || r.guid.is_zero()
        || r.width != f64::from(SIDE)
        || r.height != f64::from(SIDE)
        || [a, b, c, d] != [1., 0., 0., 1.]
        || !x.is_finite()
        || !y.is_finite()
    {
        return Err(SetupError::Frame);
    }
    // Current bound-digital engine admits exactly one direct Text child; explicit frame pairing
    // distinguishes modes. No attempt to guess which of several text nodes is the clock.
    let [text] = r.children.as_slice() else {
        return Err(SetupError::Text);
    };
    let t = doc.node(*text).ok_or(SetupError::Text)?;
    if t.parent != Some(id) || !t.visible || t.guid.is_zero() || !t.children.is_empty() || t.kind.text().is_none() {
        return Err(SetupError::Text);
    }
    Ok(FaceIdentity { root: NodeKey { id, guid: r.guid }, text: NodeKey { id: *text, guid: t.guid } })
}

fn mode_index(mode: SampleMode) -> usize {
    match mode {
        SampleMode::Active => 0,
        SampleMode::Aod => 1,
    }
}

fn cell_ok(cell: PixelCell) -> bool {
    cell.width != 0
        && cell.height != 0
        && cell.x.checked_add(cell.width).is_some_and(|x| x <= SIDE)
        && cell.y.checked_add(cell.height).is_some_and(|y| y <= SIDE)
}

fn parse_cell(raw: &[String; 4]) -> Result<PixelCell, SetupError> {
    let mut v = [0u32; 4];
    for (slot, field) in v.iter_mut().zip(raw) {
        if field.is_empty() || field.len() > 3 || !field.bytes().all(|b| b.is_ascii_digit()) {
            return Err(SetupError::Cells);
        }
        *slot = field.parse().map_err(|_| SetupError::Cells)?;
    }
    let [x, y, width, height] = v;
    let c = PixelCell { x, y, width, height };
    cell_ok(c).then_some(c).ok_or(SetupError::Cells)
}
type RawCells = [[[String; 4]; 5]; 2];
fn empty_cells() -> RawCells {
    std::array::from_fn(|_| std::array::from_fn(|_| std::array::from_fn(|_| String::new())))
}

pub(super) struct WatchfaceSetup {
    source: Arc<Document>,
    uid: u64,
    page: NodeId,
    source_revision: u64,
    candidates: [FaceIdentity; 2],
    active: Option<usize>,
    cells: RawCells,
    suggestion: Option<Box<Suggestion>>,
    notice: Option<&'static str>,
    edit_epoch: u64,
}

pub(super) struct PreparedWatchface {
    pub(super) source: Arc<Document>,
    uid: u64,
    source_revision: u64,
    pub(super) page: NodeId,
    pub(super) active: WatchfaceKitFace,
    pub(super) aod: WatchfaceKitFace,
}

fn recheck(ds: &DocState, source: &Arc<Document>, uid: u64, page: NodeId, source_revision: u64) -> Result<(), SetupError> {
    settled(ds)?;
    if ds.uid != uid || ds.page != page || ds.source_revision() != source_revision || !Arc::ptr_eq(&ds.doc, source) {
        return Err(SetupError::Stale);
    }
    Ok(())
}

impl WatchfaceSetup {
    pub(super) fn capture(ds: &DocState) -> Result<Self, SetupError> {
        settled(ds)?;
        let [a, b] = ds.selection.as_slice() else {
            return Err(SetupError::Pair);
        };
        if a == b {
            return Err(SetupError::Pair);
        }
        let candidates = [face(&ds.doc, ds.page, *a)?, face(&ds.doc, ds.page, *b)?];
        let keys = [candidates[0].root, candidates[0].text, candidates[1].root, candidates[1].text];
        if keys.iter().map(|k| k.guid).collect::<std::collections::BTreeSet<_>>().len() != 4
            || keys.iter().map(|k| k.id).collect::<std::collections::BTreeSet<_>>().len() != 4
        {
            return Err(SetupError::Pair);
        }
        Ok(Self {
            source: ds.doc.clone(),
            uid: ds.uid,
            page: ds.page,
            source_revision: ds.source_revision(),
            candidates,
            active: None,
            cells: empty_cells(),
            suggestion: None,
            notice: None,
            edit_epoch: 0,
        })
    }

    pub(super) fn suggested_active(&self) -> Option<NodeId> {
        let [a, b] = self.candidates.map(|f| f.root.id);
        let name = |id| self.source.node(id).map(|n| n.name.as_str());
        for (active, aod) in [(a, b), (b, a)] {
            let Some(x) = name(active).and_then(|n| n.strip_suffix("_ACTIVE")) else {
                continue;
            };
            let Some(y) = name(aod).and_then(|n| n.strip_suffix("_AOD")) else {
                continue;
            };
            if !x.trim().is_empty() && x == y {
                return Some(active);
            }
        }
        None
    }

    pub(super) fn assign_active(&mut self, id: NodeId) -> Result<(), SetupError> {
        let index = self.candidates.iter().position(|f| f.root.id == id).ok_or(SetupError::Unassigned)?;
        if self.active != Some(index) {
            self.cancel_suggestion();
            self.edit_epoch = self.edit_epoch.wrapping_add(1);
            self.active = Some(index);
            self.cells = empty_cells();
        }
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn set_cell(&mut self, mode: SampleMode, role: SampleRole, cell: PixelCell) -> Result<(), SetupError> {
        if self.active.is_none() {
            return Err(SetupError::Unassigned);
        }
        let i = ROLES.iter().position(|&r| r == role).ok_or(SetupError::Cells)?;
        self.cancel_suggestion();
        self.cells[mode_index(mode)][i] = [cell.x, cell.y, cell.width, cell.height].map(|n| n.to_string());
        parse_cell(&self.cells[mode_index(mode)][i]).map(|_| ())
    }

    fn slots(cells: &RawCells, mode: SampleMode) -> Result<Vec<TimeSlot>, SetupError> {
        let mut end = 0;
        let mut result = Vec::with_capacity(5);
        for (role, raw) in ROLES.into_iter().zip(&cells[mode_index(mode)]) {
            let c = parse_cell(raw)?;
            if !cell_ok(c) || c.x < end {
                return Err(SetupError::Cells);
            }
            end = c.x.checked_add(c.width).ok_or(SetupError::Cells)?;
            result.push(TimeSlot { role, cell: c });
        }
        Ok(result)
    }

    pub(super) fn prepare(&self, ds: &DocState) -> Result<PreparedWatchface, SetupError> {
        recheck(ds, &self.source, self.uid, self.page, self.source_revision)?;
        let active = self.active.ok_or(SetupError::Unassigned)?;
        let build = |mode, i: usize| -> Result<WatchfaceKitFace, SetupError> {
            let identity = self.candidates[i];
            let live = face(&ds.doc, self.page, identity.root.id)?;
            if live.root != identity.root || live.text != identity.text {
                return Err(SetupError::Stale);
            }
            Ok(WatchfaceKitFace { mode, root: identity.root, text: identity.text, slots: Self::slots(&self.cells, mode)? })
        };
        Ok(PreparedWatchface {
            source: self.source.clone(),
            uid: self.uid,
            source_revision: self.source_revision,
            page: self.page,
            active: build(SampleMode::Active, active)?,
            aod: build(SampleMode::Aod, 1 - active)?,
        })
    }
}

impl PreparedWatchface {
    pub(super) fn same_request(&self, other: &Self) -> bool {
        let same_face = |a: &WatchfaceKitFace, b: &WatchfaceKitFace| a.mode == b.mode && a.root == b.root && a.text == b.text && a.slots == b.slots;
        Arc::ptr_eq(&self.source, &other.source)
            && self.uid == other.uid
            && self.page == other.page
            && self.source_revision == other.source_revision
            && same_face(&self.active, &other.active)
            && same_face(&self.aod, &other.aod)
    }

    pub(super) fn recheck(&self, ds: &DocState) -> Result<(), SetupError> {
        recheck(ds, &self.source, self.uid, self.page, self.source_revision)
    }
}

#[cfg(test)]
#[path = "watchface_setup_tests.rs"]
mod tests;

impl SetupError {
    pub(super) fn message(&self) -> &'static str {
        use crate::i18n::tr;
        match self {
            Self::Pair => tr("Select two distinct 466 × 466 frames."),
            Self::Frame => tr("Both frames must be visible, unscaled top-level frames on this page, at 466 × 466."),
            Self::Text => tr("Each frame must have exactly one direct visible text child."),
            Self::Transient => tr("Finish editing and close previews before exporting."),
            Self::Stale => tr("The source changed. Close this dialog and start again."),
            Self::Unassigned => tr("Explicitly choose the ACTIVE frame. The other frame is AOD."),
            Self::Cells => tr("Enter every integer pixel field explicitly; cells must fit and be ordered left to right."),
        }
    }
}
impl WatchfaceSetup {
    pub(super) fn fields(
        &mut self,
        ui: &mut egui::Ui,
        ds: &DocState,
        scope: Option<SuggestionScope>,
    ) -> Result<Option<PreparedWatchface>, SetupError> {
        use crate::i18n::tr;
        recheck(ds, &self.source, self.uid, self.page, self.source_revision)?;
        note(ui, tr("HWHD09 · 466 × 466 · native reference resources only; not Huawei HWT."));
        note(ui, tr("Choose the ACTIVE frame and text. The other pair is AOD."));
        let suggested = self.suggested_active();
        for i in 0..2 {
            let id = self.candidates[i].root.id;
            let text = self.candidates[i].text.id;
            let name = &self.source.node(id).ok_or(SetupError::Frame)?.name;
            let clock = &self.source.node(text).ok_or(SetupError::Text)?.name;
            let label = format!("{name} ({}) · {clock} ({})", id.0, text.0);
            ui.push_id(("watchface_mode", i), |ui| {
                if ui.radio(self.active == Some(i), label).clicked() {
                    let _ = self.assign_active(id);
                }
                if let Some(active) = self.active {
                    hint(ui, if active == i { "ACTIVE" } else { "AOD" });
                }
                if suggested == Some(id) {
                    hint(ui, tr("Name suggests ACTIVE; this is not an assignment."));
                }
            });
        }
        if self.active.is_none() {
            return Err(SetupError::Unassigned);
        }
        self.cell_fields(ui, ds, scope)
    }

    fn grid(ui: &mut egui::Ui, cells: &mut RawCells, table: egui::Id) -> bool {
        use crate::i18n::tr;
        let mut changed = false;
        for (i, label) in ["ACTIVE", "AOD"].into_iter().enumerate() {
            ui.separator();
            ui.label(label);
            egui::ScrollArea::horizontal().id_salt(("watchface_raw_h", i)).auto_shrink([false, true]).show(ui, |ui| {
                egui::Grid::new(("watchface_raw", i)).num_columns(5).show(ui, |ui| {
                    for label in ["Role", "X", "Y", "Width", "Height"] {
                        ui.label(tr(label));
                    }
                    ui.end_row();
                    for (j, label) in ["Hour tens", "Hour ones", "Colon", "Minute tens", "Minute ones"].into_iter().enumerate() {
                        ui.label(tr(label));
                        for (k, raw) in cells[i][j].iter_mut().enumerate() {
                            let column = ["X", "Y", "Width", "Height"][k];
                            // Cancelling a running suggestion changes the controls above the grid.
                            // Keep the field being typed in focused through that layout change.
                            changed |= ui
                                .add(egui::TextEdit::singleline(raw).id(table.with((i, j, k))).desired_width(54.).min_size(egui::vec2(54., 0.)))
                                .accessible_name(format!("{} {} {}", ["ACTIVE", "AOD"][i], tr(label), tr(column)))
                                .on_hover_text(tr("Enter an explicit whole pixel number from 0 to 466; width and height must be positive."))
                                .changed();
                        }
                        ui.end_row();
                    }
                });
            });
        }
        changed
    }
}

pub(super) fn note(ui: &mut egui::Ui, text: impl AsRef<str>) -> egui::Response {
    form_label(ui, text.as_ref(), ui.visuals().text_color())
}

pub(super) fn hint(ui: &mut egui::Ui, text: &str) {
    form_label(ui, text, ui.visuals().weak_text_color());
}

// Lay out the notes with Craft's document runs, keeping the dialog's wrapping
// and one accessible label for each description or status message.
fn form_label(ui: &mut egui::Ui, text: &str, ink: egui::Color32) -> egui::Response {
    use craft_ui::fonts::FontRef;
    use craft_ui::primitives::{DocRun, DocText};
    let font = egui::TextStyle::Body.resolve(ui.style());
    let face = match font.family {
        egui::FontFamily::Monospace => FontRef::monospace(),
        egui::FontFamily::Proportional => FontRef::proportional(),
        egui::FontFamily::Name(name) => FontRef::named(&name),
    };
    let runs = [DocRun::new(text, face, font.size, ink.into())];
    let env = craft_ui::runtime::env::Env::of(ui);
    let cx = craft_ui::style::StyleCx::of_env(ui.ctx(), &env);
    let mut doc = DocText::new(&runs);
    if ui.wrap_mode() != egui::TextWrapMode::Extend {
        doc.wrap = Some(ui.available_width());
    }
    if ui.wrap_mode() == egui::TextWrapMode::Truncate {
        doc = doc.elide();
    }
    let label = doc.layout(ui.ctx(), cx.tokens, cx.direction);
    let (rect, response) = ui.allocate_exact_size(label.size(), egui::Sense::hover());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, ui.is_enabled(), text));
    if ui.is_rect_visible(rect) {
        ui.painter().galley(rect.min, label.galley, ink);
    }
    response
}
