//! File ▸ Print: the frames of the page (or the selected ones) on paper, to a printer of this
//! computer or to a network printer typed by address, both chosen from one Printer list.
//!
//! The dialog chooses *what* is printed: which frames, on which paper, the way up and how a frame is
//! scaled onto the sheet. The engine lays the frames out ([`figcraft_engine::cmd::file::print_plan`]: a
//! print-ready PDF, one sheet per frame) and the destination sends it:
//!
//! * **System printer**: the queues of the Printer list, craft-ui's queue settings over craft-print's spooler (Windows spooler, CUPS).
//!   Listing the queues and sending the job run on their own threads.
//! * **Network printer** (cfg `network_print`): the list's "Network printer…" entry (and the printers
//!   already queried in this session, which it remembers by their reported name); craft-ui's `printing::network` destination over
//!   [`crate::network_glue`], WS-Print or IPP by address, with the capability states of the printer, the
//!   per-job confirmation and a tracked job whose status lines name the printer.
//!
//! Programmatic calls never print: `file.print` only opens this dialog (AGENTS.md), and a network job
//! starts only from the Print button, after the person ticked the confirmation box there.
//! The web build has no spooler and no sockets: it says so and leaves printing to the browser's PDF
//! viewer (export the frames to PDF).

use egui::Context;
use figcraft_pdf::{Fit, FitOrientation, FitScale};

use crate::FigApp;
#[cfg(not(target_arch = "wasm32"))]
use crate::i18n::trf;
use crate::i18n::{tr, tr_noop};

/// The unprinted margin on every sheet, in points (a quarter inch: printers cannot print to the edge).
pub const MARGIN: f64 = 18.0;

/// A paper size the dialog offers: its short and long side in points and the media name printers list.
pub struct Paper {
    pub name: &'static str,
    pub short: f64,
    pub long: f64,
    pub media: &'static str,
}

/// The sizes of the dialog (`name` is also the key in the catalogs; the ISO names read the same in
/// every language).
pub const PAPERS: &[Paper] = &[
    Paper { name: tr_noop("US Letter"), short: 612.0, long: 792.0, media: "na_letter_8.5x11in" },
    Paper { name: tr_noop("US Legal"), short: 612.0, long: 1008.0, media: "na_legal_8.5x14in" },
    Paper { name: tr_noop("Tabloid"), short: 792.0, long: 1224.0, media: "na_ledger_11x17in" },
    Paper { name: "A3", short: 841.89, long: 1190.55, media: "iso_a3_297x420mm" },
    Paper { name: "A4", short: 595.28, long: 841.89, media: "iso_a4_210x297mm" },
    Paper { name: "A5", short: 419.53, long: 595.28, media: "iso_a5_148x210mm" },
];

/// Index of A4 in [`PAPERS`], the opening choice.
const A4: usize = 4;

/// Which frames are printed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scope {
    /// Every visible frame of the page, in reading order.
    #[default]
    Page,
    /// The selected top-level frames.
    Selection,
}

/// Where the job goes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Destination {
    #[default]
    System,
    Network,
}

/// One line of the Printer list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entry {
    /// A queue of this computer.
    System(String),
    /// A network printer queried earlier in this session (an index into [`PrintUi::known`]).
    #[cfg(network_print)]
    Known(usize),
    /// "Network printer…": an address to type.
    #[cfg(network_print)]
    Network,
}

/// A network printer that answered a query: kept for the session only (never saved), so it can be
/// printed to again without retyping its address.
#[cfg(network_print)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KnownPrinter {
    /// The name the printer reported.
    pub name: String,
    /// The normalised address it was queried at.
    pub url: String,
}

/// Hands a print-ready PDF to a queue and says what the spooler answered.
#[cfg(not(target_arch = "wasm32"))]
pub type RunJob = std::sync::Arc<dyn Fn(&[u8], &craft_print::Job) -> Result<String, String> + Send + Sync>;

/// The Print dialog's state.
pub struct PrintUi {
    pub open: bool,
    pub scope: Scope,
    /// An index into [`PAPERS`]; `None`: each sheet is its frame's own size (the printer fits it).
    pub paper: Option<usize>,
    pub orientation: FitOrientation,
    pub scale: FitScale,
    /// Where the chosen entry of the Printer list sends the job.
    pub destination: Destination,
    /// The person picked the paper themselves (not the opening A4): only then is a local queue made
    /// to have exactly that paper.
    pub paper_chosen: bool,
    /// The system printer queues and the last job sent to one.
    #[cfg(not(target_arch = "wasm32"))]
    pub spooler: craft_ui::printing::State,
    /// Lists the system queues (the spooler; tests give a fixed list).
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) discover: craft_ui::printing::Discover,
    /// Hands a print-ready PDF to a queue (the spooler; tests record the job).
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) run_job: RunJob,
    /// The queues were asked for since the dialog last opened.
    #[cfg(not(target_arch = "wasm32"))]
    listed: bool,
    /// The network printers that answered a query in this session.
    #[cfg(network_print)]
    pub known: Vec<KnownPrinter>,
    /// The network destination.
    #[cfg(network_print)]
    pub(crate) net: crate::network_glue::NetTasks,
}

impl Default for PrintUi {
    fn default() -> Self {
        Self {
            open: false,
            scope: Scope::Page,
            paper: Some(A4),
            orientation: FitOrientation::Auto,
            scale: FitScale::Shrink,
            destination: Destination::System,
            paper_chosen: false,
            #[cfg(not(target_arch = "wasm32"))]
            spooler: craft_ui::printing::State::default(),
            #[cfg(not(target_arch = "wasm32"))]
            discover: spooler_discover(),
            #[cfg(not(target_arch = "wasm32"))]
            run_job: std::sync::Arc::new(spooler_run),
            #[cfg(not(target_arch = "wasm32"))]
            listed: false,
            #[cfg(network_print)]
            known: Vec::new(),
            #[cfg(network_print)]
            net: crate::network_glue::NetTasks::default(),
        }
    }
}

impl PrintUi {
    /// The layout the settings ask for: `None` when sheets are frame-sized.
    pub fn fit(&self) -> Option<Fit> {
        let paper = PAPERS.get(self.paper?)?;
        Some(Fit { paper: (paper.short, paper.long), orientation: self.orientation, scale: self.scale, margin: MARGIN })
    }

    /// The media name of the chosen paper, for printers that list it.
    pub fn media(&self) -> Option<&'static str> {
        self.paper.and_then(|i| PAPERS.get(i)).map(|p| p.media)
    }

    /// The media a network job names, for sheets of these sizes (points): the dialog's paper, the one
    /// the sheets are laid out on (the opening A4 too, so a printer whose own paper is Letter is not
    /// sent A4 sheets for Letter; craft-ui drops a media the printer does not list, and that printer
    /// fits the sheet to its own paper); with "Frame size", the sheets' own size when every sheet is
    /// the same paper of the dialog (either way up). A job of mixed sizes names none.
    pub fn network_media(&self, sheets: &[(f64, f64)]) -> Option<&'static str> {
        if self.paper.is_some() {
            return self.media();
        }
        let mut media = sheets.iter().map(|&(w, h)| media_for_points(w, h));
        let first = media.next()??;
        media.all(|m| m == Some(first)).then_some(first)
    }

    /// Whether the job comes out gray: the local queue's Grayscale box, or the network printer's Color
    /// setting. The PDF (and the raster made from the frames) follows it, so what is sent is gray
    /// exactly when gray is what the person asked for; the driver is asked for monochrome as well.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn grayscale(&self) -> bool {
        match self.destination {
            Destination::System => self.spooler.settings.grayscale,
            #[cfg(network_print)]
            Destination::Network => self.net.grayscale(),
            #[cfg(not(network_print))]
            Destination::Network => false,
        }
    }

    /// How a local queue takes the sheets: exactly on the paper the person picked (a queue that lacks
    /// it refuses the job), else on the queue's own paper with the sheet shrunk to fit (frame-sized
    /// sheets, and the opening A4 nobody chose).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn local_scaling(&self) -> craft_print::Scaling {
        if self.paper.is_some() && self.paper_chosen { craft_print::Scaling::Exact } else { craft_print::Scaling::ShrinkToFit }
    }

    /// The lines of the Printer list, in order: the queues of this computer (the default first), the
    /// network printers queried in this session, then "Network printer…".
    #[cfg(not(target_arch = "wasm32"))]
    pub fn entries(&self) -> Vec<Entry> {
        let mut queues: Vec<&craft_ui::printing::Printer> = self.spooler.printers.iter().collect();
        queues.sort_by_key(|q| !q.default);
        #[allow(unused_mut)]
        let mut entries: Vec<Entry> = queues.into_iter().map(|q| Entry::System(q.name.clone())).collect();
        #[cfg(network_print)]
        {
            entries.extend((0..self.known.len()).map(Entry::Known));
            entries.push(Entry::Network);
        }
        entries
    }

    /// The line the current choice is, if any.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn selected(&self) -> Option<Entry> {
        match self.destination {
            Destination::System => {
                let name = &self.spooler.settings.printer;
                self.spooler.printers.iter().any(|q| q.name == *name).then(|| Entry::System(name.clone()))
            }
            #[cfg(network_print)]
            Destination::Network => {
                let url = self.net.state.draft.normalized_url();
                Some(self.known.iter().position(|k| k.url == url).map_or(Entry::Network, Entry::Known))
            }
            #[cfg(not(network_print))]
            Destination::Network => None,
        }
    }

    /// The text of a line of the list. The default queue says so.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn entry_label(&self, entry: &Entry) -> String {
        match entry {
            Entry::System(name) if self.spooler.printers.iter().any(|q| q.name == *name && q.default) => trf("{name} (default)", &[("name", name)]),
            Entry::System(name) => name.clone(),
            #[cfg(network_print)]
            Entry::Known(i) => self.known.get(*i).map_or_else(String::new, |k| k.name.clone()),
            #[cfg(network_print)]
            Entry::Network => tr("Network printer…").to_owned(),
        }
    }

    /// Pick a line of the list. A printer queried before comes back with its address filled in (and
    /// is asked again if the dialog has forgotten what it said).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn choose(&mut self, entry: &Entry, ctx: &Context) {
        let _ = ctx;
        match entry {
            Entry::System(name) => {
                self.destination = Destination::System;
                self.spooler.settings.printer.clone_from(name);
            }
            #[cfg(network_print)]
            Entry::Network => self.destination = Destination::Network,
            #[cfg(network_print)]
            Entry::Known(i) => {
                let Some(known) = self.known.get(*i).cloned() else { return };
                self.destination = Destination::Network;
                if self.net.state.draft.normalized_url() != known.url {
                    self.net.state.draft.url = known.url;
                    self.net.state.draft.address_edited();
                }
                if self.net.state.draft.printer().is_none() {
                    self.net.query_now(ctx);
                }
            }
        }
    }

    /// Remember the network printer the last query reached, by the name it reported.
    #[cfg(network_print)]
    pub fn remember_network_printer(&mut self) {
        let Some(name) = self.net.state.draft.printer().map(|p| p.name.trim().to_owned()).filter(|n| !n.is_empty()) else { return };
        let url = self.net.state.draft.normalized_url();
        match self.known.iter_mut().find(|k| k.url == url) {
            Some(k) => k.name = name,
            None => self.known.push(KnownPrinter { name, url }),
        }
    }
}

/// The media name of a sheet size name of the dialog (the catalog key), for the sizes printers list.
pub fn media_for_paper(name: &str) -> Option<&'static str> {
    PAPERS.iter().find(|p| p.name == name).map(|p| p.media)
}

/// The media name of a sheet of `width` x `height` points, either way up, when it is one of the
/// dialog's papers (within 3 pt).
pub fn media_for_points(width: f64, height: f64) -> Option<&'static str> {
    let (short, long) = if width <= height { (width, height) } else { (height, width) };
    PAPERS.iter().find(|p| (short - p.short).abs() <= 3.0 && (long - p.long).abs() <= 3.0).map(|p| p.media)
}

/// What the dialog would print: the frames and how many sheets they make.
#[cfg(not(target_arch = "wasm32"))]
fn frames(app: &FigApp, scope: Scope) -> Vec<figcraft_doc::NodeId> {
    let Ok(ds) = app.session.ds() else { return Vec::new() };
    use figcraft_engine::cmd::file::printable_frames;
    let selection = app.session.selection();
    match scope {
        Scope::Page => printable_frames(&ds.doc, ds.page, None),
        Scope::Selection => printable_frames(&ds.doc, ds.page, Some(&selection)),
    }
}

/// A print job laid out but not drawn: the sheets, made when Print is pressed, and what the
/// print-ready PDF is made from. [`Self::pdf`] draws it on a worker thread, never the UI thread.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone)]
pub(crate) struct Prepared {
    /// The document printed as it was when Print was pressed, in sRGB (what the PDF and the raster
    /// path draw from).
    pub doc: std::sync::Arc<figcraft_doc::Document>,
    frames: std::sync::Arc<[figcraft_doc::NodeId]>,
    fit: Option<Fit>,
    grayscale: bool,
    /// Where each frame lands on its sheet: one sheet per frame.
    pub sheets: Vec<figcraft_engine::cmd::file::PrintSheet>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Prepared {
    /// Lay `frames` of `doc` out on `fit`'s paper, or say why they cannot be printed.
    pub fn new(doc: &figcraft_doc::Document, frames: Vec<figcraft_doc::NodeId>, fit: Option<Fit>, grayscale: bool) -> Result<Self, String> {
        let sheets = figcraft_engine::cmd::file::print_sheets(doc, &frames, fit).map_err(|e| e.to_string())?;
        let doc = std::sync::Arc::new(doc.in_srgb().into_owned());
        Ok(Self { doc, frames: frames.into(), fit, grayscale, sheets })
    }

    /// The print-ready PDF: slow for a large document, so only ever called off the UI thread.
    pub fn pdf(&self) -> Result<Vec<u8>, String> {
        figcraft_engine::cmd::file::print_pdf(&self.doc, &self.frames, self.fit, self.grayscale).map_err(|e| e.to_string())
    }
}

/// The print job for the dialog's settings, or why there is none.
#[cfg(not(target_arch = "wasm32"))]
fn prepare(app: &FigApp) -> Result<Prepared, String> {
    let frames = frames(app, app.ui.print.scope);
    let ds = app.session.ds().map_err(|e| e.to_string())?;
    Prepared::new(&ds.doc, frames, app.ui.print.fit(), app.ui.print.grayscale())
}

/// File ▸ Print was asked for (`dialog.print`): open the dialog, or, in the web build, say why not.
pub fn request(app: &mut FigApp) {
    #[cfg(target_arch = "wasm32")]
    app.toast(tr("Printing needs the desktop app: export the frames to PDF and print that."));
    #[cfg(not(target_arch = "wasm32"))]
    {
        let p = &mut app.ui.print;
        p.open = true;
        p.listed = false;
        #[cfg(network_print)]
        p.net.state.dialog_opened();
    }
}

/// Once a frame: collect finished work, also while the dialog is closed, and tell the person how a
/// network print went when the dialog is not there to show it.
pub fn poll(app: &mut FigApp, ctx: &Context) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let open = app.ui.print.open;
        #[cfg(network_print)]
        app.ui.print.remember_network_printer();
        #[cfg(network_print)]
        if let Some(notice) = app.ui.print.net.poll(ctx, open) {
            app.toast(notice);
        }
        let _ = open;
        if !open {
            app.ui.print.spooler.poll(ctx);
        }
    }
    #[cfg(target_arch = "wasm32")]
    let _ = (app, ctx);
}

#[cfg(target_arch = "wasm32")]
pub fn show(_app: &mut FigApp, _ctx: &Context) {}

/// The dialog.
#[cfg(not(target_arch = "wasm32"))]
pub fn show(app: &mut FigApp, ctx: &Context) {
    if !app.ui.print.open {
        return;
    }
    let all = frames(app, Scope::Page).len();
    let selected = frames(app, Scope::Selection).len();
    // Nothing selected: only the page's frames can be chosen.
    if selected == 0 && app.ui.print.scope == Scope::Selection {
        app.ui.print.scope = Scope::Page;
    }
    let t = crate::theme::Tokens::get(ctx);
    let mut open = true;
    let mut print_now = false;
    crate::dialogs::window(tr("Print"), ctx).open(&mut open).show(ctx, |ui| {
        ui.set_width(380.0);
        let p = &mut app.ui.print;
        crate::widgets::label(ui, tr("What to print"), t.text_secondary);
        if crate::widgets::radio(ui, p.scope == Scope::Page, &trf("Every frame on this page ({n})", &[("n", &all)])) {
            p.scope = Scope::Page;
        }
        ui.add_enabled_ui(selected > 0, |ui| {
            if crate::widgets::radio(ui, p.scope == Scope::Selection, &trf("The selected frames ({n})", &[("n", &selected)])) {
                p.scope = Scope::Selection;
            }
        });
        ui.add_space(8.0);
        egui::Grid::new("print_layout").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
            ui.label(tr("Paper:"));
            let paper_text = p.paper.and_then(|i| PAPERS.get(i)).map_or_else(|| tr("Frame size").to_owned(), |paper| tr(paper.name).to_owned());
            let paper_before = p.paper;
            craft_ui::ComboBox::from_id_salt("print_paper").selected_text(paper_text).show_ui(ui, |ui| {
                ui.selectable_value(&mut p.paper, None, tr("Frame size"));
                for (i, paper) in PAPERS.iter().enumerate() {
                    ui.selectable_value(&mut p.paper, Some(i), tr(paper.name));
                }
            });
            if p.paper != paper_before {
                p.paper_chosen = true;
            }
            ui.end_row();
            // Orientation and scale only mean something on a paper.
            ui.add_enabled_ui(p.paper.is_some(), |ui| {
                ui.label(tr("Orientation:"));
            });
            let orientation = match p.orientation {
                FitOrientation::Auto => tr("Automatic (by the frame's shape)"),
                FitOrientation::Portrait => tr("Portrait"),
                FitOrientation::Landscape => tr("Landscape"),
            };
            ui.add_enabled_ui(p.paper.is_some(), |ui| {
                craft_ui::ComboBox::from_id_salt("print_orientation").selected_text(orientation).show_ui(ui, |ui| {
                    ui.selectable_value(&mut p.orientation, FitOrientation::Auto, tr("Automatic (by the frame's shape)"));
                    ui.selectable_value(&mut p.orientation, FitOrientation::Portrait, tr("Portrait"));
                    ui.selectable_value(&mut p.orientation, FitOrientation::Landscape, tr("Landscape"));
                });
            });
            ui.end_row();
            ui.add_enabled_ui(p.paper.is_some(), |ui| {
                ui.label(tr("Scale:"));
            });
            let scale = match p.scale {
                FitScale::Shrink => tr("Actual size, shrunk to fit when larger"),
                FitScale::Fill => tr("Fit to the page"),
            };
            ui.add_enabled_ui(p.paper.is_some(), |ui| {
                craft_ui::ComboBox::from_id_salt("print_scale").selected_text(scale).show_ui(ui, |ui| {
                    ui.selectable_value(&mut p.scale, FitScale::Shrink, tr("Actual size, shrunk to fit when larger"));
                    ui.selectable_value(&mut p.scale, FitScale::Fill, tr("Fit to the page"));
                });
            });
            ui.end_row();
        });
        if p.paper.is_none() {
            crate::widgets::label(ui, tr("Each sheet is the size of its frame: the printer decides how it fits."), t.text_secondary);
        }
        ui.add_space(6.0);
        ui.separator();
        ui.add_space(6.0);
        printer_picker(ui, p);
        ui.add_space(6.0);
        let sheets_ok = match p.scope {
            Scope::Page => all > 0,
            Scope::Selection => selected > 0,
        };
        match p.destination {
            Destination::System => print_now = system_section(ui, p, &t, sheets_ok),
            #[cfg(network_print)]
            Destination::Network => {
                let response = p.net.show(ui, sheets_ok);
                ui.add_space(6.0);
                if crate::widgets::button(ui, tr("Print"), true, response.block.is_none()).clicked() {
                    print_now = true;
                }
            }
            #[cfg(not(network_print))]
            Destination::Network => p.destination = Destination::System,
        }
    });
    if print_now {
        send(app, ctx);
    }
    if !open {
        app.ui.print.open = false;
    }
}

/// The Printer list: the queues of this computer, the network printers asked this session and
/// "Network printer…", with Refresh beside it.
#[cfg(not(target_arch = "wasm32"))]
fn printer_picker(ui: &mut egui::Ui, p: &mut PrintUi) {
    let ctx = ui.ctx().clone();
    if !p.listed {
        p.listed = true;
        p.spooler.refresh(&p.discover);
    }
    p.spooler.poll(&ctx);
    #[cfg(network_print)]
    p.remember_network_printer();
    let entries = p.entries();
    let selected = p.selected();
    let shown = match &selected {
        Some(entry) => p.entry_label(entry),
        None => tr("Select a printer").to_owned(),
    };
    let mut picked = None;
    ui.add_enabled_ui(!p.spooler.busy(), |ui| {
        ui.horizontal(|ui| {
            let label = ui.label(tr("Printer:"));
            craft_ui::ComboBox::from_id_salt("print_printer")
                .width(230.0)
                .wrap_mode(egui::TextWrapMode::Truncate)
                .selected_text(shown)
                .show_ui(ui, |ui| {
                    for entry in &entries {
                        if ui.selectable_label(selected.as_ref() == Some(entry), p.entry_label(entry)).clicked() {
                            picked = Some(entry.clone());
                        }
                    }
                })
                .response
                .labelled_by(label.id);
            if ui.add_enabled(!p.spooler.discovering(), egui::Button::new(tr("Refresh"))).clicked() {
                p.spooler.refresh(&p.discover);
            }
        });
    });
    if let Some(entry) = picked {
        p.choose(&entry, &ctx);
    }
}

/// The controls of a printer of this computer, its feedback and its Print button. Returns whether
/// Print was clicked.
#[cfg(not(target_arch = "wasm32"))]
fn system_section(ui: &mut egui::Ui, p: &mut PrintUi, t: &crate::theme::Tokens, sheets_ok: bool) -> bool {
    use craft_ui::printing::{Duplex, Feedback};
    let busy = p.spooler.busy();
    ui.add_enabled_ui(!busy, |ui| {
        let settings = &mut p.spooler.settings;
        ui.horizontal(|ui| {
            let label = ui.label(tr("Copies:"));
            ui.add(egui::DragValue::new(&mut settings.copies).range(1..=999)).labelled_by(label.id);
        });
        let choices = [
            (None, tr("Printer default")),
            (Some(Duplex::Off), tr("Off")),
            (Some(Duplex::LongEdge), tr("Flip on long edge")),
            (Some(Duplex::ShortEdge), tr("Flip on short edge")),
        ];
        ui.horizontal(|ui| {
            let label = ui.label(tr("Two-sided:"));
            let shown = choices.iter().find(|(value, _)| *value == settings.duplex).map_or(tr("Printer default"), |(_, text)| *text);
            craft_ui::ComboBox::from_id_salt("print_duplex")
                .width(230.0)
                .wrap_mode(egui::TextWrapMode::Truncate)
                .selected_text(shown)
                .show_ui(ui, |ui| {
                    for (value, text) in choices {
                        ui.selectable_value(&mut settings.duplex, value, text);
                    }
                })
                .response
                .labelled_by(label.id);
        });
        ui.checkbox(&mut settings.grayscale, tr("Grayscale"));
    });
    let message = match &p.spooler.message {
        None => None,
        Some(Feedback::FindingPrinters) => Some(tr("Looking for printers…").to_owned()),
        Some(Feedback::NoPrinters) => Some(tr("No printers were found on this computer.").to_owned()),
        Some(Feedback::DiscoveryFailed) => Some(tr("The printers couldn't be listed.").to_owned()),
        Some(Feedback::Submitting) => Some(tr("Sending to the printer…").to_owned()),
        Some(Feedback::Submitted(receipt)) => Some(trf("Sent to the printer: {receipt}", &[("receipt", receipt)])),
        Some(Feedback::Failed(error)) => Some(trf("The print job failed: {error}", &[("error", error)])),
        Some(Feedback::WorkerStopped) => Some(tr("The print job stopped unexpectedly.").to_owned()),
    };
    if let Some(message) = message {
        crate::widgets::label(ui, &message, t.text_secondary);
    }
    ui.add_space(6.0);
    crate::widgets::button(ui, tr("Print"), true, sheets_ok && p.spooler.ready()).clicked()
}

/// Start the job for the dialog's settings.
#[cfg(not(target_arch = "wasm32"))]
fn send(app: &mut FigApp, ctx: &Context) {
    const BUSY: &str = tr_noop("A print job is already being sent.");
    const NOT_READY: &str = tr_noop("Query the printer, then tick the confirmation box before sending.");
    // Nothing is laid out while the destination cannot take the job.
    match app.ui.print.destination {
        Destination::System if app.ui.print.spooler.busy() => return app.toast(tr(BUSY)),
        #[cfg(network_print)]
        Destination::Network => match app.ui.print.net.block() {
            Some(craft_ui::printing::network::Block::Busy) => return app.toast(tr(BUSY)),
            Some(_) => return app.toast(tr(NOT_READY)),
            None => {}
        },
        _ => {}
    }
    let prepared = match prepare(app) {
        Ok(prepared) => prepared,
        Err(why) => {
            app.toast(trf("Nothing was printed: {why}", &[("why", &why)]));
            return;
        }
    };
    let name = prepared.doc.name.clone();
    match app.ui.print.destination {
        // The PDF is drawn on the spooler's worker, then handed to the queue.
        Destination::System => {
            let p = &app.ui.print;
            let submission = spooler_start(&JOBS, name, p.local_scaling(), p.run_job.clone(), p.spooler.settings.clone(), move || prepared.pdf());
            if app.ui.print.spooler.begin(submission).is_err() {
                app.toast(tr(BUSY));
            }
        }
        #[cfg(network_print)]
        Destination::Network => {
            let sheets: Vec<(f64, f64)> = prepared.sheets.iter().map(|s| s.sheet).collect();
            let media = app.ui.print.network_media(&sheets);
            if !app.ui.print.net.send(Some(ctx.clone()), &name, prepared, media) {
                app.toast(tr(NOT_READY));
            }
        }
        #[cfg(not(network_print))]
        Destination::Network => {}
    }
    let _ = ctx;
}

/// Lists the system's printer queues on a thread of its own.
#[cfg(not(target_arch = "wasm32"))]
fn spooler_discover() -> craft_ui::printing::Discover {
    Box::new(|| {
        let (sender, receiver) = std::sync::mpsc::channel();
        let _ = std::thread::Builder::new().name("print-discovery".into()).spawn(move || {
            let printers = craft_print::printers()
                .into_iter()
                .map(|p| craft_ui::printing::Printer { name: p.name, label: p.description, default: p.default })
                .collect();
            let _ = sender.send(printers);
        });
        receiver
    })
}

/// The job for a local queue: the person's settings, the title, and how the sheets are taken
/// (see [`PrintUi::local_scaling`]). `grayscale` is the driver hint; the PDF is gray itself.
#[cfg(not(target_arch = "wasm32"))]
pub fn local_job(settings: &craft_ui::printing::Settings, title: String, scaling: craft_print::Scaling) -> craft_print::Job {
    craft_print::Job {
        printer: Some(settings.printer.clone()),
        copies: settings.copies.clamp(1, 999),
        duplex: settings.duplex.map(|d| match d {
            craft_ui::printing::Duplex::Off => craft_print::Duplex::Off,
            craft_ui::printing::Duplex::LongEdge => craft_print::Duplex::LongEdge,
            craft_ui::printing::Duplex::ShortEdge => craft_print::Duplex::ShortEdge,
        }),
        grayscale: settings.grayscale,
        scaling,
        title,
        ..craft_print::Job::default()
    }
}

/// The spooler: Windows' queues, CUPS.
#[cfg(not(target_arch = "wasm32"))]
fn spooler_run(pdf: &[u8], job: &craft_print::Job) -> Result<String, String> {
    craft_print::submit(pdf, job).map_err(|e| e.to_string())
}

/// Makes the print-ready PDF with `pdf` and hands it to a system queue, on a thread of its own (the
/// UI thread never draws it). Workers are kept in `jobs` (a test keeps its own list) until
/// [`finish_pending_jobs`]: dropping the handle at exit could kill the spooler hand-over half way.
#[cfg(not(target_arch = "wasm32"))]
fn spooler_start(
    jobs: &'static Jobs,
    title: String,
    scaling: craft_print::Scaling,
    run: RunJob,
    settings: craft_ui::printing::Settings,
    pdf: impl FnOnce() -> Result<Vec<u8>, String> + Send + 'static,
) -> craft_ui::printing::Submission {
    let (sender, receiver) = std::sync::mpsc::channel();
    let handing_over = std::sync::Arc::new(std::sync::OnceLock::new());
    let since = std::sync::Arc::clone(&handing_over);
    let worker = std::thread::Builder::new().name("print-submit".into()).spawn(move || {
        let job = local_job(&settings, title, scaling);
        let sent = pdf().and_then(|pdf| {
            let _ = since.set(std::time::Instant::now());
            run(&pdf, &job)
        });
        let _ = sender.send(sent);
    });
    if let Ok(handle) = worker {
        let mut kept = jobs.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        kept.retain(|w| !w.handle.is_finished());
        kept.push(Worker { handle, handing_over });
    }
    receiver
}

/// A local print's worker: it draws the PDF, then hands it to the spooler (from `handing_over` on).
#[cfg(not(target_arch = "wasm32"))]
struct Worker {
    handle: std::thread::JoinHandle<()>,
    handing_over: std::sync::Arc<std::sync::OnceLock<std::time::Instant>>,
}

#[cfg(not(target_arch = "wasm32"))]
type Jobs = std::sync::Mutex<Vec<Worker>>;

#[cfg(not(target_arch = "wasm32"))]
static JOBS: Jobs = std::sync::Mutex::new(Vec::new());

/// How long closing the app waits for the print jobs of this session: each phase has its own limit,
/// so a slow drawing cannot use up the time the hand-over needs.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy, Debug)]
pub struct Deadlines {
    /// For drawing the PDF (FigCraft's own work), counted from when closing began. A large document
    /// takes a while; past this the job is dropped before it reached the spooler, so it was not printed.
    pub draw: std::time::Duration,
    /// For the hand-over (writing the PDF to the Windows spooler or CUPS), counted from when each job's
    /// hand-over began. A normal one takes a few seconds, a large job or a slow driver more; past this
    /// a stalled driver or spooler does not keep a window-less process alive, and whether the job
    /// reached the queue is unknown.
    pub hand_over: std::time::Duration,
}

/// The limits closing the app uses: 2 minutes to finish drawing, then 25 s for each hand-over.
#[cfg(not(target_arch = "wasm32"))]
pub const SHUTDOWN_DEADLINES: Deadlines = Deadlines { draw: std::time::Duration::from_secs(120), hand_over: std::time::Duration::from_secs(25) };

/// Wait for the print jobs still being drawn or handed to the spooler (call before the process
/// exits), within [`SHUTDOWN_DEADLINES`].
#[cfg(not(target_arch = "wasm32"))]
pub fn finish_pending_jobs() {
    finish_pending_jobs_within(SHUTDOWN_DEADLINES);
}

/// Like [`finish_pending_jobs`], within `deadlines` (it never blocks past them). Workers that finish
/// in time are joined; the others are left running (the process is about to exit) and logged with
/// what is known of their job: not printed (still drawing), or unknown (being handed over).
#[cfg(not(target_arch = "wasm32"))]
pub fn finish_pending_jobs_within(deadlines: Deadlines) {
    finish_jobs_within(&JOBS, deadlines);
}

/// What [`finish_jobs_within`] did with the workers: joined, left still drawing (their job was not
/// printed), and left handing over (their job may or may not have reached the queue).
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, PartialEq, Eq)]
struct Finished {
    joined: usize,
    unsent: usize,
    abandoned: usize,
}

#[cfg(not(target_arch = "wasm32"))]
fn finish_jobs_within(jobs: &Jobs, deadlines: Deadlines) -> Finished {
    let start = std::time::Instant::now();
    let mut running = std::mem::take(&mut *jobs.lock().unwrap_or_else(std::sync::PoisonError::into_inner));
    let mut joined = 0;
    // How long `worker` may still be waited for: its hand-over's time, or the drawing time.
    let left = |worker: &Worker| match worker.handing_over.get() {
        Some(since) => deadlines.hand_over.checked_sub(since.elapsed()),
        None => deadlines.draw.checked_sub(start.elapsed()),
    };
    loop {
        // Only a finished worker is joined, so this never blocks.
        let (done, still): (Vec<_>, Vec<_>) = running.into_iter().partition(|w| w.handle.is_finished());
        running = still;
        for worker in done {
            joined += 1;
            if worker.handle.join().is_err() {
                log::error!("the print worker stopped unexpectedly during shutdown");
            }
        }
        let Some(wait) = running.iter().filter_map(left).max() else { break };
        std::thread::sleep(wait.min(std::time::Duration::from_millis(10)));
    }
    let unsent = running.iter().filter(|w| w.handing_over.get().is_none()).count();
    let abandoned = running.len() - unsent;
    if unsent > 0 {
        log::warn!(
            "{unsent} print job(s) were still being prepared when FigCraft closed ({:.0} s passed); they were not sent to the printer",
            deadlines.draw.as_secs_f32()
        );
    }
    if abandoned > 0 {
        log::warn!(
            "{abandoned} print job(s) were still being handed to the system when FigCraft closed ({:.0} s passed); \
             they may or may not have reached the print queue, so check the queue before printing again",
            deadlines.hand_over.as_secs_f32()
        );
    }
    Finished { joined, unsent, abandoned }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dialog_opens_on_a4_and_maps_its_choices_to_the_layout() {
        let mut ui = PrintUi::default();
        assert_eq!(ui.media(), Some("iso_a4_210x297mm"));
        let fit = ui.fit().expect("a paper");
        assert_eq!((fit.paper, fit.margin, fit.scale, fit.orientation), ((595.28, 841.89), MARGIN, FitScale::Shrink, FitOrientation::Auto));
        ui.paper = Some(0);
        ui.scale = FitScale::Fill;
        ui.orientation = FitOrientation::Landscape;
        assert_eq!(ui.media(), Some("na_letter_8.5x11in"));
        assert_eq!(ui.fit().map(|f| (f.paper, f.scale, f.orientation)), Some(((612.0, 792.0), FitScale::Fill, FitOrientation::Landscape)));
        // Frame size: no paper, no layout, no media.
        ui.paper = None;
        assert!(ui.fit().is_none() && ui.media().is_none());
        ui.paper = Some(99);
        assert!(ui.fit().is_none() && ui.media().is_none(), "an index outside the table is no paper");
    }

    #[test]
    fn paper_names_map_to_the_sizes_printers_list() {
        assert_eq!(media_for_paper("A4"), Some("iso_a4_210x297mm"));
        assert_eq!(media_for_paper("US Letter"), Some("na_letter_8.5x11in"));
        assert_eq!(media_for_paper("ARCH A (9 x 12 in)"), None);
    }

    #[test]
    fn paper_names_in_words_are_catalog_keys() {
        for p in PAPERS {
            let iso = p.name.len() == 2 && p.name.starts_with('A');
            assert!(iso || crate::i18n::try_tr(p.name).is_some(), "{} is in no catalog", p.name);
        }
    }

    #[test]
    fn every_paper_is_portrait_and_names_a_media() {
        for p in PAPERS {
            assert!(p.short < p.long, "{}", p.name);
            assert!(!p.media.is_empty());
        }
    }

    // ---- one Printer list, Grayscale, and the paper of a local job (in-process fakes only) ----

    #[cfg(not(target_arch = "wasm32"))]
    mod dialog {
        use std::sync::{Arc, Mutex};

        use super::*;
        use crate::layers_drag_tests::Ui;
        use crate::live_tests::{flat, has_text};
        use craft_ui::printing::{Discover, Printer, Settings};
        use figcraft_engine::Session;

        /// Two queues (the second is the default), listed without asking the spooler.
        fn fake_queues() -> Discover {
            Box::new(|| {
                let (tx, rx) = std::sync::mpsc::channel();
                let _ = tx.send(vec![
                    Printer { name: "Office Laser".into(), label: String::new(), default: false },
                    Printer { name: "Front Desk".into(), label: String::new(), default: true },
                ]);
                rx
            })
        }

        /// What a test's fake spooler was handed: each test has its own, so tests running in parallel
        /// never see each other's jobs.
        type Got = Arc<Mutex<Vec<(Vec<u8>, craft_print::Job)>>>;

        /// A fake spooler that records what it is handed, and the record.
        fn recorder() -> (RunJob, Got) {
            let got: Got = Arc::default();
            let sink = Arc::clone(&got);
            let run: RunJob = Arc::new(move |pdf: &[u8], job: &craft_print::Job| {
                sink.lock().unwrap().push((pdf.to_vec(), job.clone()));
                Ok("fake".into())
            });
            (run, got)
        }

        fn listed() -> PrintUi {
            let mut p = PrintUi { discover: fake_queues(), run_job: recorder().0, ..PrintUi::default() };
            p.spooler.refresh(&p.discover);
            p.spooler.poll(&egui::Context::default());
            p.listed = true;
            p
        }

        fn shown(u: &mut Ui) -> Vec<egui::Shape> {
            flat(&u.frame_output(vec![]).shapes)
        }

        fn open_dialog() -> Ui {
            let mut u = Ui::new(Session::empty());
            u.app.ui.print.discover = fake_queues();
            u.app.ui.print.run_job = recorder().0;
            u.app.ui.print.open = true;
            u.frame(vec![]);
            u.frame(vec![]);
            u
        }

        #[test]
        fn the_list_has_the_real_queues_first_the_default_marked_and_the_network_entry_last() {
            let p = listed();
            let entries = p.entries();
            assert_eq!(entries.first(), Some(&Entry::System("Front Desk".into())), "the default queue leads");
            assert_eq!(entries.get(1), Some(&Entry::System("Office Laser".into())));
            assert_eq!(p.entry_label(&entries[0]), "Front Desk (default)");
            assert_eq!(p.entry_label(&entries[1]), "Office Laser");
            #[cfg(network_print)]
            {
                assert_eq!(entries.last(), Some(&Entry::Network));
                assert_eq!(p.entry_label(&Entry::Network), "Network printer…");
                assert_eq!(entries.len(), 3);
            }
            // The default is chosen when the list arrives.
            assert_eq!(p.selected(), Some(Entry::System("Front Desk".into())));
        }

        #[test]
        fn the_dialog_has_one_printer_list_and_no_destination_switch() {
            let mut u = open_dialog();
            let s = shown(&mut u);
            assert!(has_text(&s, "Printer:") && has_text(&s, "Front Desk (default)"), "the default queue is the choice");
            assert!(has_text(&s, "Copies:") && has_text(&s, "Grayscale"));
            for old in ["Print to", "A printer on this computer", "A network printer", "Print in black and white"] {
                assert!(!has_text(&s, old), "{old}");
            }
            assert!(!has_text(&s, "Query printer"), "the network section waits for its entry");
        }

        #[cfg(network_print)]
        #[test]
        fn choosing_the_network_entry_shows_the_network_section() {
            let mut u = open_dialog();
            let ctx = u.ctx.clone();
            u.app.ui.print.choose(&Entry::Network, &ctx);
            let s = shown(&mut u);
            assert!(has_text(&s, "Query printer"), "the address field's Query printer button");
            assert!(has_text(&s, "Network printer…"), "the list shows the entry it is on");
            assert!(!has_text(&s, "Copies:"), "the queue's own settings are not shown for a network printer");
            // Back to a queue: the local settings return and the network section goes.
            u.app.ui.print.choose(&Entry::System("Office Laser".into()), &ctx);
            let s = shown(&mut u);
            assert!(!has_text(&s, "Query printer") && has_text(&s, "Grayscale") && has_text(&s, "Office Laser"));
        }

        #[cfg(network_print)]
        #[test]
        fn a_queried_network_printer_becomes_its_own_entry_by_its_reported_name() {
            use craft_print::wsd::testing::{FakeConfig, FakePrinter, MemTransport};
            let mut p = listed();
            let ctx = egui::Context::default();
            let printer = FakePrinter::new(FakeConfig::default());
            p.net.set_transport(std::sync::Arc::new(MemTransport(printer.clone())));
            p.net.state.draft = craft_ui::printing::network::Draft::for_address("127.0.0.1:5357/printer");
            p.choose(&Entry::Network, &ctx);
            assert!(p.net.query_now(&ctx));
            for _ in 0..400 {
                p.net.state.poll(&ctx);
                if !p.net.state.draft.querying() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            p.remember_network_printer();
            p.remember_network_printer();
            assert_eq!(p.known.len(), 1, "once, however often it is noted");
            let name = p.known[0].name.clone();
            assert!(!name.is_empty());
            let entries = p.entries();
            assert_eq!(entries[entries.len() - 2], Entry::Known(0), "the printer sits before 'Network printer…'");
            assert_eq!(entries.last(), Some(&Entry::Network));
            assert_eq!(p.entry_label(&Entry::Known(0)), name);
            assert_eq!(p.selected(), Some(Entry::Known(0)));
            // Pick a queue, then the remembered printer: no retyping, the address and its answer are back.
            p.choose(&Entry::System("Office Laser".into()), &ctx);
            assert_eq!(p.destination, Destination::System);
            p.choose(&Entry::Known(0), &ctx);
            assert_eq!(p.destination, Destination::Network);
            assert_eq!(p.net.state.draft.url, "127.0.0.1:5357/printer");
            assert!(p.net.state.draft.printer().is_some());
            assert_eq!(printer.jobs(), 0, "reading only; nothing was printed");
        }

        #[test]
        fn grayscale_is_the_one_word_and_the_pdf_follows_the_choice() {
            let mut p = listed();
            assert!(!p.grayscale());
            // The network colour choice says Grayscale too, with its reason text.
            #[cfg(network_print)]
            {
                let labels = crate::network_glue::labels();
                assert_eq!((labels.color_color, labels.color_monochrome), ("Color", "Grayscale"), "the interface's US spelling");
                assert_eq!(labels.unsupported_color, "This printer only prints in grayscale.");
            }
            // A red frame.
            let mut doc = figcraft_doc::Document::new("Red");
            let page = doc.first_page().unwrap();
            let frame = doc.create(page, figcraft_doc::NodeKind::Frame, "F", 0.0, 0.0, 200.0, 100.0).unwrap();
            doc.get_mut(frame).unwrap().fills = vec![figcraft_color::Paint::solid(figcraft_color::Color::from_hex("FF0000").unwrap())];
            let fit = p.fit();
            let plan = |gray| figcraft_engine::cmd::file::print_plan(&doc, &[frame], fit, gray).unwrap().pdf;
            let colour = plan(p.grayscale());
            p.spooler.settings.grayscale = true;
            assert!(p.grayscale());
            let gray = plan(p.grayscale());
            // (figcraft-pdf's tests read the colour operators; here: the dialog's choice reaches the PDF.)
            assert_ne!(colour, gray, "ticking Grayscale changes the PDF that is sent");
            assert_eq!(colour, plan(false));
            assert_eq!(gray, plan(true));
            // The queue is still asked for monochrome as the driver hint.
            assert!(local_job(&p.spooler.settings, "Red".into(), p.local_scaling()).grayscale);
            // A network printer's Color setting is the choice when that printer is chosen.
            #[cfg(network_print)]
            {
                p.spooler.settings.grayscale = false;
                p.destination = Destination::Network;
                assert!(!p.grayscale());
                p.net.state.draft.color = Some(craft_ui::printing::network::ColorMode::Monochrome);
                assert!(p.grayscale());
            }
        }

        #[test]
        fn a_slide_or_custom_size_job_goes_on_the_queues_own_paper_shrunk_to_fit() {
            let mut p = listed();
            // The opening A4 is nobody's choice: no paper is demanded of the queue.
            assert_eq!(p.local_scaling(), craft_print::Scaling::ShrinkToFit);
            p.paper = None; // Frame size: a 13.33 x 7.50 in slide, an artboard
            assert_eq!(p.local_scaling(), craft_print::Scaling::ShrinkToFit);
            let job = local_job(&Settings { printer: "Front Desk".into(), ..Settings::default() }, "Deck".into(), p.local_scaling());
            assert_eq!((job.scaling, job.printer.as_deref()), (craft_print::Scaling::ShrinkToFit, Some("Front Desk")));
            assert!(job.options.is_empty(), "no paper option is sent for the job");
        }

        #[test]
        fn a_paper_the_person_picked_is_demanded_exactly() {
            let mut p = listed();
            p.paper = Some(0);
            p.paper_chosen = true;
            assert_eq!(p.local_scaling(), craft_print::Scaling::Exact);
            // ... but not once they go back to the frame's own size.
            p.paper = None;
            assert_eq!(p.local_scaling(), craft_print::Scaling::ShrinkToFit);
        }

        #[test]
        fn the_job_the_spooler_gets_has_the_scaling_the_dialog_chose() {
            let (run, got) = recorder();
            let mut p = PrintUi { run_job: run, ..listed() };
            p.paper = None;
            p.spooler.settings.grayscale = true;
            let rx =
                spooler_start(&JOBS, "Slides".into(), p.local_scaling(), p.run_job.clone(), p.spooler.settings.clone(), || Ok(b"%PDF fake".to_vec()));
            assert_eq!(rx.recv().unwrap(), Ok("fake".into()));
            let seen = got.lock().unwrap();
            let (pdf, job) = seen.last().expect("the spooler was handed the job");
            assert_eq!(pdf, b"%PDF fake");
            assert_eq!((job.scaling, job.grayscale, job.title.as_str()), (craft_print::Scaling::ShrinkToFit, true, "Slides"));
            assert_eq!(job.printer.as_deref(), Some("Front Desk"));
            drop(seen);
            // A PDF that cannot be drawn (on the worker) is the job's failure; the queue is handed nothing.
            let rx =
                spooler_start(&JOBS, "Slides".into(), p.local_scaling(), p.run_job.clone(), p.spooler.settings.clone(), || Err("no frames".into()));
            assert_eq!(rx.recv().unwrap(), Err("no frames".into()));
            assert_eq!(got.lock().unwrap().len(), 1);
            finish_pending_jobs();
        }

        static STALLED: Jobs = Mutex::new(Vec::new());

        #[test]
        fn closing_the_app_does_not_wait_for_a_stalled_spooler_but_still_collects_finished_hand_overs() {
            use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
            let handed = Arc::new(AtomicUsize::new(0));
            let exited = Arc::new(AtomicBool::new(false));
            let (release, held) = std::sync::mpsc::channel::<()>();
            let held = Mutex::new(held);
            let (count, flag) = (Arc::clone(&handed), Arc::clone(&exited));
            // One job blocks (submitted first, so the next submit keeps it listed); the other completes inside the spooler call until released.
            let run: RunJob = Arc::new(move |pdf: &[u8], _job: &craft_print::Job| {
                if pdf == b"stall" {
                    let _ = held.lock().unwrap().recv();
                    flag.store(true, SeqCst);
                } else {
                    count.fetch_add(1, SeqCst);
                }
                Ok("fake".into())
            });
            let submit = |pdf: &'static [u8], settings| {
                spooler_start(&STALLED, "Job".into(), craft_print::Scaling::ShrinkToFit, Arc::clone(&run), settings, move || Ok(pdf.to_vec()))
            };
            let settings = listed().spooler.settings.clone();
            let _stalled = submit(b"stall", settings.clone());
            assert_eq!(submit(b"%PDF ok", settings).recv().unwrap(), Ok("fake".into()));
            assert_eq!(STALLED.lock().unwrap().len(), 2);

            let deadline = std::time::Duration::from_millis(300);
            let start = std::time::Instant::now();
            let done = finish_jobs_within(&STALLED, Deadlines { draw: deadline, hand_over: deadline });
            let took = start.elapsed();
            assert!(took < deadline * 2 + std::time::Duration::from_secs(5), "waited on a stalled spooler: {took:?}");
            assert_eq!(done, Finished { joined: 1, unsent: 0, abandoned: 1 }, "the finished hand-over is collected, the stalled one left");
            assert_eq!(handed.load(SeqCst), 1);
            assert!(STALLED.lock().unwrap().is_empty());

            // Let the stalled worker go so no thread outlives the test.
            release.send(()).unwrap();
            let start = std::time::Instant::now();
            while !exited.load(SeqCst) && start.elapsed() < std::time::Duration::from_secs(5) {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            assert!(exited.load(SeqCst), "the released worker did not finish");
        }

        static SLOW_DRAW: Jobs = Mutex::new(Vec::new());

        #[test]
        fn closing_the_app_waits_for_a_slow_drawing_and_still_hands_the_job_over() {
            let (run, got) = recorder();
            let settings = listed().spooler.settings.clone();
            // The drawing takes longer than a whole hand-over is allowed: the hand-over's time starts after it.
            let slow = || {
                std::thread::sleep(std::time::Duration::from_millis(400));
                Ok(b"%PDF slow".to_vec())
            };
            let rx = spooler_start(&SLOW_DRAW, "Big".into(), craft_print::Scaling::ShrinkToFit, run, settings, slow);
            let deadlines = Deadlines { draw: std::time::Duration::from_secs(10), hand_over: std::time::Duration::from_millis(100) };
            assert_eq!(finish_jobs_within(&SLOW_DRAW, deadlines), Finished { joined: 1, unsent: 0, abandoned: 0 });
            assert_eq!(rx.recv().unwrap(), Ok("fake".into()));
            assert_eq!(got.lock().unwrap().len(), 1, "the job reached the spooler before the app closed");
        }

        static ENDLESS_DRAW: Jobs = Mutex::new(Vec::new());

        #[test]
        fn closing_the_app_gives_up_on_a_drawing_past_its_limit_and_says_the_job_was_not_sent() {
            let (run, got) = recorder();
            let settings = listed().spooler.settings.clone();
            let (release, held) = std::sync::mpsc::channel::<()>();
            let rx = spooler_start(&ENDLESS_DRAW, "Huge".into(), craft_print::Scaling::ShrinkToFit, run, settings, move || {
                let _ = held.recv();
                Err("released".into())
            });
            let deadline = std::time::Duration::from_millis(200);
            let start = std::time::Instant::now();
            let done = finish_jobs_within(&ENDLESS_DRAW, Deadlines { draw: deadline, hand_over: std::time::Duration::from_secs(60) });
            assert!(start.elapsed() < deadline + std::time::Duration::from_secs(5));
            assert_eq!(done, Finished { joined: 0, unsent: 1, abandoned: 0 });
            assert!(got.lock().unwrap().is_empty(), "nothing reached the spooler");
            // Let the worker go so no thread outlives the test.
            release.send(()).unwrap();
            assert_eq!(rx.recv().unwrap(), Err("released".into()));
        }

        /// A frame with one hyperlinked word (`None` without a font on this machine).
        fn linked_doc() -> Option<(figcraft_doc::Document, figcraft_doc::NodeId)> {
            use figcraft_doc::{NodeKind, StyleRun, TextData};
            let mut d = figcraft_doc::Document::new("Links");
            let page = d.first_page()?;
            let f = d.create(page, NodeKind::Frame, "F", 0.0, 0.0, 300.0, 100.0).ok()?;
            let mut td = TextData::new("Read the docs here");
            td.style.font_size = 20.0;
            let mut linked = td.style.clone();
            linked.link = Some("https://example.com/figcraft".into());
            td.runs = vec![StyleRun { start: 9, end: 13, style: linked }];
            let t = d.create(f, NodeKind::Text(td), "T", 10.0, 10.0, 280.0, 40.0).ok()?;
            d.get_mut(t).ok()?.fills = vec![figcraft_color::Paint::solid(figcraft_color::Color::BLACK)];
            let (layout, _) = figcraft_text::layout_node(d.node(t)?)?;
            (!layout.glyphs.is_empty()).then_some((d, f))
        }

        #[test]
        fn a_hyperlinked_design_reaches_the_spooler_without_links_on_the_queues_paper_and_on_a_chosen_one() {
            let Some((doc, frame)) = linked_doc() else { return };
            let mut p = listed();
            for (paper, chosen) in [(None, false), (Some(0), true)] {
                let (run, got) = recorder();
                p.run_job = run;
                p.paper = paper;
                p.paper_chosen = chosen;
                for gray in [false, true] {
                    p.spooler.settings.grayscale = gray;
                    let job = Prepared::new(&doc, vec![frame], p.fit(), p.grayscale()).unwrap();
                    let rx =
                        spooler_start(&JOBS, "Links".into(), p.local_scaling(), p.run_job.clone(), p.spooler.settings.clone(), move || job.pdf());
                    assert_eq!(rx.recv().unwrap(), Ok("fake".into()));
                }
                finish_pending_jobs();
                let got = got.lock().unwrap();
                assert_eq!(got.len(), 2);
                for (pdf, _) in got.iter() {
                    let s = String::from_utf8_lossy(pdf);
                    assert!(s.starts_with("%PDF"));
                    for k in ["/Annots", "/Link", "/URI"] {
                        assert!(!s.contains(k), "{k} in the PDF handed to the spooler (paper {paper:?})");
                    }
                }
            }
        }

        /// The app with a document of one frame per size, side by side, and the dialog's queues listed.
        fn app_with_frames(sizes: &[(f64, f64)]) -> Ui {
            let mut doc = figcraft_doc::Document::new("Sheets");
            let page = doc.first_page().unwrap();
            let mut x = 0.0;
            for &(w, h) in sizes {
                doc.create(page, figcraft_doc::NodeKind::Frame, "F", x, 0.0, w, h).unwrap();
                x += w + 100.0;
            }
            let mut u = Ui::new(Session::with_document(doc));
            u.app.ui.print = listed();
            u
        }

        #[test]
        fn print_while_a_job_is_being_sent_hands_the_spooler_nothing() {
            let mut u = app_with_frames(&[(200.0, 100.0)]);
            let ctx = u.ctx.clone();
            let (run, got) = recorder();
            u.app.ui.print.run_job = run;
            // A job is on its way to the spooler.
            let (sending, receiver) = std::sync::mpsc::channel();
            assert!(u.app.ui.print.spooler.begin(receiver).is_ok() && u.app.ui.print.spooler.busy());
            send(&mut u.app, &ctx);
            finish_pending_jobs();
            assert!(got.lock().unwrap().is_empty(), "a second job reached the spooler while the first was being sent");
            assert_eq!(u.app.ui.toast.as_ref().map(|(text, _)| text.as_str()), Some("A print job is already being sent."));
            // Once that job is done, Print sends.
            sending.send(Ok("first".into())).unwrap();
            u.app.ui.print.spooler.poll(&ctx);
            assert!(!u.app.ui.print.spooler.busy());
            send(&mut u.app, &ctx);
            finish_pending_jobs();
            assert_eq!(got.lock().unwrap().len(), 1);
        }

        #[cfg(network_print)]
        #[test]
        fn print_to_a_network_printer_that_cannot_take_the_job_is_refused_before_anything_is_laid_out() {
            // No frames at all: had the job been laid out first, the toast would say there is nothing to print.
            let mut u = app_with_frames(&[]);
            let ctx = u.ctx.clone();
            u.app.ui.print.choose(&Entry::Network, &ctx);
            send(&mut u.app, &ctx);
            let toast = u.app.ui.toast.as_ref().map(|(text, _)| text.as_str());
            assert_eq!(toast, Some("Query the printer, then tick the confirmation box before sending."));
            assert!(!u.app.ui.print.net.state.draft.running());
        }

        /// The media a network printer (in memory) is asked for when the frames of `sizes` are printed
        /// with this paper choice.
        #[cfg(network_print)]
        fn network_media_sent(sizes: &[(f64, f64)], paper: Option<usize>, chosen: bool) -> Option<String> {
            use craft_print::wsd::testing::{FakeConfig, FakePrinter, MemTransport};
            let mut u = app_with_frames(sizes);
            let ctx = u.ctx.clone();
            let media = vec!["iso_a4_210x297mm", "na_letter_8.5x11in", "na_legal_8.5x14in"];
            let printer = FakePrinter::new(FakeConfig { media, ..FakeConfig::default() });
            let p = &mut u.app.ui.print;
            (p.paper, p.paper_chosen) = (paper, chosen);
            p.net.set_transport(Arc::new(MemTransport(printer.clone())));
            p.net.state.draft = craft_ui::printing::network::Draft::for_address("127.0.0.1:5357/printer");
            p.choose(&Entry::Network, &ctx);
            assert!(p.net.query_now(&ctx));
            let settle = |p: &mut PrintUi, busy: fn(&PrintUi) -> bool| {
                for _ in 0..400 {
                    p.net.state.poll(&ctx);
                    if !busy(p) {
                        return;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                panic!("timed out");
            };
            settle(p, |p| p.net.state.draft.querying());
            p.net.state.draft.confirmed = true;
            send(&mut u.app, &ctx);
            settle(&mut u.app.ui.print, |p| p.net.state.draft.running());
            let ticket = printer.job(1).expect("the printer got the job").ticket;
            let (_, rest) = ticket.split_once("<wprt:MediaSizeName")?;
            let (_, rest) = rest.split_once('>')?;
            rest.split_once('<').map(|(media, _)| media.to_owned())
        }

        #[cfg(network_print)]
        #[test]
        fn a_network_job_names_the_paper_its_sheets_are_laid_out_on() {
            let letter = (612.0, 792.0);
            // The sheets are A4, chosen or not: the printer is asked for A4, not left on its own paper.
            assert_eq!(network_media_sent(&[letter], Some(A4), false).as_deref(), Some("iso_a4_210x297mm"));
            assert_eq!(network_media_sent(&[letter], Some(A4), true).as_deref(), Some("iso_a4_210x297mm"));
            assert_eq!(network_media_sent(&[letter], Some(1), true).as_deref(), Some("na_legal_8.5x14in"));
            // Frame size: the frames' own paper when they all are one (either way up), else none.
            assert_eq!(network_media_sent(&[letter, letter], None, true).as_deref(), Some("na_letter_8.5x11in"));
            assert_eq!(network_media_sent(&[letter, (792.0, 612.0)], None, true).as_deref(), Some("na_letter_8.5x11in"));
            assert_eq!(network_media_sent(&[letter, (595.28, 841.89)], None, true), None);
            assert_eq!(network_media_sent(&[(500.0, 500.0)], None, true), None);
        }

        #[test]
        fn sheet_sizes_map_to_the_dialogs_papers_either_way_up() {
            assert_eq!(media_for_points(612.0, 792.0), Some("na_letter_8.5x11in"));
            assert_eq!(media_for_points(1224.0, 792.0), Some("na_ledger_11x17in"));
            assert_eq!(media_for_points(596.0, 842.0), Some("iso_a4_210x297mm"));
            assert_eq!(media_for_points(600.0, 800.0), None);
            let mut p = PrintUi { paper: None, ..PrintUi::default() };
            assert_eq!(p.network_media(&[]), None);
            p.paper = Some(A4);
            assert_eq!(p.network_media(&[(612.0, 792.0)]), Some("iso_a4_210x297mm"), "the sheets are A4, chosen or not");
        }
    }
}
