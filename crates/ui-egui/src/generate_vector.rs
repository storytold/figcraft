//! Generate an icon or vector from a description, in the window (`vector.generate` with a model
//! connected). The command hands over the description and where the drawing goes; the window asks
//! the connected model for SVG on a thread of its own (with no tools and outside the Agent tab's
//! conversation, so the composer's draft and attachments are left alone), then imports the answer
//! with one `vector.generate {svg}`: one undo step, refused with the importer's reason when the
//! markup can't be read.
//!
//! Only an API-key connection is asked: a command-line agent runs with its own setup's tools
//! (`figcraft_agent::answers_without_tools`). A drawing that arrives while a gesture on the canvas
//! (a drag, a resize) is under way waits for it to end, so it makes an undo step of its own; one
//! that arrives in Inspect, or when another file is in front, is dropped.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use figcraft_engine::cmd::edit::generate_vector::{DEFAULT_SIZE, import_problem, svg_markup};
use serde_json::{Value, json};

use crate::FigApp;
use crate::i18n::{tr, tr_noop, trf};

const COMMAND: &str = "vector.generate";

const SYSTEM: &str = "You draw icons and simple vector illustrations as SVG. Answer with one SVG document and nothing else.";

/// The grid the model draws on, in SVG units: the one icons are usually drawn on, whatever size
/// the result is placed at.
const GRID: f64 = 24.0;
/// The stroke weight asked for on the grid when no weight is given.
const GRID_STROKE: f64 = 2.0;

/// A drawing waiting for the model's answer.
pub(crate) struct Job {
    /// The file it goes into (`DocState::uid`).
    doc: u64,
    /// The command's request: the description, size, stroke weight and place.
    request: Value,
    result: Receiver<Result<String, String>>,
    /// The model's answer, kept while a gesture on the canvas is under way.
    answer: Option<Result<String, String>>,
    cancel: Arc<AtomicBool>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

/// What the model is asked for `prompt`, drawn on the [`GRID`] with strokes `stroke` wide at a
/// placed size of `size` (the weight is asked for in grid units).
pub(crate) fn request_text(prompt: &str, size: f64, stroke: Option<f64>) -> String {
    let weight = stroke.map_or(GRID_STROKE, |w| w * GRID / size.max(f64::EPSILON));
    let weight = (weight.clamp(0.05, GRID / 2.0) * 100.0).round() / 100.0;
    format!(
        "Draw this as an icon: {prompt}\n\n\
         Rules:\n\
         - One <svg> element with xmlns=\"http://www.w3.org/2000/svg\", viewBox=\"0 0 {g} {g}\", width=\"{g}\" and height=\"{g}\".\n\
         - Use only <g>, <path>, <circle>, <ellipse>, <rect>, <line>, <polyline> and <polygon>. No text, images, gradients, filters, masks, clip paths, styles, scripts or links.\n\
         - Draw with strokes, not filled outlines: fill=\"none\", stroke=\"#000000\", stroke-width=\"{weight}\", stroke-linecap=\"round\", stroke-linejoin=\"round\". Fill only small solid details such as dots.\n\
         - Keep it simple and clear at {size}px, inside the viewBox with a margin of about 2 units.\n\
         - Answer with the SVG only.",
        g = GRID,
        size = size.round(),
    )
}

/// Why an answer the model was cut off in at its length limit isn't placed: that, and what the
/// importer says is wrong with the SVG it began, when it began one.
pub(crate) fn cut_short(answer: &str) -> String {
    match svg_markup(answer).and_then(import_problem) {
        Some(problem) => format!("{}: {problem}", figcraft_agent::CUT_SHORT),
        None => figcraft_agent::CUT_SHORT.to_string(),
    }
}

/// The command found a description and a model is connected: ask the model for the drawing.
pub(crate) fn start(app: &mut FigApp, data: &Value) {
    if app.chat.vector_job.is_some() {
        app.toast_tr(|| tr("A vector is already being generated."));
        return;
    }
    let Some(provider) = app.chat.agents.active().filter(|p| p.ready()).cloned() else {
        app.toast_tr(|| tr("Connect an AI model in the Agent tab to generate vectors."));
        return;
    };
    let (Some(doc), Some(prompt)) = (data["doc"].as_u64(), data["prompt"].as_str()) else { return };
    let size = data["size"].as_f64().unwrap_or(DEFAULT_SIZE);
    let text = request_text(prompt, size, data["stroke"].as_f64());
    let (tx, result) = channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let (thread_cancel, wake) = (cancel.clone(), app.ui_context.clone());
    let spawned = std::thread::Builder::new().name("generate-vector".into()).spawn(move || {
        // Sized as the Agent tab sizes its requests: by the limits the endpoint reports for the model.
        let provider = figcraft_agent::sized_for_requests(&provider, SYSTEM);
        let answer = match figcraft_agent::complete_partial(&provider, SYSTEM, &text, &thread_cancel) {
            Ok((answer, false)) => Ok(answer),
            // Cut off at the model's length limit: never placed, with what the importer says of it.
            Ok((answer, true)) => Err(cut_short(&answer)),
            Err(e) => Err(e),
        };
        let _ = tx.send(answer);
        if let Some(ctx) = wake {
            ctx.request_repaint();
        }
    });
    if let Err(e) = spawned {
        app.toast_tr(|| trf("Can't generate the vector: {error}", &[("error", &e)]));
        return;
    }
    app.chat.vector_job = Some(Job { doc, request: data.clone(), result, answer: None, cancel });
    app.toast_tr(|| tr("Asking the model to draw it…"));
}

/// Each frame: place the drawing once the model has answered and no gesture on the canvas is under
/// way (placed in the middle of one, it would join its undo step).
pub(crate) fn poll(app: &mut FigApp) {
    let Some(job) = &mut app.chat.vector_job else { return };
    if job.answer.is_none() {
        job.answer = match job.result.try_recv() {
            Ok(r) => Some(r),
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Some(Err(tr_noop("the request stopped unexpectedly").to_string())),
        };
    }
    if app.session.ds().is_ok_and(|d| d.interaction.is_some()) {
        return;
    }
    let Some(mut job) = app.chat.vector_job.take() else { return };
    let Some(result) = job.answer.take() else { return };
    match result {
        Err(e) => app.toast_tr(|| trf("Can't generate the vector: {error}", &[("error", &tr(&e))])),
        Ok(answer) => place(app, &job, &answer),
    }
}

/// The command's parameters that import `answer` where the request said (whatever is selected or
/// shown now), with `exists` telling which layers are still in the file; or why it can't be.
pub(crate) fn import_params(request: &Value, answer: &str, exists: impl Fn(u64) -> bool) -> Result<Value, String> {
    let svg = svg_markup(answer).ok_or_else(|| tr_noop("the model's answer held no SVG drawing").to_string())?;
    let mut params = json!({"prompt": request["prompt"], "svg": svg, "size": request["size"]});
    if request["stroke"].is_number() {
        params["stroke"] = request["stroke"].clone();
    }
    let still = |key: &str| request[key].as_u64().filter(|id| exists(*id));
    if let Some(parent) = still("parent") {
        params["parent"] = json!(parent);
        params["x"] = request["x"].clone();
        params["y"] = request["y"].clone();
    } else if let Some(page) = still("page") {
        // The frame it was to go in was deleted meanwhile: the middle of the view, on its page.
        params["parent"] = json!(page);
    }
    if let Some(o) = params.as_object_mut() {
        o.retain(|_, v| !v.is_null());
    }
    Ok(params)
}

fn place(app: &mut FigApp, job: &Job, answer: &str) {
    if app.session.ds().map(|d| d.uid).ok() != Some(job.doc) {
        app.toast_tr(|| tr("Another file is in front now: the vector was not placed."));
        return;
    }
    // Switched to Inspect while the model was answering: Developer Mode doesn't edit.
    if app.ui.right_tab == crate::RightTab::Inspect && !figcraft_engine::devinspect::dev_mode_allows(COMMAND) {
        app.toast_tr(|| tr("Developer Mode only inspects: the vector was not placed."));
        return;
    }
    let exists = |id: u64| app.session.doc().is_ok_and(|d| d.node(figcraft_doc::NodeId(id)).is_some());
    match import_params(&job.request, answer, exists) {
        Err(e) => app.toast_tr(|| trf("Can't generate the vector: {error}", &[("error", &tr(&e))])),
        Ok(params) => {
            if let Some(result) = app.run(COMMAND, params) {
                // Only now is a description typed in the composer used up: after a failure it stays
                // there to try again. A newer draft is left alone.
                if job.request["prompt"].as_str().is_some_and(|p| app.chat.draft.trim() == p) {
                    app.chat.draft.clear();
                }
                app.toast_tr(|| placed(&result));
            }
        }
    }
}

/// What placing a drawing tells the person, from the command's result: that it is placed, and what
/// the importer couldn't keep of it (`notes`), so a partial drawing is said to be one.
pub(crate) fn placed(result: &Value) -> String {
    let notes: Vec<&str> = result["notes"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if notes.is_empty() {
        tr("Vector placed: select a shape inside it and press Enter to edit its points.").to_string()
    } else {
        trf("Vector placed, but not all of the drawing came in: {notes}", &[("notes", &notes.join("; "))])
    }
}
