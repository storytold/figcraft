//! Rename layers from their content, in the window (`object.renameFromContent` with a model
//! connected). The command hands over the layers it found; the window keeps which of them may
//! change, asks the connected model for names on a thread of its own (requests of at most
//! [`CHUNK`] layers, each sized for the model's [`Budget`], after asking, per part, for a short
//! phrase for each layer to rename about what it holds there that its own request misses; with no
//! tools and outside the Agent tab's conversation, so the composer's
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
use crate::i18n::{tr, tr_noop, trf};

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

/// What one request to the connected model may hold, in tokens as [`tokens`] estimates them: what
/// it reads (`input`: its context window, less the room its answer and the system prompt take) and
/// what it writes (`output`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Budget {
    pub(crate) input: usize,
    pub(crate) output: usize,
}

impl Budget {
    /// The limits of a connection: its context window and the longest answer it is asked for.
    pub(crate) fn of(provider: &figcraft_agent::Provider) -> Self {
        let output = provider.output_limit.map_or(provider.max_tokens, |o| o.min(provider.max_tokens)) as usize;
        let input = (provider.context_window as usize).saturating_sub(output).saturating_sub(tokens(SYSTEM));
        Budget { input, output }
    }
}

impl Default for Budget {
    /// The limits a connection has until it is told others.
    fn default() -> Self {
        Self::of(&figcraft_agent::Provider::new("", figcraft_agent::ApiKind::OpenAiCompletions, ""))
    }
}

/// An estimate, on the safe side, of the tokens text takes: one for every three ASCII characters
/// (tokenizers fit about four) and one for every other character.
pub(crate) fn tokens(s: &str) -> usize {
    let (ascii, other) = s.chars().fold((0usize, 0usize), |(a, o), c| if c.is_ascii() { (a + 1, o) } else { (a, o + 1) });
    ascii.div_ceil(3) + other
}

/// What the model is expected to write for one layer's name, in tokens.
const NAME_TOKENS: usize = 50;
/// What it is expected to write for one phrase about what a layer holds.
const PHRASE_TOKENS: usize = 100;
/// The room a naming request keeps for a layer that may be given phrases: one phrase of
/// [`SUMMARY_CHARS`], quoted, in any script, and its number.
pub(crate) const PHRASE_ROOM: usize = SUMMARY_CHARS + 40;
/// A summary of a part of the selection is cut to this many characters.
const SUMMARY_CHARS: usize = 200;
/// Most layers to rename one context request asks phrases for.
pub(crate) const SUMMARY_KEYS: usize = 20;
/// Most layer ids one context request lists under them.
pub(crate) const SUMMARY_IDS: usize = 600;

/// The layers by their links: each one's parent and children.
struct Tree<'a> {
    parent: BTreeMap<u64, u64>,
    children: BTreeMap<u64, Vec<&'a Value>>,
}

impl<'a> Tree<'a> {
    fn new(layers: &'a [Value]) -> Self {
        let mut tree = Tree { parent: BTreeMap::new(), children: BTreeMap::new() };
        for l in layers {
            if let Some(up) = l["parent"].as_u64() {
                tree.children.entry(up).or_default().push(l);
                if let Some(id) = l["id"].as_u64() {
                    tree.parent.insert(id, up);
                }
            }
        }
        tree
    }

    /// The layers holding `id`, nearest first, each once.
    fn ancestors(&self, id: u64) -> Vec<u64> {
        let (mut at, mut seen, mut out) = (id, BTreeSet::from([id]), Vec::new());
        while let Some(&up) = self.parent.get(&at) {
            if !seen.insert(up) {
                break;
            }
            out.push(up);
            at = up;
        }
        out
    }

    /// What the summary of `id` ([`contents`]) quotes in full: an entry cut short leaves the rest
    /// of its text unsaid, so the layer it came from isn't covered by it.
    fn covered(&self, id: u64) -> BTreeSet<String> {
        summary(&self.children, id).into_iter().filter(|(cut, full)| cut == full).map(|(_, full)| full).collect()
    }
}

/// How the layers are cut into requests to a model with a [`Budget`].
pub(crate) struct Plan {
    budget: Budget,
    /// Runs of the layers in order, each listed by one naming request (when it has layers to
    /// rename): at most [`CHUNK`] layers, and no more than the budget takes in or asks back.
    parts: Vec<std::ops::Range<usize>>,
    /// The layers to rename that hold something neither their own request lists nor their summary
    /// quotes in full: they may be given phrases about it, and their request keeps room for one
    /// ([`PHRASE_ROOM`]).
    roomy: BTreeSet<u64>,
}

/// The [`Plan`] for the layers; an error when the model's window can't take even one of them.
/// Parts are filled in layer order; a layer to rename takes room for a phrase only while
/// something it holds that its summary doesn't quote in full lies outside its part, so a frame
/// that comes with all its text in one request needs none.
pub(crate) fn plan(layers: &[Value], budget: Budget) -> Result<Plan, String> {
    let tree = Tree::new(layers);
    let renamed = eligible(layers);
    // Each layer to rename -> the first and last place of what it holds that its summary misses.
    let mut covered: BTreeMap<u64, BTreeSet<String>> = BTreeMap::new();
    let mut missed: BTreeMap<u64, (usize, usize)> = BTreeMap::new();
    for (i, l) in layers.iter().enumerate() {
        let (Some(id), Some((_, e))) = (l["id"].as_u64(), entry(l)) else { continue };
        for up in tree.ancestors(id) {
            if renamed.contains(&up) && !covered.entry(up).or_insert_with(|| tree.covered(up)).contains(&e) {
                let span = missed.entry(up).or_insert((i, i));
                *span = (span.0.min(i), span.1.max(i));
            }
        }
    }
    // What each layer costs a naming request, room for phrases aside, and whether it is named.
    let cost: Vec<(usize, bool, Option<u64>)> = layers
        .iter()
        .map(|l| {
            let id = l["id"].as_u64().filter(|_| l["rename"] == json!(true));
            let inside = id.map_or(0, |id| tokens(&json!(contents(&tree.children, id)).to_string()) + 8);
            (tokens(&l.to_string()) + 1 + inside, id.is_some(), id)
        })
        .collect();
    let fixed = tokens(&prompt(&[], &[]));
    // The layers of `range` that need room for a phrase: what they miss lies outside it.
    let short = |range: std::ops::Range<usize>| -> Vec<u64> {
        let (a, b) = (range.start, range.end);
        cost[range].iter().filter_map(|(_, _, id)| *id).filter(|id| missed.get(id).is_some_and(|(first, last)| *first < a || *last >= b)).collect()
    };
    // What the naming request for `range` takes in (with and without room for phrases) and asks
    // back, and whether that fits.
    let measure = |range: std::ops::Range<usize>| -> (bool, bool) {
        let base = fixed + cost[range.clone()].iter().map(|(c, _, _)| c).sum::<usize>();
        let names = cost[range.clone()].iter().filter(|(_, named, _)| *named).count();
        let within = range.len() <= CHUNK && names * NAME_TOKENS <= budget.output;
        let room = short(range).len() * PHRASE_ROOM;
        (within && base + room <= budget.input, within && base <= budget.input)
    };
    // Each part runs to the furthest end that fits. A run that is over only by its room for
    // phrases may fit again further on, once what its layers hold has joined it, so the search goes
    // on as long as the run itself (its layers, names and count) still fits.
    let mut parts = Vec::new();
    let mut start = 0;
    while start < layers.len() {
        let mut end = None;
        for e in start + 1..=layers.len() {
            let (fits, run_fits) = measure(start..e);
            if fits {
                end = Some(e);
            }
            if !run_fits {
                break;
            }
        }
        let Some(end) = end else { return Err(too_small()) };
        parts.push(start..end);
        start = end;
    }
    let roomy = parts.iter().flat_map(|r| short(r.clone())).collect();
    Ok(Plan { budget, parts, roomy })
}

/// The error for a model whose window can't take what a request must hold.
fn too_small() -> String {
    tr_noop("the connected model's context window is too small to rename these layers").to_string()
}

/// The parts of the layers a naming request lists ([`Plan`]), leaving out those with nothing to
/// rename. Every layer to rename is in one of them.
pub(crate) fn chunks<'a>(layers: &'a [Value], plan: &Plan) -> Vec<&'a [Value]> {
    plan.parts.iter().filter_map(|r| layers.get(r.clone())).filter(|c| c.iter().any(|l| l["rename"] == json!(true))).collect()
}

/// What the model is asked for one part of the layers; `phrases` are what `alsoContains` numbers.
pub(crate) fn prompt(layers: &[Value], phrases: &[String]) -> String {
    let listed = Value::Array(layers.to_vec());
    format!(
        "Give each layer below with \"rename\": true a short descriptive name for what it is or does, read from its kind, its \
text, its children (the layers whose \"parent\" is its id), what it \"contains\" (text and components inside it, \
nearest first) and \"alsoContains\" (the numbers, from 0, of phrases in \"Summaries\" about more of what is inside it, \
from layers not listed here), its parent and the component an instance comes from: for \
example \"Sign-in card\", \"Price\", \"Primary button\", \"Avatar\". Write the names in the language of the layers' text. \
Layers with \"rename\": false keep their names and are here only as context. Answer with one JSON object and nothing \
else: each key the id of a layer with \"rename\": true, as a string, each value its new name.\nSummaries: {}\nLayers: {listed}",
        json!(phrases)
    )
}

/// The naming requests ([`chunks`]): for each, what the model is asked and the layers it must name.
/// Each layer to rename carries a summary of what is inside it ([`contents`]), so a container is
/// named from its contents even where they fall in another request, and the phrases about what
/// else it holds (`summaries`, by layer: [`summarize`], [`fit`]); a phrase several layers of a
/// request carry is written into it once.
pub(crate) fn requests(layers: &[Value], plan: &Plan, summaries: &BTreeMap<u64, Vec<String>>) -> Vec<Naming> {
    let tree = Tree::new(layers);
    chunks(layers, plan)
        .into_iter()
        .map(|c| {
            let mut phrases: Vec<String> = Vec::new();
            let listed: Vec<Value> = c
                .iter()
                .map(|l| {
                    let mut l = l.clone();
                    let Some(id) = l["id"].as_u64().filter(|_| l["rename"] == json!(true)) else { return l };
                    let inside = contents(&tree.children, id);
                    let further: Vec<usize> = summaries
                        .get(&id)
                        .into_iter()
                        .flatten()
                        .map(|p| {
                            phrases.iter().position(|q| q == p).unwrap_or_else(|| {
                                phrases.push(p.clone());
                                phrases.len() - 1
                            })
                        })
                        .collect();
                    if let Some(o) = l.as_object_mut() {
                        if !inside.is_empty() {
                            o.insert("contains".into(), json!(inside));
                        }
                        if !further.is_empty() {
                            o.insert("alsoContains".into(), json!(further));
                        }
                    }
                    l
                })
                .collect();
            Naming { listed, phrases, wanted: eligible(c) }
        })
        .collect()
}

/// One naming request ([`requests`]): the layers it lists, the phrases their `alsoContains`
/// numbers, and the layers it asks names for.
#[derive(Clone, Debug)]
pub(crate) struct Naming {
    listed: Vec<Value>,
    phrases: Vec<String>,
    pub(crate) wanted: BTreeSet<u64>,
}

impl Naming {
    /// What the model is asked: a layer whose name another request asks for is listed here as
    /// context only (`"rename": false`).
    pub(crate) fn prompt(&self) -> String {
        let listed: Vec<Value> = self
            .listed
            .iter()
            .map(|l| {
                let mut l = l.clone();
                if l["rename"] == json!(true) && !l["id"].as_u64().is_some_and(|id| self.wanted.contains(&id)) {
                    l["rename"] = json!(false);
                }
                l
            })
            .collect();
        prompt(&listed, &self.phrases)
    }

    /// The request in two, each asking half its names with the same layers and phrases, for an
    /// answer cut short at the model's length; `None` for one name.
    fn split(&self) -> Option<(Self, Self)> {
        if self.wanted.len() < 2 {
            return None;
        }
        let first: BTreeSet<u64> = self.wanted.iter().take(self.wanted.len() / 2).copied().collect();
        let second = self.wanted.difference(&first).copied().collect();
        Some((Self { wanted: first, ..self.clone() }, Self { wanted: second, ..self.clone() }))
    }
}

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

/// What the model is asked to sum up the layers each layer to rename holds that the request
/// naming it ([`requests`]) neither lists nor quotes in full in its summary ([`contents`]): for each
/// part of the [`Plan`], whether or not it renames layers too, with nothing to ask for a part every
/// layer to rename already sees in full. Each layer to rename gets a phrase about what it holds
/// only; layers that hold the very same layers of a part (frames nested in one another) share one,
/// asked once. A part's phrases are split over requests that fit the budget, both what they list
/// and the phrases they ask back, and ask for at most [`SUMMARY_KEYS`] phrases about at most
/// [`SUMMARY_IDS`] ids, each listing only the layers its phrases are about; a layer holding more
/// than one request can list gets a phrase per request. A request's second half maps each key the
/// answer must have to the layers to rename its phrase is for. A model whose window can't take one
/// of the layers to sum up, or whose answer can't hold a phrase, is refused ([`too_small`]); one
/// that only names layers isn't asked for any of this.
pub(crate) fn context_requests(layers: &[Value], plan: &Plan) -> Result<Vec<ContextRequest>, String> {
    let tree = Tree::new(layers);
    let renamed = eligible(layers);
    let part: BTreeMap<u64, usize> = plan
        .parts
        .iter()
        .enumerate()
        .flat_map(|(k, r)| layers.get(r.clone()).into_iter().flatten().filter_map(move |l| Some((l["id"].as_u64()?, k))))
        .collect();
    let cost: BTreeMap<u64, usize> = layers.iter().filter_map(|l| Some((l["id"].as_u64()?, tokens(&l.to_string()) + 3))).collect();
    let fixed = tokens(&context_prompt(&[], &BTreeMap::new()));
    let budget = plan.budget;
    let mut covered: BTreeMap<u64, BTreeSet<String>> = BTreeMap::new();
    let mut out = Vec::new();
    for (k, r) in plan.parts.iter().enumerate() {
        let c = layers.get(r.clone()).unwrap_or_default();
        // Layer to rename -> the layers of this part it holds that its request misses.
        let mut wanted: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
        for l in c {
            let (Some(id), Some((_, e))) = (l["id"].as_u64(), entry(l)) else { continue };
            for up in tree.ancestors(id) {
                if renamed.contains(&up) && part.get(&up) != Some(&k) && !covered.entry(up).or_insert_with(|| tree.covered(up)).contains(&e) {
                    wanted.entry(up).or_default().push(id);
                }
            }
        }
        // The same layers held -> the layers to rename holding them, which share a phrase.
        let mut shared: BTreeMap<Vec<u64>, Vec<u64>> = BTreeMap::new();
        for (up, held) in wanted {
            shared.entry(held).or_default().push(up);
        }
        // What a phrase's entry costs in a request: its layers and its line in "Summarize".
        let weigh = |held: &[u64]| held.iter().map(|id| cost.get(id).copied().unwrap_or(1) + 3).sum::<usize>() + 10;
        // Split a phrase whose layers one request can't take into ones it can.
        let units: Vec<(Vec<u64>, Vec<u64>)> = shared
            .into_iter()
            .flat_map(|(held, ups)| {
                let mut pieces: Vec<Vec<u64>> = vec![Vec::new()];
                for id in held {
                    let last = pieces.last().map(|p| weigh(p)).unwrap_or_default();
                    if pieces.last().is_some_and(|p| !p.is_empty() && (p.len() >= SUMMARY_IDS || fixed + last + weigh(&[id]) > budget.input)) {
                        pieces.push(Vec::new());
                    }
                    if let Some(p) = pieces.last_mut() {
                        p.push(id);
                    }
                }
                pieces.into_iter().map(move |p| (p, ups.clone()))
            })
            .collect();
        // A layer one request can't list, or a phrase the model can't write: too small a model.
        if !units.is_empty() && (PHRASE_TOKENS > budget.output || units.iter().any(|(held, _)| fixed + weigh(held) > budget.input)) {
            return Err(too_small());
        }
        let mut batch: Vec<(Vec<u64>, Vec<u64>)> = Vec::new();
        let flush = |batch: &mut Vec<(Vec<u64>, Vec<u64>)>, out: &mut Vec<ContextRequest>| {
            if batch.is_empty() {
                return;
            }
            let asked: BTreeSet<u64> = batch.iter().flat_map(|(held, _)| held.iter().copied()).collect();
            let listed: Vec<Value> = c.iter().filter(|l| l["id"].as_u64().is_some_and(|id| asked.contains(&id))).cloned().collect();
            let keys: BTreeMap<u64, Vec<u64>> = batch.iter().map(|(held, ups)| (ups[0], held.clone())).collect();
            let phrases_for: BTreeMap<u64, Vec<u64>> = batch.drain(..).map(|(_, ups)| (ups[0], ups)).collect();
            out.push(ContextRequest { listed, keys, phrases_for });
        };
        let (mut ids, mut used) = (0, fixed);
        for (held, ups) in units {
            // A layer split over requests: its key can only be asked once in each.
            let again = batch.iter().any(|(_, u)| u[0] == ups[0]);
            let full = batch.len() >= SUMMARY_KEYS
                || ids + held.len() > SUMMARY_IDS
                || used + weigh(&held) > budget.input
                || (batch.len() + 1) * PHRASE_TOKENS > budget.output;
            if !batch.is_empty() && (again || full) {
                flush(&mut batch, &mut out);
                (ids, used) = (0, fixed);
            }
            ids += held.len();
            used += weigh(&held);
            batch.push((held, ups));
        }
        flush(&mut batch, &mut out);
    }
    Ok(out)
}

/// A context request ([`context_requests`]): the layers it lists, for each key of its answer the
/// ones its phrase is about, and the layers to rename that phrase is for.
#[derive(Clone, Debug)]
pub(crate) struct ContextRequest {
    listed: Vec<Value>,
    keys: BTreeMap<u64, Vec<u64>>,
    pub(crate) phrases_for: BTreeMap<u64, Vec<u64>>,
}

impl ContextRequest {
    /// What the model is asked.
    pub(crate) fn prompt(&self) -> String {
        let asked: BTreeSet<u64> = self.keys.values().flatten().copied().collect();
        let listed: Vec<Value> = self.listed.iter().filter(|l| l["id"].as_u64().is_some_and(|id| asked.contains(&id))).cloned().collect();
        context_prompt(&listed, &self.keys)
    }

    /// The request in two halves, for an answer cut short at the model's length: half its phrases
    /// each, or, for one phrase, half its layers each (each half then gives a phrase of its own).
    /// `None` for one phrase about one layer.
    fn split(&self) -> Option<(Self, Self)> {
        let half = |keys: BTreeMap<u64, Vec<u64>>| Self {
            listed: self.listed.clone(),
            phrases_for: self.phrases_for.iter().filter(|(k, _)| keys.contains_key(k)).map(|(k, v)| (*k, v.clone())).collect(),
            keys,
        };
        if self.keys.len() > 1 {
            let first: BTreeMap<u64, Vec<u64>> = self.keys.iter().take(self.keys.len() / 2).map(|(k, v)| (*k, v.clone())).collect();
            let second = self.keys.iter().filter(|(k, _)| !first.contains_key(k)).map(|(k, v)| (*k, v.clone())).collect();
            return Some((half(first), half(second)));
        }
        let (key, held) = self.keys.iter().next()?;
        if held.len() < 2 {
            return None;
        }
        let (a, b) = held.split_at(held.len() / 2);
        Some((half(BTreeMap::from([(*key, a.to_vec())])), half(BTreeMap::from([(*key, b.to_vec())]))))
    }
}

/// The phrases in an answer to a [`context_requests`] prompt for the layers of `wanted`, when it
/// gives every one of them one, each cut to [`SUMMARY_CHARS`]; `None` otherwise.
pub(crate) fn parse_summaries(answer: &str, wanted: &BTreeSet<u64>) -> Option<BTreeMap<u64, String>> {
    let summaries: BTreeMap<u64, String> = parse_object(answer, wanted, SUMMARY_CHARS).into_iter().map(|(id, p)| (id, clip_phrase(p))).collect();
    (summaries.len() == wanted.len()).then_some(summaries)
}

/// Every part's phrases ([`context_requests`]), asked with `ask`, gathered by the layer to rename
/// each is about (every layer sharing it). An answer that leaves one out is asked for once more;
/// when that one falls short too, or a request fails, the whole rename fails. An answer the model
/// cut short at its length ([`figcraft_agent::CUT_SHORT`]) is asked for again in two halves
/// ([`ContextRequest::split`]), the phrases already given kept.
pub(crate) fn summarize(parts: &[ContextRequest], mut ask: impl FnMut(&str) -> Result<String, String>) -> Result<BTreeMap<u64, Vec<String>>, String> {
    let mut summaries: BTreeMap<u64, Vec<String>> = BTreeMap::new();
    let mut queue: std::collections::VecDeque<ContextRequest> = parts.iter().cloned().collect();
    'requests: while let Some(request) = queue.pop_front() {
        let wanted: BTreeSet<u64> = request.phrases_for.keys().copied().collect();
        let prompt = request.prompt();
        let mut answered = None;
        for _ in 0..2 {
            match ask(&prompt) {
                Ok(answer) => answered = parse_summaries(&answer, &wanted),
                Err(e) if e == figcraft_agent::CUT_SHORT => {
                    let Some((first, second)) = request.split() else { return Err(e) };
                    queue.push_front(second);
                    queue.push_front(first);
                    continue 'requests;
                }
                Err(e) => return Err(e),
            }
            if answered.is_some() {
                break;
            }
        }
        let Some(part) = answered else {
            return Err(tr_noop("the model's answer left out some of the layers; nothing was renamed").to_string());
        };
        for (key, summary) in part {
            for id in request.phrases_for.get(&key).into_iter().flatten() {
                summaries.entry(*id).or_default().push(summary.clone());
            }
        }
    }
    Ok(summaries)
}

/// What the model is asked to join phrases about one layer into one.
pub(crate) fn condense_prompt(phrases: &[String]) -> String {
    format!(
        "Each phrase below sums up part of what one layer of a design holds. Join them into one short phrase, at most twenty \
words, that keeps the text telling the most about the layer (a call to action, a heading, a label that stands out), in \
the language of the phrases. Answer with one JSON object and nothing else: {{\"summary\": \"the phrase\"}}.\nPhrases: {}",
        json!(phrases)
    )
}

/// The phrase in an answer to a [`condense_prompt`], cut to [`SUMMARY_CHARS`].
fn parse_condensed(answer: &str) -> Option<String> {
    let (start, end) = (answer.find('{')?, answer.rfind('}')?);
    let object = serde_json::from_str::<Map<String, Value>>(answer.get(start..=end)?).ok()?;
    let phrase: String = object.get("summary")?.as_str()?.trim().chars().take(SUMMARY_CHARS).collect();
    (!phrase.is_empty()).then(|| clip_phrase(phrase))
}

/// A phrase cut until, written into a request (quoted, its escapes included) with its number, it
/// takes no more than the [`PHRASE_ROOM`] a request keeps for it.
pub(crate) fn clip_phrase(mut phrase: String) -> String {
    while tokens(&json!(phrase).to_string()) + 4 > PHRASE_ROOM && phrase.pop().is_some() {}
    phrase
}

/// `phrases` joined into one by the model, in as many rounds as the budget takes: each request
/// joins as many as fit in it. An answer without a phrase is asked for once more; when that one
/// has none too, or a request fails, the whole rename fails (one the model cut short at its length
/// has its phrases joined here instead, [`join`]); so does a model whose window can't
/// take two of the phrases, or whose answer can't hold one ([`too_small`]), as no round would
/// leave fewer.
pub(crate) fn condense(phrases: &[String], budget: Budget, ask: &mut impl FnMut(&str) -> Result<String, String>) -> Result<String, String> {
    let mut list = phrases.to_vec();
    if list.len() > 1 && PHRASE_TOKENS > budget.output {
        return Err(too_small());
    }
    while list.len() > 1 {
        let before = list.len();
        let mut next = Vec::new();
        let mut batch: Vec<String> = Vec::new();
        for p in list {
            let mut with = batch.clone();
            with.push(p.clone());
            if !batch.is_empty() && tokens(&condense_prompt(&with)) > budget.input {
                next.push(join(&batch, ask)?);
                batch.clear();
            }
            batch.push(p);
        }
        next.push(join(&batch, ask)?);
        if next.len() >= before {
            return Err(too_small());
        }
        list = next;
    }
    Ok(list.pop().unwrap_or_default())
}

/// One request of [`condense`]: one phrase is kept as it is. An answer the model cut short at its
/// length ([`figcraft_agent::CUT_SHORT`]) leaves the phrases joined here instead ([`join_here`]):
/// they are usable as they are, and a shorter request would only be cut short again.
fn join(batch: &[String], ask: &mut impl FnMut(&str) -> Result<String, String>) -> Result<String, String> {
    if let [one] = batch {
        return Ok(one.clone());
    }
    let request = condense_prompt(batch);
    for _ in 0..2 {
        let answer = match ask(&request) {
            Err(e) if e == figcraft_agent::CUT_SHORT => return Ok(join_here(batch)),
            answer => answer?,
        };
        if let Some(p) = parse_condensed(&answer) {
            return Ok(p);
        }
    }
    Err(tr_noop("the model's answer left out some of the layers; nothing was renamed").to_string())
}

/// The shortest a phrase is cut to when [`join_here`] joins many.
const JOINED_PART_CHARS: usize = 20;

/// The phrases joined without the model: the start of each, in order, as one phrase of
/// [`SUMMARY_CHARS`] at most ([`clip_phrase`]). Each takes an equal share of it, but no less than
/// [`JOINED_PART_CHARS`], so of very many phrases only the first ones fit.
fn join_here(phrases: &[String]) -> String {
    let share = (SUMMARY_CHARS / phrases.len().max(1)).max(JOINED_PART_CHARS);
    let parts: Vec<String> =
        phrases.iter().map(|p| p.trim().chars().take(share).collect::<String>().trim_end().to_string()).filter(|p| !p.is_empty()).collect();
    clip_phrase(parts.join("; ").chars().take(SUMMARY_CHARS).collect())
}

/// The phrases, made to fit the room each naming request keeps for them ([`PHRASE_ROOM`] per layer
/// that may get some): while a request's phrases, each written once, take more, the layer of it
/// with the most has them joined into one ([`condense`]).
pub(crate) fn fit(
    layers: &[Value],
    plan: &Plan,
    mut summaries: BTreeMap<u64, Vec<String>>,
    ask: &mut impl FnMut(&str) -> Result<String, String>,
) -> Result<BTreeMap<u64, Vec<String>>, String> {
    let mut joined: BTreeMap<Vec<String>, String> = BTreeMap::new();
    for c in chunks(layers, plan) {
        let ids: Vec<u64> = eligible(c).into_iter().filter(|id| summaries.contains_key(id)).collect();
        let room = ids.iter().filter(|id| plan.roomy.contains(id)).count() * PHRASE_ROOM;
        loop {
            let written: BTreeSet<&String> = ids.iter().flat_map(|id| summaries.get(id).into_iter().flatten()).collect();
            let refs: usize = ids.iter().map(|id| summaries.get(id).map_or(0, Vec::len)).sum();
            if written.iter().map(|p| tokens(&json!(p).to_string()) + 1).sum::<usize>() + refs <= room {
                break;
            }
            let Some(most) = ids.iter().copied().filter(|id| summaries.get(id).is_some_and(|s| s.len() > 1)).max_by_key(|id| summaries[id].len())
            else {
                break;
            };
            let phrases = summaries[&most].clone();
            let one = match joined.get(&phrases) {
                Some(p) => p.clone(),
                None => {
                    let p = condense(&phrases, plan.budget, ask)?;
                    joined.insert(phrases, p.clone());
                    p
                }
            };
            summaries.insert(most, vec![one]);
        }
    }
    Ok(summaries)
}

/// The names for the layers to rename, from a model with `budget` asked with `ask`: the phrases
/// about what no naming request shows ([`context_requests`], [`summarize`], [`fit`]), then the
/// names ([`requests`], [`ask_all`]). A request whose answer the model cuts short is asked again in
/// halves, the rest kept as it is.
pub(crate) fn name_layers(
    layers: &[Value],
    budget: Budget,
    mut ask: impl FnMut(&str) -> Result<String, String>,
) -> Result<BTreeMap<u64, String>, String> {
    let plan = plan(layers, budget)?;
    let summaries = summarize(&context_requests(layers, &plan)?, &mut ask)?;
    let summaries = fit(layers, &plan, summaries, &mut ask)?;
    ask_all(&requests(layers, &plan, &summaries), &current_names(layers), &mut ask)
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
/// fails and nothing of it is kept. An answer the model cut short at its length
/// ([`figcraft_agent::CUT_SHORT`]: an endpoint that reports no answer length isn't told one, and
/// may stop at a shorter one of its own) is asked for again in two requests, each for half the
/// names ([`Naming::split`]), the names already given kept.
pub(crate) fn ask_all(
    requests: &[Naming],
    current: &BTreeMap<u64, String>,
    mut ask: impl FnMut(&str) -> Result<String, String>,
) -> Result<BTreeMap<u64, String>, String> {
    let mut names = BTreeMap::new();
    let mut queue: std::collections::VecDeque<Naming> = requests.iter().cloned().collect();
    'requests: while let Some(request) = queue.pop_front() {
        let prompt = request.prompt();
        let mut answered = None;
        for _ in 0..2 {
            match ask(&prompt) {
                Ok(answer) => answered = complete_names(&answer, &request.wanted, current),
                Err(e) if e == figcraft_agent::CUT_SHORT => {
                    let Some((first, second)) = request.split() else { return Err(e) };
                    queue.push_front(second);
                    queue.push_front(first);
                    continue 'requests;
                }
                Err(e) => return Err(e),
            }
            if answered.is_some() {
                break;
            }
        }
        let Some(part) = answered else {
            return Err(tr_noop("the model's answer left out some of the layers; nothing was renamed").to_string());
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
        app.toast_tr(|| tr("Layers are already being renamed."));
        return;
    }
    let Some(provider) = app.chat.agents.active().filter(|p| p.ready()).cloned() else {
        app.toast_tr(|| tr("Connect an AI model in the Agent tab to rename layers from their content."));
        return;
    };
    let layers: Vec<Value> = data["layers"].as_array().cloned().unwrap_or_default();
    let eligible: BTreeMap<u64, String> =
        eligible(&layers).into_iter().filter_map(|id| Some((id, data["guids"][id.to_string()].as_str()?.to_string()))).collect();
    let (Some(doc), false) = (data["doc"].as_u64(), eligible.is_empty()) else { return };
    let roots: Vec<u64> = data["ids"].as_array().into_iter().flatten().filter_map(Value::as_u64).collect();
    let (tx, result) = channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let (thread_cancel, wake) = (cancel.clone(), app.ui_context.clone());
    let spawned = std::thread::Builder::new().name("rename-layers".into()).spawn(move || {
        // Sized as the Agent tab sizes its requests: by the limits the endpoint reports for the model.
        let provider = figcraft_agent::sized_for_requests(&provider, SYSTEM);
        let budget = Budget::of(&provider);
        let outcome = name_layers(&layers, budget, |request| figcraft_agent::complete(&provider, SYSTEM, request, &thread_cancel));
        let _ = tx.send(outcome);
        if let Some(ctx) = wake {
            ctx.request_repaint();
        }
    });
    if let Err(e) = spawned {
        app.toast_tr(|| trf("Can't rename the layers: {error}", &[("error", &e)]));
        return;
    }
    let n = eligible.len();
    app.chat.rename_job = Some(Job { doc, roots, eligible, result, answer: None, cancel });
    app.toast_tr(|| trf("Asking the model to name the layers ({n})…", &[("n", &n)]));
}

/// Each frame: apply the names once the model has answered and no gesture on the canvas is under
/// way (applied in the middle of one, they would join its undo step).
pub(crate) fn poll(app: &mut FigApp) {
    let Some(job) = &mut app.chat.rename_job else { return };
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
    let Some(mut job) = app.chat.rename_job.take() else { return };
    let Some(result) = job.answer.take() else { return };
    match result {
        Err(e) => app.toast_tr(|| trf("Can't rename the layers: {error}", &[("error", &tr(&e))])),
        Ok(names) => apply(app, &job, names),
    }
}

fn apply(app: &mut FigApp, job: &Job, names: BTreeMap<u64, String>) {
    if app.session.ds().map(|d| d.uid).ok() != Some(job.doc) {
        app.toast_tr(|| tr("Another file is in front now: the layers were not renamed."));
        return;
    }
    // Switched to Inspect while the model was answering: Developer Mode doesn't edit.
    if app.ui.right_tab == crate::RightTab::Inspect && !figcraft_engine::devinspect::dev_mode_allows("object.renameFromContent") {
        app.toast_tr(|| tr("Developer Mode only inspects: the layers were not renamed."));
        return;
    }
    // Only the layers asked about: a layer that took one's id meanwhile has another token.
    let still = |id: u64| {
        let guid = app.session.doc().ok().and_then(|d| d.node(figcraft_doc::NodeId(id)).map(|n| n.guid.to_string()));
        guid.is_some() && job.eligible.get(&id) == guid.as_ref()
    };
    let names: Map<String, Value> = names.into_iter().filter(|(id, _)| still(*id)).map(|(id, name)| (id.to_string(), Value::String(name))).collect();
    if names.is_empty() {
        app.toast_tr(|| tr("The model gave no names for these layers."));
        return;
    }
    // A layer selected then deleted meanwhile drops out; the others are still renamed.
    let roots: Vec<u64> =
        job.roots.iter().copied().filter(|id| app.session.doc().is_ok_and(|d| d.node(figcraft_doc::NodeId(*id)).is_some())).collect();
    if roots.is_empty() {
        app.toast_tr(|| tr("The model gave no names for these layers."));
        return;
    }
    if let Some(v) = app.run("object.renameFromContent", json!({"ids": roots, "names": names})) {
        let n = v["renamed"].as_array().map_or(0, Vec::len);
        app.toast_tr(|| trf("Layers renamed: {n}", &[("n", &n)]));
    }
}
