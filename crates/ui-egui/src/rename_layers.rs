//! Rename layers from their content, in the window (`object.renameFromContent` with a model
//! connected). The command hands over the layers it found; the window keeps which of them may
//! change, asks the connected model for names on a thread of its own (a request per
//! [`CHUNK`] layers, with no tools and outside the Agent tab's conversation, so the composer's
//! draft, attachments, mentions and versions setting are left alone), keeps only names for those
//! layers, and applies them all with one `object.renameFromContent {names}`: one undo step.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use serde_json::{Map, Value, json};

use crate::FigApp;
use crate::i18n::{tr, trf};

/// Most layers one request to the model describes.
pub(crate) const CHUNK: usize = 150;
/// A name the model gives is cut to this many characters (as the command cuts it).
const MAX_NAME: usize = 120;

const SYSTEM: &str = "You name the layers of a design file after their content. Answer with one JSON object and nothing else.";

/// A rename waiting for the model's names.
pub(crate) struct Job {
    /// The file the layers are in (`DocState::uid`).
    doc: u64,
    /// The layers the command was run on.
    roots: Vec<u64>,
    /// The layers the rule lets change, when the request was made.
    eligible: BTreeSet<u64>,
    result: Receiver<Result<BTreeMap<u64, String>, String>>,
    cancel: Arc<AtomicBool>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

/// The layers marked for renaming in the command's description of them.
pub(crate) fn eligible(layers: &[Value]) -> BTreeSet<u64> {
    layers.iter().filter(|l| l["rename"] == json!(true)).filter_map(|l| l["id"].as_u64()).collect()
}

/// The requests the layers take: [`CHUNK`] layers each, in layer order, leaving out a part with
/// nothing to rename. Every layer to rename is in one of them.
pub(crate) fn chunks(layers: &[Value]) -> Vec<&[Value]> {
    layers.chunks(CHUNK).filter(|c| c.iter().any(|l| l["rename"] == json!(true))).collect()
}

/// What the model is asked for one part of the layers.
pub(crate) fn prompt(layers: &[Value]) -> String {
    let listed = Value::Array(layers.to_vec());
    format!(
        "Give each layer below with \"rename\": true a short descriptive name for what it is or does, read from its kind, its \
text, its children (the layers whose \"parent\" is its id), its parent and the component an instance comes from: for \
example \"Sign-in card\", \"Price\", \"Primary button\", \"Avatar\". Write the names in the language of the layers' text. \
Layers with \"rename\": false keep their names and are here only as context. Answer with one JSON object and nothing \
else: each key the id of a layer with \"rename\": true, as a string, each value its new name.\nLayers: {listed}"
    )
}

/// The names in the model's answer for the layers of `wanted`; anything else in it is dropped.
pub(crate) fn parse_names(answer: &str, wanted: &BTreeSet<u64>) -> BTreeMap<u64, String> {
    let (Some(start), Some(end)) = (answer.find('{'), answer.rfind('}')) else { return BTreeMap::new() };
    let Some(object) = answer.get(start..=end).and_then(|s| serde_json::from_str::<Map<String, Value>>(s).ok()) else {
        return BTreeMap::new();
    };
    object
        .iter()
        .filter_map(|(k, v)| {
            let id = k.trim().parse::<u64>().ok().filter(|id| wanted.contains(id))?;
            let name: String = v.as_str()?.trim().chars().take(MAX_NAME).collect();
            (!name.is_empty()).then_some((id, name))
        })
        .collect()
}

/// The command found layers to rename and a model is connected: ask the model for their names.
pub(crate) fn start(app: &mut FigApp, data: &Value) {
    if app.chat.rename_job.is_some() {
        app.toast(tr("Layers are already being renamed."));
        return;
    }
    let Some(provider) = app.chat.agents.active().filter(|p| p.ready()).cloned() else {
        app.toast(tr("Connect an AI model in the Agent tab to rename layers from their content."));
        return;
    };
    let layers: Vec<Value> = data["layers"].as_array().cloned().unwrap_or_default();
    let eligible = eligible(&layers);
    let (Some(doc), false) = (data["doc"].as_u64(), eligible.is_empty()) else { return };
    let roots: Vec<u64> = data["ids"].as_array().into_iter().flatten().filter_map(Value::as_u64).collect();
    let requests: Vec<String> = chunks(&layers).into_iter().map(prompt).collect();
    let (tx, result) = channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let (thread_cancel, wanted, wake) = (cancel.clone(), eligible.clone(), app.ui_context.clone());
    let spawned = std::thread::Builder::new().name("rename-layers".into()).spawn(move || {
        let mut names = BTreeMap::new();
        let mut outcome = Ok(());
        for request in &requests {
            match figcraft_agent::complete(&provider, SYSTEM, request, &thread_cancel) {
                Ok(answer) => names.extend(parse_names(&answer, &wanted)),
                Err(e) => {
                    outcome = Err(e);
                    break;
                }
            }
        }
        let _ = tx.send(outcome.map(|()| names));
        if let Some(ctx) = wake {
            ctx.request_repaint();
        }
    });
    if let Err(e) = spawned {
        app.toast(trf("Can't rename the layers: {error}", &[("error", &e)]));
        return;
    }
    let n = eligible.len();
    app.chat.rename_job = Some(Job { doc, roots, eligible, result, cancel });
    app.toast(trf("Asking the model to name the layers ({n})…", &[("n", &n)]));
}

/// Each frame: apply the names once the model has answered.
pub(crate) fn poll(app: &mut FigApp) {
    let Some(job) = &app.chat.rename_job else { return };
    let result = match job.result.try_recv() {
        Ok(r) => r,
        Err(TryRecvError::Empty) => return,
        Err(TryRecvError::Disconnected) => Err(tr("the request stopped unexpectedly").to_string()),
    };
    let Some(job) = app.chat.rename_job.take() else { return };
    match result {
        Err(e) => app.toast(trf("Can't rename the layers: {error}", &[("error", &e)])),
        Ok(names) => apply(app, &job, names),
    }
}

fn apply(app: &mut FigApp, job: &Job, names: BTreeMap<u64, String>) {
    if app.session.ds().map(|d| d.uid).ok() != Some(job.doc) {
        app.toast(tr("Another file is in front now: the layers were not renamed."));
        return;
    }
    let names: Map<String, Value> =
        names.into_iter().filter(|(id, _)| job.eligible.contains(id)).map(|(id, name)| (id.to_string(), Value::String(name))).collect();
    if names.is_empty() {
        app.toast(tr("The model gave no names for these layers."));
        return;
    }
    if let Some(v) = app.run("object.renameFromContent", json!({"ids": job.roots, "names": names})) {
        let n = v["renamed"].as_array().map_or(0, Vec::len);
        app.toast(trf("Layers renamed: {n}", &[("n", &n)]));
    }
}
