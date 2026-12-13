//! Rename layers from their content, in the window (`object.renameFromContent` with a model
//! connected). The command hands over the layers it found; the window keeps which of them may
//! change, asks the connected model for names on a thread of its own (a request per
//! [`CHUNK`] layers, after asking, per part of that size, for a short phrase for each layer to
//! rename about what it holds there that its own request misses; with no tools and outside the Agent tab's conversation, so the composer's
//! draft, attachments, mentions and versions setting are left alone), keeps only names for those
//! layers, and applies them all with one `object.renameFromContent {names}`: one undo step.
//!
//! Only an API-key connection is asked: a command-line agent runs with its own setup's tools
//! (`figcraft_agent::answers_without_tools`). An answer that isn't the JSON asked for, leaves out a
//! layer of its request or gives one back its default name is asked for once more; when that one
//! falls short too, nothing is renamed. Names that arrive while a gesture on the canvas (a drag, a
//! resize) is under way wait for it to end, so they make an undo step of their own; names that
//! arrive in Inspect are dropped.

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
    /// The layers the rule lets change, when the request was made, each with its lasting token
    /// (`Node::guid`): a layer that took one's id meanwhile is not renamed for it.
    eligible: BTreeMap<u64, String>,
    result: Receiver<Result<BTreeMap<u64, String>, String>>,
    /// The model's answer, kept while a gesture on the canvas is under way.
    pub(crate) answer: Option<Result<BTreeMap<u64, String>, String>>,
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
text, its children (the layers whose \"parent\" is its id), what it \"contains\" (text and components inside it, \
nearest first) and \"alsoContains\" (summaries of more of what is inside it, from layers not listed here), its parent and the \
component an instance comes from: for \
example \"Sign-in card\", \"Price\", \"Primary button\", \"Avatar\". Write the names in the language of the layers' text. \
Layers with \"rename\": false keep their names and are here only as context. Answer with one JSON object and nothing \
else: each key the id of a layer with \"rename\": true, as a string, each value its new name.\nLayers: {listed}"
    )
}

/// The requests the layers take ([`chunks`]): for each, what the model is asked and the layers it
/// must name. Each layer to rename carries a summary of what is inside it ([`contents`]), so a
/// container is named from its contents even where they fall in another request, and the
/// summaries of the parts of the selection inside it that no request lists (`summaries`, by
/// layer: [`summarize`]), so nothing it holds is left out of every request.
pub(crate) fn requests(layers: &[Value], summaries: &BTreeMap<u64, Vec<String>>) -> Vec<(String, BTreeSet<u64>)> {
    let mut children: BTreeMap<u64, Vec<&Value>> = BTreeMap::new();
    for l in layers {
        if let Some(parent) = l["parent"].as_u64() {
            children.entry(parent).or_default().push(l);
        }
    }
    chunks(layers)
        .into_iter()
        .map(|c| {
            let listed: Vec<Value> = c
                .iter()
                .map(|l| {
                    let mut l = l.clone();
                    let Some(id) = l["id"].as_u64().filter(|_| l["rename"] == json!(true)) else { return l };
                    let inside = contents(&children, id);
                    if let Some(o) = l.as_object_mut() {
                        if !inside.is_empty() {
                            o.insert("contains".into(), json!(inside));
                        }
                        if let Some(further) = summaries.get(&id).filter(|s| !s.is_empty()) {
                            o.insert("alsoContains".into(), json!(further));
                        }
                    }
                    l
                })
                .collect();
            (prompt(&listed), eligible(c))
        })
        .collect()
}

/// A summary of a part of the selection is cut to this many characters.
const SUMMARY_CHARS: usize = 200;

/// What the model is asked about one part of the layers: for each layer to rename in `wanted`
/// (keyed by its id), a phrase about the layers of the part it holds that its own request misses.
fn context_prompt(layers: &[Value], wanted: &BTreeMap<u64, Vec<u64>>) -> String {
    let listed = Value::Array(layers.to_vec());
    let wanted: Map<String, Value> = wanted.iter().map(|(id, held)| (id.to_string(), json!(held))).collect();
    format!(
        "The layers below are part of a design whose other layers are being named after their content. \"Summarize\" maps \
the id of a layer being named, which is not listed here, to the ids of layers below that it holds. For each of its keys, \
say in one short phrase, at most twenty words, what the layers it lists show, quoting the text that tells the most about \
them (a call to action, a heading, a label that stands out), in the language of the layers' text. Describe only the layers \
listed for that key, nothing else below. Answer with one JSON object and nothing else: each key of \"Summarize\", as a \
string, each value its phrase.\nSummarize: {}\nLayers: {listed}",
        Value::Object(wanted)
    )
}

/// What a layer tells about the layers holding it: its text (overrides in instances included),
/// the component an instance comes from, or a name given by hand, in that order of weight (the
/// tier, 0 to 2), whole: a summary cuts it to [`CONTENT_CHARS`].
fn entry(l: &Value) -> Option<(usize, String)> {
    match (l["text"].as_str(), l["component"].as_str()) {
        (Some(t), _) if !t.trim().is_empty() => Some((0, t.trim().to_string())),
        (_, Some(c)) => Some((1, format!("instance of {c}"))),
        _ if l["rename"] == json!(false) => l["name"].as_str().map(|n| (2, n.to_string())),
        _ => None,
    }
}

/// Most layers to rename one context request asks phrases for.
pub(crate) const SUMMARY_KEYS: usize = 20;
/// Most layer ids one context request lists under them.
pub(crate) const SUMMARY_IDS: usize = 600;

/// What the model is asked to sum up the layers each layer to rename holds that the request
/// naming it ([`requests`]) neither lists nor carries in its summary ([`contents`]): one request
/// per [`CHUNK`] layers, whether or not that part renames layers too, with nothing to ask for a
/// part every layer to rename already sees in full. Each layer to rename gets a phrase about what
/// it holds only; layers to rename that hold the very same layers of a part (frames nested in one
/// another) share one, asked once. A part's phrases are split over requests of at most
/// [`SUMMARY_KEYS`] phrases and [`SUMMARY_IDS`] listed ids, each listing only the layers its
/// phrases are about. A request's second half maps each key the answer must have to the layers to
/// rename its phrase is for.
pub(crate) fn context_requests(layers: &[Value]) -> Vec<(String, BTreeMap<u64, Vec<u64>>)> {
    let parent: BTreeMap<u64, u64> = layers.iter().filter_map(|l| Some((l["id"].as_u64()?, l["parent"].as_u64()?))).collect();
    let part: BTreeMap<u64, usize> = layers.iter().enumerate().filter_map(|(i, l)| Some((l["id"].as_u64()?, i / CHUNK))).collect();
    let renamed = eligible(layers);
    let mut children: BTreeMap<u64, Vec<&Value>> = BTreeMap::new();
    for l in layers {
        if let Some(up) = l["parent"].as_u64() {
            children.entry(up).or_default().push(l);
        }
    }
    // What each layer to rename's own summary quotes, whole.
    let mut summed: BTreeMap<u64, BTreeSet<String>> = BTreeMap::new();
    let mut out = Vec::new();
    for (k, c) in layers.chunks(CHUNK).enumerate() {
        // Layer to rename -> the layers of this part it holds that its request misses.
        let mut wanted: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
        for l in c {
            let (Some(id), Some((_, e))) = (l["id"].as_u64(), entry(l)) else { continue };
            let (mut at, mut seen) = (id, BTreeSet::from([id]));
            while let Some(&up) = parent.get(&at) {
                if !seen.insert(up) {
                    break;
                }
                if renamed.contains(&up) && part.get(&up) != Some(&k) {
                    let known = summed.entry(up).or_insert_with(|| summary(&children, up).into_iter().map(|(_, full)| full).collect());
                    if !known.contains(&e) {
                        wanted.entry(up).or_default().push(id);
                    }
                }
                at = up;
            }
        }
        // The same layers held -> the layers to rename holding them, which share a phrase.
        let mut shared: BTreeMap<Vec<u64>, Vec<u64>> = BTreeMap::new();
        for (up, held) in wanted {
            shared.entry(held).or_default().push(up);
        }
        let mut batch: Vec<(Vec<u64>, Vec<u64>)> = Vec::new();
        let flush = |batch: &mut Vec<(Vec<u64>, Vec<u64>)>, out: &mut Vec<(String, BTreeMap<u64, Vec<u64>>)>| {
            if batch.is_empty() {
                return;
            }
            let asked: BTreeSet<u64> = batch.iter().flat_map(|(held, _)| held.iter().copied()).collect();
            let listed: Vec<Value> = c.iter().filter(|l| l["id"].as_u64().is_some_and(|id| asked.contains(&id))).cloned().collect();
            let keys: BTreeMap<u64, Vec<u64>> = batch.iter().map(|(held, ups)| (ups[0], held.clone())).collect();
            let phrases_for: BTreeMap<u64, Vec<u64>> = batch.drain(..).map(|(_, ups)| (ups[0], ups)).collect();
            out.push((context_prompt(&listed, &keys), phrases_for));
        };
        for (held, ups) in shared {
            let ids = batch.iter().map(|(h, _)| h.len()).sum::<usize>();
            if batch.len() >= SUMMARY_KEYS || (!batch.is_empty() && ids + held.len() > SUMMARY_IDS) {
                flush(&mut batch, &mut out);
            }
            batch.push((held, ups));
        }
        flush(&mut batch, &mut out);
    }
    out
}

/// The phrases in an answer to a [`context_requests`] prompt for the layers of `wanted`, when it
/// gives every one of them one, each cut to [`SUMMARY_CHARS`]; `None` otherwise.
pub(crate) fn parse_summaries(answer: &str, wanted: &BTreeSet<u64>) -> Option<BTreeMap<u64, String>> {
    let summaries = parse_object(answer, wanted, SUMMARY_CHARS);
    (summaries.len() == wanted.len()).then_some(summaries)
}

/// Every part's phrases ([`context_requests`]), asked with `ask`, gathered by the layer to rename
/// each is about (every layer sharing it). An answer that leaves one out is asked for once more;
/// when that one falls short too, or a request fails, the whole rename fails.
pub(crate) fn summarize(
    parts: &[(String, BTreeMap<u64, Vec<u64>>)],
    mut ask: impl FnMut(&str) -> Result<String, String>,
) -> Result<BTreeMap<u64, Vec<String>>, String> {
    let mut summaries: BTreeMap<u64, Vec<String>> = BTreeMap::new();
    for (request, phrases_for) in parts {
        let wanted: BTreeSet<u64> = phrases_for.keys().copied().collect();
        let mut answered = None;
        for _ in 0..2 {
            answered = parse_summaries(&ask(request)?, &wanted);
            if answered.is_some() {
                break;
            }
        }
        let Some(part) = answered else {
            return Err(tr("the model's answer left out some of the layers; nothing was renamed").to_string());
        };
        for (key, summary) in part {
            for id in phrases_for.get(&key).into_iter().flatten() {
                summaries.entry(*id).or_default().push(summary.clone());
            }
        }
    }
    Ok(summaries)
}

/// Most entries in a layer's summary of its contents.
const CONTENTS: usize = 12;
/// Each entry of the summary is cut to this many characters.
const CONTENT_CHARS: usize = 60;

/// What the layer `id` holds, at most [`CONTENTS`] entries, each once, nearest first: the text of
/// its text layers (in its instances too: their overrides), which says the most, then the
/// components its instances come from, then names given by hand, in whatever room is left. The
/// whole selection is read, so text in a part of it no request names still reaches the model.
fn contents(children: &BTreeMap<u64, Vec<&Value>>, id: u64) -> Vec<String> {
    summary(children, id).into_iter().map(|(cut, _)| cut).collect()
}

/// [`contents`], each entry with the whole of what it was cut from ([`entry`]), so a later layer
/// whose text only starts the same can be told apart from the one the summary quotes.
fn summary(children: &BTreeMap<u64, Vec<&Value>>, id: u64) -> Vec<(String, String)> {
    // Text, components, hand-given names.
    let mut tiers: [Vec<(String, String)>; 3] = Default::default();
    let mut listed = BTreeSet::new();
    let mut queue: std::collections::VecDeque<u64> = [id].into();
    let mut seen = BTreeSet::from([id]);
    'walk: while let Some(at) = queue.pop_front() {
        for l in children.get(&at).into_iter().flatten() {
            if let Some((tier, full)) = entry(l) {
                let cut: String = full.chars().take(CONTENT_CHARS).collect();
                if tiers[tier].len() < CONTENTS && listed.insert(cut.clone()) {
                    tiers[tier].push((cut, full));
                }
            }
            // Enough text: nothing further away would make the cut.
            if tiers[0].len() >= CONTENTS {
                break 'walk;
            }
            if let Some(child) = l["id"].as_u64()
                && seen.insert(child)
            {
                queue.push_back(child);
            }
        }
    }
    tiers.into_iter().flatten().take(CONTENTS).collect()
}

/// The names the layers to rename have now.
pub(crate) fn current_names(layers: &[Value]) -> BTreeMap<u64, String> {
    layers
        .iter()
        .filter(|l| l["rename"] == json!(true))
        .filter_map(|l| Some((l["id"].as_u64()?, l["name"].as_str().unwrap_or_default().trim().to_string())))
        .collect()
}

/// The names in an answer to a request for `wanted`, when it gives every one of them a new name;
/// `None` for an answer that isn't the JSON asked for, leaves a layer out or gives one back the
/// default name it has (`current`).
pub(crate) fn complete_names(answer: &str, wanted: &BTreeSet<u64>, current: &BTreeMap<u64, String>) -> Option<BTreeMap<u64, String>> {
    let names = parse_names(answer, wanted);
    let renamed = names.iter().filter(|(id, name)| current.get(id) != Some(*name)).count();
    (renamed == wanted.len()).then_some(names)
}

/// Every request's names, asked with `ask`. A request whose answer falls short ([`complete_names`])
/// is asked once more; when that answer falls short too, or a request fails, the whole rename
/// fails and nothing of it is kept.
pub(crate) fn ask_all(
    requests: &[(String, BTreeSet<u64>)],
    current: &BTreeMap<u64, String>,
    mut ask: impl FnMut(&str) -> Result<String, String>,
) -> Result<BTreeMap<u64, String>, String> {
    let mut names = BTreeMap::new();
    for (request, wanted) in requests {
        let mut answered = None;
        for _ in 0..2 {
            answered = complete_names(&ask(request)?, wanted, current);
            if answered.is_some() {
                break;
            }
        }
        let Some(part) = answered else {
            return Err(tr("the model's answer left out some of the layers; nothing was renamed").to_string());
        };
        names.extend(part);
    }
    Ok(names)
}

/// The names in the model's answer for the layers of `wanted`; anything else in it is dropped.
pub(crate) fn parse_names(answer: &str, wanted: &BTreeSet<u64>) -> BTreeMap<u64, String> {
    parse_object(answer, wanted, MAX_NAME)
}

/// The non-empty strings, cut to `max` characters, under the ids of `wanted` in the JSON object of
/// an answer; anything else in it is dropped.
fn parse_object(answer: &str, wanted: &BTreeSet<u64>, max: usize) -> BTreeMap<u64, String> {
    let (Some(start), Some(end)) = (answer.find('{'), answer.rfind('}')) else { return BTreeMap::new() };
    let Some(object) = answer.get(start..=end).and_then(|s| serde_json::from_str::<Map<String, Value>>(s).ok()) else {
        return BTreeMap::new();
    };
    object
        .iter()
        .filter_map(|(k, v)| {
            let id = k.trim().parse::<u64>().ok().filter(|id| wanted.contains(id))?;
            let name: String = v.as_str()?.trim().chars().take(max).collect();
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
    let eligible: BTreeMap<u64, String> =
        eligible(&layers).into_iter().filter_map(|id| Some((id, data["guids"][id.to_string()].as_str()?.to_string()))).collect();
    let (Some(doc), false) = (data["doc"].as_u64(), eligible.is_empty()) else { return };
    let roots: Vec<u64> = data["ids"].as_array().into_iter().flatten().filter_map(Value::as_u64).collect();
    let (context, current) = (context_requests(&layers), current_names(&layers));
    let (tx, result) = channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let (thread_cancel, wake) = (cancel.clone(), app.ui_context.clone());
    let spawned = std::thread::Builder::new().name("rename-layers".into()).spawn(move || {
        let mut ask = |request: &str| figcraft_agent::complete(&provider, SYSTEM, request, &thread_cancel);
        // First what the parts no request lists hold, then the names, with those summaries.
        let outcome = summarize(&context, &mut ask).and_then(|summaries| ask_all(&requests(&layers, &summaries), &current, &mut ask));
        let _ = tx.send(outcome);
        if let Some(ctx) = wake {
            ctx.request_repaint();
        }
    });
    if let Err(e) = spawned {
        app.toast(trf("Can't rename the layers: {error}", &[("error", &e)]));
        return;
    }
    let n = eligible.len();
    app.chat.rename_job = Some(Job { doc, roots, eligible, result, answer: None, cancel });
    app.toast(trf("Asking the model to name the layers ({n})…", &[("n", &n)]));
}

/// Each frame: apply the names once the model has answered and no gesture on the canvas is under
/// way (applied in the middle of one, they would join its undo step).
pub(crate) fn poll(app: &mut FigApp) {
    let Some(job) = &mut app.chat.rename_job else { return };
    if job.answer.is_none() {
        job.answer = match job.result.try_recv() {
            Ok(r) => Some(r),
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Some(Err(tr("the request stopped unexpectedly").to_string())),
        };
    }
    if app.session.ds().is_ok_and(|d| d.interaction.is_some()) {
        return;
    }
    let Some(mut job) = app.chat.rename_job.take() else { return };
    let Some(result) = job.answer.take() else { return };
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
    // Switched to Inspect while the model was answering: Developer Mode doesn't edit.
    if app.ui.right_tab == crate::RightTab::Inspect && !figcraft_engine::devinspect::dev_mode_allows("object.renameFromContent") {
        app.toast(tr("Developer Mode only inspects: the layers were not renamed."));
        return;
    }
    // Only the layers asked about: a layer that took one's id meanwhile has another token.
    let still = |id: u64| {
        let guid = app.session.doc().ok().and_then(|d| d.node(figcraft_doc::NodeId(id)).map(|n| n.guid.to_string()));
        guid.is_some() && job.eligible.get(&id) == guid.as_ref()
    };
    let names: Map<String, Value> = names.into_iter().filter(|(id, _)| still(*id)).map(|(id, name)| (id.to_string(), Value::String(name))).collect();
    if names.is_empty() {
        app.toast(tr("The model gave no names for these layers."));
        return;
    }
    // A layer selected then deleted meanwhile drops out; the others are still renamed.
    let roots: Vec<u64> =
        job.roots.iter().copied().filter(|id| app.session.doc().is_ok_and(|d| d.node(figcraft_doc::NodeId(*id)).is_some())).collect();
    if roots.is_empty() {
        app.toast(tr("The model gave no names for these layers."));
        return;
    }
    if let Some(v) = app.run("object.renameFromContent", json!({"ids": roots, "names": names})) {
        let n = v["renamed"].as_array().map_or(0, Vec::len);
        app.toast(trf("Layers renamed: {n}", &[("n", &n)]));
    }
}
