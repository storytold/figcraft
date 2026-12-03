//! Frame layout belongs to FigCraft. The shared print panel and spooler handle system queues.

use craft_print::spool::Spool;
use craft_print::ui::{Destination, Duplex, Feedback, State};
use craft_print::{Job, Scaling};
use egui::{Context, Id, Ui};
use figcraft_doc::NodeId;
use figcraft_engine::cmd::file::{print_plan, printable_frames};
use figcraft_pdf::{Fit, FitOrientation, FitScale};

use crate::FigApp;
use crate::i18n::{tr, tr_noop, trf};

struct Paper {
    label: &'static str,
    points: (f64, f64),
    media: &'static str,
}

const PAPERS: &[Paper] = &[
    Paper { label: tr_noop("US Letter"), points: (612.0, 792.0), media: "na_letter_8.5x11in" },
    Paper { label: tr_noop("US Legal"), points: (612.0, 1008.0), media: "na_legal_8.5x14in" },
    Paper { label: tr_noop("Tabloid"), points: (792.0, 1224.0), media: "na_ledger_11x17in" },
    Paper { label: "A3", points: (841.89, 1190.55), media: "iso_a3_297x420mm" },
    Paper { label: "A4", points: (595.28, 841.89), media: "iso_a4_210x297mm" },
    Paper { label: "A5", points: (419.53, 595.28), media: "iso_a5_148x210mm" },
];

const A4: usize = 4;
const MARGIN: f64 = 18.0;

struct Draft {
    document: u64,
    page: NodeId,
    viewport: egui::ViewportId,
    previous_focus: Option<Option<Id>>,
}

pub(crate) struct PrintUi {
    spool: Spool,
    discover: craft_print::ui::Discover,
    state: State,
    draft: Option<Draft>,
    selection: bool,
    paper: Option<usize>,
    paper_chosen: bool,
    orientation: FitOrientation,
    scale: FitScale,
    error: Option<String>,
}

impl PrintUi {
    pub(crate) fn new(spool: Spool) -> Self {
        Self {
            discover: spool.discoverer(),
            spool,
            state: State::default(),
            draft: None,
            selection: false,
            paper: Some(A4),
            paper_chosen: false,
            orientation: FitOrientation::Auto,
            scale: FitScale::Shrink,
            error: None,
        }
    }

    fn paper(&self) -> Option<&'static Paper> {
        PAPERS.get(self.paper?)
    }

    fn fit(&self) -> Option<Fit> {
        self.paper().map(|paper| Fit { paper: paper.points, orientation: self.orientation, scale: self.scale, margin: MARGIN })
    }

    fn uses_native_queue(&self) -> bool {
        // The browser owns printer selection. Keep the desktop queue widgets and their
        // translations out of the web binary even though the spool uses dynamic dispatch.
        cfg!(not(target_arch = "wasm32")) && self.spool.chooses_printer()
    }

    fn ready(&self) -> bool {
        if self.uses_native_queue() { self.state.ready() } else { !self.state.busy() }
    }

    fn job(&self, title: &str) -> Option<Job> {
        let settings = &self.state.settings;
        if !self.ready() {
            return None;
        }
        if !self.uses_native_queue() {
            return Some(Job { title: title.to_owned(), grayscale: settings.grayscale, grey_pages: settings.grayscale, ..Default::default() });
        }
        let Destination::Printer(printer) = &settings.destination else { return None };
        let paper = self.paper().filter(|_| self.paper_chosen);
        Some(Job {
            printer: Some(printer.clone()),
            copies: settings.copies,
            collate: settings.collate,
            duplex: settings.duplex.and_then(|duplex| match duplex {
                Duplex::Off => Some(craft_print::Duplex::Off),
                Duplex::LongEdge => Some(craft_print::Duplex::LongEdge),
                Duplex::ShortEdge => Some(craft_print::Duplex::ShortEdge),
                _ => None,
            }),
            scaling: if paper.is_some() { Scaling::Exact } else { Scaling::ShrinkToFit },
            grayscale: settings.grayscale,
            grey_pages: settings.grayscale,
            title: title.to_owned(),
            options: paper.into_iter().map(|paper| ("media".into(), paper.media.into())).collect(),
            ..Default::default()
        })
    }

    fn submit(&mut self, doc: &figcraft_doc::Document, frames: &[NodeId]) {
        let Some(job) = self.job(&doc.name) else { return };
        self.error = None;
        match print_plan(doc, frames, self.fit(), job.grayscale) {
            Ok(plan) => {
                let receipt = self.spool.submit(plan.pdf, job);
                let _ = self.state.begin(receipt);
            }
            Err(error) => self.error = Some(error.to_string()),
        }
    }
}

impl FigApp {
    /// Cancel jobs that are still waiting and let sending jobs finish handing off to the spooler.
    pub fn finish_printing(&self) {
        if let Some(printing) = &self.printing {
            printing.spool.shutdown();
        }
    }
}

pub(crate) fn request(app: &mut FigApp) {
    let Ok(document) = app.session.ds() else { return };
    let Some(printing) = &mut app.printing else {
        app.toast(tr("System printing is unavailable. Export the frames to PDF to print them."));
        return;
    };
    let viewport = crate::windows::viewport(app.windows.current);
    if printing.draft.as_ref().is_some_and(|draft| (draft.document, draft.page, draft.viewport) == (document.uid, document.page, viewport)) {
        return;
    }
    printing.draft = Some(Draft { document: document.uid, page: document.page, viewport, previous_focus: None });
    printing.error = None;
    if printing.uses_native_queue() {
        printing.state.refresh(&printing.discover);
    }
}

pub(crate) fn is_open(app: &FigApp, ctx: &Context) -> bool {
    app.printing.as_ref().and_then(|printing| printing.draft.as_ref()).is_some_and(|draft| draft.viewport == ctx.viewport_id())
}

pub(crate) fn show(app: &mut FigApp, ctx: &Context) {
    let Some(printing) = &mut app.printing else { return };
    let was_busy = printing.state.busy();
    printing.state.poll(ctx);
    let message = printing.state.message.as_ref().map(|message| feedback(message, printing.uses_native_queue()));
    if printing.draft.is_none() {
        if was_busy
            && !printing.state.busy()
            && let Some(message) = message
        {
            app.toast(message);
        }
        return;
    }
    let Some(draft) = &mut printing.draft else { return };
    if draft.viewport != ctx.viewport_id() {
        return;
    }
    let Ok(document) = app.session.ds() else {
        close(printing, ctx);
        return;
    };
    if (draft.document, draft.page) != (document.uid, document.page) {
        close(printing, ctx);
        return;
    }
    let first_frame = draft.previous_focus.is_none();
    let previous_focus = ctx.memory(|memory| memory.focused());
    let all = printable_frames(&document.doc, document.page, None);
    let selected = printable_frames(&document.doc, document.page, Some(&document.selection));
    if selected.is_empty() {
        printing.selection = false;
    }
    let response = egui::Modal::new(Id::unique("figcraft_print")).show(ctx, |ui| {
        ui.set_width((ui.ctx().content_rect().width() - 32.0).clamp(0.0, 440.0));
        ui.heading(tr("Print"));
        ui.add_enabled_ui(!printing.state.busy(), |ui| layout(ui, printing, all.len(), selected.len()));
        if printing.uses_native_queue() {
            printing.state.run(ui, &printing.discover);
        } else {
            ui.add_enabled_ui(!printing.state.busy(), |ui| ui.checkbox(&mut printing.state.settings.grayscale, tr("Grayscale")));
        }
        if let Some(error) = &printing.error {
            ui.label(trf("Could not prepare printing: {error}", &[("error", error)]));
        } else if let Some(message) = &message {
            ui.label(message);
        }
        let frames = if printing.selection { &selected } else { &all };
        ui.horizontal(|ui| {
            let close = ui.button(tr("Close"));
            if first_frame && ui.is_visible() {
                if let Some(draft) = &mut printing.draft {
                    draft.previous_focus = Some(previous_focus);
                }
                close.request_focus();
            }
            let send = ui.add_enabled(!frames.is_empty() && printing.ready(), egui::Button::new(tr("Print")));
            (close.clicked(), send.clicked())
        })
        .inner
    });
    let (dismiss, submit) = response.inner;
    if submit {
        printing.submit(&document.doc, if printing.selection { &selected } else { &all });
    }
    if dismiss || response.should_close() {
        close(printing, ctx);
    }
    if was_busy
        && !printing.state.busy()
        && let Some(message) = message
    {
        app.toast(message);
    }
}

fn close(printing: &mut PrintUi, ctx: &Context) {
    if let Some(focus) = printing.draft.take().and_then(|draft| draft.previous_focus.flatten()) {
        ctx.memory_mut(|memory| memory.request_focus(focus));
    }
}

fn layout(ui: &mut Ui, printing: &mut PrintUi, all: usize, selected: usize) {
    ui.label(tr("What to print"));
    ui.radio_value(&mut printing.selection, false, trf("Every frame on this page ({n})", &[("n", &all)]));
    ui.add_enabled_ui(selected > 0, |ui| {
        ui.radio_value(&mut printing.selection, true, trf("The selected frames ({n})", &[("n", &selected)]));
    });
    egui::Grid::new("figcraft_print_layout").num_columns(2).show(ui, |ui| {
        let paper = printing.paper;
        let paper_label = printing.paper().map_or_else(|| tr("Frame size"), |paper| tr(paper.label));
        let label = ui.label(tr("Paper"));
        egui::ComboBox::from_id_salt("paper")
            .selected_text(paper_label)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut printing.paper, None, tr("Frame size"));
                for (i, paper) in PAPERS.iter().enumerate() {
                    if ui.selectable_value(&mut printing.paper, Some(i), tr(paper.label)).clicked() {
                        printing.paper_chosen = true;
                    }
                }
            })
            .response
            .labelled_by(label.id);
        if printing.paper != paper {
            printing.paper_chosen = printing.paper.is_some();
        }
        ui.end_row();

        let has_paper = printing.paper.is_some();
        choice_row(
            ui,
            "orientation",
            tr("Orientation"),
            &mut printing.orientation,
            &[
                (FitOrientation::Auto, tr("Automatic (by the frame's shape)")),
                (FitOrientation::Portrait, tr("Portrait")),
                (FitOrientation::Landscape, tr("Landscape")),
            ],
            has_paper,
        );
        choice_row(
            ui,
            "scale",
            tr("Scale"),
            &mut printing.scale,
            &[(FitScale::Shrink, tr("Actual size, shrunk to fit when larger")), (FitScale::Fill, tr("Fit to the page"))],
            has_paper,
        );
    });
}

fn choice_row<T: Copy + PartialEq>(ui: &mut Ui, id: &str, label: &str, value: &mut T, choices: &[(T, &str)], enabled: bool) {
    let response = ui.label(label);
    let shown = choices.iter().find(|(choice, _)| *choice == *value).map_or("", |(_, label)| *label);
    ui.add_enabled_ui(enabled, |ui| {
        egui::ComboBox::from_id_salt(id)
            .selected_text(shown)
            .show_ui(ui, |ui| {
                for (choice, label) in choices {
                    ui.selectable_value(value, *choice, *label);
                }
            })
            .response
            .labelled_by(response.id);
    });
    ui.end_row();
}

fn feedback(feedback: &Feedback, native_queue: bool) -> String {
    match feedback {
        Feedback::FindingPrinters => tr("Finding printers…").to_owned(),
        Feedback::NoPrinters => tr("No printers were found.").to_owned(),
        Feedback::DiscoveryFailed => tr("Printer discovery stopped.").to_owned(),
        Feedback::Submitting => tr("Submitting print job…").to_owned(),
        Feedback::Submitted(_) if !native_queue => tr("The PDF is ready to print.").to_owned(),
        Feedback::Submitted(_) => tr("Print job submitted.").to_owned(),
        Feedback::Failed(error) => trf("Print failed: {error}", &[("error", error)]),
        Feedback::WorkerStopped => tr("The print worker stopped.").to_owned(),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use craft_print::spool::{Pending, SpoolBackend};
    use serde_json::json;

    use super::*;
    use crate::live_tests::{Harness, text_center, texts};

    #[derive(Default)]
    struct Queue(Mutex<Vec<(Vec<u8>, Job)>>);

    impl SpoolBackend for Queue {
        fn printers(&self) -> Option<Vec<craft_print::Printer>> {
            Some(vec![craft_print::Printer { name: "queue-id".into(), description: "Test printer".into(), default: true, two_sided: Some(true) }])
        }

        fn prepare(&self, pdf: Vec<u8>, job: Job) -> Pending {
            self.0.lock().unwrap().push((pdf, job));
            Pending { cancel: Box::new(|| false), run: Box::new(|| Ok("test job".into())), waits_after_cancel: false }
        }
    }

    #[derive(Default)]
    struct Browser {
        attempts: std::sync::atomic::AtomicUsize,
        accepted: Mutex<Vec<(Vec<u8>, Job)>>,
    }

    impl SpoolBackend for Browser {
        fn chooses_printer(&self) -> bool {
            false
        }

        fn printers(&self) -> Option<Vec<craft_print::Printer>> {
            panic!("browser printing must never enumerate system printers")
        }

        fn prepare(&self, pdf: Vec<u8>, job: Job) -> Pending {
            let refused = self.attempts.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0;
            if !refused {
                self.accepted.lock().unwrap().push((pdf, job));
            }
            Pending {
                cancel: Box::new(|| false),
                run: Box::new(move || if refused { Err(craft_print::Error::Spool("popup blocked".into())) } else { Ok(String::new()) }),
                waits_after_cancel: false,
            }
        }
    }

    #[test]
    fn browser_print_retries_the_selected_frame_without_a_native_queue() {
        let browser = Arc::new(Browser::default());
        let (mut h, _) = Harness::new();
        h.app.printing = Some(PrintUi::new(Spool::with_backend(Arc::new(craft_host::InlineJobs), browser.clone())));
        for x in [0, 300] {
            h.app.session.execute("frame.create", &json!({"x": x, "y": 0, "width": 200, "height": 120})).unwrap();
        }
        let selected = h.app.session.selection();
        crate::menus::invoke(&mut h.app, "file.print");
        let shapes = h.frames(3);
        h.click(text_center(&shapes, "The selected frames (1)"));
        let shapes = h.frames(2);
        h.click(text_center(&shapes, "Grayscale"));
        let click_print = |h: &mut Harness| {
            let shapes = h.frames(2);
            let (_, pos, size) = texts(&shapes).into_iter().rfind(|(text, _, _)| text == "Print").expect("Print button");
            h.click(pos + size / 2.0);
            h.frames(2);
        };
        click_print(&mut h);
        assert!(is_open(&h.app, &h.ctx));
        assert!(matches!(h.app.printing.as_ref().unwrap().state.message.as_ref(), Some(Feedback::Failed(error)) if error.contains("popup blocked")));
        assert!(browser.accepted.lock().unwrap().is_empty());
        click_print(&mut h);
        let jobs = browser.accepted.lock().unwrap();
        let [(pdf, job)] = jobs.as_slice() else { panic!("expected exactly one accepted browser PDF") };
        assert_eq!(String::from_utf8_lossy(pdf).matches("/MediaBox[").count(), 1);
        assert!(job.printer.is_none());
        assert!(job.grayscale && job.grey_pages);
        assert_eq!(h.app.session.selection(), selected);
    }

    #[test]
    fn the_print_dialog_submits_only_the_selected_frames() {
        let queue = Arc::new(Queue::default());
        let (mut h, _) = Harness::new();
        h.app.printing = Some(PrintUi::new(Spool::with_backend(Arc::new(craft_host::InlineJobs), queue.clone())));
        for x in [0, 300] {
            h.app.session.execute("frame.create", &json!({"x": x, "y": 0, "width": 200, "height": 120})).unwrap();
        }
        assert_eq!(h.app.session.selection().len(), 1);

        crate::menus::invoke(&mut h.app, "file.print");
        let shapes = h.frames(3);
        assert!(is_open(&h.app, &h.ctx));
        assert!(queue.0.lock().unwrap().is_empty(), "the menu only opens Print");
        h.click(text_center(&shapes, "The selected frames (1)"));
        {
            let printing = h.app.printing.as_mut().unwrap();
            printing.paper = Some(0);
            printing.paper_chosen = true;
            printing.state.settings.copies = 2;
            printing.state.settings.grayscale = true;
            printing.state.settings.duplex = Some(Duplex::LongEdge);
        }
        let shapes = h.frames(2);
        let (_, pos, size) = texts(&shapes).into_iter().rfind(|(text, _, _)| text == "Print").expect("Print button");
        h.click(pos + size / 2.0);
        h.frames(2);

        let jobs = queue.0.lock().unwrap();
        let [(pdf, job)] = jobs.as_slice() else { panic!("expected one queue submission") };
        assert_eq!(String::from_utf8_lossy(pdf).matches("/MediaBox[").count(), 1);
        assert_eq!(job.printer.as_deref(), Some("queue-id"));
        assert_eq!(job.copies, 2);
        assert_eq!(job.duplex, Some(craft_print::Duplex::LongEdge));
        assert_eq!(job.options, [("media".to_owned(), "na_letter_8.5x11in".to_owned())]);
        assert!(job.grayscale && job.grey_pages);

        h.frame(vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        assert!(!is_open(&h.app, &h.ctx));
        assert_eq!(h.app.session.selection().len(), 1, "Escape closes Print without deselecting the canvas");
    }
}
